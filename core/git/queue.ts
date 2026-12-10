import { CommandError, runCommand, runGitText } from './command';
import { defaultBase, readCheckout, rootOf } from './refs';
import { listUntrackedFiles } from './untracked';
import { mapLimit } from './util';
import type {
  LocalBranchItem,
  LocalQueue,
  PullRequestQueue,
  PullRequestQueueItem,
  WorkingTreeQueueItem,
} from './types';

const MAX_LOCAL_BRANCHES = 100;
const PR_QUEUE_LIMIT = 50;
const PR_QUEUE_TIMEOUT_MS = 10_000;
const PR_QUEUE_FIELDS =
  'number,title,body,author,state,isDraft,headRefName,baseRefName,updatedAt,url,additions,deletions,changedFiles,reviewDecision';

const canonicalRepoCache = new Map<string, string>();

/**
 * Resolve the canonical GitHub repository URL via `gh repo view`.
 * GitHub's PR search API (used by `gh pr list --author` and `--search`) does
 * not reliably follow repository renames when a local remote still points to
 * the old repository name.
 */
async function resolveCanonicalRepo(cwd: string): Promise<string | undefined> {
  const cached = canonicalRepoCache.get(cwd);
  if (cached) {
    return cached;
  }

  try {
    const output = (
      await runCommand('gh', ['repo', 'view', '--json', 'url'], {
        cwd,
        timeout: PR_QUEUE_TIMEOUT_MS,
      })
    ).toString('utf8');
    const parsed: unknown = JSON.parse(output);
    const url =
      typeof parsed === 'object' &&
      parsed !== null &&
      'url' in parsed &&
      typeof parsed.url === 'string' &&
      /^https?:\/\/[^/\s]+\/[^/\s]+\/[^/\s]+$/.test(parsed.url.trim())
        ? parsed.url.trim()
        : undefined;
    if (url) {
      canonicalRepoCache.set(cwd, url);
    }
    return url;
  } catch {
    return undefined;
  }
}

function shortDefaultBranchName(
  base: string,
  remotes: string[],
): string | null {
  if (!base || base === 'HEAD' || base.startsWith('HEAD~')) {
    return null;
  }
  if (base.startsWith('refs/heads/')) {
    return base.slice('refs/heads/'.length);
  }
  const stripped = base.replace(/^refs\/remotes\//, '');
  const remote = [...remotes]
    .sort((a, b) => b.length - a.length)
    .find((name) => stripped.startsWith(`${name}/`));
  return remote ? stripped.slice(remote.length + 1) : stripped;
}

async function readWorkingTreeQueueItem(
  root: string,
): Promise<WorkingTreeQueueItem> {
  const [checkout, status, untracked] = await Promise.all([
    readCheckout(root),
    runGitText(root, [
      'status',
      '--porcelain=v1',
      '-z',
      '--untracked-files=no',
    ]),
    listUntrackedFiles(root),
  ]);

  const staged = new Set<string>();
  const unstaged = new Set<string>();
  const changed = new Set<string>();

  const entries = status.split('\0');
  let skipOriginalPath = false;
  for (const entry of entries) {
    if (skipOriginalPath) {
      skipOriginalPath = false;
      continue;
    }
    if (!entry) {
      continue;
    }
    const x = entry[0];
    const y = entry[1];
    const file = entry.slice(3);
    if (x !== ' ' && x !== '?') {
      staged.add(file);
    }
    if (y !== ' ' && y !== '?') {
      unstaged.add(file);
    }
    changed.add(file);
    skipOriginalPath = /[RC]/.test(entry.slice(0, 2));
  }

  let untrackedCount = 0;
  for (const file of untracked) {
    if (!changed.has(file)) {
      changed.add(file);
      untrackedCount += 1;
    }
  }

  return {
    branch: checkout.branch,
    sha: checkout.sha,
    changedFiles: changed.size,
    stagedFiles: staged.size,
    unstagedFiles: unstaged.size,
    untrackedFiles: untrackedCount,
    dirty: changed.size > 0,
  };
}

/**
 * Inspect the local review queue for a repository: working tree summary and
 * local branches with commit counts relative to the repository's default base.
 */
export async function listLocalQueue(repo: string): Promise<LocalQueue> {
  const root = await rootOf(repo);
  const [{ base, baseSha }, workingTree, rawBranches, rawRemotes] =
    await Promise.all([
      defaultBase(root),
      readWorkingTreeQueueItem(root),
      runGitText(root, [
        'for-each-ref',
        '--sort=-committerdate',
        '--format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream:short)%00%(committerdate:iso-strict)%00%(authorname)%00%(subject)',
        'refs/heads',
      ]),
      runGitText(root, ['remote']).catch(() => ''),
    ]);

  const remotes = rawRemotes.trim().split('\n').filter(Boolean);
  const defaultName = shortDefaultBranchName(base, remotes);

  const parsed = rawBranches
    .trimEnd()
    .split('\n')
    .filter(Boolean)
    .slice(0, MAX_LOCAL_BRANCHES)
    .map((line) => {
      const [
        ref = '',
        sha = '',
        headMarker = '',
        upstream = '',
        updatedAt = '',
        author = '',
        ...subjectParts
      ] = line.split('\0');
      const name = ref.startsWith('refs/heads/')
        ? ref.slice('refs/heads/'.length)
        : ref;
      return {
        name,
        ref,
        sha,
        current: headMarker === '*',
        isDefault: defaultName !== null && name === defaultName,
        upstream: upstream || undefined,
        updatedAt,
        author,
        subject: subjectParts.join('\0'),
      };
    });

  const branches = await mapLimit(
    parsed,
    8,
    async (branch): Promise<LocalBranchItem> => {
      if (branch.sha === baseSha) {
        return { ...branch, ahead: 0, behind: 0 };
      }
      try {
        const counts = (
          await runGitText(root, [
            'rev-list',
            '--left-right',
            '--count',
            `${baseSha}...${branch.sha}`,
            '--',
          ])
        ).trim();
        const [behindRaw, aheadRaw] = counts.split(/\s+/);
        return {
          ...branch,
          ahead: Number(aheadRaw) || 0,
          behind: Number(behindRaw) || 0,
        };
      } catch {
        return { ...branch, ahead: 0, behind: 0 };
      }
    },
  );

  return {
    repo: root,
    defaultBase: base,
    workingTree,
    branches,
  };
}

type RawPullRequest = {
  number?: unknown;
  title?: unknown;
  body?: unknown;
  url?: unknown;
  author?: { login?: unknown } | null;
  state?: unknown;
  isDraft?: unknown;
  headRefName?: unknown;
  baseRefName?: unknown;
  updatedAt?: unknown;
  additions?: unknown;
  deletions?: unknown;
  changedFiles?: unknown;
  reviewDecision?: unknown;
};

function parsePullRequestList(
  output: string,
  role: 'authored' | 'reviewRequested',
): PullRequestQueueItem[] {
  const parsed: unknown = JSON.parse(output);
  if (!Array.isArray(parsed)) {
    return [];
  }

  const items: PullRequestQueueItem[] = [];
  for (const entry of parsed) {
    if (typeof entry !== 'object' || entry === null) {
      continue;
    }
    const pr = entry as RawPullRequest;
    if (
      !Number.isInteger(pr.number) ||
      typeof pr.title !== 'string' ||
      typeof pr.url !== 'string' ||
      typeof pr.headRefName !== 'string' ||
      typeof pr.baseRefName !== 'string'
    ) {
      continue;
    }
    const authorLogin =
      typeof pr.author?.login === 'string' && pr.author.login
        ? pr.author.login
        : 'Unknown author';
    const reviewDecision =
      typeof pr.reviewDecision === 'string' && pr.reviewDecision.trim()
        ? pr.reviewDecision.trim()
        : undefined;

    items.push({
      number: pr.number as number,
      title: pr.title,
      body: typeof pr.body === 'string' ? pr.body : '',
      url: pr.url,
      author: authorLogin,
      state: typeof pr.state === 'string' ? pr.state : 'OPEN',
      isDraft: Boolean(pr.isDraft),
      headRefName: pr.headRefName,
      baseRefName: pr.baseRefName,
      updatedAt: typeof pr.updatedAt === 'string' ? pr.updatedAt : '',
      additions: typeof pr.additions === 'number' ? pr.additions : 0,
      deletions: typeof pr.deletions === 'number' ? pr.deletions : 0,
      changedFiles: typeof pr.changedFiles === 'number' ? pr.changedFiles : 0,
      ...(reviewDecision ? { reviewDecision } : {}),
      role,
    });
  }

  return items;
}

function formatGhUnavailableReason(error: unknown): string {
  if (error instanceof CommandError) {
    if (error.reason === 'missing-executable') {
      return 'Install GitHub CLI (gh) to load pull requests.';
    }
    if (error.reason === 'timeout') {
      return 'Timed out loading pull requests from GitHub.';
    }
    const lower = error.message.toLowerCase();
    if (
      lower.includes('not logged into') ||
      lower.includes('gh auth login') ||
      lower.includes('authentication') ||
      lower.includes('401')
    ) {
      return 'Sign in with gh auth login to load pull requests.';
    }
    if (
      lower.includes('none of the git remotes') ||
      lower.includes('could not determine base repository') ||
      lower.includes('not a git repository') ||
      lower.includes('no git remotes')
    ) {
      return 'No GitHub remote configured for this repository.';
    }
    const firstLine = error.message.split('\n').find((line) => line.trim());
    return firstLine?.trim() || 'Could not load pull requests.';
  }
  return 'Could not load pull requests.';
}

async function queryPullRequests(
  cwd: string,
  canonicalRepo: string | undefined,
  extraArgs: string[],
  role: 'authored' | 'reviewRequested',
): Promise<PullRequestQueueItem[]> {
  const output = (
    await runCommand(
      'gh',
      [
        'pr',
        'list',
        ...(canonicalRepo ? ['--repo', canonicalRepo] : []),
        '--state',
        'open',
        '--limit',
        String(PR_QUEUE_LIMIT),
        '--json',
        PR_QUEUE_FIELDS,
        ...extraArgs,
      ],
      { cwd, timeout: PR_QUEUE_TIMEOUT_MS },
    )
  ).toString('utf8');
  return parsePullRequestList(output, role);
}

/**
 * List open pull requests relevant to the user in this repository:
 * PRs authored by `@me` (prioritized first) and PRs with `review-requested:@me`.
 */
export async function listPullRequestQueue(
  repo: string,
): Promise<PullRequestQueue> {
  const root = await rootOf(repo);
  const canonicalRepo = await resolveCanonicalRepo(root);

  const [authoredResult, requestedResult] = await Promise.allSettled([
    queryPullRequests(root, canonicalRepo, ['--author', '@me'], 'authored'),
    queryPullRequests(
      root,
      canonicalRepo,
      ['--search', 'review-requested:@me'],
      'reviewRequested',
    ),
  ]);

  if (
    authoredResult.status === 'rejected' &&
    requestedResult.status === 'rejected'
  ) {
    return {
      repo: root,
      items: [],
      unavailableReason: formatGhUnavailableReason(authoredResult.reason),
    };
  }

  const byNumber = new Map<number, PullRequestQueueItem>();
  if (authoredResult.status === 'fulfilled') {
    for (const item of authoredResult.value) {
      byNumber.set(item.number, item);
    }
  }
  if (requestedResult.status === 'fulfilled') {
    for (const item of requestedResult.value) {
      const existing = byNumber.get(item.number);
      if (existing) {
        existing.role = 'both';
      } else {
        byNumber.set(item.number, item);
      }
    }
  }

  const items = [...byNumber.values()].sort((a, b) => {
    const aMine = a.role === 'authored' || a.role === 'both' ? 0 : 1;
    const bMine = b.role === 'authored' || b.role === 'both' ? 0 : 1;
    if (aMine !== bMine) {
      return aMine - bMine;
    }
    return b.updatedAt.localeCompare(a.updatedAt) || b.number - a.number;
  });

  return {
    repo: root,
    items,
  };
}
