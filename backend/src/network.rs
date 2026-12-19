use super::*;
use anyhow::{Context, ensure};
use devices::Engine;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Child,
};

pub const HELPER: &str = "docker.io/mitmproxy/mitmproxy@sha256:581ccc4836200db871e501e5e45ec319570bda6594dd3292c143b8215790da10";

pub struct Network {
    pub args: Vec<String>,
    pub certificate: Option<String>,
    _proxy: Option<Child>,
}

fn filtered(env: &Value) -> bool {
    env["network"] == "packages"
        || env["network"] != "open" && env["hosts"].as_str().is_some_and(|s| !s.trim().is_empty())
        || env["credentials"]
            .as_array()
            .is_some_and(|list| list.iter().any(|c| c["kind"] == "header"))
}

impl Network {
    pub async fn start(
        engine: &Engine,
        name: &str,
        env: &Value,
        headers: &[Value],
    ) -> anyhow::Result<Self> {
        let open = env["network"] == "open";
        let mut args = vec!["--http-proxy=false".to_owned()];
        if !filtered(env) {
            args.push(format!(
                "--network={}",
                if open { "private" } else { "none" }
            ));
            return Ok(Self {
                args,
                certificate: None,
                _proxy: None,
            });
        }
        let net = format!("{name}-net");
        let proxy = format!("{name}-proxy");
        engine.run(&["rm", "-f", "--ignore", &proxy]).await?;
        engine
            .run(&[
                "network",
                "create",
                "--ignore",
                "--internal",
                "--disable-dns",
                &net,
            ])
            .await?;
        let subnet = engine
            .run(&[
                "network",
                "inspect",
                &net,
                "--format",
                "{{(index .Subnets 0).Subnet}}",
            ])
            .await?;
        let (base, prefix) = subnet.split_once('/').context("Unknown container subnet")?;
        let prefix: u32 = prefix.parse()?;
        ensure!(prefix <= 29, "Container subnet too small");
        let address = std::net::Ipv4Addr::from(
            u32::from(base.parse::<std::net::Ipv4Addr>()?) | ((u32::MAX >> prefix) - 1),
        )
        .to_string();
        let hosts: Vec<_> = env["hosts"]
            .as_str()
            .unwrap_or_default()
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let config =
            json!({"network":env["network"],"address":address,"headers":headers,"hosts":hosts});
        let mut child = engine
            .command()
            .args([
                "run",
                "--privileged",
                "--rm",
                "-i",
                "--name",
                &proxy,
                "--network",
                "podman",
                "--network",
                &format!("{net}:ip={address}"),
                "--http-proxy=false",
                "--log-driver=none",
                "--entrypoint",
                "python",
                HELPER,
                "-c",
                include_str!("proxy.py"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{config}\n").as_bytes())
            .await?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = lines
            .next_line()
            .await?
            .context("Gateway failed to start")?;
        let cert: String = serde_json::from_str(&line)?;
        if open {
            args.push("--network=podman".into())
        }
        args.push(format!("--network={net}"));
        for key in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
            args.push(format!("--env={key}=http://{address}:8080"));
        }
        for key in [
            "SSL_CERT_FILE",
            "REQUESTS_CA_BUNDLE",
            "NODE_EXTRA_CA_CERTS",
            "GIT_SSL_CAINFO",
            "CURL_CA_BUNDLE",
            "PIP_CERT",
            "npm_config_cafile",
        ] {
            args.push(format!("--env={key}=/tmp/sparca-ca.pem"));
        }
        Ok(Self {
            args,
            certificate: Some(cert),
            _proxy: Some(child),
        })
    }

    pub async fn install(&self, engine: &Engine, name: &str) -> anyhow::Result<()> {
        if let Some(cert) = &self.certificate {
            let mut child = engine
                .command()
                .args([
                    "exec",
                    "-i",
                    name,
                    "sh",
                    "-ec",
                    "rm -f /tmp/sparca-ca.pem; cat > /tmp/sparca-ca.pem",
                ])
                .stdin(Stdio::piped())
                .spawn()?;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(cert.as_bytes())
                .await?;
            ensure!(
                child.wait().await?.success(),
                "Could not install gateway CA"
            );
        }
        Ok(())
    }
}

pub async fn stop(engine: &Engine, name: &str, env: &Value, delete: bool) -> anyhow::Result<()> {
    engine
        .run(&[
            "rm",
            "-fv",
            "--ignore",
            &format!("{name}-build"),
            &format!("{name}-trial-build"),
        ])
        .await?;
    engine
        .run(&[
            "rm",
            "-f",
            "--ignore",
            "--filter",
            &format!("name=^{name}-mcp(-.*)?$"),
        ])
        .await?;
    if env["draft"] == true || delete {
        engine
            .run(&["rm", "-fv", "--ignore", &format!("{name}-trial")])
            .await?;
    }
    if delete {
        engine.run(&["rm", "--ignore", "-fv", name]).await?;
    } else {
        engine.run(&["stop", "--ignore", name]).await?;
    }
    if filtered(env) {
        let proxy = format!("{name}-proxy");
        if let Err(error) = engine.run(&["rm", "-f", "--ignore", &proxy]).await {
            let status = engine
                .command()
                .args(["container", "exists", &proxy])
                .status()
                .await?;
            if status.code() != Some(1) {
                return Err(error);
            }
        }
        if delete {
            let net = format!("{name}-net");
            let exists = engine
                .command()
                .args(["network", "exists", &net])
                .status()
                .await?;
            if exists.success() {
                engine.run(&["network", "rm", &net]).await?;
            } else {
                ensure!(exists.code() == Some(1), "Cannot inspect workspace network")
            }
        }
    }
    Ok(())
}
