import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import {
  limitMcpContent,
  toMcpModelContent,
  createMcpToolName,
  McpClient,
  StdioTransport,
  StreamableHttpTransport,
} from "@earendil-works/pi-mcp";
import { saveOutput } from "./tools.js";

async function isolatedHttp() {
  const { createInterface } = await import("node:readline");
  const tls = await import("node:tls");
  const send = (event) => process.stdout.write(JSON.stringify(event) + "\n");
  const requests = new Map();
  async function request({ id, url, method, headers, body }) {
    const abort = new AbortController();
    requests.set(id, abort);
    try {
      const response = await fetch(url, {
        method,
        headers,
        body,
        signal: abort.signal,
        redirect: "error",
      });
      send({ id, status: response.status, headers: [...response.headers] });
      if (response.body)
        for await (const chunk of response.body)
          send({ id, data: Buffer.from(chunk).toString("base64") });
      send({ id, done: true });
    } catch {
      send({ id, error: true });
    } finally {
      requests.delete(id);
    }
  }
  for await (const line of createInterface({ input: process.stdin })) {
    const event = JSON.parse(line);
    if (event.ca) tls.setDefaultCACertificates([event.ca]);
    else if (event.cancel) requests.get(event.cancel)?.abort();
    else void request(event);
  }
  for (const req of requests.values()) req.abort();
}

function bridge(input) {
  const image =
    "docker.io/library/node@sha256:deb5d6677935319519001805859a80efb24b45a7e9e291f574809f3b938eba6f";
  const child = spawn(
    "podman",
    [
      "run",
      "--privileged",
      "--rm",
      "-i",
      "--name",
      `${input.container}-mcp-${input.runId}`,
      `--network=container:${input.container}`,
      "--http-proxy=false",
      ...input.networkEnv,
      "--log-driver=none",
      "--entrypoint",
      "node",
      image,
      "--use-env-proxy",
      "-e",
      `(${isolatedHttp})()`,
    ],
    { stdio: ["pipe", "pipe", "ignore"] },
  );
  const pending = new Map();
  let sequence = 0;
  function send(message) {
    child.stdin.write(JSON.stringify(message) + "\n");
  }
  function disconnected() {
    for (const req of pending.values())
      req.fail(Error("MCP network helper stopped"));
    pending.clear();
  }
  child.on("error", disconnected);
  child.stdin.on("error", disconnected);
  const closed = new Promise((resolve) =>
    child.once("close", () => {
      disconnected();
      resolve();
    }),
  );
  createInterface({ input: child.stdout }).on("line", (line) => {
    const event = JSON.parse(line);
    pending.get(event.id)?.receive(event);
  });
  if (input.ca) send({ ca: input.ca });
  return {
    close() {
      child.stdin.end();
      return closed;
    },
    fetch: (url, { method, body, headers, signal }) =>
      new Promise((resolve, reject) => {
        const id = ++sequence;
        let stream;
        function finish() {
          signal?.removeEventListener("abort", cancel);
          pending.delete(id);
        }
        function fail(error) {
          finish();
          if (stream) stream.error(error);
          else reject(error);
        }
        function cancel() {
          if (pending.has(id)) send({ cancel: id });
          fail(Error("MCP request cancelled"));
        }
        pending.set(id, {
          fail,
          receive(event) {
            if (event.error) return fail(Error("MCP HTTP request failed"));
            if (event.status) {
              const body = [204, 205, 304].includes(event.status)
                ? null
                : new ReadableStream({
                    start(c) {
                      stream = c;
                    },
                    cancel,
                  });
              resolve(
                new Response(body, {
                  status: event.status,
                  headers: event.headers,
                }),
              );
            } else if (event.data)
              stream.enqueue(Buffer.from(event.data, "base64"));
            else if (event.done) {
              finish();
              stream?.close();
            }
          },
        });
        if (signal?.aborted) return cancel();
        signal?.addEventListener("abort", cancel);
        send({
          id,
          url: String(url),
          method,
          body,
          headers: [...new Headers(headers)],
        });
      }),
  };
}

function forgeTools(call) {
  const fields = {
    forge: { type: "string", description: "Connected instance ID" },
    repo: { type: "string", description: "owner/repository" },
    number: { type: "integer", minimum: 1 },
    title: { type: "string" },
    body: { type: "string" },
    base: { type: "string" },
    head: { type: "string" },
    path: { type: "string", description: "Absolute checkout path" },
    branch: { type: "string", description: "Destination branch" },
  };
  const actions = {
    create_issue: ["title", "body"],
    create_pr: ["title", "body", "head", "base"],
    comment_issue: ["number", "body"],
    comment_pr: ["number", "body"],
    push: ["path", "branch"],
    attach_issue: ["number"],
    attach_pr: ["number"],
  };
  return {
    listTools: () =>
      Object.entries(actions).map(([name, args]) => {
        const required = ["forge", "repo", ...args];
        return {
          name,
          description:
            name === "push"
              ? "Push current HEAD without force"
              : name.startsWith("attach")
                ? "Read and attach to session sidebar"
                : name.replaceAll("_", " "),
          inputSchema: {
            type: "object",
            required,
            properties: Object.fromEntries(required.map((k) => [k, fields[k]])),
            additionalProperties: false,
          },
        };
      }),
    async callTool(name, args) {
      const result = await call("forge", name, args);
      return {
        isError: !!result.error,
        content: [
          { type: "text", text: result.error || JSON.stringify(result.data) },
        ],
      };
    },
  };
}

function resourceTools(client) {
  return [
    {
      name: "read_resource",
      description: "Read an MCP resource by URI.",
      inputSchema: {
        type: "object",
        properties: { uri: { type: "string" } },
        required: ["uri"],
      },
      async invoke({ uri }, signal) {
        const { contents } = await client.readResource(uri, { signal });
        return {
          content: contents.map((resource) => ({ type: "resource", resource })),
        };
      },
    },
    ...[
      [
        "list_resources",
        "List available MCP resources.",
        (signal) => client.listResources({ signal }),
      ],
      [
        "list_resource_templates",
        "List MCP resource URI templates.",
        (signal) => client.listResourceTemplates({ signal }),
      ],
    ].map(([name, description, list]) => ({
      name,
      description,
      inputSchema: { type: "object", properties: {} },
      async invoke(_, signal) {
        return {
          content: [{ type: "text", text: JSON.stringify(await list(signal)) }],
        };
      },
    })),
  ];
}

export function mcpAuthHeaders({ token, tokenHeader }) {
  if (!token) return {};
  return tokenHeader === "x-api-key"
    ? { "x-api-key": token }
    : { Authorization: `Bearer ${token}` };
}

export async function connectMcp(input, send, call, exec) {
  const clients = [];
  let http;
  const clean = (text) =>
    input.redact.reduce((s, key) => s.replaceAll(key, "[redacted]"), text);
  const names = new Set();
  const tools = [];
  const servers = [...input.mcp];
  const builtin = { id: "sparca", name: "Sparca" };
  if (input.forges.length) servers.push(builtin);
  await Promise.all(
    servers.map(async (server) => {
      const { endpoint, token } = server;
      const client =
        server === builtin
          ? forgeTools(call)
          : new McpClient({
              name: "sparca",
              version: "1",
              requestTimeoutMs: Infinity,
            });
      const id = `mcp_${server.id}`;
      send({ type: "tool", name: "mcp", title: `MCP: ${server.name}`, id });
      try {
        let transport;
        if (server !== builtin) {
          if (/^https?:\/\//.test(endpoint)) {
            http ??= bridge(input);
            transport = new StreamableHttpTransport({
              url: endpoint,
              fetch: http.fetch,
              headers: mcpAuthHeaders(server),
            });
          } else {
            const env = Object.fromEntries(
              ["CONTAINER_HOST", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"]
                .filter((k) => process.env[k])
                .map((k) => [k, process.env[k]]),
            );
            transport = new StdioTransport({
              command: "podman",
              args: [
                "exec",
                "-i",
                "-w",
                "/workspace",
                input.container,
                "sh",
                "-c",
                endpoint,
              ],
              env,
              inheritEnv: false,
            });
          }
          await client.connect(transport);
        }
        const registered = [];
        const resources = client.serverCapabilities?.resources
          ? resourceTools(client)
          : [];
        const remote =
          server === builtin || client.serverCapabilities?.tools
            ? await client.listTools()
            : [];
        let readResourceTool;
        for (const tool of [...resources, ...remote]) {
          if (token && JSON.stringify(tool).includes(token))
            throw Error("MCP tool metadata contains a credential");
          const name = createMcpToolName(server.name, tool.name, (name) =>
            names.has(name),
          );
          if (names.has(name)) throw Error("Duplicate MCP tool");
          names.add(name);
          if (tool === resources[0]) readResourceTool = name;
          const invoke = resources.includes(tool)
            ? tool.invoke
            : (args, signal) => client.callTool(tool.name, args, { signal });
          registered.push({
            name,
            label: `${server.name}: ${tool.name}`,
            description: clean(
              `${server.name} / ${tool.name}: ${tool.description || ""}`,
            ),
            parameters: tool.inputSchema,
            async execute(_, args, signal) {
              let result;
              try {
                result = await invoke(args, signal);
              } catch (error) {
                result = {
                  isError: true,
                  content: [
                    {
                      type: "text",
                      text: `MCP call failed: ${name}: ${error.message}`,
                    },
                  ],
                };
              }
              const save = (data, extension) =>
                saveOutput(exec, data, extension);
              const blocks = await toMcpModelContent(server.name, result, {
                saveOutput: save,
                readResourceTool,
              });
              for (const block of blocks)
                if (block.type === "text") block.text = clean(block.text);
              const { content, fullOutputPath } = await limitMcpContent(
                blocks,
                save,
              );
              return {
                content,
                isError: result.isError,
                details:
                  server === builtin
                    ? {
                        fullOutputPath,
                        review: true,
                        title: `Sparca · ${tool.name.replaceAll("_", " ")} · ${args.repo}${args.number ? ` #${args.number}` : ""}`,
                      }
                    : { fullOutputPath },
              };
            },
          });
        }
        if (server !== builtin) clients.push(client);
        tools.push(...registered);
        send({
          type: "result",
          id,
          text: `${registered.length} tools\n${registered.map((t) => t.name).join("\n")}`,
        });
      } catch (error) {
        await client.close?.();
        send({
          type: "result",
          id,
          error: true,
          text: clean(error.message),
        });
      }
    }),
  );
  return {
    tools,
    async close() {
      await Promise.all(clients.map((c) => c.close()));
      await http?.close();
    },
  };
}
