import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

import {
  runGitText,
  inspect,
  filePatch,
  listCommits,
  resolveRef,
} from '../../core/git';
import type { ReviewRequest } from '../../core/git';

async function fixture(t: TestContext) {
  const repo = await mkdtemp(path.join(tmpdir(), 'sift-commits-'));
  t.after(() => rm(repo, { recursive: true, force: true }));

  await runGitText(repo, ['init', '-b', 'main']);
  await runGitText(repo, ['config', 'user.name', 'Review Test']);
  await runGitText(repo, ['config', 'user.email', 'review@example.invalid']);

  const commit = async (name: string, content: string, message: string) => {
    await writeFile(path.join(repo, name), content);
    await runGitText(repo, ['add', '--', name]);
    await runGitText(repo, ['commit', '-m', message]);

    return resolveRef(repo, 'HEAD');
  };

  const root = await commit('root.txt', 'root\n', 'Initial commit');
  await runGitText(repo, ['switch', '-c', 'feature']);

  const before = await commit(
    'before.txt',
    'earlier change\n',
    'Before the selection',
  );

  const first = await commit(
    'app.ts',
    'export const answer = 1;\n',
    'Add answer',
  );

  const last = await commit(
    'app.ts',
    'export const answer = 2;\n',
    'Update answer',
  );

  const after = await commit(
    'after.txt',
    'later change\n',
    'After the selection',
  );

  const request: ReviewRequest = { repo, base: 'main', head: 'feature' };

  return { repo, request, root, before, first, last, after, commit };
}

test('single commits and inclusive ranges exclude changes outside the selection without touching the checkout', async (t) => {
  const f = await fixture(t);
  await writeFile(path.join(f.repo, 'dirty.txt'), 'keep my untracked work\n');
  const status = await runGitText(f.repo, ['status', '--porcelain=v1', '-z']);

  const branch = await inspect(f.request);

  assert.equal(branch.mergeBase, f.root);
  assert.equal(branch.headSha, f.after);
  assert.equal(branch.headCommit?.sha, f.after);
  assert.equal(branch.commitCount, 4);
  assert.equal(branch.commitRange, undefined);
  assert.equal(branch.scopeKey, branch.key);

  const review = await inspect({
    ...f.request,
    commitRange: { start: f.first, end: f.last },
  });

  assert.equal(review.key, branch.key);
  assert.notEqual(review.scopeKey, branch.scopeKey);
  assert.equal(review.commitCount, 2);
  assert.equal(review.mergeBase, f.before);
  assert.equal(review.headSha, f.last);
  assert.equal(review.headCommit?.sha, f.last);
  assert.equal(review.branchHeadSha, f.after);
  assert.deepEqual(review.commitRange, { start: f.first, end: f.last });
  assert.deepEqual(
    review.files.map((f) => f.path),
    ['app.ts'],
  );
  assert.match(
    (await filePatch(review, 'app.ts')).patch,
    /\+export const answer = 2;/,
  );

  const single = await inspect({
    ...f.request,
    commitRange: { start: f.last, end: f.last },
  });
  const patch = (await filePatch(single, 'app.ts')).patch;

  assert.equal(single.commitCount, 1);
  assert.match(patch, /-export const answer = 1;/);
  assert.match(patch, /\+export const answer = 2;/);

  assert.equal(await resolveRef(f.repo, 'HEAD'), f.after);
  assert.equal(
    await runGitText(f.repo, ['status', '--porcelain=v1', '-z']),
    status,
  );
});

test('root and empty commits are valid comparisons', async (t) => {
  const f = await fixture(t);
  const root = await inspect({
    ...f.request,
    commitRange: { start: f.root, end: f.root },
  });

  assert.deepEqual(
    root.files.map((f) => [f.path, f.status]),
    [['root.txt', 'A']],
  );
  assert.match((await filePatch(root, 'root.txt')).patch, /\+root/);

  await runGitText(f.repo, ['commit', '--allow-empty', '-m', 'Empty commit']);
  const empty = await inspect({
    ...f.request,
    commitRange: { start: 'HEAD', end: 'HEAD' },
  });

  assert.equal(empty.commitCount, 1);
  assert.deepEqual(empty.files, []);
});

test('a shallow boundary is not mistaken for a root commit', async (t) => {
  const f = await fixture(t);
  const shallow = await mkdtemp(path.join(tmpdir(), 'sift-shallow-'));
  t.after(() => rm(shallow, { recursive: true, force: true }));

  await runGitText(f.repo, [
    'clone',
    '--depth=1',
    '--branch=feature',
    pathToFileURL(f.repo).href,
    shallow,
  ]);

  await assert.rejects(
    inspect({
      repo: shallow,
      base: 'HEAD',
      head: 'HEAD',
      commitRange: { start: 'HEAD', end: 'HEAD' },
    }),
    /Fetch more history/,
  );
});

test('merge commits compare to the first parent and history excludes side-parent duplicates', async (t) => {
  const f = await fixture(t);
  await runGitText(f.repo, ['switch', '-c', 'side']);
  const side = await f.commit('side.txt', 'merged change\n', 'Side change');

  await runGitText(f.repo, ['switch', 'feature']);
  const parent = await f.commit(
    'feature.txt',
    'mainline change\n',
    'Mainline change',
  );

  await runGitText(f.repo, ['merge', '--no-ff', 'side', '-m', 'Merge side']);
  const head = await resolveRef(f.repo, 'HEAD');

  const review = await inspect({
    ...f.request,
    commitRange: { start: head, end: head },
  });

  assert.equal(review.mergeBase, parent);
  assert.deepEqual(
    review.files.map((f) => f.path),
    ['side.txt'],
  );

  const page = await listCommits(f.request);

  assert.equal(page.commits[0].sha, head);
  assert.equal(page.commits[0].parents.length, 2);
  assert.ok(!page.commits.some((c) => c.sha === side));
  assert.equal(page.commits[0].author, 'Review Test');
  assert.match(page.commits[0].date, /^\d{4}-/);
});

test('range validation rejects reversed, foreign, invalid, and working-tree selections', async (t) => {
  const f = await fixture(t);
  const malformedRanges: unknown[] = [
    { start: f.first },
    { end: f.last },
    { start: 42, end: f.last },
    { start: f.first, end: 42 },
  ];

  for (const commitRange of malformedRanges) {
    await assert.rejects(
      inspect({
        ...f.request,
        commitRange: commitRange as ReviewRequest['commitRange'],
      }),
      /Choose a start and end commit/,
    );
  }

  await assert.rejects(
    inspect({ ...f.request, commitRange: { start: f.last, end: f.first } }),
    /older/,
  );

  await assert.rejects(
    inspect({ ...f.request, commitRange: { start: '--help', end: f.last } }),
  );

  await assert.rejects(
    inspect({
      ...f.request,
      mode: 'working',
      commitRange: { start: f.first, end: f.last },
    }),
    /committed mode/,
  );

  await runGitText(f.repo, ['switch', '-c', 'other', 'main']);
  const other = await f.commit('other.txt', 'other\n', 'Other branch');

  await assert.rejects(
    inspect({ ...f.request, commitRange: { start: other, end: other } }),
    /first-parent history/,
  );
});

test('history pagination has no gaps or duplicate commits', async (t) => {
  const f = await fixture(t);
  const tree = (await runGitText(f.repo, ['rev-parse', 'HEAD^{tree}'])).trim();

  let head = f.after;
  for (let i = 0; i < 201; i++) {
    head = (
      await runGitText(f.repo, [
        'commit-tree',
        tree,
        '-p',
        head,
        '-m',
        `History ${i}`,
      ])
    ).trim();
  }

  await runGitText(f.repo, ['update-ref', 'refs/heads/history', head]);

  const request = { ...f.request, head: 'history' };
  const first = await listCommits(request);
  const second = await listCommits(request, 200);

  assert.equal(first.commits.length, 200);
  assert.equal(first.hasMore, true);
  assert.equal(second.commits.length, 5);
  assert.equal(second.hasMore, false);
  assert.equal(
    new Set([...first.commits, ...second.commits].map((c) => c.sha)).size,
    205,
  );

  await assert.rejects(listCommits(request, -1), /offset/);
});

test('history lists only the branch commits after its merge base', async (t) => {
  const f = await fixture(t);
  const page = await listCommits(f.request);

  assert.deepEqual(
    page.commits.map((c) => c.sha),
    [f.after, f.last, f.first, f.before],
  );
  assert.equal(page.hasMore, false);

  // Later commits on the base do not leak into the branch list.
  await runGitText(f.repo, ['switch', 'main']);
  await f.commit('main.txt', 'main moved on\n', 'Main change');
  const moved = await listCommits({ ...f.request, head: f.after });
  assert.deepEqual(
    moved.commits.map((c) => c.sha),
    [f.after, f.last, f.first, f.before],
  );

  // A branch with nothing of its own lists no commits.
  const empty = await listCommits({ ...f.request, head: 'main' });
  assert.deepEqual(empty.commits, []);
});
