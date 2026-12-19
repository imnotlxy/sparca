use super::*;
use devices::Engine;
use serde::Deserialize;
use std::{collections::HashMap, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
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
    repositories: Vec<String>,
    mounted: bool,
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

#[derive(Deserialize)]
pub struct Prompt {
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
    let prompt = json!({"type":"user","text":input.text,"model":input.model,"level":input.level,"files":input.files});
    launch(&app, id, run, prompt).await?;
    Ok(Json(json!({"run":run})))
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
    let queued=app.db(|db|{
        Ok(db.prepare("SELECT q.session,q.id,q.prompt FROM steering q JOIN sessions s ON q.session=s.id JOIN sessions owner ON owner.id=s.root
        WHERE NOT coalesce(owner.data->>'archived',0) AND NOT EXISTS(SELECT 1 FROM runs WHERE session=s.id AND status='running')
        AND q.rowid=(SELECT min(rowid) FROM steering WHERE session=s.id)")?
        .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Value>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?)
    }).await?;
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
        let draft = session.get("draft").is_some();
        let auto_name = session["autoName"] == true;
        if let Some((name, env)) = rusqlite::OptionalExtension::optional(tx.query_row(
            "SELECT name,environment FROM workspaces WHERE session=?",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))? {
            let mut env: Value = env;
            env["draft"] = json!(draft);
            return Ok((name, env, settings, auto_name));
        }
        let env = environment::pin(&session, &settings)?;
        let name = format!("sparca-{}", Uuid::new_v4());
        tx.execute(
            "INSERT INTO workspaces(name,session,environment) VALUES(?,?,?)",
            params![name, id, env],
        )?;
        tx.commit()?;
        Ok((name, env, settings, auto_name))
    })
    .await
}

pub fn git_config(identity: &Value) -> Result<[Value; 5]> {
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
    Ok([
        json!({"key":"GIT_CONFIG_COUNT","value":"2"}),
        json!({"key":"GIT_CONFIG_KEY_0","value":"user.name"}),
        json!({"key":"GIT_CONFIG_VALUE_0","value":name}),
        json!({"key":"GIT_CONFIG_KEY_1","value":"user.email"}),
        json!({"key":"GIT_CONFIG_VALUE_1","value":email}),
    ])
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
    let git = git_config(&settings["gitIdentity"]).map_err(|e| anyhow::anyhow!(e.1))?;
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
    let (headers, mut variables): (Vec<_>, Vec<_>) =
        credentials.into_iter().partition(|c| c["kind"] == "header");
    variables.extend(git);
    let shared = OwnedMutexGuard::mutex(&container).clone();
    if container.users == 0 {
        container.engine = Some(Engine::connect(app, &env).await?);
        let lock = std::fs::File::open(&home)?;
        let lock = tokio::task::spawn_blocking(move || {
            lock.lock()?;
            Ok::<_, std::io::Error>(lock)
        })
        .await??;
        mark(app, &name, true).await?;
        container.lock = Some(lock);
    }
    container.users += 1;
    let mut guard = Some(container);
    let task = async {
        let live = &mut **guard.as_mut().unwrap();
        let engine = live.engine.as_ref().unwrap();
        let ready = home.join(if env["draft"] == true {
            "draft-ready"
        } else {
            "ready"
        });
        if live.users == 1 {
            if env["replaceBootstrap"] == true {
                network::stop(engine, &name, &env, true).await?;
                let key = name.clone();
                app.db(move|db|{
                    db.execute("UPDATE workspaces SET environment=json_remove(environment,'$.replaceBootstrap') WHERE name=?",[key])?;
                    Ok(())
                }).await.map_err(|e|anyhow::anyhow!(e.1))?;
            }
            let network = network::Network::start(engine, &name, &env, &headers).await?;
            let exists = engine
                .command()
                .args(["container", "exists", &name])
                .status()
                .await?;
            anyhow::ensure!(
                exists.success() || exists.code() == Some(1),
                "Cannot reach Podman"
            );
            if !exists.success() || !ready.try_exists()? {
                if exists.success() {
                    engine.run(&["rm", "-fv", &name]).await?;
                }
                if ready.try_exists()? {
                    tokio::fs::rename(&ready, home.join("rebuilt")).await?;
                    if home.join("agents").try_exists()? {
                        let mut dirs = tokio::fs::read_dir(home.join("agents")).await?;
                        while let Some(dir) = dirs.next_entry().await? {
                            tokio::fs::write(dir.path().join("rebuilt"), "").await?;
                        }
                    }
                }
                forget_container(app, &name).await?;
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
            live.network = Some(network);
            live.repositories = repositories::attach(app, root, run, engine, &name).await?;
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
                        variables: &variables,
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
        } else {
            prompt["mounted"] = json!(live.mounted);
        }
        let network = live.network.as_ref().unwrap();
        prompt["variables"] = json!(variables);
        prompt["redact"] = Value::Array(
            redact
                .iter()
                .map(|c| c["value"].clone())
                .chain(mcp.iter().filter_map(|s| s.get("token").cloned()))
                .collect(),
        );
        prompt["mcp"] = json!(mcp);
        prompt["forges"] = json!(
            settings["services"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["kind"] == "forge" && s["login"].is_string())
                .map(|s| json!({"id":s["id"],"endpoint":s["endpoint"]}))
                .collect::<Vec<_>>()
        );
        prompt["networkEnv"] = json!(
            network
                .args
                .iter()
                .filter(|arg| arg.to_ascii_lowercase().contains("_proxy="))
                .collect::<Vec<_>>()
        );
        prompt["ca"] = json!(network.certificate);
        prompt["autoName"] = json!(auto_name && root == id && prompt["steering"] != true);
        prompt["home"] = json!(agent_dir);
        prompt["agentId"] = json!(id);
        prompt["runId"] = json!(run);
        prompt["transfer"] = json!(files::directory(app, id));
        prompt["container"] = json!(name);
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
        let mut cmd = harness();
        engine.configure(&mut cmd);
        if live.users > 1 {
            guard.take();
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut input = child.stdin.take().unwrap();
        input.write_all(format!("{prompt}\n").as_bytes()).await?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        while let Some(line) = lines.next_line().await? {
            let event: Value = serde_json::from_str(&line)?;
            if event["type"] == "prepared" {
                if env["draft"] != true
                    && let Some(mut live) = guard.take()
                {
                    live.mounted = event["mounted"] == true;
                }
                continue;
            }
            if event["type"] == "environment" && env["draft"] == true {
                let live = guard.as_ref().unwrap();
                let rt = environment::Runtime {
                    app,
                    engine: live.engine.as_ref().unwrap(),
                    network: live.network.as_ref().unwrap(),
                    variables: &variables,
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
                input.write_all(format!("{response}\n").as_bytes()).await?;
                continue;
            }
            if event["type"] == "forge" || event["type"] == "agent" {
                let action = event["action"].as_str().unwrap_or_default();
                let args = event["args"].clone();
                let result = if event["type"] == "agent" {
                    agents::call(app, id, run, action, args).await
                } else {
                    review::call(app, id, run, action, args).await
                };
                let response = match result {
                    Ok(data) => json!({"id":event["id"],"data":data}),
                    Err(e) => json!({"id":event["id"],"error":e.1}),
                };
                input.write_all(format!("{response}\n").as_bytes()).await?;
                continue;
            }
            if event["type"] == "error" {
                anyhow::bail!("{}", event["text"].as_str().unwrap_or("Pi error"))
            }
            app.append(run, event)
                .await
                .map_err(|e| anyhow::anyhow!(e.1))?;
        }
        anyhow::ensure!(child.wait().await?.success(), "Pi exited unexpectedly");
        Ok(true)
    };
    let result = tokio::select! {biased; _=&mut stopped=>Ok(false),result=task=>result};
    let mut live = match guard {
        Some(live) => live,
        None => shared.lock_owned().await,
    };
    live.users -= 1;
    if live.users == 0 {
        let finished = std::mem::replace(
            &mut *live,
            Container {
                root,
                ..Default::default()
            },
        );
        let engine = finished.engine.as_ref().unwrap();
        network::stop(engine, &name, &env, false).await?;
        stopped_cache(app, engine, &env, &name).await?;
        mark(app, &name, false).await?;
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

async fn forget_container(app: &App, name: &str) -> anyhow::Result<()> {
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
             UNION SELECT name,environment FROM expired_workspaces"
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
        forget_container(app, name).await?;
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
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    }
}
