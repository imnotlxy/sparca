import assert from "node:assert/strict";
import test from "node:test";
import { runnerImport } from "vite";

const { displayRows, expanded } = (
  await runnerImport("../src/activity.ts", { root: import.meta.dirname })
).module;
const calls = [
  "workspace_read",
  "workspace_read",
  "workspace_shell",
  "workspace_edit",
  "delegate_task",
].map((name, seq) => ({ name, type: "result", run: "a", seq }));
const shape = (entries, detail) =>
  displayRows(entries, detail).map((row) =>
    row.type === "group" ? row.entries.map((e) => e.seq) : row.seq,
  );

test("presets place reads, commands, edits and subagents independently", () => {
  assert.deepEqual(shape(calls, "everything"), [0, 1, 2, 3, 4]);
  assert.deepEqual(shape(calls, "detailed"), [[0, 1], 2, 3, 4]);
  assert.deepEqual(shape(calls, "compact"), [[0, 1, 2, 3], 4]);
  assert.deepEqual(shape(calls, "quiet"), [[3], 4]);
  assert.deepEqual(
    calls.map((e) => expanded(e, "detailed")),
    [false, false, true, true, false],
  );
  assert.equal(expanded(calls[3], "compact"), false);
});

test("activity stays in order across messages, run boundaries and pending calls", () => {
  const entries = [
    calls[0],
    { type: "delta", seq: 6 },
    calls[1],
    { ...calls[2], run: "b", type: "tool" },
  ];
  assert.deepEqual(shape(entries, "compact"), [[0], 6, [1], [2]]);
  assert.deepEqual(shape(entries, "quiet"), [6]);
});

test("the first visible response in each run carries its only model header", () => {
  const entries = [
    { type: "user", run: "a", model: "one", seq: 1 },
    { ...calls[0], seq: 2 },
    { type: "delta", run: "a", model: "one", seq: 3 },
    { ...calls[2], seq: 4 },
    { type: "delta", run: "a", model: "one", seq: 5 },
    { type: "user", run: "b", model: "two", seq: 6 },
    { ...calls[3], run: "b", type: "tool", seq: 7 },
  ];
  const headers = (events, detail) =>
    displayRows(events, detail).flatMap((row) =>
      row.header ? [[row.seq, row.header]] : [],
    );
  for (const detail of ["compact", "everything"])
    assert.deepEqual(headers(entries, detail), [
      [2, "one"],
      [7, "two"],
    ]);
  assert.deepEqual(headers(entries, "quiet"), [
    [3, "one"],
    [7, "two"],
  ]);
  assert.deepEqual(headers(entries.slice(1), "compact"), [
    [2, "one"],
    [7, "two"],
  ]);
  assert.deepEqual(headers(entries.slice(0, 1), "compact"), []);
  assert.deepEqual(
    headers(
      entries.map((e) => ({ ...e, run: "a" })),
      "compact",
    ),
    [
      [2, "one"],
      [7, "two"],
    ],
  );
});

test("the summary distinguishes edits and commands and tracks unfinished work", () => {
  const pending = { ...calls[2], type: "tool" };
  const [group] = displayRows(
    [...calls.slice(0, 2), calls[3], pending],
    "compact",
  );
  assert.deepEqual(group.counts, { tools: 2, edit: 1, shell: 1 });
  assert.equal(group.pending, pending);
  assert.equal(displayRows(calls, "compact")[0].pending, undefined);
});

test("failed tools and nonzero commands stay in their preset groups", () => {
  const entries = [
    calls[0],
    { ...calls[1], error: true },
    { ...calls[2], code: 1 },
    { ...calls[3], error: true },
  ];
  assert.deepEqual(shape(entries, "compact"), [[0, 1, 2, 3]]);
  assert.deepEqual(shape(entries, "detailed"), [[0, 1], 2, 3]);
  assert.deepEqual(shape(entries, "quiet"), [1, 2, [3]]);
});

test("failures, files and decisions remain accessible even with activity hidden", () => {
  const entries = [
    { ...calls[0], error: true },
    { ...calls[1], files: [{ id: "file" }] },
    { ...calls[2], code: 1 },
    { ...calls[3], proposal: "draft" },
    { type: "finish", status: "cancelled", seq: 5 },
  ];
  assert.deepEqual(shape(entries, "quiet"), [0, 1, 2, 3, 5]);
});
