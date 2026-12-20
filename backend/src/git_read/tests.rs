use super::*;

#[tokio::test]
async fn cli_reads_recheck_permissions_and_keep_credentials_in_backend() -> anyhow::Result<()> {
    use std::process::Stdio;
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
    };
    let dir = tempfile::tempdir()?;
    let app = App::open(dir.path())?;
    let command = |name: &str| {
        let mut cmd = Command::new(name);
        cmd.current_dir(dir.path()).kill_on_drop(true);
        cmd
    };
    let cert = command("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-subj",
            "/CN=localhost",
            "-addext",
            "basicConstraints=CA:FALSE",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-keyout",
            "key.pem",
            "-out",
            "cert.pem",
        ])
        .output()
        .await?;
    assert!(cert.status.success());
    let python = |script: &str| {
        command("python3")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    };
    let mut server = python(include_str!("fixture.py"))?;
    let port = BufReader::new(server.stdout.take().unwrap())
        .lines()
        .next_line()
        .await?
        .unwrap();
    let endpoint = format!("https://127.0.0.1:{port}");
    let settings =
        json!({"services":[{"kind":"forge","id":"work","login":"me","endpoint":endpoint}]});
    let db = app.connect()?;
    db.execute("UPDATE settings SET data=?", [&settings])?;
    db.execute(
        "INSERT INTO forges VALUES('work',?,'me','private-token')",
        [&endpoint],
    )?;
    let env = json!({"repositories":[{"url":format!("{endpoint}/team/one"),"forge":"work"}]});
    let client = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(
            dir.path().join("cert.pem"),
        )?)?)
        .build()?;
    let relay = Relay::serve(
        python(include_str!("relay.py"))?,
        Access {
            app,
            env: Arc::new(env.clone()),
            client,
        },
    )
    .await?;
    let identity = runs::git_config(&json!({"name":"Dev","email":"dev@example.org"})).unwrap();
    let vars = relay.variables(&identity, &env, &settings);
    assert!(!json!(vars).to_string().contains("private-token"));
    let git = |args: &[&str]| {
        let mut cmd = command("git");
        cmd.env_clear()
            .env("HOME", dir.path())
            .env("http_proxy", "http://127.0.0.1:1")
            .envs(
                vars.iter()
                    .map(|v| (v["key"].as_str().unwrap(), v["value"].as_str().unwrap())),
            )
            .args(args);
        cmd
    };
    let one = format!("{endpoint}/team/one.git");
    let two = format!("{endpoint}/team/two.git");
    for args in [
        &["init", "team/one.git"][..],
        &[
            "-C",
            "team/one.git",
            "commit",
            "--allow-empty",
            "-m",
            "initial",
        ],
        &["clone", "--bare", "team/one.git", "team/two.git"],
        &["clone", "--bare", "team/one.git", "team/public.git"],
        &["clone", &one, "checkout"],
        &[
            "-C",
            "team/one.git",
            "commit",
            "--allow-empty",
            "-m",
            "second",
        ],
        &["-C", "checkout", "fetch"],
        &["-C", "checkout", "pull", "--ff-only"],
    ] {
        let out = git(args).output().await?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(std::fs::read_to_string(dir.path().join("checkout/.git/config"))?.contains(&one));
    assert!(
        !git(&["-C", "checkout", "push", "origin", "HEAD"])
            .output()
            .await?
            .status
            .success()
    );
    let public = format!("{endpoint}/team/public");
    let (anonymous, private) = tokio::join!(
        git(&["ls-remote", &public]).output(),
        git(&["ls-remote", &two]).output()
    );
    assert!(anonymous?.status.success());
    assert!(!private?.status.success());
    let submodule = git(&["-C", "checkout", "submodule", "add", &public, "dep"])
        .output()
        .await?;
    assert!(
        submodule.status.success(),
        "{}",
        String::from_utf8_lossy(&submodule.stderr)
    );
    db.execute(
        "UPDATE settings SET data=json_set(data,'$.gitRead','all')",
        [],
    )?;
    assert!(git(&["ls-remote", &two]).output().await?.status.success());
    db.execute("DELETE FROM forges", [])?;
    assert!(!git(&["ls-remote", &one]).output().await?.status.success());
    Ok(())
}

#[test]
fn scope_defaults_to_attached_and_environment_wins() {
    let settings = json!({"gitRead":"all"});
    assert!(!all(&json!({}), &json!({})));
    assert!(all(&json!({}), &settings));
    assert!(!all(&json!({"gitRead":"attached"}), &settings));
    assert!(all(
        &json!({"gitRead":"all"}),
        &json!({"gitRead":"attached"})
    ));
    assert!(validate(&json!({"gitRead":"invalid"})).is_err());
    let repos = json!([{"url":"https://git.example/team/new.git","forge":"work"}]);
    assert!(check_trial(&json!({}), &json!({}), &repos).is_err());
    assert!(check_trial(&json!({}), &settings, &repos).is_ok());
    assert!(check_trial(&json!({"gitRead":"attached"}), &settings, &repos).is_err());
    assert!(check_trial(&json!({"repositories":repos}), &json!({}), &repos).is_ok());
}

#[test]
fn only_upload_pack_routes_can_select_credentials() {
    let env =
        json!({"repositories":[{"url":"https://git.example/org/team/one.git","forge":"work"}]});
    let settings = json!({"services":[{"kind":"forge","id":"work","login":"me","endpoint":"https://git.example/org"}]});
    let route = |path: &str, method: &str, broad: bool| {
        let mut policy = env.clone();
        if broad {
            policy["gitRead"] = json!("all");
        }
        target(&policy, &settings, path, method)
            .map(|t| (t.url, t.forge.map(|s| s["id"].as_str().unwrap().to_owned())))
    };
    assert_eq!(
        route(
            "git.example/org/team/one/info/refs?service=git-upload-pack",
            "GET",
            false
        ),
        Some((
            "https://git.example/org/team/one.git/info/refs?service=git-upload-pack".into(),
            Some("work".into())
        ))
    );
    let other = "git.example/org/team/two.git/git-upload-pack";
    assert_eq!(route(other, "POST", false).unwrap().1, None);
    assert_eq!(
        route(other, "POST", true).unwrap().1.as_deref(),
        Some("work")
    );
    for path in [
        "git.example/org/team/one.git/git-receive-pack",
        "git.example/org/team/one.git/info/refs?service=git-receive-pack",
        "git.example/org/team/one.git/info/refs?service=git-upload-pack&x=1",
        "git.example/org/team/%2e%2e/git-upload-pack",
        "git.example/org/team/one%2fother/git-upload-pack",
        "git.example.evil/org/team/one/git-upload-pack",
        "git.example/org/team/one.git/../two.git/git-upload-pack",
        "git.example/org/team/one.git/git-upload-pack?service=git-receive-pack",
    ] {
        for method in ["GET", "POST"] {
            assert!(route(path, method, true).is_none(), "{method} {path}");
        }
    }
    assert!(route(other, "GET", true).is_none());
}
