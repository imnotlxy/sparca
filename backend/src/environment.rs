use super::*;
use anyhow::{Context, ensure};
use devices::Engine;
use network::Network;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
    sync::Weak,
};
use tokio::{io::AsyncWriteExt, sync::Mutex};

pub type Builds = Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>;
const KEEP_ALIVE: &str = "trap 'exit 0' TERM; sleep infinity & wait";

fn resource_id(env: &Value, kind: &str, name: &str) -> String {
    let root = (kind != "image").then(|| env["cacheRoot"].as_str().unwrap_or_default());
    digest(&json!([kind, env["device"], root, name]))
}

pub async fn track(
    app: &App,
    env: &Value,
    kind: &'static str,
    name: String,
    owner: &str,
) -> anyhow::Result<()> {
    let mut data = json!({"id":env["id"],"runner":env["runner"],"device":env["device"],"cacheRoot":env["cacheRoot"],"resource":name,"owner":owner});
    if kind == "proposal" {
        data["image"] = json!(image_name(app, env));
    }
    let id = resource_id(env, kind, &name);
    app.db(move |db| {
        db.execute(
            "INSERT OR REPLACE INTO artifacts VALUES(?,?,?)",
            params![id, data, kind],
        )?;
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!(e.1))
}

fn obsolete(app: &App, db: &Connection) -> Result<Vec<(String, Value)>> {
    let settings: Value = db.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
    let mut testing = HashSet::new();
    let mut drafts = HashSet::new();
    let mut live = HashSet::new();
    let mut retain = |env: &Value| {
        live.insert(resource_id(env, "image", &image_name(app, env)));
        live.insert(resource_id(env, "cache", &cache::key(env)));
    };
    for mut env in settings["envs"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![default_environment()])
    {
        if device(&mut env, &settings).is_ok() {
            retain(&env);
        }
    }
    let mut rows=db.prepare("SELECT name,environment,needs_stop FROM workspaces WHERE session IS NOT NULL
        AND (idle_since IS NOT NULL OR needs_stop OR session IN (SELECT root FROM active_workspaces))")?;
    for row in rows.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Value>(1)?,
            r.get::<_, bool>(2)?,
        ))
    })? {
        let (name, env, active) = row?;
        if env["draft"] == true {
            if active {
                testing.insert(name.clone());
            }
            drafts.insert(name);
        } else if env["id"] != "host" {
            retain(&env);
        }
    }
    let mut artifacts = vec![];
    let mut rows = db.prepare("SELECT name,kind,environment FROM artifacts")?;
    for row in rows.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, Value>(2)?))
    })? {
        let (id, kind, artifact) = row?;
        let owner = artifact["owner"].as_str().unwrap();
        if kind == "proposal" && drafts.contains(owner) {
            if let Some(image) = artifact["image"].as_str() {
                live.insert(resource_id(&artifact, "image", image));
            }
            live.insert(resource_id(&artifact, "cache", &cache::key(&artifact)));
        } else if !testing.contains(owner) {
            artifacts.push((id, kind, artifact));
        }
    }
    Ok(artifacts
        .into_iter()
        .filter_map(|(id, kind, env)| (!live.contains(&id)).then_some((kind, env)))
        .collect())
}

pub async fn collect(app: &App) -> anyhow::Result<()> {
    let a = app.clone();
    let garbage = app
        .db(move |db| obsolete(&a, db))
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    for (kind, env) in garbage {
        let result = async {
            let engine = Engine::connect(app, &env).await?;
            let name = env["resource"].as_str().unwrap();
            if kind == "image" {
                engine.run(&["rmi", "--ignore", "--no-prune", name]).await?;
            } else {
                cache::Store::open(app, &engine, &env)
                    .await?
                    .operation(&engine, "delete", name, "", "")
                    .await?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if let Err(err) = result {
            eprintln!("Pending environment cleanup: {err}");
            continue;
        }
        app.db(move |db| {
            db.execute("DELETE FROM artifacts WHERE environment=?", params![env])?;
            devices::prune(db)
        })
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    }
    Ok(())
}

pub fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

pub fn validate(env: &mut Value) -> Result<()> {
    if env["id"] == "host" {
        return Err(Error::invalid("Host is a built-in environment"));
    }
    if !env["id"].is_string() || !env["runner"].is_string() {
        return Err(Error::invalid("Missing environment or device"));
    }
    git_read::validate(env)?;
    for field in ["script", "afterCheckout"] {
        if env.get(field).is_some_and(|v| !v.is_string()) {
            return Err(Error::invalid("Expected a shell script"));
        }
    }
    let image = env["image"].as_str().unwrap_or_default();
    if image.is_empty()
        || image.starts_with('-')
        || image.contains(char::is_whitespace)
        || image.starts_with("localhost/sparca-")
    {
        return Err(Error::invalid("Invalid base image"));
    }
    if env.get("repositories").is_none() {
        env["repositories"] = json!([]);
    }
    repositories::normalize(&mut env["repositories"])?;
    if let Some(vars) = env.get("variables") {
        for (key, v) in vars
            .as_object()
            .ok_or_else(|| Error::invalid("Expected environment variables"))?
        {
            if key.is_empty()
                || key.as_bytes()[0].is_ascii_digit()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || !v.is_string()
            {
                return Err(Error::invalid("Invalid environment variable"));
            }
        }
    }
    Ok(())
}

pub fn device(env: &mut Value, settings: &Value) -> Result<()> {
    let host = if env["runner"] == "local" {
        env.as_object_mut().unwrap().remove("device");
        settings
    } else {
        let runner = settings["services"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["kind"] == "runners" && s["id"] == env["runner"] && s["device"].is_string())
            .ok_or_else(|| Error::invalid("Verify the SSH device first"))?;
        env["device"] = runner["device"].clone();
        runner
    };
    env["cacheRoot"] = json!(host["cacheRoot"].as_str().unwrap_or_default());
    env["keepGroups"] = json!(host["keepGroups"] == true);
    Ok(())
}

pub fn device_options(env: &Value) -> &'static [&'static str] {
    if env["keepGroups"] == true {
        &["--group-add", "keep-groups"]
    } else {
        &[]
    }
}

pub fn inherit_repositories(env: &mut Value, session: &Value) {
    if env["repositories"].as_array().is_none_or(Vec::is_empty) {
        env["repositories"] = session
            .get("repositories")
            .cloned()
            .unwrap_or_else(|| json!([]));
    }
}

pub fn validate_host(session: &Value) -> Result<()> {
    if session.get("draft").is_some()
        || session["repositories"] != json!([])
        || session.get("branches").is_some_and(|v| v != &json!({}))
    {
        return Err(Error::invalid(
            "Host sessions cannot use drafts or repositories",
        ));
    }
    Ok(())
}

pub fn pin(session: &Value, settings: &Value) -> Result<Value> {
    if session["env"] == "host" {
        validate_host(session)?;
        return Ok(json!({"id":"host","repositories":[]}));
    }
    let mut env = if let Some(draft) = session.get("draft") {
        let mut env = draft.clone();
        env["draft"] = json!(true);
        env
    } else {
        settings["envs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["id"] == session["env"])
            .cloned()
            .or_else(|| (session["env"] == "default").then(default_environment))
            .ok_or_else(|| Error::invalid("Environment missing"))?
    };
    inherit_repositories(&mut env, session);
    validate(&mut env)?;
    for repo in env["repositories"].as_array_mut().unwrap() {
        if let Some(branch) = session["branches"]
            .get(repo["directory"].as_str().unwrap())
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            repo["branch"] = json!(branch);
        }
    }
    repositories::normalize(&mut env["repositories"])?;
    device(&mut env, settings)?;
    Ok(env)
}

pub struct Trial {
    env: Value,
    variables: Vec<Value>,
    _relay: git_read::Relay,
}

pub fn workspace_mount(name: &str) -> String {
    if name.ends_with("-trial") {
        "/workspace".to_owned()
    } else {
        format!("{name}:/workspace")
    }
}

pub struct Runtime<'a> {
    pub git: &'a [(String, String)],
    pub app: &'a App,
    pub engine: &'a Engine,
    pub network: &'a Network,
    pub variables: &'a [Value],
    pub redact: &'a [Value],
}

fn vars(env: &Value) -> Vec<String> {
    env["variables"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("--env={k}={}", v.as_str().unwrap()))
        .collect()
}

pub fn image_name(app: &App, env: &Value) -> String {
    let key = digest(&json!([
        env["image"],
        env["script"],
        env["variables"],
        env["network"],
        env["hosts"],
        env["credentials"]
    ]));
    format!("localhost/sparca-{}:{key}", app.namespace)
}

impl Runtime<'_> {
    pub async fn script(
        &self,
        name: &str,
        script: &str,
        setup: bool,
        env: &Value,
    ) -> anyhow::Result<String> {
        if script.trim().is_empty() {
            return Ok(String::new());
        }
        let mut variables = self.variables.to_vec();
        if setup {
            variables.extend(runs::git_variables(self.git.to_vec()));
        }
        let mut command = self.engine.command();
        command.args(["exec", "-i"]);
        if setup {
            command
                .args(vars(env))
                .args(self.network.args.iter().filter(|s| s.starts_with("--env=")));
        }
        command.args([name,"sh","-ec",r#"while [ "$#" -gt 0 ]; do IFS= read -r "$1"; export "$1"; shift; done; eval "$(cat)" 2>&1"#,"sparca"])
            .args(variables.iter().map(|v|v["key"].as_str().unwrap()));
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let send = async move {
            for c in &variables {
                input
                    .write_all(format!("{}\n", c["value"].as_str().unwrap()).as_bytes())
                    .await?;
            }
            input.write_all(script.as_bytes()).await
        };
        let (sent, output) = tokio::join!(send, child.wait_with_output());
        let output = output?;
        let status = output.status;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        for c in self.redact {
            if let Some(s) = c["value"].as_str() {
                text = text.replace(s, "[redacted]");
            }
        }
        ensure!(
            status.success(),
            "{} failed ({}): {text}",
            if setup { "Setup" } else { "Workspace command" },
            status
        );
        sent?;
        Ok(text)
    }

    async fn image(&self, name: &str, env: &Value) -> anyhow::Result<(String, String)> {
        let base = env["image"].as_str().context("Missing image")?;
        let script = env["script"].as_str().unwrap_or_default();
        if script.trim().is_empty() {
            return Ok((base.to_owned(), "Using base image".into()));
        }
        let image = image_name(self.app, env);
        let lock = {
            let mut builds = self.app.builds.lock().await;
            builds.retain(|_, entry| entry.strong_count() > 0);
            let entry = builds.entry(image.clone()).or_default();
            entry.upgrade().unwrap_or_else(|| {
                let guard = Arc::new(Mutex::new(()));
                *entry = Arc::downgrade(&guard);
                guard
            })
        };
        let _guard = lock.lock().await;
        track(
            self.app,
            env,
            "image",
            image.clone(),
            name.trim_end_matches("-trial"),
        )
        .await?;
        if self.engine.exists("image", &image).await? {
            return Ok((image, "Reused setup image".into()));
        }
        let build = format!("{name}-build");
        let network = self
            .network
            .args
            .iter()
            .filter(|a| !a.starts_with("--env="));
        let mut args = vec![
            "create",
            "--name",
            &build,
            "--privileged",
            "--workdir",
            "/",
            "--entrypoint",
            "sh",
        ];
        args.extend(network.map(String::as_str).chain([base, "-c", KEEP_ALIVE]));
        self.engine.run(&args).await?;
        let result = async {
            self.engine.run(&["start", &build]).await?;
            self.network.install(self.engine, &build).await?;
            let text = self.script(&build, script, true, env).await?;
            if self.network.certificate.is_some() {
                self.engine
                    .run(&["exec", &build, "rm", "-f", "/tmp/sparca-ca.pem"])
                    .await?;
            }
            self.engine.run(&["stop", &build]).await?;
            self.engine
                .run(&["commit", "--quiet", &build, &image])
                .await?;
            Ok((image, format!("Built setup image\n{text}")))
        }
        .await;
        self.engine.run(&["rm", "-fv", "--ignore", &build]).await?;
        result
    }

    pub async fn create(&self, name: &str, env: &Value) -> anyhow::Result<String> {
        let draft = env["draft"] == true;
        let workspace = workspace_mount(name);
        let mut args = vec![
            "create",
            "--name",
            name,
            "--privileged",
            "--volume",
            &workspace,
            "--mount",
            "type=volume,destination=/opt/sparca,ro=true",
            "--workdir",
            "/workspace",
            "--entrypoint",
            "sh",
        ];
        let cache;
        let variables;
        let (image, log) = if draft {
            (repositories::GIT_IMAGE.to_string(), String::new())
        } else {
            let store = cache::Store::open(self.app, self.engine, env).await?;
            track(
                self.app,
                env,
                "cache",
                cache::key(env),
                name.trim_end_matches("-trial"),
            )
            .await?;
            cache = store.clone_workspace(self.engine, name).await?;
            args.extend(["--volume", &cache]);
            variables = vars(env);
            args.extend(variables.iter().map(String::as_str));
            self.image(name, env).await?
        };
        args.extend(device_options(env));
        args.extend(self.network.args.iter().map(String::as_str));
        args.extend([&image, "-c", KEEP_ALIVE]);
        self.engine.run(&args).await?;
        Ok(log)
    }

    pub async fn call(
        &self,
        name: &str,
        draft: &Value,
        tested: &mut Option<Trial>,
        action: &str,
        args: &Value,
    ) -> anyhow::Result<Value> {
        let trial = format!("{name}-trial");
        match action {
            "inspect_environment" => {
                Ok(json!({"draft":draft,"tested":tested.as_ref().map(|t|&t.env)}))
            }
            "test_environment" => {
                let mut env = draft.clone();
                env.as_object_mut().unwrap().remove("draft");
                for key in [
                    "image",
                    "variables",
                    "repositories",
                    "script",
                    "afterCheckout",
                ] {
                    if let Some(v) = args.get(key) {
                        env[key] = v.clone();
                    }
                }
                validate(&mut env).map_err(|e| anyhow::anyhow!(e.1))?;
                let settings = self
                    .app
                    .db(|db| git_read::settings(db))
                    .await
                    .map_err(|e| anyhow::anyhow!(e.1))?;
                git_read::check_trial(draft, &settings, &env["repositories"])
                    .map_err(|e| anyhow::anyhow!(e.1))?;
                *tested = None;
                self.engine
                    .run(&["rm", "-fv", "--ignore", &format!("{trial}-git")])
                    .await?;
                self.engine.run(&["rm", "-fv", "--ignore", &trial]).await?;
                let log = self.create(&trial, &env).await?;
                self.engine.run(&["start", &trial]).await?;
                self.network.install(self.engine, &trial).await?;
                let paths = repositories::trial(self.app, self.engine, &trial, &env).await?;
                let relay = git_read::Relay::start(self.app, self.engine, &trial, draft).await?;
                let mut variables = self.variables.to_vec();
                variables.extend(relay.variables(self.git, draft, &settings));
                let output = Runtime {
                    variables: &variables,
                    ..*self
                }
                .script(
                    &trial,
                    env["afterCheckout"].as_str().unwrap_or_default(),
                    false,
                    &env,
                )
                .await?;
                *tested = Some(Trial {
                    env,
                    variables,
                    _relay: relay,
                });
                Ok(json!({"setup":log,"repositories":paths,"afterCheckout":output}))
            }
            "exec_environment" => {
                let tested = tested.as_ref().context("Test the environment first")?;
                let command = args["command"].as_str().context("Expected command")?;
                let rt = Runtime {
                    variables: &tested.variables,
                    ..*self
                };
                Ok(json!(rt.script(&trial, command, false, &tested.env).await?))
            }
            "propose_environment" => {
                let env = &tested.as_ref().context("Test the environment first")?.env;
                let mut proposal = env.clone();
                let snapshot = format!("proposal-{}", Uuid::new_v4());
                track(self.app, env, "proposal", snapshot.clone(), name).await?;
                cache::Store::open(self.app, self.engine, env)
                    .await?
                    .operation(self.engine, "propose", &snapshot, "", &trial)
                    .await?;
                proposal["snapshot"] = json!(snapshot);
                for k in ["device", "cacheRoot", "keepGroups"] {
                    proposal.as_object_mut().unwrap().remove(k);
                }
                Ok(proposal)
            }
            _ => anyhow::bail!("Unknown environment action"),
        }
    }
}
