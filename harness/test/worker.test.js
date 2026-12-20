import assert from "node:assert/strict";
import { test } from "node:test";
import { Worker, call } from "../src/worker.js";

test("one worker reuses agents and routes overlapping calls and cancellation by run", async () => {
  const events = [];
  const sessions = [];
  const worker = new Worker(
    (message) => events.push(message),
    async (input, run, agents) => {
      if (!agents.has(input.agentId)) {
        const session = {
          turns: 0,
          dispose() {
            this.closed = true;
          },
        };
        agents.set(input.agentId, { session });
        sessions.push(session);
      }
      const { session } = agents.get(input.agentId);
      session.turns++;
      const { data } = await call("agent", "agent_list", {});
      run.send({ type: "delta", text: data });
    },
  );
  const start = (runId, agentId) =>
    worker.receive({ runId, prompt: { agentId } });
  const first = start("1", "parent");
  const second = start("2", "child");
  const [parent, child] = events;
  worker.receive({
    runId: "2",
    response: { id: child.event.id, data: "child" },
  });
  worker.receive({ runId: "1", cancel: true });
  await Promise.all([first, second]);
  worker.receive({
    runId: "1",
    response: { id: parent.event.id, data: "late" },
  });
  const third = start("3", "parent");
  worker.receive({
    runId: "3",
    response: { id: events.at(-1).event.id, data: "parent" },
  });
  await third;
  assert.deepEqual(
    events
      .filter((x) => x.event.type === "delta")
      .map((x) => [x.runId, x.event.text]),
    [
      ["2", "child"],
      ["3", "parent"],
    ],
  );
  assert.equal(events.filter((x) => x.event.type === "completed").length, 3);
  assert.deepEqual(
    sessions.map((x) => x.turns),
    [2, 1],
  );
  await worker.close();
  assert.ok(sessions.every((x) => x.closed));
});
