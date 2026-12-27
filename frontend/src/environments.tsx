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
  removeEnvironment,
  type Environment,
  type Credential,
  type Repository,
  newSessionEnvironment,
} from "./store";

function useNetworks() {
  const t = useT();
  return {
    restricted: t("environments.restricted"),
    packages: t("environments.packageManagers"),
    open: t("environments.unrestricted"),
  };
}
function useRunners() {
  const t = useT();
  return [
    { id: "local", name: t("environments.local") },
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
          aria-label={t("environments.type")}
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
          <option value="env">{t("environments.environmentVariable")}</option>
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
          placeholder={t("common.name")}
          value={value.key}
          onChange={(e) => set({ ...value, key: e.target.value })}
        />
        <input
          required={!value.ref}
          type="password"
          placeholder={value.ref ? t("common.saved") : t("environments.value")}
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
      action={layoutChanged ? t("environments.reviewWithPi") : undefined}
      title={
        initial.name
          ? t("environments.editEnvironment")
          : t("environments.newEnvironment")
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
      {initial.name && <small>{t("environments.pinnedNotice")}</small>}
      <label>
        {t("common.name")}
        <input {...field("name")} required pattern=".*\S.*" />
      </label>
      <div className="grid grid-cols-2 gap-3">
        <label>
          {t("environments.podmanImage")}
          <input required {...field("image")} />
        </label>
        <label>
          {t("environments.device")}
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
      {layoutChanged && <small>{t("environments.trialNotice")}</small>}
      <div className="row justify-between">
        <b>{t("environments.environmentVariables")}</b>
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => setVariables([...variables, ["", ""]])}
        >
          <Plus />
          {t("common.add")}
        </Button>
      </div>
      {variables.map(([key, value], i) => (
        <div className="row" key={i}>
          <input
            required
            pattern="[A-Za-z_][A-Za-z0-9_]*"
            placeholder={t("common.name")}
            value={key}
            ref={(el) => {
              el?.setCustomValidity(
                variables.some(([k], j) => i !== j && k === key)
                  ? t("environments.duplicateName")
                  : "",
              );
            }}
            onChange={(e) =>
              setVariables(variables.with(i, [e.target.value, value]))
            }
          />
          <input
            placeholder={t("environments.value")}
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
        {t("environments.setupOncePerImageIn")}
        <textarea rows={3} className="font-mono" {...field("script")} />
      </label>
      <label>
        {t("environments.afterCheckout")}
        <textarea rows={4} className="font-mono" {...field("afterCheckout")} />
        <small>{t("environments.workspaceHelp")}</small>
      </label>
      <GitReadField
        inherit
        value={env.gitRead}
        onChange={(gitRead) => set({ ...env, gitRead })}
      />
      <label>
        {t("environments.networkAccess")}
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
          {t("environments.allowedHosts")}
          <textarea {...field("hosts")} placeholder="github.com" />
        </label>
      )}
      <div className="row justify-between">
        <b>{t("environments.credentials")}</b>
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
          {t("common.add")}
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
          {t("environments.configureAndTestWithPi")}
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
      <Title title={t("common.environments")}>
        <Button onClick={() => show(<EnvironmentForm initial={freshEnv()} />)}>
          <Plus />
          {t("environments.newEnvironment")}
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
                  title={t("common.edit")}
                  onClick={() => show(<EnvironmentForm initial={env} />)}
                >
                  <Pencil />
                </Button>
                <Remove
                  name={env.name}
                  disabled={count > 0}
                  onRemove={() => removeEnvironment(env.id)}
                />
              </div>
              <code>{env.image}</code>
              {env.repositories?.map((r) => (
                <small key={r.directory}>
                  {r.directory} · {r.branch || t("common.defaultBranch")}
                </small>
              ))}
              <div className="row">
                <Button variant="outline" size="sm" onClick={() => author(env)}>
                  {t("environments.reviseWithPi")}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={async () => {
                    try {
                      await api(`environments/${env.id}/cache`, {
                        method: "DELETE",
                      });
                      setMessage(t("environments.cacheCleared"));
                    } catch (e) {
                      setMessage(String(e));
                    }
                  }}
                >
                  {t("environments.clearCache")}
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
                <small>{t("environments.sessions", { count })}</small>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => newSession(env.id)}
                >
                  <Plus />
                  {t("common.newSession")}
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
  const [id, setId] = useState(
    () => initial || newSessionEnvironment(useApp.getState()),
  );
  const [name, setName] = useState("");
  const [envName, setEnvName] = useState("");
  const [repositories, setRepositories] = useState<Repository[]>([]);
  const [branches, setBranches] = useState<Record<string, string>>({});
  const [gitRead, setGitRead] = useState<Environment["gitRead"]>();
  const [network, setNetwork] = useState<Environment["network"]>("packages");
  const networks = useNetworks();
  const runners = useRunners();
  const [runner, setRunner] = useState("local");
  function start(env: Environment | "host", setup = false) {
    const id = newId();
    update({ lastEnvironment: env === "host" ? env : env.id });
    createSession({
      autoName: !name.trim(),
      name: name.trim() || t("environments.untitledSession"),
      env: env === "host" ? env : env.id,
      repositories: [],
      branches,
      draft: setup && env !== "host" ? env : undefined,
      id,
      group: "",
    });
  }
  return (
    <Form
      title={t("common.newSession")}
      action={id === "new" ? t("common.configure") : t("environments.create")}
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
        } else start(id === "host" ? id : envs.find((x) => x.id === id)!);
      }}
    >
      <label>
        {t("environments.sessionName")}
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={t("environments.generateFromTheFirstMessage")}
        />
      </label>
      <label>
        {t("environments.environment")}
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
          <option value="host">{t("common.host")}</option>
          <option value="new">＋ {t("environments.newEnvironment")}</option>
          <option value="ai">{t("environments.setUpWithPi")}</option>
        </select>
      </label>
      {id === "host" && (
        <p className="rounded-lg border p-3 text-sm text-amber-700 dark:text-amber-400">
          {t("environments.hostWarning")}
        </p>
      )}
      {id === "ai" && (
        <label>
          {t("environments.environmentName")}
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
            {t("environments.device")}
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
            {t("environments.networkAccess")}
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
              {dir} · {t("common.branch")}
              <input
                placeholder={repo.branch || t("common.defaultBranch")}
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
