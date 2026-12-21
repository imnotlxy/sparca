import { spawn } from "node:child_process";
import { basename, resolve } from "node:path";
import { randomUUID } from "node:crypto";
import { mkdir, rm, stat } from "node:fs/promises";
import { createReadStream, createWriteStream } from "node:fs";
import { once } from "node:events";
import { pipeline } from "node:stream/promises";
import { Type } from "typebox";
import { createTwoFilesPatch } from "diff";
import {
  createBashToolDefinition,
  createEditToolDefinition,
  createWriteToolDefinition,
  createReadToolDefinition,
  truncateTail,
} from "@earendil-works/pi-coding-agent";

import { containerStart } from "./container.js";
export { closeContainers } from "./container.js";

const containerCwd = "/workspace";
const { detectSupportedImageMimeType } = await import(
  new URL(
    "./utils/mime.js",
    import.meta.resolve("@earendil-works/pi-coding-agent"),
  )
);

export async function saveOutput(exec, data, extension = ".txt") {
  const path = `/tmp/sparca-${randomUUID()}${extension}`;
  const result = await exec(
    ["sh", "-ec", 'umask 077; set -C; cat > "$1"', "output", path],
    data,
  );
  if (result.code !== 0) throw Error(result.text || "Cannot save output");
  return path;
}

async function textResult(exec, text, details = {}, isError = false) {
  const truncation = truncateTail(text);
  if (truncation.truncated) {
    try {
      details.fullOutputPath = await saveOutput(exec, text);
      text = `${truncation.content}\n\n[Full output: ${details.fullOutputPath} (read it with offset/limit)]`;
    } catch (error) {
      text = `${truncation.content}\n\n[Could not save the full output: ${error.message}]`;
    }
  }
  return {
    content: [{ type: "text", text: text || "(empty)" }],
    details,
    isError,
  };
}

export function promptTools(call, exec) {
  const scope = Type.Union([
    Type.Literal("global"),
    Type.Literal("environment"),
  ]);
  const service = {
    name: Type.String({ minLength: 1 }),
    operation: Type.Union([Type.Literal("save"), Type.Literal("delete")]),
  };
  const tool = (name, description, fields) => ({
    name,
    label: name,
    description,
    parameters: Type.Object(
      { scope, ...fields },
      { additionalProperties: false },
    ),
    async execute(_, args) {
      const { data, error } = await call("prompt", name, args);
      return textResult(
        exec,
        error || JSON.stringify(data),
        {
          review: data?.status === "pending",
          title: name.replaceAll("_", " "),
        },
        !!error,
      );
    },
  });
  return [
    tool(
      "read_configuration",
      "Read AGENTS.md, skills and MCP servers at one scope, without credentials.",
      {},
    ),
    tool(
      "edit_instructions",
      "Replace AGENTS.md at the selected scope. Preserve unrelated instructions. Changes may require approval; do not resubmit pending requests.",
      { content: Type.String() },
    ),
    tool(
      "manage_skill",
      "Save or delete a skill by name at one scope. Supply full SKILL.md content when saving.",
      { ...service, content: Type.Optional(Type.String()) },
    ),
    tool(
      "manage_mcp",
      "Save or delete an MCP server by name at one scope. Supply an HTTP(S) endpoint when saving. Never include credentials. Changing the endpoint removes saved credentials.",
      {
        ...service,
        endpoint: Type.Optional(Type.String()),
        enabled: Type.Optional(Type.Boolean()),
      },
    ),
  ];
}

export function agentTools(call, exec) {
  const text = Type.String({ minLength: 1 });
  const tool = (name, description, fields) => ({
    name,
    label: name,
    description,
    parameters: Type.Object(fields),
    async execute(_, args) {
      const { data, error } = await call("agent", name, args);
      return textResult(
        exec,
        error || JSON.stringify(data),
        error
          ? {}
          : {
              agentId: data.agentId,
              taskId: data.taskId,
              summary: args.task || args.message,
            },
        !!error,
      );
    },
  });
  return [
    tool(
      "delegate_task",
      "Start a child asynchronously. Give it a short name and a self-contained task. Only the task is sent; the child shares the workspace. Its result will wake you.",
      { name: text, task: text },
    ),
    tool(
      "agent_list",
      "List agents, parent relationships and activity in this workspace.",
      {},
    ),
    tool(
      "agent_send",
      "Send to another agent by ID. Starts an idle agent or queues after its current turn. A child will report back automatically.",
      { agentId: text, message: text },
    ),
    tool(
      "task_status",
      "Look up the state and final answer of a task you sent.",
      { taskId: text },
    ),
    tool("task_cancel", "Cancel a queued or running task you sent.", {
      taskId: text,
    }),
  ];
}

export async function mountInstructions({ container, instructions, skills }) {
  const files = [
    ["AGENTS.md", instructions || ""],
    ...skills.map((s) => [`skills/${s.name}/SKILL.md`, s.content]),
  ];
  const args = files.map(([name]) => name);
  if (
    args.some((path) =>
      path.split("/").some((part) => part === ".." || part === "."),
    )
  )
    throw Error("Invalid skill name");
  const result = await execute(
    podman,
    [
      "run",
      "--privileged",
      "--rm",
      "-i",
      "--network=none",
      "--volumes-from",
      `${container}:rw`,
      "docker.io/library/alpine:3.20",
      "sh",
      "-ec",
      `
    if ! grep -q ' /opt/sparca ' /proc/mounts; then echo legacy; exit 0; fi
    cd /opt/sparca
    rm -rf skills AGENTS.md
    while [ "$#" -gt 0 ]; do
      mkdir -p "$(dirname "$1")"
      IFS= read -r encoded
      printf '%s' "$encoded" | base64 -d > "$1"
      shift
    done
  `,
      "instructions",
      ...args,
    ],
    files
      .map(([, content]) => Buffer.from(content).toString("base64") + "\n")
      .join(""),
  );
  if (result.code !== 0)
    throw Error(`Cannot install instructions: ${result.text}`);
  return result.text.trim() !== "legacy";
}

function localStart(cwd) {
  return ([command, ...args], input, signal) => {
    const child = spawn(command, args, { cwd, signal });
    const done = Promise.all([
      once(child, "close"),
      pipeline(input, child.stdin),
    ]).then(([[code]]) => code);
    child.stdout.on("close", () => {
      if (!child.stdout.readableEnded) child.kill();
    });
    return { stdout: child.stdout, stderr: child.stderr, done };
  };
}

const podman = (args, input, signal) =>
  localStart()(["podman", ...args], input, signal);

export function containerExec(container, variables = [], redact = []) {
  return workspaceExec(
    containerCwd,
    containerStart(container, containerCwd),
    variables,
    redact,
  );
}

export function hostExec(cwd, redact = []) {
  const exec = workspaceExec(cwd, localStart(cwd), [], redact);
  exec.host = true;
  return exec;
}

function workspaceExec(cwd, start, variables, redact) {
  const exec = (args, input = "", signal, output) =>
    execute(start, args, input, signal, output, redact);
  exec.cwd = cwd;
  exec.clean = (text) =>
    redact.reduce((s, key) => s.replaceAll(key, "[redacted]"), text);
  exec.bytes = async (args, { sanitize = false } = {}) => {
    const chunks = [];
    const { code, text } = await execute(
      start,
      args,
      "",
      undefined,
      undefined,
      sanitize ? redact : [],
      (chunk) => chunks.push(chunk),
    );
    if (code !== 0) throw Error(exec.clean(text) || `Exit ${code}`);
    return Buffer.concat(chunks);
  };
  exec.shell = async (command, { onData, signal, timeout, env }) => {
    const input = variables.map((c) => `${c.value}\n`).join("") + command;
    const args = [
      "env",
      ...["PI_SESSION_ID", "PI_PROVIDER", "PI_MODEL", "PI_REASONING_LEVEL"]
        .filter((key) => env[key] !== undefined)
        .map((key) => `${key}=${env[key]}`),
      ...(timeout === undefined ? [] : ["timeout", String(timeout)]),
      "sh",
      "-ec",
      'if command -v bash >/dev/null; then exec bash "$@"; fi; exec sh "$@"',
      "shell",
      "-ec",
      'while [ "$#" -gt 0 ]; do IFS= read -r "$1"; export "$1"; shift; done; set +e; eval "$(cat)" 2>&1',
      "environment",
      ...variables.map((c) => c.key),
    ];
    const result = await execute(
      start,
      args,
      input,
      signal,
      undefined,
      redact,
      onData,
    );
    if (result.text) onData(Buffer.from(result.text));
    return { exitCode: result.code };
  };
  exec.stream = async function* (path, signal) {
    const child = await start(["cat", path], [], signal);
    const done = child.done.catch((error) => error);
    const errors = [];
    child.stderr.on("data", (chunk) => errors.push(chunk));
    yield* sanitized(child.stdout, redact);
    const code = await done;
    if (code instanceof Error) throw code;
    if (code !== 0)
      throw Error(
        exec.clean(Buffer.concat(errors).toString()) || `Exit ${code}`,
      );
  };
  return exec;
}

async function* sanitized(source, redact, binary = false) {
  if (!redact.length) {
    yield* source;
    return;
  }
  const secrets = redact
    .map((s) => Buffer.from(s))
    .sort((a, b) => b.length - a.length);
  let tail = Buffer.alloc(0);
  const marker = Buffer.from("[redacted]");
  function* consume(end) {
    let start = 0;
    while (start < end) {
      let match = end,
        found;
      for (const secret of secrets) {
        const i = tail.indexOf(secret, start);
        if (i >= 0 && i < match) {
          match = i;
          found = secret;
        }
      }
      if (match > start) yield tail.subarray(start, match);
      if (!found) {
        start = end;
        break;
      }
      if (binary) throw Error("Attachment contains a credential");
      yield marker;
      start = match + found.length;
    }
    tail = tail.subarray(start);
  }
  for await (const chunk of source) {
    tail = Buffer.concat([tail, chunk]);
    yield* consume(tail.length - secrets[0].length + 1);
  }
  yield* consume(tail.length);
}

async function execute(
  start,
  args,
  input,
  signal,
  output,
  redact = [],
  onData,
) {
  const source =
    typeof input === "string" || Buffer.isBuffer(input)
      ? input.length
        ? [input]
        : []
      : input;
  const child = await start(args, source, signal);
  const chunks = [];
  child.stderr.on("data", (chunk) => chunks.push(chunk));
  const receive = output
    ? pipeline(
        child.stdout,
        (source) => sanitized(source, redact, true),
        createWriteStream(output, { flags: "wx" }),
      )
    : onData
      ? pipeline(child.stdout, async (source) => {
          for await (const chunk of sanitized(source, redact)) onData(chunk);
        })
      : child.stdout.on("data", (chunk) => chunks.push(chunk));
  const [code] = await Promise.all([child.done, receive]);
  const text = redact.reduce(
    (text, secret) => text.replaceAll(secret, "[redacted]"),
    Buffer.concat(chunks).toString(),
  );
  return { code, text };
}

function shellTool(exec) {
  const shell = createBashToolDefinition(exec.cwd, {
    operations: { exec: (command, _, options) => exec.shell(command, options) },
  });
  return {
    ...shell,
    name: "workspace_shell",
    label: "workspace_shell",
    description: shell.description.replace(
      "bash",
      "bash (sh when bash is unavailable)",
    ),
    async execute(id, args, signal, _update, ctx) {
      const result = await shell.execute(id, args, signal, undefined, ctx);
      const details = {
        code: result.structuredContent.exit_code,
        ...result.details,
      };
      const local = details.fullOutputPath;
      if (local) {
        let note;
        try {
          details.fullOutputPath = await saveOutput(
            exec,
            createReadStream(local),
          );
          note = `Full output: ${details.fullOutputPath}`;
        } catch (error) {
          delete details.fullOutputPath;
          details.fullOutputError = error.message;
          note = `Could not save the full output: ${error.message}`;
        } finally {
          await rm(local, { force: true });
        }
        for (const block of result.content)
          block.text = block.text.replace(`Full output: ${local}`, () => note);
      }
      return { content: result.content, details, isError: result.isError };
    },
  };
}

function fileTools(exec) {
  const { cwd } = exec;
  const checked = async (args, input) => {
    const { code, text } = await exec(args, input);
    if (code !== 0) throw Error(text || `Exit ${code}`);
  };
  const writeFile = (path, content) =>
    checked(["sh", "-ec", 'cat > "$1"', "write", path], content);
  const readFile = (path) => exec.bytes(["cat", path]);
  const edit = createEditToolDefinition(cwd, {
    operations: {
      access: (path) =>
        checked(["sh", "-ec", 'test -r "$1" && test -w "$1"', "access", path]),
      readFile,
      writeFile,
    },
  });
  const write = createWriteToolDefinition(cwd);
  const read = createReadToolDefinition(cwd, {
    operations: {
      access: (path) => checked(["test", "-r", path]),
      detectImageMimeType: async (path) =>
        detectSupportedImageMimeType(
          await exec.bytes(["head", "-c", "4100", path]),
        ),
      readFile: (path) => exec.bytes(["cat", path], { sanitize: true }),
      createReadStream: (path, { signal }) => exec.stream(path, signal),
    },
  });
  return [
    read,
    {
      ...edit,
      async execute(...args) {
        try {
          const result = await edit.execute(...args);
          return {
            ...result,
            details: { diff: exec.clean(result.details.patch) },
          };
        } catch (error) {
          throw Error(exec.clean(error.message));
        }
      },
    },
    {
      ...write,
      async execute(...args) {
        let diff;
        const tool = createWriteToolDefinition(cwd, {
          operations: {
            mkdir: (dir) => checked(["mkdir", "-p", dir]),
            async writeFile(path, content) {
              const old = await exec.bytes([
                "sh",
                "-ec",
                'if test -f "$1"; then cat "$1"; fi',
                "read",
                path,
              ]);
              diff = exec.clean(
                createTwoFilesPatch(path, path, old.toString(), content),
              );
              await writeFile(path, content);
            },
          },
        });
        return { ...(await tool.execute(...args)), details: { diff } };
      },
    },
  ].map((tool) => ({
    ...tool,
    name: `workspace_${tool.name}`,
    label: `workspace_${tool.name}`,
    promptGuidelines: tool.promptGuidelines?.map((rule) =>
      rule.replace(/\b(read|write|edit)\b/g, "workspace_$1"),
    ),
  }));
}

export function tools(exec, transfer, trial) {
  function tool(name, description, fields, run) {
    return {
      name,
      label: name,
      description,
      parameters: Type.Object(fields),
      async execute(_, args, signal) {
        const result = await run(args, signal);
        return textResult(exec, result.text, result.details, result.isError);
      },
    };
  }
  const path = Type.String();
  function environment(name, description, fields = {}) {
    return tool(name, description, fields, async (args) => {
      const { data, error } = await trial("environment", name, args);
      if (error) return { text: error, isError: true };
      if (name === "propose_environment")
        return {
          text: "Submitted for review",
          details: { code: 0, proposal: data },
        };
      return { text: typeof data === "string" ? data : JSON.stringify(data) };
    });
  }
  return [
    ...(trial
      ? [
          environment(
            "inspect_environment",
            "Show the environment draft and latest tested configuration.",
          ),
          environment(
            "test_environment",
            "Test a fresh environment. Setup runs before checkout, afterCheckout runs in /workspace after checkout. Omitted fields come from the draft.",
            {
              image: Type.String(),
              script: Type.String(),
              afterCheckout: Type.String(),
              variables: Type.Optional(
                Type.Record(Type.String(), Type.String()),
              ),
              repositories: Type.Optional(
                Type.Array(
                  Type.Object({
                    url: Type.String(),
                    directory: Type.String(),
                    branch: Type.String(),
                    forge: Type.Optional(Type.String()),
                  }),
                ),
              ),
            },
          ),
          environment(
            "exec_environment",
            "Run sh in /workspace in the latest successful trial.",
            { command: Type.String() },
          ),
          environment(
            "propose_environment",
            "Submit the tested environment for user review.",
          ),
        ]
      : []),
    tool(
      "workspace_export",
      exec.host
        ? "Attach a host file to the reply for download."
        : "Attach a file from /workspace or /cache to the reply for download.",
      { path },
      async ({ path }, signal) => {
        const target = resolve(exec.cwd, path);
        const id = randomUUID();
        await mkdir(transfer, { recursive: true });
        const output = resolve(transfer, id);
        try {
          const { code } = await exec(
            [
              "sh",
              "-ec",
              exec.host
                ? 'test -f "$1" && cat "$1"'
                : 'file=$(readlink -f "$1"); case "$file" in /workspace/*|/cache/*) test -f "$file" && cat "$file";; *) exit 1;; esac',
              "export",
              target,
            ],
            "",
            signal,
            output,
          );
          if (code !== 0) throw Error("Cannot export file");
        } catch (error) {
          await rm(output, { force: true });
          throw error;
        }
        return {
          text: `Attached ${path}. Use [link text](attachment:${id}) to link it or ![description](attachment:${id}) to preview an image or video. Unreferenced files appear below your reply. Do not use sandbox: URLs.`,
          details: {
            files: [
              { id, name: basename(path), size: (await stat(output)).size },
            ],
          },
        };
      },
    ),
    ...fileTools(exec),
    shellTool(exec),
  ];
}
