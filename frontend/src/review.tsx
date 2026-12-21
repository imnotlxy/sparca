import { useEffect, useState } from "react";
import { structuredPatch } from "diff";
import { createPortal } from "react-dom";
import { Virtuoso } from "react-virtuoso";
import {
  Check,
  ChevronRight,
  CircleDot,
  GitBranch,
  GitCommitHorizontal,
  GitPullRequest,
  MessageSquare,
  PanelRight,
  RefreshCw,
  X,
} from "lucide-react";
import { actionLabels } from "./common";
import { Button } from "./ui/button";
import { api } from "./api";
import { flush, type Session, useT } from "./store";

type ChangeValue =
  | string
  | {
      kind: string;
      name: string;
      endpoint: string;
      enabled?: boolean;
      authenticated?: boolean;
    }
  | null;
function changeText(value: ChangeValue) {
  if (value === null) return "";
  if (typeof value === "string") return value;
  return value.kind === "skill"
    ? value.endpoint
    : JSON.stringify(value, null, 2);
}
function changeDiff(before: ChangeValue, after: ChangeValue) {
  const from = changeText(before),
    to = changeText(after);
  const lines = (text: string) =>
    text && !from.endsWith("\n") && !to.endsWith("\n") ? text + "\n" : text;
  return structuredPatch("", "", lines(from), lines(to))
    .hunks.map((h) => h.lines.join("\n"))
    .join("\n…\n");
}
type Item = {
  id: string;
  action:
    | keyof ReturnType<typeof actionLabels>
    | "push_and_create_pr"
    | "edit_instructions"
    | "manage_skill"
    | "manage_mcp";
  scope?: "environment" | "global";
  env?: string;
  target?: string;
  name?: string;
  before?: ChangeValue;
  after?: ChangeValue;
  endpoint: string;
  login: string;
  repo: string;
  title?: string;
  body?: string;
  number?: number;
  sha?: string;
  branch?: string;
  head?: string;
  base?: string;
  diff?: string;
  truncated?: boolean;
  url?: string;
  state?: string;
};
type Items = { pending: Item[]; attached: Item[] };
type Snapshot = {
  paths: string[];
  path: string;
  branch: string;
  base?: string;
  history: string;
  diff: string;
};

export function Diff({
  text,
  truncated,
}: {
  text: string;
  truncated?: boolean;
}) {
  const t = useT();
  return (
    <pre>
      {truncated && <small>{t("review.previewTruncated")}</small>}
      {text.split("\n").map((line, i) => (
        <span
          key={i}
          className={
            line.startsWith("+") ? "plus" : line.startsWith("-") ? "minus" : ""
          }
        >
          {line || " "}
        </span>
      ))}
    </pre>
  );
}

function Git({
  base,
  version,
  history,
}: {
  base: string;
  version: number;
  history: boolean;
}) {
  const t = useT();
  const [path, select] = useState("");
  const [snapshot, set] = useState<Snapshot>();
  const [error, fail] = useState("");
  useEffect(() => {
    const abort = new AbortController();
    fail("");
    set(undefined);
    api<Snapshot>(
      `${base}/git?history=${history}${path ? `&path=${encodeURIComponent(path)}` : ""}`,
      { signal: abort.signal },
    )
      .then(set)
      .catch((e) => {
        if (!abort.signal.aborted) fail(String(e));
      });
    return () => abort.abort();
  }, [base, path, version, history]);
  if (error) return <p role="alert">{error}</p>;
  if (!snapshot) return <small>{t("common.loading")}</small>;
  if (!snapshot.paths.length)
    return <small>{t("review.noRepositoriesCheckedOut")}</small>;
  return (
    <>
      <select
        aria-label={t("common.repository")}
        value={snapshot.path}
        onChange={(e) => select(e.target.value)}
      >
        {snapshot.paths.map((p) => (
          <option key={p} value={p}>
            {p.replace(/^\/workspace\//, "")}
          </option>
        ))}
      </select>
      <small className="row my-4">
        <GitBranch />
        {snapshot.branch || "HEAD"}
        {!history && snapshot.base && (
          <code>← {snapshot.base.slice(0, 9)}</code>
        )}
      </small>
      {history ? (
        <Virtuoso
          className="flex-1"
          data={snapshot.history.split("\n")}
          itemContent={(i, line) => {
            const [sha, date, ...rest] = line.split(" ");
            return (
              <div className="border-t py-3" key={i}>
                <small className="row">
                  <GitCommitHorizontal />
                  <code>{sha}</code>
                  {date}
                </small>
                <div className="mt-1">{rest.join(" ")}</div>
              </div>
            );
          }}
        />
      ) : snapshot.diff ? (
        <div className="changes">
          <Diff text={snapshot.diff} />
        </div>
      ) : (
        <small>{t("review.noChanges")}</small>
      )}
    </>
  );
}

function Request({
  item,
  submit,
}: {
  item: Item;
  submit: (decision: string, feedback: string) => Promise<void>;
}) {
  const t = useT();
  const [editing, edit] = useState(false);
  const [feedback, set] = useState("");
  const [busy, sending] = useState(false);
  const labels = {
    ...actionLabels(t),
    push_and_create_pr: t("review.pushBranchAndCreatePr"),
    edit_instructions: t("review.editAgentsMd"),
    manage_skill: t("review.manageSkill"),
    manage_mcp: t("review.manageMcpServer"),
  };
  const Icon =
    item.action === "push"
      ? GitBranch
      : item.action.startsWith("comment")
        ? MessageSquare
        : item.action.endsWith("_pr")
          ? GitPullRequest
          : CircleDot;
  async function decide(decision: string) {
    sending(true);
    try {
      await submit(decision, feedback);
    } finally {
      sending(false);
    }
  }
  return (
    <article className="grid min-w-0 gap-3 rounded-xl border p-4 mb-3">
      <div className="row font-semibold">
        <Icon />
        {labels[item.action]} {item.number && `#${item.number}`}
      </div>
      {item.scope ? (
        <>
          <div>
            {item.scope === "global"
              ? t("common.global")
              : item.env === "host"
                ? t("common.host")
                : item.target}{" "}
            · {item.name ?? "AGENTS.md"}
          </div>
          <div className="changes my-0">
            <Diff text={changeDiff(item.before!, item.after!)} />
          </div>
        </>
      ) : (
        <div>
          <div>{item.repo}</div>
          <small>
            {item.login} · {item.endpoint}
          </small>
        </div>
      )}
      {item.head && (
        <code>
          {item.head} → {item.base}
        </code>
      )}
      {item.sha && (
        <code>
          {!item.head && `${item.branch} · `}
          {item.sha}
        </code>
      )}
      {item.title && <b>{item.title}</b>}
      {item.body && <p className="whitespace-pre-wrap">{item.body}</p>}
      {item.diff && (
        <div className="changes my-0">
          <Diff text={item.diff} truncated={item.truncated} />
        </div>
      )}
      {editing && (
        <textarea
          rows={3}
          autoFocus
          placeholder={t("review.whatShouldTheAgentChange")}
          value={feedback}
          onChange={(e) => set(e.target.value)}
        />
      )}
      <div className="row flex-wrap justify-end border-t pt-3">
        {editing ? (
          <>
            <Button
              disabled={busy}
              size="sm"
              variant="ghost"
              onClick={() => edit(false)}
            >
              {t("common.cancel")}
            </Button>
            <Button
              disabled={busy || !feedback.trim()}
              size="sm"
              onClick={() => decide("revise")}
            >
              {t("review.requestChanges")}
            </Button>
          </>
        ) : (
          <>
            <Button
              disabled={busy}
              size="sm"
              variant="ghost"
              className="mr-auto"
              onClick={() => decide("reject")}
            >
              {t("review.reject")}
            </Button>
            <Button
              disabled={busy}
              size="sm"
              variant="outline"
              onClick={() => edit(true)}
            >
              {t("review.revise")}
            </Button>
            <Button disabled={busy} size="sm" onClick={() => decide("approve")}>
              <Check />
              {t("review.approve")}
            </Button>
          </>
        )}
      </div>
    </article>
  );
}

export function ReviewPanel({
  session,
  slot,
  version,
}: {
  session: Session;
  slot: HTMLDivElement | null;
  version: number;
}) {
  const t = useT();
  const [open, toggle] = useState(false);
  const [tab, select] = useState("review");
  const [items, set] = useState<Items>({ pending: [], attached: [] });
  const [error, fail] = useState("");
  const [refresh, reload] = useState(0);
  const base = `sessions/${session.id}`;
  const path = base + "/review";
  useEffect(() => {
    const abort = new AbortController();
    flush()
      .then(() => api<Items>(path, { signal: abort.signal }))
      .then(set)
      .catch((e) => {
        if (!abort.signal.aborted) fail(String(e));
      });
    return () => abort.abort();
  }, [path, version, refresh, open]);
  const title = t("review.sessionReview");
  const count = items.pending.length;
  const tabs = {
    review: t("review.pending"),
    attached: t("review.attached"),
    diff: t("review.diff"),
    history: t("review.history"),
  };
  return (
    <>
      {slot &&
        createPortal(
          <Button
            size="sm"
            variant={count ? "default" : "ghost"}
            aria-expanded={open}
            title={title}
            onClick={() => toggle(!open)}
          >
            <PanelRight />
            {count || null}
          </Button>,
          slot,
        )}
      {open && (
        <section className="review-panel text-sm">
          <div className="row px-4 pt-3">
            <b className="grow">{title}</b>
            <Button
              size="icon-sm"
              variant="ghost"
              title={t("common.refresh")}
              onClick={() => {
                fail("");
                reload((n) => n + 1);
              }}
            >
              <RefreshCw />
            </Button>
            <Button
              size="icon-sm"
              variant="ghost"
              title={t("common.close")}
              onClick={() => toggle(false)}
            >
              <X />
            </Button>
          </div>
          <div className="row border-b px-4 py-3 flex-wrap">
            {Object.entries(tabs).map(([key, label]) => (
              <Button
                key={key}
                size="sm"
                aria-pressed={tab === key}
                variant="ghost"
                className={tab === key ? "active" : ""}
                onClick={() => select(key)}
              >
                {label}{" "}
                {key === "review"
                  ? count
                  : key === "attached"
                    ? items.attached.length
                    : null}
              </Button>
            ))}
          </div>
          <div
            className={`overflow-auto p-4 flex-1 ${tab === "history" ? "flex flex-col" : ""}`}
            key={tab === "history" ? "diff" : tab}
          >
            {error && (
              <p role="alert" className="text-red-500 mb-3">
                {error}
              </p>
            )}
            {tab === "review" ? (
              count ? (
                items.pending.map((item) => (
                  <Request
                    key={item.id}
                    item={item}
                    submit={async (decision, feedback) => {
                      fail("");
                      try {
                        const result = await api<{ error?: string }>(
                          `${path}/${item.id}`,
                          {
                            method: "PUT",
                            body: JSON.stringify({ decision, feedback }),
                          },
                        );
                        if (result.error) fail(result.error);
                      } catch (e) {
                        fail(String(e));
                      }
                      reload((n) => n + 1);
                    }}
                  />
                ))
              ) : (
                <small>{t("review.noPendingRequests")}</small>
              )
            ) : tab === "attached" ? (
              items.attached.length ? (
                items.attached.map((item) => (
                  <details key={item.id} className="border-b py-3">
                    <summary>
                      <small className="row">
                        <ChevronRight />
                        {item.action.endsWith("_pr") ? (
                          <GitPullRequest />
                        ) : (
                          <CircleDot />
                        )}
                        {item.repo} #{item.number} · {item.state}
                      </small>
                      <b className="block mt-2">{item.title}</b>
                    </summary>
                    <p className="whitespace-pre-wrap my-3">{item.body}</p>
                    {item.url?.startsWith("https://") && (
                      <a
                        className="underline"
                        href={item.url}
                        target="_blank"
                        rel="noreferrer"
                      >
                        {t("review.openOnPlatform")} ↗
                      </a>
                    )}
                  </details>
                ))
              ) : (
                <small>{t("review.noAttachedIssuesOrPrs")}</small>
              )
            ) : (
              <Git
                base={base}
                version={refresh + version}
                history={tab === "history"}
              />
            )}
          </div>
        </section>
      )}
    </>
  );
}
