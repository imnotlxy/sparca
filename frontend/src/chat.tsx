import { memo, useEffect, useRef, useState } from "react";
import Markdown from "react-markdown";
import type { Root } from "mdast";
import { parseMessage } from "./markdown";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import {
  ArrowUp,
  ArrowUpRight,
  Bot,
  Send,
  Brain,
  Box,
  Check,
  ChevronRight,
  CircleGauge,
  Coins,
  Copy,
  FileCode2,
  LoaderCircle,
  Plus,
  Paperclip,
  Download,
  X,
  Square,
  Terminal,
  Zap,
} from "lucide-react";
import { Form, GitIdentityForm, Logo, Menu } from "./common";
import { GitReadSummary } from "./repositories";
import { ReviewPanel, Diff } from "./review";
import { Button } from "./ui/button";
import {
  flush,
  go,
  newId,
  saveSession,
  promote,
  show,
  useApp,
  useT,
  type Session,
} from "./store";
import { useModels, thinkingLevel } from "./models";
import { modelIcon } from "./model-icon";
import { api, fetchApi } from "./api";
import { useTimeline, type Entry } from "./timeline";
import { expanded, type Group } from "./activity";
import { money } from "./insights";

function Attachment({ file }: { file: { id: string; name: string } }) {
  const session = useApp((s) => s.active);
  const [url, setUrl] = useState<string>();
  const [download, setDownload] = useState(false);
  const [error, setError] = useState("");
  const ext = file.name.split(".").at(-1)?.toLowerCase() || "";
  const mime = ["png", "jpg", "jpeg", "gif", "webp", "avif"].includes(ext)
    ? `image/${ext === "jpg" ? "jpeg" : ext}`
    : ["mp4", "webm", "mov"].includes(ext)
      ? `video/${ext === "mov" ? "quicktime" : ext}`
      : "application/octet-stream";
  useEffect(() => {
    if (!download && mime === "application/octet-stream") return;
    const abort = new AbortController();
    let href: string;
    setError("");
    setUrl(undefined);
    fetchApi(`sessions/${session}/files/${file.id}`, { signal: abort.signal })
      .then((r) => r.blob())
      .then((blob) => {
        if (abort.signal.aborted) return;
        href = URL.createObjectURL(blob.slice(0, blob.size, mime));
        setUrl(href);
        if (download) {
          const link = document.createElement("a");
          link.href = href;
          link.download = file.name;
          link.click();
        }
      })
      .catch((e) => {
        if (!abort.signal.aborted) {
          setDownload(false);
          setError(String(e));
        }
      });
    return () => {
      abort.abort();
      if (href) URL.revokeObjectURL(href);
    };
  }, [session, file.id, file.name, mime, download]);
  return (
    <div className="attachment">
      {url && mime.startsWith("image/") && <img src={url} alt={file.name} />}
      {url && mime.startsWith("video/") && <video src={url} controls />}
      <a
        href={url ?? "#"}
        download={file.name}
        className="row"
        onClick={(e) => {
          if (!url) {
            e.preventDefault();
            setDownload(true);
          }
        }}
      >
        <Download />
        {file.name}
      </a>
      {error}
    </div>
  );
}

function Review({ session, entry }: { session: Session; entry: Entry }) {
  const t = useT();
  const existing = useApp((s) =>
    s.envs.some((e) => e.id === session.draft?.id),
  );
  const proposal =
    typeof entry.proposal === "object"
      ? entry.proposal
      : { ...session.draft!, script: entry.proposal };
  const [error, setError] = useState("");
  return (
    <Form
      title={t("Review environment", "检查环境")}
      action={t("Save environment", "保存环境")}
      onSave={async (data) => {
        try {
          await promote(
            session,
            entry.resultSeq ?? entry.seq,
            String(data.get("name")),
            data.get("mode") === "overwrite",
          );
        } catch (e) {
          setError(String(e));
        }
      }}
    >
      <label>
        {t("Name", "名称")}
        <input
          name="name"
          defaultValue={session.draft?.name}
          required
          pattern=".*\S.*"
        />
      </label>
      {existing && (
        <select name="mode">
          <option value="overwrite">
            {t("Replace environment", "覆盖原环境")}
          </option>
          <option value="copy">{t("Save as new", "另存为新环境")}</option>
        </select>
      )}
      <code>{proposal.image}</code>
      <small>
        {proposal.runner} · {proposal.network} {proposal.hosts}
      </small>
      <GitReadSummary value={proposal.gitRead} />
      {proposal.repositories?.map((r) => (
        <code key={r.directory}>
          {r.url} · {r.branch || "HEAD"} → /workspace/{r.directory}
        </code>
      ))}
      {Object.entries(proposal.variables ?? {}).map(([k, v]) => (
        <code key={k}>
          {k}={v}
        </code>
      ))}
      <label>
        {t("Tested setup script", "已试跑的安装脚本")}
        <textarea
          className="font-mono"
          readOnly
          rows={9}
          value={proposal.script}
        />
      </label>
      <label>
        After checkout
        <textarea
          className="font-mono"
          readOnly
          rows={6}
          value={proposal.afterCheckout ?? ""}
        />
      </label>
      {error && <small role="alert">{error}</small>}
    </Form>
  );
}
function Proposal({ entry }: { entry: Entry }) {
  const t = useT();
  const session = useApp((s) => s.sessions.find((x) => x.id === s.active));
  if (!session?.draft) return null;
  return (
    <Button
      className="mt-2"
      variant="outline"
      onClick={() => show(<Review session={session} entry={entry} />)}
    >
      <Box />
      {t("Review environment", "检查环境")}
    </Button>
  );
}
const MarkdownPart = memo(function MarkdownPart({ tree }: { tree: Root }) {
  return <Markdown remarkPlugins={[() => () => tree]} />;
});

function MessageBody({ text }: { text: string }) {
  const [message, setMessage] = useState(() => parseMessage(text));
  if (message.text !== text) {
    setMessage(parseMessage(text, message));
    return null;
  }
  return message.parts.map((tree, i) => <MarkdownPart key={i} tree={tree} />);
}

function AgentCard({ entry: e }: { entry: Entry }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const message = e.summary ?? e.text;
  const id = e.sender?.id ?? e.agentId;
  const agent = useApp((s) => s.sessions.find((a) => a.id === id));
  const label = e.outcome
    ? e.outcome.status === "done"
      ? t("Task completed", "任务完成")
      : e.outcome.status
    : e.sender
      ? t("Message from", "来自")
      : e.name === "delegate_task"
        ? t("Delegated to", "委派给")
        : t("Sent to", "发送给");
  return (
    <div className="entry">
      <div className="agent-card">
        <div className="flex">
          <button
            className="row grow text-left"
            disabled={!message}
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {message && <ChevronRight className={open ? "rotate-90" : ""} />}
            {e.name === "agent_send" ? <Send /> : <Bot />}
            <small>{label}</small>
            <b className="truncate">
              {agent?.name ?? e.sender?.name ?? e.title}
            </b>
          </button>
          {agent && (
            <button
              title={t("Open conversation", "打开对话")}
              onClick={() => go("chat", agent.id)}
            >
              <ArrowUpRight />
            </button>
          )}
        </div>
        {open && (
          <div className="markdown">
            <MessageBody text={message} />
          </div>
        )}
      </div>
    </div>
  );
}

function ActivityGroup({ group, running }: { group: Group; running?: string }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const { tools, shell, edit } = group.counts;
  const pending = group.run === running && group.pending;
  const summary = [
    tools &&
      t(
        `${tools} tool ${tools === 1 ? "call" : "calls"}`,
        `${tools} 次工具调用`,
      ),
    edit && t(`${edit} ${edit === 1 ? "edit" : "edits"}`, `${edit} 次编辑`),
    shell &&
      t(`${shell} ${shell === 1 ? "command" : "commands"}`, `${shell} 条命令`),
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <div className="entry py-1">
      <div className="changes my-0">
        <details open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
          <summary className="row muted">
            <ChevronRight />
            <span className="truncate">{summary}</span>
            {pending && (
              <>
                <LoaderCircle className="animate-spin" />
                <span className="truncate">
                  {pending.title || pending.name}
                </span>
              </>
            )}
          </summary>
          {open &&
            group.entries.map((entry) => (
              <Tool key={entry.seq} entry={entry} />
            ))}
        </details>
      </div>
    </div>
  );
}

const Tool = memo(function Tool({ entry: e }: { entry: Entry }) {
  const t = useT();
  const detail = useApp((s) => s.detail);
  const failed = e.error || e.code;
  return (
    <details open={expanded(e, detail)}>
      <summary className="row">
        <ChevronRight />
        {e.name === "workspace_shell" ? <Terminal /> : <FileCode2 />}
        <span className="truncate">
          {e.title || e.name || t("Output", "输出")}
        </span>
        <span
          className={`ml-auto whitespace-nowrap ${failed ? "text-red-500" : "text-emerald-600"}`}
        >
          {e.type === "tool" ? (
            "…"
          ) : e.code != null ? (
            `${t("Exit", "退出码")} ${e.code}`
          ) : failed ? (
            t("Error", "错误")
          ) : (
            <Check />
          )}
        </span>
      </summary>
      {e.diff ? <Diff text={e.diff} /> : <pre className="px-4!">{e.text}</pre>}
    </details>
  );
});

function ModelHeader({ id, name }: { id: string; name?: string }) {
  const icon = modelIcon(id, name);
  return (
    <div className="row mb-3">
      {icon ? (
        <span
          className="size-[22px] shrink-0 bg-current"
          style={{ mask: `url("${icon}") center / contain no-repeat` }}
        />
      ) : (
        <Bot />
      )}
      <b>{name ?? id.slice(id.indexOf("/") + 1)}</b>
    </div>
  );
}

const Bubble = memo(function Bubble({
  entry: e,
  modelName,
}: {
  entry: Entry;
  modelName?: string;
}) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  if (e.sender || (e.agentId && e.summary)) return <AgentCard entry={e} />;
  if (e.type === "finish")
    return (
      <div className="entry muted">
        {e.error ||
          (e.status === "cancelled"
            ? t("Stopped", "已停止")
            : t("Interrupted", "运行中断"))}
      </div>
    );
  if (e.type === "tool" || e.type === "result") {
    return (
      <div className="entry py-1">
        <div className="changes my-0">
          <Tool entry={e} />
        </div>
        {e.proposal && <Proposal entry={e} />}
        {e.files?.map((file) => (
          <Attachment key={file.id} file={file} />
        ))}
      </div>
    );
  }
  const user = e.type === "user";
  return (
    <div className="entry">
      <div className={user ? "user bubble" : "assistant bubble"}>
        {!user && e.model && <ModelHeader id={e.model} name={modelName} />}
        <div className="markdown">
          <MessageBody text={e.text} />
          {e.files?.map((file) => (
            <Attachment key={file.id} file={file} />
          ))}
        </div>
        {!user && (
          <Button
            className="mt-2"
            variant="ghost"
            size="icon-sm"
            title={t("Copy", "复制")}
            onClick={async () => {
              await navigator.clipboard.writeText(e.text);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            }}
          >
            {copied ? <Check /> : <Copy />}
          </Button>
        )}
      </div>
    </div>
  );
});

type Timeline = ReturnType<typeof useTimeline>;
function ImagePreview({ file }: { file: File }) {
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    const src = URL.createObjectURL(file);
    setUrl(src);
    return () => URL.revokeObjectURL(src);
  }, [file]);
  return (
    <img
      src={url}
      alt={file.name}
      className="h-20 min-w-0 rounded-lg object-contain"
    />
  );
}

function Composer({
  catalog,
  session,
  running,
  metrics,
  setup,
  onSend,
}: {
  catalog: ReturnType<typeof useModels>;
  session: Session;
  running?: string;
  metrics: Timeline["metrics"];
  setup: boolean;
  onSend: () => void;
}) {
  const t = useT();
  const { models, byId, depths, loading, error: modelError } = catalog;
  const [error, setError] = useState("");
  const [text, setText] = useState("");
  const [files, setFiles] = useState<{ file: File; id: string }[]>([]);
  const picker = useRef<HTMLInputElement>(null);
  const [sending, setSending] = useState(false);
  const request = useRef<string | undefined>(undefined);
  const model =
    (session.model && byId.get(session.model)) ||
    byId.get("openai/gpt-6.2-sol") ||
    models[0];
  const level =
    model &&
    thinkingLevel(
      model,
      model.id === session.model ? session.level : undefined,
    );
  const ready =
    !!model && (!!text.trim() || files.length > 0) && !running && !sending;
  const path = `sessions/${session.id}/runs/`;
  function attach(incoming: File[]) {
    request.current = undefined;
    const attachments = incoming.map((file) => ({ file, id: newId() }));
    setFiles((current) => [...current, ...attachments]);
    setError("");
  }
  async function send() {
    if (!ready) return;
    if (!useApp.getState().gitIdentity) {
      show(<GitIdentityForm onSend={send} />);
      return;
    }
    setSending(true);
    setError("");
    try {
      request.current ??= newId();
      if (session.model !== model.id || session.level !== level)
        saveSession({ ...session, model: model.id, level });
      await flush();
      for (const { file, id } of files)
        await api(`sessions/${session.id}/files/${id}`, {
          method: "PUT",
          headers: { "Content-Type": "application/octet-stream" },
          body: file,
        });
      await api(path + request.current, {
        method: "PUT",
        body: JSON.stringify({
          text,
          model: model.id,
          level,
          files: files.map(({ file, id }) => ({ id, name: file.name })),
        }),
      });
      request.current = undefined;
      useApp.setState((s) => ({
        lastModel: { model: model.id, level },
        sessions: s.sessions.map((current) =>
          current.id === session.id && !current.pinned
            ? {
                ...current,
                pinned:
                  current.draft ?? s.envs.find((e) => e.id === current.env),
              }
            : current,
        ),
      }));
      setText("");
      setFiles([]);
      onSend();
    } catch (e) {
      setError(String(e));
    } finally {
      setSending(false);
    }
  }
  return (
    <div className="dock">
      {error && (
        <p role="alert" className="text-red-500 mb-2">
          {error}
        </p>
      )}
      <div className="composer">
        <div className="row flex-wrap">
          {files.map(({ file, id }) => (
            <div key={id} className="row max-w-full rounded-lg border p-1 pl-2">
              {file.type.startsWith("image/") ? (
                <ImagePreview file={file} />
              ) : (
                <span className="truncate">{file.name}</span>
              )}
              <Button
                disabled={sending}
                variant="ghost"
                size="icon-xs"
                aria-label={`${t("Remove", "移除")} ${file.name}`}
                onClick={() => {
                  request.current = undefined;
                  setFiles(files.filter((x) => x.id !== id));
                }}
              >
                <X />
              </Button>
            </div>
          ))}
        </div>
        <textarea
          rows={2}
          disabled={sending}
          placeholder={
            setup
              ? t("Describe your environment requirements…", "描述环境需求…")
              : t("Ask Sparca or describe a task…", "向 Sparca 提问或描述任务…")
          }
          value={text}
          onPaste={(e) => {
            const images = Array.from(e.clipboardData.files).filter((file) =>
              file.type.startsWith("image/"),
            );
            if (!images.length) return;
            e.preventDefault();
            attach(images);
          }}
          onChange={(e) => {
            request.current = undefined;
            setText(e.target.value);
          }}
          onKeyDown={(e) => {
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              void send();
            }
          }}
        />
        <div className="row gap-1">
          <input
            ref={picker}
            hidden
            type="file"
            multiple
            onChange={(e) => {
              if (e.target.files) attach(Array.from(e.target.files));
              e.target.value = "";
            }}
          />
          <Button
            disabled={sending}
            variant="ghost"
            size="icon-sm"
            title={t("Attach files", "上传文件")}
            onClick={() => picker.current?.click()}
          >
            <Paperclip />
          </Button>
          {modelError ? (
            <small role="alert">{modelError}</small>
          ) : loading ? (
            <LoaderCircle className="animate-spin" />
          ) : model ? (
            <>
              <Menu
                label={
                  <span className="truncate max-w-[32vw]">{model.name}</span>
                }
                items={models.map((m) => [
                  <>
                    {m.name}
                    <small className="ml-auto pl-4">{m.provider}</small>
                  </>,
                  () =>
                    saveSession({ ...session, model: m.id, level: undefined }),
                ])}
              />
              {model.levels.length > 1 && (
                <Menu
                  label={
                    <>
                      <Brain />
                      {depths[level] || level}
                    </>
                  }
                  items={model.levels.map((x) => [
                    depths[x] || x,
                    () => saveSession({ ...session, level: x }),
                  ])}
                />
              )}
            </>
          ) : (
            <Button variant="outline" onClick={() => go("providers")}>
              <Plus />
              {t("Connect provider", "连接提供商")}
            </Button>
          )}
          {running ? (
            <Button
              size="icon-sm"
              className="ml-auto rounded-full"
              title={t("Stop", "停止")}
              onClick={() =>
                api(path + running, { method: "DELETE" }).catch((e) =>
                  setError(String(e)),
                )
              }
            >
              <Square />
            </Button>
          ) : (
            <Button
              size="icon-sm"
              className="ml-auto rounded-full"
              title={t("Send", "发送")}
              disabled={!ready}
              onClick={send}
            >
              <ArrowUp />
            </Button>
          )}
        </div>
      </div>
      <div className="metrics row justify-center">
        <span>
          <Coins />
          {money(metrics?.cost)}
        </span>
        <span>
          <CircleGauge />
          {metrics?.context == null
            ? "—"
            : metrics.context.toFixed(1) + "%"}{" "}
          {t("context", "上下文")}
        </span>
        <span>
          <Zap />
          {metrics?.tps?.toFixed(1) ?? "—"} tok/s
        </span>
      </div>
    </div>
  );
}

export default function Chat({
  session,
  reviewSlot,
}: {
  session: Session;
  reviewSlot: HTMLDivElement | null;
}) {
  const env = useApp(
    (s) =>
      session.pinned ??
      s.envs.find((e) => e.id === session.env) ??
      session.draft,
  );
  const t = useT();
  const catalog = useModels();
  const list = useRef<VirtuosoHandle>(null);
  const bottom = useRef(true);
  const {
    history,
    running,
    metrics,
    loading,
    error,
    setVisibleStart,
    retry,
    reviewVersion,
  } = useTimeline(session.id);
  const setup = !!session.draft;
  const end = () =>
    list.current?.scrollToIndex({ index: "LAST", align: "end" });
  const tail = history.rows.at(-1);
  useEffect(() => {
    if (!running || !bottom.current) return;
    const frame = requestAnimationFrame(end);
    return () => cancelAnimationFrame(frame);
  }, [tail, running]);
  return (
    <div className="flex flex-1 min-h-0">
      <div className="chat relative">
        {loading && history.rows.length > 0 && (
          <small
            role="status"
            className="row pointer-events-none absolute top-2 z-10 self-center rounded-full border bg-background px-3 py-1 shadow-sm animate-in fade-in [animation-delay:150ms] [animation-fill-mode:backwards]"
          >
            <LoaderCircle className="size-4 motion-safe:animate-spin" />
            {t("Loading earlier messages…", "正在加载更早的消息…")}
          </small>
        )}
        {error && (
          <div role="alert" className="row justify-center">
            {error}
            <Button onClick={retry}>{t("Retry", "重试")}</Button>
          </div>
        )}
        {history.rows.length ? (
          <Virtuoso
            ref={list}
            style={{ flex: 1 }}
            data={history.rows}
            firstItemIndex={history.start}
            computeItemKey={(_, e) => e.seq}
            initialTopMostItemIndex={{ index: "LAST", align: "end" }}
            increaseViewportBy={400}
            rangeChanged={({ startIndex }) => setVisibleStart(startIndex)}
            atBottomStateChange={(v) => (bottom.current = v)}
            followOutput="auto"
            itemContent={(_, entry) =>
              entry.type === "group" ? (
                <ActivityGroup group={entry} running={running} />
              ) : (
                <Bubble
                  entry={entry}
                  modelName={entry.model && catalog.byId.get(entry.model)?.name}
                />
              )
            }
          />
        ) : (
          <div className="blank">
            {loading ? (
              <LoaderCircle className="animate-spin" />
            ) : (
              <>
                <Logo size={44} />
                <h1>{session.name}</h1>
                {setup && (
                  <p>
                    {t(
                      "Which tools, versions and setup commands do you need?",
                      "需要哪些工具、版本和安装命令？",
                    )}
                  </p>
                )}
                <div className="row muted">
                  <Box />
                  {env?.name}
                  <code>{env?.image}</code>
                </div>
              </>
            )}
          </div>
        )}
        {running && (
          <small className="row justify-center">
            <LoaderCircle className="animate-spin" />
            {t("Running", "运行中")}
          </small>
        )}
        {session.archived ? (
          <Button
            className="m-6 self-center"
            onClick={() => saveSession({ ...session, archived: false })}
          >
            {t("Restore", "恢复")}
          </Button>
        ) : (
          <Composer
            catalog={catalog}
            session={session}
            running={running}
            metrics={metrics}
            setup={setup}
            onSend={() => {
              bottom.current = true;
              end();
            }}
          />
        )}
      </div>
      <ReviewPanel
        session={session}
        slot={reviewSlot}
        version={reviewVersion}
      />
    </div>
  );
}
