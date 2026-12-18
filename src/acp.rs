//! A minimal ACP (Agent Client Protocol) client connection: JSON-RPC 2.0 over an agent's stdio.
//!
//! Hand-written rather than built on the `agent-client-protocol` crate, because docket needs
//! `elicitation/create` and must tolerate the adapters' extension requests.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::oneshot;

pub type Reply = std::result::Result<Value, String>;

/// Called with `"out"` or `"in"` and each message, before it is written or routed.
pub type Tap = Box<dyn Fn(&str, &Value) + Send + Sync>;

pub struct Conn {
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    next: AtomicU64,
    tap: Mutex<Option<Tap>>,
}

/// A message from the agent that is not a response to one of ours.
pub enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

impl Conn {
    pub fn new(stdin: ChildStdin) -> Self {
        Self {
            stdin: tokio::sync::Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            tap: Mutex::new(None),
        }
    }

    pub fn set_tap(&self, tap: Tap) {
        *self.tap.lock().unwrap() = Some(tap);
    }

    fn tap(&self, dir: &str, msg: &Value) {
        if let Some(t) = self.tap.lock().unwrap().as_ref() {
            t(dir, msg);
        }
    }

    async fn write(&self, msg: &Value) -> Result<()> {
        self.tap("out", msg);
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(e) = self
            .write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await
        {
            self.pending.lock().unwrap().remove(&id);
            return Err(anyhow!("agent is gone: {e}"));
        }
        match rx.await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(anyhow!("{method}: {e}")),
            Err(_) => Err(anyhow!("agent exited during {method}")),
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    pub async fn respond(&self, id: Value, result: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await
    }

    pub async fn respond_error(&self, id: Value, code: i64, message: &str) -> Result<()> {
        self.write(
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        )
        .await
    }

    /// Route one line from the agent: settle a pending request, or hand back anything else.
    pub fn dispatch(&self, line: &str) -> Option<Incoming> {
        let msg: Value = serde_json::from_str(line).ok()?;
        self.tap("in", &msg);
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .map(str::to_string);
        match (method, msg.get("id")) {
            (Some(method), Some(id)) => Some(Incoming::Request {
                id: id.clone(),
                method,
                params: msg["params"].clone(),
            }),
            (Some(method), None) => Some(Incoming::Notification {
                method,
                params: msg["params"].clone(),
            }),
            (None, Some(id)) => {
                let id = id.as_u64()?;
                let tx = self.pending.lock().unwrap().remove(&id)?;
                let reply = match msg.get("error") {
                    Some(e) => Err(e
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("error")
                        .to_string()),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.send(reply);
                None
            }
            (None, None) => None,
        }
    }

    /// Fail every pending request: the agent is gone.
    pub fn close_pending(&self) {
        self.pending.lock().unwrap().clear();
    }
}
