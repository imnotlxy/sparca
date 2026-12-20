use super::*;
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{collections::HashMap, convert::Infallible, io, process::Stdio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin},
    sync::Mutex,
    task::{JoinHandle, JoinSet},
};

pub struct Relay {
    port: u16,
    task: JoinHandle<()>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Relay {
    pub async fn start(
        app: &App,
        engine: &devices::Engine,
        name: &str,
        env: &Value,
    ) -> anyhow::Result<Self> {
        let child = engine
            .command()
            .args([
                "run",
                "--rm",
                "-i",
                "--name",
                &format!("{name}-git"),
                "--network",
                &format!("container:{name}"),
                "--http-proxy=false",
                "--log-driver=none",
                "--entrypoint",
                "python",
                network::HELPER,
                "-c",
                include_str!("relay.py"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let access = Access {
            app: app.clone(),
            env: Arc::new(env.clone()),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("git/2.50.0")
                .build()?,
        };
        Self::serve(child, access).await
    }

    pub(super) async fn serve(mut child: Child, access: Access) -> anyhow::Result<Self> {
        let port = child.stdout.as_mut().unwrap().read_u16().await?;
        let task = tokio::spawn(async move {
            if let Err(e) = relay(child, access).await {
                eprintln!("Git relay: {e}");
            }
        });
        Ok(Self { port, task })
    }

    pub fn variables(
        &self,
        identity: &[(String, String)],
        env: &Value,
        settings: &Value,
    ) -> Vec<Value> {
        let base = format!("http://127.0.0.1:{}/", self.port);
        let mut entries = identity.to_vec();
        entries.push((format!("http.{base}.proxy"), String::new()));
        for root in roots(env, settings) {
            let prefix = root.strip_prefix("https://").unwrap();
            entries.push((format!("url.{base}{prefix}/.insteadOf"), format!("{root}/")));
        }
        runs::git_variables(entries)
    }
}

async fn relay(mut child: Child, access: Access) -> io::Result<()> {
    let mut input = child.stdout.take().unwrap();
    let output = Arc::new(Mutex::new(child.stdin.take().unwrap()));
    let mut clients = HashMap::new();
    let mut tasks = JoinSet::new();
    loop {
        let id = input.read_u64().await?;
        let size = input.read_u64().await?;
        if size == 0 {
            clients.remove(&id);
            continue;
        }
        let writer = clients.entry(id).or_insert_with(|| {
            let (socket, peer) = tokio::io::duplex(65536);
            let (reader, writer) = tokio::io::split(peer);
            let access = access.clone();
            let output = output.clone();
            tasks.spawn(async move {
                let service = service_fn(move |req: hyper::Request<Incoming>| {
                    let access = access.clone();
                    async move {
                        let response = access
                            .read(req)
                            .await
                            .unwrap_or_else(IntoResponse::into_response);
                        Ok::<_, Infallible>(response)
                    }
                });
                let connection =
                    http1::Builder::new().serve_connection(TokioIo::new(socket), service);
                let (http, sent) = tokio::join!(connection, send(reader, output, id));
                if let Err(e) = http {
                    eprintln!("Git HTTP: {e}");
                }
                if let Err(e) = sent {
                    eprintln!("Git relay: {e}");
                }
            });
            writer
        });
        let mut frame = (&mut input).take(size);
        if tokio::io::copy(&mut frame, writer).await.is_err() {
            tokio::io::copy(&mut frame, &mut tokio::io::sink()).await?;
        }
        while tasks.try_join_next().is_some() {}
    }
}

async fn send(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    output: Arc<Mutex<ChildStdin>>,
    id: u64,
) -> io::Result<()> {
    let mut data = vec![0; 65536];
    loop {
        let n = reader.read(&mut data).await?;
        let mut out = output.lock().await;
        out.write_u64(id).await?;
        out.write_u64(n as u64).await?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&data[..n]).await?;
    }
}
