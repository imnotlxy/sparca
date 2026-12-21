import assert from "node:assert/strict";
import { test } from "node:test";
import { promptTools } from "../src/tools.js";

test("prompt writes go through review without a connected forge", async () => {
  const args = { scope: "environment", content: "Use npm." };
  const tools = promptTools(async (...call) => {
    assert.deepEqual(call, ["prompt", "edit_instructions", args]);
    return { data: { status: "pending" } };
  });
  const edit = tools.find((tool) => tool.name === "edit_instructions");
  const result = await edit.execute("", args);
  assert.equal(result.details.review, true);
  assert.equal(JSON.parse(result.content[0].text).status, "pending");
  for (const tool of tools) {
    assert.ok(tool.parameters.required.includes("scope"));
    assert.equal(tool.parameters.properties.tokenRef, undefined);
  }
});
