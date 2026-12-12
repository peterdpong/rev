import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  chmod,
  mkdir,
  mkdtemp,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import type { AgentEvent } from '../core/types';
import { resolveExecutable } from '../core/providers/executable';
import {
  createProviderRegistry,
  formatProviderChoice,
} from '../core/providers/index';
import {
  checkWritablePaths,
  extractFilePaths,
  writablePath,
} from '../core/providers/paths';
import { StdioRpc } from '../core/providers/rpc';
import { createMessageStream } from '../core/providers/stream';
import type { ProviderAdapter } from '../core/providers/types';

test('writablePath keeps edits inside the checkout and rejects symlinks and .git', async (t) => {
  const root = await mkdtemp(path.join(tmpdir(), 'sift-paths-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const cwd = path.join(root, 'repo');
  const outside = path.join(root, 'outside');
  await mkdir(path.join(cwd, 'src'), { recursive: true });
  await mkdir(path.join(cwd, '.git'), { recursive: true });
  await mkdir(outside, { recursive: true });
  await symlink(outside, path.join(cwd, 'escape'));

  assert.equal(await writablePath(cwd, 'src/new.ts'), true);
  assert.equal(await writablePath(cwd, path.join(cwd, 'src/app.ts')), true);
  assert.equal(await writablePath(cwd, '../outside/file.ts'), false);
  assert.equal(await writablePath(cwd, 'escape/new.ts'), false);
  assert.equal(await writablePath(cwd, '.git/config'), false);
  assert.equal(await writablePath(cwd, ''), false);

  assert.deepEqual(await checkWritablePaths(cwd, ['src/a.ts', 'src/b.ts']), {
    ok: true,
  });
  assert.deepEqual(
    await checkWritablePaths(cwd, ['src/a.ts', '.git/hooks/pre-commit']),
    { ok: false, blockedPath: '.git/hooks/pre-commit' },
  );
});

test('extractFilePaths collects deduplicated paths from locations and common tool inputs', () => {
  const paths = extractFilePaths(
    {
      file_path: 'a.ts',
      grantRoot: '/tmp/root',
      changes: [{ path: 'b.ts' }, { path: 'a.ts' }],
      files: ['c.ts', { path: 'd.ts' }],
    },
    [{ path: 'e.ts' }, { path: 'a.ts' }],
  );
  assert.deepEqual(paths, [
    'e.ts',
    'a.ts',
    '/tmp/root',
    'b.ts',
    'c.ts',
    'd.ts',
  ]);
});

test('createMessageStream accumulates deltas and enforces the length cap', () => {
  const events: AgentEvent[] = [];
  const stream = createMessageStream((event) => events.push(event), 5);
  stream.append('m1', 'Hel');
  stream.append('m1', 'lo world');
  stream.append('m1', '');
  stream.set('m2', 'abcdef');
  assert.deepEqual(events, [
    { kind: 'message', id: 'm1', text: 'Hel' },
    { kind: 'message', id: 'm1', text: 'Hello' },
    { kind: 'message', id: 'm2', text: 'abcde' },
  ]);
});

test('resolveExecutable checks overrides, extraSearchDirs, and formats provider-specific errors', async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), 'sift-exec-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const bin = path.join(dir, 'fake-agent-alt');
  await writeFile(bin, '#!/bin/sh\nexit 0\n');
  await chmod(bin, 0o755);

  const spec = {
    id: 'fake',
    label: 'Fake Agent',
    binaries: ['fake-agent', 'fake-agent-alt'],
    extraSearchDirs: [dir],
    installHint: 'Install Fake Agent',
  };
  assert.equal(await resolveExecutable(spec), path.resolve(bin));

  const overrideBin = path.join(dir, 'override-agent');
  await writeFile(overrideBin, '#!/bin/sh\nexit 0\n');
  await chmod(overrideBin, 0o755);
  const prevOverride = process.env.SIFT_FAKE_PATH;
  process.env.SIFT_FAKE_PATH = overrideBin;
  t.after(() => {
    if (prevOverride === undefined) {
      delete process.env.SIFT_FAKE_PATH;
    } else {
      process.env.SIFT_FAKE_PATH = prevOverride;
    }
  });
  assert.equal(await resolveExecutable(spec), path.resolve(overrideBin));

  const missingSpec = {
    id: 'missing',
    label: 'Missing Agent',
    binaries: ['definitely-not-installed-sift-test'],
    installHint: 'Install Missing Agent',
  };
  await assert.rejects(
    resolveExecutable(missingSpec),
    /Missing Agent was not found\. Install Missing Agent, then restart Sift, or set SIFT_MISSING_PATH\./,
  );
});

test('createProviderRegistry exposes metadata, validates IDs, and formats choice errors', async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), 'sift-reg-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const bin = path.join(dir, 'alpha-cli');
  await writeFile(bin, '#!/bin/sh\nexit 0\n');
  await chmod(bin, 0o755);

  const alpha: ProviderAdapter<'alpha' | 'beta'> = {
    id: 'alpha',
    label: 'Alpha',
    transport: 'rpc',
    binaries: ['alpha-cli'],
    extraSearchDirs: [dir],
    installHint: 'Install Alpha',
    capabilities: { resume: true, approvals: true, streaming: true },
    async run() {},
  };
  const beta: ProviderAdapter<'alpha' | 'beta'> = {
    id: 'beta',
    label: 'Beta',
    transport: 'sdk',
    binaries: ['beta-cli-not-present'],
    installHint: 'Install Beta',
    capabilities: { resume: false, approvals: true, streaming: true },
    async run() {},
  };

  const registry = createProviderRegistry([alpha, beta]);
  assert.equal(registry.isProvider('alpha'), true);
  assert.equal(registry.isProvider('unknown'), false);
  assert.throws(
    () => registry.providerAdapter('unknown' as any),
    /Choose Alpha or Beta\./,
  );
  assert.equal(formatProviderChoice([]), 'No agent providers are configured.');
  assert.equal(formatProviderChoice(['A']), 'Choose A.');
  assert.equal(formatProviderChoice(['A', 'B']), 'Choose A or B.');
  assert.equal(formatProviderChoice(['A', 'B', 'C']), 'Choose A, B, or C.');

  const list = await registry.providers();
  assert.deepEqual(list, [
    {
      id: 'alpha',
      label: 'Alpha',
      transport: 'rpc',
      installHint: 'Install Alpha',
      available: true,
      capabilities: { resume: true, approvals: true, streaming: true },
    },
    {
      id: 'beta',
      label: 'Beta',
      transport: 'sdk',
      installHint: 'Install Beta',
      available: false,
      capabilities: { resume: false, approvals: true, streaming: true },
    },
  ]);
});

test('StdioRpc supports JSON-RPC 2.0, replyUnsupported, and cooperative cancel', async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), 'sift-rpc-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const script = path.join(dir, 'server.cjs');
  await writeFile(
    script,
    `#!${process.execPath}
const readline = require('node:readline');
const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\\n');
readline.createInterface({ input: process.stdin }).on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'ping') {
    send({ id: 99, method: 'unknown/interaction', params: {} });
    send({ id: msg.id, result: { ok: msg.jsonrpc === '2.0' } });
    return;
  }
  if (msg.id === 99 && msg.error) {
    send({ method: 'saw-error', params: { code: msg.error.code } });
  }
});
`,
  );
  await chmod(script, 0o755);

  const rpc = new StdioRpc(script, [], dir, {
    name: 'TestRpc',
    jsonrpc: '2.0',
  });
  const events: AgentEvent[] = [];
  let sawErrorCode = 0;
  let resolveSawError!: () => void;
  const sawError = new Promise<void>((resolve) => {
    resolveSawError = resolve;
  });
  rpc.onMessage = (message) => {
    if (message.id !== undefined) {
      rpc.replyUnsupported(message, (event) => events.push(event));
    } else if (message.method === 'saw-error') {
      sawErrorCode = message.params.code;
      resolveSawError();
    }
  };
  try {
    const res = await rpc.request('ping', {});
    assert.deepEqual(res, { ok: true });
    await sawError;
    assert.equal(sawErrorCode, -32601);
    assert.deepEqual(events, [
      {
        kind: 'activity',
        text: 'Unsupported agent interaction: unknown/interaction',
      },
    ]);
  } finally {
    await rpc.close();
  }
});
