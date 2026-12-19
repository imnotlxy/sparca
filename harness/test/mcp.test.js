import assert from "node:assert/strict";
import { test } from "node:test";
import { mcpAuthHeaders } from "../src/mcp.js";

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
