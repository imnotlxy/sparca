use super::*;
use anyhow::ensure;

fn store(db: &Connection, c: &mut Value) -> anyhow::Result<()> {
    let key = c["key"].as_str().unwrap_or_default();
    let value = c["value"].as_str().unwrap_or_default();
    ensure!(
        !value.is_empty() && !value.contains(['\0', '\r', '\n']),
        "Expected a nonempty single-line credential"
    );
    let mut host = c["host"].as_str().unwrap_or_default().to_owned();
    match c["kind"].as_str() {
        Some("mcp") => {
            let url = reqwest::Url::parse(&host)?;
            ensure!(
                url.scheme() == "https" && url.username().is_empty() && url.password().is_none(),
                "MCP credentials require HTTPS"
            )
        }
        Some("header") => {
            host.make_ascii_lowercase();
            ensure!(
                !host.is_empty()
                    && host
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)),
                "Expected an HTTPS hostname"
            );
            ensure!(
                axum::http::HeaderName::from_bytes(key.as_bytes()).is_ok()
                    && !matches!(
                        key.to_ascii_lowercase().as_str(),
                        "host"
                            | "connection"
                            | "content-length"
                            | "transfer-encoding"
                            | "proxy-authorization"
                    ),
                "Invalid credential header"
            );
        }
        Some("env") => ensure!(
            !key.is_empty()
                && !key.as_bytes()[0].is_ascii_digit()
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "Invalid variable name"
        ),
        _ => anyhow::bail!("Invalid credential kind"),
    }
    let id = Uuid::new_v4();
    db.execute(
        "INSERT INTO secrets(id,kind,host,key,value) VALUES(?,?,?,?,?)",
        params![id.to_string(), c["kind"].as_str(), host, key, value],
    )?;
    *c = json!({"kind":c["kind"],"key":key,"host":host,"ref":id});
    Ok(())
}

pub async fn create(State(app): State<App>, Json(mut data): Json<Value>) -> Result<Json<Value>> {
    app.db(move |db| {
        store(db, &mut data).map_err(|e| Error::invalid(&e.to_string()))?;
        Ok(Json(data))
    })
    .await
}

pub fn resolve(db: &Connection, env: &Value) -> Result<Vec<Value>> {
    let mut list = vec![];
    for c in env["credentials"].as_array().into_iter().flatten() {
        if c.get("value").is_some() || !matches!(c["kind"].as_str(), Some("header" | "env")) {
            return Err(Error::invalid("Use a credential reference"));
        }
        let value: String = db
            .query_row(
                "SELECT value FROM secrets WHERE id=? AND kind=? AND host=? AND key=?",
                params![
                    c["ref"].as_str(),
                    c["kind"].as_str(),
                    c["host"].as_str(),
                    c["key"].as_str()
                ],
                |r| r.get(0),
            )
            .map_err(|_| Error::invalid("Credential missing or scope changed"))?;
        list.push(json!({"kind":c["kind"],"host":c["host"],"key":c["key"],"value":value}))
    }
    Ok(list)
}

pub fn prune(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS referenced(id TEXT PRIMARY KEY);
        DELETE FROM referenced;
        INSERT OR IGNORE INTO referenced
        SELECT c.value->>'ref' FROM settings, json_each(settings.data,'$.envs') e,json_each(e.value,'$.credentials') c
        UNION SELECT s.value->>'tokenRef' FROM settings,json_each(settings.data,'$.services') s WHERE s.value->>'tokenRef' IS NOT NULL
        UNION SELECT c.value->>'ref' FROM workspaces,json_each(workspaces.environment,'$.credentials') c
        UNION SELECT c.value->>'ref' FROM sessions,json_each(sessions.data,'$.draft.credentials') c;
        UPDATE secrets SET pending=NULL WHERE id IN referenced;
        DELETE FROM secrets WHERE (pending IS NULL OR pending<unixepoch()-3600) AND id NOT IN referenced;")?;
    Ok(())
}

pub fn mcp_endpoint(service: &Value) -> bool {
    let endpoint = service["endpoint"].as_str().unwrap_or_default();
    (endpoint.starts_with("https://") || endpoint.starts_with("http://"))
        && reqwest::Url::parse(endpoint)
            .is_ok_and(|url| url.username().is_empty() && url.password().is_none())
}

pub fn mcp(db: &Connection, settings: &Value) -> Result<Vec<Value>> {
    let mut servers = vec![];
    for s in settings["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["kind"] == "mcp")
    {
        if s.get("token").is_some() {
            return Err(Error::invalid("Use an MCP credential reference"));
        }
        if s["enabled"] != true {
            continue;
        }
        if !mcp_endpoint(s) {
            return Err(Error::invalid(
                "Expected an HTTP(S) MCP URL without embedded credentials",
            ));
        }
        let mut service = s.clone();
        if let Some(id) = s["tokenRef"].as_str() {
            let token: String = db
                .query_row(
                    "SELECT value FROM secrets WHERE id=? AND kind='mcp' AND host=? AND key=?",
                    params![id, s["endpoint"].as_str(), s["id"].as_str()],
                    |r| r.get(0),
                )
                .map_err(|_| Error::invalid("MCP credential does not match endpoint"))?;
            service["token"] = json!(token);
        }
        servers.push(service)
    }
    Ok(servers)
}

pub fn migrate(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch("CREATE TABLE secrets(id TEXT PRIMARY KEY,kind TEXT NOT NULL,host TEXT NOT NULL,key TEXT NOT NULL,value TEXT NOT NULL,pending INTEGER DEFAULT(unixepoch())); PRAGMA user_version=9;")?;
    for (table, column) in [
        ("settings", "data"),
        ("sessions", "data"),
        ("workspaces", "environment"),
    ] {
        let mut query = db.prepare(&format!(
            "SELECT rowid,{column} FROM {table} WHERE {column} LIKE '%\"credentials\"%'"
        ))?;
        let rows = query
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Value>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, mut data) in rows {
            let envs: &mut [Value] = match table {
                "settings" => data["envs"].as_array_mut().unwrap(),
                "sessions" => std::slice::from_mut(&mut data["draft"]),
                _ => std::slice::from_mut(&mut data),
            };
            for env in envs {
                if let Some(list) = env.get_mut("credentials").and_then(Value::as_array_mut) {
                    for c in list {
                        store(db, c)?
                    }
                }
            }
            db.execute(
                &format!("UPDATE {table} SET {column}=? WHERE rowid=?"),
                params![data, id],
            )?;
        }
    }
    Ok(())
}
