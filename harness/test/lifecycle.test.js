import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { json } from "node:stream/consumers";
import { test } from "node:test";
import { randomUUID } from "node:crypto";

test("Pi keeps independent conversations on one workspace and discovers MCP once", async (t) => {
  const home = await mkdtemp(join(tmpdir(), "sparca-worker-"));
  t.after(() => rm(home, { recursive: true, force: true }));
  const provider = randomUUID();
  await writeFile(
    join(home, "auth.json"),
    JSON.stringify({ [provider]: { type: "api_key", key: "fixture" } }),
  );
  await writeFile(
    join(home, "podman"),
    `#!/bin/sh
if [ "$1" = exec ]; then
  shift 5
  exec "$@"
fi
cat >/dev/null
`,
    {
      mode: 0o700,
    },
  );
  const requests = [];
  const discovery = [];
  const firstPrompt = Promise.withResolvers();
  const cancelling = Promise.withResolvers();
  const server = createServer(async (req, res) => {
    if (req.method !== "POST") return res.writeHead(405).end();
    const body = await json(req);
    if (req.url === "/mcp") {
      if (body.id === undefined) return res.writeHead(202).end();
      await firstPrompt.promise;
      discovery.push(body.method);
      const result =
        body.method === "tools/call"
          ? { content: [{ type: "text", text: "greeting" }] }
          : body.method === "initialize"
            ? {
                protocolVersion: "2025-06-18",
                capabilities: { tools: {} },
                serverInfo: { name: "test", version: "1" },
              }
            : {
                tools: [
                  {
                    name: "hello",
                    description: "Greetings",
                    inputSchema: { type: "object", properties: {} },
                  },
                ],
              };
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(JSON.stringify({ jsonrpc: "2.0", id: body.id, result }));
    }
    firstPrompt.resolve();
    requests.push(body);
    if (body.messages.at(-1).content?.[0]?.text === "interrupt") {
      cancelling.resolve();
      return;
    }
    res.writeHead(200, { "content-type": "text/event-stream" });
    const chunk = {
      id: "chatcmpl-test",
      object: "chat.completion.chunk",
      model: "test",
      choices: [
        {
          index: 0,
          delta: { role: "assistant", content: "ok" },
          finish_reason: "stop",
        },
      ],
    };
    const listAgents = body.messages.at(-1).content?.[0]?.text === "list";
    if (requests.length === 1 || listAgents)
      chunk.choices[0] = {
        index: 0,
        delta: {
          role: "assistant",
          tool_calls: [
            {
              index: 0,
              id: "call_1",
              type: "function",
              function: {
                name: listAgents ? "agent_list" : "codemode",
                arguments: listAgents
                  ? "{}"
                  : JSON.stringify({
                      code: "return await tools.mcp__fixture__hello({})",
                    }),
              },
            },
          ],
        },
        finish_reason: "tool_calls",
      };
    res.end(`data: ${JSON.stringify(chunk)}\n\ndata: [DONE]\n\n`);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const endpoint = `http://127.0.0.1:${server.address().port}`;
  const child = spawn(process.execPath, ["src/index.js"], {
    cwd: new URL("../", import.meta.url),
    env: {
      PATH: `${home}:${process.env.PATH}`,
      PI_CODING_AGENT_DIR: home,
      HOME: home,
    },
    stdio: ["pipe", "pipe", "inherit"],
  });
  t.after(() => child.kill());
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  const prompt = async (agentId, text) => {
    const runId = randomUUID();
    const input = {
      agentId,
      text,
      home: join(home, agentId),
      container: "fixture",
      model: `${provider}/test`,
      level: "off",
      services: [
        {
          id: provider,
          kind: "providers",
          name: "mock",
          endpoint,
          models: [{ name: "test", levels: ["off"] }],
        },
      ],
      mcp: [{ name: "fixture", id: "fixture", endpoint: endpoint + "/mcp" }],
      skills: [],
      forges: [{ id: "github", endpoint: "https://github.com" }],
      files: [],
      redact: [],
      repositories: [],
      variables: [],
    };
    child.stdin.write(JSON.stringify({ runId, prompt: input }) + "\n");
    if (text === "interrupt") {
      await cancelling.promise;
      child.stdin.write(JSON.stringify({ runId, cancel: true }) + "\n");
    }
    let answer = "";
    let steer = text === "list";
    while (true) {
      const { runId: id, event } = JSON.parse((await lines.next()).value);
      assert.equal(id, runId);
      assert.notEqual(event.name, "mcp");
      if (event.type === "steer") {
        const data = steer ? { text: "change course", files: [] } : null;
        steer = false;
        child.stdin.write(
          JSON.stringify({ runId, response: { id: event.id, data } }) + "\n",
        );
      }
      if (event.type === "agent") {
        child.stdin.write(
          JSON.stringify({
            runId,
            response: { id: event.id, data: { name: "peer" } },
          }) + "\n",
        );
      }
      if (event.type === "delta") answer += event.text;
      if (event.type === "completed") {
        assert.equal(event.error, undefined);
        assert.equal(answer, text === "interrupt" ? "" : "ok");
        break;
      }
    }
  };
  await prompt("parent", "one");
  await prompt("child", "two");
  await prompt("parent", "three");
  assert.deepEqual(discovery, ["initialize", "tools/list", "tools/call"]);
  assert.match(JSON.stringify(requests[1].messages.at(-1)), /greeting/);
  for (const req of requests) {
    assert.ok(req.tools.some((t) => t.function.name === "codemode"));
    assert.ok(req.tools.some((t) => t.function.name === "mcp__Sparca__push"));
    assert.ok(
      !req.tools.some((t) => t.function.name.startsWith("mcp__fixture")),
    );
  }
  assert.deepEqual(
    requests
      .slice(1)
      .map(({ messages }) =>
        messages.filter((m) => m.role === "user").map((m) => m.content[0].text),
      ),
    [["one"], ["two"], ["one", "three"]],
  );
  await prompt("parent", "interrupt");
  await prompt("parent", "list");
  assert.match(JSON.stringify(requests.at(-1).messages.at(-2)), /peer/);
  assert.equal(
    requests.at(-1).messages.at(-1).content[0].text,
    "change course",
  );
  assert.deepEqual(discovery, ["initialize", "tools/list", "tools/call"]);
  child.stdin.end();
  assert.equal((await once(child, "exit"))[0], 0);
});
