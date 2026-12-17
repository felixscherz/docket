//! A fake ACP agent for tests (`dk __fake-agent`). What a prompt says decides what it does:
//!
//! - `crash`: exit at once, mid-turn
//! - `fail`: answer the prompt with an error
//! - `sleep N`: work for N seconds, or until cancelled
//! - `permission`: ask for permission, then report the chosen option
//! - `question`: ask a question (elicitation form), then report the answer
//! - `commands`: announce another list of commands (`deploy` only)
//! - `later N`: end the turn at once, then after N seconds start a turn of its own, as Claude Code does
//!   when a background task finishes, ending with `later: done`
//!
//! After `session/new` and `session/load` it announces two commands, `review` (with an input hint) and `init`.
//! - anything else: a tool call, then `echo: <text>`
//!
//! With `DOCKET_CLAUDE_PROJECTS` set it writes each session's transcript there, as Claude Code does.

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Agent {
    rx: Receiver<Value>,
    backlog: VecDeque<Value>,
    next_id: u64,
}

fn send(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn respond(id: &Value, result: Value) {
    send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn update(session: &str, update: Value) {
    send(
        &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}}),
    );
}

fn announce(session: &str, commands: Value) {
    update(
        session,
        json!({"sessionUpdate": "available_commands_update", "availableCommands": commands}),
    );
}

fn first_commands() -> Value {
    json!([
        {"name": "review", "description": "Review the change", "input": {"hint": "what to review"}},
        {"name": "init", "description": "Write AGENTS.md", "input": null}
    ])
}

/// Each session's transcript file and its last entry's uuid.
type Transcripts = HashMap<String, (std::path::PathBuf, Option<String>)>;
static TRANSCRIPTS: Mutex<Option<Transcripts>> = Mutex::new(None);

fn transcript_open(session: &str, cwd: &str) {
    let Some(base) = std::env::var_os("DOCKET_CLAUDE_PROJECTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(base).join(crate::harness::claude::folder_name(
        std::path::Path::new(cwd),
    ));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{session}.jsonl"));
    let last = std::fs::read_to_string(&path).ok().and_then(|t| {
        t.lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find_map(|v| v["uuid"].as_str().map(str::to_string))
    });
    TRANSCRIPTS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(session.to_string(), (path, last));
    write_entry(session, json!({"type": "permission-mode", "cwd": cwd}));
}

/// Append an entry to the session's transcript, linked to the one before it.
fn write_entry(session: &str, mut entry: Value) {
    let mut map = TRANSCRIPTS.lock().unwrap();
    let Some((path, last)) = map.get_or_insert_with(HashMap::new).get_mut(session) else {
        return;
    };
    if entry["type"] == "user" || entry["type"] == "assistant" {
        let uuid = format!(
            "u{}",
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        entry["uuid"] = json!(uuid);
        entry["parentUuid"] = json!(last.clone());
        entry["sessionId"] = json!(session);
        entry["timestamp"] = json!(crate::paths::now_rfc3339());
        *last = Some(uuid);
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    let _ = writeln!(f, "{entry}");
}

static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn said(session: &str, text: &str) {
    write_entry(
        session,
        json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}),
    );
}

fn chunk(session: &str, text: &str) {
    said(session, text);
    chunk_only(session, text);
}

fn chunk_only(session: &str, text: &str) {
    send(
        &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}}),
    );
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
                // The client must also answer our request with "cancelled"; drain it.
                let _ = self.rx.recv_timeout(Duration::from_secs(1));
                return None;
            }
            self.backlog.push_back(m);
        }
    }

    fn turn(&mut self, id: &Value, session: &str, text: &str) {
        let text = text.trim();
        write_entry(
            session,
            json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": text}}),
        );
        if text == "crash" {
            std::process::exit(3);
        }
        if text == "fail" {
            send(
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "quota exceeded (fake)"}}),
            );
            return;
        }
        if let Some(n) = text.strip_prefix("sleep ") {
            // Progress first, as a real agent streams it: a plan, then a running tool call.
            chunk(session, "I will sleep on it.");
            update(
                session,
                json!({"sessionUpdate": "tool_call", "toolCallId": "s1", "title": format!("Sleep {} seconds", n.trim()), "kind": "execute", "status": "in_progress"}),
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
            update(
                session,
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "s1", "status": "completed"}),
            );
            chunk(session, &format!("slept {}", n.trim()));
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if let Some(n) = text.strip_prefix("later ") {
            let secs: f64 = n.trim().parse().unwrap_or(1.0);
            write_entry(
                session,
                json!({"type": "assistant", "message": {"role": "assistant", "content": [
                    {"type": "tool_use", "id": "bg1", "name": "Bash", "input": {"command": "sleep", "run_in_background": true}}
                ]}}),
            );
            chunk(session, "started in the background");
            respond(id, json!({"stopReason": "end_turn"}));
            let session = session.to_string();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs_f64(secs));
                write_entry(
                    &session,
                    json!({"type": "user", "origin": {"kind": "task-notification"}, "message": {"role": "user", "content":
                        "<task-notification>\n<task-id>bg1</task-id>\n<status>completed</status>\n<summary>Background command \"sleep\" completed (exit code 0)</summary>\n</task-notification>"}}),
                );
                // Streamed in pieces; the transcript has the text block whole, as Claude Code writes it.
                chunk_only(&session, "later: ");
                chunk_only(&session, "done");
                said(&session, "later: done");
            });
            return;
        }
        if text == "commands" {
            announce(
                session,
                json!([{"name": "deploy", "description": "Deploy it", "input": null}]),
            );
            chunk(session, "announced deploy");
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "permission" {
            self.next_id += 1;
            let rid = self.next_id;
            send(
                &json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                    "sessionId": session,
                    "toolCall": {"toolCallId": "t1", "title": "Run rm -rf build", "rawInput": {"command": "rm -rf build"}},
                    "options": [
                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                    ]
                }}),
            );
            match self.await_answer(rid) {
                Some(r) => {
                    chunk(
                        session,
                        &format!(
                            "permission: {}",
                            r["outcome"]["optionId"].as_str().unwrap_or("?")
                        ),
                    );
                    respond(id, json!({"stopReason": "end_turn"}));
                }
                None => respond(id, json!({"stopReason": "cancelled"})),
            }
            return;
        }
        if text == "env" {
            let offset = std::env::var("DOCKET_PORT_OFFSET").unwrap_or_else(|_| "unset".into());
            chunk(session, &format!("DOCKET_PORT_OFFSET={offset}"));
            respond(id, json!({"stopReason": "end_turn"}));
            return;
        }
        if text == "question" {
            self.next_id += 1;
            let rid = self.next_id;
            send(
                &json!({"jsonrpc": "2.0", "id": rid, "method": "elicitation/create", "params": {
                    "mode": "form",
                    "sessionId": session,
                    "message": "Name the new file?",
                    "requestedSchema": {"type": "object", "properties": {
                        "q0": {"type": "string", "title": "File", "oneOf": [
                            {"const": "a.txt", "title": "a.txt"},
                            {"const": "b.txt", "title": "b.txt"}
                        ]},
                        "q0_custom": {"type": "string", "title": "Other"}
                    }}
                }}),
            );
            match self.await_answer(rid) {
                Some(r) => {
                    chunk(session, &format!("answer: {}", r["content"]));
                    respond(id, json!({"stopReason": "end_turn"}));
                }
                None => respond(id, json!({"stopReason": "cancelled"})),
            }
            return;
        }
        chunk(session, "Looking at it.");
        write_entry(
            session,
            json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": "t0", "name": "Read", "input": {"file_path": "GOAL.md"}}
            ]}}),
        );
        send(
            &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "tool_call", "toolCallId": "t0", "title": "Read GOAL.md", "kind": "read"}}}),
        );
        chunk(session, &format!("echo: {text}"));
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
    });
    let mut a = Agent {
        rx,
        backlog: VecDeque::new(),
        next_id: 1000,
    };
    let mut counter = 0;
    while let Some(m) = a.next() {
        let id = m["id"].clone();
        match m["method"].as_str().unwrap_or("") {
            "initialize" => respond(
                &id,
                json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"close": {}}}}),
            ),
            "session/new" => {
                counter += 1;
                let sid = format!("fake{}{counter:04}", std::process::id());
                transcript_open(&sid, m["params"]["cwd"].as_str().unwrap_or("."));
                respond(&id, json!({"sessionId": sid}));
                announce(&sid, first_commands());
            }
            "session/load" => {
                transcript_open(
                    m["params"]["sessionId"].as_str().unwrap_or(""),
                    m["params"]["cwd"].as_str().unwrap_or("."),
                );
                chunk_only(
                    m["params"]["sessionId"].as_str().unwrap_or(""),
                    "(history replayed)",
                );
                respond(&id, json!({}));
                announce(
                    m["params"]["sessionId"].as_str().unwrap_or(""),
                    first_commands(),
                );
            }
            "session/close" => respond(&id, json!({})),
            "session/prompt" => {
                let sid = m["params"]["sessionId"].as_str().unwrap_or("").to_string();
                let text = m["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                a.turn(&id, &sid, &text);
            }
            "" => {}
            _ if !id.is_null() => send(
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}}),
            ),
            _ => {}
        }
    }
    0
}
