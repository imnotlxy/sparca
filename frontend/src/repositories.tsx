import { useState, useEffect, useId } from "react";
import { api } from "./api";
import { BookMarked, Folder, GitBranch, Plus, X } from "lucide-react";
import { Button } from "./ui/button";
import { useT, useApp, type Repository, type GitRead } from "./store";

function useGitReadLabels() {
  const t = useT();
  return {
    attached: t("repositories.publicAndAttachedRepositories"),
    all: t("repositories.accountRepositories"),
  };
}

export function GitReadSummary({ value }: { value?: GitRead }) {
  const global = useApp((s) => s.gitRead);
  const labels = useGitReadLabels();
  const t = useT();
  return (
    <small>
      Git · {labels[value ?? global]}
      {value ? "" : t("repositories.default")}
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
        ? t("repositories.gitReadAccess")
        : t("repositories.defaultGitReadAccess")}
      <select
        value={value ?? ""}
        onChange={(e) =>
          onChange((e.target.value || undefined) as GitRead | undefined)
        }
      >
        {inherit && (
          <option value="">
            {t("repositories.useDefault")} · {labels[global]}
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
          ? t("repositories.privateAccessHelp")
          : t("repositories.attachedAccessHelp")}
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
    ? t("repositories.branchAlreadyAttached")
    : occupied
      ? t("repositories.directoryAlreadyInUse")
      : invalid
        ? t("repositories.enterASingleDirectoryName")
        : "";
  return (
    <div className="card stack gap-2 p-3">
      {(services.length > 0 || repo.forge) && (
        <select
          aria-label={t("repositories.gitPlatform")}
          value={repo.forge || ""}
          onChange={(e) =>
            edit({ forge: e.target.value || undefined, url: "", branch: "" })
          }
        >
          <option value="">{t("repositories.manualUrl")}</option>
          {services.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name} ({s.login})
            </option>
          ))}
          {repo.forge && !services.some((x) => x.id === repo.forge) && (
            <option value={repo.forge}>{t("repositories.disconnected")}</option>
          )}
        </select>
      )}
      <div className="row">
        <BookMarked className="muted" />
        {repo.forge ? (
          <select
            required
            aria-label={t("common.repository")}
            value={repo.url}
            onChange={(e) => edit({ url: e.target.value, branch: "" })}
          >
            <option value="">{t("repositories.selectRepository")}</option>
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
            aria-label={t("repositories.repositoryUrl")}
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
          title={t("repositories.detach")}
          onClick={remove}
        >
          <X />
        </Button>
      </div>
      <div className="row">
        <GitBranch className="muted" />
        <input
          list={id}
          aria-label={t("common.branch")}
          placeholder={selected?.branch || t("common.defaultBranch")}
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
          aria-label={t("repositories.checkoutDirectory")}
          placeholder={t("repositories.automaticRepositoryName")}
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
        <b className="text-[13px]">{t("repositories.repositories")}</b>
        <Button
          variant="outline"
          size="sm"
          type="button"
          onClick={() => onChange([...value, { url: "", branch: "" }])}
        >
          <Plus />
          {t("repositories.attachRepository")}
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
