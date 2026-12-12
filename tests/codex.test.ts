import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, symlink } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { codex } from '../core/agents/codex';
import type { ProviderTurn } from '../core/agents/types';
import { writeFakeCodex } from './fake-codex';

async function fixture(t: TestContext, source: string, setup = '') {
  const cwd = await mkdtemp(path.join(tmpdir(), 'sift-codex-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const executable = path.join(cwd, 'codex');
  await writeFakeCodex(executable, source, setup);
  const turn: ProviderTurn = {
    cwd,
    executable,
    mode: 'ask',
    prompt: 'Explain',
    signal: new AbortController().signal,
    emit() {},
    async saveSession() {},
    async approve() {
      return false;
    },
  };
  return turn;
}

test('Codex starts and resumes threads, falls back when a saved thread is gone, and ignores unrelated turns', async (t) => {
  const turn = await fixture(
    t,
    `
    event('item/agentMessage/delta', { itemId: 'message-fixture', delta: 'Hel' });
    event('item/agentMessage/delta', { itemId: 'message-fixture', delta: 'lo' });
    event('item/agentMessage/delta', { threadId: 'unrelated', itemId: 'wrong', delta: 'Ignore me' });
    text('Hello'); complete();`,
    `globalThis.early = true;
    globalThis.onThread = r => { assert.equal(r.params.sandbox, 'read-only'); assert.equal(r.params.approvalPolicy, 'never'); };`,
  );
  let saved = '';
  const output: string[] = [];
  turn.saveSession = async (id) => {
    saved = id;
  };
  turn.emit = (event) => output.push(event.text);
  await codex.run(turn);
  assert.ok(saved);
  assert.ok(output.includes('Hello'));
  assert.ok(!output.includes('Ignore me'));
  const first = saved;
  await codex.run({ ...turn, sessionId: first });
  assert.equal(saved, first);

  const fallback = await fixture(
    t,
    `text('Fresh'); complete();`,
    `globalThis.failResume = true;`,
  );
  let recovered = '';
  fallback.saveSession = async (id) => {
    recovered = id;
  };
  await codex.run({ ...fallback, sessionId: 'stale-thread-id' });
  assert.ok(recovered && recovered !== 'stale-thread-id');
});

test('Apply auto-accepts in-checkout edits, blocks escapes/.git, and prompts for shell commands', async (t) => {
  const root = await mkdtemp(path.join(tmpdir(), 'sift-codex-escape-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const outside = path.join(root, 'outside');
  await mkdir(outside, { recursive: true });

  // Ask declines file changes and commands; Apply auto-accepts in-checkout file edits.
  const editTurn = await fixture(
    t,
    `
    send({ id: 900, method: 'item/fileChange/requestApproval', params: { threadId, turnId, changes: [{ path: 'src/app.ts' }] } });
    globalThis.onReply = response => { text(response.result.decision); complete(); };`,
  );
  let calls = 0;
  const output: string[] = [];
  editTurn.approve = async () => {
    calls++;
    return true;
  };
  editTurn.emit = (event) => output.push(event.text);
  await codex.run(editTurn);
  assert.equal(calls, 0);
  assert.ok(output.includes('decline'));

  output.length = 0;
  await codex.run({ ...editTurn, mode: 'apply' });
  assert.equal(calls, 0);
  assert.ok(output.includes('accept'));

  // Out-of-checkout, symlink escape, and .git edits are hard-blocked without prompting.
  await mkdir(path.join(editTurn.cwd, '.git'), { recursive: true });
  await symlink(outside, path.join(editTurn.cwd, 'escape-link'));
  for (const params of [
    { grantRoot: outside },
    { changes: [{ path: '../outside/pwn.ts' }] },
    { changes: [{ path: 'escape-link/pwn.ts' }] },
    { changes: [{ path: '.git/config' }] },
  ]) {
    const blockedTurn = await fixture(
      t,
      `
      send({ id: 901, method: 'item/fileChange/requestApproval', params: { threadId, turnId, ...${JSON.stringify(params)} } });
      globalThis.onReply = response => { text(response.result.decision); complete(); };`,
    );
    await mkdir(path.join(blockedTurn.cwd, '.git'), { recursive: true });
    await symlink(outside, path.join(blockedTurn.cwd, 'escape-link'));
    let asked = 0;
    const msgs: string[] = [];
    blockedTurn.approve = async () => {
      asked++;
      return true;
    };
    blockedTurn.emit = (event) => msgs.push(event.text);
    await codex.run({ ...blockedTurn, mode: 'apply' });
    assert.equal(asked, 0);
    assert.ok(msgs.includes('decline'));
  }

  // Shell commands always delegate to desktop approval in apply mode.
  const cmdTurn = await fixture(
    t,
    `
    send({ id: 902, method: 'item/commandExecution/requestApproval', params: { threadId, turnId, command: 'npm test' } });
    globalThis.onReply = response => { text(response.result.decision); complete(); };`,
  );
  let cmdCalls = 0;
  let receivedSignal: AbortSignal | undefined;
  const cmdOut: string[] = [];
  cmdTurn.approve = async (_req, signal) => {
    cmdCalls++;
    receivedSignal = signal;
    return true;
  };
  cmdTurn.emit = (event) => cmdOut.push(event.text);
  await codex.run({ ...cmdTurn, mode: 'apply' });
  assert.equal(cmdCalls, 1);
  assert.equal(receivedSignal, cmdTurn.signal);
  assert.ok(cmdOut.includes('accept'));
});

test('provider exit without completion rejects instead of reporting success', async (t) => {
  const turn = await fixture(t, "text('Partial'); process.exit(0);");
  await assert.rejects(codex.run(turn), /exited/);
});

test(
  'cancellation sends turn/interrupt and terminates unresponsive Codex cleanly',
  { timeout: 10000 },
  async (t) => {
    const interruptedFile = path.join(
      tmpdir(),
      `sift-codex-cancel-${Date.now()}`,
    );
    t.after(() => rm(interruptedFile, { force: true }));
    const cooperative = await fixture(
      t,
      "event('item/started', { item: { type: 'commandExecution', command: 'ready' } }); setInterval(() => {}, 1000);",
      `globalThis.onInterrupt = () => { fs.writeFileSync(${JSON.stringify(interruptedFile)}, 'interrupted'); complete('interrupted'); };`,
    );
    const controller = new AbortController();
    cooperative.emit = (event) => {
      if (event.text === 'ready') {
        controller.abort();
      }
    };
    await assert.rejects(
      codex.run({ ...cooperative, signal: controller.signal }),
      /cancelled|aborted|closed|exited/i,
    );
    assert.equal(await readFile(interruptedFile, 'utf8'), 'interrupted');

    const stuck = await fixture(
      t,
      "event('item/started', { item: { type: 'commandExecution', command: 'ready' } }); setInterval(() => {}, 1000);",
    );
    const stuckController = new AbortController();
    stuck.emit = (event) => {
      if (event.text === 'ready') {
        stuckController.abort();
      }
    };
    await assert.rejects(
      codex.run({ ...stuck, signal: stuckController.signal }),
      /cancelled|aborted|closed|exited/i,
    );
  },
);
