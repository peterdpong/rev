import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';

import {
  listLocalQueue,
  listPullRequestQueue,
  resolveRef,
  runGitText,
} from '../../core/git';
import { HostService } from '../../core/host';

test('localQueue summarizes working tree counts and local branch metadata', async (t) => {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'rev-queue-')));
  t.after(() => rm(root, { recursive: true, force: true }));

  await runGitText(root, ['init', '-b', 'main']);
  await runGitText(root, ['config', 'user.name', 'Rev Test']);
  await runGitText(root, ['config', 'user.email', 'test@example.invalid']);

  await writeFile(path.join(root, 'base.txt'), 'base\n');
  await runGitText(root, ['add', '.']);
  await runGitText(root, ['commit', '-m', 'Initial commit']);
  const baseSha = await resolveRef(root, 'HEAD');

  await runGitText(root, ['switch', '-c', 'agent/feature']);
  await writeFile(path.join(root, 'feature.txt'), 'one\n');
  await runGitText(root, ['add', '.']);
  await runGitText(root, ['commit', '-m', 'Add feature file']);
  await writeFile(path.join(root, 'feature.txt'), 'two\n');
  await runGitText(root, ['commit', '-am', 'Refine feature file']);
  const featureSha = await resolveRef(root, 'HEAD');

  await runGitText(root, ['switch', 'main']);
  await writeFile(path.join(root, 'main-only.txt'), 'main\n');
  await runGitText(root, ['add', '.']);
  await runGitText(root, ['commit', '-m', 'Advance main']);
  const mainSha = await resolveRef(root, 'HEAD');

  await runGitText(root, ['switch', 'agent/feature']);

  // Create staged, unstaged, and untracked changes.
  await writeFile(path.join(root, 'staged.txt'), 'staged\n');
  await runGitText(root, ['add', 'staged.txt']);
  await writeFile(path.join(root, 'feature.txt'), 'unstaged edit\n');
  await writeFile(path.join(root, 'untracked.txt'), 'brand new\n');

  const queue = await listLocalQueue(root);
  assert.equal(queue.repo, root);
  assert.equal(queue.defaultBase, 'main');
  assert.deepEqual(queue.workingTree, {
    branch: 'agent/feature',
    sha: featureSha,
    changedFiles: 3,
    stagedFiles: 1,
    unstagedFiles: 1,
    untrackedFiles: 1,
    dirty: true,
  });

  const featureBranch = queue.branches.find((b) => b.name === 'agent/feature');
  const mainBranch = queue.branches.find((b) => b.name === 'main');
  assert.ok(featureBranch);
  assert.ok(mainBranch);

  assert.equal(featureBranch.ref, 'refs/heads/agent/feature');
  assert.equal(featureBranch.sha, featureSha);
  assert.equal(featureBranch.current, true);
  assert.equal(featureBranch.isDefault, false);
  assert.equal(featureBranch.ahead, 2);
  assert.equal(featureBranch.behind, 1);
  assert.equal(featureBranch.subject, 'Refine feature file');
  assert.equal(featureBranch.author, 'Rev Test');
  assert.ok(featureBranch.updatedAt.length > 0);

  assert.equal(mainBranch.sha, mainSha);
  assert.equal(mainBranch.current, false);
  assert.equal(mainBranch.isDefault, true);
  assert.equal(mainBranch.ahead, 0);
  assert.equal(mainBranch.behind, 0);
  assert.notEqual(mainSha, baseSha);

  // Clean checkout reports dirty: false and zero counts.
  await runGitText(root, ['reset', '--hard', 'HEAD']);
  await rm(path.join(root, 'untracked.txt'));
  const clean = await listLocalQueue(root);
  assert.equal(clean.workingTree.dirty, false);
  assert.equal(clean.workingTree.changedFiles, 0);
});

test('pullRequestQueue merges authored and review-requested PRs and handles gh errors', async (t) => {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'rev-prq-')));
  t.after(() => rm(root, { recursive: true, force: true }));

  const repo = path.join(root, 'repo');
  const bin = path.join(root, 'bin');
  await mkdir(repo);
  await mkdir(bin);

  await runGitText(repo, ['init', '-b', 'main']);
  await runGitText(repo, ['config', 'user.name', 'Rev Test']);
  await runGitText(repo, ['config', 'user.email', 'test@example.invalid']);
  await runGitText(repo, ['commit', '--allow-empty', '-m', 'Initial']);

  const stateFile = path.join(root, 'gh-state.json');
  await writeFile(
    stateFile,
    JSON.stringify({
      mode: 'ok',
      authored: [
        {
          number: 10,
          title: 'My older agent PR',
          body: 'Old body',
          url: 'https://github.com/org/repo/pull/10',
          author: { login: 'me' },
          state: 'OPEN',
          isDraft: false,
          headRefName: 'agent/old',
          baseRefName: 'main',
          updatedAt: '2026-01-01T10:00:00Z',
          additions: 12,
          deletions: 3,
          changedFiles: 2,
          reviewDecision: 'REVIEW_REQUIRED',
        },
        {
          number: 12,
          title: 'My newer agent PR',
          body: 'New body',
          url: 'https://github.com/org/repo/pull/12',
          author: { login: 'me' },
          state: 'OPEN',
          isDraft: true,
          headRefName: 'agent/new',
          baseRefName: 'main',
          updatedAt: '2026-01-03T10:00:00Z',
          additions: 40,
          deletions: 5,
          changedFiles: 4,
          reviewDecision: '',
        },
      ],
      requested: [
        {
          number: 12,
          title: 'My newer agent PR',
          body: 'New body',
          url: 'https://github.com/org/repo/pull/12',
          author: { login: 'me' },
          state: 'OPEN',
          isDraft: true,
          headRefName: 'agent/new',
          baseRefName: 'main',
          updatedAt: '2026-01-03T10:00:00Z',
          additions: 40,
          deletions: 5,
          changedFiles: 4,
          reviewDecision: '',
        },
        {
          number: 15,
          title: 'Teammate review request',
          body: 'Please review',
          url: 'https://github.com/org/repo/pull/15',
          author: { login: 'teammate' },
          state: 'OPEN',
          isDraft: false,
          headRefName: 'fix/thing',
          baseRefName: 'main',
          updatedAt: '2026-01-05T10:00:00Z',
          additions: 8,
          deletions: 2,
          changedFiles: 1,
          reviewDecision: 'APPROVED',
        },
      ],
    }),
  );

  await writeFile(
    path.join(bin, 'gh'),
    `#!${process.execPath}
const fs = require('node:fs');
const state = JSON.parse(fs.readFileSync(${JSON.stringify(stateFile)}, 'utf8'));
if (state.mode === 'auth-error') {
  process.stderr.write('You are not logged into any GitHub hosts. Run gh auth login\\n');
  process.exit(1);
}
if (state.mode === 'no-remote') {
  process.stderr.write('none of the git remotes configured for this repository point to a known GitHub host\\n');
  process.exit(1);
}
const args = process.argv.slice(2);
if (args.includes('--author')) {
  process.stdout.write(JSON.stringify(state.authored));
} else if (args.includes('--search')) {
  process.stdout.write(JSON.stringify(state.requested));
} else {
  process.stdout.write('[]');
}
`,
    { mode: 0o755 },
  );

  const previousPath = process.env.PATH;
  process.env.PATH = `${bin}${path.delimiter}${previousPath || ''}`;
  t.after(() => {
    if (previousPath === undefined) delete process.env.PATH;
    else process.env.PATH = previousPath;
  });

  const queue = await listPullRequestQueue(repo);
  assert.equal(queue.repo, repo);
  assert.equal(queue.unavailableReason, undefined);
  assert.deepEqual(
    queue.items.map((item) => [item.number, item.role]),
    [
      [12, 'both'],
      [10, 'authored'],
      [15, 'reviewRequested'],
    ],
  );
  assert.equal(queue.items[0].isDraft, true);
  assert.equal(queue.items[0].reviewDecision, undefined);
  assert.equal(queue.items[1].reviewDecision, 'REVIEW_REQUIRED');
  assert.equal(queue.items[2].author, 'teammate');
  assert.equal(queue.items[2].additions, 8);

  // Auth errors surface a helpful unavailableReason instead of throwing.
  await writeFile(stateFile, JSON.stringify({ mode: 'auth-error' }));
  const authError = await listPullRequestQueue(repo);
  assert.deepEqual(authError.items, []);
  assert.match(authError.unavailableReason || '', /gh auth login/);

  // Non-GitHub remotes surface a helpful unavailableReason.
  await writeFile(stateFile, JSON.stringify({ mode: 'no-remote' }));
  const noRemote = await listPullRequestQueue(repo);
  assert.deepEqual(noRemote.items, []);
  assert.match(noRemote.unavailableReason || '', /No GitHub remote/);

  const service = new HostService();
  t.after(() => service.close());
  await assert.rejects(
    service.call('localQueue', { repo: '' }),
    /Pass a repository folder/,
  );
  await assert.rejects(
    service.call('pullRequestQueue', { repo: '' }),
    /Pass a repository folder/,
  );
});

test('pullRequestQueue uses canonical repo URL from gh repo view for renamed repositories', async (t) => {
  const root = await realpath(
    await mkdtemp(path.join(tmpdir(), 'rev-prq-url-')),
  );
  t.after(() => rm(root, { recursive: true, force: true }));

  const repo = path.join(root, 'repo');
  const bin = path.join(root, 'bin');
  const callsFile = path.join(root, 'calls.jsonl');
  await mkdir(repo);
  await mkdir(bin);

  await runGitText(repo, ['init', '-b', 'main']);
  await runGitText(repo, ['config', 'user.name', 'Rev Test']);
  await runGitText(repo, ['config', 'user.email', 'test@example.invalid']);
  await runGitText(repo, ['commit', '--allow-empty', '-m', 'Initial']);

  await writeFile(
    path.join(bin, 'gh'),
    `#!${process.execPath}
const fs = require('node:fs');
const args = process.argv.slice(2);
fs.appendFileSync(${JSON.stringify(callsFile)}, JSON.stringify(args) + '\\n');
if (args[0] === 'repo' && args[1] === 'view') {
  process.stdout.write(JSON.stringify({ url: 'https://github.com/org/canonical-repo' }));
  process.exit(0);
}
if (args.includes('--author') && args.includes('https://github.com/org/canonical-repo')) {
  process.stdout.write(JSON.stringify([{
    number: 60,
    title: 'Renamed repo PR',
    body: '',
    url: 'https://github.com/org/canonical-repo/pull/60',
    author: { login: 'me' },
    state: 'OPEN',
    isDraft: true,
    headRefName: 'feature',
    baseRefName: 'main',
    updatedAt: '2026-01-05T10:00:00Z',
    additions: 5,
    deletions: 1,
    changedFiles: 1,
    reviewDecision: '',
  }]));
  process.exit(0);
}
process.stdout.write('[]');
`,
    { mode: 0o755 },
  );

  const previousPath = process.env.PATH;
  process.env.PATH = `${bin}${path.delimiter}${previousPath || ''}`;
  t.after(() => {
    if (previousPath === undefined) delete process.env.PATH;
    else process.env.PATH = previousPath;
  });

  const queue = await listPullRequestQueue(repo);
  assert.equal(queue.items.length, 1);
  assert.equal(queue.items[0].number, 60);
  assert.equal(queue.items[0].role, 'authored');
});
