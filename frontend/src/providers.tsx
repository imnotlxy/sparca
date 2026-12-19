import { useEffect, useRef, useState } from "react";
import { KeyRound, LogOut } from "lucide-react";
import { api } from "./api";
import { Form } from "./common";
import { close, flush, show, useT, type Service } from "./store";
import { Button } from "./ui/button";

type Step = {
  type: string;
  message?: string;
  url?: string;
  instructions?: string;
  verificationUri?: string;
  userCode?: string;
  prompt?: {
    type: string;
    message: string;
    placeholder?: string;
    options?: { id: string; label: string }[];
  };
};

function Login({
  item,
  action,
  refresh,
}: {
  item: Service;
  action: string;
  refresh: () => void;
}) {
  const t = useT();
  const socket = useRef<WebSocket | null>(null);
  const [step, setStep] = useState<Step>();
  const [info, setInfo] = useState<Step>();
  useEffect(() => {
    const url = new URL("/api/auth", location.href);
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url);
    socket.current = ws;
    ws.onopen = () => ws.send(JSON.stringify({ id: item.id, action }));
    ws.onmessage = (e) => {
      const next: Step = JSON.parse(e.data);
      if (next.type === "done") {
        ws.onclose = null;
        close();
        refresh();
      } else if (next.type === "auth_url" || next.type === "device_code")
        setInfo(next);
      else if (next.type === "error") {
        ws.onclose = null;
        setStep(next);
      } else setStep(next);
    };
    ws.onclose = () =>
      setStep({ type: "error", message: t("Connection closed", "连接已断开") });
    return () => {
      ws.onclose = null;
      ws.close();
    };
  }, [action, item.id, refresh, t]);
  const prompt = step?.prompt;
  return (
    <Form
      title={item.name}
      action={
        step?.type === "error" ? t("Close", "关闭") : t("Continue", "继续")
      }
      onSave={(data) => {
        if (step?.type === "error") return close();
        if (!prompt) return;
        socket.current?.send(JSON.stringify(data.get("answer")));
        setStep(undefined);
      }}
    >
      {info && (
        <>
          <a
            className="underline"
            target="_blank"
            rel="noreferrer"
            href={info.url || info.verificationUri}
          >
            {t("Open sign-in page", "打开登录页")}
          </a>
          {info.instructions}
          {info.userCode && <code>{info.userCode}</code>}
        </>
      )}
      {prompt ? (
        <label key={prompt.message}>
          {prompt.message}
          {prompt.options ? (
            <select name="answer">
              {prompt.options.map((o) => (
                <option key={o.id} value={o.id}>
                  {o.label}
                </option>
              ))}
            </select>
          ) : (
            <input
              name="answer"
              autoComplete="off"
              type={prompt.type === "text" ? "text" : "password"}
              placeholder={prompt.placeholder}
            />
          )}
        </label>
      ) : (
        <p role="status">
          {step?.message || t("Waiting for Pi…", "正在等待 Pi…")}
        </p>
      )}
    </Form>
  );
}

export function ProviderConnection({
  item,
  refresh,
}: {
  item: Service;
  refresh: () => void;
}) {
  const t = useT();
  const start = (action: string) =>
    show(<Login item={item} action={action} refresh={refresh} />);
  if (item.ambient) return <small>{t("Configured by Pi", "由 Pi 配置")}</small>;
  return (
    <>
      {item.expired && (
        <small>{t("Reauthorization required", "需要重新授权")}</small>
      )}
      {item.auth ? (
        <Button variant="outline" size="sm" onClick={() => start("logout")}>
          <LogOut />
          {item.auth === "OAuth"
            ? t("Sign out", "登出")
            : t("Remove API key", "移除 API key")}
        </Button>
      ) : (
        <>
          {item.apiKey && (
            <Button
              size="sm"
              variant="outline"
              onClick={() => start("api_key")}
            >
              <KeyRound />
              API key
            </Button>
          )}
          {item.oauth && (
            <Button size="sm" onClick={() => start("oauth")}>
              {t("Sign in", "登录")}
            </Button>
          )}
        </>
      )}
    </>
  );
}

export function useProviders(active: boolean, services: Service[]) {
  const [revision, setRevision] = useState(0);
  const [data, setData] = useState<Service[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!active) return;
    const abort = new AbortController();
    setError("");
    flush()
      .then(() => api<Service[]>("models?all", { signal: abort.signal }))
      .then(setData)
      .catch((e) => {
        if (!abort.signal.aborted) setError(String(e));
      });
    return () => abort.abort();
  }, [active, services, revision]);
  return {
    error,
    refresh: () => setRevision((x) => x + 1),
    providers: data.map((p) => {
      const custom = services.find(
        (s) => s.kind === "providers" && s.id === p.id,
      );
      return {
        ...p,
        endpoint: custom?.endpoint || "",
        models: [...(custom?.models || []), ...(p.models || [])],
      };
    }),
  };
}
