use super::*;
use tokio::process::{Child, Command};

struct Forge {
    dir: tempfile::TempDir,
    remote: Remote,
    _server: Child,
}

impl Forge {
    async fn start() -> anyhow::Result<Self> {
        let dir = tempfile::tempdir()?;
        let cert = Command::new("openssl")
            .current_dir(dir.path())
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
        let mut server = Command::new("python3")
            .current_dir(dir.path())
            .kill_on_drop(true)
            .args(["-c", include_str!("../git_read/fixture.py")])
            .stdout(Stdio::piped())
            .spawn()?;
        let port = BufReader::new(server.stdout.take().unwrap())
            .lines()
            .next_line()
            .await?
            .unwrap();
        let client = Client::builder()
            .no_proxy()
            .add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(
                dir.path().join("cert.pem"),
            )?)?)
            .build()?;
        let forge = Self {
            remote: Remote {
                url: format!("https://127.0.0.1:{port}/team/one.git"),
                auth: Some(("me".into(), "private-token".into())),
                client,
            },
            dir,
            _server: server,
        };
        forge.git(&["init", "-q", "-b", "main", "."]).await;
        Ok(forge)
    }

    async fn git(&self, args: &[&str]) {
        let repo = self.dir.path().join("team/one.git");
        std::fs::create_dir_all(&repo).unwrap();
        let status = Command::new("git")
            .current_dir(repo)
            .args(["-c", "user.name=Dev", "-c", "user.email=dev@example.org"])
            .args(args)
            .status()
            .await
            .unwrap();
        assert!(status.success());
    }

    async fn commit(&self, file: &str) -> String {
        std::fs::write(self.dir.path().join("team/one.git").join(file), file).unwrap();
        self.git(&["add", file]).await;
        self.git(&["commit", "-qm", file]).await;
        self.remote.resolve("").await.unwrap().1
    }

    async fn downloaded_objects(&self, sha: &str, haves: &[String]) -> u32 {
        let mut pack = vec![];
        self.remote.download(sha, haves, &mut pack).await.unwrap();
        assert_eq!(&pack[..4], b"PACK");
        u32::from_be_bytes(pack[8..12].try_into().unwrap())
    }
}

#[tokio::test]
async fn known_commits_are_not_downloaded_again() -> anyhow::Result<()> {
    let forge = Forge::start().await?;
    let first = forge.commit("first").await;
    assert_eq!(forge.remote.resolve("main").await?.0, "main");
    assert_eq!(forge.downloaded_objects(&first, &[]).await, 3);
    let second = forge.commit("second").await;
    assert_eq!(forge.downloaded_objects(&second, &[]).await, 6);
    assert_eq!(forge.downloaded_objects(&second, &[first]).await, 3);
    assert_eq!(
        forge
            .downloaded_objects(&second, std::slice::from_ref(&second))
            .await,
        0
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires rootless Podman"]
async fn checkouts_are_complete_and_share_a_device_mirror() -> anyhow::Result<()> {
    let forge = Forge::start().await?;
    let app = App::open(&forge.dir.path().join("home"))?;
    let root = forge.dir.path().join("store");
    std::fs::create_dir(&root)?;
    let engine = Engine::connect(&app, &json!({"runner":"local"})).await?;
    let store = cache::Store::open(&app, &engine, &json!({"cacheRoot":root})).await?;
    let name = format!("sparca-test-{}", Uuid::new_v4());
    engine
        .run(&[
            "run",
            "--privileged",
            "--rm",
            "-d",
            "--network",
            "none",
            "--name",
            &name,
            "-v",
            "/workspace",
            "--entrypoint",
            "sleep",
            GIT_IMAGE,
            "infinity",
        ])
        .await?;
    let result = async {
        let inspect = async |path: &str, script: &str| {
            engine
                .run(&["exec", "-w", path, &name, "sh", "-ec", script])
                .await
        };
        let state = "git rev-parse HEAD @{u}; git rev-list --count HEAD; git remote get-url origin; test ! -e .git/objects/info/alternates; git fsck --connectivity-only";
        let first = forge.commit("first").await;
        let one = forge
            .remote
            .checkout(&engine, &name, &store, "", "/workspace/one")
            .await?;
        assert_eq!(one, ("main".to_owned(), first.clone()));
        assert_eq!(
            inspect("/workspace/one", state).await?,
            format!("{first}\n{first}\n1\n{}", forge.remote.url)
        );
        let second = forge.commit("second").await;
        forge
            .remote
            .checkout(&engine, &name, &store, "main", "/workspace/two")
            .await?;
        assert_eq!(
            inspect("/workspace/two", state).await?,
            format!("{second}\n{second}\n2\n{}", forge.remote.url)
        );
        assert_eq!(
            inspect("/workspace/one", "git rev-parse HEAD").await?,
            first
        );
        let mirror = std::fs::read_dir(root.join(&*app.namespace).join("git"))?
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|e| e == "git"))
            .unwrap();
        let count = Command::new("git")
            .arg("--git-dir")
            .arg(mirror)
            .args(["count-objects", "-v"])
            .output()
            .await?;
        let mirrored: u32 = String::from_utf8(count.stdout)?
            .lines()
            .find_map(|line| line.strip_prefix("in-pack: "))
            .unwrap()
            .parse()?;
        let full_downloads = 3 + 6;
        assert!(mirrored < full_downloads);
        Ok::<_, anyhow::Error>(())
    }
    .await;
    engine.run(&["rm", "-ft", "0", &name]).await?;
    result
}
