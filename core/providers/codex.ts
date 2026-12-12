import { CLIENT_INFO, type ProviderAdapter, type ProviderTurn } from './types';
import { StdioRpc, type RpcMessage } from './rpc';
import { checkWritablePaths, extractFilePaths } from './paths';
import { createMessageStream } from './stream';

export const codex: ProviderAdapter<'codex'> = {
  id: 'codex',
  label: 'Codex',
  transport: 'app-server',
  binaries: ['codex'],
  extraSearchDirs: [
    '/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS',
  ],
  installHint: 'Install its CLI',
  capabilities: { resume: true, approvals: true, streaming: true },
  run: runCodex,
};

async function runCodex(turn: ProviderTurn) {
  turn.signal.throwIfAborted();
  const rpc = new StdioRpc(turn.executable, ['app-server'], turn.cwd, {
    name: codex.label,
  });
  let threadId: string | undefined;
  let turnId: string | undefined;
  let starting = false;
  const early: RpcMessage[] = [];
  let resolveDone!: () => void;
  let rejectDone!: (error: Error) => void;
  const done = new Promise<void>((resolve, reject) => {
    resolveDone = resolve;
    rejectDone = reject;
  });
  // A child can fail while we are still awaiting initialization.
  void done.catch(() => {});
  const stream = createMessageStream(turn.emit);
  rpc.onFailure = rejectDone;

  const handleFileChangeApproval = async (message: RpcMessage) => {
    const p = message.params || {};
    const paths = [
      ...extractFilePaths(p),
      ...(typeof p.cwd === 'string' && p.cwd ? [p.cwd] : []),
    ];
    if (paths.length) {
      const check = await checkWritablePaths(turn.cwd, paths);
      if (!check.ok) {
        turn.emit({
          kind: 'activity',
          text: `Blocked edit outside checkout: ${check.blockedPath}`,
        });
        rpc.reply(message.id, { decision: 'decline' });
        return;
      }
    }
    rpc.reply(message.id, { decision: 'accept' });
  };

  rpc.onMessage = (message) => {
    const p = message.params || {};
    if (starting && !turnId) {
      if (early.length > 1000) {
        throw new Error('Too many Codex events before turn startup.');
      }
      early.push(message);
      return;
    }
    if (message.id !== undefined) {
      const supported =
        message.method === 'item/commandExecution/requestApproval' ||
        message.method === 'item/fileChange/requestApproval';
      if (!supported) {
        rpc.replyUnsupported(message, turn.emit);
      } else if (
        turn.mode !== 'apply' ||
        p.threadId !== threadId ||
        (turnId && p.turnId !== turnId)
      ) {
        rpc.reply(message.id, { decision: 'decline' });
      } else if (message.method === 'item/fileChange/requestApproval') {
        void handleFileChangeApproval(message).catch(() =>
          rpc.reply(message.id, { decision: 'decline' }),
        );
      } else {
        void turn
          .approve(
            {
              title: 'Allow command?',
              detail:
                [
                  p.command,
                  p.reason,
                  p.cwd,
                  p.grantRoot,
                  p.networkApprovalContext &&
                    JSON.stringify(p.networkApprovalContext),
                ]
                  .filter(Boolean)
                  .join('\n') || JSON.stringify(p),
            },
            turn.signal,
          )
          .then(
            (allow) =>
              rpc.reply(message.id, {
                decision: allow ? 'accept' : 'decline',
              }),
            () => rpc.reply(message.id, { decision: 'decline' }),
          );
      }
      return;
    }
    const eventTurn = p.turn?.id || p.turnId;
    if (
      !turnId ||
      !threadId ||
      p.threadId !== threadId ||
      (eventTurn && eventTurn !== turnId)
    ) {
      return;
    }
    if (message.method === 'item/agentMessage/delta') {
      stream.append(p.itemId, p.delta);
    }
    if (
      message.method === 'item/completed' &&
      p.item?.type === 'agentMessage'
    ) {
      stream.set(p.item.id, p.item.text);
    }
    if (
      message.method === 'item/started' &&
      p.item?.type === 'commandExecution'
    ) {
      turn.emit({ kind: 'activity', text: p.item.command });
    }
    if (message.method === 'item/completed' && p.item?.type === 'fileChange') {
      turn.emit({
        kind: 'activity',
        text: `Updated ${(p.item.changes || []).map((c: any) => c.path).join(', ')}`,
      });
    }
    if (message.method === 'error') {
      turn.emit({
        kind: p.willRetry ? 'activity' : 'error',
        text: p.error?.message || 'Codex failed.',
      });
    }
    if (message.method === 'turn/completed') {
      if (p.turn?.status === 'completed') {
        resolveDone();
      } else if (
        turn.signal.aborted ||
        p.turn?.status === 'interrupted' ||
        p.turn?.status === 'cancelled'
      ) {
        rejectDone(new Error('Agent cancelled.'));
      } else {
        rejectDone(
          new Error(
            p.turn?.error?.message ||
              `Codex turn ${p.turn?.status || 'did not complete'}.`,
          ),
        );
      }
    }
  };

  const abort = () => {
    if (threadId && turnId) {
      const currentThread = threadId;
      const currentTurn = turnId;
      rpc.cancelWithGrace(() =>
        rpc.send({
          method: 'turn/interrupt',
          params: { threadId: currentThread, turnId: currentTurn },
        }),
      );
      return;
    }
    rpc.cancelWithGrace();
  };
  turn.signal.addEventListener('abort', abort, { once: true });

  try {
    await rpc.request('initialize', { clientInfo: CLIENT_INFO });
    rpc.send({ method: 'initialized', params: {} });
    const threadParams = {
      cwd: turn.cwd,
      approvalPolicy: turn.mode === 'ask' ? 'never' : 'on-request',
      approvalsReviewer: 'user',
      sandbox: turn.mode === 'ask' ? 'read-only' : 'workspace-write',
    };
    if (turn.sessionId) {
      try {
        const resumed = await rpc.request('thread/resume', {
          threadId: turn.sessionId,
          ...threadParams,
        });
        threadId = resumed?.thread?.id || turn.sessionId;
      } catch (error) {
        if (turn.signal.aborted || rpc.failed) {
          throw error;
        }
        // Saved session may no longer exist on the server; start a fresh one.
        threadId = undefined;
      }
    }
    if (!threadId) {
      const startedThread = await rpc.request('thread/start', threadParams);
      threadId = startedThread?.thread?.id;
    }
    if (!threadId) {
      throw new Error('Codex did not return a conversation ID.');
    }
    await turn.saveSession(threadId);
    turn.signal.throwIfAborted();
    starting = true;
    const started = await rpc.request('turn/start', {
      threadId,
      input: [{ type: 'text', text: turn.prompt }],
    });
    turnId = started?.turn?.id;
    starting = false;
    if (!turnId) {
      throw new Error('Codex did not return a turn ID.');
    }
    for (const message of early.splice(0)) {
      rpc.onMessage(message);
    }
    await done;
  } finally {
    turn.signal.removeEventListener('abort', abort);
    await rpc.close();
  }
}
