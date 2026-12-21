use super::*;
use forge::Forge;
use rusqlite::TransactionBehavior::Immediate;

const PUSH_PR: &str = "push_and_create_pr";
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
        if let Some(environments) = service.get("environmentPermissions") {
            rules.extend(
                environments
                    .as_object()
                    .ok_or_else(|| Error::invalid("Invalid environment permissions"))?
                    .values(),
            );
        }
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
            validate_rules(rule, &WRITES)?;
        }
    }
    Ok(())
}

pub fn validate_rules(rule: &Value, actions: &[&str]) -> Result<()> {
    for (key, value) in rule
        .as_object()
        .ok_or_else(|| Error::invalid("Invalid permissions"))?
    {
        if !actions.contains(&key.as_str())
            || !matches!(value.as_str(), Some("deny" | "ask" | "allow"))
        {
            return Err(Error::invalid("Invalid permission"));
        }
    }

    Ok(())
}

pub fn requires_approval<'a>(rules: impl IntoIterator<Item = &'a Value>) -> Result<bool> {
    match rules.into_iter().find_map(Value::as_str).unwrap_or("ask") {
        "allow" => Ok(false),
        "ask" => Ok(true),
        _ => Err(Error(StatusCode::FORBIDDEN, "Denied by policy".into())),
    }
}

pub fn field<'a>(data: &'a Value, key: &str) -> Result<&'a str> {
    data[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::invalid(&format!("Missing {key}")))
}

fn authorize(db: &Connection, id: Uuid, data: &mut Value) -> Result<(Forge, bool)> {
    let (settings, env) = layers::for_session(db, id)?;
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
    let writes = match action {
        PUSH_PR => &["push", "create_pr"][..],
        _ if WRITES.contains(&action) => std::slice::from_ref(&action),
        _ => &[],
    };
    let mut ask = false;
    for &write in writes {
        ask |= requires_approval([
            &service["overrides"][&repo][write],
            &service["environmentPermissions"][&env][write],
            &service["permissions"][write],
        ])?;
    }
    Ok((
        Forge::load(db, field(data, "forge")?, endpoint, login)?,
        ask,
    ))
}

fn proposal(action: &str, args: &Value) -> Result<Value> {
    let keys: &[&str] = match action {
        "create_issue" => &["title", "body"],
        "create_pr" => &["title", "body", "head", "base"],
        "comment_issue" | "comment_pr" => &["body"],
        "push" => &["path", "branch"],
        PUSH_PR => &["path", "branch", "base", "title", "body"],
        "attach_issue" | "attach_pr" => &[],
        _ => return Err(Error::invalid("Unknown action")),
    };
    forge::validate_repo(field(args, "repo")?)?;
    let mut data = json!({"action":action,"repo":args["repo"],"forge":field(args,"forge")?});
    for key in keys {
        if *key == "body" && !action.starts_with("comment") && args[key].is_string() {
            data[key] = args[key].clone()
        } else {
            data[key] = json!(field(args, key)?)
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
    if action == PUSH_PR {
        if data["branch"] == data["base"] {
            return Err(Error::invalid("PR head and base must differ"));
        }
        data["head"] = data["branch"].clone();
    }
    Ok(data)
}

pub async fn call(app: &App, id: Uuid, run: Uuid, action: &str, args: Value) -> Result<Value> {
    let mut data = proposal(action, &args)?;
    let (forge, ask, mut data) = app
        .db(move |db| {
            let (forge, ask) = authorize(db, id, &mut data)?;
            Ok((forge, ask, data))
        })
        .await?;
    if matches!(action, "push" | PUSH_PR) {
        repositories::prepare_push(app, id, &mut data)
            .await
            .map_err(|e| Error::invalid(&e.to_string()))?;
    }
    if ask {
        return app.db(move |db| submit(db, id, run, data)).await;
    }
    publish(app, id, run, forge, &data).await
}

pub fn submit(db: &Connection, id: Uuid, run: Uuid, data: Value) -> Result<Value> {
    let request = Uuid::new_v4();
    db.execute(
        "INSERT INTO reviews VALUES(?,?,?,?,'pending')",
        params![request.to_string(), id.to_string(), run.to_string(), data],
    )?;
    Ok(
        json!({"status":"pending","id":request,"message":"Submitted for human approval. Do not resubmit; the decision will arrive in a later turn."}),
    )
}

async fn publish(app: &App, id: Uuid, run: Uuid, forge: Forge, data: &Value) -> Result<Value> {
    let repo = field(data, "repo")?;
    let action = field(data, "action")?;
    let root = format!("/repos/{repo}");
    if action == PUSH_PR || WRITES.contains(&action) {
        let target = forge.get(&root).await?;
        if !field(&target, "full_name")?.eq_ignore_ascii_case(repo) {
            return Err(Error::invalid("Use the canonical repository name"));
        }
    }
    if matches!(action, "push" | PUSH_PR) {
        let pushed = repositories::push(app, id, &forge, data)
            .await
            .map_err(|e| Error::invalid(&e.to_string()))?;
        if action == "push" {
            return Ok(pushed);
        }
    }
    let number = &data["number"];
    let issue = format!("{root}/issues/{number}");
    let mut payload = json!({"body":data["body"]});
    let item = if action.starts_with("create") || action == PUSH_PR {
        payload["title"] = data["title"].clone();
        let collection = if matches!(action, "create_pr" | PUSH_PR) {
            payload["head"] = data["head"].clone();
            payload["base"] = data["base"].clone();
            "pulls"
        } else {
            "issues"
        };
        forge
            .request(&format!("{root}/{collection}"), Some(payload))
            .await
            .map_err(|e| {
                if action == PUSH_PR {
                    Error(e.0, format!(
                        "Pushed {} to {}. PR creation failed: {}. Check for an existing PR before retrying create_pr.",
                        data["sha"], data["branch"], e.1
                    ))
                } else {
                    e
                }
            })?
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
    let mut result = json!({"forge":data["forge"],"endpoint":data["endpoint"],"repo":repo,"action":action,"number":item["number"],"title":item["title"],"body":item["body"],"url":item["html_url"],"state":item["state"]});
    if action == PUSH_PR {
        result["branch"] = data["branch"].clone();
        result["sha"] = data["sha"].clone();
    }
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

#[test]
fn combined_review_uses_the_pushed_branch_and_both_permissions() {
    let args = json!({"forge":"test","repo":"Owner/Project","path":"/workspace/project",
        "branch":"topic","head":"other","base":"main","title":"Feature","body":""});
    let mut data = proposal("push_and_create_pr", &args).unwrap();
    assert_eq!(data["head"], "topic");
    assert_eq!(data["base"], "main");
    assert_eq!(data["body"], "");
    let mut invalid = args.clone();
    invalid["base"] = json!("topic");
    assert!(proposal("push_and_create_pr", &invalid).is_err());

    let dir = tempfile::tempdir().unwrap();
    let db = db::initialize(dir.path()).unwrap();
    db.execute(
        "INSERT INTO forges VALUES('test','https://example.org','agent','secret')",
        [],
    )
    .unwrap();
    let id = Uuid::new_v4();
    db.execute(
        "INSERT INTO sessions(id,data) VALUES(?,?)",
        params![id.to_string(), json!({"env":"default"})],
    )
    .unwrap();
    for (push, pr, expected) in [
        ("allow", "allow", Some(false)),
        ("allow", "ask", Some(true)),
        ("ask", "allow", Some(true)),
        ("ask", "ask", Some(true)),
        ("ask", "deny", None),
        ("deny", "allow", None),
    ] {
        let settings = json!({"services":[{"kind":"forge","id":"test","endpoint":"https://example.org",
            "login":"agent","permissions":{"push":push,"create_pr":"deny"},
            "overrides":{"owner/project":{"create_pr":pr}}}]});
        db.execute("UPDATE settings SET data=? WHERE id=1", [settings])
            .unwrap();
        match authorize(&db, id, &mut data) {
            Ok((_, ask)) => assert_eq!(Some(ask), expected),
            Err(e) => {
                assert_eq!(e.0, StatusCode::FORBIDDEN);
                assert_eq!(expected, None);
            }
        }
    }
}

fn complete(db: &Connection, request: &str, outcome: &str) -> rusqlite::Result<()> {
    db.execute("INSERT INTO steering SELECT r.id,r.session,json_object(
            'type','user','steering',json('true'),'model',e.data->>'model','level',e.data->>'level',
            'files',json('[]'),'text','Sparca review '||r.id||' ('||(r.data->>'action')||' on '||coalesce(r.data->>'repo',r.data->>'target')||'): '||?)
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
        let run = run.parse().map_err(Error::internal)?;
        if data.get("scope").is_some() {
            prompts::approve(&tx, id, run, &data)?;
            complete(
                &tx,
                &request,
                "Approved and applied. Changes take effect on the next run.",
            )?;
            None
        } else {
            let (forge, _) = authorize(&tx, id, &mut data)?;
            Some((run, data, forge))
        }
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
        app.activity.send_replace(Uuid::new_v4());
        app.dispatch.notify_one();
        Ok(Json(response))
    })
    .await
    .map_err(Error::internal)?
}
