use super::*;
use anyhow::{Context, ensure};
use devices::Engine;
use reqwest::{Client, Url, redirect::Policy};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[cfg(test)]
mod tests;

pub const GIT_IMAGE: &str =
    "docker.io/alpine/git@sha256:af4922c521d27bb75cb34e3c88c763134fec1d454a8e1f857a17558f5ea52fb1";

#[derive(Deserialize)]
struct Repo {
    url: String,
    branch: String,
    forge: Option<String>,
    directory: Option<String>,
}

struct Remote {
    url: String,
    auth: Option<(String, String)>,
    client: Client,
}

fn repository_url(value: &str) -> anyhow::Result<Url> {
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && !url.path().trim_matches('/').is_empty(),
        "Use an HTTPS repository URL without credentials"
    );
    Ok(url)
}

fn checkouts(db: &Connection, id: Uuid) -> Result<HashMap<(String, String), String>> {
    Ok(db
        .prepare("SELECT url,branch,path FROM checkouts WHERE session=?")?
        .query_map([id.to_string()], |r| {
            let path: String = r.get(2)?;
            Ok((
                (r.get(0)?, r.get(1)?),
                path.trim_start_matches("/workspace/").to_owned(),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

struct CheckoutPlan {
    repo: Repo,
    path: String,
    existing: bool,
}

pub fn normalize(repositories: &mut Value) -> Result<()> {
    let plans = layout(repositories, HashMap::new())?;
    for (repo, plan) in repositories.as_array_mut().unwrap().iter_mut().zip(plans) {
        repo["directory"] = json!(plan.path.trim_start_matches("/workspace/"));
    }
    Ok(())
}

fn layout(
    repositories: &Value,
    existing: HashMap<(String, String), String>,
) -> Result<Vec<CheckoutPlan>> {
    let repos: Vec<Repo> = serde_json::from_value(repositories.clone())
        .map_err(|_| Error::invalid("Invalid repositories"))?;
    let mut used: HashSet<_> = existing.values().cloned().collect();
    used.insert("uploads".to_owned());
    let mut keys = HashSet::new();
    for repo in &repos {
        let key = (repo.url.clone(), repo.branch.clone());
        if !keys.insert(key.clone()) {
            return Err(Error::invalid("Repository branch already attached"));
        }
        if let Some(name) = &repo.directory {
            if let Some(current) = existing.get(&key) {
                if name != current {
                    return Err(Error::invalid("Cannot rename an existing checkout"));
                }
            } else if !used.insert(name.clone()) {
                return Err(Error::invalid("Checkout directory already in use"));
            }
        }
    }
    let mut plans = vec![];
    for repo in repos {
        let url = repository_url(&repo.url).map_err(|e| Error::invalid(&e.to_string()))?;
        let current = existing.get(&(repo.url.clone(), repo.branch.clone()));
        let name = if let Some(name) = current.or(repo.directory.as_ref()) {
            name.clone()
        } else {
            let base = url
                .path()
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".git");
            let mut name = base.to_owned();
            let mut suffix = 2;
            while !used.insert(name.clone()) {
                name = format!("{base}-{suffix}");
                suffix += 1;
            }
            name
        };
        if name.trim().is_empty()
            || matches!(name.as_str(), "." | "..")
            || name.len() > 255
            || name.contains(['/', '\\', ':'])
            || name.contains(char::is_control)
        {
            return Err(Error::invalid("Invalid checkout directory name"));
        }
        plans.push(CheckoutPlan {
            repo,
            path: format!("/workspace/{name}"),
            existing: current.is_some(),
        });
    }
    Ok(plans)
}

impl Remote {
    async fn new(app: &App, repo: &Repo) -> anyhow::Result<Self> {
        let url = repository_url(&repo.url)?;
        let url = url.as_str().trim_end_matches('/').trim_end_matches(".git");
        let auth = if let Some(id) = repo.forge.clone() {
            let (endpoint, login, token): (String, String, String) = app
                .db(move |db| {
                    Ok(db.query_row(
                        "SELECT endpoint,login,token FROM forges WHERE id=?",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?)
                })
                .await
                .map_err(|_| anyhow::anyhow!("Reconnect the Git platform"))?;
            let root = Url::parse(&format!("{endpoint}/"))?;
            ensure!(
                url.strip_prefix(root.as_str())
                    .is_some_and(|s| s.split('/').count() == 2),
                "Repository does not belong to this platform"
            );
            Some((login, token))
        } else {
            None
        };
        let client = Client::builder()
            .user_agent("git/2.50.0")
            .redirect(Policy::none())
            .build()?;
        Ok(Self {
            url: format!("{url}.git"),
            auth,
            client,
        })
    }
    fn authorize(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth {
            Some((user, password)) => req.basic_auth(user, Some(password)),
            None => req,
        }
    }
    async fn resolve(&self, requested: &str) -> anyhow::Result<(String, String)> {
        let refs = self
            .authorize(
                self.client
                    .get(format!("{}/info/refs?service=git-upload-pack", self.url)),
            )
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        select_branch(&refs, requested)?.with_context(|| format!("Branch unavailable: {requested}"))
    }
    async fn download(
        &self,
        sha: &str,
        haves: &[String],
        pack: &mut (impl AsyncWrite + Unpin),
    ) -> anyhow::Result<()> {
        let pkt = |s: String| format!("{:04x}{s}", s.len() + 4);
        let want = pkt(format!(
            "want {sha} ofs-delta thin-pack{}\n",
            if sha.len() == 64 {
                " object-format=sha256"
            } else {
                ""
            }
        ));
        let haves: String = haves
            .iter()
            .map(|sha| pkt(format!("have {sha}\n")))
            .collect();
        let body = format!("{want}0000{haves}{}", pkt("done\n".into()));
        let mut response = self
            .authorize(self.client.post(format!("{}/git-upload-pack", self.url)))
            .header("Content-Type", "application/x-git-upload-pack-request")
            .header("Accept", "application/x-git-upload-pack-result")
            .body(body)
            .send()
            .await?
            .error_for_status()?;
        ensure!(response.status().is_success(), "Git redirects are disabled");
        let mut head = vec![];
        let acknowledged = loop {
            head.extend(response.chunk().await?.context("Missing Git pack")?);
            if let Some(len) = head.get(..4) {
                let len = usize::from_str_radix(std::str::from_utf8(len)?, 16)?;
                if head.len() >= len {
                    break len;
                }
            }
        };
        let acknowledgement = head.get(4..acknowledged).unwrap_or_default();
        ensure!(
            acknowledgement.starts_with(b"ACK ") || acknowledgement == b"NAK\n",
            "Invalid Git acknowledgement"
        );
        pack.write_all(&head[acknowledged..]).await?;
        while let Some(chunk) = response.chunk().await? {
            pack.write_all(&chunk).await?
        }
        Ok(())
    }
    async fn checkout(
        &self,
        engine: &Engine,
        container: &str,
        store: &cache::Store,
        requested: &str,
        path: &str,
    ) -> anyhow::Result<(String, String)> {
        let (branch, sha) = self.resolve(requested).await?;
        let mut child = git(engine, container, Some(store))
            .args([
                r#"
        mkdir -p "$1"
        mirror="$1/$2"
        exec 9>"$mirror.lock"
        flock 9
        git init -q --bare --object-format="$3" "$mirror.git"
        git -C "$mirror.git" for-each-ref --format='%(objectname)'
        echo
        exec >/dev/null
        git -C "$mirror.git" index-pack --stdin --fix-thin
        git -C "$mirror.git" update-ref "refs/heads/$4" "$5"
        git -C "$mirror.git" -c gc.autoDetach=false gc --auto -q
        if test -d "$7"; then rmdir "$7"; fi
        mkdir "$7"
        cd "$7"
        trap 'rm -rf -- "$7"' EXIT
        git init -q --object-format="$3" -b "$4"
        git remote add origin "$6"
        git fetch -q "$mirror.git" "refs/heads/$4:refs/remotes/origin/$4"
        git reset -q --hard "$5"
        git branch --set-upstream-to="origin/$4"
        trap - EXIT
    "#,
                "checkout",
                &store.mirrors(),
                &environment::digest(&json!(self.url)),
                if sha.len() == 64 { "sha256" } else { "sha1" },
                &branch,
                &sha,
                &self.url,
                path,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut mirrored = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut haves = vec![];
        while let Some(sha) = mirrored.next_line().await?
            && !sha.is_empty()
        {
            haves.push(sha);
        }
        let mut input = child.stdin.take().unwrap();
        self.download(&sha, &haves, &mut input).await?;
        drop(input);
        ensure!(
            child.wait().await?.success(),
            "Failed to check out {branch}"
        );
        Ok((branch, sha))
    }
}

fn select_branch(mut refs: &[u8], requested: &str) -> anyhow::Result<Option<(String, String)>> {
    let mut branch = requested.to_owned();
    while refs.len() >= 4 {
        let len = usize::from_str_radix(std::str::from_utf8(&refs[..4])?, 16)?;
        if len == 0 {
            refs = &refs[4..];
            continue;
        }
        let line =
            String::from_utf8_lossy(refs.get(4..len).context("Malformed Git advertisement")?);
        refs = &refs[len..];
        let (item, capabilities) = line
            .trim_end()
            .split_once('\0')
            .unwrap_or((line.trim_end(), ""));
        if branch.is_empty()
            && let Some(head) = capabilities
                .split_whitespace()
                .find_map(|c| c.strip_prefix("symref=HEAD:refs/heads/"))
        {
            branch = head.to_owned();
        }
        if let Some((sha, name)) = item.split_once(' ')
            && name.strip_prefix("refs/heads/") == Some(&branch)
        {
            ensure!(oid(sha), "Invalid Git object id");
            return Ok(Some((branch, sha.to_owned())));
        }
    }
    Ok(None)
}

fn git(engine: &Engine, container: &str, store: Option<&cache::Store>) -> tokio::process::Command {
    let mut cmd = engine.command();
    cmd.args(["run", "--privileged", "--rm", "-i", "--network", "none"]);
    if let Some(store) = store {
        cmd.args(["--volume", &store.volume()]);
    }
    cmd.args([
        "--volumes-from",
        container,
        "-w",
        "/workspace",
        "--entrypoint",
        "sh",
        GIT_IMAGE,
        "-ec",
    ]);
    cmd
}

struct Checkout {
    engine: Engine,
    name: String,
    path: String,
    url: String,
    base: Option<String>,
}

impl Checkout {
    async fn open(app: &App, id: Uuid, path: String) -> anyhow::Result<Self> {
        let (name, env, url, path, base): (String, Value, String, String, Option<String>) = app
            .db(move |db| {
                let sql = "SELECT w.name,w.environment,c.url,c.path,c.base_commit
                FROM checkouts c JOIN workspaces w USING(session) JOIN sessions s ON s.root=c.session WHERE s.id=? AND c.path=?";
                Ok(db.query_row(sql, params![id.to_string(), path], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?)
            })
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
        Ok(Self {
            engine: Engine::connect(app, &env).await?,
            name,
            url,
            path,
            base,
        })
    }
    async fn run(&self, script: &str, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        let out = git(&self.engine, &self.name, None)
            .arg(format!(
                "cd \"$1\"; shift; export GIT_NO_REPLACE_OBJECTS=1; {script}"
            ))
            .arg("review")
            .arg(&self.path)
            .args(args)
            .output()
            .await?;
        ensure!(
            out.status.success(),
            "Git: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(out.stdout)
    }
    async fn text(&self, script: &str, args: &[&str]) -> anyhow::Result<String> {
        Ok(String::from_utf8_lossy(&self.run(script, args).await?)
            .trim_end()
            .into())
    }
}

#[derive(Deserialize)]
pub struct View {
    path: Option<String>,
    history: Option<bool>,
}
pub async fn inspect(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    axum::extract::Query(view): axum::extract::Query<View>,
) -> Result<Json<Value>> {
    let paths = app
        .db(move |db| {
            Ok(db
                .prepare("SELECT path FROM checkouts WHERE session=(SELECT root FROM sessions WHERE id=?) ORDER BY path")?
                .query_map([id.to_string()], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await?;
    let Some(path) = view.path.or_else(|| paths.first().cloned()) else {
        return Ok(Json(json!({"paths":[]})));
    };
    let mut data = snapshot(&app, id, path, view.history)
        .await
        .map_err(|e| Error::invalid(&e.to_string()))?;
    data["paths"] = json!(paths);
    Ok(Json(data))
}

async fn snapshot(
    app: &App,
    id: Uuid,
    path: String,
    history: Option<bool>,
) -> anyhow::Result<Value> {
    let repo = Checkout::open(app, id, path).await?;
    let script = r#"
            git branch --show-current
            printf '\0'
            if test "$2" != diff; then git log --pretty=format:'%h %as %an · %s'; fi
            printf '\0'
            if test "$2" = history; then exit 0; fi
            export GIT_INDEX_FILE=/tmp/review-index
            git read-tree HEAD
            git add -N -- .
            git diff --no-ext-diff --no-textconv "$1" --
        "#;
    let mode = match history {
        Some(true) => "history",
        Some(false) => "diff",
        None => "both",
    };
    let output = repo
        .text(script, &[repo.base.as_deref().unwrap_or("HEAD"), mode])
        .await?;
    let mut parts = output.splitn(3, '\0');
    let branch = parts.next().unwrap().trim();
    let history = parts.next().context("Missing history")?;
    let diff = parts.next().context("Missing diff")?;
    Ok(json!({"path":repo.path,"base":repo.base,"branch":branch,"history":history,"diff":diff}))
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub async fn prepare_push(app: &App, id: Uuid, data: &mut Value) -> anyhow::Result<()> {
    let checkout = Checkout::open(app, id, data["path"].as_str().unwrap().to_owned()).await?;
    let url = format!(
        "{}/{}",
        data["endpoint"].as_str().unwrap(),
        data["repo"].as_str().unwrap()
    );
    ensure!(
        checkout
            .url
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .eq_ignore_ascii_case(&url),
        "Checkout does not match destination"
    );
    let branch = data["branch"].as_str().unwrap();
    ensure!(
        !branch.starts_with('-') && !branch.contains(['\n', '\r', '\0']),
        "Invalid branch"
    );
    let info = checkout
        .text(
            r#"
        git check-ref-format "refs/heads/$1"
        git rev-parse HEAD
        if test -n "$2"; then echo "$2"; else git for-each-ref --count=1 --format='%(objectname)' refs/remotes/origin; fi
    "#,
            &[branch,checkout.base.as_deref().unwrap_or_default()],
        )
        .await?;
    let (sha, base) = info.split_once('\n').context("Missing checkout base")?;
    ensure!(oid(sha) && oid(base), "Invalid commit");
    let diff = checkout
        .text(
            r#"
        git log --oneline "$1..$2"
        printf '\0'
        git diff --no-ext-diff --no-textconv "$1" "$2" --
    "#,
            &[base, sha],
        )
        .await?;
    data["sha"] = json!(sha);
    data["baseCommit"] = json!(base);
    let (log, patch) = diff.split_once('\0').context("Missing push diff")?;
    data["diff"] = json!(format!("{log}{patch}"));
    Ok(())
}

pub async fn push(
    app: &App,
    id: Uuid,
    forge: &forge::Forge,
    data: &Value,
) -> anyhow::Result<Value> {
    let get = |key: &str| data[key].as_str().unwrap();
    let checkout = Checkout::open(app, id, get("path").into()).await?;
    let url = format!("{}/{}.git", get("endpoint"), get("repo"));
    let client = Client::builder()
        .user_agent("git/2.50.0")
        .redirect(Policy::none())
        .build()?;
    let auth = |req| forge.git(req, get("login"));
    let refs = auth(client.get(format!("{url}/info/refs?service=git-receive-pack")))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    ensure!(
        refs.starts_with(b"001f# service=git-receive-pack"),
        "Invalid Git receive advertisement"
    );
    let branch = get("branch");
    let sha = get("sha");
    let old = select_branch(&refs, branch)?.map(|(_, v)| v);
    let reference = format!("refs/heads/{branch}");
    if old.as_deref() != Some(sha) {
        let base = old.as_deref().unwrap_or(get("baseCommit"));
        let pack = checkout
            .run(
                r#"
            git merge-base --is-ancestor "$1" "$2" || { echo "Not a fast-forward" >&2; exit 1; }
            printf '%s\n^%s\n' "$2" "$1" | git pack-objects --stdout --revs
        "#,
                &[base, sha],
            )
            .await?;
        let old = old.unwrap_or_else(|| "0".repeat(sha.len()));
        let format = if sha.len() == 64 {
            " object-format=sha256"
        } else {
            ""
        };
        let command = format!("{old} {sha} {reference}\0report-status{format}\n");
        ensure!(command.len() < 65516, "Branch too long");
        let mut body = format!("{:04x}{command}0000", command.len() + 4).into_bytes();
        body.extend(pack);
        let response = auth(client.post(format!("{url}/git-receive-pack")))
            .header("Content-Type", "application/x-git-receive-pack-request")
            .body(body)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        ensure!(
            response
                .lines()
                .any(|s| s.get(4..) == Some(&format!("ok {reference}"))),
            "Push rejected: {response}"
        );
    }
    Ok(json!({"branch":branch,"sha":sha,"repo":get("repo")}))
}

async fn checkout(
    app: &App,
    id: Option<Uuid>,
    engine: &Engine,
    container: &str,
    store: &cache::Store,
    plan: CheckoutPlan,
) -> anyhow::Result<String> {
    let CheckoutPlan { repo, path, .. } = plan;
    let (branch, sha) = Remote::new(app, &repo)
        .await?
        .checkout(engine, container, store, &repo.branch, &path)
        .await?;
    let description = format!("{path}: {branch} {sha}");
    let Some(id) = id else { return Ok(description) };
    app.db(move |db| {
        db.execute(
            "INSERT INTO checkouts VALUES(?,?,?,?,?)
             ON CONFLICT(session,url,branch) DO UPDATE SET path=excluded.path,base_commit=excluded.base_commit",
            params![id.to_string(), repo.url, repo.branch, path, sha],
        )?;
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!(e.1))?;
    Ok(description)
}

pub async fn trial(
    app: &App,
    engine: &Engine,
    name: &str,
    env: &Value,
) -> anyhow::Result<Vec<String>> {
    let store = cache::Store::open(app, engine, env).await?;
    let mut paths = vec![];
    for item in layout(&env["repositories"], HashMap::new()).map_err(|e| anyhow::anyhow!(e.1))? {
        paths.push(checkout(app, None, engine, name, &store, item).await?);
    }
    Ok(paths)
}

async fn verify_checkouts(
    engine: &Engine,
    container: &str,
    plans: &mut [CheckoutPlan],
) -> anyhow::Result<()> {
    let recorded: Vec<_> = plans.iter_mut().filter(|plan| plan.existing).collect();
    if recorded.is_empty() {
        return Ok(());
    }
    let script = r#"
        for path do
            if test -e "$path/.git" || { test -d "$path" && test -n "$(ls -A "$path")"; }; then
                printf 1
            else
                printf 0
            fi
        done
    "#;
    let mut args = vec!["exec", container, "sh", "-ec", script, "checkouts"];
    args.extend(recorded.iter().map(|plan| plan.path.as_str()));
    let present = engine.run(&args).await?;
    for (plan, flag) in recorded.into_iter().zip(present.bytes()) {
        plan.existing = flag == b'1';
    }
    Ok(())
}

pub async fn attach(
    app: &App,
    id: Uuid,
    run: Uuid,
    engine: &Engine,
    container: &str,
    env: &Value,
    ready: &std::path::Path,
) -> anyhow::Result<Vec<String>> {
    let recorded = app
        .db(move |db| checkouts(db, id))
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let mut plans = layout(&env["repositories"], recorded).map_err(|e| anyhow::anyhow!(e.1))?;
    let store = cache::Store::open(app, engine, env).await?;
    verify_checkouts(engine, container, &mut plans).await?;
    if plans.iter().any(|plan| !plan.existing) && ready.try_exists()? {
        tokio::fs::remove_file(ready).await?;
    }
    let mut paths = vec![];
    let mut failed = false;
    for plan in plans {
        paths.push(plan.path.clone());
        if plan.existing {
            continue;
        }
        let call = Uuid::new_v4();
        app.append(
            run,
            json!({"type":"tool","id":call,"name":"checkout","title":plan.repo.url}),
        )
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
        let result = checkout(app, Some(id), engine, container, &store, plan).await;
        failed |= result.is_err();
        let event = json!({"type":"result","id":call,"text":match &result{Ok(path)=>path.clone(),Err(e)=>e.to_string()},"error":result.is_err()});
        app.append(run, event)
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
    }
    ensure!(
        !failed,
        "Repository checkout failed. Check the repository settings and resend to retry."
    );
    Ok(paths)
}
