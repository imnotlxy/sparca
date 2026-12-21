use super::*;
use devices::Engine;
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};
use tokio::{
    process::Command,
    sync::{Mutex, OwnedMutexGuard, oneshot},
};

pub type Running = Arc<Mutex<HashMap<(Uuid, Uuid), oneshot::Sender<()>>>>;
pub type Containers = Arc<Mutex<HashMap<Uuid, std::sync::Weak<Mutex<Container>>>>>;

#[derive(Default)]
pub struct Container {
    root: Uuid,
    users: usize,
    lock: Option<std::fs::File>,
    engine: Option<Engine>,
    network: Option<network::Network>,
    git: Option<git_read::Relay>,
    repositories: Vec<String>,
    worker: Option<harness::Harness>,
    workspace: Option<(String, Value)>,
    idle: Option<oneshot::Sender<()>>,
    retire: bool,
}

impl Container {
    async fn stop(&mut self, app: &App) -> anyhow::Result<()> {
        let mut live = std::mem::replace(
            self,
            Self {
                root: self.root,
                ..Default::default()
            },
        );
        if let Some(worker) = live.worker.take() {
            worker.close().await;
        }
        if let Some((name, env)) = live.workspace {
            let engine = live.engine.as_ref().unwrap();
            network::stop(engine, &name, &env, false).await?;
            stopped_cache(app, engine, &env, &name).await?;
            mark(app, &name, false).await?;
        }
        Ok(())
    }

    fn schedule_stop(&mut self, app: App, shared: Arc<Mutex<Self>>) -> tokio::task::JoinHandle<()> {
        let (hold, mut wake) = oneshot::channel();
        self.idle = Some(hold);
        let mut minutes = app.idle_minutes.subscribe();
        let since = tokio::time::Instant::now();
        tokio::spawn(async move {
            loop {
                let delay = Duration::from_secs(minutes.borrow_and_update().saturating_mul(60));
                let mut live = tokio::select! {
                    biased;
                    _ = &mut wake => return,
                    _ = minutes.changed() => continue,
                    live = async {
                        tokio::time::sleep(delay.saturating_sub(since.elapsed())).await;
                        shared.lock().await
                    } => live,
                };
                if wake.try_recv() == Err(oneshot::error::TryRecvError::Closed) {
                    return;
                }
                if let Err(e) = live.stop(&app).await {
                    eprintln!("Workspace shutdown: {e}");
                }
                return;
            }
        })
    }
}

pub async fn retire(app: &App, root: Uuid) -> Result<()> {
    let shared = app
        .containers
        .lock()
        .await
        .get(&root)
        .and_then(|entry| entry.upgrade());
    if let Some(shared) = shared {
        let mut live = shared.lock().await;
        if live.users == 0 {
            live.stop(app).await.map_err(Error::internal)?;
        } else {
            live.retire = true;
        }
    }
    Ok(())
}

pub async fn shutdown(app: &App) {
    for (_, stop) in app.running.lock().await.drain() {
        let _ = stop.send(());
    }
    let roots: Vec<_> = app
        .containers
        .lock()
        .await
        .values()
        .filter_map(|entry| entry.upgrade())
        .collect();
    let mut closing = tokio::task::JoinSet::new();
    for shared in roots {
        let app = app.clone();
        closing.spawn(async move {
            let mut activity = app.activity.subscribe();
            loop {
                let mut live = shared.lock().await;
                if live.users == 0 {
                    return live.stop(&app).await;
                }
                drop(live);
                activity.changed().await?;
            }
        });
    }
    while let Some(result) = closing.join_next().await {
        if let Err(e) = result
            .map_err(anyhow::Error::from)
            .and_then(|result| result)
        {
            eprintln!("Workspace shutdown: {e}");
        }
    }
}

async fn shared_container(app: &App, id: Uuid) -> Result<Arc<Mutex<Container>>> {
    let root = app
        .db(move |db| {
            let root: String = db.query_row(
                "SELECT root FROM sessions WHERE id=?",
                [id.to_string()],
                |r| r.get(0),
            )?;
            root.parse().map_err(Error::internal)
        })
        .await?;
    let mut containers = app.containers.lock().await;
    if let Some(live) = containers.get(&root).and_then(|entry| entry.upgrade()) {
        return Ok(live);
    }
    containers.retain(|_, entry| entry.strong_count() > 0);
    let live = Arc::new(Mutex::new(Container {
        root,
        ..Default::default()
    }));
    containers.insert(root, Arc::downgrade(&live));
    Ok(live)
}

pub fn harness() -> Command {
    let mut cmd = Command::new("node");
    cmd.arg("harness/src/index.js")
        .env_remove("SPARCA_TOKEN")
        .kill_on_drop(true);
    cmd
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Steer,
    Queue,
}

#[derive(Deserialize)]
pub struct Prompt {
    mode: Option<Mode>,
    text: String,
    model: String,
    level: String,
    #[serde(default)]
    files: Vec<files::File>,
}

pub async fn start(
    State(app): State<App>,
    Path((id, run)): Path<(Uuid, Uuid)>,
    Json(input): Json<Prompt>,
) -> Result<Json<Value>> {
    if input.text.trim().is_empty() && input.files.is_empty() {
        return Err(Error::invalid("Empty prompt"));
    }
    files::validate(&app, id, &input.files).await?;
    let mut prompt = json!({"type":"user","text":input.text,"model":input.model,"level":input.level,"files":input.files});
    if let Some(mode) = input.mode {
        prompt["mode"] = json!(mode);
        prompt["messageId"] = json!(run);
        app.db(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let key = run.to_string();
            if tx.prepare("SELECT 1 FROM events WHERE data->>'messageId'=?1
                UNION ALL SELECT 1 FROM steering WHERE id=?1
                UNION ALL SELECT 1 FROM runs WHERE id=?1")?.exists([&key])? {
                return Ok(());
            }
            if tx.execute("INSERT INTO steering SELECT ?1,s.id,?3 FROM sessions s JOIN sessions root ON s.root=root.id
                WHERE s.id=?2 AND NOT coalesce(root.data->>'archived',0)",params![key,id.to_string(),prompt])? == 0 {
                return Err(Error::conflict());
            }
            tx.commit()?;
            Ok(())
        }).await?;
        app.activity.send_replace(Uuid::new_v4());
        app.dispatch.notify_one();
    } else {
        launch(&app, id, run, prompt).await?;
    }
    Ok(Json(json!({"run":run})))
}

#[derive(Deserialize)]
pub struct Edit {
    text: String,
}

pub async fn edit(
    State(app): State<App>,
    Path(key): Path<(Uuid, Uuid)>,
    Json(edit): Json<Edit>,
) -> Result<Json<Value>> {
    change_pending(&app, key, Some(edit.text)).await
}

pub async fn withdraw(
    State(app): State<App>,
    Path(key): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>> {
    change_pending(&app, key, None).await
}

async fn change_pending(
    app: &App,
    (id, message): (Uuid, Uuid),
    text: Option<String>,
) -> Result<Json<Value>> {
    app.db(move |db| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let key = message.to_string();
        let id = id.to_string();
        let mut prompt: Value = rusqlite::OptionalExtension::optional(tx.query_row(
            "SELECT prompt FROM steering WHERE id=? AND session=? AND prompt->>'mode' IS NOT NULL",
            params![key, id],
            |r| r.get(0),
        ))?
        .ok_or_else(Error::conflict)?;
        if let Some(text) = text {
            if text.trim().is_empty() && prompt["files"].as_array().unwrap().is_empty() {
                return Err(Error::invalid("Empty prompt"));
            }
            prompt["text"] = json!(text);
            tx.execute(
                "UPDATE steering SET prompt=? WHERE id=?",
                params![prompt, key],
            )?;
        } else {
            tx.execute("DELETE FROM steering WHERE id=?", [key])?;
        }
        tx.commit()?;
        Ok(())
    })
    .await?;
    app.activity.send_replace(Uuid::new_v4());
    app.dispatch.notify_one();
    Ok(Json(json!({})))
}

pub async fn take_steer(app: &App, id: Uuid, run: Uuid) -> Result<Value> {
    let prompt = app.db(move |db|{
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id=id.to_string();
        let run=run.to_string();
        let Some(mut prompt):Option<Value> = rusqlite::OptionalExtension::optional(tx.query_row(
            "DELETE FROM steering WHERE rowid=(SELECT rowid FROM steering WHERE session=? AND prompt->>'mode'='steer' ORDER BY rowid LIMIT 1) RETURNING prompt",
            [&id],|r|r.get(0)))? else {return Ok(Value::Null)};
        let active:Value = tx.query_row("SELECT data FROM events JOIN runs ON runs.id=events.run
            WHERE run=? AND runs.session=? AND status='running' ORDER BY seq LIMIT 1",params![run,id],|r|r.get(0))?;
        prompt["model"]=active["model"].clone();
        prompt["level"]=active["level"].clone();
        tx.execute("INSERT INTO events(session,run,data) VALUES(?,?,?)",params![id,run,prompt])?;
        tx.commit()?;
        Ok(prompt)
    }).await?;
    if !prompt.is_null() {
        app.changes.send_replace(run);
        app.activity.send_replace(Uuid::new_v4());
    }
    Ok(prompt)
}

pub async fn steer(app: App) {
    loop {
        if let Err(e) = dispatch(&app).await {
            eprintln!("Steering: {e:?}");
        }
        app.dispatch.notified().await;
    }
}

async fn dispatch(app: &App) -> Result<()> {
    let queued = app
        .db(|db| {
            Ok(db
                .prepare(
                    "WITH waiting AS (SELECT DISTINCT session FROM steering)
        SELECT q.session,q.id,q.prompt FROM waiting w JOIN sessions s ON w.session=s.id
        JOIN sessions owner ON owner.id=s.root
        JOIN steering q ON q.rowid=(SELECT rowid FROM steering WHERE session=w.session
            ORDER BY coalesce(prompt->>'mode'='steer',0) DESC,rowid LIMIT 1)
        WHERE NOT coalesce(owner.data->>'archived',0)
        AND NOT EXISTS(SELECT 1 FROM runs WHERE session=w.session AND status='running')",
                )?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Value>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await?;
    for (session, id, prompt) in queued {
        if let Err(e) = launch(
            app,
            session.parse().map_err(Error::internal)?,
            id.parse().map_err(Error::internal)?,
            prompt,
        )
        .await
            && e.0 != StatusCode::CONFLICT
        {
            return Err(e);
        }
    }
    Ok(())
}

async fn launch(app: &App, id: Uuid, run: Uuid, prompt: Value) -> Result<()> {
    let container = shared_container(app, id).await?.lock_owned().await;
    let mut running = app.running.lock().await;
    if app.start(id, run, prompt.clone()).await? {
        let (stop, stopped) = oneshot::channel();
        running.insert((id, run), stop);
        let app = app.clone();
        tokio::spawn(async move {
            let result = execute(&app, id, run, prompt, stopped, container).await;
            let (status, error) = match result {
                Ok(true) => ("done", None),
                Ok(false) => ("cancelled", None),
                Err(e) => ("failed", Some(e.to_string())),
            };
            if let Err(e) = app.finish(run, status, error).await {
                eprintln!("Run {run}: {e:?}")
            }
            app.running.lock().await.remove(&(id, run));
        });
    }
    Ok(())
}

pub async fn cancel(State(app): State<App>, Path(key): Path<(Uuid, Uuid)>) -> Json<Value> {
    if let Some(stop) = app.running.lock().await.remove(&key) {
        let _ = stop.send(());
    }
    Json(json!({}))
}

async fn workspace(app: &App, id: Uuid) -> Result<(String, Value, Value, bool)> {
    app.db(move |db| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id = id.to_string();
        let session: Value =
            tx.query_row("SELECT data FROM sessions WHERE id=?", [&id], |r| r.get(0))?;
        let settings: Value =
            tx.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
        let settings = layers::resolve(settings, session["env"].as_str().unwrap_or_default());
        let draft = session.get("draft").is_some();
        let auto_name = session["autoName"] == true;
        if let Some((name, env)) = rusqlite::OptionalExtension::optional(tx.query_row(
            "SELECT name,environment FROM workspaces WHERE session=?",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))? {
            let mut env: Value = env;
            if env["id"] == "host" {
                environment::validate_host(&session)?;
            } else {
                env["draft"] = json!(draft);
                environment::inherit_repositories(&mut env, &session);
            }
            return Ok((name, env, settings, auto_name));
        }
        let env = environment::pin(&session, &settings)?;
        let name = format!("sparca-{}", Uuid::new_v4());
        tx.execute(
            "INSERT INTO workspaces(name,session,environment,needs_stop) VALUES(?,?,?,?)",
            params![name, id, env, env["id"] != "host"],
        )?;
        tx.commit()?;
        Ok((name, env, settings, auto_name))
    })
    .await
}

pub fn git_config(identity: &Value) -> Result<Vec<(String, String)>> {
    let field = |key: &str| {
        identity[key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['<', '>']) && !s.contains(char::is_control))
    };
    let name = field("name").ok_or_else(|| Error::invalid("Git user name is required"))?;
    let email = field("email")
        .filter(|s| {
            !s.contains(char::is_whitespace)
                && s.split_once('@').is_some_and(|(local, domain)| {
                    !local.is_empty() && !domain.is_empty() && !domain.contains('@')
                })
        })
        .ok_or_else(|| Error::invalid("A valid Git email is required"))?;
    Ok(vec![
        ("user.name".into(), name.into()),
        ("user.email".into(), email.into()),
    ])
}

pub fn git_variables(entries: Vec<(String, String)>) -> Vec<Value> {
    let mut variables = vec![json!({"key":"GIT_CONFIG_COUNT","value":entries.len().to_string()})];
    for (i, (key, value)) in entries.into_iter().enumerate() {
        variables.push(json!({"key":format!("GIT_CONFIG_KEY_{i}"),"value":key}));
        variables.push(json!({"key":format!("GIT_CONFIG_VALUE_{i}"),"value":value}));
    }
    variables
}

async fn resume_container(
    app: &App,
    engine: &Engine,
    name: &str,
    ready: &std::path::Path,
) -> anyhow::Result<bool> {
    if engine.exists("container", name).await? {
        return Ok(true);
    }
    let retained = engine.exists("volume", name).await?;
    if !retained {
        forget_workspace(app, name).await?;
    }
    if ready.try_exists()? {
        let home = app.home.join(name);
        tokio::fs::write(home.join("rebuilt"), "").await?;
        if !retained {
            tokio::fs::remove_file(ready).await?;
        }
        if home.join("agents").try_exists()? {
            let mut dirs = tokio::fs::read_dir(home.join("agents")).await?;
            while let Some(dir) = dirs.next_entry().await? {
                tokio::fs::write(dir.path().join("rebuilt"), "").await?;
            }
        }
    }
    Ok(false)
}

async fn execute(
    app: &App,
    id: Uuid,
    run: Uuid,
    mut prompt: Value,
    mut stopped: oneshot::Receiver<()>,
    mut container: OwnedMutexGuard<Container>,
) -> anyhow::Result<bool> {
    let root = container.root;
    let (name, mut env, settings, auto_name) = workspace(app, root)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let git = if env["id"] == "host" {
        vec![]
    } else {
        git_config(&settings["gitIdentity"]).map_err(|e| anyhow::anyhow!(e.1))?
    };
    let home = app.home.join(&name);
    let agent_dir = if root == id {
        home.clone()
    } else {
        home.join("agents").join(id.to_string())
    };
    tokio::fs::create_dir_all(&agent_dir).await?;
    let (credentials, mcp) = app
        .db({
            let env = env.clone();
            let settings = settings.clone();
            move |db| Ok((secrets::resolve(db, &env)?, secrets::mcp(db, &settings)?))
        })
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let redact = credentials.clone();
    let (headers, variables): (Vec<_>, Vec<_>) =
        credentials.into_iter().partition(|c| c["kind"] == "header");
    let shared = OwnedMutexGuard::mutex(&container).clone();
    if container.users == 0 && env["replaceBootstrap"] == true {
        container.stop(app).await?;
    }
    if container.lock.is_none() {
        if env["id"] != "host" {
            container.engine = Some(Engine::connect(app, &env).await?);
        }
        let lock = std::fs::File::open(&home)?;
        let lock = tokio::task::spawn_blocking(move || {
            lock.lock()?;
            Ok::<_, std::io::Error>(lock)
        })
        .await??;
        if container.engine.is_some() {
            mark(app, &name, true).await?;
        }
        container.lock = Some(lock);
    }
    container.idle.take();
    container.users += 1;
    let mut guard = Some(container);
    let mut turn = None;
    let task = async {
        let live = &mut **guard.as_mut().unwrap();
        let mut agent_variables = variables.clone();
        if let Some(engine) = &live.engine {
            let ready = home.join(if env["draft"] == true {
                "draft-ready"
            } else {
                "ready"
            });
            let starting = live.network.is_none();
            if starting {
                if env["replaceBootstrap"] == true {
                    network::stop(engine, &name, &env, true).await?;
                    let key = name.clone();
                    app.db(move|db|{
                    db.execute("UPDATE workspaces SET environment=json_remove(environment,'$.replaceBootstrap') WHERE name=?",[key])?;
                    Ok(())
                }).await.map_err(|e|anyhow::anyhow!(e.1))?;
                }
                let network = network::Network::start(engine, &name, &env, &headers).await?;
                if !resume_container(app, engine, &name, &ready).await? {
                    if env.get("cacheRoot").is_none() {
                        env["cacheRoot"] = if env["runner"] == "local" {
                            settings["cacheRoot"].clone()
                        } else {
                            settings["services"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find(|s| s["device"] == env["device"])
                                .map(|s| s["cacheRoot"].clone())
                                .unwrap_or_default()
                        };
                        let key = name.clone();
                        let pinned = env.clone();
                        app.db(move |db| {
                            db.execute(
                                "UPDATE workspaces SET environment=? WHERE name=?",
                                params![pinned, key],
                            )?;
                            Ok(())
                        })
                        .await
                        .map_err(|e| anyhow::anyhow!(e.1))?;
                    }
                    let rt = environment::Runtime {
                        app,
                        engine,
                        network: &network,
                        variables: &variables,
                        git: &git,
                        redact: &redact,
                    };
                    if env["draft"] != true {
                        app.append(
                            run,
                            json!({"type":"tool","name":"setup","id":"setup","title":"Setup"}),
                        )
                        .await
                        .map_err(|e| anyhow::anyhow!(e.1))?;
                    }
                    let result = rt.create(&name, &env).await;
                    if env["draft"] != true {
                        phase_result(app, run, "setup", result).await?;
                    } else {
                        result?;
                    }
                } else {
                    engine.run(&["stop", &name]).await?;
                }
                engine.run(&["start", &name]).await?;
                network.install(engine, &name).await?;
                live.git = Some(git_read::Relay::start(app, engine, &name, &env).await?);
                live.network = Some(network);
            }
            agent_variables.extend(live.git.as_ref().unwrap().variables(&git, &env, &settings));
            if starting {
                live.repositories = repositories::attach(
                    app,
                    root,
                    run,
                    engine,
                    &name,
                    &env["repositories"],
                    &ready,
                )
                .await?;
                if !ready.try_exists()? {
                    if env["draft"] != true
                        && let Some(script) = env["afterCheckout"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                    {
                        let rt = environment::Runtime {
                            app,
                            engine,
                            network: live.network.as_ref().unwrap(),
                            variables: &agent_variables,
                            git: &git,
                            redact: &redact,
                        };
                        app.append(run,json!({"type":"tool","id":"after","name":"after_checkout","title":"After checkout"})).await.map_err(|e|anyhow::anyhow!(e.1))?;
                        phase_result(
                            app,
                            run,
                            "after",
                            rt.script(&name, script, false, &env).await,
                        )
                        .await?;
                    }
                    tokio::fs::write(&ready, "").await?;
                }
            }
            prompt["container"] = json!(name);
        } else {
            let cwd = home.join("workspace");
            tokio::fs::create_dir_all(&cwd).await?;
            prompt["hostWorkspace"] = json!(cwd);
        }
        prompt["variables"] = Value::Array(agent_variables);
        prompt["redact"] = Value::Array(
            redact
                .iter()
                .map(|c| c["value"].clone())
                .chain(mcp.iter().filter_map(|s| s.get("token").cloned()))
                .collect(),
        );
        prompt["mcp"] = json!(mcp);
        prompt["gitRead"] = json!(if git_read::all(&env, &settings) {
            "all repositories readable by connected accounts"
        } else {
            "public and attached repositories"
        });
        prompt["forges"] = json!(
            settings["services"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["kind"] == "forge" && s["login"].is_string())
                .map(|s| json!({"id":s["id"],"endpoint":s["endpoint"]}))
                .collect::<Vec<_>>()
        );
        prompt["autoName"] = json!(auto_name && root == id && prompt["steering"] != true);
        prompt["home"] = json!(agent_dir);
        prompt["agentId"] = json!(id);
        prompt["transfer"] = json!(files::directory(app, id));
        prompt["instructions"] = settings["instructions"].clone();
        prompt["skills"] = Value::Array(
            settings["services"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["kind"] == "skill")
                .map(|s| json!({"name":s["name"],"content":s["endpoint"]}))
                .collect(),
        );
        prompt["services"] = providers::configs(&settings);
        prompt["repositories"] = json!(live.repositories);
        prompt["rebuilt"] = json!(agent_dir.join("rebuilt").try_exists()?);
        if env["draft"] == true {
            prompt["trial"] = json!(true);
            prompt["skills"].as_array_mut().unwrap().push(
                json!({"name":"environment-authoring","content":include_str!("authoring.txt")}),
            );
        }
        let mut tested = None;
        if live.worker.as_ref().is_none_or(|worker| !worker.alive()) {
            let mut cmd = harness();
            if let Some(engine) = &live.engine {
                engine.configure(&mut cmd);
            }
            live.worker = Some(harness::Harness::start(cmd)?);
        }
        let active = turn.insert(live.worker.as_ref().unwrap().prompt(run, prompt)?);
        if env["draft"] != true {
            guard.take();
        }
        while let Some(event) = active.next().await? {
            if event["type"] == "environment" && env["draft"] == true {
                let live = guard.as_ref().unwrap();
                let rt = environment::Runtime {
                    app,
                    engine: live.engine.as_ref().unwrap(),
                    network: live.network.as_ref().unwrap(),
                    variables: &variables,
                    git: &git,
                    redact: &redact,
                };
                let action = event["action"].as_str().unwrap_or_default();
                let response = match rt
                    .call(&name, &env, &mut tested, action, &event["args"])
                    .await
                {
                    Ok(data) => json!({"id":event["id"],"data":data}),
                    Err(err) => json!({"id":event["id"],"error":format!("{err:#}")}),
                };
                active.respond(response)?;
                continue;
            }
            if event["type"] == "steer" {
                let data = take_steer(app, id, run)
                    .await
                    .map_err(|e| anyhow::anyhow!(e.1))?;
                active.respond(json!({"id":event["id"],"data":data}))?;
                continue;
            }
            if matches!(event["type"].as_str(), Some("forge" | "agent" | "prompt")) {
                let action = event["action"].as_str().unwrap_or_default();
                let args = event["args"].clone();
                let result = if event["type"] == "agent" {
                    agents::call(app, id, run, action, args).await
                } else if event["type"] == "prompt" {
                    prompts::call(app, id, run, action, args).await
                } else {
                    review::call(app, id, run, action, args).await
                };
                let response = match result {
                    Ok(data) => json!({"id":event["id"],"data":data}),
                    Err(e) => json!({"id":event["id"],"error":e.1}),
                };
                active.respond(response)?;
                continue;
            }
            app.append(run, event)
                .await
                .map_err(|e| anyhow::anyhow!(e.1))?;
        }
        Ok(true)
    };
    let result = tokio::select! {biased; _=&mut stopped=>Ok(false),result=task=>result};
    if let Some(mut active) = turn
        && !matches!(result, Ok(true))
    {
        active.cancel().await;
    }
    let mut live = match guard {
        Some(live) => live,
        None => shared.clone().lock_owned().await,
    };
    if live.engine.is_some() {
        live.workspace = Some((name, env));
    }
    live.users -= 1;
    if live.users == 0 {
        if live.retire || live.worker.is_none() || *app.idle_minutes.borrow() == 0 {
            live.stop(app).await?;
        } else {
            live.schedule_stop(app.clone(), shared);
        }
    }
    result
}

async fn phase_result(
    app: &App,
    run: Uuid,
    id: &str,
    result: anyhow::Result<String>,
) -> anyhow::Result<()> {
    let text = match &result {
        Ok(text) => text.clone(),
        Err(err) => err.to_string(),
    };
    app.append(
        run,
        json!({"type":"result","id":id,"text":text,"error":result.is_err()}),
    )
    .await
    .map_err(|e| anyhow::anyhow!(e.1))?;
    result.map(|_| ())
}

async fn stopped_cache(app: &App, engine: &Engine, env: &Value, name: &str) -> anyhow::Result<()> {
    if env["draft"] == true {
        discard(app, engine, env, name).await?;
    } else if env.get("cacheRoot").is_some() && app.home.join(name).join("ready").try_exists()? {
        cache::Store::open(app, engine, env)
            .await?
            .run(engine, "publish", name, "")
            .await?;
    }
    Ok(())
}

async fn mark(app: &App, name: &str, needs_stop: bool) -> anyhow::Result<()> {
    let name = name.to_owned();
    app.db(move |db| {
        db.execute(
            "UPDATE workspaces SET needs_stop=? WHERE name=?",
            params![needs_stop, name],
        )?;
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!(e.1))
}

async fn forget_workspace(app: &App, name: &str) -> anyhow::Result<()> {
    let name = name.to_owned();
    app.db(move |db| {
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM checkouts WHERE session=(SELECT session FROM workspaces WHERE name=?)",
            [&name],
        )?;
        tx.execute("UPDATE workspaces SET idle_since=NULL WHERE name=?", [name])?;
        tx.commit()?;
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!(e.1))
}

async fn resources(app: &App, deleted: bool) -> anyhow::Result<Vec<(String, Value)>> {
    app.db(move |db| {
        let sql = if deleted {
            "SELECT name,environment FROM workspaces WHERE session IS NULL"
        } else {
            "SELECT name,environment FROM workspaces WHERE session IS NOT NULL AND needs_stop
             UNION SELECT name,environment FROM expired_workspaces WHERE environment->>'id' IS NOT 'host'"
        };
        Ok(db
            .prepare(sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    })
    .await
    .map_err(|e| anyhow::anyhow!(e.1))
}

pub async fn cleanup(app: &App) -> anyhow::Result<()> {
    let _guard = app.cleanup.lock().await;
    for (name, env) in resources(app, true).await? {
        let result = async {
            if env["id"] == "host" {
                return Ok(());
            }
            let engine = Engine::connect(app, &env).await?;
            network::stop(&engine, &name, &env, true).await?;
            discard(app, &engine, &env, &name).await
        }
        .await;
        if let Err(e) = result {
            eprintln!("Pending cleanup {name}: {e}");
            continue;
        }
        let dir = app.home.join(&name);
        if dir.exists() {
            tokio::fs::remove_dir_all(dir).await?
        }
        app.db(move |db| {
            db.execute("DELETE FROM workspaces WHERE name=?", [name])?;
            devices::prune(db)?;
            secrets::prune(db)
        })
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    }
    environment::collect(app).await
}

async fn discard(app: &App, engine: &Engine, env: &Value, name: &str) -> anyhow::Result<()> {
    if env.get("cacheRoot").is_some() {
        let store = cache::Store::open(app, engine, env).await?;
        let target = if env["draft"] == true {
            format!("{name}-trial")
        } else {
            name.to_owned()
        };
        store.run(engine, "discard", &target, "").await?;
    }
    Ok(())
}

async fn recover_container(app: &App, name: &str, env: &Value) -> anyhow::Result<()> {
    let key = name.to_owned();
    let expired = app
        .db(move |db| {
            Ok(db
                .prepare("SELECT 1 FROM expired_workspaces WHERE name=?")?
                .exists([key])?)
        })
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let engine = Engine::connect(app, env).await?;
    network::stop(&engine, name, env, expired).await?;
    if expired {
        discard(app, &engine, env, name).await?;
        forget_workspace(app, name).await?;
    } else {
        stopped_cache(app, &engine, env, name).await?;
    }
    mark(app, name, false).await
}

async fn reconcile(app: &App) -> anyhow::Result<()> {
    for (name, env) in resources(app, false).await? {
        let home = app.home.join(&name);
        if !home.exists() {
            continue;
        }
        let lock = std::fs::File::open(&home)?;
        match lock.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => continue,
            Err(e) => return Err(e.into()),
        }
        if let Err(e) = recover_container(app, &name, &env).await {
            eprintln!("Pending recovery {name}: {e}")
        }
    }
    cleanup(app).await
}

pub async fn recover(app: App) {
    loop {
        if let Err(e) = reconcile(&app).await {
            eprintln!("Workspace recovery: {e}")
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reopening_legacy_workspaces_uses_session_repositories_when_pinned_list_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path()).unwrap();
        let id = Uuid::new_v4();
        let repos = json!([{"url":"https://example.org/org/repo","branch":"release"}]);
        let db = app.connect().unwrap();
        db.execute(
            "INSERT INTO sessions(id,data) VALUES(?,?)",
            params![id.to_string(), json!({"repositories":repos})],
        )
        .unwrap();
        db.execute(
            "INSERT INTO workspaces(name,session,environment) VALUES('test',?,?)",
            params![id.to_string(), json!({"repositories":[]})],
        )
        .unwrap();
        let (_, env, _, _) = workspace(&app, id).await.unwrap();
        assert_eq!(env["repositories"], repos);
    }

    #[tokio::test]
    #[ignore = "requires Podman"]
    async fn interrupted_setup_preserves_workspace_on_restart() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::open(dir.path())?;
        let name = format!("sparca-{}", Uuid::new_v4());
        let home = app.home.join(&name);
        std::fs::create_dir(&home)?;
        let env = json!({"runner":"local"});
        let engine = Engine::connect(&app, &env).await?;
        engine
            .run(&[
                "run",
                "--network=none",
                "--name",
                &name,
                "-v",
                "/workspace",
                "docker.io/library/alpine:3.20",
                "sh",
                "-c",
                "echo local > /workspace/change",
            ])
            .await?;
        let db = app.connect()?;
        db.execute_batch(
            "INSERT INTO sessions(id,data) VALUES('s','{}');
            INSERT INTO runs VALUES('r','s','running');
            PRAGMA user_version=15;",
        )?;
        db.execute(
            "INSERT INTO workspaces(name,session,environment,idle_since)
             VALUES(?,'s',?,unixepoch()-8*86400)",
            params![name, env],
        )?;
        drop(db);
        drop(app);
        let app = App::open(dir.path())?;
        let result = async {
            reconcile(&app).await?;
            let db = app.connect()?;
            anyhow::ensure!(
                db.prepare("SELECT 1 FROM runs WHERE status='interrupted'")?
                    .exists([])?
            );
            anyhow::ensure!(
                db.prepare("SELECT 1 FROM workspaces WHERE NOT needs_stop")?
                    .exists([])?
            );
            anyhow::ensure!(resume_container(&app, &engine, &name, &home.join("ready")).await?);
            assert_eq!(
                engine
                    .run(&[
                        "run",
                        "--rm",
                        "--network=none",
                        "--volumes-from",
                        &name,
                        "docker.io/library/alpine:3.20",
                        "cat",
                        "/workspace/change"
                    ])
                    .await?,
                "local"
            );
            Ok(())
        }
        .await;
        network::stop(&engine, &name, &env, true).await?;
        result
    }

    #[tokio::test]
    #[ignore = "requires Podman"]
    async fn rebuilding_container_preserves_workspace_until_expiry() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::open(dir.path())?;
        let name = format!("sparca-{}", Uuid::new_v4());
        let home = app.home.join(&name);
        std::fs::create_dir(&home)?;
        let ready = home.join("ready");
        std::fs::write(&ready, "")?;
        let env = json!({"runner":"local"});
        let engine = Engine::connect(&app, &env).await?;
        let db = app.connect()?;
        db.execute("INSERT INTO sessions(id,data) VALUES('s','{}')", [])?;
        db.execute(
            "INSERT INTO workspaces(name,session,environment) VALUES(?,'s',?)",
            params![name, env],
        )?;
        db.execute(
            "INSERT INTO checkouts VALUES('s','url','main','/workspace/repo','sha')",
            [],
        )?;
        let mount = environment::workspace_mount(&name);
        let run = async |script: &str| {
            engine
                .run(&[
                    "run",
                    "--network=none",
                    "--name",
                    &name,
                    "-v",
                    &mount,
                    "docker.io/library/alpine:3.20",
                    "sh",
                    "-ec",
                    script,
                ])
                .await
        };
        let result = async {
            run("mkdir /workspace/repo; echo local > /workspace/repo/change").await?;
            engine.run(&["rm", "-fv", &name]).await?;
            anyhow::ensure!(!resume_container(&app, &engine, &name, &ready).await?);
            anyhow::ensure!(ready.exists() && home.join("rebuilt").exists());
            anyhow::ensure!(db.prepare("SELECT 1 FROM checkouts")?.exists([])?);
            anyhow::ensure!(run("cat /workspace/repo/change").await? == "local");
            db.execute("UPDATE workspaces SET idle_since=unixepoch()-8*86400", [])?;
            db.execute(
                "UPDATE settings SET data=?",
                [json!({"containerTtlDays":0})],
            )?;
            reconcile(&App::open(dir.path())?).await?;
            anyhow::ensure!(engine.exists("container", &name).await?);
            db.execute("UPDATE settings SET data='{}'", [])?;
            reconcile(&App::open(dir.path())?).await?;
            anyhow::ensure!(!engine.exists("container", &name).await?);
            anyhow::ensure!(!engine.exists("volume", &name).await?);
            anyhow::ensure!(!db.prepare("SELECT 1 FROM checkouts")?.exists([])?);
            anyhow::ensure!(!resume_container(&app, &engine, &name, &ready).await?);
            anyhow::ensure!(!ready.exists());
            Ok(())
        }
        .await;
        network::stop(&engine, &name, &env, true).await?;
        result
    }

    #[tokio::test]
    async fn resuming_cancels_idle_shutdown_and_retirement_waits_for_all_agents() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path()).unwrap();
        let root = Uuid::new_v4();
        let shared = Arc::new(Mutex::new(Container {
            root,
            ..Default::default()
        }));
        app.containers
            .lock()
            .await
            .insert(root, Arc::downgrade(&shared));
        let timer = {
            let mut live = shared.lock().await;
            let timer = live.schedule_stop(app.clone(), shared.clone());
            live.idle.take();
            live.users = 2;
            timer
        };
        timer.await.unwrap();
        retire(&app, root).await.unwrap();
        let mut live = shared.lock().await;
        assert!(live.retire);
        assert_eq!(live.users, 2);
        live.users = 0;
        let timer = live.schedule_stop(app.clone(), shared.clone());
        drop(live);
        app.idle_minutes.send_replace(0);
        timer.await.unwrap();
        assert!(!shared.lock().await.retire);
    }
}
