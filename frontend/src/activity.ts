import type { Environment } from "./store";
import { attachmentReferences, parseMessage, type Message } from "./markdown";

export type AttachmentFile = { id: string; name: string; size?: number };
export type Entry = {
  files?: AttachmentFile[];
  priorFiles?: AttachmentFile[];
  message?: Message;
  references?: Set<string>;
  seq: number;
  run: string;
  model?: string;
  type:
    "user" | "delta" | "tool" | "result" | "finish" | "usage" | "session_name";
  text: string;
  name?: string;
  id?: string;
  title?: string;
  status?: string;
  error?: string | boolean;
  diff?: string;
  code?: number;
  proposal?: string | Environment;
  resultSeq?: number;
  review?: boolean;
  agentId?: string;
  summary?: string;
  sender?: { id: string; name: string };
  outcome?: { taskId: string; status: string };
};

function hidden(e: Entry) {
  return e.type === "usage" || e.type === "session_name" || e.status === "done";
}

export function append(rows: Entry[], batch: Entry[]) {
  const next = rows.slice();
  for (const e of batch) {
    if (hidden(e) && (next.length || !e.priorFiles)) continue;
    const last = next.at(-1);
    if (e.type === "delta" && last?.type === "delta" && last.run === e.run) {
      next[next.length - 1] = { ...last, text: last.text + e.text };
    } else if (e.type === "result" && e.resultSeq === undefined) {
      const i = next.findLastIndex((x) => x.id === e.id && x.run === e.run);
      if (i >= 0)
        next[i] = {
          ...next[i],
          ...e,
          seq: next[i].seq,
          resultSeq: e.seq,
        };
      else next.push(e);
    } else next.push(e);
  }
  for (let i = Math.max(0, rows.length - 1); i < next.length; i++) {
    const row = next[i];
    if (
      row.type !== "delta" ||
      row.message?.text === row.text ||
      !row.text.includes("attachment:")
    )
      continue;
    const message = parseMessage(row.text, row.message);
    next[i] = { ...row, message, references: attachmentReferences(message) };
  }
  return next;
}

const presets = {
  everything: {
    shell: "expanded",
    edit: "expanded",
    tools: "separate",
  },
  detailed: {
    shell: "expanded",
    edit: "expanded",
    tools: "group",
  },
  compact: {
    shell: "group",
    edit: "group",
    tools: "group",
  },
  quiet: { shell: "hide", edit: "group", tools: "hide" },
} as const;
export type Detail = keyof typeof presets;
export type Group = {
  type: "group";
  run: string;
  seq: number;
  entries: Entry[];
  counts: Record<"edit" | "shell" | "tools", number>;
  pending?: Entry;
};

function category(e: Entry) {
  if (e.name === "workspace_shell") return "shell";
  if (e.diff || e.name === "workspace_edit" || e.name === "workspace_write")
    return "edit";
  return "tools";
}

export function expanded(e: Entry, detail: Detail) {
  return !!e.proposal || presets[detail][category(e)] === "expanded";
}

export type Answer = Entry & {
  inline?: Map<string, AttachmentFile>;
  footer?: AttachmentFile[];
};
type Row = (
  | Answer
  | Group
  | { type: "attachments"; seq: number; footer: AttachmentFile[] }
) & { header?: string };

function addRow(rows: Row[], e: Entry, detail: Detail) {
  if (
    (e.type !== "tool" && e.type !== "result") ||
    e.sender ||
    e.agentId ||
    e.name === "delegate_task" ||
    e.name === "agent_send" ||
    e.proposal
  ) {
    rows.push(e);
    return;
  }
  const kind = category(e);
  const placement = presets[detail][kind];
  if (placement === "hide" && !e.error && !e.code) return;
  if (placement !== "group") {
    rows.push(e);
    return;
  }
  let group = rows.at(-1);
  if (group?.type !== "group" || group.run !== e.run) {
    group = {
      type: "group",
      run: e.run,
      seq: e.seq,
      entries: [],
      counts: { edit: 0, shell: 0, tools: 0 },
    };
    rows.push(group);
  }
  group.entries.push(e);
  group.counts[kind]++;
  if (e.type === "tool") group.pending = e;
}

export function displayRows(entries: Entry[], detail: Detail) {
  const rows: Row[] = [];
  for (let i = 0; i < entries.length;) {
    const start = rows.length;
    const run = entries[i].run;
    let model: string | undefined;
    const files = new Map<string, AttachmentFile>();
    if (i === 0)
      for (const file of entries[i].priorFiles ?? []) files.set(file.id, file);
    do {
      const entry = entries[i++];
      model ??= entry.model;
      if (entry.type === "result")
        for (const file of entry.files ?? []) files.set(file.id, file);
      if (!hidden(entry)) addRow(rows, entry, detail);
    } while (
      i < entries.length &&
      entries[i].run === run &&
      entries[i].type !== "user"
    );
    const first = rows[start]?.type === "user" ? start + 1 : start;
    if (files.size) {
      const remaining = new Map(files);
      for (let j = first; j < rows.length; j++) {
        const row = rows[j];
        if (row.type !== "delta" || !row.references) continue;
        const inline = new Map<string, AttachmentFile>();
        for (const id of row.references) {
          const file = files.get(id);
          if (file) {
            inline.set(id, file);
            remaining.delete(id);
          }
        }
        if (inline.size) rows[j] = { ...row, inline };
      }
      if (remaining.size) {
        const footer = [...remaining.values()];
        const last = rows.at(-1);
        if (first < rows.length && last?.type === "delta")
          rows[rows.length - 1] = { ...last, footer };
        else
          rows.push({ type: "attachments", seq: -entries[i - 1].seq, footer });
      }
    }
    if (model && rows[first]) rows[first] = { ...rows[first], header: model };
  }
  return rows;
}
