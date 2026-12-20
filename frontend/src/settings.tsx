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
  levels,
  upsert,
  type Model,
  type Service,
} from "./store";

function useSections() {
  const t = useT();
  return [
    ["appearance", Palette, t("Appearance", "外观")],
    ["clients", Monitor, t("Clients", "客户端")],
    ["runners", Server, t("Devices", "设备")],
    ["models", Brain, t("Models", "模型")],
    ["providers", Blocks, t("Providers", "提供商")],
    ["mcp", Plug, "MCP"],
    ["prompts", BookOpen, t("Instructions", "提示词")],
    ["forge", GitFork, t("Git platforms", "代码托管")],
  ] as const;
}
function ModelDefaults() {
  const t = useT();
  const choice = useApp((s) => s.defaultModel);
  const { models, depths, loading, error } = useModels();
  const model = models.find((m) => m.id === choice?.model);
  return (
    <div className="stack">
      <h2>{t("New sessions", "新会话")}</h2>
      <label>
        {t("Default model", "默认模型")}
        <select
          value={choice?.model ?? ""}
          disabled={loading}
          onChange={(e) => {
            const selected = models.find((m) => m.id === e.target.value);
            update({
              defaultModel: selected
                ? { model: selected.id, level: thinkingLevel(selected) }
                : undefined,
            });
          }}
        >
          <option value="">{t("Last used", "上次使用")}</option>
          {choice && !model && (
            <option disabled value={choice.model}>
              {choice.model} ·{" "}
              {loading ? t("Loading…", "加载中…") : t("Unavailable", "不可用")}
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
          {t("Thinking level", "推理强度")}
          <select
            disabled={model.levels.length === 1}
            value={thinkingLevel(model, choice?.level)}
            onChange={(e) =>
              update({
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
      {!choice && (
        <small>
          {t(
            "Use the model and thinking level from your last message.",
            "沿用上次发送消息时的模型和推理强度。",
          )}
        </small>
      )}
      {error && <p role="alert">{error}</p>}
      {!loading && !error && !models.length && (
        <Button onClick={() => go("providers")}>
          {t("Connect provider", "连接提供商")}
        </Button>
      )}
    </div>
  );
}
function Appearance() {
  const { theme, zh, color, detail } = useApp(),
    t = useT();
  const presets = {
    everything: [
      t("Everything", "全部"),
      t(
        "Show each tool separately and expand commands and edits.",
        "逐条显示工具调用，展开命令输出和编辑内容。",
      ),
    ],
    detailed: [
      t("Detailed", "详细"),
      t(
        "Expand commands and edits, and group other tools.",
        "展开命令输出和编辑内容，将其他工具分组。",
      ),
    ],
    compact: [
      t("Compact", "紧凑"),
      t(
        "Group consecutive tools and show subagents separately.",
        "折叠连续的工具调用，单独显示子智能体。",
      ),
    ],
    quiet: [
      t("Quiet", "安静"),
      t(
        "Show grouped edits and subagents. Hide other tools.",
        "仅显示分组的编辑和子智能体，隐藏其他工具。",
      ),
    ],
  };
  return (
    <div className="stack">
      <h2>{t("Theme", "主题")}</h2>
      <div className="grid grid-cols-3 gap-3">
        {(
          [
            ["light", Sun, t("Light", "浅色")],
            ["dark", Moon, t("Dark", "深色")],
            ["system", Monitor, t("System", "跟随系统")],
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
      <h2 className="mt-4">{t("Accent color", "主题色")}</h2>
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
        {t("Conversation detail", "对话详细程度")}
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
        {t("Language", "语言")}
        <select
          value={zh ? "zh" : "en"}
          onChange={(e) => update({ zh: e.target.value === "zh" })}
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
          providers: t("Custom provider", "自定义提供商"),
          runners: t("New device", "新建设备"),
          mcp: t("New MCP server", "新建 MCP 服务器"),
          forge: "Forgejo",
          skill: t("New skill", "新建技能"),
        }[kind]
      }
      action={
        ssh
          ? checking
            ? t("Checking…", "正在检查…")
            : t("Verify and save", "验证并保存")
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
        {t("Name", "名称")}
        <input required name="name" defaultValue={name} pattern=".*\S.*" />
      </label>
      {ssh && (
        <div className="grid grid-cols-2 gap-3">
          <label>
            {t("SSH user", "SSH 用户")}
            <input required name="user" defaultValue={user || "dev"} />
          </label>
          <label>
            {t("Port", "端口")}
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
            ? t("Host", "主机")
            : kind === "mcp"
              ? t(
                  "HTTP(S) URL · from Sparca server",
                  "HTTP(S) 地址 · 从 Sparca 服务器访问",
                )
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
            {t("Btrfs cache directory", "Btrfs 缓存目录")}
            <input
              name="cacheRoot"
              defaultValue={item.cacheRoot}
              placeholder={t("Podman volume by default", "默认使用 Podman 卷")}
              pattern="/.*"
            />
          </label>
          <label>
            {t("Rootless Podman socket", "Rootless Podman 套接字")}
            <input
              name="socket"
              required
              defaultValue={item.socket || "/run/user/1000/podman/podman.sock"}
            />
          </label>
          <label>
            {t("SSH host public key", "SSH 主机公钥")}
            <input
              name="hostKey"
              required
              defaultValue={item.hostKey}
              placeholder="ssh-ed25519 AAAA…"
            />
          </label>
          <label>
            {t("SSH private key", "SSH 私钥")}
            <textarea
              name="key"
              placeholder={
                item.device
                  ? t("Leave blank to keep current key", "留空保留当前密钥")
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
          <small>
            {t(
              "Commands run in the workspace. HTTP uses the session network. Diagnostics appear in the timeline on the next run.",
              "命令在工作区内执行，HTTP 遵循会话网络策略。下次运行时在时间线显示连接诊断。",
            )}
          </small>
          {/^https?:\/\//.test(address) && (
            <>
              {address.startsWith("http://") && (
                <p role="alert" className="text-amber-700 dark:text-amber-400">
                  {t(
                    "HTTP sends tokens and API keys in plain text. Only use HTTP on localhost or a trusted private network. Use HTTPS elsewhere.",
                    "HTTP 会明文传输令牌和 API 密钥，可能被窃取。请仅在本机或可信内网使用 HTTP，其他情况下请使用 HTTPS。",
                  )}
                </p>
              )}
              <label>
                {t("Authentication", "认证方式")}
                <select
                  name="tokenHeader"
                  defaultValue={item.tokenHeader ?? "Authorization"}
                >
                  <option value="Authorization">Bearer</option>
                  <option value="x-api-key">x-api-key</option>
                </select>
              </label>
              <label>
                {t("Token or API key", "令牌或 API 密钥")}
                <input
                  name="token"
                  type="password"
                  placeholder={
                    item.tokenRef && address === item.endpoint
                      ? t("Saved", "已保存")
                      : t("Optional", "可选")
                  }
                />
              </label>
              {item.tokenRef && address === item.endpoint && (
                <label className="row">
                  <input type="checkbox" name="forget" />
                  {t("Remove credential", "移除凭据")}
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
      title={model?.name || t("Add model", "添加模型")}
      onSave={(data) => {
        const name = String(data.get("name")).trim();
        if (
          provider.models?.some(
            (m) =>
              m.id !== model?.id &&
              (m.builtin ? m.id === `${provider.id}/${name}` : m.name === name),
          )
        ) {
          setError(t("Model ID already exists", "模型 ID 已存在"));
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
        {t("Model ID", "模型 ID")}
        <input name="name" pattern="\S+" required defaultValue={model?.name} />
        {error && <small role="alert">{error}</small>}
      </label>
      <label>
        {t("Context window (tokens)", "上下文窗口（Token）")}
        <input
          type="number"
          name="contextWindow"
          min="1"
          defaultValue={model?.contextWindow}
          placeholder={t("Pi default", "Pi 默认值")}
        />
      </label>
      <label>
        {t("Maximum output tokens", "最大输出 Token 数")}
        <input
          type="number"
          name="maxTokens"
          min="1"
          defaultValue={model?.maxTokens}
          placeholder={t("Pi default", "Pi 默认值")}
        />
      </label>
      <label className="row">
        <input
          type="checkbox"
          name="images"
          defaultChecked={model?.input?.includes("image")}
        />
        {t("Image input", "图片输入")}
      </label>
      <b>{t("Thinking levels", "思考深度")}</b>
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
        {t("Permissions", "权限")}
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
          {t("Disconnect", "断开")} {item.login}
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
function Permissions({ item }: { item: Service }) {
  const t = useT();
  const [permissions, setPermissions] = useState(item.permissions ?? {});
  const [overrides, setOverrides] = useState(item.overrides ?? {});
  const [name, setName] = useState("");
  const key = name.trim().toLowerCase();
  const actions = actionLabels(t);
  function rules(repo?: string) {
    const values = repo ? overrides[repo] : permissions;
    const modes = {
      ask: t("Ask first", "人工确认"),
      allow: t("Allow", "允许"),
      deny: t("Deny", "拒绝"),
    };
    return (
      <div className="grid gap-2">
        {Object.entries(actions).map(([action, label]) => (
          <label key={action} className="grid-cols-2 items-center">
            {label}
            <select
              value={values[action] ?? (repo ? "" : "ask")}
              onChange={(e) => {
                const next = { ...values };
                if (e.target.value)
                  next[action] = e.target.value as keyof typeof modes;
                else delete next[action];
                if (repo) setOverrides({ ...overrides, [repo]: next });
                else setPermissions(next);
              }}
            >
              {repo && (
                <option value="">
                  {t("Inherit", "继承")} · {modes[permissions[action] ?? "ask"]}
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
  return (
    <Form
      title={`${item.name} · ${t("Permissions", "权限")}`}
      onSave={() => saveService({ ...item, permissions, overrides })}
    >
      <h2>{t("Instance defaults", "实例默认权限")}</h2>
      {rules()}
      <h2 className="border-t pt-4">
        {t("Repository overrides", "仓库级覆盖")}
      </h2>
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
          {t("Add", "添加")}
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
              {t("Remove", "移除")}
            </Button>
          </div>
          {rules(repo)}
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
      action={busy ? t("Checking…", "正在检查…") : t("Connect", "连接")}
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
            {item.enabled ? t("Disable", "禁用") : t("Enable", "启用")}
          </Button>
        )}
        {!item.builtin && (
          <div className="row gap-0">
            <Button
              variant="ghost"
              size="icon-sm"
              title={t("Edit", "编辑")}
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
            {t("Models", "模型")} <small>{models?.length || 0}</small>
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
            {t("Add model", "添加模型")}
          </Button>
        </details>
      )}
    </div>
  );
}
function Instructions() {
  const { instructions } = useApp(),
    t = useT();
  const [text, set] = useState(instructions);
  return (
    <div className="stack mb-8">
      <small>
        {t("Changes apply on the next run.", "更改从下一次运行起生效。")}
      </small>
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
        onClick={() => update({ instructions: text })}
      >
        {t("Save", "保存")}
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
      gitIdentity,
      gitRead,
    } = useApp(),
    t = useT(),
    sections = useSections();
  const [section, , title] = sections.find(([key]) => key === page)!;
  const kind = section === "prompts" ? "skill" : section;
  const { providers, error, refresh } = useProviders(
    kind === "providers",
    services,
  );
  return (
    <div className="page">
      <Title title={t("Settings", "设置")} />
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
          {section === "forge" && (
            <div className="stack mb-8">
              <div className="row justify-between">
                <h2>{t("Git commit identity", "Git 提交身份")}</h2>
                <Button size="sm" onClick={() => show(<GitIdentityForm />)}>
                  {gitIdentity ? t("Edit", "编辑") : t("Configure", "配置")}
                </Button>
              </div>
              <p className="break-words">
                {gitIdentity
                  ? `${gitIdentity.name} <${gitIdentity.email}>`
                  : t(
                      "Required before sending a message",
                      "发送消息前需要配置",
                    )}
              </p>
              <GitReadField
                value={gitRead}
                onChange={(value) => update({ gitRead: value })}
              />
            </div>
          )}
          {section === "prompts" && <Instructions />}
          {section === "runners" && (
            <div className="stack mb-8">
              <label>
                {t("Local Btrfs cache directory", "本机 Btrfs 缓存目录")}
                <input
                  defaultValue={cacheRoot}
                  placeholder={t(
                    "Podman volume by default",
                    "默认使用 Podman 卷",
                  )}
                  onBlur={(e) => update({ cacheRoot: e.target.value.trim() })}
                />
              </label>
              <label>
                {t(
                  "Stop idle agents and containers after (minutes)",
                  "空闲多久后停止智能体和容器（分钟）",
                )}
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
              <small>
                {t(
                  "0 stops immediately. Stopping preserves files and chat history.",
                  "0 表示立即停止。停止后保留文件和会话历史。",
                )}
              </small>
              <label>
                {t("Keep idle containers", "空闲容器保留时间")}
                <select
                  value={containerTtlDays}
                  onChange={(e) =>
                    update({ containerTtlDays: Number(e.target.value) })
                  }
                >
                  {[1, 3, 7, 14, 30].map((days) => (
                    <option key={days} value={days}>
                      {t(
                        `${days} ${days === 1 ? "day" : "days"}`,
                        `${days} 天`,
                      )}
                    </option>
                  ))}
                  <option value={0}>{t("Forever", "无限")}</option>
                </select>
              </label>
              <small>
                {t(
                  "Expired containers and local changes are deleted. Chat history stays, and the next message rebuilds the environment.",
                  "到期后删除容器及其中的本地改动，保留会话历史。下次发送消息时自动重建环境。",
                )}
              </small>
            </div>
          )}
          {kind === "models" ? (
            <ModelDefaults />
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
                          enabled: kind === "mcp",
                        }}
                      />,
                    )
                  }
                >
                  <Plus />
                  {kind === "forge" ? "Forgejo" : t("Add", "添加")}
                </Button>
              </div>
              {kind === "providers" && error && <p role="alert">{error}</p>}
              {(kind === "providers" ? providers : services)
                .filter((x) => x.kind === kind)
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
