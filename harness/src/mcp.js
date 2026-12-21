import { isDeepStrictEqual } from "node:util";
import {
  limitMcpContent,
  toMcpModelContent,
  createMcpToolName,
  mcpNamespace,
  McpClient,
  StreamableHttpTransport,
} from "@earendil-works/pi-mcp";
import { saveOutput } from "./tools.js";

async function output(exec, server, result, readResourceTool) {
  const save = (data, extension) => saveOutput(exec, data, extension);
  const blocks = await toMcpModelContent(server, result, {
    saveOutput: save,
    readResourceTool,
  });
  for (const block of blocks)
    if (block.type === "text") block.text = exec.clean(block.text);
  const { content, fullOutputPath } = await limitMcpContent(blocks, save);
  return { content, isError: result.isError, details: { fullOutputPath } };
}

export function forgeTools(call, exec) {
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
    push_and_create_pr: ["path", "branch", "base", "title", "body"],
    attach_issue: ["number"],
    attach_pr: ["number"],
  };
  return Object.entries(actions).map(([name, args]) => {
    const required = ["forge", "repo", ...args];
    const description =
      name === "push"
        ? "Push current HEAD without force"
        : name === "push_and_create_pr"
          ? "Push current HEAD without force to branch and open a PR from branch to base in one approval request. Prefer this when both are needed."
          : name.startsWith("attach")
            ? "Read and attach to session sidebar"
            : name.replaceAll("_", " ");
    return {
      name: createMcpToolName("Sparca", name),
      label: `Sparca: ${name}`,
      description: `Sparca / ${name}: ${description}`,
      parameters: {
        type: "object",
        required,
        properties: Object.fromEntries(required.map((k) => [k, fields[k]])),
        additionalProperties: false,
      },
      async execute(_, args) {
        const { error, data } = await call("forge", name, args);
        const result = await output(exec, "Sparca", {
          isError: !!error,
          content: [{ type: "text", text: error || JSON.stringify(data) }],
        });
        result.details.review = true;
        result.details.title = `Sparca · ${name.replaceAll("_", " ")} · ${args.repo}${args.number ? ` #${args.number}` : ""}`;
        return result;
      },
    };
  });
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

class Connection {
  client = new McpClient({
    name: "sparca",
    version: "1",
    requestTimeoutMs: Infinity,
  });
  stale = false;

  constructor(server, name, exec) {
    this.config = server;
    this.exec = exec;
    this.namespace = { name: mcpNamespace(name), aliases: [server.name] };
    const invalidate = () => {
      this.stale = true;
    };
    this.client.onClose(invalidate);
    this.client.onNotification("notifications/tools/list_changed", invalidate);
    this.ready = this.discover(server, name).catch((error) => {
      invalidate();
      this.error = this.exec.clean(error.message);
      console.error(`MCP ${server.name}: ${this.error}`);
    });
  }

  async discover(server, serverName) {
    const { client, namespace } = this;
    await client.connect(
      new StreamableHttpTransport({
        url: server.endpoint,
        fetch: (url, init) => fetch(url, { ...init, redirect: "error" }),
        headers: mcpAuthHeaders(server),
      }),
    );
    const resources = client.serverCapabilities?.resources
      ? resourceTools(client)
      : [];
    const remote = client.serverCapabilities?.tools
      ? await client.listTools()
      : [];
    const names = new Set();
    let readResourceTool;
    this.tools = [...resources, ...remote].map((tool) => {
      if (server.token && JSON.stringify(tool).includes(server.token))
        throw Error("MCP tool metadata contains a credential");
      const name = createMcpToolName(serverName, tool.name, (candidate) =>
        names.has(candidate),
      );
      if (names.has(name)) throw Error("Duplicate MCP tool");
      names.add(name);
      if (tool === resources[0]) readResourceTool = name;
      const invoke = resources.includes(tool)
        ? tool.invoke
        : (args, signal) => client.callTool(tool.name, args, { signal });
      return {
        name,
        label: `${server.name}: ${tool.name}`,
        description: this.exec.clean(
          `${server.name} / ${tool.name}: ${tool.description || ""}`,
        ),
        parameters: tool.inputSchema,
        exposure: "deferred",
        namespace,
        execute: async (_, args, signal) => {
          let result;
          try {
            result = await invoke(args, signal);
          } catch (error) {
            if (!signal?.aborted) this.stale = true;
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
          return output(this.exec, server.name, result, readResourceTool);
        },
      };
    });
  }
}

export class McpManager {
  servers = new Map();

  load(configs, exec) {
    const previous = this.servers;
    this.servers = new Map();
    const names = new Set(["Sparca"]);
    for (const config of configs) {
      const base = config.name.replace(/[^A-Za-z0-9_]/g, "_");
      let name = base;
      for (let i = 2; names.has(name); i++) name = `${base}_${i}`;
      names.add(name);
      let entry = previous.get(config.id);
      if (
        entry &&
        !entry.stale &&
        entry.namespace.name === mcpNamespace(name) &&
        isDeepStrictEqual(entry.config, config)
      ) {
        previous.delete(config.id);
        entry.exec = exec;
      } else {
        entry = new Connection(config, name, exec);
      }
      this.servers.set(config.id, entry);
    }
    for (const { client } of previous.values()) void client.close();
    return [...this.servers.values()];
  }

  async close() {
    await Promise.all(
      Array.from(this.servers.values(), ({ client }) => client.close()),
    );
    this.servers.clear();
  }
}

export function mcpExtension(servers) {
  return (pi) => {
    let closed = false;
    pi.on("session_shutdown", () => {
      closed = true;
    });
    pi.on("session_start", () => {
      for (const server of servers) {
        const ready = server.ready.then(() => {
          if (closed) return;
          if (server.error) throw Error(server.error);
          for (const tool of server.tools) pi.registerTool(tool);
        });
        pi.registerPendingNamespace(server.namespace, ready);
      }
    });
  };
}
