use super::*;
use axum::extract::{
    Query,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use std::{collections::HashMap, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

pub fn configs(settings: &Value) -> Value {
    Value::Array(
        settings["services"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["kind"] == "providers")
            .cloned()
            .collect(),
    )
}
async fn services(app: &App) -> Result<Value> {
    app.db(|db| {
        let settings: Value =
            db.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
        Ok(configs(&settings))
    })
    .await
}

pub async fn catalog(
    State(app): State<App>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>> {
    let input = json!({"services":services(&app).await?,"all":query.contains_key("all")});
    let mut child = runs::harness()
        .arg("catalog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(Error::internal)?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .await
        .map_err(Error::internal)?;
    let out = child.wait_with_output().await.map_err(Error::internal)?;
    if !out.status.success() {
        return Err(Error::invalid("Invalid provider configuration"));
    }
    Ok(Json(
        serde_json::from_slice(&out.stdout).map_err(Error::internal)?,
    ))
}

pub async fn auth(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<clients::Client>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |mut socket| async move {
        let result = tokio::select! {
            result = interact(&app, &mut socket) => result,
            _ = client.revoked(&app) => return,
        };
        if result.is_err() {
            let _ = socket
                .send(Message::Text(
                    json!({"type":"error","message":"Authentication interrupted"})
                        .to_string()
                        .into(),
                ))
                .await;
        }
    })
}

async fn interact(app: &App, socket: &mut WebSocket) -> anyhow::Result<()> {
    let Some(Ok(Message::Text(first))) = timeout(Duration::from_secs(10), socket.recv()).await?
    else {
        return Ok(());
    };
    let input: Value = serde_json::from_str(&first)?;
    let config = json!({"id":input["id"],"action":input["action"],"services":services(app).await.map_err(|e|anyhow::anyhow!(e.1))?});
    let mut child = runs::harness()
        .arg("auth")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(format!("{config}\n").as_bytes()).await?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    loop {
        tokio::select! {
            line=lines.next_line()=>{
                let Some(line)=line? else{break};
                socket.send(Message::Text(line.into())).await?;
            }
            message=socket.recv()=>{
                match message{
                    Some(Ok(Message::Text(value)))=>{
                        let answer:String=serde_json::from_str(&value)?;
                        stdin.write_all(format!("{}\n",json!(answer)).as_bytes()).await?;
                    }
                    Some(Ok(Message::Ping(_)|Message::Pong(_)))=>continue,
                    _=>break
                }
            }
        }
    }
    Ok(())
}
