use super::*;

#[tokio::test]
async fn prompt_changes_use_target_permissions_and_recheck_the_reviewed_value() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let run = Uuid::new_v4();
    let base = format!("sessions/{id}");
    request(
        &http,
        "PUT",
        &base,
        json!({"name":"agent","env":"a","repositories":[]}),
        200,
    )
    .await;
    request(&http,"PUT","settings",json!({"envs":[{"id":"a"}],"instructions":"original","promptPermissions":{"edit_instructions":"deny","manage_skill":"allow"},"layers":{"a":{"promptPermissions":{"edit_instructions":"ask","manage_mcp":"allow"}}}}),200).await;
    app.start(
        id,
        run,
        json!({"type":"user","model":"test","level":"low","text":"update"}),
    )
    .await
    .unwrap();
    let call = async |action: &str, args: Value| prompts::call(&app, id, run, action, args).await;
    assert_eq!(
        call("edit_instructions", json!({"scope":"global","content":"x"}))
            .await
            .unwrap_err()
            .0,
        StatusCode::FORBIDDEN
    );
    let edit = json!({"scope":"environment","content":"local"});
    let pending = call("edit_instructions", edit.clone()).await.unwrap();
    let stale = call("edit_instructions", edit).await.unwrap();
    assert_eq!(pending["status"], "pending");
    let approve = async |item: Value, status| {
        request(
            &http,
            "PUT",
            &format!("{base}/review/{}", item["id"].as_str().unwrap()),
            json!({"decision":"approve"}),
            status,
        )
        .await
    };
    approve(pending, 200).await;
    approve(stale, 409).await;
    let skills = json!({"scope":"global","name":"test","content":"skill","operation":"save"});
    assert_eq!(
        call("manage_skill", skills).await.unwrap()["status"],
        "applied"
    );
    let mcp = json!({"scope":"environment","name":"server","operation":"save","endpoint":"https://example.org/mcp","tokenRef":"injected"});
    call("manage_mcp", mcp).await.unwrap();
    let saved = request(&http, "GET", "workspace", Value::Null, 200).await;
    assert_eq!(saved["settings"]["layers"]["a"]["instructions"], "local");
    assert_eq!(saved["settings"]["instructions"], "original");
    assert!(!saved.to_string().contains("injected"));
    assert_eq!(saved["settings"]["services"].as_array().unwrap().len(), 2);
    for (action, name, scope) in [
        ("manage_mcp", "server", "environment"),
        ("manage_skill", "test", "global"),
    ] {
        call(
            action,
            json!({"scope":scope,"operation":"delete","name":name}),
        )
        .await
        .unwrap();
    }
    assert_eq!(
        request(&http, "GET", "workspace", Value::Null, 200).await["settings"]["services"],
        json!([])
    );
    let feedback: Value = app
        .db(|db| Ok(db.query_row("SELECT prompt FROM steering", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert!(feedback["text"].as_str().unwrap().contains("Approved"));
}
