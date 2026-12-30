//! `dk acp`: an ACP agent on stdio that relays to sessions hosted by `dk serve`.
//! Each attached session has its own connection to `dk serve`.

use crate::protocol::{AttachMsg, Request};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

struct State {
    target: Option<String>,
    project: Option<String>,
    elicitation: bool,
    /// Docket session ID → the writer of its attach connection.
    attached: HashMap<String, mpsc::UnboundedSender<Value>>,
    /// Our request ID to the client → (session, rid).
    asked: HashMap<u64, (String, u64)>,
    /// Requests this client answered itself.
    answered: HashSet<u64>,
    /// Requests sent to the client and not answered by anyone yet.
    shown: HashSet<u64>,
    next_out: u64,
}

type Shared = Arc<Mutex<State>>;

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

fn note(sid: &str, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": sid,
        "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})
}

/// One request to `dk serve` on its own connection.
async fn serve_request(req: Request) -> Result<Value, String> {
    let req = crate::client::line(req).map_err(|e| e.to_string())?;
    let stream = UnixStream::connect(crate::paths::socket_path())
        .await
        .map_err(|_| crate::client::not_running())?;
    let (r, mut w) = stream.into_split();
    let mut line = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    line.push(b'\n');
    w.write_all(&line).await.map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(r).lines();
    let resp = lines
        .next_line()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "dk serve closed the connection".to_string())?;
    let v: Value = serde_json::from_str(&resp).map_err(|e| e.to_string())?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v["data"].clone())
    } else {
        Err(v["error"].as_str().unwrap_or("dk serve failed").to_string())
    }
}

pub fn run(target: Option<String>, project: Option<String>) -> Result<i32> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            let mut stdout = tokio::io::stdout();
            while let Some(v) = out_rx.recv().await {
                let mut line = serde_json::to_vec(&v).unwrap_or_default();
                line.push(b'\n');
                if stdout.write_all(&line).await.is_err() {
                    break;
                }
                let _ = stdout.flush().await;
            }
        });
        let st: Shared = Arc::new(Mutex::new(State {
            target,
            project,
            elicitation: false,
            attached: HashMap::new(),
            asked: HashMap::new(),
            answered: HashSet::new(),
            shown: HashSet::new(),
            next_out: 1,
        }));
        // When dk serve stops or cannot be reached, exit, so the client sees its agent end.
        tokio::spawn(async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if UnixStream::connect(crate::paths::socket_path())
                    .await
                    .is_err()
                {
                    std::process::exit(0);
                }
            }
        });
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let st = st.clone();
            let out = out_tx.clone();
            // Prompts and cancels are passed on in the order they came; neither waits for anything.
            if matches!(
                msg["method"].as_str(),
                Some("session/prompt" | "session/cancel")
            ) {
                client_message(st, out, msg).await;
            } else {
                tokio::spawn(async move { client_message(st, out, msg).await });
            }
        }
        Ok(0)
    })
}

async fn client_message(st: Shared, out: mpsc::UnboundedSender<Value>, msg: Value) {
    let id = msg.get("id").cloned();
    let method = msg
        .get("method")
        .and_then(|m| m.as_str())
        .map(str::to_string);
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    match (method.as_deref(), id) {
        // A response to a request we sent the client.
        (None, Some(id)) => {
            let Some(n) = id.as_u64() else { return };
            let (entry, writer) = {
                let mut s = st.lock().unwrap();
                let e = s.asked.remove(&n);
                if let Some((_, rid)) = &e {
                    s.answered.insert(*rid);
                }
                let w = e.as_ref().and_then(|(sid, _)| s.attached.get(sid).cloned());
                (e, w)
            };
            if let (Some((_, rid)), Some(w)) = (entry, writer) {
                let result = msg
                    .get("result")
                    .cloned()
                    .unwrap_or(json!({"outcome": {"outcome": "cancelled"}}));
                let _ = w.send(
                    AttachMsg::Answer {
                        rid: Some(rid),
                        result,
                        by: Some("an ACP client".into()),
                    }
                    .to_value(),
                );
            }
        }
        (Some("initialize"), Some(id)) => {
            let (target, project) = {
                let mut s = st.lock().unwrap();
                s.elicitation = !params["clientCapabilities"]["elicitation"].is_null();
                (s.target.clone(), s.project.clone())
            };
            match serve_request(Request::AcpCheck { target, project }).await {
                Ok(_) => {
                    let _ = out.send(rpc_result(&id, json!({
                        "protocolVersion": 1,
                        "agentCapabilities": {
                            "loadSession": true,
                            "sessionCapabilities": {"list": {}},
                            "promptCapabilities": {"image": false, "audio": false, "embeddedContext": false}
                        },
                        "authMethods": []
                    })));
                }
                Err(e) => {
                    let _ = out.send(rpc_error(&id, -32603, &e));
                }
            }
        }
        (Some("session/new"), Some(id)) => {
            let (target, project) = {
                let s = st.lock().unwrap();
                (s.target.clone(), s.project.clone())
            };
            match serve_request(Request::AcpNew { target, project }).await {
                Ok(v) => {
                    let sid = v["id"].as_str().unwrap_or("").to_string();
                    match attach(
                        st.clone(),
                        out.clone(),
                        &sid,
                        v["attach"].as_bool().unwrap_or(false),
                        false,
                    )
                    .await
                    {
                        Ok(()) => {
                            let _ = out.send(rpc_result(&id, json!({"sessionId": sid})));
                        }
                        Err(e) => {
                            let _ = out.send(rpc_error(&id, -32603, &e));
                        }
                    }
                }
                Err(e) => {
                    let _ = out.send(rpc_error(&id, -32603, &e));
                }
            }
        }
        (Some("session/load"), Some(id)) => {
            let sid = params["sessionId"].as_str().unwrap_or("").to_string();
            match attach(st.clone(), out.clone(), &sid, true, true).await {
                Ok(()) => {
                    let _ = out.send(rpc_result(&id, json!({})));
                }
                Err(e) => {
                    let _ = out.send(rpc_error(&id, -32603, &e));
                }
            }
        }
        (Some("session/list"), Some(id)) => {
            let (target, project) = {
                let s = st.lock().unwrap();
                (s.target.clone(), s.project.clone())
            };
            match serve_request(Request::AcpList { target, project }).await {
                Ok(v) => {
                    let _ = out.send(rpc_result(&id, json!({"sessions": v})));
                }
                Err(e) => {
                    let _ = out.send(rpc_error(&id, -32603, &e));
                }
            }
        }
        (Some("session/prompt"), Some(id)) => {
            let sid = params["sessionId"].as_str().unwrap_or("").to_string();
            let w = st.lock().unwrap().attached.get(&sid).cloned();
            match w {
                Some(w) => {
                    let _ = w.send(
                        AttachMsg::Prompt {
                            pid: id,
                            blocks: params["prompt"].clone(),
                        }
                        .to_value(),
                    );
                }
                None => {
                    let _ = out.send(rpc_error(
                        &id,
                        -32602,
                        "unknown session; call session/new or session/load",
                    ));
                }
            }
        }
        (Some("session/cancel"), None) => {
            let sid = params["sessionId"].as_str().unwrap_or("").to_string();
            if let Some(w) = st.lock().unwrap().attached.get(&sid).cloned() {
                let _ = w.send(AttachMsg::Cancel.to_value());
            }
        }
        (Some(_), Some(id)) => {
            let _ = out.send(rpc_error(&id, -32601, "Method not found"));
        }
        _ => {}
    }
}

/// Attach to a session: replay its log (when asked), then relay pushes until `dk serve` goes away.
async fn attach(
    st: Shared,
    out: mpsc::UnboundedSender<Value>,
    sid: &str,
    replay: bool,
    check_space: bool,
) -> Result<(), String> {
    if st.lock().unwrap().attached.contains_key(sid) {
        return Ok(());
    }
    let (target, project) = {
        let s = st.lock().unwrap();
        (s.target.clone(), s.project.clone())
    };
    let stream = UnixStream::connect(crate::paths::socket_path())
        .await
        .map_err(|_| crate::client::not_running())?;
    let (r, mut w) = stream.into_split();
    let req = crate::client::line(Request::Attach {
        id: sid.to_string(),
        replay,
        check_space,
        target,
        project,
    })
    .map_err(|e| e.to_string())?;
    let mut line = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    line.push(b'\n');
    w.write_all(&line).await.map_err(|e| e.to_string())?;
    let (wtx, mut wrx) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(v) = wrx.recv().await {
            let mut line = serde_json::to_vec(&v).unwrap_or_default();
            line.push(b'\n');
            if w.write_all(&line).await.is_err() {
                break;
            }
        }
    });
    let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();
    let sid_s = sid.to_string();
    let st2 = st.clone();
    let wtx2 = wtx.clone();
    tokio::spawn(async move {
        let mut ready = Some(ready_tx);
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(m) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match m["type"].as_str() {
                Some("fatal") => {
                    if let Some(t) = ready.take() {
                        let _ = t.send(Err(m["message"].as_str().unwrap_or("").to_string()));
                    }
                    return;
                }
                Some("attached") => {
                    st2.lock()
                        .unwrap()
                        .attached
                        .insert(sid_s.clone(), wtx2.clone());
                    if let Some(t) = ready.take() {
                        let _ = t.send(Ok(()));
                    }
                }
                Some("update") => {
                    let _ = out.send(json!({"jsonrpc": "2.0", "method": "session/update",
                        "params": {"sessionId": sid_s, "update": m["update"]}}));
                }
                Some("user") => {
                    for b in m["blocks"].as_array().cloned().unwrap_or_default() {
                        let _ = out.send(json!({"jsonrpc": "2.0", "method": "session/update",
                            "params": {"sessionId": sid_s, "update": {"sessionUpdate": "user_message_chunk", "content": b}}}));
                    }
                }
                Some("request") => {
                    let rid = m["rid"].as_u64().unwrap_or(0);
                    let method = m["method"].as_str().unwrap_or("").to_string();
                    let elicit = st2.lock().unwrap().elicitation;
                    if method == "elicitation/create" && !elicit {
                        let h = &sid_s[..4.min(sid_s.len())];
                        let _ = out.send(note(
                            &sid_s,
                            &format!(
                                "\n[a question waits for `dk session answer {h}`: {}]\n",
                                m["params"]["message"].as_str().unwrap_or("")
                            ),
                        ));
                        continue;
                    }
                    let mut params = m["params"].clone();
                    params["sessionId"] = json!(sid_s);
                    let n = {
                        let mut s = st2.lock().unwrap();
                        let n = s.next_out;
                        s.next_out += 1;
                        s.asked.insert(n, (sid_s.clone(), rid));
                        s.shown.insert(rid);
                        n
                    };
                    let _ = out.send(
                        json!({"jsonrpc": "2.0", "id": n, "method": method, "params": params}),
                    );
                }
                Some("resolved") => {
                    let rid = m["rid"].as_u64().unwrap_or(0);
                    let (mine, shown) = {
                        let mut s = st2.lock().unwrap();
                        s.asked.retain(|_, (_, r)| *r != rid);
                        (s.answered.remove(&rid), s.shown.remove(&rid))
                    };
                    if shown && !mine {
                        let _ = out.send(note(
                            &sid_s,
                            &format!(
                                "\n[answered by {}: {}]\n",
                                m["by"].as_str().unwrap_or("someone"),
                                m["answer"].as_str().unwrap_or("")
                            ),
                        ));
                    }
                }
                Some("end") => {
                    let pid = m["pid"].clone();
                    let resp = match m["error"].as_str() {
                        Some(e) => rpc_error(&pid, -32603, e),
                        None => rpc_result(&pid, json!({"stopReason": m["stopReason"]})),
                    };
                    let _ = out.send(resp);
                }
                _ => {}
            }
        }
        // dk serve went away: the client sees its agent end.
        if ready.is_none() {
            std::process::exit(0);
        }
        if let Some(t) = ready.take() {
            let _ = t.send(Err("dk serve closed the connection".into()));
        }
    });
    let _ = wtx;
    ready_rx.await.map_err(|_| "attach failed".to_string())?
}
