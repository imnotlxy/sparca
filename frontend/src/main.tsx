import { lazy, Suspense, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  PanelLeft,
  Bot,
  CornerDownRight,
  LoaderCircle,
  Plus,
  Box,
  ChartNoAxesColumn,
  Archive,
  Settings2,
  Folder,
  ChevronDown,
  ChevronRight,
  MessageSquare,
  ArchiveRestore,
  Search,
  LogOut,
  Check,
} from "lucide-react";
import { Button } from "./ui/button";
import { Form, Logo, Menu, Remove, Title } from "./common";
import {
  useApp,
  useT,
  go,
  update,
  close,
  show,
  saveSession,
  deleteSession,
  watchAgents,
  mobile,
  type Session,
} from "./store";
import { Insights } from "./insights";
import { Settings } from "./settings";
import { Pair, signOut } from "./clients";
import { Environments, EnvironmentForm, newSession } from "./environments";
import "@fontsource-variable/inter";
import "./style.css";

function GroupForm({ session }: { session: Session }) {
  const t = useT();
  const [group, setGroup] = useState(session.group);
  const [newGroup, setNewGroup] = useState("");
  const selected = newGroup.trim() || group;
  const groups = [
    ...new Set(
      useApp((s) => s.sessions)
        .map((x) => x.group)
        .filter(Boolean),
    ),
  ];
  return (
    <Form
      title={t("main.moveToGroup")}
      onSave={() => {
        saveSession({ ...session, group: selected });
        close();
      }}
    >
      <label>
        {t("main.newGroup")}
        <input
          placeholder={t("main.groupName")}
          value={newGroup}
          onChange={(e) => setNewGroup(e.target.value)}
        />
      </label>
      <div className="group-options">
        {["", ...groups].map((name) => (
          <button
            key={name}
            className="row"
            type="button"
            aria-pressed={selected === name}
            onClick={() => {
              setGroup(name);
              setNewGroup("");
            }}
          >
            {name ? <Folder /> : <MessageSquare />}
            <span className="truncate">{name || t("main.ungrouped")}</span>
            {selected === name && <Check className="ml-auto" />}
          </button>
        ))}
      </div>
    </Form>
  );
}
function SessionMenu({ session }: { session: Session }) {
  const t = useT();
  const del = t("common.delete");
  return (
    <Menu
      items={[
        [
          t("common.rename"),
          () =>
            show(
              <Form
                title={t("common.rename")}
                onSave={(data) => {
                  saveSession({
                    ...session,
                    autoName: false,
                    name: String(data.get("name")),
                  });
                  close();
                }}
              >
                <input
                  name="name"
                  required
                  pattern=".*\S.*"
                  defaultValue={session.name}
                />
              </Form>,
            ),
        ],
        [t("main.moveToGroup"), () => show(<GroupForm session={session} />)],
        [
          session.archived ? t("common.restore") : t("main.archive"),
          () => {
            saveSession({ ...session, archived: !session.archived });
            if (useApp.getState().active === session.id)
              go(
                session.archived ? "chat" : "archive",
                session.archived ? session.id : "",
              );
          },
        ],
        [
          <span className="text-red-500">{del}</span>,
          () =>
            show(
              <Form
                title={del}
                action={del}
                onSave={() => {
                  deleteSession(session.id);
                  close();
                }}
              >
                {session.name}?
              </Form>,
            ),
        ],
      ]}
    />
  );
}
function Sidebar() {
  const { active, sessions, page } = useApp(),
    t = useT();
  const [filter, setFilter] = useState<string | null>(null);
  const children = Map.groupBy(
    sessions.filter((s) => s.parent),
    (s) => s.parent,
  );
  const matching = new Set(
    sessions
      .filter((s) => s.name.toLowerCase().includes(filter?.toLowerCase() || ""))
      .map((s) => s.root ?? s.id),
  );
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  function sessionRow(s: Session): React.ReactNode {
    const agents = children.get(s.id);
    const key = filter ? `search:${s.id}` : s.id;
    const open = expanded[key] ?? !!filter;
    return (
      <div key={s.id}>
        <div
          className={
            (s.parent ? "agent-link" : "session") +
            " row " +
            (active === s.id ? "active" : "")
          }
        >
          {agents && (
            <Button
              variant="ghost"
              size="icon-xs"
              aria-expanded={open}
              title={
                open ? t("main.collapseSubagents") : t("main.expandSubagents")
              }
              onClick={() => setExpanded({ ...expanded, [key]: !open })}
            >
              {open ? <ChevronDown /> : <ChevronRight />}
            </Button>
          )}
          <button
            className="row grow h-full text-left"
            onClick={() => go("chat", s.id)}
          >
            {s.parent && <Bot />}
            <span className="truncate">{s.name}</span>
            {s.parent && s.activity !== "idle" && (
              <LoaderCircle
                className="ml-auto animate-spin"
                aria-label={s.activity}
              />
            )}
          </button>
          {!s.parent && <SessionMenu session={s} />}
        </div>
        {agents && open && (
          <div className="agent-tree">{agents.map(sessionRow)}</div>
        )}
      </div>
    );
  }
  const groups = Map.groupBy(
    sessions.filter((s) => !s.parent && !s.archived && matching.has(s.id)),
    (s) => s.group,
  );
  return (
    <aside>
      <div className="brand row">
        <Logo size={29} />
        Sparca
        <Button
          className="ml-auto"
          title={t("main.collapse")}
          size="icon-sm"
          variant="ghost"
          onClick={() => update({ sidebar: false })}
        >
          <PanelLeft />
        </Button>
      </div>
      <Button
        variant="outline"
        className="justify-start mb-3"
        onClick={() => newSession()}
      >
        <Plus />
        {t("common.newSession")}
        <kbd className="ml-auto">Alt N</kbd>
      </Button>
      <nav>
        <button
          className={page === "environments" ? "active" : ""}
          onClick={() => go("environments")}
        >
          <Box />
          {t("common.environments")}
        </button>
        <button
          className={page === "insights" ? "active" : ""}
          onClick={() => go("insights")}
        >
          <ChartNoAxesColumn />
          {t("common.insights")}
        </button>
      </nav>
      <div className="row justify-between mt-5 px-2">
        <small>{t("common.sessions")}</small>
        <Button
          variant="ghost"
          size="icon-xs"
          title={t("main.search")}
          onClick={() => setFilter(filter === null ? "" : null)}
        >
          <Search />
        </Button>
      </div>
      {filter !== null && (
        <input
          autoFocus
          placeholder={t("main.search")}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
      )}
      <div className="history">
        {Array.from(groups, ([group, items]) => (
          <details open key={group}>
            <summary className="row">
              {group ? <Folder /> : <MessageSquare />}
              {group || t("main.ungrouped")}
              <ChevronDown className="ml-auto" />
            </summary>
            {items.map(sessionRow)}
          </details>
        ))}
      </div>
      <nav className="border-t py-3">
        <button
          className={page === "archive" ? "active" : ""}
          onClick={() => go("archive")}
        >
          <Archive />
          {t("main.archived")}
        </button>
        <button
          className={
            !["chat", "environments", "insights", "archive"].includes(page)
              ? "active"
              : ""
          }
          onClick={() => go("appearance")}
        >
          <Settings2 />
          {t("common.settings")}
        </button>
        <button disabled={useApp((s) => s.pending) > 0} onClick={signOut}>
          <LogOut />
          {t("main.signOut")}
        </button>
      </nav>
    </aside>
  );
}
function ArchivePage() {
  const list = useApp((s) => s.sessions).filter((s) => s.archived),
    t = useT();
  return (
    <div className="page">
      <Title title={t("main.archived")} />
      {!list.length && <small>{t("main.noArchivedSessions")}</small>}
      {list.map((s) => (
        <div key={s.id} className="row border-b py-3">
          <Archive />
          <button
            className="grow truncate text-left"
            onClick={() => go("chat", s.id)}
          >
            {s.name}
          </button>
          <Button
            variant="outline"
            size="sm"
            onClick={() => saveSession({ ...s, archived: false })}
          >
            <ArchiveRestore />
            {t("common.restore")}
          </Button>
          <Remove name={s.name} onRemove={() => deleteSession(s.id)} />
        </div>
      ))}
    </div>
  );
}
const Chat = lazy(() => import("./chat"));
function App() {
  const [reviewSlot, setReviewSlot] = useState<HTMLDivElement | null>(null);
  const {
      sidebar,
      page,
      active,
      sessions,
      envs,
      modal,
      theme,
      color,
      language,
      status,
      error,
      pending,
    } = useApp(),
    t = useT();
  const session = sessions.find((x) => x.id === active),
    parent = sessions.find((x) => x.id === session?.parent),
    env =
      session?.pinned ??
      envs.find((x) => x.id === session?.env) ??
      session?.draft;
  useEffect(() => {
    if (status !== "ready") return;
    const controller = new AbortController();
    watchAgents(controller.signal).catch((e) => update({ error: String(e) }));
    return () => controller.abort();
  }, [status]);
  useEffect(() => {
    document.documentElement.lang = language;
    document.documentElement.style.setProperty("--brand", color);
    document.documentElement.dataset.theme = theme;
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const themeColor = document.querySelector<HTMLMetaElement>(
      'meta[name="theme-color"]',
    )!;
    function syncThemeColor() {
      themeColor.content = getComputedStyle(document.body).backgroundColor;
    }
    syncThemeColor();
    dark.addEventListener("change", syncThemeColor);
    return () => dark.removeEventListener("change", syncThemeColor);
  }, [theme, color, language]);
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (
        e.altKey &&
        e.code === "KeyN" &&
        useApp.getState().status === "ready" &&
        !useApp.getState().modal
      ) {
        e.preventDefault();
        newSession();
      }
    }
    function resize() {
      update({ sidebar: !mobile.matches });
    }
    mobile.addEventListener("change", resize);
    window.addEventListener("keydown", shortcut);
    return () => {
      window.removeEventListener("keydown", shortcut);
      mobile.removeEventListener("change", resize);
    };
  }, []);
  useEffect(() => {
    if (!pending) return;
    const warn = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [pending]);
  if (status !== "ready" || error)
    return (
      <div className="blank">
        <Logo size={42} />
        <h1>Sparca</h1>
        {error && (
          <p role="alert" className="muted">
            {error}
          </p>
        )}
        {status === "login" ? (
          <Pair />
        ) : status === "loading" ? (
          <small>{t("common.loading")}</small>
        ) : (
          <Button onClick={() => location.reload()}>
            {t("main.reloadWorkspace")}
          </Button>
        )}
      </div>
    );
  return (
    <>
      {sidebar && (
        <>
          <div className="scrim" onClick={() => update({ sidebar: false })} />
          <Sidebar />
        </>
      )}
      <main>
        {(!sidebar || session) && (
          <header className="row">
            {!sidebar && (
              <Button
                variant="ghost"
                size="icon-sm"
                title={t("main.menu")}
                onClick={() => update({ sidebar: true })}
              >
                <PanelLeft />
              </Button>
            )}
            {session && (env || session.env === "host") && (
              <>
                {parent ? (
                  <button
                    className="row breadcrumb max-w-[35%]"
                    onClick={() => go("chat", parent.id)}
                  >
                    <span className="truncate">{parent.name}</span>
                    <CornerDownRight />
                  </button>
                ) : (
                  session.group && (
                    <span className="breadcrumb">{session.group}　/</span>
                  )
                )}
                <b className="truncate">{session.name}</b>
                <div className="ml-auto" />
                {session.env === "host" ? (
                  <b className="text-amber-700 dark:text-amber-400">
                    {t("common.hostNoIsolation")}
                  </b>
                ) : (
                  env && (
                    <Button
                      variant="outline"
                      size="sm"
                      className="max-w-[42%]"
                      onClick={() =>
                        show(
                          <EnvironmentForm
                            initial={
                              session.draft ??
                              envs.find((e) => e.id === env.id) ??
                              env
                            }
                          />,
                        )
                      }
                    >
                      <i className="dot" />
                      <span className="truncate">{env.name}</span>
                    </Button>
                  )
                )}
                {!parent && <SessionMenu session={session} />}
                <div ref={setReviewSlot} />
              </>
            )}
          </header>
        )}
        {page === "chat" ? (
          session ? (
            <Suspense
              fallback={
                <div className="blank">
                  <Logo />
                </div>
              }
            >
              <Chat
                key={session.id}
                session={session}
                reviewSlot={reviewSlot}
              />
            </Suspense>
          ) : (
            <div className="blank">
              <Logo size={48} />
              <Button onClick={() => newSession()}>
                <Plus />
                {t("common.newSession")}
              </Button>
            </div>
          )
        ) : (
          <div className="scroll">
            {page === "environments" ? (
              <Environments />
            ) : page === "insights" ? (
              <Insights />
            ) : page === "archive" ? (
              <ArchivePage />
            ) : (
              <Settings />
            )}
          </div>
        )}
      </main>
      {modal}
    </>
  );
}
createRoot(document.getElementById("root")!).render(<App />);

if (import.meta.env.PROD && "serviceWorker" in navigator)
  navigator.serviceWorker.register("/sw.js");
