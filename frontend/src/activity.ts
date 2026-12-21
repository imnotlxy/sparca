import type { Entry } from "./timeline";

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

export function displayRows(entries: Entry[], detail: Detail) {
  const rows: ((Entry | Group) & { header?: string })[] = [];
  for (const e of entries) {
    if (
      (e.type !== "tool" && e.type !== "result") ||
      e.sender ||
      e.agentId ||
      e.name === "delegate_task" ||
      e.name === "agent_send" ||
      e.proposal ||
      e.files?.length
    ) {
      rows.push(e);
      continue;
    }
    const kind = category(e);
    const placement = presets[detail][kind];
    if (placement === "hide" && !e.error && !e.code) continue;
    if (placement !== "group") {
      rows.push(e);
      continue;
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
  for (let i = 0; i < rows.length;) {
    const run = rows[i].run;
    let model: string | undefined;
    let first: number | undefined;
    do {
      const row = rows[i];
      if (row.type !== "group") model ??= row.model;
      if (row.type !== "user") first ??= i;
      i++;
    } while (i < rows.length && rows[i].run === run && rows[i].type !== "user");
    if (model && first !== undefined)
      rows[first] = { ...rows[first], header: model };
  }
  return rows;
}
