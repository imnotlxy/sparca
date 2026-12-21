import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  closeContainers,
  containerExec,
  hostExec,
  tools,
} from "../src/tools.js";
import { projectContext, workspaceSkills } from "../src/context.js";

test("explicit-only skills are available by command without advertising the body", () => {
  const skills = workspaceSkills(
    [
      {
        name: "inspect",
        content:
          "---\ndisable-model-invocation: true\ndescription: internal\n---\nsecret instructions",
      },
      {
        name: "review",
        content: "---\ndescription: >-\n  review\n  changes\n---\nbody",
      },
    ],
    true,
  );
  assert.doesNotMatch(
    skills.prompt,
    /inspect|internal|secret instructions|body/,
  );
  assert.match(skills.prompt, /review changes/);
  assert.match(
    skills.expand("/skill:inspect here"),
    /secret instructions[\s\S]*here/,
  );
});

test("host tools share a session directory and can maintain files outside it", async (t) => {
  const home = await mkdtemp(join(tmpdir(), "sparca-host-"));
  t.after(() => rm(home, { recursive: true, force: true }));
  const cwd = await mkdtemp(join(home, "work-"));
  const transfer = join(home, "transfer");
  const exec = hostExec(cwd, ["secret"]);
  const all = tools(exec, transfer);
  const run = (name, args) =>
    all.find((x) => x.name === `workspace_${name}`).execute("", args);
  await run("write", { path: "AGENTS.md", content: "Be careful" });
  assert.deepEqual(await projectContext(exec, []), [
    { path: join(cwd, "AGENTS.md"), content: "Be careful" },
  ]);
  const path = join(home, "service.conf");
  const result = await run("shell", {
    command: "printf 'secret: off' > ../service.conf; pwd",
  });
  assert.equal(result.content[0].text.trim(), cwd);
  await run("edit", { path, edits: [{ oldText: "off", newText: "on" }] });
  assert.equal((await run("read", { path })).content[0].text, "[redacted]: on");
  await assert.rejects(run("export", { path }), /credential/);
  await run("write", { path, content: "ready" });
  const { details, content } = await run("export", { path });
  assert.equal(details.files[0].size, 5);
  assert.ok(content[0].text.includes("attachment:" + details.files[0].id));
  assert.equal(
    await readFile(join(transfer, details.files[0].id), "utf8"),
    "ready",
  );
});

function containerTest(name, run) {
  test(name, { skip: !process.env.TEST_PODMAN }, async (t) => {
    const podman = (...args) =>
      execFileSync("podman", args, { encoding: "utf8" });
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
    ).trim();
    t.after(() => {
      closeContainers();
      podman("rm", "-fvt", "0", container);
    });
    await run(container, podman);
  });
}

containerTest(
  "channels reuse processes, isolate concurrent requests and recover after disconnection",
  async (container) => {
    const exec = containerExec(container);
    const group = async () =>
      (
        await exec([
          "sh",
          "-c",
          "read pid comm state parent group rest < /proc/self/stat; echo $group",
        ])
      ).text;
    const first = await group();
    const bytes = Buffer.from(
      Array.from({ length: 300000 }, (_, i) => i % 256),
    );
    const name = "/workspace/space ' \\ \nfile\n";
    assert.equal(
      (await exec(["sh", "-c", 'cat > "$1"', "write", name], bytes)).code,
      0,
    );
    assert.deepEqual(await exec.bytes(["cat", name]), bytes);
    assert.equal(await group(), first);
    const controller = new AbortController();
    const started = Promise.withResolvers();
    const pending = exec.shell("echo ready; sleep 60", {
      signal: controller.signal,
      env: {},
      onData: started.resolve,
    });
    await started.promise;
    assert.notEqual(await group(), first);
    controller.abort();
    await assert.rejects(pending, { name: "AbortError" });
    assert.deepEqual(await exec(["sh", "-c", "printf err >&2; exit 17"]), {
      code: 17,
      text: "err",
    });
    await assert.rejects(
      exec([
        "sh",
        "-c",
        'read pid comm state parent group rest < /proc/self/stat; echo once >> attempts; kill -KILL "$group"',
      ]),
      /channel closed/,
    );
    assert.equal((await exec(["cat", "attempts"])).text, "once\n");
  },
);

containerTest(
  "Pi tools operate on container files",
  async (container, podman) => {
    const secret = "test-secret";
    const exec = containerExec(container, [], [secret]);
    const all = tools(exec);
    const session = await all
      .find((x) => x.name === "workspace_shell")
      .execute(
        "",
        {
          command:
            'echo "$PI_SESSION_ID $PI_PROVIDER $PI_MODEL $PI_REASONING_LEVEL ${PI_SESSION_FILE-unset}"',
        },
        undefined,
        undefined,
        {
          sessionManager: {
            getSessionId: () => "session",
            getSessionFile: () => "/host/private.jsonl",
          },
          model: { provider: "provider", id: "model" },
          thinkingLevel: "medium",
        },
      );
    assert.equal(
      session.content[0].text.trim(),
      "session provider model medium unset",
    );
    const run = (name, args) =>
      all.find((x) => x.name === `workspace_${name}`).execute("", args);
    const path = "repo/file";
    const original = `\uFEFFone\r\n${secret}\r\nthree\r\n`;
    await run("write", { path, content: original });
    const edits = [
      { oldText: "one", newText: "first" },
      { oldText: "three", newText: "last" },
    ];
    await assert.rejects(
      run("edit", {
        path,
        edits: [...edits, { oldText: "missing", newText: "x" }],
      }),
    );
    const result = await run("edit", { path, edits });
    assert.doesNotMatch(JSON.stringify(result), /test-secret/);
    assert.match(result.details.diff, /\+first/);
    assert.equal(
      podman("exec", container, "cat", "/workspace/" + path),
      original.replace("one", "first").replace("three", "last"),
    );
    await run("shell", {
      command: `echo root > CLAUDE.md; echo ignored > repo/AGENTS.md; echo chosen > repo/AGENTS.override.md`,
    });
    const context = await projectContext(exec, ["/workspace/repo"]);
    assert.deepEqual(
      context.map((x) => x.content.trim()),
      ["root", "chosen"],
    );
    const png =
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    await run("shell", { command: `echo ${png} | base64 -d > picture` });
    assert.equal(
      (await run("read", { path: "picture" })).content[1].mimeType,
      "image/png",
    );
  },
);
