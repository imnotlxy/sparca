import { useState } from "react";
import { api } from "./api";
import { Box, Globe, Server, Plus, Pencil, KeyRound, X } from "lucide-react";
import { Button } from "./ui/button";
import { Form, Remove, Title } from "./common";
import {
  Repositories,
  directories,
  GitReadField,
  GitReadSummary,
} from "./repositories";
import {
  useApp,
  update,
  useT,
  show,
  close,
  newId,
  freshEnv,
  upsert,
  createSession,
  type Environment,
  type Credential,
  type Repository,
} from "./store";

function useNetworks() {
  const t = useT();
  return {
    restricted: t("Restricted", "受限"),
    packages: t("Package managers", "允许包管理器"),
    open: t("Unrestricted", "无限制"),
  };
}
function useRunners() {
  const t = useT();
  return [
    { id: "local", name: t("Local", "本机") },
    ...useApp((s) => s.services).filter((x) => x.kind === "runners"),
  ];
}
function CredentialFields({
  value,
  set,
  remove,
}: {
  value: Credential;
  set: (value: Credential) => void;
  remove: () => void;
}) {
  const t = useT();
  return (
    <div className="card stack">
      <div className="row">
        <select
          aria-label={t("Type", "类型")}
          value={value.kind}
          onChange={(e) =>
            set({
              ...value,
              kind: e.target.value as Credential["kind"],
              key: e.target.value === "header" ? "Authorization" : "",
            })
          }
        >
          <option value="header">HTTPS header</option>
          <option value="env">
            {t("Environment variable (not recommended)", "环境变量（不推荐）")}
          </option>
        </select>
        <Button type="button" variant="ghost" size="icon" onClick={remove}>
          <X />
        </Button>
      </div>
      {value.kind === "header" && (
        <input
          required
          placeholder="api.example.com"
          value={value.host}
          onChange={(e) => set({ ...value, host: e.target.value })}
        />
      )}
      <div className="row">
        <input
          required
          placeholder={t("Name", "名称")}
          value={value.key}
          onChange={(e) => set({ ...value, key: e.target.value })}
        />
        <input
          required={!value.ref}
          type="password"
          placeholder={value.ref ? t("Saved", "已保存") : t("Value", "值")}
          value={value.value || ""}
          onChange={(e) => set({ ...value, value: e.target.value })}
        />
      </div>
    </div>
  );
}
export function EnvironmentForm({
  initial,
  done = close,
}: {
  initial: Environment;
  done?: (env: Environment) => void;
}) {
  const t = useT(),
    networks = useNetworks(),
    runners = useRunners();
  const [env, set] = useState(initial);
  const layoutChanged =
    !!initial.name &&
    JSON.stringify(initial.repositories ?? []) !==
      JSON.stringify(env.repositories ?? []);
  const [variables, setVariables] = useState(
    Object.entries(initial.variables ?? {}),
  );
  function field(key: keyof Environment) {
    return {
      value: String(env[key] ?? ""),
      onChange: (
        e: React.ChangeEvent<
          HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement
        >,
      ) => set({ ...env, [key]: e.target.value }),
    };
  }
  const credentials = env.credentials;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const setCredentials = (credentials: Credential[]) =>
    set({ ...env, credentials });
  return (
    <Form
      action={layoutChanged ? t("Review with Pi", "交给 Pi 验证") : undefined}
      title={
        initial.name
          ? t("Edit environment", "编辑环境")
          : t("New environment", "新建环境")
      }
      onSave={async (form) => {
        if (busy) return;
        setBusy(true);
        try {
          const saved = {
            ...env,
            repositories: directories(env.repositories ?? []),
            variables: Object.fromEntries(variables),
            credentials: await Promise.all(
              credentials.map((c) =>
                c.value
                  ? api<Credential>("secrets", {
                      method: "PUT",
                      body: JSON.stringify(c),
                    })
                  : { ...c, value: undefined },
              ),
            ),
          };
          if (form.has("author") || layoutChanged) return author(saved);
          update((s) => ({ envs: upsert(s.envs, saved) }));
          done(saved);
        } catch (e) {
          setError(String(e));
        } finally {
          setBusy(false);
        }
      }}
    >
      {error && (
        <p role="alert" className="text-red-500">
          {error}
        </p>
      )}
      {initial.name && (
        <small>
          {t(
            "Sessions that have already run keep their original environment.",
            "已运行的会话保留原环境。",
          )}
        </small>
      )}
      <label>
        {t("Name", "名称")}
        <input {...field("name")} required pattern=".*\S.*" />
      </label>
      <div className="grid grid-cols-2 gap-3">
        <label>
          {t("Podman image", "Podman 镜像")}
          <input required {...field("image")} />
        </label>
        <label>
          {t("Device", "设备")}
          <select {...field("runner")}>
            {runners.map((r) => (
              <option key={r.id} value={r.id}>
                {r.name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <Repositories
        value={env.repositories ?? []}
        onChange={(repositories) => set({ ...env, repositories })}
      />
      {layoutChanged && (
        <small>
          {t(
            "Pi will test the revised layout before you replace the environment or save a copy.",
            "Pi 将验证新的仓库布局，之后可覆盖环境或另存。",
          )}
        </small>
      )}
      <div className="row justify-between">
        <b>{t("Environment variables", "环境变量")}</b>
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => setVariables([...variables, ["", ""]])}
        >
          <Plus />
          {t("Add", "添加")}
        </Button>
      </div>
      {variables.map(([key, value], i) => (
        <div className="row" key={i}>
          <input
            required
            pattern="[A-Za-z_][A-Za-z0-9_]*"
            placeholder={t("Name", "名称")}
            value={key}
            ref={(el) => {
              el?.setCustomValidity(
                variables.some(([k], j) => i !== j && k === key)
                  ? t("Duplicate name", "名称重复")
                  : "",
              );
            }}
            onChange={(e) =>
              setVariables(variables.with(i, [e.target.value, value]))
            }
          />
          <input
            placeholder={t("Value", "值")}
            value={value}
            onChange={(e) =>
              setVariables(variables.with(i, [key, e.target.value]))
            }
          />
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            onClick={() => setVariables(variables.toSpliced(i, 1))}
          >
            <X />
          </Button>
        </div>
      ))}
      <label>
        {t("Setup · once per image, in /", "Setup · 构建镜像时在 / 执行")}
        <textarea rows={3} className="font-mono" {...field("script")} />
      </label>
      <label>
        {t(
          "After checkout · once per workspace, in /workspace",
          "After checkout · 每个工作区在 /workspace 执行一次",
        )}
        <textarea rows={4} className="font-mono" {...field("afterCheckout")} />
        <small>
          {t(
            "All repositories and a private snapshot of /cache are available here.",
            "此时所有仓库已就绪，并挂载了 /cache 的私有快照。",
          )}
        </small>
      </label>
      <GitReadField
        inherit
        value={env.gitRead}
        onChange={(gitRead) => set({ ...env, gitRead })}
      />
      <label>
        {t("Network access", "网络权限")}
        <select {...field("network")}>
          {Object.entries(networks).map(([id, label]) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
      </label>
      {env.network !== "open" && (
        <label>
          {t("Allowed hosts", "白名单")}
          <textarea {...field("hosts")} placeholder="github.com" />
        </label>
      )}
      <div className="row justify-between">
        <b>{t("Credentials", "凭据")}</b>
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() =>
            setCredentials([
              ...credentials,
              { kind: "header", key: "Authorization", host: "", value: "" },
            ])
          }
        >
          <Plus />
          {t("Add", "添加")}
        </Button>
      </div>
      {credentials.map((c, i) => (
        <CredentialFields
          key={i}
          value={c}
          set={(value) =>
            setCredentials(
              credentials.with(
                i,
                c.kind === value.kind &&
                  c.host === value.host &&
                  c.key === value.key
                  ? value
                  : { ...value, ref: undefined },
              ),
            )
          }
          remove={() => setCredentials(credentials.toSpliced(i, 1))}
        />
      ))}
      {!layoutChanged && (
        <Button type="submit" variant="outline" name="author" disabled={busy}>
          {t("Configure and test with Pi", "让 Pi 配置并验证")}
        </Button>
      )}
    </Form>
  );
}
function author(env: Environment) {
  const id = newId();
  createSession({
    id,
    env: env.id,
    name: env.name,
    draft: env,
    group: "",
    repositories: [],
  });
}
export function Environments() {
  const { envs, sessions } = useApp(),
    t = useT(),
    networks = useNetworks(),
    runners = useRunners();
  const [message, setMessage] = useState("");
  return (
    <div className="page">
      <Title title={t("Environments", "环境")}>
        <Button onClick={() => show(<EnvironmentForm initial={freshEnv()} />)}>
          <Plus />
          {t("New environment", "新建环境")}
        </Button>
      </Title>
      {message && <p role="status">{message}</p>}
      <div className="cards">
        {envs.map((env) => {
          const count = sessions.filter((x) => x.env === env.id).length;
          return (
            <article className="card stack" key={env.id}>
              <div className="row">
                <span className="tile">
                  <Box />
                </span>
                <h2 className="grow truncate">{env.name}</h2>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  title={t("Edit", "编辑")}
                  onClick={() => show(<EnvironmentForm initial={env} />)}
                >
                  <Pencil />
                </Button>
                <Remove
                  name={env.name}
                  disabled={count > 0}
                  onRemove={() =>
                    update({ envs: envs.filter((x) => x !== env) })
                  }
                />
              </div>
              <code>{env.image}</code>
              {env.repositories?.map((r) => (
                <small key={r.directory}>
                  {r.directory} · {r.branch || t("Default branch", "默认分支")}
                </small>
              ))}
              <div className="row">
                <Button variant="outline" size="sm" onClick={() => author(env)}>
                  {t("Revise with Pi", "让 Pi 修改")}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={async () => {
                    try {
                      await api(`environments/${env.id}/cache`, {
                        method: "DELETE",
                      });
                      setMessage(t("Cache cleared", "缓存已清空"));
                    } catch (e) {
                      setMessage(String(e));
                    }
                  }}
                >
                  {t("Clear cache", "清空缓存")}
                </Button>
              </div>
              <div className="row muted">
                <Server />
                {runners.find((r) => r.id === env.runner)?.name}
              </div>
              <div className="row muted">
                <Globe />
                {networks[env.network]}
                <KeyRound className="ml-auto" />
                {env.credentials.length}
              </div>
              <GitReadSummary value={env.gitRead} />
              <div className="row justify-between border-t pt-3">
                <small>
                  {count} {t(count === 1 ? "session" : "sessions", "个会话")}
                </small>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => newSession(env.id)}
                >
                  <Plus />
                  {t("New session", "新建会话")}
                </Button>
              </div>
            </article>
          );
        })}
      </div>
    </div>
  );
}
export function newSession(env?: string) {
  show(<NewSession initial={env} />);
}
function NewSession({ initial }: { initial?: string }) {
  const t = useT(),
    envs = useApp((s) => s.envs);
  const [id, setId] = useState(initial || envs[0]?.id || "new");
  const [name, setName] = useState("");
  const [envName, setEnvName] = useState("");
  const [repositories, setRepositories] = useState<Repository[]>([]);
  const [branches, setBranches] = useState<Record<string, string>>({});
  const [gitRead, setGitRead] = useState<Environment["gitRead"]>();
  const [network, setNetwork] = useState<Environment["network"]>("packages");
  const networks = useNetworks();
  const runners = useRunners();
  const [runner, setRunner] = useState("local");
  function start(env: Environment, setup = false) {
    const id = newId();
    createSession({
      autoName: !name.trim(),
      name: name.trim() || t("New session", "新会话"),
      env: env.id,
      repositories: [],
      branches,
      draft: setup ? env : undefined,
      id,
      group: "",
    });
  }
  return (
    <Form
      title={t("New session", "新建会话")}
      action={id === "new" ? t("Configure", "配置") : t("Create", "创建")}
      onSave={() => {
        if (id === "new")
          show(<EnvironmentForm initial={freshEnv()} done={start} />);
        else if (id === "ai") {
          start(
            {
              ...freshEnv(),
              name: envName.trim(),
              network,
              gitRead,
              runner,
              repositories: directories(repositories),
            },
            true,
          );
        } else start(envs.find((x) => x.id === id)!);
      }}
    >
      <label>
        {t("Session name", "会话名称")}
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={t(
            "Generate from the first message",
            "留空则根据首条消息自动生成",
          )}
        />
      </label>
      <label>
        {t("Environment", "环境")}
        <select
          value={id}
          onChange={(e) => {
            setId(e.target.value);
            setBranches({});
          }}
        >
          {envs.map((env) => (
            <option key={env.id} value={env.id}>
              {env.name}
            </option>
          ))}
          <option value="new">＋ {t("New environment", "新建环境")}</option>
          <option value="ai">{t("Set up with Pi", "让 Pi 配置")}</option>
        </select>
      </label>
      {id === "ai" && (
        <label>
          {t("Environment name", "环境名称")}
          <input
            required
            pattern=".*\S.*"
            value={envName}
            onChange={(e) => setEnvName(e.target.value)}
          />
        </label>
      )}
      {id === "ai" && (
        <>
          <label>
            {t("Device", "设备")}
            <select value={runner} onChange={(e) => setRunner(e.target.value)}>
              {runners.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          </label>
          <GitReadField inherit value={gitRead} onChange={setGitRead} />
          <label>
            {t("Network access", "网络权限")}
            <select
              value={network}
              onChange={(e) =>
                setNetwork(e.target.value as Environment["network"])
              }
            >
              {Object.entries(networks).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
          <Repositories value={repositories} onChange={setRepositories} />
        </>
      )}
      {envs
        .find((e) => e.id === id)
        ?.repositories?.map((repo) => {
          const dir = repo.directory!;
          return (
            <label key={dir}>
              {dir} · {t("Branch", "分支")}
              <input
                placeholder={repo.branch || t("Default branch", "默认分支")}
                value={branches[dir] ?? ""}
                onChange={(e) =>
                  setBranches({ ...branches, [dir]: e.target.value.trim() })
                }
              />
            </label>
          );
        })}
    </Form>
  );
}
