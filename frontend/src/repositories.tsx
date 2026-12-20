import { useState, useEffect, useId } from "react";
import { api } from "./api";
import { BookMarked, Folder, GitBranch, Plus, X } from "lucide-react";
import { Button } from "./ui/button";
import { useT, useApp, type Repository, type GitRead } from "./store";

function useGitReadLabels() {
  const t = useT();
  return {
    attached: t("Public and attached repositories", "公开仓库和已挂载的仓库"),
    all: t(
      "All repositories readable by connected accounts",
      "已连接账号可读的全部仓库",
    ),
  };
}

export function GitReadSummary({ value }: { value?: GitRead }) {
  const global = useApp((s) => s.gitRead);
  const labels = useGitReadLabels();
  const t = useT();
  return (
    <small>
      Git · {labels[value ?? global]}
      {value ? "" : t(" (default)", "（默认）")}
    </small>
  );
}

export function GitReadField({
  value,
  onChange,
  inherit = false,
}: {
  value?: GitRead;
  onChange: (value: GitRead | undefined) => void;
  inherit?: boolean;
}) {
  const t = useT();
  const global = useApp((s) => s.gitRead);
  const labels = useGitReadLabels();
  return (
    <label>
      {inherit
        ? t("Git read access", "Git 读取权限")
        : t("Default Git read access", "默认 Git 读取权限")}
      <select
        value={value ?? ""}
        onChange={(e) =>
          onChange((e.target.value || undefined) as GitRead | undefined)
        }
      >
        {inherit && (
          <option value="">
            {t("Use default", "继承默认值")} · {labels[global]}
          </option>
        )}
        {Object.entries(labels).map(([key, label]) => (
          <option key={key} value={key}>
            {label}
          </option>
        ))}
      </select>
      <small>
        {(value ?? global) === "all"
          ? t(
              "Includes private repositories not attached to the session.",
              "包括未挂载到会话的私有仓库。",
            )
          : t(
              "Git credentials are used only for attached repositories.",
              "仅为已挂载仓库使用 Git 凭据。",
            )}
      </small>
    </label>
  );
}

type Catalog = { endpoint: string; rows: { name: string; branch?: string }[] };
function useCatalog(path?: string) {
  const [catalog, set] = useState<Catalog>();
  const [error, setError] = useState("");
  useEffect(() => {
    set(undefined);
    setError("");
    if (!path) return;
    const abort = new AbortController();
    api<Catalog>(path, { signal: abort.signal })
      .then(set)
      .catch((e) => {
        if (!abort.signal.aborted) setError(String(e));
      });
    return () => abort.abort();
  }, [path]);
  return { catalog, error };
}

function RepositoryFields({
  repo,
  duplicate,
  occupied,
  edit,
  remove,
}: {
  repo: Repository;
  duplicate: boolean;
  occupied: boolean;
  edit: (change: Partial<Repository>) => void;
  remove: () => void;
}) {
  const t = useT();
  const id = useId();
  const services = useApp((s) => s.services).filter(
    (s) => s.kind === "forge" && s.auth,
  );
  const path = repo.forge ? `forges/${repo.forge}` : undefined;
  const { catalog, error } = useCatalog(path);
  const selected = catalog?.rows.find(
    (r) => `${catalog.endpoint}/${r.name}` === repo.url,
  );
  const branches = useCatalog(
    selected ? `${path}?repo=${encodeURIComponent(selected.name)}` : undefined,
  );
  const directory = repo.directory ?? "";
  const invalid =
    directory &&
    (!directory.trim() ||
      [".", ".."].includes(directory) ||
      /[/\\:\p{Cc}]/u.test(directory) ||
      new TextEncoder().encode(directory).length > 255);
  const problem = duplicate
    ? t("Branch already attached", "已附加此分支")
    : occupied
      ? t("Directory already in use", "目录已被占用")
      : invalid
        ? t("Enter a single directory name", "请输入单个目录名")
        : "";
  return (
    <div className="card stack gap-2 p-3">
      {(services.length > 0 || repo.forge) && (
        <select
          aria-label={t("Git platform", "代码托管")}
          value={repo.forge || ""}
          onChange={(e) =>
            edit({ forge: e.target.value || undefined, url: "", branch: "" })
          }
        >
          <option value="">{t("Manual URL", "手动输入地址")}</option>
          {services.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name} ({s.login})
            </option>
          ))}
          {repo.forge && !services.some((x) => x.id === repo.forge) && (
            <option value={repo.forge}>{t("Disconnected", "已断开")}</option>
          )}
        </select>
      )}
      <div className="row">
        <BookMarked className="muted" />
        {repo.forge ? (
          <select
            required
            aria-label={t("Repository", "仓库")}
            value={repo.url}
            onChange={(e) => edit({ url: e.target.value, branch: "" })}
          >
            <option value="">{t("Select repository", "选择仓库")}</option>
            {repo.url && !selected && (
              <option value={repo.url}>{repo.url}</option>
            )}
            {catalog?.rows.map((r) => (
              <option key={r.name} value={`${catalog.endpoint}/${r.name}`}>
                {r.name}
              </option>
            ))}
          </select>
        ) : (
          <input
            aria-label={t("Repository URL", "仓库地址")}
            required
            type="url"
            pattern="https://[^@\s?#]+/[^?#\s]+"
            placeholder="https://github.com/owner/repo"
            value={repo.url}
            onChange={(e) => edit({ url: e.target.value.trim() })}
          />
        )}
        <Button
          variant="ghost"
          size="icon-sm"
          type="button"
          title={t("Detach", "移除仓库")}
          onClick={remove}
        >
          <X />
        </Button>
      </div>
      <div className="row">
        <GitBranch className="muted" />
        <input
          list={id}
          aria-label={t("Branch", "分支")}
          placeholder={selected?.branch || t("Default branch", "默认分支")}
          value={repo.branch}
          onChange={(e) => edit({ branch: e.target.value.trim() })}
        />
        <datalist id={id}>
          {branches.catalog?.rows.map((r) => (
            <option key={r.name} value={r.name} />
          ))}
        </datalist>
      </div>
      <div className="row">
        <Folder className="muted" />
        <input
          aria-label={t("Checkout directory", "检出目录")}
          placeholder={t("Automatic (repository name)", "自动（仓库名）")}
          value={directory}
          ref={(input) => {
            input?.setCustomValidity(problem);
          }}
          onChange={(e) => edit({ directory: e.target.value || undefined })}
        />
      </div>
      {problem && <small role="alert">{problem}</small>}
      {(error || branches.error) && (
        <small role="alert">{error || branches.error}</small>
      )}
    </div>
  );
}

export function Repositories({
  value,
  onChange,
}: {
  value: Repository[];
  onChange: (next: Repository[]) => void;
}) {
  const t = useT();
  return (
    <fieldset className="stack">
      <div className="row justify-between">
        <b className="text-[13px]">{t("Repositories", "仓库")}</b>
        <Button
          variant="outline"
          size="sm"
          type="button"
          onClick={() => onChange([...value, { url: "", branch: "" }])}
        >
          <Plus />
          {t("Attach repository", "附加仓库")}
        </Button>
      </div>
      {value.map((repo, i) => {
        const same = (other: Repository) =>
          other.url === repo.url && other.branch === repo.branch;
        function edit(change: Partial<Repository>) {
          onChange(value.with(i, { ...repo, ...change }));
        }
        return (
          <RepositoryFields
            key={i}
            repo={repo}
            duplicate={!!repo.url && value.slice(0, i).some(same)}
            occupied={
              !!repo.directory &&
              (repo.directory === "uploads" ||
                value.some((r, j) => i !== j && r.directory === repo.directory))
            }
            edit={edit}
            remove={() => onChange(value.toSpliced(i, 1))}
          />
        );
      })}
    </fieldset>
  );
}

export function directories(repos: Repository[]) {
  const used = new Set(["uploads", ...repos.map((r) => r.directory)]);
  return repos.map((repo) => {
    if (repo.directory) return repo;
    const base = new URL(repo.url).pathname
      .replace(/\/+$/, "")
      .split("/")
      .pop()!
      .replace(/\.git$/, "");
    let directory = base;
    for (let i = 2; used.has(directory); i++) directory = `${base}-${i}`;
    used.add(directory);
    return { ...repo, directory };
  });
}
