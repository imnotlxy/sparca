use super::*;
use std::collections::HashSet;

pub fn for_session(db: &Connection, id: Uuid) -> Result<(Value, String)> {
    Ok(db.query_row(
        "SELECT settings.data, sessions.data->>'env' FROM settings JOIN sessions ON sessions.id=? WHERE settings.id=1",
        [id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

pub fn resolve(mut settings: Value, env: &str) -> Value {
    let layer = &settings["layers"][env];
    let instructions = [&settings["instructions"], &layer["instructions"]]
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    settings["instructions"] = json!(instructions);
    if let Some(services) = settings.get_mut("services").and_then(Value::as_array_mut) {
        let key = |s: &Value| (s["kind"].clone(), s["name"].clone());
        let local: HashSet<_> = services
            .iter()
            .filter(|s| s["env"] == env && s["name"].is_string())
            .map(key)
            .collect();
        services
            .retain(|s| s["env"] == env || (s.get("env").is_none() && !local.contains(&key(s))));
    }
    settings
}

pub fn validate(settings: &Value) -> Result<()> {
    let mut skills = HashSet::new();
    let environments: HashSet<_> = settings["envs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["id"].as_str())
        .chain(["host"])
        .collect();
    for service in settings["services"].as_array().into_iter().flatten() {
        if let Some(env) = service.get("env")
            && (!matches!(service["kind"].as_str(), Some("skill" | "mcp"))
                || !env.as_str().is_some_and(|id| environments.contains(id)))
        {
            return Err(Error::invalid("Invalid service environment"));
        }
        if service["kind"] != "skill" {
            continue;
        }
        let name = service["name"].as_str().unwrap_or_default();
        if name.is_empty()
            || name.len() > 255
            || name.contains(['/', '\\', '\0'])
            || matches!(name, "." | ".." | "environment-authoring")
            || !skills.insert((&service["env"], name))
            || !service["endpoint"].is_string()
        {
            return Err(Error::invalid(
                "Expected a unique skill directory name and SKILL.md",
            ));
        }
    }
    Ok(())
}
