import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  DEFAULT_MAX_BYTES,
  DEFAULT_MAX_LINES,
} from "@earendil-works/pi-coding-agent";
import { containerExec, tools } from "../src/tools.js";
import { connectMcp } from "../src/mcp.js";

test(
  "Pi output is recoverable from inside the workspace",
  { skip: !process.env.TEST_PODMAN },
  async (t) => {
    const podman = (...args) =>
      execFileSync("podman", args, { encoding: "utf8" }).trim();
    const container = podman(
      "run",
      "--privileged",
      "-d",
      "--network=none",
      "-v",
      "/workspace",
      "docker.io/library/alpine:3.20",
      "sleep",
      "infinity",
    );
    t.after(() => podman("rm", "-fvt", "0", container));
    const secret = "test-value-not-for-the-model";
    const exec = containerExec(
      container,
      [{ key: "TOKEN", value: secret }],
      [secret],
    );
    const all = tools(exec);
    const run = (name, args) =>
      all.find((tool) => tool.name === `workspace_${name}`).execute("", args);
    const shell = (command) => run("shell", { command });
    const read = (path, offset, limit) => run("read", { path, offset, limit });
    const n = DEFAULT_MAX_LINES + 10;
    const log = await shell(`echo "$TOKEN"; seq ${n}; echo last >&2; exit 19`);
    assert.equal(log.details.code, 19);
    const path = log.details.fullOutputPath;
    assert.ok(log.content[0].text.includes(path));
    assert.match(log.content[0].text, /last/);
    assert.equal(
      (await read(path, 1, 1)).content[0].text.split("\n")[0],
      "[redacted]",
    );
    const page = await read(path);
    assert.ok(page.content[0].text.includes(`offset=${DEFAULT_MAX_LINES + 1}`));
    assert.match(
      (await read(path, DEFAULT_MAX_LINES + 1)).content[0].text,
      /last/,
    );
    const bytes = DEFAULT_MAX_BYTES * 24;
    const line = await shell(`head -c ${bytes} /dev/zero | tr '\\0' x`);
    assert.ok(line.content[0].text.length < bytes);
    assert.equal(
      Number(
        podman(
          "exec",
          container,
          "sh",
          "-c",
          `wc -c < ${line.details.fullOutputPath}`,
        ),
      ),
      bytes,
    );
    const body = "abc".repeat(DEFAULT_MAX_BYTES) + secret + "end";
    const mcp = await connectMcp(
      { container, redact: [secret], mcp: [], forges: [{}] },
      () => {},
      async () => ({ data: body }),
      exec,
    );
    t.after(() => mcp.close());
    const result = await mcp.tools[0].execute("", { repo: "a/b" });
    assert.ok(result.content[0].text.includes(result.details.fullOutputPath));
    assert.equal(
      podman("exec", container, "cat", result.details.fullOutputPath),
      JSON.stringify(body.replace(secret, "[redacted]")),
    );
  },
);
