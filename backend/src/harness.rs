use super::*;
use std::{collections::HashMap, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
    task::JoinHandle,
};

pub struct Harness {
    tx: UnboundedSender<Message>,
    task: JoinHandle<anyhow::Result<()>>,
}

struct Message {
    run: Uuid,
    payload: Value,
    events: Option<UnboundedSender<Value>>,
}

pub struct Turn {
    run: Uuid,
    tx: UnboundedSender<Message>,
    events: UnboundedReceiver<Value>,
}

impl Harness {
    pub fn start(mut cmd: Command) -> anyhow::Result<Self> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let task = tokio::spawn(async move {
            let mut routes = HashMap::new();
            loop {
                tokio::select! {
                    msg = rx.recv() => {
                        let Some(mut msg) = msg else { break };
                        if let Some(events) = msg.events {
                            routes.insert(msg.run, events);
                        }
                        msg.payload["runId"] = json!(msg.run);
                        input.write_all(format!("{}\n", msg.payload).as_bytes()).await?;
                    }
                    line = lines.next_line() => {
                        let Some(line) = line? else { anyhow::bail!("Harness exited unexpectedly") };
                        let mut message: Value = serde_json::from_str(&line)?;
                        let run: Uuid = serde_json::from_value(message["runId"].take())?;
                        let event = message["event"].take();
                        if let Some(events) = routes.get(&run) {
                            let done = event["type"] == "completed";
                            if events.send(event).is_err() || done {
                                routes.remove(&run);
                            }
                        }
                    }
                }
            }
            drop(input);
            anyhow::ensure!(child.wait().await?.success(), "Harness shutdown failed");
            Ok(())
        });
        Ok(Self { tx, task })
    }

    pub fn alive(&self) -> bool {
        !self.tx.is_closed()
    }

    pub fn prompt(&self, run: Uuid, prompt: Value) -> anyhow::Result<Turn> {
        let (tx, events) = mpsc::unbounded_channel();
        self.tx
            .send(Message {
                run,
                payload: json!({"prompt":prompt}),
                events: Some(tx),
            })
            .map_err(|_| anyhow::anyhow!("Harness stopped"))?;
        Ok(Turn {
            run,
            tx: self.tx.clone(),
            events,
        })
    }

    pub async fn close(self) {
        drop(self.tx);
        match self.task.await {
            Ok(Ok(())) => (),
            Ok(Err(e)) => eprintln!("Harness: {e}"),
            Err(e) => eprintln!("Harness task: {e}"),
        }
    }
}

impl Turn {
    fn send(&self, payload: Value) -> anyhow::Result<()> {
        self.tx
            .send(Message {
                run: self.run,
                payload,
                events: None,
            })
            .map_err(|_| anyhow::anyhow!("Harness stopped"))
    }

    pub fn respond(&self, response: Value) -> anyhow::Result<()> {
        self.send(json!({"response":response}))
    }

    pub async fn next(&mut self) -> anyhow::Result<Option<Value>> {
        let event = self
            .events
            .recv()
            .await
            .ok_or_else(|| anyhow::anyhow!("Harness exited unexpectedly"))?;
        if event["type"] == "completed" {
            if let Some(error) = event["error"].as_str() {
                anyhow::bail!("{error}");
            }
            return Ok(None);
        }
        Ok(Some(event))
    }

    pub async fn cancel(&mut self) {
        if self.send(json!({"cancel":true})).is_ok() {
            while let Some(event) = self.events.recv().await {
                if event["type"] == "completed" {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn same_process_routes_concurrent_turns_and_survives_cancellation() {
        let mut cmd = Command::new("node");
        cmd.args(["-e", r#"
            const lines = require('node:readline').createInterface({input:process.stdin});
            let count = 0;
            lines.on('line', line => {
                const {runId, prompt, response} = JSON.parse(line);
                const event = prompt ? {type:'ready', count:++count} : {type:'completed', error:response?.error};
                console.log(JSON.stringify({runId,event}));
            });
        "#]);
        let worker = Harness::start(cmd).unwrap();
        let mut a = worker.prompt(Uuid::new_v4(), json!({})).unwrap();
        let mut b = worker.prompt(Uuid::new_v4(), json!({})).unwrap();
        assert_eq!(b.next().await.unwrap().unwrap()["count"], 2);
        assert_eq!(a.next().await.unwrap().unwrap()["count"], 1);
        a.cancel().await;
        b.respond(json!({"error":"example"})).unwrap();
        assert_eq!(b.next().await.unwrap_err().to_string(), "example");
        let mut c = worker.prompt(Uuid::new_v4(), json!({})).unwrap();
        assert_eq!(c.next().await.unwrap().unwrap()["count"], 3);
        c.respond(json!({})).unwrap();
        assert!(c.next().await.unwrap().is_none());
        drop((a, b, c));
        worker.close().await;
    }
}
