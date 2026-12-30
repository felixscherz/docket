//! A minimal ACP (Agent Client Protocol) client connection: JSON-RPC 2.0 over an agent's stdio.
//!
//! Hand-written rather than built on the `agent-client-protocol` crate, because docket needs
//! `elicitation/create` and must tolerate the adapters' extension requests.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::oneshot;

pub type Reply = std::result::Result<Value, String>;

/// Called with `"out"` or `"in"`, each message, and what `prepare` was given with it (else null), before the message is
/// written or routed.
pub type Tap = Box<dyn Fn(&str, &Value, &Value) + Send + Sync>;

/// A request that was tapped but not yet written.
pub struct Prepared {
    id: u64,
    method: String,
    msg: Value,
    rx: oneshot::Receiver<Reply>,
}

pub struct Conn {
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    next: AtomicU64,
    tap: Mutex<Option<Tap>>,
    closed: AtomicBool,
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
            closed: AtomicBool::new(false),
        }
    }

    pub fn set_tap(&self, tap: Tap) {
        *self.tap.lock().unwrap() = Some(tap);
    }

    fn tap(&self, dir: &str, msg: &Value, meta: &Value) {
        if let Some(t) = self.tap.lock().unwrap().as_ref() {
            t(dir, msg, meta);
        }
    }

    async fn write(&self, msg: &Value) -> Result<()> {
        self.tap("out", msg, &Value::Null);
        self.write_line(msg).await
    }

    async fn write_line(&self, msg: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.send_prepared(self.prepare(method, params, &Value::Null))
            .await
    }

    /// Make a request and tap it, without writing it yet.
    pub fn prepare(&self, method: &str, params: Value, meta: &Value) -> Prepared {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.tap("out", &msg, meta);
        Prepared {
            id,
            method: method.to_string(),
            msg,
            rx,
        }
    }

    /// Write a prepared request and wait for its answer.
    pub async fn send_prepared(&self, p: Prepared) -> Result<Value> {
        if let Err(e) = self.write_line(&p.msg).await {
            self.pending.lock().unwrap().remove(&p.id);
            self.closed.store(true, Ordering::SeqCst);
            return Err(anyhow!("agent is gone: {e}"));
        }
        match p.rx.await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(anyhow!("{}: {e}", p.method)),
            Err(_) => Err(anyhow!("agent exited during {}", p.method)),
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    /// `meta` is logged beside the answer.
    pub async fn respond(&self, id: Value, result: Value, meta: &Value) -> Result<()> {
        let msg = json!({"jsonrpc": "2.0", "id": id, "result": result});
        self.tap("out", &msg, meta);
        self.write_line(&msg).await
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
        self.tap("in", &msg, &Value::Null);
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

    /// Whether the agent can no longer be reached. Known before its process is seen to exit.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Fail every pending request: the agent is gone.
    pub fn close_pending(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pending.lock().unwrap().clear();
    }
}
