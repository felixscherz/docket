//! A fake ACP agent for tests (`dk __fake-agent`). It keeps each session's history in a file under
//! `$DOCKET_STATE_DIR/fake-agent/`, so loading, resuming and forking work across processes.
//!
//! What a prompt says, after the header of a message from another agent, or in the last line of what a group says,
//! decides what it does:
//! - `sleep N`: work for N seconds, or until cancelled
//! - `permission`: ask for permission, then report the chosen option; `permission edit`: the same for an edit,
//!   with its diff
//! - `twice`: ask for permission two times in one turn
//! - `edit`: a tool call with a diff, a location and text output
//! - `work <file>`: a run of tool calls between two messages, with a thought, a plan and a failed call in it; it
//!   waits for the file to exist halfway, and then for a permission
//! - `stop <reason>`: end the turn with that stop reason
//! - `question`: ask a one-field question; `question2`: a two-field question; then report the answer
//! - `crash`: exit at once; `fail`: answer the prompt with an error
//! - `env`: report the `DOCKET_*` variables it sees
//! - `sh <command>`: run the command through `sh -c` in its folder, then report its exit code and output
//! - `recall`: report every earlier prompt of the session
//! - anything else: a tool call, then `echo: <text>`
//!
//! A new session reports two slash commands, `/review` and `/test` (which takes input).
//!
//! Switches: `DOCKET_FAKE_NO_FORK` stops advertising fork; `DOCKET_FAKE_NO_RESUME` rejects
//! `session/resume` and `session/load`; `DOCKET_FAKE_LOAD_ONLY` stops advertising resume, so sessions are loaded;
//! `DOCKET_FAKE_SYSTEM_PROMPT` advertises `systemPrompt`, and `refuse` answers requests that carry one with an error;
//! `DOCKET_FAKE_REQUESTS` names a file that gets every request about a session, one JSON object per line.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

fn send(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn respond(id: &Value, result: Value) {
    send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn error(id: &Value, msg: &str) {
    send(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": msg}}));
}

fn update(session: &str, update: Value) {
    send(
        &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}}),
    );
}

fn chunk(session: &str, text: &str) {
    update(
        session,
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
    );
}

/// The fake's model option, as opencode reports it (with a group, as ACP allows).
fn model_options(current: &str) -> Value {
    json!([{"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": current,
        "options": [{"value": "fake/small", "name": "Fake Small"},
                    {"group": "large", "name": "Large", "options": [{"value": "fake/large", "name": "Fake Large"}]}]}])
}

/// The diff of the fake's edit: one line changed in `src/lib.rs`.
fn edit_diff() -> Value {
    json!({"type": "diff", "path": "/repo/src/lib.rs",
        "oldText": "fn a() {}\nfn b() {\n    old();\n}\n",
        "newText": "fn a() {}\nfn b() {\n    new();\n}\n"})
}

fn store() -> PathBuf {
    crate::paths::state_dir().join("fake-agent")
}

fn history(sid: &str) -> Option<Vec<(String, String)>> {
    let s = std::fs::read_to_string(store().join(format!("{sid}.json"))).ok()?;
    serde_json::from_str(&s).ok()
}

fn save(sid: &str, h: &[(String, String)]) {
    // In one step: tests kill `dk serve`, and this agent with it, at any moment.
    let _ = crate::paths::write_atomic(
        &store().join(format!("{sid}.json")),
        &serde_json::to_string(h).unwrap(),
    );
}

fn push(sid: &str, role: &str, text: &str) {
    let mut h = history(sid).unwrap_or_default();
    h.push((role.into(), text.into()));
    save(sid, &h);
}

struct Agent {
    rx: Receiver<Value>,
    backlog: VecDeque<Value>,
    next_id: u64,
}

impl Agent {
    fn next(&mut self) -> Option<Value> {
        self.backlog.pop_front().or_else(|| self.rx.recv().ok())
    }

    /// Wait for the answer to our request `id`; None when the turn is cancelled first.
    fn await_answer(&mut self, id: u64) -> Option<Value> {
        loop {
            let m = self.rx.recv().ok()?;
            if m["id"].as_u64() == Some(id) && m.get("method").is_none() {
                return Some(m["result"].clone());
            }
            if m["method"] == "session/cancel" {
                return None;
            }
            self.backlog.push_back(m);
        }
    }

    fn say(&self, session: &str, text: &str) {
        chunk(session, text);
        push(session, "agent", text);
    }

    fn turn(&mut self, id: &Value, session: &str, text: &str) {
        let text = text.trim();
        let earlier: Vec<String> = history(session)
            .unwrap_or_default()
            .into_iter()
            .filter(|(r, _)| r == "user")
            .map(|(_, t)| t)
            .collect();
        push(session, "user", text);
        // A message from another agent says after its header what to do.
        let text = match text.split_once('\n') {
            Some((h, t)) if h.starts_with("[docket: message from another agent") => t.trim(),
            // In a group, the last line of what is new does.
            Some((h, t)) if h.starts_with("[docket: you were mentioned in group ") => {
                t.lines().last().unwrap_or("").trim()
            }
            // And one from a person on a shared docket.
            Some((h, t)) if h.starts_with("[docket: message from ") && h.contains(", a user. ") => {
                t.trim()
            }
            _ => text,
        };
        if let Some(m) = text.strip_prefix("model ") {
            update(
                session,
                json!({"sessionUpdate": "config_option_update", "configOptions": model_options(m)}),
            );
            chunk(session, "switched");
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "crash" {
            std::process::exit(3);
        }
        if text == "fail" {
            error(id, "quota exceeded (fake)");
            return;
        }
        if let Some(n) = text.strip_prefix("sleep ") {
            update(
                session,
                json!({"sessionUpdate": "tool_call", "toolCallId": "s1", "title": "Sleep", "kind": "execute", "status": "in_progress"}),
            );
            let until = Instant::now() + Duration::from_secs_f64(n.trim().parse().unwrap_or(1.0));
            loop {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match self.rx.recv_timeout(left) {
                    Ok(m) if m["method"] == "session/cancel" => {
                        respond(id, json!({"stopReason": "cancelled"}));
                        return;
                    }
                    Ok(m) => self.backlog.push_back(m),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => std::process::exit(0),
                }
            }
            self.say(session, &format!("slept {}", n.trim()));
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if let Some(n) = text.strip_prefix("flood ") {
            for i in 1..=n.trim().parse::<u32>().unwrap_or(1) {
                chunk(session, &format!("{i} "));
            }
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if let Some(reason) = text.strip_prefix("stop ") {
            self.say(session, "stopping");
            respond(id, json!({"stopReason": reason.trim()}));
            return;
        }
        if text == "edit" {
            update(
                session,
                json!({"sessionUpdate": "tool_call", "toolCallId": "e1", "title": "Edit src/lib.rs", "kind": "edit",
                    "status": "in_progress", "locations": [{"path": "/repo/src/lib.rs", "line": 3}],
                    "content": [edit_diff()]}),
            );
            update(
                session,
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "e1", "kind": "edit", "status": "completed",
                    "content": [edit_diff(), {"type": "content", "content": {"type": "text", "text": "1 line changed"}}]}),
            );
            self.say(session, "edited");
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if let Some(gate) = text.strip_prefix("work ") {
            let call = |id: &str, title: &str, status: &str| {
                update(
                    session,
                    json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": title, "status": status,
                        "rawInput": {"what": title}}),
                );
            };
            let done = |id: &str| {
                update(
                    session,
                    json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed"}),
                );
            };
            let plan = |status: &str| {
                update(
                    session,
                    json!({"sessionUpdate": "plan", "entries": [
                        {"content": "Fix the bug", "priority": "high", "status": status}]}),
                );
            };
            self.say(session, "starting");
            call("w1", "Read the code", "completed");
            update(
                session,
                json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}),
            );
            call("w2", "Search the docs", "failed");
            plan("pending");
            call("w3", "Run the tests", "in_progress");
            while !std::path::Path::new(gate.trim()).exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            done("w3");
            plan("in_progress");
            call("w4", "Delete the build", "pending");
            self.next_id += 1;
            let rid = self.next_id;
            send(
                &json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                    "sessionId": session,
                    "toolCall": {"toolCallId": "w4"},
                    "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]
                }}),
            );
            if self.await_answer(rid).is_none() {
                respond(id, json!({"stopReason": "cancelled"}));
                return;
            }
            done("w4");
            call("w5", "Write the notes", "completed");
            self.say(session, "all done");
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "twice" {
            for title in ["First", "Second"] {
                self.next_id += 1;
                let rid = self.next_id;
                send(
                    &json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                        "sessionId": session,
                        "toolCall": {"toolCallId": title, "title": title},
                        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]
                    }}),
                );
                if self.await_answer(rid).is_none() {
                    respond(id, json!({"stopReason": "cancelled"}));
                    return;
                }
            }
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "permission" || text == "permission edit" {
            self.next_id += 1;
            let rid = self.next_id;
            let tool = if text == "permission" {
                json!({"toolCallId": "t1", "title": "Run rm -rf build"})
            } else {
                update(
                    session,
                    json!({"sessionUpdate": "tool_call", "toolCallId": "p1", "title": "Edit src/lib.rs",
                        "kind": "edit", "status": "pending", "content": [edit_diff()]}),
                );
                json!({"toolCallId": "p1"})
            };
            send(
                &json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                    "sessionId": session,
                    "toolCall": tool,
                    "options": [
                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                    ]
                }}),
            );
            match self.await_answer(rid) {
                Some(r) => {
                    let o = r["outcome"]["optionId"]
                        .as_str()
                        .unwrap_or("cancelled")
                        .to_string();
                    self.say(session, &format!("permission: {o}"));
                    respond(id, json!({"stopReason": "end_turn"}));
                }
                None => respond(id, json!({"stopReason": "cancelled"})),
            }
            return;
        }
        if text == "question" || text == "question2" {
            self.next_id += 1;
            let rid = self.next_id;
            let schema = if text == "question" {
                json!({"type": "object", "properties": {"name": {"type": "string", "title": "File name"}}, "required": ["name"]})
            } else {
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "title": "File name"},
                    "size": {"type": "number", "title": "Size"}
                }, "required": ["name"]})
            };
            send(
                &json!({"jsonrpc": "2.0", "id": rid, "method": "elicitation/create", "params": {
                    "mode": "form", "sessionId": session, "message": "Name the new file?", "requestedSchema": schema
                }}),
            );
            match self.await_answer(rid) {
                Some(r) => {
                    self.say(session, &format!("answer: {}", r["content"]));
                    respond(id, json!({"stopReason": "end_turn"}));
                }
                None => respond(id, json!({"stopReason": "cancelled"})),
            }
            return;
        }
        if text == "env" {
            let mut vars: Vec<String> = std::env::vars()
                .filter(|(k, _)| {
                    k.starts_with("DOCKET_") && k != "DOCKET_STATE_DIR" && k != "DOCKET_CONFIG_DIR"
                })
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            vars.sort();
            self.say(session, &vars.join("\n"));
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if let Some(cmd) = text.strip_prefix("sh ") {
            let out = std::process::Command::new("sh").arg("-c").arg(cmd).output();
            let said = match out {
                Ok(o) => format!(
                    "exit {}\n{}{}",
                    o.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
                Err(e) => format!("sh failed: {e}"),
            };
            self.say(session, &said);
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "recall" {
            self.say(session, &format!("recall: {}", earlier.join(", ")));
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        update(
            session,
            json!({"sessionUpdate": "tool_call", "toolCallId": "t0", "title": "Read notes", "kind": "read"}),
        );
        self.say(session, &format!("echo: {text}"));
        respond(id, json!({"stopReason": "end_turn"}));
    }
}

pub fn run() -> i32 {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
        std::process::exit(0);
    });
    let no_fork = std::env::var_os("DOCKET_FAKE_NO_FORK").is_some();
    let no_resume = std::env::var_os("DOCKET_FAKE_NO_RESUME").is_some();
    let load_only = std::env::var_os("DOCKET_FAKE_LOAD_ONLY").is_some();
    let system_prompt = std::env::var("DOCKET_FAKE_SYSTEM_PROMPT").ok();
    let requests = std::env::var_os("DOCKET_FAKE_REQUESTS");
    let mut a = Agent {
        rx,
        backlog: VecDeque::new(),
        next_id: 1000,
    };
    let mut counter = 0;
    while let Some(m) = a.next() {
        let id = m["id"].clone();
        let sid = m["params"]["sessionId"].as_str().unwrap_or("").to_string();
        let method = m["method"].as_str().unwrap_or("");
        if let (Some(file), true) = (&requests, method.starts_with("session/")) {
            let entry = json!({"session": std::env::var("DOCKET_SESSION").ok(), "method": method, "params": m["params"]});
            let mut f = std::fs::File::options()
                .create(true)
                .append(true)
                .open(file)
                .unwrap();
            f.write_all(format!("{entry}\n").as_bytes()).unwrap();
        }
        if system_prompt.as_deref() == Some("refuse") && !m["params"]["systemPrompt"].is_null() {
            error(&id, "cannot apply the system prompt (fake)");
            continue;
        }
        match method {
            "initialize" => {
                let mut sc = json!({"close": {}});
                if !load_only {
                    sc["resume"] = json!({});
                }
                if !no_fork {
                    sc["fork"] = json!({});
                }
                if system_prompt.is_some() {
                    sc["systemPrompt"] = json!({});
                }
                respond(
                    &id,
                    json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true, "sessionCapabilities": sc}}),
                );
            }
            "session/new" => {
                counter += 1;
                let sid = format!("fake-{}-{counter}", std::process::id());
                save(&sid, &[]);
                respond(
                    &id,
                    json!({"sessionId": sid, "configOptions": model_options("fake/small")}),
                );
                update(
                    &sid,
                    json!({"sessionUpdate": "available_commands_update", "availableCommands": [
                        {"name": "review", "description": "Review the changes"},
                        {"name": "test", "description": "Run the tests", "input": {"hint": "what to test"}}
                    ]}),
                );
            }
            "session/load" => {
                if no_resume {
                    error(&id, "cannot load (fake)");
                    continue;
                }
                match history(&sid) {
                    Some(h) => {
                        for (role, text) in h {
                            let kind = if role == "user" {
                                "user_message_chunk"
                            } else {
                                "agent_message_chunk"
                            };
                            update(
                                &sid,
                                json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}),
                            );
                        }
                        respond(&id, json!({}));
                    }
                    None => error(&id, "no such session (fake)"),
                }
            }
            "session/resume" => {
                if no_resume {
                    error(&id, "cannot resume (fake)");
                } else if history(&sid).is_some() {
                    respond(&id, json!({}));
                } else {
                    error(&id, "no such session (fake)");
                }
            }
            "session/fork" => match history(&sid) {
                Some(h) => {
                    counter += 1;
                    let new = format!("fake-{}-f{counter}", std::process::id());
                    save(&new, &h);
                    respond(&id, json!({"sessionId": new}));
                }
                None => error(&id, "no such session (fake)"),
            },
            "session/close" => respond(&id, json!({})),
            "session/prompt" => {
                let text: String = m["params"]["prompt"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|b| b["text"].as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                a.turn(&id, &sid, &text);
            }
            "" | "session/cancel" => {}
            _ if !id.is_null() => send(
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}}),
            ),
            _ => {}
        }
    }
    0
}
