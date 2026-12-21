import { useEffect, useMemo, useState } from "react";
import { api } from "./api";
import { flush, useT, type Service, type Model } from "./store";

export function thinkingLevel(model: Model, level?: string) {
  return (
    model.levels.find((x) => x === level) ??
    model.levels.find((x) => x === "medium") ??
    model.levels[0]
  );
}

export function useModels() {
  const t = useT();
  const [providers, setProviders] = useState<Service[]>();
  const [error, setError] = useState("");
  useEffect(() => {
    const abort = new AbortController();
    flush()
      .then(() => api<Service[]>("models", { signal: abort.signal }))
      .then(setProviders)
      .catch((e) => {
        if (!abort.signal.aborted) setError(String(e));
      });
    return () => abort.abort();
  }, []);
  const { models, byId } = useMemo(() => {
    const models =
      providers?.flatMap(
        (p) => p.models?.map((m) => ({ ...m, provider: p.name })) ?? [],
      ) ?? [];
    return { models, byId: new Map(models.map((m) => [m.id, m])) };
  }, [providers]);
  const depths: Record<string, string> = {
    off: t("models.off"),
    minimal: t("models.minimal"),
    low: t("models.low"),
    medium: t("models.medium"),
    high: t("models.high"),
    xhigh: t("models.extraHigh"),
    max: t("models.max"),
  };
  return { models, byId, depths, loading: !providers && !error, error };
}
