use super::*;
use forge::Forge;
use rusqlite::TransactionBehavior::Immediate;

const WRITES: [&str; 5] = [
    "create_issue",
    "create_pr",
    "comment_issue",
    "comment_pr",
    "push",
];

pub fn validate(settings: &Value) -> Result<()> {
    for service in settings["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["kind"] == "forge")
    {
        let mut rules = vec![&service["permissions"]];
        if let Some(overrides) = service.get("overrides") {
            for (repo, rule) in overrides
                .as_object()
                .ok_or_else(|| Error::invalid("Invalid overrides"))?
            {
                forge::validate_repo(repo)?;
                if repo.to_ascii_lowercase() != *repo {
                    return Err(Error::invalid("Use lowercase repository keys"));
                }
                rules.push(rule);
            }
        }
        for rule in rules.into_iter().filter(|r| !r.is_null()) {
            for (key, value) in rule
                .as_object()
                .ok_or_else(|| Error::invalid("Invalid permissions"))?
            {
                if !WRITES.contains(&key.as_str())
                    || !matches!(value.as_str(), Some("deny" | "ask" | "allow"))
                {
                    return Err(Error::invalid("Invalid permission"));
                }
            }
        }
    }
    Ok(())
}

fn field<'a>(data: &'a Value, key: &str) -> Result<&'a str> {
    data[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::invalid(&format!("Missing {key}")))
}

fn authorize(db: &Connection, data: &mut Value) -> Result<(Forge, bool)> {
    let settings: Value = db.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
    let service = settings["services"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["kind"] == "forge" && s["id"] == data["forge"])
        .ok_or_else(Error::missing)?;
    let endpoint = field(service, "endpoint")?.trim_end_matches('/');
    let login = field(service, "login")?;
    if data.get("endpoint").is_some() && (data["endpoint"] != endpoint || data["login"] != login) {
        return Err(Error::invalid("Git account changed"));
    }
    data["endpoint"] = json!(endpoint);
    data["login"] = json!(login);
    let action = field(data, "action")?;
    let repo = field(data, "repo")?.to_ascii_lowercase();
    let permission = service["overrides"][repo][action]
        .as_str()
        .or(service["permissions"][action].as_str())
        .unwrap_or("ask");
    if permission == "deny" {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Denied by Git platform policy".into(),
        ));
    }
    Ok((
        Forge::load(db, field(data, "forge")?, endpoint, login)?,
        WRITES.contains(&action) && permission == "ask",
    ))
}

pub async fn call(app: &App, id: Uuid, run: Uuid, action: &str, args: Value) -> Result<Value> {
    let keys: &[&str] = match action {
        "create_issue" => &["title", "body"],
        "create_pr" => &["title", "body", "head", "base"],
        "comment_issue" | "comment_pr" => &["body"],
        "push" => &["path", "branch"],
        "attach_issue" | "attach_pr" => &[],
        _ => return Err(Error::invalid("Unknown action")),
    };
    forge::validate_repo(field(&args, "repo")?)?;
    let mut data = json!({"action":action,"repo":args["repo"],"forge":field(&args,"forge")?});
    for key in keys {
        if *key == "body" && action.starts_with("create") && args[key].is_string() {
            data[key] = args[key].clone()
        } else {
            data[key] = json!(field(&args, key)?)
        }
    }
    if action.starts_with("attach") || action.starts_with("comment") {
        data["number"] = json!(
            args["number"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| Error::invalid("Expected issue or PR number"))?
        );
    }
    let (forge, ask, mut data) = app
        .db(move |db| {
            let (forge, ask) = authorize(db, &mut data)?;
            Ok((forge, ask, data))
        })
        .await?;
    if action == "push" {
        repositories::prepare_push(app, id, &mut data)
            .await
            .map_err(|e| Error::invalid(&e.to_string()))?;
    }
    if ask {
        let request = Uuid::new_v4();
        app.db(move |db| {
            db.execute(
                "INSERT INTO reviews VALUES(?,?,?,?,'pending')",
                params![request.to_string(), id.to_string(), run.to_string(), data],
            )?;
            Ok(())
        })
        .await?;
        return Ok(
            json!({"status":"pending","id":request,"message":"Submitted for human approval. Do not resubmit; the decision will arrive in a later turn."}),
        );
    }
    publish(app, id, run, forge, &data).await
}

async fn publish(app: &App, id: Uuid, run: Uuid, forge: Forge, data: &Value) -> Result<Value> {
    let repo = field(data, "repo")?;
    let action = field(data, "action")?;
    let root = format!("/repos/{repo}");
    if WRITES.contains(&action) {
        let target = forge.get(&root).await?;
        if !field(&target, "full_name")?.eq_ignore_ascii_case(repo) {
            return Err(Error::invalid("Use the canonical repository name"));
        }
    }
    if action == "push" {
        return repositories::push(app, id, &forge, data)
            .await
            .map_err(|e| Error::invalid(&e.to_string()));
    }
    let number = &data["number"];
    let issue = format!("{root}/issues/{number}");
    let mut payload = json!({"body":data["body"]});
    let item = if action.starts_with("create") {
        payload["title"] = data["title"].clone();
        let collection = if action == "create_pr" {
            payload["head"] = data["head"].clone();
            payload["base"] = data["base"].clone();
            "pulls"
        } else {
            "issues"
        };
        forge
            .request(&format!("{root}/{collection}"), Some(payload))
            .await?
    } else {
        let item = forge.get(&issue).await?;
        if item["pull_request"].is_object() != action.ends_with("_pr") {
            return Err(Error::invalid("Issue / PR type mismatch"));
        }
        if action.starts_with("comment") {
            let comment = forge
                .request(&format!("{issue}/comments"), Some(payload))
                .await?;
            return Ok(json!({"published":true,"url":comment["html_url"],"id":comment["id"]}));
        }
        item
    };
    let result = json!({"forge":data["forge"],"endpoint":data["endpoint"],"repo":repo,"action":action,"number":item["number"],"title":item["title"],"body":item["body"],"url":item["html_url"],"state":item["state"]});
    app.db({
        let item = result.clone();
        move |db| {
            db.execute(
                "INSERT OR REPLACE INTO reviews VALUES(?,?,?,?,'attached')",
                params![
                    format!("{id}:{}", field(&item, "url")?),
                    id.to_string(),
                    run.to_string(),
                    item
                ],
            )?;
            Ok(())
        }
    })
    .await?;
    Ok(result)
}

pub async fn list(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    app.db(move |db| {
        let sql = "SELECT json_set(data,'$.id',id) FROM reviews
            WHERE session=? AND status=? ORDER BY rowid DESC";
        let rows = |status: &str| -> Result<Vec<Value>> {
            Ok(db
                .prepare(sql)?
                .query_map(params![id.to_string(), status], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        };
        Ok(Json(
            json!({"pending":rows("pending")?,"attached":rows("attached")?}),
        ))
    })
    .await
}

fn complete(db: &Connection, request: &str, outcome: &str) -> rusqlite::Result<()> {
    db.execute("INSERT INTO steering SELECT r.id,r.session,json_object(
            'type','user','steering',json('true'),'model',e.data->>'model','level',e.data->>'level',
            'files',json('[]'),'text','Sparca review '||r.id||' ('||(r.data->>'action')||' on '||(r.data->>'repo')||'): '||?)
        FROM reviews r JOIN events e ON e.run=r.run
        WHERE r.id=? AND e.data->>'type'='user' LIMIT 1",params![outcome,request])?;
    db.execute("DELETE FROM reviews WHERE id=?", [request])?;
    Ok(())
}

pub fn interrupt(db: &Connection) -> rusqlite::Result<()> {
    let ids = db
        .prepare("SELECT id FROM reviews WHERE status='sending'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        complete(
            db,
            &id,
            "Delivery interrupted. Check the platform before retrying.",
        )?;
    }
    Ok(())
}

fn claim(
    db: &mut Connection,
    id: Uuid,
    request: String,
    outcome: Option<String>,
) -> Result<Option<(Uuid, Value, Forge)>> {
    let tx = db.transaction_with_behavior(Immediate)?;
    let changed = tx.execute(
        "UPDATE reviews SET status='sending' WHERE id=? AND session=? AND status='pending'",
        params![request, id.to_string()],
    )?;
    if changed == 0 {
        return Err(Error::conflict());
    }
    let result = if let Some(text) = outcome {
        complete(&tx, &request, &text)?;
        None
    } else {
        let (run, mut data): (String, Value) =
            tx.query_row("SELECT run,data FROM reviews WHERE id=?", [&request], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let (forge, _) = authorize(&tx, &mut data)?;
        Some((run.parse().map_err(Error::internal)?, data, forge))
    };
    tx.commit()?;
    Ok(result)
}

pub async fn decide(
    State(app): State<App>,
    Path((id, request)): Path<(Uuid, Uuid)>,
    Json(input): Json<Value>,
) -> Result<Json<Value>> {
    let feedback = input["feedback"].as_str().unwrap_or_default().trim();
    let outcome = match field(&input, "decision")? {
        "approve" => None,
        "reject" => Some(format!("Rejected. {feedback}")),
        "revise" if !feedback.is_empty() => {
            Some(format!("Not sent. Revise and resubmit: {feedback}"))
        }
        _ => {
            return Err(Error::invalid(
                "Expected decision and revision instructions",
            ));
        }
    };
    tokio::spawn(async move {
        let request = request.to_string();
        let publishable = app
            .db({
                let request = request.clone();
                move |db| claim(db, id, request, outcome)
            })
            .await?;
        let mut response = json!({});
        if let Some((run, data, forge)) = publishable {
            let text = match publish(&app, id, run, forge, &data).await {
                Ok(mut value) => {
                    value.as_object_mut().unwrap().remove("body");
                    format!("Approved and sent: {value}")
                }
                Err(e) => {
                    response["error"] = json!(e.1);
                    format!("Approved but delivery failed: {}", e.1)
                }
            };
            app.db(move |db| {
                let tx = db.transaction()?;
                complete(&tx, &request, &text)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        }
        app.dispatch.notify_one();
        Ok(Json(response))
    })
    .await
    .map_err(Error::internal)?
}
