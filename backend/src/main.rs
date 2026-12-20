mod agents;
mod cache;
mod clients;
mod db;
mod devices;
mod environment;
mod events;
mod files;
mod forge;
mod git_read;
mod harness;
mod network;
mod providers;
mod repositories;
mod review;
mod runs;
mod secrets;
#[cfg(test)]
mod tests;
mod usage;

use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{env, path::PathBuf, sync::Arc};
use tower_http::services::ServeDir;
use uuid::Uuid;

#[derive(Debug)]
struct Error(StatusCode, String);
type Result<T> = std::result::Result<T, Error>;

impl Error {
    fn invalid(message: &str) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "Not found".into())
    }
    fn conflict() -> Self {
        Self(
            StatusCode::CONFLICT,
            "Workspace changed. Reload and retry.".into(),
        )
    }
    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("{error}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        match e {
            rusqlite::Error::QueryReturnedNoRows => Self::missing(),
            _ => Self::internal(e),
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}

#[derive(Clone)]
struct App {
    home: Arc<PathBuf>,
    revocations: tokio::sync::watch::Sender<()>,
    changes: tokio::sync::watch::Sender<Uuid>,
    activity: tokio::sync::watch::Sender<Uuid>,
    running: runs::Running,
    containers: runs::Containers,
    idle_minutes: tokio::sync::watch::Sender<u64>,
    dispatch: Arc<tokio::sync::Notify>,
    cleanup: Arc<tokio::sync::Mutex<()>>,
    builds: environment::Builds,
    namespace: Arc<str>,
}

fn router(app: App) -> Router {
    let api = Router::new()
        .route("/auth", get(providers::auth))
        .route("/clients", get(clients::list))
        .route("/clients/code", axum::routing::post(clients::issue))
        .route(
            "/clients/{id}",
            put(clients::rename).delete(clients::remove),
        )
        .route("/logout", axum::routing::post(clients::logout))
        .route("/workspace", get(workspace))
        .route("/agents", get(agents::list))
        .route("/settings", put(settings))
        .route(
            "/environments/{id}/cache",
            axum::routing::delete(cache::clear),
        )
        .route("/sessions/{id}", put(save_session).delete(delete_session))
        .route("/sessions/{id}/events", get(events::list))
        .route("/sessions/{id}/review", get(review::list))
        .route("/sessions/{id}/review/{request}", put(review::decide))
        .route("/sessions/{id}/git", get(repositories::inspect))
        .route("/sessions/{id}/environment/{seq}", put(promote))
        .route(
            "/sessions/{id}/files/{file}",
            get(files::download).put(files::upload),
        )
        .route("/models", get(providers::catalog))
        .route("/devices", put(devices::verify))
        .route("/secrets", put(secrets::create))
        .route(
            "/forges/{id}",
            get(forge::list).put(forge::connect).delete(forge::revoke),
        )
        .route("/insights", get(usage::insights))
        .route("/sessions/{id}/usage", get(usage::metrics))
        .route(
            "/sessions/{id}/runs/{run}",
            put(runs::start).delete(runs::cancel),
        )
        .layer(axum::extract::DefaultBodyLimit::disable())
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            clients::authorize,
        ))
        .route("/pair", axum::routing::post(clients::pair))
        .with_state(app);
    Router::new()
        .nest("/api", api)
        .fallback_service(ServeDir::new("frontend/dist"))
}

async fn workspace(State(app): State<App>) -> Result<Json<Value>> {
    app.db(|db| {
        let since: i64 = db.query_row("SELECT coalesce(max(seq),0) FROM events",[],|r|r.get(0))?;
        let sessions = db
            .prepare("SELECT CASE WHEN w.session IS NULL THEN s.data ELSE json_set(s.data,'$.pinned',json(w.environment)) END
                FROM sessions s LEFT JOIN workspaces w ON w.session=s.id WHERE s.parent IS NULL ORDER BY s.rowid DESC")?
            .query_map([], |row| row.get::<_, Value>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let settings: Value =
            db.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
        let mut sessions = sessions;
        sessions.extend(agents::children(db)?);
        Ok(Json(json!({"sessions":sessions,"settings":settings,"since":since,"lastModel":agents::last_model(db)?})))
    })
    .await
}

async fn promote(
    State(app): State<App>,
    Path((id, seq)): Path<(Uuid, i64)>,
    Json(input): Json<Value>,
) -> Result<Json<Value>> {
    let name = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::invalid("Missing environment name"))?
        .to_owned();
    let _cleanup = app.cleanup.lock().await;
    let (mut approved, source, trial, settings) = app
        .db(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let id = id.to_string();
            let mut session: Value =
                tx.query_row("SELECT data FROM sessions WHERE id=?", [&id], |r| r.get(0))?;
            let mut settings: Value =
                tx.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
            if revision(&session)? != revision(&input)?
                || revision(&settings)? != revision(&input["settings"])?
                || tx
                    .prepare("SELECT 1 FROM active_workspaces WHERE root=?")?
                    .exists([&id])?
            {
                return Err(Error::conflict());
            }
            let mut env = session
                .as_object_mut()
                .unwrap()
                .remove("draft")
                .ok_or_else(Error::conflict)?;
            let proposal: Value = tx.query_row(
                "SELECT data->'proposal' FROM events WHERE session=? AND seq=?
             AND data->>'type'='result' AND data->>'code'=0 AND data->>'proposal' IS NOT NULL",
                params![id, seq],
                |r| r.get(0),
            )?;
            if proposal.is_object() {
                env = proposal;
            } else {
                env["script"] = proposal;
            }
            let source = env
                .as_object_mut()
                .unwrap()
                .remove("snapshot")
                .and_then(|s| s.as_str().map(str::to_owned));
            let trial: (String, Value) = tx.query_row(
                "SELECT name,environment FROM workspaces WHERE session=?",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            env["name"] = json!(name);
            environment::validate(&mut env)?;
            secrets::resolve(&tx, &env)?;
            if settings.get("envs").is_none() {
                settings["envs"] = json!([default_environment()]);
            }
            let list = settings["envs"]
                .as_array_mut()
                .ok_or_else(Error::conflict)?;
            if let Some(index) = list.iter().position(|e| e["id"] == env["id"]) {
                if input["overwrite"] == true {
                    list.remove(index);
                } else {
                    env["id"] = json!(Uuid::new_v4());
                }
            }
            list.insert(0, env.clone());
            session["env"] = env["id"].clone();
            session["repositories"] = json!([]);
            session["branches"] = json!({});
            settings["revision"] = json!(revision(&settings)? + 1);
            session["revision"] = json!(revision(&session)? + 1);
            tx.execute("UPDATE settings SET data=? WHERE id=1", [&settings])?;
            tx.execute(
                "UPDATE sessions SET data=? WHERE id=?",
                params![session, id],
            )?;
            let mut pinned = env.clone();
            environment::device(&mut pinned, &settings)?;
            pinned["replaceBootstrap"] = json!(true);
            tx.execute(
                "UPDATE workspaces SET environment=? WHERE session=?",
                params![pinned, id],
            )?;
            tx.commit()?;
            Ok((env, source, trial, settings))
        })
        .await?;
    runs::retire(&app, id).await?;
    environment::device(&mut approved, &settings)?;
    if approved["device"] == trial.1["device"] && approved["cacheRoot"] == trial.1["cacheRoot"] {
        let result = async {
            let engine = devices::Engine::connect(&app, &approved).await?;
            let store = cache::Store::open(&app, &engine, &approved).await?;
            let origin = source.unwrap_or_else(|| cache::key(&trial.1));
            environment::track(&app, &approved, "cache", cache::key(&approved), &trial.0).await?;
            store
                .run(&engine, "copy", &cache::key(&trial.1), &origin)
                .await
        }
        .await;
        if let Err(e) = result {
            eprintln!("Cannot seed environment cache: {e}");
        }
    }
    Ok(Json(json!({})))
}

fn default_environment() -> Value {
    json!({"id":"default","name":"Alpine","runner":"local","image":repositories::GIT_IMAGE,
        "network":"restricted","hosts":"","script":"","credentials":[]})
}

fn revision(data: &Value) -> Result<i64> {
    data.get("revision").map_or(Ok(0), |v| {
        v.as_i64()
            .filter(|v| *v > 0 && *v < i64::MAX)
            .ok_or_else(|| Error::invalid("Invalid revision"))
    })
}

async fn settings(State(app): State<App>, Json(mut data): Json<Value>) -> Result<Json<Value>> {
    if !data.is_object() {
        return Err(Error::invalid("Invalid settings"));
    }
    if let Some(identity) = data.get("gitIdentity") {
        runs::git_config(identity)?;
    }
    if let Some(days) = data.get("containerTtlDays")
        && !days.is_u64()
    {
        return Err(Error::invalid("Invalid container TTL"));
    }
    if let Some(minutes) = data.get("idleMinutes")
        && !minutes.is_u64()
    {
        return Err(Error::invalid("Expected nonnegative idle minutes"));
    }
    let mut skills = std::collections::HashSet::from(["environment-authoring"]);
    let mut ids = std::collections::HashSet::new();
    for env in data
        .get_mut("envs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if !ids.insert(env["id"].clone()) {
            return Err(Error::invalid("Duplicate environment"));
        }
        if env.get("image").is_some() {
            environment::validate(env)?;
        }
    }
    git_read::validate(&data)?;
    review::validate(&data)?;
    for skill in data["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["kind"] == "skill")
    {
        let name = skill["name"].as_str().unwrap_or_default();
        if name.is_empty()
            || name.len() > 255
            || name.contains(['/', '\\', '\0'])
            || matches!(name, "." | "..")
            || !skills.insert(name)
            || !skill["endpoint"].is_string()
        {
            return Err(Error::invalid(
                "Expected a unique skill directory name and SKILL.md",
            ));
        }
    }
    let rev = revision(&data)?;
    data["revision"] = json!(rev + 1);
    app.db(move |db| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for env in data["envs"].as_array().into_iter().flatten() {
            secrets::resolve(&tx, env)?;
        }
        secrets::mcp(&tx,&data)?;
        if tx.prepare("SELECT 1 FROM settings,json_each(settings.data,'$.envs') old
            JOIN sessions s ON s.data->>'env'=old.value->>'id'
            WHERE NOT EXISTS (SELECT 1 FROM json_each(?1,'$.envs') new WHERE new.value->>'id'=old.value->>'id')")?.exists([&data])?{
            return Err(Error::invalid("Environment is still in use"))
        }
        if tx.execute(
            "UPDATE settings SET data=?1 WHERE id=1 AND coalesce(data->>'revision',0)=?2",
            params![data, rev],
        )? == 0
        {
            return Err(Error::conflict());
        }
        devices::prune(&tx)?;
        secrets::prune(&tx)?;
        tx.commit()?;
        Ok(Json(data))
    })
    .await
    .inspect(|data| { app.idle_minutes.send_replace(data["idleMinutes"].as_u64().unwrap_or(30)); })
}

async fn save_session(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(mut data): Json<Value>,
) -> Result<Json<Value>> {
    if !data["name"].as_str().is_some_and(|s| !s.trim().is_empty())
        || !data["env"].is_string()
        || !data["repositories"].is_array()
        || data.get("messages").is_some()
    {
        return Err(Error::invalid("Invalid session metadata"));
    }
    if let Some(draft) = data.get_mut("draft") {
        environment::validate(draft)?;
    }
    if let Some(branches) = data.get("branches")
        && !branches
            .as_object()
            .is_some_and(|map| map.values().all(Value::is_string))
    {
        return Err(Error::invalid("Invalid branch overrides"));
    }
    for key in ["pinned", "parent", "root", "activity"] {
        data.as_object_mut().unwrap().remove(key);
    }
    let rev = revision(&data)?;
    data["revision"] = json!(rev + 1);
    data["id"] = json!(id);
    let saved = app
        .db(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let db = &tx;
            if rev == 0 {
                if data["repositories"] != json!([]) {
                    return Err(Error::invalid("Repositories belong to the environment"));
                }
            } else {
                let previous: Value = rusqlite::OptionalExtension::optional(db.query_row(
                    "SELECT data FROM sessions WHERE id=? AND data->>'revision'=?",
                    params![id.to_string(), rev],
                    |r| r.get(0),
                ))?
                .ok_or_else(Error::conflict)?;
                if data["autoName"] == true && previous["autoName"] != true {
                    data["name"] = previous["name"].clone();
                    data.as_object_mut().unwrap().remove("autoName");
                }
                if ["env", "repositories", "branches", "draft"]
                    .iter()
                    .any(|k| previous[*k] != data[*k])
                {
                    return Err(Error::invalid("Cannot change the session environment"));
                }
            }
            secrets::resolve(db, &data["draft"])?;
            let sql = if rev == 0 {
                "INSERT INTO sessions(id,data) VALUES(?1,?2) ON CONFLICT DO NOTHING"
            } else {
                "UPDATE sessions SET data=?2 WHERE id=?1 AND data->>'revision'=?3"
            };
            let changed = if rev == 0 {
                db.execute(sql, params![id.to_string(), data])?
            } else {
                db.execute(sql, params![id.to_string(), data, rev])?
            };
            if changed == 0 {
                return Err(Error::conflict());
            }
            tx.commit()?;
            Ok(Json(data))
        })
        .await?;
    app.dispatch.notify_one();
    if saved["archived"] == true {
        runs::retire(&app, id).await?;
    }
    Ok(saved)
}

async fn delete_session(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let members = app.db(move |db| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let members = tx.prepare("SELECT id FROM sessions WHERE root=?")?
            .query_map([id.to_string()],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if tx.execute("DELETE FROM sessions WHERE id=?1 AND parent IS NULL AND id NOT IN (SELECT root FROM active_workspaces)", [id.to_string()])? == 0 {
            if tx.prepare("SELECT 1 FROM sessions WHERE id=?")?.exists([id.to_string()])?{return Err(Error::conflict())}
            return Err(Error::missing());
        }
        tx.commit()?;
        Ok(members)
    })
    .await?;
    runs::retire(&app, id).await?;
    runs::cleanup(&app).await.map_err(Error::internal)?;
    for member in members {
        files::remove(&app, member.parse().map_err(Error::internal)?).await?;
    }
    Ok(Json(json!({})))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let home = PathBuf::from(env::var_os("SPARCA_HOME").unwrap_or_else(|| ".sparca".into()));
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args == ["pair"] {
        let code = clients::generate(&mut db::initialize(&home)?)?;
        println!("Pairing code (single use, expires in 5 minutes):\n{code}");
        return Ok(());
    }
    anyhow::ensure!(args.is_empty(), "Usage: sparca [pair]");
    let app = App::open(&home)?;
    let listener = tokio::net::TcpListener::bind(
        env::var("SPARCA_BIND").unwrap_or_else(|_| "127.0.0.1:3030".into()),
    )
    .await?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let recovery = tokio::spawn(runs::recover(app.clone()));
    let steering = tokio::spawn(runs::steer(app.clone()));
    println!("Sparca http://{}", listener.local_addr()?);
    let result = tokio::select! {
        served = axum::serve(listener, router(app.clone())) => served,
        signal = tokio::signal::ctrl_c() => signal,
        _ = terminate.recv() => Ok(()),
    };
    steering.abort();
    recovery.abort();
    runs::shutdown(&app).await;
    Ok(result?)
}
