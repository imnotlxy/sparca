use super::*;

const ACTIONS: [&str; 3] = ["edit_instructions", "manage_skill", "manage_mcp"];

pub fn validate(settings: &Value) -> Result<()> {
    for layer in std::iter::once(settings).chain(
        settings["layers"]
            .as_object()
            .into_iter()
            .flat_map(|l| l.values()),
    ) {
        if let Some(rules) = layer.get("promptPermissions") {
            review::validate_rules(rules, &ACTIONS)?;
        }
    }
    Ok(())
}

fn layer<'a>(settings: &'a Value, env: Option<&str>) -> &'a Value {
    env.map_or(settings, |id| &settings["layers"][id])
}

fn visible(service: &Value) -> Value {
    let mut item =
        json!({"name":service["name"],"kind":service["kind"],"endpoint":service["endpoint"]});
    if service["kind"] == "mcp" {
        item["enabled"] = json!(service["enabled"] == true);
        item["authenticated"] = json!(service.get("tokenRef").is_some());
    }
    item
}

fn scope(db: &Connection, id: Uuid, args: &Value) -> Result<(Value, Option<String>, String)> {
    let (settings, env) = layers::for_session(db, id)?;
    match args["scope"].as_str() {
        Some("global") => Ok((settings, None, "Global".into())),
        Some("environment") => {
            let name = if env == "host" {
                "Host"
            } else {
                settings["envs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["id"] == env)
                    .map(|e| e["name"].as_str().unwrap_or(&env))
                    .ok_or_else(|| Error::invalid("Save the environment first"))?
            }
            .to_owned();
            Ok((settings, Some(env), name))
        }
        _ => Err(Error::invalid("Expected global or environment scope")),
    }
}

fn prepare(
    db: &Connection,
    id: Uuid,
    action: &str,
    args: &Value,
    approved: Option<&Value>,
    run: Uuid,
) -> Result<Value> {
    let (mut settings, env, label) = scope(db, id, args)?;
    let local = layer(&settings, env.as_deref());
    let services = settings["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["env"].as_str() == env.as_deref());
    if action == "read_configuration" {
        let items = services
            .filter(|s| matches!(s["kind"].as_str(), Some("mcp" | "skill")))
            .map(visible)
            .collect::<Vec<_>>();
        return Ok(json!({"instructions":local["instructions"],"services":items}));
    }
    let ask = review::requires_approval([
        &local["promptPermissions"][action],
        &settings["promptPermissions"][action],
    ])?;
    let mut data = json!({"action":action,"scope":args["scope"],"env":env,"target":label});
    if action == "edit_instructions" {
        let content = args["content"]
            .as_str()
            .ok_or_else(|| Error::invalid("Missing instructions"))?;
        data["before"] = json!(local["instructions"].as_str().unwrap_or_default());
        data["after"] = json!(content);
        let target = if let Some(env) = env.as_deref() {
            &mut settings["layers"][env]
        } else {
            &mut settings
        };
        target["instructions"] = json!(content);
    } else {
        let kind = match action {
            "manage_skill" => "skill",
            "manage_mcp" => "mcp",
            _ => return Err(Error::invalid("Unknown configuration action")),
        };
        let name = review::field(args, "name")?;
        let mut matches = services.filter(|s| s["kind"] == kind && s["name"] == name);
        let old = matches.next();
        if matches.next().is_some() {
            return Err(Error::invalid("Ambiguous service name"));
        }
        data["name"] = json!(name);
        data["before"] = json!(old.map(visible));
        let mut item = old
            .cloned()
            .unwrap_or_else(|| json!({"kind":kind,"name":name,"id":Uuid::new_v4()}));
        if let Some(env) = &env {
            item["env"] = json!(env);
        }
        let remove = match args["operation"].as_str() {
            Some("delete") => true,
            Some("save") => false,
            _ => return Err(Error::invalid("Expected save or delete")),
        };
        if remove && old.is_none() {
            return Err(Error::missing());
        }
        if !remove {
            if kind == "mcp" {
                let endpoint = review::field(args, "endpoint")?;
                if item["endpoint"] != endpoint {
                    item.as_object_mut().unwrap().remove("tokenRef");
                }
                item["endpoint"] = json!(endpoint);
                item["enabled"] = json!(
                    args["enabled"]
                        .as_bool()
                        .unwrap_or(item["enabled"] != false)
                );
                if !secrets::mcp_endpoint(&item) {
                    return Err(Error::invalid(
                        "Expected an HTTP(S) MCP endpoint without credentials",
                    ));
                }
            } else {
                item["endpoint"] = json!(review::field(args, "content")?);
            }
        }
        data["after"] = if remove { Value::Null } else { visible(&item) };
        let list = settings
            .as_object_mut()
            .unwrap()
            .entry("services")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| Error::invalid("Invalid services"))?;
        let index = list.iter().position(|s| {
            s["kind"] == kind && s["env"].as_str() == env.as_deref() && s["name"] == name
        });
        match (index, remove) {
            (Some(i), true) => {
                list.remove(i);
            }
            (Some(i), false) => list[i] = item,
            (None, _) => list.push(item),
        }
    }
    layers::validate(&settings)?;
    secrets::mcp(db, &settings)?;
    if let Some(expected) = approved {
        if data != *expected {
            return Err(Error::conflict());
        }
    } else if ask {
        return review::submit(db, id, run, data);
    }
    settings["revision"] = json!(revision(&settings)? + 1);
    db.execute("UPDATE settings SET data=? WHERE id=1", [settings])?;
    secrets::prune(db)?;
    Ok(json!({"status":"applied","message":"Changes apply on the next run."}))
}

pub fn approve(db: &Connection, id: Uuid, run: Uuid, data: &Value) -> Result<()> {
    let after = &data["after"];
    let args = json!({"scope":data["scope"],"name":data["name"],"operation":if after.is_null(){"delete"}else{"save"},"content":if after.is_string(){after}else{&after["endpoint"]},"endpoint":after["endpoint"],"enabled":after["enabled"]});
    prepare(
        db,
        id,
        review::field(data, "action")?,
        &args,
        Some(data),
        run,
    )?;
    Ok(())
}

pub async fn call(app: &App, id: Uuid, run: Uuid, action: &str, args: Value) -> Result<Value> {
    let action = action.to_string();
    let result = app
        .db(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let result = prepare(&tx, id, &action, &args, None, run)?;
            tx.commit()?;
            Ok(result)
        })
        .await?;
    if result["status"] == "applied" {
        app.activity.send_replace(Uuid::new_v4());
    }
    Ok(result)
}
