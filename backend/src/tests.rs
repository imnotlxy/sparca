use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use tempfile::tempdir;
mod prompt_changes;
use tower::ServiceExt;

#[test]
fn git_identity_is_required_and_sets_author_and_committer() {
    for identity in [
        Value::Null,
        json!({"name":"  ","email":"dev@example.org"}),
        json!({"name":"Dev","email":""}),
        json!({"name":"Dev\ncommand","email":"dev@example.org"}),
        json!({"name":"Dev","email":"invalid"}),
    ] {
        assert!(runs::git_config(&identity).is_err());
    }
    let dir = tempdir().unwrap();
    let config = runs::git_variables(
        runs::git_config(&json!({"name":"李 O'Neil","email":"dev+git@example.org"})).unwrap(),
    );
    for role in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        let output = std::process::Command::new("git")
            .current_dir(dir.path())
            .env_clear()
            .env("HOME", dir.path())
            .envs(
                config
                    .iter()
                    .map(|v| (v["key"].as_str().unwrap(), v["value"].as_str().unwrap())),
            )
            .args(["var", role])
            .output()
            .unwrap();
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .starts_with("李 O'Neil <dev+git@example.org> ")
        );
    }
}

fn test_app(home: &std::path::Path) -> App {
    let app = App::open(home).unwrap();
    app.connect()
        .unwrap()
        .execute(
            "INSERT OR IGNORE INTO clients(id,name,digest) VALUES(?,?,?)",
            params![Uuid::nil().to_string(), "Test", clients::digest("test")],
        )
        .unwrap();
    app
}

async fn exchange(http: &Router, code: &str, status: u16) -> String {
    let req = Request::post("/api/pair")
        .header("content-type", "application/json")
        .header("origin", "https://sparca.example")
        .body(Body::from(json!({"code":code,"name":"Phone"}).to_string()))
        .unwrap();
    let res = http.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), status);
    if status != 200 {
        assert!(!res.headers().contains_key("set-cookie"));
        return String::new();
    }
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    for flag in ["HttpOnly", "SameSite=Strict", "Secure", "Max-Age="] {
        assert!(cookie.contains(flag));
    }
    cookie.split(';').next().unwrap().to_owned()
}

#[tokio::test]
async fn cli_pairing_preserves_active_runs_and_cookie_requests_require_same_origin() {
    let dir = tempdir().unwrap();
    let app = App::open(dir.path()).unwrap();
    let db = app.connect().unwrap();
    db.execute_batch(
        "INSERT INTO sessions(id,data) VALUES('s','{}');
        INSERT INTO runs(id,session,status) VALUES('r','s','running');",
    )
    .unwrap();
    let code = clients::generate(&mut db::initialize(dir.path()).unwrap()).unwrap();
    let http = router(app);
    let cookie = exchange(&http, &code, 200).await;
    assert!(
        db.prepare("SELECT 1 FROM runs WHERE status='running'")
            .unwrap()
            .exists([])
            .unwrap()
    );
    for (req, expected) in [
        (
            Request::post("/api/clients/code").header("authorization", "Bearer test"),
            401,
        ),
        (
            Request::post("/api/clients/code").header("cookie", &cookie),
            403,
        ),
        (
            Request::get("/api/auth")
                .header("cookie", &cookie)
                .header("host", "sparca.example")
                .header("origin", "https://other.example"),
            403,
        ),
    ] {
        let req = req.body(Body::empty()).unwrap();
        assert_eq!(http.clone().oneshot(req).await.unwrap().status(), expected);
    }
}

#[tokio::test]
async fn pairing_is_single_use_and_clients_are_independently_revocable() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let code = request(&http, "POST", "clients/code", Value::Null, 200).await;
    let code = code["code"].as_str().unwrap();
    let cookie = exchange(&http, code, 200).await;
    exchange(&http, code, 401).await;
    let http = router(App::open(dir.path()).unwrap());
    let list = async |status| {
        let req = Request::get("/api/clients")
            .header("cookie", &cookie)
            .header("x-sparca", "1")
            .body(Body::empty())
            .unwrap();
        let res = http.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), status);
        serde_json::from_slice::<Value>(&to_bytes(res.into_body(), usize::MAX).await.unwrap())
            .unwrap()
    };
    let clients = list(200).await;
    let phone = clients
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["current"] == true)
        .unwrap();
    assert_eq!(phone["name"], "Phone");
    assert!(phone.get("digest").is_none());
    let path = format!("clients/{}", phone["id"].as_str().unwrap());
    request(&http, "PUT", &path, json!({"name":"  "}), 400).await;
    request(&http, "PUT", &path, json!({"name":"Tablet"}), 200).await;
    assert!(
        list(200)
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "Tablet")
    );
    request(&http, "DELETE", &path, Value::Null, 200).await;
    list(401).await;
    assert_eq!(
        request(&http, "GET", "clients", Value::Null, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut db = app.connect().unwrap();
    let expired = clients::generate(&mut db).unwrap();
    db.execute("UPDATE pairing_codes SET expires=unixepoch()", [])
        .unwrap();
    exchange(&http, &expired, 401).await;
}

#[test]
fn session_branches_preserve_paths_and_reuse_setup() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let settings = json!({"envs":[{"id":"dev","runner":"local","image":"alpine","script":"apk add git","repositories":[
        {"url":"https://example.org/a/app.git","branch":"main"},
        {"url":"https://example.org/b/app","branch":"release"},
        {"url":"https://example.org/c/other","directory":"app-2","branch":""}
    ]}]});
    let mut pinned = environment::pin(
        &json!({"env":"dev","branches":{"app":"feature","app-3":""}}),
        &settings,
    )
    .unwrap();
    assert_eq!(pinned["repositories"][0]["directory"], "app");
    assert_eq!(pinned["repositories"][1]["directory"], "app-3");
    assert_eq!(pinned["repositories"][0]["branch"], "feature");
    assert_eq!(pinned["repositories"][1]["branch"], "release");
    let image = environment::image_name(&app, &settings["envs"][0]);
    pinned["afterCheckout"] = json!("echo ready");
    assert_eq!(image, environment::image_name(&app, &pinned));
    pinned["variables"] = json!({"BUILD_MODE":"debug"});
    assert_ne!(image, environment::image_name(&app, &pinned));
}

#[test]
fn containers_keep_host_groups_only_on_devices_that_opt_in() {
    let settings = json!({"keepGroups":true,
    "services":[
        {"kind":"runners","id":"gpu","device":"d1","keepGroups":true},
        {"kind":"runners","id":"plain","device":"d2"}
    ],
    "envs":[
        {"id":"local","runner":"local","image":"alpine"},
        {"id":"gpu","runner":"gpu","image":"alpine"},
        {"id":"plain","runner":"plain","image":"alpine"}
    ]});
    let options = |env: &str, settings: &Value| {
        environment::device_options(&environment::pin(&json!({"env":env}), settings).unwrap())
    };
    let keep = ["--group-add", "keep-groups"];
    assert_eq!(options("local", &settings), keep);
    assert_eq!(options("gpu", &settings), keep);
    assert!(options("plain", &settings).is_empty());
    assert!(options("local", &json!({"envs":settings["envs"]})).is_empty());
}

#[tokio::test]
#[ignore = "requires rootless Podman with a Btrfs volume store"]
async fn environment_trial_and_cache_lifecycle() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let mut env = default_environment();
    env["id"] = json!(Uuid::new_v4());
    env["variables"] = json!({"FLAG":"hello world"});
    env["script"] = json!(format!(
        "echo start; echo \"$TOKEN\"\n#{}\n{}",
        "x".repeat(150_000),
        r#"test "$PWD" = /; test ! -e /cache; test ! -e /workspace; printf '%s' "$FLAG" >/installed; head -c 65536 /dev/zero | tr '\0' x; echo end"#
    ));
    env["afterCheckout"] = json!(
        r#"test "$PWD" = /workspace; test "$(cat /installed)" = "$FLAG"; echo trial >/cache/tag"#
    );
    env["repositories"] = json!([]);
    let engine = devices::Engine::connect(&app, &env).await.unwrap();
    let name = format!("sparca-{}", Uuid::new_v4());
    let net = network::Network::start(&engine, &name, &env, &[])
        .await
        .unwrap();
    let credentials = [json!({"key":"TOKEN","value":"private-test-credential"})];
    let runtime = environment::Runtime {
        app: &app,
        engine: &engine,
        network: &net,
        variables: &credentials,
        git: &[],
        redact: &credentials,
    };
    let mut tested = None;
    let store = cache::Store::open(&app, &engine, &env).await.unwrap();
    let result = async {
        let log = runtime
            .call(&name, &env, &mut tested, "test_environment", &json!({}))
            .await?;
        let setup = log["setup"].as_str().unwrap();
        assert!(setup.contains("start\n[redacted]"));
        assert!(setup.ends_with("end\n"));
        let image = environment::image_name(&app, &env);
        let inspect = engine.run(&["image", "inspect", &image]).await?;
        assert!(!inspect.contains("private-test-credential"));
        let proposal = runtime
            .call(&name, &env, &mut tested, "propose_environment", &json!({}))
            .await?;
        let snapshot = proposal["snapshot"].as_str().unwrap();
        let source = cache::key(&env);
        store.run(&engine, "copy", &source, snapshot).await?;
        let log = runtime.create(&name, &env).await?;
        assert!(log.contains("Reused"));
        engine.run(&["start", &name]).await?;
        assert_eq!(
            engine.run(&["exec", &name, "cat", "/cache/tag"]).await?,
            "trial"
        );
        engine
            .run(&["exec", &name, "sh", "-ec", "echo private >/cache/tag"])
            .await?;
        assert_eq!(
            engine
                .run(&["exec", &format!("{name}-trial"), "cat", "/cache/tag"])
                .await?,
            "trial"
        );
        engine.run(&["stop", "-t", "0", &name]).await?;
        store.run(&engine, "publish", &name, "").await?;
        store.run(&engine, "clear", "", "").await?;
        store.run(&engine, "publish", &name, "").await?;
        store.run(&engine, "copy", &source, snapshot).await?;
        engine.run(&["rm", "-fv", &name]).await?;
        runtime.create(&name, &env).await?;
        engine.run(&["start", &name]).await?;
        engine
            .run(&["exec", &name, "test", "!", "-e", "/cache/tag"])
            .await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    network::stop(&engine, &name, &env, true).await.unwrap();
    for workspace in [&name, &format!("{name}-trial")] {
        store.run(&engine, "discard", workspace, "").await.unwrap();
    }
    environment::collect(&app).await.unwrap();
    engine
        .run(&["volume", "rm", &format!("sparca-cache-{}", app.namespace)])
        .await
        .unwrap();
    result.unwrap();
}

#[tokio::test]
async fn host_is_builtin_and_cannot_attach_repositories_or_use_drafts() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app);
    let route = format!("sessions/{}", Uuid::new_v4());
    let session = json!({"name":"Maintenance","env":"host","repositories":[]});
    let repositories = json!([{"url":"https://example.org/team/repo.git"}]);
    let mut env = default_environment();
    env["id"] = json!("host");
    request(&http, "PUT", "settings", json!({"envs":[env]}), 400).await;
    for (key, value) in [
        ("draft", default_environment()),
        ("repositories", repositories),
        ("branches", json!({"repo":"main"})),
    ] {
        let mut invalid = session.clone();
        invalid[key] = value;
        request(&http, "PUT", &route, invalid.clone(), 400).await;
        assert!(environment::pin(&invalid, &json!({})).is_err());
    }
    request(&http, "PUT", &route, session.clone(), 200).await;
    let pinned = environment::pin(&session, &json!({})).unwrap();
    assert_eq!(pinned["id"], "host");
    assert_eq!(pinned["repositories"], json!([]));
    assert!(pinned.get("image").is_none());
}

#[tokio::test]
async fn environments_own_checkout_directories() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let mut env = default_environment();
    env["repositories"] = json!([
        {"url":"https://example.org/team/repo.git","branch":"main"},
        {"url":"https://example.org/team/repo.git","branch":"dev","directory":"other"}
    ]);
    for name in ["..", "x/y", "/tmp", "uploads", "bad\nname", ""] {
        env["repositories"][1]["directory"] = json!(name);
        request(&http, "PUT", "settings", json!({"envs":[env]}), 400).await;
    }
    env["repositories"][1]["directory"] = json!("other");
    let settings = request(&http, "PUT", "settings", json!({"envs":[env]}), 200).await;
    assert_eq!(settings["envs"][0]["repositories"][0]["directory"], "repo");
    request(
        &http,
        "PUT",
        &format!("sessions/{id}"),
        json!({"name":"test","env":"default","repositories":env["repositories"]}),
        400,
    )
    .await;
}

#[tokio::test]
async fn agents_share_a_workspace_but_keep_separate_turns_and_route_results() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let root = Uuid::new_v4();
    let parent_run = Uuid::new_v4();
    let path = format!("sessions/{root}");
    request(
        &http,
        "PUT",
        &path,
        json!({"name":"Lead","env":"default","repositories":[]}),
        200,
    )
    .await;
    app.start(
        root,
        parent_run,
        json!({"type":"user","model":"test","level":"low","text":"private"}),
    )
    .await
    .unwrap();
    let delegate = |name: &str| {
        agents::call(
            &app,
            root,
            parent_run,
            "delegate_task",
            json!({"name":name,"task":"inspect"}),
        )
    };
    let a = delegate("Reviewer").await.unwrap();
    let b = delegate("Tester").await.unwrap();
    let child: Uuid = serde_json::from_value(a["agentId"].clone()).unwrap();
    let task: Uuid = serde_json::from_value(a["taskId"].clone()).unwrap();
    let prompt: Value = app
        .db(move |db| {
            Ok(db.query_row(
                "SELECT prompt FROM steering WHERE session=?",
                [child.to_string()],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(prompt["text"], "inspect");
    assert_eq!(prompt["model"], "test");
    app.start(child, task, prompt).await.unwrap();
    let message = agents::call(
        &app,
        child,
        task,
        "agent_send",
        json!({"agentId":b["agentId"],"message":"check this"}),
    )
    .await
    .unwrap();
    let receipt = json!({"taskId":message["taskId"]});
    assert!(
        agents::call(&app, root, parent_run, "task_cancel", receipt.clone())
            .await
            .is_err()
    );
    assert_eq!(
        agents::call(&app, child, task, "task_status", receipt.clone())
            .await
            .unwrap()["status"],
        "queued"
    );
    assert_eq!(
        agents::call(&app, child, task, "task_cancel", receipt)
            .await
            .unwrap()["status"],
        "cancelled"
    );
    assert!(
        agents::call(
            &app,
            child,
            task,
            "agent_send",
            json!({"agentId":Uuid::new_v4(),"message":"no"})
        )
        .await
        .is_err()
    );
    app.db(move |db| {
        db.execute("INSERT INTO workspaces(name,session,environment,needs_stop,idle_since) VALUES('team',?,?,0,0)",params![root.to_string(),default_environment()])?;
        Ok(())
    }).await.unwrap();
    app.finish(parent_run, "done", None).await.unwrap();
    let idle = || {
        app.db(|db| {
            Ok(db.query_row(
                "SELECT idle_since FROM workspaces WHERE name='team'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
    };
    assert_eq!(idle().await.unwrap(), 0);
    request(&http, "DELETE", &path, Value::Null, 409).await;
    app.append(task, json!({"type":"delta","text":"checked"}))
        .await
        .unwrap();
    app.finish(task, "done", None).await.unwrap();
    assert!(idle().await.unwrap() > 0);
    let reply: Value = app
        .db(move |db| {
            Ok(db.query_row(
                "SELECT prompt FROM steering WHERE session=?",
                [root.to_string()],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(reply["sender"]["id"], json!(child));
    assert_eq!(reply["text"], "checked");
    app.db(|db| {
        db.execute("DELETE FROM workspaces WHERE name='team'", [])?;
        Ok(())
    })
    .await
    .unwrap();
    request(&http, "DELETE", &path, Value::Null, 200).await;
    assert_eq!(
        request(&http, "GET", "workspace", Value::Null, 200).await["sessions"],
        json!([])
    );
}

#[tokio::test]
async fn container_expiry_tracks_idle_time_and_respects_active_runs_and_settings() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    request(
        &http,
        "PUT",
        &format!("sessions/{id}"),
        json!({"name":"ttl","env":"default","repositories":[]}),
        200,
    )
    .await;
    app.db(move |db| {
        db.execute("INSERT INTO workspaces(name,session,environment,needs_stop,idle_since) VALUES('test',?,'{}',0,unixepoch()-6*86400)",[id.to_string()])?;
        Ok(())
    }).await.unwrap();
    let expired = || app.db(|db| Ok(db.prepare("SELECT 1 FROM expired_workspaces")?.exists([])?));
    assert!(!expired().await.unwrap());
    let age = || {
        app.db(|db| {
            db.execute("UPDATE workspaces SET idle_since=unixepoch()-7*86400", [])?;
            Ok(())
        })
    };
    age().await.unwrap();
    assert!(expired().await.unwrap());
    let run = Uuid::new_v4();
    app.start(id, run, json!({"type":"user","text":"continue"}))
        .await
        .unwrap();
    assert!(!expired().await.unwrap());
    app.finish(run, "done", None).await.unwrap();
    assert!(!expired().await.unwrap());
    age().await.unwrap();
    request(
        &http,
        "PUT",
        "settings",
        json!({"containerTtlDays":-1}),
        400,
    )
    .await;
    let mut settings = request(&http, "PUT", "settings", json!({"containerTtlDays":0}), 200).await;
    assert!(!expired().await.unwrap());
    settings["containerTtlDays"] = json!(1);
    request(&http, "PUT", "settings", settings, 200).await;
    assert!(expired().await.unwrap());
}

#[tokio::test]
async fn forge_review_survives_restart_and_queues_feedback_once() {
    let dir = tempdir().unwrap();
    let open = || test_app(dir.path());
    let app = open();
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let run = Uuid::new_v4();
    request(
        &http,
        "PUT",
        &format!("sessions/{id}"),
        json!({"name":"review","env":"default","repositories":[]}),
        200,
    )
    .await;
    let settings = json!({"services":[{"kind":"forge","id":"test","endpoint":"https://example.org","login":"agent","permissions":{"create_issue":"ask","push":"allow"},"environmentPermissions":{"default":{"create_issue":"deny"}},"overrides":{"owner/project":{"create_issue":"ask"}}}]});
    let mut saved = request(&http, "PUT", "settings", settings, 200).await;
    app.db(|db| {
        db.execute(
            "INSERT INTO forges VALUES('test','https://example.org','agent','secret')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let prompt = json!({"type":"user","model":"test","level":"low","files":[],"text":"publish"});
    app.start(id, run, prompt.clone()).await.unwrap();
    let issue = |repo: &str| json!({"forge":"test","repo":repo,"title":"Bug","body":"Steps"});
    assert_eq!(
        review::call(&app, id, run, "create_issue", issue("owner/else"))
            .await
            .unwrap_err()
            .0,
        StatusCode::FORBIDDEN
    );
    assert!(
        review::call(&app, id, run, "create_issue", issue("owner/../project"))
            .await
            .is_err()
    );
    let pending = review::call(&app, id, run, "create_issue", issue("Owner/Project"))
        .await
        .unwrap();
    assert_eq!(pending["status"], "pending");
    let app = open();
    let http = router(app.clone());
    let path = format!("sessions/{id}/review");
    let list = request(&http, "GET", &path, Value::Null, 200).await;
    assert_eq!(list["pending"][0]["body"], "Steps");
    assert!(!list.to_string().contains("secret"));
    let decision = format!("{path}/{}", pending["id"].as_str().unwrap());
    saved["services"][0]["overrides"] = json!({});
    request(&http, "PUT", "settings", saved, 200).await;
    request(&http, "PUT", &decision, json!({"decision":"approve"}), 403).await;
    let active = Uuid::new_v4();
    app.start(id, active, prompt).await.unwrap();
    let feedback = json!({"decision":"revise","feedback":"Include logs"});
    request(&http, "PUT", &decision, feedback.clone(), 200).await;
    request(&http, "PUT", &decision, feedback, 409).await;
    app.db(move |db| {
        assert!(
            db.prepare("SELECT 1 FROM runs WHERE id=? AND status='running'")?
                .exists([active.to_string()])?
        );
        let queued: Value = db.query_row("SELECT prompt FROM steering", [], |r| r.get(0))?;
        assert!(queued["text"].as_str().unwrap().contains("Include logs"));
        assert_eq!(queued["model"], "test");
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn layers_combine_only_the_current_environments_tools_and_instructions() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let settings = json!({
        "envs":[{"id":"a"},{"id":"b"}],
        "instructions":"all",
        "layers":{"a":{"instructions":"specific"}},
        "services":[
            {"kind":"skill","name":"common","endpoint":"global"},
            {"kind":"skill","name":"local","env":"b","endpoint":"other"},
            {"kind":"skill","name":"local","env":"a","endpoint":"selected"},
            {"kind":"mcp","enabled":true,"endpoint":"https://global.org"},
            {"kind":"mcp","env":"a","enabled":true,"endpoint":"https://selected.org"},
            {"kind":"mcp","env":"b","enabled":true,"endpoint":"https://other.org"}
        ]
    });
    let mut saved = request(&http, "PUT", "settings", settings, 200).await;
    let a = layers::resolve(saved.clone(), "a");
    assert_eq!(a["instructions"], "all\n\nspecific");
    assert_eq!(a["services"][0]["endpoint"], "global");
    assert_eq!(a["services"][1]["endpoint"], "selected");
    assert_eq!(a["services"].as_array().unwrap().len(), 4);
    let mcp = app.db(move |db| secrets::mcp(db, &a)).await.unwrap();
    assert_eq!(mcp[0]["endpoint"], "https://global.org");
    assert_eq!(mcp[1]["endpoint"], "https://selected.org");
    assert_eq!(layers::resolve(saved.clone(), "b")["instructions"], "all");
    saved["services"][0]["name"] = json!("local");
    let mut saved = request(&http, "PUT", "settings", saved, 200).await;
    let a = layers::resolve(saved.clone(), "a");
    assert_eq!(a["services"][0]["endpoint"], "selected");
    assert_eq!(a["services"].as_array().unwrap().len(), 3);
    saved["services"][0]["env"] = json!("a");
    request(&http, "PUT", "settings", saved, 400).await;
}

#[tokio::test]
async fn credentials_are_write_only_and_bound_to_their_destination() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let secret = json!({"kind":"header","host":"API.example.org","key":"Authorization","value":"private-credential"});
    let reference = request(&http, "PUT", "secrets", secret.clone(), 200).await;
    assert!(reference.get("value").is_none());
    let settings = |credential: Value| json!({"envs":[{"id":"test","credentials":[credential]}]});
    request(&http, "PUT", "settings", settings(secret), 400).await;
    let mut redirected = reference.clone();
    redirected["host"] = json!("other.example.org");
    request(&http, "PUT", "settings", settings(redirected), 400).await;
    request(&http, "PUT", "settings", settings(reference.clone()), 200).await;
    let data = request(&http, "GET", "workspace", Value::Null, 200).await;
    assert!(!data.to_string().contains("private-credential"));
    let env = data["settings"]["envs"][0].clone();
    let value = app.db(move |db| secrets::resolve(db, &env)).await.unwrap();
    assert_eq!(value[0]["value"], "private-credential");
    request(
        &http,
        "PUT",
        "settings",
        json!({"revision":1,"envs":[]}),
        200,
    )
    .await;
    request(&http, "PUT", "settings", settings(reference), 400).await;
}

#[test]
fn upgrading_disables_stdio_without_disrupting_http_mcp() {
    let dir = tempdir().unwrap();
    let db = db::initialize(dir.path()).unwrap();
    let mut settings = json!({"services":[
        {"kind":"mcp","enabled":true,"endpoint":"npx example"},
        {"kind":"mcp","enabled":true,"endpoint":"https://example.org/mcp"}
    ]});
    db.execute("UPDATE settings SET data=?", [&settings])
        .unwrap();
    db.pragma_update(None, "user_version", 15).unwrap();
    drop(db);
    let db = db::initialize(dir.path()).unwrap();
    let saved: Value = db
        .query_row("SELECT data FROM settings", [], |r| r.get(0))
        .unwrap();
    settings["services"][0]["enabled"] = json!(false);
    assert_eq!(saved, settings);
    assert_eq!(
        secrets::mcp(&db, &saved).unwrap(),
        [saved["services"][1].clone()]
    );
}

#[tokio::test]
async fn worker_idle_minutes_are_independent_of_container_deletion() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    assert_eq!(*app.idle_minutes.borrow(), 30);
    request(&http, "PUT", "settings", json!({"idleMinutes":-1}), 400).await;
    request(
        &http,
        "PUT",
        "settings",
        json!({"idleMinutes":0,"containerTtlDays":7}),
        200,
    )
    .await;
    assert_eq!(*app.idle_minutes.borrow(), 0);
    assert_eq!(*test_app(dir.path()).idle_minutes.borrow(), 0);
}

#[tokio::test]
async fn mcp_only_accepts_http_endpoints_without_embedded_credentials() {
    let dir = tempdir().unwrap();
    let http = router(test_app(dir.path()));
    for (endpoint, status) in [
        ("npx example", 400),
        ("file:///tmp/server", 400),
        ("https://user:password@example.org", 400),
        ("http://user:password@example.org", 400),
        ("http://localhost:3000/mcp", 200),
    ] {
        let secret = json!({"kind":"mcp","host":endpoint,"key":"tools","value":"api-key"});
        let reference = request(&http, "PUT", "secrets", secret, status).await;
        let config = json!({"services":[{
            "id":"tools","kind":"mcp","enabled":true,"endpoint":endpoint,
            "tokenRef":reference["ref"],"tokenHeader":"x-api-key"
        }]});
        request(&http, "PUT", "settings", config, status).await;
    }
}

#[tokio::test]
async fn mcp_tokens_survive_disable_and_restart_but_cannot_be_retargeted() {
    let dir = tempdir().unwrap();
    let http = router(test_app(dir.path()));
    let endpoint = "https://example.org/MCP";
    let secret = json!({"kind":"mcp","host":endpoint,"key":"tools","value":"private-token"});
    let reference = request(&http, "PUT", "secrets", secret, 200).await;
    let mut config = json!({"services":[{"id":"tools","kind":"mcp","enabled":false,"endpoint":endpoint,"tokenRef":reference["ref"]}]});
    config["services"][0]["token"] = json!("private-token");
    request(&http, "PUT", "settings", config.clone(), 400).await;
    config["services"][0]
        .as_object_mut()
        .unwrap()
        .remove("token");
    request(&http, "PUT", "settings", config, 200).await;
    drop(http);
    let app = test_app(dir.path());
    let http = router(app.clone());
    let mut saved = request(&http, "GET", "workspace", Value::Null, 200).await["settings"].take();
    assert!(!saved.to_string().contains("private-token"));
    saved["services"][0]["enabled"] = json!(true);
    saved["services"][0]["endpoint"] = json!("https://example.org/mcp");
    request(&http, "PUT", "settings", saved.clone(), 400).await;
    saved["services"][0]["endpoint"] = json!(endpoint);
    let enabled = request(&http, "PUT", "settings", saved, 200).await;
    let services = app.db(move |db| secrets::mcp(db, &enabled)).await.unwrap();
    assert_eq!(services[0]["token"], "private-token");
}

#[tokio::test]
#[ignore = "requires a Git platform and a readable repository"]
async fn connected_forge_lists_default_branch_until_revoked() {
    let dir = tempdir().unwrap();
    let endpoint = env::var("TEST_FORGE_URL").unwrap();
    let repo = env::var("TEST_FORGE_REPO").unwrap();
    let token = std::fs::read_to_string(env::var("TEST_FORGE_TOKEN_FILE").unwrap()).unwrap();
    let token = token.trim();
    let path = if endpoint == "https://github.com" {
        "forges/github"
    } else {
        "forges/test"
    };
    let open = || router(test_app(dir.path()));
    let profile = request(
        &open(),
        "PUT",
        path,
        json!({"endpoint":endpoint,"token":token}),
        200,
    )
    .await;
    let app = test_app(dir.path());
    let http = router(app.clone());
    let catalog = request(&http, "GET", path, Value::Null, 200).await;
    assert_eq!(catalog["login"], profile["login"]);
    let selected = catalog["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == repo)
        .unwrap();
    let branches = request(
        &http,
        "GET",
        &format!("{path}?repo={repo}"),
        Value::Null,
        200,
    )
    .await;
    assert!(
        branches["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"] == selected["branch"]
                && b["commit"].as_str().is_some_and(|sha| sha.len() >= 40))
    );
    let branch = selected["branch"].clone();
    for result in [
        profile,
        catalog,
        branches,
        request(&http, "GET", "workspace", Value::Null, 200).await,
    ] {
        assert!(!result.to_string().contains(token))
    }
    let id = Uuid::new_v4();
    let url = format!("{endpoint}/{repo}");
    let forge = path.split('/').next_back().unwrap();
    let session = format!("sessions/{id}");
    let repos = json!([{"url":url,"branch":branch,"forge":forge}]);
    request(
        &http,
        "PUT",
        &session,
        json!({"name":"checkout","env":"default","repositories":[]}),
        200,
    )
    .await;
    let engine = devices::Engine::connect(&app, &json!({"runner":"local"}))
        .await
        .unwrap();
    let name = format!("sparca-test-{id}");
    engine
        .run(&[
            "run",
            "--privileged",
            "--rm",
            "-d",
            "--timeout",
            "90",
            "--network",
            "none",
            "--name",
            &name,
            "-v",
            "/workspace",
            "docker.io/library/alpine:3.20",
            "sleep",
            "infinity",
        ])
        .await
        .unwrap();
    let run = Uuid::new_v4();
    let pinned = json!({"runner":"local","repositories":repos});
    let env = pinned.clone();
    let workspace = name.clone();
    app.db(move |db| {
        db.execute(
            "INSERT INTO workspaces(name,session,environment) VALUES(?,?,?)",
            params![workspace, id.to_string(), pinned],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    app.start(id, run, json!({"type":"user"})).await.unwrap();
    let ready = dir.path().join("ready");
    let attach = async || repositories::attach(&app, id, run, &engine, &name, &env, &ready).await;
    let checkout = attach().await.unwrap();
    let root = &checkout[0];
    for empty in [false, true] {
        std::fs::write(&ready, "").unwrap();
        engine
            .run(&["exec", &name, "rm", "-rf", root])
            .await
            .unwrap();
        if empty {
            engine.run(&["exec", &name, "mkdir", root]).await.unwrap();
        }
        assert_eq!(checkout, attach().await.unwrap());
        assert!(!ready.exists());
        engine
            .run(&["exec", "-w", root, &name, "test", "-d", ".git"])
            .await
            .unwrap();
    }
    engine
        .run(&[
            "exec",
            "-w",
            root,
            &name,
            "sh",
            "-ec",
            r#"test -d .git; test ! -f .git/shallow; echo saved > local-change
            head -c 550000 /dev/zero | tr '\0' x > sparca-large-diff
            echo end-of-patch >> sparca-large-diff"#,
        ])
        .await
        .unwrap();
    let diff = request(
        &http,
        "GET",
        &format!("{session}/git?history=false"),
        Value::Null,
        200,
    )
    .await;
    assert!(diff["diff"].as_str().unwrap().contains("end-of-patch"));
    assert_eq!(diff["history"], "");
    let history = request(
        &http,
        "GET",
        &format!("{session}/git?history=true"),
        Value::Null,
        200,
    )
    .await;
    assert!(!history["history"].as_str().unwrap().is_empty());
    assert_eq!(history["diff"], "");
    request(&http, "DELETE", path, Value::Null, 200).await;
    assert!(
        repositories::trial(&app, &engine, &name, &env)
            .await
            .is_err()
    );
    engine
        .run(&["exec", "-w", root, &name, "mv", ".git", ".git.saved"])
        .await
        .unwrap();
    assert_eq!(checkout, attach().await.unwrap());
    assert_eq!(
        engine
            .run(&["exec", "-w", root, &name, "cat", "local-change"])
            .await
            .unwrap(),
        "saved"
    );
    engine
        .run(&["exec", &name, "rm", "-rf", root])
        .await
        .unwrap();
    assert!(attach().await.is_err());
    engine.run(&["rm", "-ft", "0", &name]).await.unwrap();
    engine
        .run(&["volume", "rm", &format!("sparca-cache-{}", app.namespace)])
        .await
        .unwrap();
    assert!(
        !request(&http, "GET", &format!("{session}/events"), Value::Null, 200)
            .await
            .to_string()
            .contains(token)
    );
    request(&open(), "GET", path, Value::Null, 404).await;
}

#[tokio::test]
async fn usage_deduplicates_sessions_and_weights_cache_hits_by_tokens() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    request(
        &http,
        "PUT",
        &format!("sessions/{id}"),
        json!({"name":"test","env":"default","repositories":[]}),
        200,
    )
    .await;
    for (provider, input, hit, cost) in [
        ("A", 90, 10, Some(0.25)),
        ("A", 10, 190, Some(0.5)),
        ("B", 40, 0, None),
    ] {
        let run = Uuid::new_v4();
        app.start(id, run, json!({"type":"user"})).await.unwrap();
        app.append(run,json!({"type":"usage","input":input,"output":10,"provider":provider,"cacheRead":hit,"cacheWrite":0,"cost":cost,"context":20,"elapsed":500})).await.unwrap();
        if provider == "B" {
            app.append(run,json!({"type":"usage","purpose":"title","provider":"B","input":5,"output":3,"cacheRead":0,"cacheWrite":0,"cost":0.01})).await.unwrap();
        }
        app.finish(run, "done", None).await.unwrap();
    }
    let report = request(&http, "GET", "insights?days=7", Value::Null, 200).await;
    assert_eq!(report["count"], 1);
    assert_eq!(
        report["rows"][0],
        json!({"name":"A","input":300,"output":20,"count":1,"cache":66.7,"cost":0.75,"daily":{"6":1}})
    );
    assert!(report["rows"][1]["cost"].is_null());
    assert_eq!(report["rows"][1]["output"], 13);
    let metrics = request(
        &http,
        "GET",
        &format!("sessions/{id}/usage"),
        Value::Null,
        200,
    )
    .await;
    assert!(metrics["cost"].is_null());
    assert_eq!(metrics["tps"], 20.0);
    assert_eq!(metrics["context"], 20.0);
}

#[tokio::test]
async fn generated_titles_survive_pending_edits_and_respect_manual_names() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let path = format!("sessions/{id}");
    let mut session = request(
        &http,
        "PUT",
        &path,
        json!({"name":"New session","autoName":true,"env":"default","repositories":[]}),
        200,
    )
    .await;
    let run = Uuid::new_v4();
    app.start(
        id,
        run,
        json!({"type":"user","model":"provider/model","level":"high"}),
    )
    .await
    .unwrap();
    app.append(run, json!({"type":"session_name","name":"Fix checkout"}))
        .await
        .unwrap();
    let agents = request(&http, "GET", "agents", Value::Null, 200).await;
    assert_eq!(agents["names"][id.to_string()], "Fix checkout");
    assert_eq!(
        agents["lastModel"],
        json!({"model":"provider/model","level":"high"})
    );
    let cursor = format!("agents?since={}", agents["since"]);
    assert_eq!(
        request(&http, "GET", &cursor, Value::Null, 200).await["names"],
        json!({})
    );
    session["group"] = json!("work");
    let mut saved = request(&http, "PUT", &path, session, 200).await;
    assert_eq!(saved["name"], "Fix checkout");
    saved["name"] = json!("My title");
    saved["autoName"] = json!(false);
    request(&http, "PUT", &path, saved, 200).await;
    app.append(run, json!({"type":"session_name","name":"Late title"}))
        .await
        .unwrap();
    app.finish(run, "done", None).await.unwrap();
    assert_eq!(
        request(&http, "GET", "workspace", Value::Null, 200).await["sessions"][0]["name"],
        "My title"
    );
}

#[tokio::test]
async fn pending_messages_are_editable_until_claimed_and_steer_before_followups() {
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
        json!({"name":"test","env":"default","repositories":[]}),
        200,
    )
    .await;
    app.start(
        id,
        run,
        json!({"type":"user","text":"first","model":"active","level":"high"}),
    )
    .await
    .unwrap();
    let queue = Uuid::new_v4();
    let steer = Uuid::new_v4();
    let removed = Uuid::new_v4();
    let send = async |key: Uuid, mode: &str| {
        request(
            &http,
            "PUT",
            &format!("{base}/runs/{key}"),
            json!({"text":"original","model":"next","level":"low","mode":mode}),
            200,
        )
        .await
    };
    send(queue, "queue").await;
    send(steer, "steer").await;
    send(removed, "steer").await;
    request(
        &http,
        "DELETE",
        &format!("{base}/pending/{removed}"),
        Value::Null,
        200,
    )
    .await;
    let path = format!("{base}/pending/{steer}");
    request(&http, "PATCH", &path, json!({"text":"  "}), 400).await;
    request(&http, "PATCH", &path, json!({"text":"edited"}), 200).await;
    let pending = request(&http, "GET", "agents", Value::Null, 200).await["messages"].clone();
    assert_eq!(pending.as_array().unwrap().len(), 2);
    assert_eq!(pending[0]["text"], "edited");
    let message = runs::take_steer(&app, id, run).await.unwrap();
    assert_eq!(message["text"], "edited");
    assert_eq!(message["model"], "active");
    assert_eq!(message["level"], "high");
    send(steer, "steer").await;
    request(&http, "DELETE", &path, Value::Null, 409).await;
    assert_eq!(runs::take_steer(&app, id, run).await.unwrap(), Value::Null);
    let events = request(&http, "GET", &format!("{base}/events"), Value::Null, 200).await;
    assert_eq!(events[1]["run"], run.to_string());
    assert_eq!(events[1]["text"], "edited");
    app.finish(run, "done", None).await.unwrap();
    let prompt = app
        .db(move |db| {
            Ok(db.query_row(
                "SELECT prompt FROM steering WHERE id=?",
                [queue.to_string()],
                |r| r.get::<_, Value>(0),
            )?)
        })
        .await
        .unwrap();
    request(
        &http,
        "PATCH",
        &format!("{base}/pending/{queue}"),
        json!({"text":"later"}),
        200,
    )
    .await;
    assert!(!app.start(id, queue, prompt.clone()).await.unwrap());
    let mut edited = prompt;
    edited["text"] = json!("later");
    assert!(app.start(id, queue, edited).await.unwrap());
    assert_eq!(
        request(&http, "GET", "agents", Value::Null, 200).await["messages"],
        json!([])
    );
}

#[tokio::test]
async fn a_partial_history_page_includes_exports_since_the_last_user_message() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let run = Uuid::new_v4();
    let path = format!("sessions/{id}");
    request(
        &http,
        "PUT",
        &path,
        json!({"name":"test","env":"default","repositories":[]}),
        200,
    )
    .await;
    let prompt = json!({"type":"user","text":"start","model":"test","files":[{"id":"upload"}]});
    app.start(id, run, prompt.clone()).await.unwrap();
    let export = |id: &str| json!({"type":"result","name":"workspace_export","files":[{"id":id,"name":"report.pdf"}]});
    app.append(run, export("old")).await.unwrap();
    app.append(run, prompt).await.unwrap();
    app.append(run, export("first")).await.unwrap();
    app.append(run, export("second")).await.unwrap();
    app.db(move |db| {
        db.execute(
            "INSERT INTO events(session,run,data) SELECT ?,?,? FROM json_each(?)",
            params![
                id.to_string(),
                run.to_string(),
                json!({"type":"delta","text":"more"}),
                json!(vec![0; 100])
            ],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let page = request(&http, "GET", &format!("{path}/events"), Value::Null, 200).await;
    assert_eq!(
        page[0]["priorFiles"],
        json!([{"id":"first","name":"report.pdf"},{"id":"second","name":"report.pdf"}])
    );
    assert!(page[1].get("priorFiles").is_none());
    let after = page[0]["seq"].as_i64().unwrap() - 1;
    let tail = request(
        &http,
        "GET",
        &format!("{path}/events?after={after}"),
        Value::Null,
        200,
    )
    .await;
    assert!(tail[0].get("priorFiles").is_none());
}

#[tokio::test]
async fn replay_is_ordered_idempotent_and_stops_at_terminal_event() {
    let dir = tempdir().unwrap();
    let app = test_app(dir.path());
    let http = router(app.clone());
    let id = Uuid::new_v4();
    let run = Uuid::new_v4();
    let path = format!("sessions/{id}");
    request(
        &http,
        "PUT",
        &path,
        json!({"name":"test","env":"default","repositories":[]}),
        200,
    )
    .await;
    let prompt = json!({"type":"user","text":"hello","model":"gateway/claude-sonnet"});
    assert!(app.start(id, run, prompt.clone()).await.unwrap());
    assert!(!app.start(id, run, prompt.clone()).await.unwrap());
    assert_eq!(
        app.start(id, Uuid::new_v4(), prompt).await.unwrap_err().0,
        409
    );
    request(&http, "DELETE", &path, Value::Null, 409).await;
    let events = format!("{path}/events");
    let first = request(&http, "GET", &events, Value::Null, 200).await;
    let cursor = first[0]["seq"].as_i64().unwrap();
    let wait = format!("{events}?after={cursor}&wait=true");
    let (next, write) = tokio::join!(
        request(&http, "GET", &wait, Value::Null, 200),
        app.append(run, json!({"type":"delta","text":"Hi"}))
    );
    write.unwrap();
    assert_eq!(next[0]["text"], "Hi");
    assert_eq!(next[0]["model"], "gateway/claude-sonnet");
    app.finish(run, "cancelled", None).await.unwrap();
    assert!(
        app.append(run, json!({"type":"delta","text":"late"}))
            .await
            .is_err()
    );
    let replay = request(
        &http,
        "GET",
        &format!("{events}?after={cursor}"),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(replay.as_array().unwrap().len(), 2);
    assert_eq!(replay[1]["status"], "cancelled");
    let second = Uuid::new_v4();
    app.start(id, second, json!({"type":"user","model":"gateway/gpt-5"}))
        .await
        .unwrap();
    app.append(second, json!({"type":"delta","text":"Hello"}))
        .await
        .unwrap();
    app.finish(second, "done", None).await.unwrap();
    let both = request(&http, "GET", &events, Value::Null, 200).await;
    assert_eq!(both[1]["model"], "gateway/claude-sonnet");
    assert_eq!(both[4]["model"], "gateway/gpt-5");
    assert_eq!(
        request(
            &http,
            "GET",
            &format!("{events}?before={}", next[0]["seq"]),
            Value::Null,
            200
        )
        .await,
        first
    );
    request(&http, "DELETE", &path, Value::Null, 200).await;
    request(&http, "GET", &events, Value::Null, 404).await;
}

async fn request(app: &Router, method: &str, path: &str, data: Value, status: u16) -> Value {
    let req = Request::builder()
        .method(method)
        .uri(format!("/api/{path}"))
        .header("Cookie", "sparca=test")
        .header("X-Sparca", "1")
        .header("Content-Type", "application/json")
        .body(Body::from(data.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let actual = res.status().as_u16();
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status, actual, "{value}");
    value
}

#[tokio::test]
async fn workspace_requires_login_and_survives_restart() {
    let dir = tempdir().unwrap();
    let open = || router(test_app(dir.path()));
    let app = open();
    let req = Request::get("/api/workspace").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 401);
    let load = async |app: &Router| request(app, "GET", "workspace", Value::Null, 200).await;
    assert_eq!(load(&app).await["sessions"], json!([]));
    let id = Uuid::new_v4();
    let path = format!("sessions/{id}");
    let mut session = json!({"name":"session","env":"default","group":"","repositories":[]});
    let saved = request(&app, "PUT", &path, session.clone(), 200).await;
    assert_eq!(saved["id"], json!(id));
    session["name"] = json!("stale");
    request(&app, "PUT", &path, session, 409).await;
    let mut edited = saved;
    edited["archived"] = json!(true);
    edited["group"] = json!("project");
    let archived = request(&app, "PUT", &path, edited, 200).await;
    drop(app);
    let app = open();
    assert_eq!(load(&app).await["sessions"], json!([archived]));
    request(&app, "DELETE", &path, Value::Null, 200).await;
    request(&app, "PUT", &path, archived, 409).await;
    assert_eq!(load(&app).await["sessions"], json!([]));
}
