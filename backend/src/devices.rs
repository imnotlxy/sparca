use super::*;
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Device {
    endpoint: String,
    user: String,
    port: String,
    host_key: String,
    socket: String,
    key: String,
}

pub struct Engine {
    tunnel: Option<(Child, tempfile::TempDir)>,
}

impl Engine {
    pub async fn connect(app: &App, env: &Value) -> anyhow::Result<Self> {
        if env["runner"] == "local" {
            return Ok(Self { tunnel: None });
        }
        let device = lookup(app, &env["device"])
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
        Self::remote(&device).await
    }

    async fn remote(d: &Device) -> anyhow::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("sparca-")
            .tempdir_in("/tmp")?;
        let path = dir.path();
        let valid = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        anyhow::ensure!(
            valid(&d.user) && valid(&d.endpoint) && d.port.parse::<u16>()? > 0,
            "Invalid SSH address"
        );
        anyhow::ensure!(
            d.socket.starts_with('/') && !d.socket.contains([':', '\n']),
            "Expected absolute Podman socket path"
        );
        let mut parts = d.host_key.split_whitespace();
        let (Some(kind), Some(key)) = (parts.next(), parts.next()) else {
            anyhow::bail!("Expected SSH host public key")
        };
        std::fs::write(path.join("known"), format!("device {kind} {key}\n"))?;
        let identity = tempfile::NamedTempFile::new_in(path)?;
        std::fs::write(identity.path(), format!("{}\n", d.key.trim()))?;
        let mut child = Command::new("ssh")
            .args([
                "-F",
                "/dev/null",
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "IdentitiesOnly=yes",
                "-o",
                "IdentityAgent=none",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "GlobalKnownHostsFile=/dev/null",
                "-o",
                "HostKeyAlias=device",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
            ])
            .arg(format!("UserKnownHostsFile={}/known", path.display()))
            .arg("-i")
            .arg(identity.path())
            .arg("-L")
            .arg(format!("{}/api:{}", path.display(), d.socket))
            .args([
                "-p",
                &d.port,
                "-l",
                &d.user,
                &d.endpoint,
                "echo ready; cat >/dev/null",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        while let Some(line) = lines.next_line().await? {
            if line == "ready" {
                return Ok(Self {
                    tunnel: Some((child, dir)),
                });
            }
        }
        anyhow::bail!("SSH failed: check host key, identity and forwarding permissions")
    }

    pub fn configure(&self, cmd: &mut Command) {
        cmd.env_remove("CONTAINER_CONNECTION")
            .env_remove("CONTAINER_HOST")
            .env_remove("SPARCA_TOKEN");
        if let Some((_, dir)) = &self.tunnel {
            cmd.env(
                "CONTAINER_HOST",
                format!("unix://{}/api", dir.path().display()),
            );
        }
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new("podman");
        self.configure(&mut cmd);
        cmd.kill_on_drop(true);
        cmd
    }

    pub async fn exists(&self, kind: &str, name: &str) -> anyhow::Result<bool> {
        let status = self.command().args([kind, "exists", name]).status().await?;
        anyhow::ensure!(
            status.success() || status.code() == Some(1),
            "Cannot inspect Podman {kind} {name}"
        );
        Ok(status.success())
    }

    pub async fn run(&self, args: &[&str]) -> anyhow::Result<String> {
        let out = self.command().args(args).output().await?;
        anyhow::ensure!(
            out.status.success(),
            "Podman {}: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }
}

async fn lookup(app: &App, id: &Value) -> Result<Device> {
    let id = id
        .as_str()
        .ok_or_else(|| Error::invalid("Device unavailable"))?
        .to_owned();
    app.db(move |db| {
        let config: Value =
            db.query_row("SELECT config FROM devices WHERE id=?", [id], |r| r.get(0))?;
        serde_json::from_value(config).map_err(Error::internal)
    })
    .await
}

pub async fn verify(State(app): State<App>, Json(input): Json<Value>) -> Result<Json<Value>> {
    let mut device: Device =
        serde_json::from_value(input.clone()).map_err(|_| Error::invalid("Invalid device"))?;
    if device.key.is_empty() {
        device.key = lookup(&app, &input["device"]).await?.key;
    }
    let engine = Engine::remote(&device)
        .await
        .map_err(|e| Error::invalid(&e.to_string()))?;
    let info = engine
        .run(&[
            "info",
            "--format",
            "{{.Host.Security.Rootless}} {{.Version.Version}}",
        ])
        .await
        .map_err(|_| Error::invalid("Podman socket unavailable"))?;
    let version = info
        .strip_prefix("true ")
        .ok_or_else(|| Error::invalid("Rootless Podman required"))?
        .to_owned();
    app.db(move |db| {
        let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id=rusqlite::OptionalExtension::optional(tx.query_row(
            "SELECT id FROM devices WHERE config->>'hostKey'=? AND config->>'user'=? AND config->>'socket'=?",
            params![device.host_key,device.user,device.socket],|r|r.get::<_,String>(0)
        ))?.unwrap_or_else(||Uuid::new_v4().to_string());
        tx.execute(
            "INSERT INTO devices(id,config) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET config=excluded.config",
            params![id, json!(device)],
        )?;
        tx.commit()?;
        Ok(Json(json!({"device":id,"version":version})))
    })
    .await
}

pub fn prune(db: &Connection) -> Result<()> {
    db.execute("UPDATE devices SET pending=NULL WHERE id IN (SELECT s.value->>'device' FROM settings,json_each(settings.data,'$.services') s)",[])?;
    db.execute("DELETE FROM devices WHERE (pending IS NULL OR pending<unixepoch()-3600) AND NOT EXISTS (
        SELECT 1 FROM settings,json_each(settings.data,'$.services') s WHERE s.value->>'device'=devices.id
        UNION ALL SELECT 1 FROM workspaces WHERE environment->>'device'=devices.id
        UNION ALL SELECT 1 FROM artifacts WHERE environment->>'device'=devices.id
    )",[])?;
    Ok(())
}
