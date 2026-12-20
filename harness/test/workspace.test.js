import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { containerExec, tools } from "../src/tools.js";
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

test(
  "Pi tools operate on container files",
  { skip: !process.env.TEST_PODMAN },
  async (t) => {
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
    t.after(() => podman("rm", "-fvt", "0", container));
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
