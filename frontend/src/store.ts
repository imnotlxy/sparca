import { i18n } from "./i18n";
export { useT } from "./i18n";
import { create } from "zustand";
import type { ReactNode } from "react";
import type { Detail } from "./activity";
import { api, ApiError } from "./api";

export type Page =
  | "chat"
  | "environments"
  | "insights"
  | "archive"
  | "appearance"
  | "clients"
  | "runners"
  | "models"
  | "providers"
  | "mcp"
  | "prompts"
  | "forge";
export type Model = {
  id: string;
  name: string;
  levels: string[];
  contextWindow?: number;
  maxTokens?: number;
  input?: string[];
  builtin?: boolean;
};
export type Service = {
  id: string;
  kind: "runners" | "providers" | "mcp" | "forge" | "skill";
  name: string;
  endpoint: string;
  user?: string;
  port?: string;
  device?: string;
  socket?: string;
  cacheRoot?: string;
  keepGroups?: boolean;
  hostKey?: string;
  version?: string;
  builtin?: boolean;
  auth?: "API key" | "OAuth";
  apiKey?: boolean;
  oauth?: boolean;
  ambient?: boolean;
  expired?: boolean;
  login?: string;
  models?: Model[];
  enabled?: boolean;
  tokenRef?: string;
  tokenHeader?: "Authorization" | "x-api-key";
  env?: string;
  environmentPermissions?: Record<string, Rules>;
  permissions?: Rules;
  overrides?: Record<string, Rules>;
};
export type Rules = Record<string, "allow" | "ask" | "deny">;
export type Credential = {
  kind: "env" | "header";
  host: string;
  key: string;
  value?: string;
  ref?: string;
};
export type GitRead = "attached" | "all";
export type Environment = {
  gitRead?: GitRead;
  id: string;
  name: string;
  image: string;
  runner: string;
  script: string;
  afterCheckout?: string;
  variables?: Record<string, string>;
  repositories?: Repository[];
  network: "restricted" | "packages" | "open";
  hosts: string;
  credentials: Credential[];
};
export type Repository = {
  url: string;
  branch: string;
  forge?: string;
  directory?: string;
};
type ModelChoice = { model: string; level: string };
export type Session = {
  autoName?: boolean;
  id: string;
  parent?: string;
  root?: string;
  activity?: "queued" | "running" | "idle";
  name: string;
  group: string;
  env: string;
  repositories: Repository[];
  branches?: Record<string, string>;
  draft?: Environment;
  pinned?: Environment;
  archived?: boolean;
  model?: string;
  level?: string;
};
export const levels = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
];
const services: Service[] = [
  {
    kind: "forge",
    id: "github",
    name: "GitHub",
    endpoint: "https://github.com",
    builtin: true,
  },
];
export const newId = () => crypto.randomUUID();
export const freshEnv = (): Environment => ({
  id: newId(),
  name: "",
  runner: "local",
  image:
    "docker.io/alpine/git@sha256:af4922c521d27bb75cb34e3c88c763134fec1d454a8e1f857a17558f5ea52fb1",
  script: "",
  afterCheckout: "",
  variables: {},
  repositories: [],
  network: "restricted",
  hosts: "",
  credentials: [],
});
type Layer = {
  promptPermissions?: Rules;
  instructions?: string;
  defaultModel?: ModelChoice;
};
export type PendingMessage = {
  session: string;
  messageId: string;
  text: string;
  mode: "steer" | "queue";
  files: { id: string; name: string }[];
};
type State = {
  messages: PendingMessage[];
  layers: Record<string, Layer>;
  promptPermissions: Rules;
  syncedRevision: number;
  defaultModel?: ModelChoice;
  lastModel?: ModelChoice;
  lastEnvironment?: string;
  detail: Detail;
  status: "login" | "loading" | "ready" | "error";
  error: string;
  pending: number;
  page: Page;
  active: string;
  sidebar: boolean;
  language: string;
  theme: string;
  color: string;
  modal: ReactNode;
  services: Service[];
  envs: Environment[];
  sessions: Session[];
  instructions: string;
  gitIdentity?: { name: string; email: string };
  gitRead: GitRead;
  containerTtlDays: number;
  idleMinutes: number;
  cacheRoot: string;
  keepGroups: boolean;
};
export const mobile = matchMedia("(max-width: 760px)");
export const useApp = create<State>(() => ({
  page: "chat",
  active: "",
  status: "loading",
  error: "",
  pending: 0,
  sidebar: !mobile.matches,
  language: i18n.resolvedLanguage ?? "en",
  theme: "system",
  detail: "compact",
  color: "#087e70",
  modal: null,
  services,
  envs: [{ ...freshEnv(), id: "default", name: "Alpine" }],
  sessions: [],
  layers: {},
  promptPermissions: {},
  syncedRevision: 0,
  messages: [],
  instructions: "",
  containerTtlDays: 7,
  idleMinutes: 30,
  gitRead: "attached",
  cacheRoot: "",
  keepGroups: false,
}));
export const update = useApp.setState;
export const close = () => update({ modal: null });
export const show = (modal: ReactNode) => update({ modal });
export const go = (page: Page, active = "") =>
  update((s) => ({
    page,
    active,
    modal: null,
    sidebar: s.sidebar && !mobile.matches,
  }));

export function upsert<T extends { id: string }>(list: T[], item: T) {
  return list.some((x) => x.id === item.id)
    ? list.map((x) => (x.id === item.id ? item : x))
    : [item, ...list];
}
export function saveLayer(env: string, patch: Layer) {
  if (!env) return update(patch);
  update(({ layers }) => ({
    layers: { ...layers, [env]: { ...layers[env], ...patch } },
  }));
}
export function removeEnvironment(id: string) {
  update((s) => {
    const layers = { ...s.layers };
    delete layers[id];
    const services = s.services
      .filter((service) => service.env !== id)
      .map((service) => {
        if (!service.environmentPermissions?.[id]) return service;
        const environmentPermissions = { ...service.environmentPermissions };
        delete environmentPermissions[id];
        return { ...service, environmentPermissions };
      });
    return { envs: s.envs.filter((env) => env.id !== id), layers, services };
  });
}
export function newSessionEnvironment({
  envs,
  lastEnvironment,
}: Pick<State, "envs" | "lastEnvironment">) {
  return lastEnvironment === "host" ||
    envs.some((e) => e.id === lastEnvironment)
    ? lastEnvironment!
    : (envs[0]?.id ?? "new");
}
export function createSession(session: Session) {
  const { layers, defaultModel, lastModel } = useApp.getState();
  saveSession({
    ...(layers[session.env]?.defaultModel ?? defaultModel ?? lastModel),
    ...session,
  });
  go("chat", session.id);
}
export function saveSession(session: Session) {
  update((s) => ({ sessions: upsert(s.sessions, session) }));
  persist(`sessions/${session.id}`, session);
}
export function deleteSession(id: string) {
  update((s) => ({
    sessions: s.sessions.filter((x) => x.id !== id && x.root !== id),
  }));
  persist(`sessions/${id}`);
  if (useApp.getState().active === id) go("chat");
}
export function saveService(service: Service) {
  if (service.kind === "providers") {
    const { id, kind, name, endpoint, builtin, models } = service;
    service = {
      id,
      kind,
      name,
      endpoint,
      builtin,
      models: models?.filter((m) => !m.builtin),
    };
  }
  update((s) => ({ services: upsert(s.services, service) }));
  close();
}

const keys = [
  "layers",
  "promptPermissions",
  "defaultModel",
  "detail",
  "theme",
  "color",
  "language",
  "instructions",
  "gitIdentity",
  "gitRead",
  "containerTtlDays",
  "idleMinutes",
  "cacheRoot",
  "keepGroups",
  "services",
  "envs",
  "lastEnvironment",
] as const;
type Settings = Pick<State, (typeof keys)[number]>;
type Versioned<T> = T & { revision: number };
type Workspace = {
  since: number;
  lastModel: ModelChoice | null;
  settings: Partial<Versioned<Omit<Settings, "detail">>> & {
    detail?: Detail | "text-only";
    zh?: boolean;
  };
  sessions: Versioned<Session>[];
};
const versions = new Map<string, number>();
function serverSettings(settings: Workspace["settings"]) {
  const patch: Partial<Settings> = {};
  const defaults = useApp.getInitialState();
  for (const key of keys)
    Object.assign(patch, { [key]: settings[key] ?? defaults[key] });
  if (!settings.language && settings.zh !== undefined)
    patch.language = settings.zh ? "zh" : "en";
  if (settings.detail === "text-only") patch.detail = "quiet";
  const syncedRevision = settings.revision ?? 0;
  versions.set("settings", syncedRevision);
  return { ...patch, syncedRevision };
}

let since = 0;
export async function watchAgents(signal: AbortSignal) {
  let cursor = "";
  while (!signal.aborted) {
    try {
      const batch = await api<{
        version: string;
        settings: Workspace["settings"] | null;
        messages: PendingMessage[];
        agents: Versioned<Session>[];
        names: Record<string, string>;
        since: number;
        lastModel: ModelChoice | null;
      } | null>(
        `agents?since=${since}&settings=${versions.get("settings") ?? 0}${cursor}`,
        { signal },
      );
      if (!batch) continue;
      since = batch.since;
      cursor = `&after=${batch.version}`;
      if (batch.settings) {
        await flush();
        if ((batch.settings.revision ?? 0) > (versions.get("settings") ?? 0))
          update(serverSettings(batch.settings));
      }
      const roots = useApp.getState().sessions.filter((s) => !s.parent);
      const ids = new Set(roots.map((s) => s.id));
      const agents = batch.agents.filter((s) => ids.has(s.root!));
      const local = new Map(useApp.getState().sessions.map((s) => [s.id, s]));
      update({
        messages: batch.messages,
        lastModel: batch.lastModel ?? undefined,
        sessions: [
          ...roots.map((s) =>
            s.autoName && batch.names[s.id]
              ? { ...s, name: batch.names[s.id], autoName: false }
              : s,
          ),
          ...agents.map((agent) => {
            const key = `sessions/${agent.id}`;
            const current = local.get(agent.id);
            if (current && (versions.get(key) ?? 0) >= agent.revision)
              return { ...current, activity: agent.activity };
            versions.set(key, agent.revision);
            return agent;
          }),
        ],
      });
    } catch (error) {
      if (signal.aborted) return;
      if (error instanceof ApiError && error.status === 401) {
        location.reload();
        return;
      }
      if (error instanceof ApiError && error.status < 500) throw error;
      await new Promise((resolve) => setTimeout(resolve, 1500));
    }
  }
}
export async function promote(
  session: Session,
  seq: number,
  name: string,
  overwrite: boolean,
) {
  await flush();
  const path = `sessions/${session.id}`;
  await api(`${path}/environment/${seq}`, {
    method: "PUT",
    body: JSON.stringify({
      name,
      overwrite,
      revision: versions.get(path),
      settings: { revision: versions.get("settings") },
    }),
  });
  close();
  await loadWorkspace();
}
export async function loadWorkspace() {
  update({ status: "loading", error: "" });
  try {
    const workspace = await api<Workspace>("workspace");
    const { settings, sessions, lastModel } = workspace;
    since = workspace.since;
    for (const s of sessions) versions.set(`sessions/${s.id}`, s.revision);
    const last = sessionStorage.getItem("active");
    update({
      ...serverSettings(settings),
      lastModel: lastModel ?? undefined,
      status: "ready",
      sessions,
      active: sessions.find((s) => s.id === last)?.id ?? "",
    });
  } catch (e) {
    const login = e instanceof ApiError && e.status === 401;
    update({
      status: login ? "login" : "error",
      error: login ? "" : String(e),
    });
  }
}

let writes = Promise.resolve();
export async function flush() {
  await writes;
  if (useApp.getState().error) throw Error(useApp.getState().error);
}
function persist(path: string, data?: object) {
  update((s) => ({ pending: s.pending + 1 }));
  writes = writes.then(async () => {
    if (useApp.getState().error) return;
    try {
      const result = await api<{ revision: number }>(
        path,
        data
          ? {
              method: "PUT",
              body: JSON.stringify({ ...data, revision: versions.get(path) }),
            }
          : { method: "DELETE" },
      );
      if (data) versions.set(path, result.revision);
      else versions.delete(path);
      update((s) => ({ pending: s.pending - 1 }));
    } catch (e) {
      update({ error: String(e), pending: 0 });
    }
  });
}
useApp.subscribe((state, prev) => {
  if (state.language !== prev.language)
    void i18n.changeLanguage(state.language);
  if (state.status !== "ready") return;
  if (state.active !== prev.active)
    sessionStorage.setItem("active", state.active);
  if (prev.status !== "ready" || state.syncedRevision !== prev.syncedRevision)
    return;
  if (keys.some((key) => state[key] !== prev[key])) {
    persist(
      "settings",
      Object.fromEntries(keys.map((key) => [key, state[key]])),
    );
  }
});
void loadWorkspace();
