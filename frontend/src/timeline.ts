import { useEffect, useRef, useState } from "react";
import { api, ApiError } from "./api";
import { flush, useApp, type Environment } from "./store";
import { displayRows } from "./activity";

export type Entry = {
  files?: { id: string; name: string }[];
  seq: number;
  run: string;
  model?: string;
  type:
    "user" | "delta" | "tool" | "result" | "finish" | "usage" | "session_name";
  text: string;
  name?: string;
  id?: string;
  title?: string;
  status?: string;
  error?: string | boolean;
  diff?: string;
  code?: number;
  proposal?: string | Environment;
  resultSeq?: number;
  review?: boolean;
  agentId?: string;
  summary?: string;
  sender?: { id: string; name: string };
  outcome?: { taskId: string; status: string };
};
type Metrics = {
  cost: number | null;
  context: number | null;
  tps: number | null;
};
type History = {
  entries: Entry[];
  rows: ReturnType<typeof displayRows>;
  start: number;
  before?: number;
};
const empty: History = { entries: [], rows: [], start: 1_000_000 };

function append(rows: Entry[], batch: Entry[]) {
  const next = rows.slice();
  for (const e of batch) {
    if (e.type === "usage" || e.type === "session_name" || e.status === "done")
      continue;
    const last = next.at(-1);
    if (e.type === "delta" && last?.type === "delta" && last.run === e.run) {
      next[next.length - 1] = { ...last, text: last.text + e.text };
    } else if (e.type === "result" && e.resultSeq === undefined) {
      const i = next.findLastIndex((x) => x.id === e.id && x.run === e.run);
      if (i >= 0)
        next[i] = {
          ...next[i],
          ...e,
          seq: next[i].seq,
          resultSeq: e.seq,
        };
      else next.push(e);
    } else next.push(e);
  }
  return next;
}
export function useTimeline(id: string) {
  const detail = useApp((s) => s.detail);
  const [visibleStart, setVisibleStart] = useState<number>();
  const [history, setHistory] = useState(empty);
  const [running, setRunning] = useState<string>();
  const [metrics, setMetrics] = useState<Metrics>();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const [reviewVersion, refreshReview] = useState(0);
  const after = useRef<number | undefined>(undefined);
  const base = `sessions/${id}`;
  useEffect(() => {
    const abort = new AbortController();
    const { signal } = abort;
    async function watch() {
      await flush();
      while (!signal.aborted) {
        const initial = after.current === undefined;
        const cursor = initial ? "" : `?after=${after.current}&wait=true`;
        try {
          const batch = await api<Entry[]>(`${base}/events${cursor}`, {
            signal,
          });
          setError("");
          if (initial || batch.length) {
            const tail = batch.at(-1);
            after.current = tail?.seq ?? 0;
            setRunning(tail?.type === "finish" ? undefined : tail?.run);
            setHistory((h) => {
              const entries = append(h.entries, batch);
              return {
                ...h,
                entries,
                rows: displayRows(entries, detail),
                before:
                  initial && batch.length === 100 ? batch[0].seq : h.before,
              };
            });
            if (initial) setLoading(false);
            if (
              batch.some(
                (e) => e.type === "finish" || (e.type === "result" && e.review),
              )
            )
              refreshReview((v) => v + 1);
            if (
              initial ||
              batch.some((x) => x.type === "usage" || x.type === "finish")
            ) {
              setMetrics(await api<Metrics>(`${base}/usage`, { signal }));
            }
          }
        } catch (e) {
          if (signal.aborted) return;
          setError(String(e));
          if (e instanceof ApiError && e.status < 500) return;
          await new Promise((resolve) => setTimeout(resolve, 1500));
        }
      }
    }
    watch().catch((e) => setError(String(e)));
    return () => abort.abort();
  }, [base, retry, detail]);
  const before =
    !history.rows.length || visibleStart === history.start
      ? history.before
      : undefined;
  useEffect(() => {
    if (before === undefined) return;
    const abort = new AbortController();
    setLoading(true);
    api<Entry[]>(`${base}/events?before=${before}`, { signal: abort.signal })
      .then((batch) => {
        setHistory((h) => {
          const entries = append(append([], batch), h.entries);
          const rows = displayRows(entries, detail);
          return {
            entries,
            rows,
            start: h.start - (rows.length - h.rows.length),
            before: batch.length === 100 ? batch[0].seq : undefined,
          };
        });
      })
      .catch((e) => {
        if (!abort.signal.aborted) setError(String(e));
      })
      .finally(() => setLoading(false));
    return () => abort.abort();
  }, [base, before, detail, retry]);
  return {
    history,
    running,
    metrics,
    reviewVersion,
    loading,
    error,
    setVisibleStart,
    retry: () => setRetry((n) => n + 1),
  };
}
