import { useEffect, useState } from "react";
import { Check, Copy, Pencil, Plus, RefreshCw } from "lucide-react";
import { api, ApiError } from "./api";
import { Form, Remove } from "./common";
import { close, loadWorkspace, show, update, useApp, useT } from "./store";
import { Button } from "./ui/button";

export async function signOut() {
  try {
    await api("logout", { method: "POST" });
    sessionStorage.removeItem("active");
    location.reload();
  } catch (error) {
    update({ error: String(error) });
  }
}

export function Pair() {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  return (
    <form
      className="stack w-72 max-w-full"
      onSubmit={async (e) => {
        e.preventDefault();
        const body = JSON.stringify(
          Object.fromEntries(new FormData(e.currentTarget)),
        );
        setBusy(true);
        try {
          await api("pair", { method: "POST", body });
          await loadWorkspace();
        } catch (e) {
          setError(
            e instanceof ApiError && e.status === 401
              ? t("Invalid or expired pairing code", "配对码无效或已过期")
              : String(e),
          );
          setBusy(false);
        }
      }}
    >
      <label>
        {t("Client name", "客户端名称")}
        <input name="name" required pattern=".*\S.*" autoComplete="off" />
      </label>
      <label>
        {t("Pairing code", "配对码")}
        <input
          name="code"
          required
          autoComplete="one-time-code"
          spellCheck={false}
          autoCapitalize="none"
        />
      </label>
      <small>
        {t(
          "Run sparca pair on the server or open Settings → Clients on a paired device.",
          "在服务器运行 sparca pair，或在已配对设备上打开设置 → 客户端。",
        )}
      </small>
      {error && <p role="alert">{error}</p>}
      <Button disabled={busy}>{t("Pair this client", "配对此客户端")}</Button>
    </form>
  );
}

type Client = { id: string; name: string; created: number; current: boolean };

export function Clients() {
  const t = useT();
  const pending = useApp((s) => s.pending);
  const [clients, setClients] = useState<Client[]>([]);
  const [code, setCode] = useState("");
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");
  async function refresh() {
    try {
      setClients(await api<Client[]>("clients"));
      setError("");
    } catch (e) {
      setError(String(e));
    }
  }
  useEffect(() => {
    void refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);
  async function edit(client: Client, name?: string) {
    if (client.current && name === undefined) return signOut();
    try {
      await api(
        `clients/${client.id}`,
        name !== undefined
          ? { method: "PUT", body: JSON.stringify({ name }) }
          : { method: "DELETE" },
      );
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <div className="stack">
      <div className="row flex-wrap">
        <h2 className="grow">{t("Clients", "客户端")}</h2>
        <Button
          variant="ghost"
          size="icon-sm"
          title={t("Refresh", "刷新")}
          onClick={refresh}
        >
          <RefreshCw />
        </Button>
        <Button
          size="sm"
          onClick={async () => {
            try {
              const result = await api<{ code: string }>("clients/code", {
                method: "POST",
              });
              setCode(result.code);
              setCopied(false);
              setError("");
            } catch (e) {
              setError(String(e));
            }
          }}
        >
          <Plus />
          {t("Generate pairing code", "生成配对码")}
        </Button>
      </div>
      {code && (
        <div className="card stack">
          <div className="row justify-between">
            <code className="select-all min-w-0">{code}</code>
            <Button
              variant="ghost"
              size="icon-sm"
              title={t("Copy pairing code", "复制配对码")}
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(code);
                  setCopied(true);
                } catch {
                  setError(
                    t(
                      "Select the code to copy it manually.",
                      "请选择配对码手动复制。",
                    ),
                  );
                }
              }}
            >
              {copied ? <Check /> : <Copy />}
            </Button>
          </div>
          <small>
            {t(
              "Single use. Expires in 5 minutes. Paired clients have full workspace access.",
              "仅可使用一次，5 分钟内有效。配对后可完全访问工作区。",
            )}
          </small>
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      {clients.map((client) => (
        <div key={client.id} className="card row">
          <div className="grow min-w-0">
            <h2>{client.name}</h2>
            <small>
              {client.current && t("This client · ", "当前客户端 · ")}
              {t("Paired ", "配对于 ")}
              {new Date(client.created * 1000).toLocaleString()}
            </small>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            title={t("Rename", "重命名")}
            onClick={() =>
              show(
                <Form
                  title={t("Rename client", "重命名客户端")}
                  onSave={(data) => {
                    close();
                    void edit(client, String(data.get("name")));
                  }}
                >
                  <label>
                    {t("Client name", "客户端名称")}
                    <input
                      name="name"
                      required
                      pattern=".*\S.*"
                      defaultValue={client.name}
                    />
                  </label>
                </Form>,
              )
            }
          >
            <Pencil />
          </Button>
          <Remove
            name={client.name}
            disabled={client.current && pending > 0}
            onRemove={() => edit(client)}
          />
        </div>
      ))}
    </div>
  );
}
