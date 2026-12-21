use super::*;
use rusqlite::{OptionalExtension, TransactionBehavior::Immediate};

pub fn children(db: &Connection) -> Result<Vec<Value>> {
    Ok(db
        .prepare(
            "SELECT json_set(s.data,'$.parent',s.parent,'$.root',s.root,
        '$.pinned',json(w.environment),'$.activity',s.activity)
        FROM agent_activity s LEFT JOIN workspaces w ON w.session=s.root
        WHERE s.parent IS NOT NULL ORDER BY s.ordinal",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[derive(serde::Deserialize)]
pub struct Cursor {
    after: Option<Uuid>,
    #[serde(default)]
    since: i64,
    #[serde(default)]
    settings: i64,
}

pub fn last_model(db: &Connection) -> Result<Option<Value>> {
    Ok(db
        .query_row(
            "SELECT json_object('model',data->>'model','level',data->>'level') FROM events
         WHERE data->>'type'='user' AND data->>'steering' IS NOT 1 ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

pub async fn list(
    State(app): State<App>,
    axum::extract::Query(cursor): axum::extract::Query<Cursor>,
) -> Result<Json<Value>> {
    let mut changes = app.activity.subscribe();
    if Some(*changes.borrow_and_update()) == cursor.after
        && tokio::time::timeout(std::time::Duration::from_secs(25), changes.changed())
            .await
            .is_err()
    {
        return Ok(Json(Value::Null));
    }
    let version = *changes.borrow();
    app.db(move |db| {
        let (since,names):(i64,Value) = db.query_row(
            "SELECT coalesce(max(seq),?1),json_group_object(session,data->>'name') FROM events
             WHERE seq>?1 AND data->>'type'='session_name'",
            [cursor.since], |r|Ok((r.get(0)?,r.get(1)?)),
        )?;
        let messages:Value = db.query_row("SELECT json_group_array(json_set(prompt,'$.session',session) ORDER BY prompt->>'mode'='steer' DESC,rowid) FROM steering WHERE prompt->>'mode' IS NOT NULL",[],|r|r.get(0))?;
        let settings:Option<Value>=db.query_row("SELECT data FROM settings WHERE id=1 AND data->>'revision'>?",[cursor.settings],|r|r.get(0)).optional()?;
        Ok(Json(json!({"version":version,"settings":settings,"messages":messages,"agents":children(db)?,"names":names,"since":since,"lastModel":last_model(db)?})))
    })
        .await
}

fn field<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::invalid(&format!("Missing {key}")))
}

fn enqueue(
    db: &Connection,
    from: &str,
    to: &str,
    text: &str,
    model: &Value,
    report: bool,
    outcome: Value,
) -> Result<Value> {
    let task = Uuid::new_v4();
    let name: String = db.query_row(
        "SELECT data->>'name' FROM sessions WHERE id=?",
        [from],
        |r| r.get(0),
    )?;
    let prompt = json!({"type":"user","text":text,"files":[],"steering":true,
        "model":model["model"],"level":model["level"],"sender":{"id":from,"name":name},
        "report":report,"outcome":outcome});
    db.execute(
        "INSERT INTO steering VALUES(?,?,?)",
        params![task.to_string(), to, prompt],
    )?;
    Ok(json!({"agentId":to,"taskId":task,"status":"queued"}))
}

fn answer(db: &Connection, run: &str) -> Result<String> {
    Ok(db.query_row(
        "SELECT coalesce(group_concat(data->>'text','' ORDER BY seq),'')
        FROM events WHERE run=?1 AND data->>'type'='delta' AND seq>coalesce(
            (SELECT max(seq) FROM events WHERE run=?1 AND data->>'type'='result'),0)",
        [run],
        |r| r.get(0),
    )?)
}

pub fn complete(db: &Connection, run: &str, status: &str) -> Result<()> {
    let task = db.query_row("SELECT session,data FROM events WHERE run=? AND data->>'type'='user' AND data->>'report'=1",
        [run],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Value>(1)?))).optional()?;
    if let Some((child, prompt)) = task {
        let parent = field(&prompt["sender"], "id")?;
        let model: Value = db.query_row("SELECT data FROM events WHERE session=? AND data->>'type'='user' ORDER BY seq DESC LIMIT 1",[parent],|r|r.get(0))?;
        let text = answer(db, run)?;
        enqueue(
            db,
            &child,
            parent,
            &text,
            &model,
            false,
            json!({"taskId":run,"status":status}),
        )?;
    }
    Ok(())
}

pub fn interrupt(db: &Connection) -> Result<()> {
    let mut runs = db.prepare("SELECT id FROM runs WHERE status='running'")?;
    for run in runs.query_map([], |r| r.get::<_, String>(0))? {
        complete(db, &run?, "interrupted")?;
    }
    Ok(())
}

fn dispatch(tx: &Connection, id: Uuid, run: Uuid, action: &str, args: &Value) -> Result<Value> {
    let from = id.to_string();
    let (root,caller,model): (String,Value,Value) = tx.query_row(
            "SELECT s.root,s.data,e.data FROM sessions s JOIN runs r ON s.id=r.session JOIN events e ON e.run=r.id
             WHERE s.id=? AND r.id=? AND r.status='running' AND e.data->>'type'='user'",
            params![from,run.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let result = match action {
        "agent_list" => {
            let rows = tx.prepare("SELECT json_object('agentId',id,'name',data->>'name','parent',parent,'status',activity)
                    FROM agent_activity WHERE root=? ORDER BY ordinal")?
                    .query_map([root],|r|r.get::<_,Value>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            json!({"self":from,"agents":rows})
        }
        "delegate_task" => {
            let name = field(args, "name")?;
            let task = field(args, "task")?;
            let child = Uuid::new_v4().to_string();
            let data = json!({"id":child,"name":name,"group":caller["group"],"env":caller["env"],
                    "model":model["model"],"level":model["level"],"repositories":[],"revision":1});
            tx.execute(
                "INSERT INTO sessions(id,parent,owner,data) VALUES(?,?,?,?)",
                params![child, from, root, data],
            )?;
            enqueue(tx, &from, &child, task, &model, true, Value::Null)?
        }
        "agent_send" => {
            let to = field(args, "agentId")?;
            let message = field(args, "message")?;
            let (parent,target): (Option<String>,Value) = tx.query_row(
                    "SELECT parent,coalesce((SELECT data FROM events WHERE session=s.id AND data->>'type'='user' ORDER BY seq DESC LIMIT 1),s.data)
                     FROM sessions s WHERE s.id=? AND s.root=? AND s.id!=? AND NOT coalesce(s.data->>'archived',0)",
                    params![to,root,from],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or_else(||Error::invalid("Unknown agent in this workspace"))?;
            enqueue(
                tx,
                &from,
                to,
                message,
                &target,
                parent.as_deref() == Some(&from),
                Value::Null,
            )?
        }
        "task_status" | "task_cancel" => {
            let task = field(args, "taskId")?;
            let (agent,mut status): (String,String) = tx.query_row(
                    "SELECT session,'queued' FROM steering WHERE id=?1 AND prompt->>'$.sender.id'=?2
                    UNION ALL SELECT r.session,r.status FROM runs r JOIN events e ON e.run=r.id
                    WHERE r.id=?1 AND e.data->>'$.sender.id'=?2",params![task,from],|r|Ok((r.get(0)?,r.get(1)?)))
                    .optional()?.ok_or_else(||Error::invalid("Unknown task"))?;
            if action == "task_cancel" && status == "queued" {
                tx.execute("DELETE FROM steering WHERE id=?", [task])?;
                status = "cancelled".into();
            }
            let text = if status == "done" {
                Some(answer(tx, task)?)
            } else {
                None
            };
            json!({"agentId":agent,"taskId":task,"status":status,"result":text})
        }
        _ => return Err(Error::invalid("Unknown agent tool")),
    };
    Ok(result)
}

pub async fn call(app: &App, id: Uuid, run: Uuid, action: &str, args: Value) -> Result<Value> {
    let mut running = if action == "task_cancel" {
        Some(app.running.lock().await)
    } else {
        None
    };
    let changed = matches!(action, "delegate_task" | "agent_send" | "task_cancel");
    let action = action.to_owned();
    let result = app
        .db(move |db| {
            let tx = db.transaction_with_behavior(Immediate)?;
            let result = dispatch(&tx, id, run, &action, &args)?;
            tx.commit()?;
            Ok(result)
        })
        .await?;
    if let Some(ref mut runs) = running
        && result["status"] == "running"
    {
        let key = (
            field(&result, "agentId")?
                .parse()
                .map_err(Error::internal)?,
            field(&result, "taskId")?.parse().map_err(Error::internal)?,
        );
        if let Some(stop) = runs.remove(&key) {
            let _ = stop.send(());
        }
        return Ok(json!({"status":"cancelling"}));
    }
    if changed {
        app.activity.send_replace(Uuid::new_v4());
        app.dispatch.notify_one();
    }
    Ok(result)
}
