use super::*;
use axum::extract::Query;
use rusqlite::TransactionBehavior::Immediate;
use serde::Deserialize;
use std::time::Duration;

impl App {
    pub async fn start(&self, id: Uuid, run: Uuid, prompt: Value) -> Result<bool> {
        let started = self
            .db(move |db| {
                let tx = db.transaction_with_behavior(Immediate)?;
                let id = id.to_string();
                let run = run.to_string();
                if tx
                    .prepare("SELECT 1 FROM events WHERE run=?1 AND session=?2 AND data=?3")?
                    .exists(params![run, id, prompt])?
                {
                    return Ok(false);
                }
                let session: Value = tx.query_row(
                    "SELECT r.data FROM sessions s JOIN sessions r ON r.id=s.root WHERE s.id=?",
                    [&id],
                    |r| r.get(0),
                )?;
                if (prompt["steering"] == true || prompt["mode"].is_string())
                    && tx.execute(
                        "DELETE FROM steering WHERE id=? AND session=? AND (prompt->>'mode' IS NULL OR prompt=?)",
                        params![run, id, prompt],
                    )? == 0
                {
                    return Ok(false);
                }
                if session["archived"] == true
                    || tx.execute(
                        "INSERT OR IGNORE INTO runs VALUES(?1,?2,'running')",
                        params![run, id],
                    )? == 0
                {
                    return Err(Error::conflict());
                }
                tx.execute(
                    "INSERT INTO events(session,run,data) VALUES(?,?,?)",
                    params![id, run, prompt],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await?;
        self.changes.send_replace(run);
        self.activity.send_replace(Uuid::new_v4());
        Ok(started)
    }
    pub async fn append(&self, run: Uuid, event: Value) -> Result<()> {
        let naming = event["type"] == "session_name";
        self.db(move |db| {
            let tx = db.transaction_with_behavior(Immediate)?;
            if naming
                && tx.execute(
                    "UPDATE sessions SET data=json_remove(json_set(data,'$.name',?), '$.autoName')
                 WHERE id=(SELECT session FROM runs WHERE id=?) AND data->>'autoName'=1",
                    params![event["name"].as_str(), run.to_string()],
                )? == 0
            {
                return Ok(());
            }
            if tx.execute(
                "INSERT INTO events(session,run,data)
                 SELECT session,id,?1 FROM runs WHERE id=?2 AND status='running'",
                params![event, run.to_string()],
            )? == 0
            {
                return Err(Error::conflict());
            }
            if event["type"] == "finish" {
                agents::complete(&tx, &run.to_string(), event["status"].as_str().unwrap())?;
                tx.execute(
                    "UPDATE runs SET status=? WHERE id=?",
                    params![event["status"].as_str(), run.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await?;
        self.changes.send_replace(run);
        if naming {
            self.activity.send_replace(Uuid::new_v4());
        }
        Ok(())
    }
    pub async fn finish(&self, run: Uuid, status: &str, error: Option<String>) -> Result<()> {
        self.append(run, json!({"type":"finish","status":status,"error":error}))
            .await?;
        self.activity.send_replace(Uuid::new_v4());
        self.dispatch.notify_one();
        Ok(())
    }
}

#[derive(Deserialize, Clone, Copy)]
pub struct Cursor {
    after: Option<i64>,
    before: Option<i64>,
    #[serde(default)]
    wait: bool,
}

pub async fn list(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Query(cursor): Query<Cursor>,
) -> Result<Json<Vec<Value>>> {
    let mut changes = app.changes.subscribe();
    let page = async || {
        app.db(move |db| {
            let id = id.to_string();
            if !db
                .prepare("SELECT 1 FROM sessions WHERE id=?")?
                .exists([&id])?
            {
                return Err(Error::missing());
            }
            let order = if cursor.after.is_some() {
                "ASC"
            } else {
                "DESC"
            };
            let mut query = db.prepare(&format!(
                "SELECT seq,run,time,data FROM events
                 WHERE session=? AND seq>? AND seq<? ORDER BY seq {order} LIMIT 100"
            ))?;
            let mut events = query
                .query_map(
                    params![
                        id,
                        cursor.after.unwrap_or(0),
                        cursor.before.unwrap_or(i64::MAX)
                    ],
                    |r| {
                        let mut event: Value = r.get(3)?;
                        event["seq"] = r.get(0)?;
                        event["run"] = json!(r.get::<_, String>(1)?);
                        event["time"] = r.get(2)?;
                        Ok(event)
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if cursor.after.is_none() {
                events.reverse();
                if let Some(first) = events.first_mut() && first["type"] != "user" {
                    let files: Value = db.query_row(
                        "SELECT json_group_array(json(f.value) ORDER BY e.seq,f.key)
                         FROM events e, json_each(e.data,'$.files') f
                         WHERE e.run=?1 AND e.seq<?2 AND e.data->'files' IS NOT NULL
                         AND e.data->>'type'='result' AND e.seq>(
                            SELECT max(seq) FROM events WHERE run=?1 AND seq<?2 AND data->>'type'='user'
                         )",
                        params![first["run"].as_str(), first["seq"].as_i64()],
                        |r| r.get(0),
                    )?;
                    if files.as_array().is_some_and(|files| !files.is_empty()) {
                        first["priorFiles"] = files;
                    }
                }
            }
            for run in events.chunk_by_mut(|a, b| a["run"] == b["run"]) {
                if !run.iter().any(|e| e["type"] == "delta") {
                    continue;
                }
                let model = if run[0]["type"] == "user" {
                    run[0]["model"].clone()
                } else {
                    db.query_row(
                        "SELECT data->'model' FROM events WHERE run=? ORDER BY seq LIMIT 1",
                        [run[0]["run"].as_str().unwrap()],
                        |r| r.get::<_, Option<Value>>(0),
                    )?
                    .unwrap_or_default()
                };
                for event in run.iter_mut().filter(|e| e["type"] == "delta") {
                    event["model"] = model.clone();
                }
            }
            Ok(events)
        })
        .await
    };
    let events = page().await?;
    if cursor.wait
        && events.is_empty()
        && tokio::time::timeout(Duration::from_secs(25), changes.changed())
            .await
            .is_ok()
    {
        return Ok(Json(page().await?));
    }
    Ok(Json(events))
}
