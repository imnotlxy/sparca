import { useEffect, useState } from "react";
import { api } from "./api";
import { Title } from "./common";
import { useT } from "./store";

type Report = {
  count: number;
  rows: {
    name: string;
    count: number;
    daily: Record<number, number>;
    input: number;
    output: number;
    cache: number | null;
    cost: number | null;
  }[];
};
export const money = (value: number | null | undefined) =>
  value == null ? "—" : `$${value.toFixed(value < 1 ? 4 : 2)}`;
export function Insights() {
  const [days, set] = useState(14),
    t = useT();
  const [report, setReport] = useState<Report>();
  const [error, setError] = useState("");
  useEffect(() => {
    const abort = new AbortController();
    setReport(undefined);
    setError("");
    api<Report>(`insights?days=${days}`, { signal: abort.signal })
      .then(setReport)
      .catch((e) => {
        if (!abort.signal.aborted) setError(String(e));
      });
    return () => abort.abort();
  }, [days]);
  const rows = (report?.rows || []).map((p, i) => ({
    ...p,
    color: i ? `hsl(${i * 137 + 90} 58% 64%)` : "var(--primary)",
  }));
  const activeDays = [
    ...new Set(rows.flatMap((row) => Object.keys(row.daily).map(Number))),
  ].sort((a, b) => a - b);
  const peak = activeDays.reduce(
    (max, i) =>
      Math.max(
        max,
        rows.reduce((sum, row) => sum + (row.daily[i] ?? 0), 0),
      ),
    1,
  );
  const sum = (key: "input" | "output" | "cost") =>
    rows.reduce((n, p) => n + (p[key] ?? 0), 0);
  const labels = [
    t("Sessions", "会话"),
    t("Input tokens", "输入 Token"),
    t("Output tokens", "输出 Token"),
    t("Cost", "费用"),
  ];
  const compact = (n: number) =>
    Intl.NumberFormat("en", {
      notation: "compact",
      maximumFractionDigits: 2,
    }).format(n);
  const totals = [
    report?.count,
    compact(sum("input")),
    compact(sum("output")),
    money(rows.some((r) => r.cost === null) ? null : sum("cost")),
  ];
  return (
    <div className="page">
      <Title title={t("Insights", "用量分析")}>
        <label className="row">
          {t("Last", "近")}
          <input
            className="w-24!"
            type="number"
            min="1"
            defaultValue={days}
            onChange={(e) => {
              if (e.target.value && e.target.validity.valid)
                set(e.target.valueAsNumber);
            }}
          />
          {t("days", "天")}
        </label>
      </Title>
      {!report ? (
        error || t("Loading…", "加载中…")
      ) : !rows.length ? (
        t("No usage in this period", "所选时间段没有用量记录")
      ) : (
        <>
          <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
            {labels.map((label, i) => (
              <div className="card" key={label}>
                <small>{label}</small>
                <h1 className="mt-2">{totals[i]}</h1>
              </div>
            ))}
          </div>
          <div className="card my-5">
            <div className="row flex-wrap justify-between">
              <h2>{labels[0]}</h2>
              <div className="row">
                {rows.map((p) => (
                  <small className="row" key={p.name}>
                    <i className="dot" style={{ background: p.color }} />
                    {p.name}
                  </small>
                ))}
              </div>
            </div>
            <div className="chart relative">
              {activeDays.map((i) => {
                const date = new Date();
                date.setUTCDate(date.getUTCDate() + i - days + 1);
                return (
                  <div
                    key={i}
                    style={{
                      left: `${(100 * (i + 0.5)) / days}%`,
                      maxWidth: `${90 / days}%`,
                    }}
                  >
                    {rows.map((p) => (
                      <div
                        key={p.name}
                        title={`${date.toISOString().split("T")[0]} · ${p.name}: ${p.daily[i] ?? 0}`}
                        style={{
                          height: ((p.daily[i] ?? 0) / peak) * 90 + "%",
                          background: p.color,
                        }}
                      />
                    ))}
                  </div>
                );
              })}
              {Array.from({ length: Math.min(days, 14) }, (_, i) => {
                const offset = Math.floor((i * days) / Math.min(days, 14));
                const date = new Date();
                date.setUTCDate(date.getUTCDate() - offset);
                return (
                  <small
                    key={i}
                    style={{ left: `${100 - (100 * (offset + 0.5)) / days}%` }}
                  >
                    {date.getUTCDate()}
                  </small>
                );
              })}
            </div>
          </div>
          <div className="card overflow-auto">
            <table>
              <thead>
                <tr>
                  {[
                    t("Provider", "提供商"),
                    ...labels.slice(0, 3),
                    t("Cache hit", "缓存命中率"),
                    labels[3],
                  ].map((x) => (
                    <th key={x}>{x}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.map((p) => (
                  <tr key={p.name}>
                    <td>
                      <span className="row">
                        <i className="dot" style={{ background: p.color }} />
                        {p.name}
                      </span>
                    </td>
                    <td>{p.count}</td>
                    <td>{compact(p.input)}</td>
                    <td>{compact(p.output)}</td>
                    <td>{p.cache == null ? "—" : `${p.cache}%`}</td>
                    <td>{money(p.cost)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </div>
  );
}
