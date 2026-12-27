import { useState } from "react";
import { useModels, thinkingLevel } from "./models";
import { ProviderConnection, useProviders } from "./providers";
import { api } from "./api";
import { GitReadField } from "./repositories";
import { Clients } from "./clients";
import {
  Monitor,
  Moon,
  Sun,
  Palette,
  Brain,
  Server,
  Blocks,
  Plug,
  BookOpen,
  GitFork,
  Plus,
  Pencil,
  Check,
  LogOut,
  KeyRound,
  ChevronRight,
} from "lucide-react";
import { Button } from "./ui/button";
import { actionLabels, Form, GitIdentityForm, Remove, Title } from "./common";
import {
  useApp,
  useT,
  update,
  show,
  newId,
  go,
  saveService,
  type Rules,
  saveLayer,
  levels,
  upsert,
  type Model,
  type Service,
} from "./store";

function useSections() {
  const t = useT();
  return [
    ["appearance", Palette, t("settings.appearance")],
    ["clients", Monitor, t("common.clients")],
    ["runners", Server, t("settings.devices")],
    ["models", Brain, t("settings.models")],
    ["providers", Blocks, t("settings.providers")],
    ["mcp", Plug, "MCP"],
    ["prompts", BookOpen, t("settings.instructions")],
    ["forge", GitFork, t("settings.gitPlatforms")],
  ] as const;
}
function Scope({
  value,
  onChange,
}: {
  value: string;
  onChange: (id: string) => void;
}) {
  const t = useT(),
    envs = useApp((s) => s.envs);
  return (
    <label className="mb-4">
      {t("settings.scope")}
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{t("common.global")}</option>
        {envs.map((e) => (
          <option key={e.id} value={e.id}>
            {e.name}
          </option>
        ))}
        <option value="host">{t("common.host")}</option>
      </select>
    </label>
  );
}
function ModelDefaults({ env }: { env: string }) {
  const t = useT();
  const { defaultModel, layers } = useApp();
  const choice = env ? layers[env]?.defaultModel : defaultModel;
  const { models, depths, loading, error } = useModels();
  const model = models.find((m) => m.id === choice?.model);
  return (
    <div className="stack">
      <h2>{t("settings.newSessions")}</h2>
      <label>
        {t("settings.defaultModel")}
        <select
          value={choice?.model ?? ""}
          disabled={loading}
          onChange={(e) => {
            const selected = models.find((m) => m.id === e.target.value);
            saveLayer(env, {
              defaultModel: selected
                ? { model: selected.id, level: thinkingLevel(selected) }
                : undefined,
            });
          }}
        >
          <option value="">
            {env ? t("settings.inheritGlobalDefault") : ""}
            {env ? " · " : ""}
            {env && defaultModel ? defaultModel.model : t("settings.lastUsed")}
          </option>
          {choice && !model && (
            <option disabled value={choice.model}>
              {choice.model} ·{" "}
              {loading ? t("common.loading") : t("settings.unavailable")}
            </option>
          )}
          {models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name} · {m.provider}
            </option>
          ))}
        </select>
      </label>
      {model && (
        <label>
          {t("settings.thinkingLevel")}
          <select
            disabled={model.levels.length === 1}
            value={thinkingLevel(model, choice?.level)}
            onChange={(e) =>
              saveLayer(env, {
                defaultModel: { model: model.id, level: e.target.value },
              })
            }
          >
            {model.levels.map((level) => (
              <option key={level} value={level}>
                {depths[level] ?? level}
              </option>
            ))}
          </select>
        </label>
      )}
      {!choice && !(env && defaultModel) && (
        <small>{t("settings.lastModelHelp")}</small>
      )}
      {error && <p role="alert">{error}</p>}
      {!loading && !error && !models.length && (
        <Button onClick={() => go("providers")}>
          {t("common.connectProvider")}
        </Button>
      )}
    </div>
  );
}
function Appearance() {
  const { theme, language, color, detail } = useApp(),
    t = useT();
  const presets = {
    everything: [t("settings.everything"), t("settings.everythingHelp")],
    detailed: [t("settings.detailed"), t("settings.detailedHelp")],
    compact: [t("settings.compact"), t("settings.compactHelp")],
    quiet: [t("settings.quiet"), t("settings.quietHelp")],
  };
  return (
    <div className="stack">
      <h2>{t("settings.theme")}</h2>
      <div className="grid grid-cols-3 gap-3">
        {(
          [
            ["light", Sun, t("settings.light")],
            ["dark", Moon, t("settings.dark")],
            ["system", Monitor, t("settings.system")],
          ] as const
        ).map(([id, Icon, label]) => (
          <button
            key={id}
            className={"preview " + id}
            aria-pressed={theme === id}
            onClick={() => update({ theme: id })}
          >
            <div>
              <i />
              <i />
              <i />
            </div>
            <span className="row justify-center">
              <Icon />
              {label}
            </span>
          </button>
        ))}
      </div>
      <h2 className="mt-4">{t("settings.accentColor")}</h2>
      <div className="row">
        {["#087e70", "#3169ce", "#7554ce", "#c53c73", "#bb591d", "#586475"].map(
          (x) => (
            <button
              key={x}
              aria-label={x}
              className="swatch"
              onClick={() => update({ color: x })}
              style={{ background: x }}
            >
              {x === color && <Check />}
            </button>
          ),
        )}
      </div>
      <label className="mt-4">
        {t("settings.conversationDetail")}
        <select
          value={detail}
          onChange={(e) => update({ detail: e.target.value as typeof detail })}
        >
          {Object.entries(presets).map(([value, [label]]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
        <small className="muted">{presets[detail][1]}</small>
      </label>
      <label className="mt-4">
        {t("settings.language")}
        <select
          value={language}
          onChange={(e) => update({ language: e.target.value })}
        >
          <option value="en">English</option>
          <option value="zh">简体中文</option>
        </select>
      </label>
    </div>
  );
}
function ServiceForm({ item }: { item: Service }) {
  const t = useT();
  const [checking, setChecking] = useState(false);
  const [address, setAddress] = useState(item.endpoint);
  const [error, setError] = useState("");
  const { kind, name, endpoint, user, port } = item;
  const ssh = kind === "runners",
    skill = kind === "skill";
  return (
    <Form
      title={
        name ||
        {
          providers: t("settings.customProvider"),
          runners: t("settings.newDevice"),
          mcp: t("settings.newMcpServer"),
          forge: "Forgejo",
          skill: t("settings.newSkill"),
        }[kind]
      }
      action={
        ssh
          ? checking
            ? t("settings.checking")
            : t("settings.verifyAndSave")
          : undefined
      }
      onSave={async (data) => {
        if (checking) return;
        const service = {
          ...item,
          name: String(data.get("name")),
          endpoint: String(data.get("endpoint")),
          user: String(data.get("user") || ""),
          port: String(data.get("port") || ""),
        };
        if (kind === "forge" && service.endpoint !== item.endpoint) {
          delete service.environmentPermissions;
          delete service.permissions;
          delete service.overrides;
        }
        if (kind === "mcp") {
          const token = String(data.get("token") || "");
          let tokenRef =
            service.endpoint === item.endpoint && !data.has("forget")
              ? item.tokenRef
              : undefined;
          if (token) {
            setChecking(true);
            try {
              const result = await api<{ ref: string }>("secrets", {
                method: "PUT",
                body: JSON.stringify({
                  kind: "mcp",
                  host: service.endpoint,
                  key: item.id,
                  value: token,
                }),
              });
              tokenRef = result.ref;
            } catch (e) {
              setError(String(e));
              return;
            } finally {
              setChecking(false);
            }
          }
          return saveService({
            ...service,
            tokenRef,
            tokenHeader:
              data.get("tokenHeader") === "x-api-key" ? "x-api-key" : undefined,
          });
        }
        if (!ssh) return saveService(service);
        setChecking(true);
        setError("");
        try {
          const config = {
            ...service,
            socket: String(data.get("socket")),
            cacheRoot: String(data.get("cacheRoot")).trim(),
            keepGroups: data.has("keepGroups"),
            hostKey: String(data.get("hostKey")),
          };
          const verified = await api<{ version: string; device: string }>(
            "devices",
            {
              method: "PUT",
              body: JSON.stringify({ ...config, key: String(data.get("key")) }),
            },
          );
          saveService({ ...config, ...verified });
        } catch (e) {
          setError(String(e));
        } finally {
          setChecking(false);
        }
      }}
    >
      <label>
        {t("common.name")}
        <input required name="name" defaultValue={name} pattern=".*\S.*" />
      </label>
      {ssh && (
        <div className="grid grid-cols-2 gap-3">
          <label>
            {t("settings.sshUser")}
            <input required name="user" defaultValue={user || "dev"} />
          </label>
          <label>
            {t("settings.port")}
            <input
              type="number"
              required
              min={1}
              max={65535}
              name="port"
              defaultValue={port || 22}
            />
          </label>
        </div>
      )}
      {skill ? (
        <label>
          SKILL.md
          <textarea name="endpoint" required rows={9} defaultValue={endpoint} />
        </label>
      ) : (
        <label>
          {ssh
            ? t("common.host")
            : kind === "mcp"
              ? t("settings.httpSUrlFromSparcaServer")
              : "Base URL"}
          <input
            required
            name="endpoint"
            onChange={(e) => setAddress(e.target.value)}
            readOnly={(kind === "forge" || kind === "providers") && !!item.auth}
            defaultValue={endpoint}
            type={ssh ? "text" : "url"}
            pattern={kind === "mcp" ? "https?://.+" : undefined}
            placeholder={ssh ? "device.local" : "https://"}
          />
        </label>
      )}
      {ssh && (
        <>
          <label>
            {t("settings.btrfsCacheDirectory")}
            <input
              name="cacheRoot"
              defaultValue={item.cacheRoot}
              placeholder={t("settings.podmanVolumeByDefault")}
              pattern="/.*"
            />
          </label>
          <label className="row">
            <input
              type="checkbox"
              name="keepGroups"
              defaultChecked={item.keepGroups}
            />
            {t("settings.keepHostGroups")}
          </label>
          <small>{t("settings.keepHostGroupsHelp")}</small>
          <label>
            {t("settings.rootlessPodmanSocket")}
            <input
              name="socket"
              required
              defaultValue={item.socket || "/run/user/1000/podman/podman.sock"}
            />
          </label>
          <label>
            {t("settings.sshHostPublicKey")}
            <input
              name="hostKey"
              required
              defaultValue={item.hostKey}
              placeholder="ssh-ed25519 AAAA…"
            />
          </label>
          <label>
            {t("settings.sshPrivateKey")}
            <textarea
              name="key"
              placeholder={
                item.device
                  ? t("settings.leaveBlankToKeepCurrentKey")
                  : "-----BEGIN OPENSSH PRIVATE KEY-----"
              }
              required={!item.device}
            />
          </label>
          {error && (
            <p role="alert" className="text-red-500">
              {error}
            </p>
          )}
        </>
      )}
      {kind === "mcp" && (
        <>
          <small>{t("settings.mcpHelp")}</small>
          {/^https?:\/\//.test(address) && (
            <>
              {address.startsWith("http://") && (
                <p role="alert" className="text-amber-700 dark:text-amber-400">
                  {t("settings.httpWarning")}
                </p>
              )}
              <label>
                {t("settings.authentication")}
                <select
                  name="tokenHeader"
                  defaultValue={item.tokenHeader ?? "Authorization"}
                >
                  <option value="Authorization">Bearer</option>
                  <option value="x-api-key">x-api-key</option>
                </select>
              </label>
              <label>
                {t("settings.tokenOrApiKey")}
                <input
                  name="token"
                  type="password"
                  placeholder={
                    item.tokenRef && address === item.endpoint
                      ? t("common.saved")
                      : t("settings.optional")
                  }
                />
              </label>
              {item.tokenRef && address === item.endpoint && (
                <label className="row">
                  <input type="checkbox" name="forget" />
                  {t("settings.removeCredential")}
                </label>
              )}
            </>
          )}
          {error && (
            <p role="alert" className="text-red-500">
              {error}
            </p>
          )}
        </>
      )}
    </Form>
  );
}
function ModelForm({ provider, model }: { provider: Service; model?: Model }) {
  const t = useT();
  const [error, setError] = useState("");
  const [depths, setDepths] = useState(model?.levels || ["off"]);
  return (
    <Form
      title={model?.name || t("settings.addModel")}
      onSave={(data) => {
        const name = String(data.get("name")).trim();
        if (
          provider.models?.some(
            (m) =>
              m.id !== model?.id &&
              (m.builtin ? m.id === `${provider.id}/${name}` : m.name === name),
          )
        ) {
          setError(t("settings.modelIdAlreadyExists"));
          return;
        }
        saveService({
          ...provider,
          models: upsert(provider.models || [], {
            id: model?.id || newId(),
            name,
            contextWindow: Number(data.get("contextWindow")) || undefined,
            maxTokens: Number(data.get("maxTokens")) || undefined,
            input: data.has("images") ? ["text", "image"] : ["text"],
            levels: levels.filter((x) => depths.includes(x)),
          }),
        });
      }}
    >
      <label>
        {t("settings.modelId")}
        <input name="name" pattern="\S+" required defaultValue={model?.name} />
        {error && <small role="alert">{error}</small>}
      </label>
      <label>
        {t("settings.contextWindowTokens")}
        <input
          type="number"
          name="contextWindow"
          min="1"
          defaultValue={model?.contextWindow}
          placeholder={t("settings.piDefault")}
        />
      </label>
      <label>
        {t("settings.maximumOutputTokens")}
        <input
          type="number"
          name="maxTokens"
          min="1"
          defaultValue={model?.maxTokens}
          placeholder={t("settings.piDefault")}
        />
      </label>
      <label className="row">
        <input
          type="checkbox"
          name="images"
          defaultChecked={model?.input?.includes("image")}
        />
        {t("settings.imageInput")}
      </label>
      <b>{t("settings.thinkingLevels")}</b>
      <div className="row flex-wrap">
        {levels.map((level) => (
          <Button
            type="button"
            size="sm"
            key={level}
            variant={depths.includes(level) ? "default" : "outline"}
            onClick={() =>
              setDepths(
                depths.includes(level)
                  ? depths.length === 1
                    ? depths
                    : depths.filter((x) => x !== level)
                  : [...depths, level],
              )
            }
          >
            {level}
          </Button>
        ))}
      </div>
    </Form>
  );
}
function Connection({ item }: { item: Service }) {
  const t = useT();
  const [error, setError] = useState("");
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        onClick={() => show(<Permissions item={item} />)}
      >
        {t("settings.permissions")}
      </Button>
      {item.auth ? (
        <Button
          size="sm"
          variant="outline"
          onClick={async () => {
            try {
              await api(`forges/${item.id}`, { method: "DELETE" });
              saveService({ ...item, auth: undefined, login: undefined });
            } catch (e) {
              setError(String(e));
            }
          }}
        >
          <LogOut />
          {t("settings.disconnect")} {item.login}
        </Button>
      ) : (
        <Button
          size="sm"
          variant="outline"
          onClick={() => show(<ForgeLogin item={item} />)}
        >
          <KeyRound />
          Token
        </Button>
      )}
      {error && <small role="alert">{error}</small>}
    </>
  );
}
function RuleFields({
  actions,
  values,
  onChange,
  inherit,
}: {
  actions: Record<string, string>;
  values: Rules;
  onChange: (rules: Rules) => void;
  inherit?: Rules | true;
}) {
  const t = useT();
  const modes = {
    ask: t("settings.askFirst"),
    allow: t("settings.allow"),
    deny: t("settings.deny"),
  };
  return (
    <div className="grid gap-2">
      {Object.entries(actions).map(([action, label]) => (
        <label key={action} className="grid-cols-2 items-center">
          {label}
          <select
            value={values[action] ?? (inherit ? "" : "ask")}
            onChange={(e) => {
              const next = { ...values };
              if (e.target.value)
                next[action] = e.target.value as keyof typeof modes;
              else delete next[action];
              onChange(next);
            }}
          >
            {inherit && (
              <option value="">
                {t("settings.inherit")}
                {inherit !== true && " · " + modes[inherit[action] ?? "ask"]}
              </option>
            )}
            {Object.entries(modes).map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </select>
        </label>
      ))}
    </div>
  );
}

function Permissions({ item }: { item: Service }) {
  const t = useT();
  const [permissions, setPermissions] = useState(item.permissions ?? {});
  const [overrides, setOverrides] = useState(item.overrides ?? {});
  const [name, setName] = useState("");
  const key = name.trim().toLowerCase();
  const actions = actionLabels(t);
  const [env, select] = useState("");
  const [environmentPermissions, setEnvironments] = useState(
    item.environmentPermissions ?? {},
  );
  return (
    <Form
      title={`${item.name} · ${t("settings.permissions")}`}
      onSave={() =>
        saveService({ ...item, permissions, environmentPermissions, overrides })
      }
    >
      <Scope value={env} onChange={select} />
      <RuleFields
        actions={actions}
        values={env ? (environmentPermissions[env] ?? {}) : permissions}
        inherit={env ? permissions : undefined}
        onChange={(next) =>
          env
            ? setEnvironments({ ...environmentPermissions, [env]: next })
            : setPermissions(next)
        }
      />
      <h2 className="border-t pt-4">{t("settings.repositoryOverrides")}</h2>
      <div className="row">
        <input
          placeholder="owner/repository"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <Button
          type="button"
          variant="outline"
          disabled={
            !/^[\w.-]+\/[\w.-]+$/.test(key) ||
            key.split("/").some((p) => p === "." || p === "..") ||
            !!overrides[key]
          }
          onClick={() => {
            setOverrides({ [key]: {}, ...overrides });
            setName("");
          }}
        >
          {t("common.add")}
        </Button>
      </div>
      {Object.keys(overrides).map((repo) => (
        <div className="grid gap-2" key={repo}>
          <div className="row justify-between">
            <b className="truncate">{repo}</b>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => {
                const next = { ...overrides };
                delete next[repo];
                setOverrides(next);
              }}
            >
              {t("common.remove")}
            </Button>
          </div>
          <RuleFields
            actions={actions}
            values={overrides[repo]}
            inherit
            onChange={(next) => setOverrides({ ...overrides, [repo]: next })}
          />
        </div>
      ))}
    </Form>
  );
}
function ForgeLogin({ item }: { item: Service }) {
  const t = useT();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <Form
      title={item.name}
      action={busy ? t("settings.checking") : t("settings.connect")}
      onSave={async (data) => {
        if (busy) return;
        setBusy(true);
        try {
          const { login } = await api<{ login: string }>(`forges/${item.id}`, {
            method: "PUT",
            body: JSON.stringify({
              endpoint: item.endpoint,
              token: data.get("token"),
            }),
          });
          saveService({ ...item, auth: "API key", login });
        } catch (e) {
          setError(String(e));
        } finally {
          setBusy(false);
        }
      }}
    >
      <small>{item.endpoint}</small>
      <label>
        Token
        <input name="token" required type="password" />
      </label>
      {error && (
        <p role="alert" className="text-red-500">
          {error}
        </p>
      )}
    </Form>
  );
}
function ServiceCard({
  item,
  refresh,
}: {
  item: Service;
  refresh: () => void;
}) {
  const { services, envs } = useApp(),
    t = useT();
  const { kind, name, models, endpoint } = item;
  const used = envs.some((e) => e.runner === item.id);
  return (
    <div className="card stack">
      <div className="row flex-wrap">
        <div className="grow min-w-0">
          <h2 className="row">
            {(item.auth || item.enabled) && <i className="dot" />}
            {name}
          </h2>
          <small className="block truncate max-w-64">
            {kind === "runners"
              ? `${item.user}@${endpoint}:${item.port}${item.version ? ` (Podman ${item.version})` : ""}`
              : endpoint}
          </small>
        </div>
        {kind === "providers" && (
          <ProviderConnection item={item} refresh={refresh} />
        )}
        {kind === "forge" && <Connection item={item} />}
        {kind === "mcp" && (
          <Button
            variant="outline"
            size="sm"
            onClick={() => saveService({ ...item, enabled: !item.enabled })}
          >
            {item.enabled ? t("settings.disable") : t("settings.enable")}
          </Button>
        )}
        {!item.builtin && (
          <div className="row gap-0">
            <Button
              variant="ghost"
              size="icon-sm"
              title={t("common.edit")}
              onClick={() => show(<ServiceForm item={item} />)}
            >
              <Pencil />
            </Button>
            <Remove
              disabled={used || !!item.auth}
              name={name}
              onRemove={() =>
                update({ services: services.filter((x) => x.id !== item.id) })
              }
            />
          </div>
        )}
      </div>
      {kind === "providers" && (
        <details>
          <summary className="row">
            <ChevronRight />
            {t("settings.models")} <small>{models?.length || 0}</small>
          </summary>
          {models?.map((m) => (
            <div key={m.id} className="row border-t mt-3 pt-3">
              <div className="grow">
                {m.name}
                <small className="block">{m.levels.join(", ")}</small>
              </div>
              {!m.builtin && (
                <>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    onClick={() =>
                      show(<ModelForm provider={item} model={m} />)
                    }
                  >
                    <Pencil />
                  </Button>
                  <Remove
                    name={m.name}
                    onRemove={() =>
                      saveService({
                        ...item,
                        models: models.filter((x) => x !== m),
                      })
                    }
                  />
                </>
              )}
            </div>
          ))}
          <Button
            size="sm"
            className="mt-3"
            variant="outline"
            onClick={() => show(<ModelForm provider={item} />)}
          >
            <Plus />
            {t("settings.addModel")}
          </Button>
        </details>
      )}
    </div>
  );
}
function PromptPermissions({ env }: { env: string }) {
  const t = useT();
  const { layers, promptPermissions } = useApp();
  return (
    <details className="mb-5">
      <summary className="row">
        <ChevronRight />
        {t("settings.agentConfigurationPermissions")}
      </summary>
      <p className="my-3 muted">{t("settings.permissionHelp")}</p>
      <RuleFields
        actions={{
          edit_instructions: "AGENTS.md",
          manage_skill: "Skills",
          manage_mcp: "MCP",
        }}
        values={
          env ? (layers[env]?.promptPermissions ?? {}) : promptPermissions
        }
        inherit={env ? promptPermissions : undefined}
        onChange={(next) => saveLayer(env, { promptPermissions: next })}
      />
    </details>
  );
}
function Instructions({ env }: { env: string }) {
  const instructions = useApp((s) =>
      env ? (s.layers[env]?.instructions ?? "") : s.instructions,
    ),
    t = useT();
  const [draft, set] = useState<string>();
  const text = draft ?? instructions;
  return (
    <div className="stack mb-8">
      <small>{t("settings.changesApplyOnTheNextRun")}</small>
      {env && <small>{t("settings.inheritanceHelp")}</small>}
      <label>
        AGENTS.md
        <textarea
          className="font-mono"
          rows={14}
          value={text}
          onChange={(e) => set(e.target.value)}
        />
      </label>
      <Button
        className="self-end"
        disabled={text === instructions}
        onClick={() => {
          saveLayer(env, { instructions: text });
          set(undefined);
        }}
      >
        {t("common.save")}
      </Button>
    </div>
  );
}
export function Settings() {
  const {
      page,
      services,
      containerTtlDays,
      idleMinutes,
      cacheRoot,
      keepGroups,
      gitIdentity,
      gitRead,
    } = useApp(),
    t = useT(),
    sections = useSections();
  const [section, , title] = sections.find(([key]) => key === page)!;
  const [scope, selectScope] = useState("");
  const scoped = ["prompts", "mcp", "models"].includes(section);
  const env = scoped ? scope : "";
  const kind = section === "prompts" ? "skill" : section;
  const { providers, error, refresh } = useProviders(
    kind === "providers",
    services,
  );
  return (
    <div className="page">
      <Title title={t("common.settings")} />
      <div className="settings">
        <nav>
          {sections.map(([key, Icon, label]) => (
            <button
              key={key}
              className={page === key ? "active" : ""}
              onClick={() => go(key)}
            >
              <Icon />
              {label}
            </button>
          ))}
        </nav>
        <section className="min-w-0">
          {scoped && <Scope value={env} onChange={selectScope} />}
          {(section === "prompts" || section === "mcp") && (
            <PromptPermissions env={env} />
          )}
          {section === "mcp" && env && (
            <p className="mb-4 muted">{t("settings.mcpInheritanceHelp")}</p>
          )}
          {section === "forge" && (
            <div className="stack mb-8">
              <div className="row justify-between">
                <h2>{t("common.gitCommitIdentity")}</h2>
                <Button size="sm" onClick={() => show(<GitIdentityForm />)}>
                  {gitIdentity ? t("common.edit") : t("common.configure")}
                </Button>
              </div>
              <p className="break-words">
                {gitIdentity
                  ? `${gitIdentity.name} <${gitIdentity.email}>`
                  : t("settings.requiredBeforeSendingAMessage")}
              </p>
              <GitReadField
                value={gitRead}
                onChange={(value) => update({ gitRead: value })}
              />
            </div>
          )}
          {section === "prompts" && <Instructions key={env} env={env} />}
          {section === "runners" && (
            <div className="stack mb-8">
              <label>
                {t("settings.localBtrfsCacheDirectory")}
                <input
                  defaultValue={cacheRoot}
                  placeholder={t("settings.podmanVolumeByDefault")}
                  onBlur={(e) => update({ cacheRoot: e.target.value.trim() })}
                />
              </label>
              <label className="row">
                <input
                  type="checkbox"
                  checked={keepGroups}
                  onChange={(e) => update({ keepGroups: e.target.checked })}
                />
                {t("settings.keepLocalHostGroups")}
              </label>
              <small>{t("settings.keepHostGroupsHelp")}</small>
              <label>
                {t("settings.idleMinutes")}
                <input
                  type="number"
                  min={0}
                  required
                  defaultValue={idleMinutes}
                  onBlur={({ currentTarget }) => {
                    if (currentTarget.reportValidity())
                      update({ idleMinutes: currentTarget.valueAsNumber });
                    else currentTarget.value = String(idleMinutes);
                  }}
                />
              </label>
              <small>{t("settings.idleHelp")}</small>
              <label>
                {t("settings.keepIdleContainers")}
                <select
                  value={containerTtlDays}
                  onChange={(e) =>
                    update({ containerTtlDays: Number(e.target.value) })
                  }
                >
                  {[1, 3, 7, 14, 30].map((days) => (
                    <option key={days} value={days}>
                      {t("settings.days", { count: days })}
                    </option>
                  ))}
                  <option value={0}>{t("settings.forever")}</option>
                </select>
              </label>
              <small>{t("settings.expiryHelp")}</small>
            </div>
          )}
          {kind === "models" ? (
            <ModelDefaults env={env} />
          ) : kind === "appearance" ? (
            <Appearance />
          ) : kind === "clients" ? (
            <Clients />
          ) : (
            <div className="stack">
              <div className="row justify-between">
                <h2>{kind === "skill" ? "Skills" : title}</h2>
                <Button
                  size="sm"
                  onClick={() =>
                    show(
                      <ServiceForm
                        item={{
                          id: newId(),
                          kind,
                          name: "",
                          endpoint: "",
                          env: env || undefined,
                          enabled: kind === "mcp",
                        }}
                      />,
                    )
                  }
                >
                  <Plus />
                  {kind === "forge" ? "Forgejo" : t("common.add")}
                </Button>
              </div>
              {kind === "providers" && error && <p role="alert">{error}</p>}
              {(kind === "providers" ? providers : services)
                .filter((x) => x.kind === kind && (x.env ?? "") === env)
                .map((item) => (
                  <ServiceCard key={item.id} item={item} refresh={refresh} />
                ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
