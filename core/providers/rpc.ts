import { createInterface } from 'node:readline';
import type { AgentEvent } from '../types';
import { processLifetime, spawnProvider } from './process';

export type JsonPrimitive = string | number | boolean | null;
export type JsonValue = JsonPrimitive | JsonObject | readonly JsonValue[];
export type JsonObject = { readonly [key: string]: JsonValue | undefined };

export type RpcMessage = {
  jsonrpc?: '2.0';
  id?: number | string;
  method?: string;
  params?: any;
  result?: any;
  error?: { code?: number; message?: string };
};

export type StdioRpcOptions = {
  name: string;
  jsonrpc?: '2.0';
  defaultTimeoutMs?: number;
};

// JSONL JSON-RPC over stdio. All pending requests fail when the child dies;
// stdout noise must never become assistant output.
export class StdioRpc {
  private serial = 0;
  private pending = new Map<
    number,
    {
      resolve(value: any): void;
      reject(error: Error): void;
      timer?: NodeJS.Timeout;
    }
  >();
  private child;
  private life;
  private lines;
  private failure?: Error;
  private stderr = '';
  private name: string;
  private jsonrpc?: '2.0';
  private defaultTimeoutMs: number;
  private cancelTimer?: NodeJS.Timeout;
  onMessage: (message: RpcMessage) => void = () => {};
  onFailure: (error: Error) => void = () => {};

  constructor(
    command: string,
    args: string[],
    cwd: string,
    options: StdioRpcOptions,
  ) {
    this.name = options.name;
    this.jsonrpc = options.jsonrpc;
    this.defaultTimeoutMs = options.defaultTimeoutMs ?? 60_000;
    this.child = spawnProvider(command, args, cwd);
    this.life = processLifetime(this.child);
    this.lines = createInterface({
      input: this.child.stdout,
      crlfDelay: Infinity,
    });
    this.child.stderr.on('data', (data) => {
      this.stderr = (this.stderr + data).slice(-8000);
    });
    this.child.on('error', (error) => this.fail(error));
    this.child.stdin.on('error', (error) => this.fail(error));
    this.child.once('close', (code) =>
      this.fail(
        new Error(`${this.name} exited (${code}). ${this.stderr}`.trim()),
      ),
    );
    this.lines.on('line', (line) => {
      try {
        if (!line) {
          return;
        }
        if (line.length > 8_000_000) {
          throw new Error(`${this.name} sent an oversized protocol message.`);
        }
        const message: RpcMessage = JSON.parse(line);
        if (!message || typeof message !== 'object') {
          throw new Error(`Invalid ${this.name} protocol message.`);
        }
        if (message.method) {
          this.onMessage(message);
        } else if (typeof message.id === 'number') {
          const request = this.pending.get(message.id);
          if (!request) {
            return;
          }
          this.pending.delete(message.id);
          if (request.timer) {
            clearTimeout(request.timer);
          }
          if (message.error) {
            request.reject(
              new Error(
                message.error.message || `${this.name} request failed.`,
              ),
            );
          } else {
            request.resolve(message.result);
          }
        }
      } catch (error) {
        this.fail(error instanceof Error ? error : new Error(String(error)));
      }
    });
  }

  get failed() {
    return Boolean(this.failure);
  }

  private fail(error: Error) {
    if (this.failure) {
      return;
    }
    this.failure = error;
    if (this.cancelTimer) {
      clearTimeout(this.cancelTimer);
      this.cancelTimer = undefined;
    }
    for (const request of this.pending.values()) {
      if (request.timer) {
        clearTimeout(request.timer);
      }
      request.reject(error);
    }
    this.pending.clear();
    this.onFailure(error);
  }

  send(message: RpcMessage) {
    if (this.failure) {
      throw this.failure;
    }
    const payload =
      this.jsonrpc && !message.jsonrpc
        ? { jsonrpc: this.jsonrpc, ...message }
        : message;
    this.child.stdin.write(JSON.stringify(payload) + '\n');
  }

  reply(id: number | string | undefined, result: JsonValue) {
    if (id === undefined) {
      return;
    }
    try {
      this.send({ id, result });
    } catch {
      /* cancellation/exit owns the failure */
    }
  }

  replyError(id: number | string | undefined, code: number, message: string) {
    if (id === undefined) {
      return;
    }
    try {
      this.send({ id, error: { code, message } });
    } catch {
      /* cancellation/exit owns the failure */
    }
  }

  // Unknown server-initiated interactions fail closed instead of hanging the turn.
  replyUnsupported(message: RpcMessage, emit: (event: AgentEvent) => void) {
    this.replyError(
      message.id,
      -32601,
      'Sift does not support this interaction.',
    );
    emit({
      kind: 'activity',
      text: `Unsupported agent interaction: ${message.method}`,
    });
  }

  cancelWithGrace(
    sendCancel?: () => void,
    graceMs = 250,
    reason = new Error('Agent cancelled.'),
  ) {
    if (sendCancel) {
      try {
        sendCancel();
      } catch {
        /* process may already be closing */
      }
      if (this.cancelTimer) {
        clearTimeout(this.cancelTimer);
      }
      this.cancelTimer = setTimeout(() => {
        this.cancelTimer = undefined;
        void this.close(reason);
      }, graceMs);
      return;
    }
    void this.close(reason);
  }

  request(
    method: string,
    params: JsonObject,
    timeoutMs = this.defaultTimeoutMs,
  ): Promise<any> {
    if (this.failure) {
      return Promise.reject(this.failure);
    }
    const id = ++this.serial;
    return new Promise((resolve, reject) => {
      const timer =
        timeoutMs > 0
          ? setTimeout(() => {
              this.pending.delete(id);
              reject(
                new Error(
                  `${this.name} did not respond to ${method} within ${Math.round(timeoutMs / 1000)} seconds.`,
                ),
              );
            }, timeoutMs)
          : undefined;
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.send({ id, method, params });
      } catch (error) {
        this.pending.delete(id);
        if (timer) {
          clearTimeout(timer);
        }
        reject(error);
      }
    });
  }

  async close(reason = new Error(`${this.name} connection closed.`)) {
    if (this.cancelTimer) {
      clearTimeout(this.cancelTimer);
      this.cancelTimer = undefined;
    }
    this.fail(reason);
    await this.life.stop();
    this.lines.close();
  }
}
