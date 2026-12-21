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
              ? t("clients.invalidOrExpiredPairingCode")
              : String(e),
          );
          setBusy(false);
        }
      }}
    >
      <label>
        {t("clients.clientName")}
        <input name="name" required pattern=".*\S.*" autoComplete="off" />
      </label>
      <label>
        {t("clients.pairingCode")}
        <input
          name="code"
          required
          autoComplete="one-time-code"
          spellCheck={false}
          autoCapitalize="none"
        />
      </label>
      <small>{t("clients.pairingHelp")}</small>
      {error && <p role="alert">{error}</p>}
      <Button disabled={busy}>{t("clients.pairThisClient")}</Button>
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
        <h2 className="grow">{t("common.clients")}</h2>
        <Button
          variant="ghost"
          size="icon-sm"
          title={t("common.refresh")}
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
          {t("clients.generatePairingCode")}
        </Button>
      </div>
      {code && (
        <div className="card stack">
          <div className="row justify-between">
            <code className="select-all min-w-0">{code}</code>
            <Button
              variant="ghost"
              size="icon-sm"
              title={t("clients.copyPairingCode")}
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(code);
                  setCopied(true);
                } catch {
                  setError(t("clients.selectTheCodeToCopyItManually"));
                }
              }}
            >
              {copied ? <Check /> : <Copy />}
            </Button>
          </div>
          <small>{t("clients.pairingExpiry")}</small>
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      {clients.map((client) => (
        <div key={client.id} className="card row">
          <div className="grow min-w-0">
            <h2>{client.name}</h2>
            <small>
              {client.current && t("clients.thisClient")}
              {t("clients.paired")}
              {new Date(client.created * 1000).toLocaleString()}
            </small>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            title={t("common.rename")}
            onClick={() =>
              show(
                <Form
                  title={t("clients.renameClient")}
                  onSave={(data) => {
                    close();
                    void edit(client, String(data.get("name")));
                  }}
                >
                  <label>
                    {t("clients.clientName")}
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
