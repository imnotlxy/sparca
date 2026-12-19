import test from "node:test";
import assert from "node:assert/strict";
import { generateTitle } from "../src/generation.js";

test("titles use the selected model without tools, history or reasoning output", async () => {
  const model = { id: "test" };
  const runtime = {
    async completeSimple(selected, context) {
      assert.equal(selected, model);
      assert.equal(context.tools, undefined);
      assert.deepEqual(
        context.messages.map((m) => m.content),
        ["修复登录"],
      );
      return {
        stopReason: "stop",
        content: [
          { type: "thinking", thinking: "private" },
          { type: "text", text: " 修复登录\n" },
        ],
      };
    },
  };
  const events = [];
  await generateTitle(runtime, model, { text: "修复登录", files: [] }, (e) =>
    events.push(e),
  );
  assert.deepEqual(events, [{ type: "session_name", name: "修复登录" }]);
});

test("failed title generation falls back to the uploaded filename", async () => {
  const runtime = {
    async completeSimple() {
      return { stopReason: "error", content: [] };
    },
  };
  const events = [];
  await generateTitle(
    runtime,
    {},
    { text: "", files: [{ name: "report.csv" }] },
    (e) => events.push(e),
  );
  assert.deepEqual(events, [{ type: "session_name", name: "report.csv" }]);
});
