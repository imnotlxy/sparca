import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";

const { modelIcon } = (
  await runnerImport("../src/model-icon.ts", { root: import.meta.dirname })
).module;

test("model icons follow the model family across providers", () => {
  const claude = modelIcon("anthropic/claude-opus-4");
  assert.ok(claude);
  assert.equal(modelIcon("openrouter/anthropic/claude-opus-4"), claude);
  assert.equal(modelIcon("gateway/alias", "Claude Sonnet 4"), claude);
  assert.equal(modelIcon("openai/claude-opus-4"), claude);
  assert.notEqual(modelIcon("openai/gpt-5"), claude);
  assert.equal(modelIcon("openai/unknown"), undefined);
  assert.equal(modelIcon("gateway/mygptmodel"), undefined);
});
