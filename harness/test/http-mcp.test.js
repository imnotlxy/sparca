import assert from "node:assert/strict";
import { createServer } from "node:http";
import { json } from "node:stream/consumers";
import { test } from "node:test";
import { McpManager } from "../src/mcp.js";
import { containerExec } from "../src/tools.js";

test("MCP resources use control plane HTTP without workspace credentials", async (t) => {
  const results = {
    initialize: {
      protocolVersion: "2025-06-18",
      capabilities: { resources: {} },
      serverInfo: { name: "fixture", version: "1" },
    },
    "resources/list": { resources: [{ uri: "test://doc", name: "doc" }] },
    "resources/read": {
      contents: [{ uri: "test://doc", text: "hello test-secret" }],
    },
  };
  const server = createServer(async (req, res) => {
    assert.equal(req.headers.authorization, undefined);
    assert.equal(req.headers["x-api-key"], undefined);
    if (req.method !== "POST") return res.writeHead(405).end();
    const { method, id } = await json(req);
    if (id === undefined) return res.writeHead(202).end();
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ jsonrpc: "2.0", id, result: results[method] }));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const endpoint = `http://127.0.0.1:${server.address().port}/mcp`;
  const manager = new McpManager();
  t.after(() => manager.close());
  const [mcp] = manager.load(
    [{ id: "fixture", name: "fixture", endpoint }],
    containerExec("fixture", [], ["test-secret"]),
  );
  await mcp.ready;
  const resource = (name, args) =>
    mcp.tools.find((x) => x.name.endsWith(name)).execute("", args);
  assert.match(
    (await resource("list_resources", {})).content[0].text,
    /test:\/\/doc/,
  );
  assert.match(
    (await resource("read_resource", { uri: "test://doc" })).content[0].text,
    /hello \[redacted\]/,
  );
});
