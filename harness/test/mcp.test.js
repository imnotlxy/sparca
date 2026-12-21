import assert from "node:assert/strict";
import { test } from "node:test";
import { forgeTools, mcpAuthHeaders } from "../src/mcp.js";

test("a combined push and PR submits one request with a single source branch", async () => {
  const calls = [];
  const tools = forgeTools(
    async (...args) => {
      calls.push(args);
      return { data: { status: "pending" } };
    },
    { clean: (s) => s },
  );
  const tool = tools.find((t) => t.name.endsWith("__push_and_create_pr"));
  const args = {
    forge: "github",
    repo: "owner/project",
    path: "/workspace/project",
    branch: "feature",
    base: "main",
    title: "New feature",
    body: "",
  };
  assert.deepEqual(tool.parameters.required, Object.keys(args));
  assert.equal(tool.parameters.properties.head, undefined);
  const result = await tool.execute("", args);
  assert.equal(result.details.review, true);
  assert.deepEqual(calls, [["forge", "push_and_create_pr", args]]);
});

test("MCP authentication defaults to Bearer and sends API keys without a prefix", () => {
  const token = "secret";
  assert.deepEqual(mcpAuthHeaders({ token }), {
    Authorization: "Bearer secret",
  });
  assert.deepEqual(mcpAuthHeaders({ token, tokenHeader: "x-api-key" }), {
    "x-api-key": token,
  });
  assert.deepEqual(mcpAuthHeaders({ tokenHeader: "x-api-key" }), {});
});
