import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";
const { displayRows, append } = (
  await runnerImport("../src/activity.ts", { root: import.meta.dirname })
).module;
const exported = (id, seq) => ({
  type: "result",
  run: "a",
  name: "workspace_export",
  id,
  seq,
  files: [{ id, name: id + ".pdf" }],
});
test("replay keeps earlier exports available during pagination without duplicating them", () => {
  const file = exported("report", 1);
  const latest = append(
    [],
    [
      { seq: 2, type: "usage", run: "a", priorFiles: file.files },
      response("done", 3),
    ],
  );
  for (const entries of [latest, append([file], latest)]) {
    const rows = displayRows(entries, "quiet");
    assert.equal(rows.length, 1);
    assert.deepEqual(rows[0].footer, file.files);
  }
  const linked = append(
    [],
    [{ ...response("[PDF](attachment:report)", 3), priorFiles: file.files }],
  );
  assert.equal(
    displayRows(linked, "quiet")[0].inline.get("report").name,
    "report.pdf",
  );
});

const response = (text, seq) => ({
  type: "delta",
  run: "a",
  model: "one",
  text,
  seq,
});
test("exports follow the last answer, independently of tool visibility", () => {
  const entries = append(
    [],
    [
      exported("a", 1),
      response("progress", 2),
      exported("b", 3),
      response("done", 4),
    ],
  );
  for (const detail of ["quiet", "compact", "detailed", "everything"]) {
    const rows = displayRows(entries, detail);
    assert.deepEqual(
      rows.at(-1).footer.map((f) => f.id),
      ["a", "b"],
    );
    assert.equal(rows.at(-1).seq, 4);
    assert.equal(rows[0].header, "one");
    assert.equal(rows.filter((r) => r.footer).length, 1);
  }
  assert.deepEqual(
    displayRows(entries, "compact").map((r) => r.type),
    ["group", "delta", "group", "delta"],
  );
});
test("only rendered Markdown links and images consume attachments, including streamed references", () => {
  const entries = [
    exported("a", 1),
    exported("b", 2),
    exported("c", 3),
    response(
      "[report](attachment:a) and `[example](attachment:c)`\n\n![chart][fig]\n\n[fig]: attachment:",
      4,
    ),
  ];
  const first = append([], entries);
  assert.deepEqual(
    displayRows(first, "quiet")[0].footer.map((f) => f.id),
    ["b", "c"],
  );
  const [answer] = displayRows(append(first, [response("b", 5)]), "quiet");
  assert.deepEqual([...answer.inline.keys()], ["a", "b"]);
  assert.deepEqual(
    answer.footer.map((f) => f.id),
    ["c"],
  );
});
test("an export survives a stopped or textless turn without crossing user messages", () => {
  const upload = {
    type: "user",
    run: "a",
    model: "one",
    seq: 3,
    files: [{ id: "input", name: "upload" }],
  };
  const rows = displayRows(
    append(
      [],
      [
        exported("a", 1),
        { type: "finish", run: "a", seq: 2, status: "cancelled" },
        upload,
        response("[other](attachment:a)", 4),
        exported("b", 5),
        { ...exported("c", 6), run: "b" },
      ],
    ),
    "quiet",
  );
  assert.deepEqual(
    rows.map((r) => r.type),
    ["finish", "attachments", "user", "delta", "attachments"],
  );
  assert.equal(rows[1].footer[0].id, "a");
  assert.equal(rows[2].files[0].id, "input");
  assert.equal(rows[3].inline, undefined);
  assert.equal(rows[3].footer[0].id, "b");
  assert.equal(rows[4].footer[0].id, "c");
});
