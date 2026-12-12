import { CLIENT_INFO, type ProviderAdapter, type ProviderTurn } from './types';
import { StdioRpc, type RpcMessage } from './rpc';
import { checkWritablePaths, extractFilePaths } from './paths';
import { createMessageStream } from './stream';

// Safety cap on events buffered while awaiting the turn/start response with turnId.
const MAX_EARLY_EVENTS = 1000;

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
  let awaitingTurnStart = false;
  const earlyEvents: RpcMessage[] = [];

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
    const params = message.params || {};
    const paths = [
      ...extractFilePaths(params),
      ...(typeof params.cwd === 'string' && params.cwd ? [params.cwd] : []),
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

  const handleCommandApproval = async (message: RpcMessage) => {
    const params = message.params || {};
    const detail =
      [
        params.command,
        params.reason,
        params.cwd,
        params.grantRoot,
        params.networkApprovalContext &&
          JSON.stringify(params.networkApprovalContext),
      ]
        .filter(Boolean)
        .join('\n') || JSON.stringify(params);

    const allow = await turn.approve(
      { title: 'Allow command?', detail },
      turn.signal,
    );
    rpc.reply(message.id, { decision: allow ? 'accept' : 'decline' });
  };

  rpc.onMessage = (message) => {
    const params = message.params || {};

    if (awaitingTurnStart && !turnId) {
      if (earlyEvents.length >= MAX_EARLY_EVENTS) {
        throw new Error('Too many Codex events before turn startup.');
      }
      earlyEvents.push(message);
      return;
    }

    // Server-initiated JSON-RPC requests carry an id and block Codex until Sift replies.
    if (message.id !== undefined) {
      const requestAllowed =
        turn.mode === 'apply' &&
        params.threadId === threadId &&
        (!turnId || params.turnId === turnId);

      switch (message.method) {
        case 'item/fileChange/requestApproval':
          if (!requestAllowed) {
            rpc.reply(message.id, { decision: 'decline' });
            return;
          }
          void handleFileChangeApproval(message).catch(() =>
            rpc.reply(message.id, { decision: 'decline' }),
          );
          return;

        case 'item/commandExecution/requestApproval':
          if (!requestAllowed) {
            rpc.reply(message.id, { decision: 'decline' });
            return;
          }
          void handleCommandApproval(message).catch(() =>
            rpc.reply(message.id, { decision: 'decline' }),
          );
          return;

        default:
          rpc.replyUnsupported(message, turn.emit);
          return;
      }
    }

    // One-way JSON-RPC notifications have no id; ignore unrelated or unhandled events.
    const eventTurnId = params.turn?.id || params.turnId;
    if (
      !turnId ||
      !threadId ||
      params.threadId !== threadId ||
      (eventTurnId && eventTurnId !== turnId)
    ) {
      return;
    }

    switch (message.method) {
      case 'item/agentMessage/delta':
        stream.append(params.itemId, params.delta);
        break;

      case 'item/started':
        if (params.item?.type === 'commandExecution') {
          turn.emit({ kind: 'activity', text: params.item.command });
        }
        break;

      case 'item/completed':
        if (params.item?.type === 'agentMessage') {
          stream.set(params.item.id, params.item.text);
        } else if (params.item?.type === 'fileChange') {
          const updatedPaths = (params.item.changes || [])
            .map((change: { path?: string }) => change.path)
            .join(', ');
          turn.emit({
            kind: 'activity',
            text: `Updated ${updatedPaths}`,
          });
        }
        break;

      case 'error':
        turn.emit({
          kind: params.willRetry ? 'activity' : 'error',
          text: params.error?.message || 'Codex failed.',
        });
        break;

      case 'turn/completed':
        if (params.turn?.status === 'completed') {
          resolveDone();
        } else if (
          turn.signal.aborted ||
          params.turn?.status === 'interrupted' ||
          params.turn?.status === 'cancelled'
        ) {
          rejectDone(new Error('Agent cancelled.'));
        } else {
          rejectDone(
            new Error(
              params.turn?.error?.message ||
                `Codex turn ${params.turn?.status || 'did not complete'}.`,
            ),
          );
        }
        break;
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

    awaitingTurnStart = true;
    const startedTurn = await rpc.request('turn/start', {
      threadId,
      input: [{ type: 'text', text: turn.prompt }],
    });
    turnId = startedTurn?.turn?.id;
    awaitingTurnStart = false;

    if (!turnId) {
      throw new Error('Codex did not return a turn ID.');
    }

    for (const message of earlyEvents.splice(0)) {
      rpc.onMessage(message);
    }

    await done;
  } finally {
    turn.signal.removeEventListener('abort', abort);
    await rpc.close();
  }
}
