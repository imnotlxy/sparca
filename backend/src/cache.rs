use super::*;
use anyhow::ensure;
use devices::Engine;

pub struct Store {
    root: String,
    key: String,
    namespace: Arc<str>,
}

pub fn key(env: &Value) -> String {
    format!("env-{}", environment::digest(&env["id"]))
}

pub async fn clear(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    let env = app
        .db(move |db| {
            let settings: Value =
                db.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
            let mut env = settings["envs"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|env| env["id"] == id)
                .cloned()
                .or_else(|| (id == "default").then(default_environment))
                .ok_or_else(Error::missing)?;
            environment::device(&mut env, &settings)?;
            Ok(env)
        })
        .await?;
    let engine = Engine::connect(&app, &env).await.map_err(Error::internal)?;
    Store::open(&app, &engine, &env)
        .await
        .map_err(Error::internal)?
        .run(&engine, "clear", "", "")
        .await
        .map_err(Error::internal)?;
    Ok(Json(json!({})))
}

impl Store {
    pub async fn open(app: &App, engine: &Engine, env: &Value) -> anyhow::Result<Self> {
        let volume = format!("sparca-cache-{}", app.namespace);
        let root = match env["cacheRoot"].as_str().filter(|s| !s.is_empty()) {
            Some(path) => path.to_owned(),
            None => {
                engine
                    .run(&["volume", "create", "--ignore", &volume])
                    .await?;
                engine
                    .run(&["volume", "inspect", "--format", "{{.Mountpoint}}", &volume])
                    .await?
            }
        };
        ensure!(
            root.starts_with('/') && !root.contains([':', ',', '\n']),
            "Invalid device cache root"
        );
        Ok(Self {
            root,
            key: key(env),
            namespace: app.namespace.clone(),
        })
    }

    pub fn volume(&self) -> String {
        format!("{}:/store", self.root)
    }

    pub fn mirrors(&self) -> String {
        format!("/store/{}/git", self.namespace)
    }

    pub async fn run(
        &self,
        engine: &Engine,
        action: &str,
        name: &str,
        origin: &str,
    ) -> anyhow::Result<()> {
        self.operation(engine, action, &self.key, name, origin)
            .await
    }

    pub async fn operation(
        &self,
        engine: &Engine,
        action: &str,
        key: &str,
        name: &str,
        origin: &str,
    ) -> anyhow::Result<()> {
        for part in [key, name, origin] {
            ensure!(
                part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "Invalid cache identifier"
            );
        }
        engine
            .run(&[
                "run",
                "--privileged",
                "--rm",
                "--network=none",
                "--volume",
                &self.volume(),
                "--entrypoint",
                "python",
                network::HELPER,
                "-c",
                include_str!("cache.py"),
                &self.namespace,
                action,
                key,
                name,
                origin,
            ])
            .await?;
        Ok(())
    }

    pub async fn clone_workspace(&self, engine: &Engine, name: &str) -> anyhow::Result<String> {
        self.run(engine, "clone", name, "").await?;
        Ok(format!("{}/{}/{}:/cache", self.root, self.namespace, name))
    }
}
