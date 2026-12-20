import { AsyncLocalStorage } from "node:async_hooks";

const current = new AsyncLocalStorage();

export function call(type, action, args) {
  const run = current.getStore();
  run.signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    const id = ++run.sequence;
    run.pending.set(id, { resolve, reject });
    run.send({ type, id, action, args });
  });
}

export class Worker {
  agents = new Map();
  runs = new Map();

  constructor(send, execute) {
    this.send = send;
    this.execute = execute;
  }

  receive({ runId, prompt, response, cancel }) {
    if (prompt) {
      const controller = new AbortController();
      const run = {
        controller,
        signal: controller.signal,
        sequence: 0,
        pending: new Map(),
        send: (event) => this.send({ runId, event }),
      };
      this.runs.set(runId, run);
      run.done = current.run(run, async () => {
        let error;
        try {
          await this.execute(prompt, run, this.agents);
        } catch (cause) {
          if (!run.signal.aborted) error = cause.message;
        } finally {
          this.runs.delete(runId);
          run.send({ type: "completed", error });
        }
      });
      return run.done;
    }
    const run = this.runs.get(runId);
    if (!run) return;
    if (cancel) {
      run.controller.abort();
      for (const rpc of run.pending.values()) rpc.reject(run.signal.reason);
      run.pending.clear();
      return run.done;
    }
    run.pending.get(response.id)?.resolve(response);
    run.pending.delete(response.id);
  }

  async close() {
    await Promise.all(
      Array.from(this.runs.keys(), (runId) =>
        this.receive({ runId, cancel: true }),
      ),
    );
    for (const { session } of this.agents.values()) session.dispose();
    this.agents.clear();
  }
}
