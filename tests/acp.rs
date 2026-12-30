//! Slice 2: `dk acp`, driven by a scripted ACP client.

mod common;
use common::{AcpClient, Env};
use serde_json::json;
use std::path::PathBuf;

fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

fn prompt(text: &str) -> serde_json::Value {
    json!([{"type": "text", "text": text}])
}

#[test]
fn initialize_and_unsupported_methods() {
    let e = Env::serving();
    let (_, w) = workspace(&e);
    let mut c = AcpClient::start(&e, &w, &[]);
    let r = c.init(true);
    assert_eq!(r["agentCapabilities"]["loadSession"], true);
    assert!(r["agentCapabilities"]["sessionCapabilities"]["list"].is_object());
    assert_eq!(r["agentCapabilities"]["promptCapabilities"]["image"], false);
    for m in [
        "session/set_mode",
        "session/set_model",
        "session/set_config_option",
        "authenticate",
        "x/y",
    ] {
        let id = c.request(m, json!({}));
        let resp = c.response(id);
        assert_eq!(resp["error"]["code"], -32601, "{m}: {resp}");
    }
}

#[test]
fn outside_any_space_initialize_fails() {
    let e = Env::serving();
    let mut c = AcpClient::start(&e, &e.root().join("home"), &[]);
    let id = c.request(
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {}}),
    );
    let r = c.response(id);
    assert!(
        r["error"]["message"].as_str().unwrap().contains("space"),
        "{r}"
    );
}

#[test]
fn new_in_a_space_starts_a_session_and_prompts_relay() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    // Target by the folder the client runs in.
    let mut c = AcpClient::start(&e, &w.join("api"), &[]);
    c.init(true);
    let r = c.call(
        "session/new",
        json!({"cwd": "/elsewhere", "mcpServers": [{"name": "x"}]}),
    );
    let sid = r["sessionId"].as_str().unwrap().to_string();
    assert_eq!(sid.len(), 12);
    assert!(w.join(format!(".docket/sessions/{sid}.toml")).exists());
    assert!(r.get("modes").is_none() && r.get("configOptions").is_none());
    let id = c.request(
        "session/prompt",
        json!({"sessionId": sid, "prompt": prompt("hi")}),
    );
    let resp = c.response(id);
    assert_eq!(resp["result"]["stopReason"], "end_turn");
    assert!(c.agent_text().contains("echo: hi"));
    // Every message carries the docket ID, never the agent's.
    assert!(c
        .seen
        .iter()
        .filter(|v| v["method"] == "session/update")
        .all(|v| v["params"]["sessionId"] == sid.as_str()));
    // Its own prompt is not echoed back.
    assert!(!c.updates("user_message_chunk").contains("hi"));
    // Logged as sent.
    let log = e.log(&w, &sid);
    assert!(log
        .iter()
        .any(|l| l["message"]["params"]["prompt"][0]["text"] == "hi"));
    // Target by slug, from the project.
    let mut c2 = AcpClient::start(&e, &p, &["w"]);
    c2.init(true);
    let r2 = c2.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    assert_ne!(r2["sessionId"], sid.as_str());
    // Started by the caller.
    let out = e.dk(&["session", "ls"]);
    assert!(out.stdout.contains(&common::me()), "{}", out.stdout);
}

#[test]
fn a_prompts_response_comes_after_all_of_its_turns_output() {
    let e = Env::serving();
    let (_, w) = workspace(&e);
    let mut c = AcpClient::start(&e, &w, &[]);
    c.init(true);
    let r = c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let sid = r["sessionId"].as_str().unwrap().to_string();
    // Much output right before the end, so that both wait for the client at once.
    let all: String = (1..=300).map(|i| format!("{i} ")).collect();
    for turn in 1..=20 {
        c.seen.clear();
        let id = c.request(
            "session/prompt",
            json!({"sessionId": sid, "prompt": prompt("flood 300")}),
        );
        let resp = c.response(id);
        assert_eq!(resp["result"]["stopReason"], "end_turn", "{resp}");
        assert_eq!(c.agent_text(), all, "turn {turn}");
    }
}

#[test]
fn a_session_target_attaches_with_replay_and_sees_other_turns() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let out = e.dk_in(&p, &["session", "new", "w", "--prompt", "before"]);
    let id = Env::id(&out);
    e.until("first turn", || {
        e.dk(&["session", "read", &id])
            .stdout
            .contains("echo: before")
    });
    let mut c = AcpClient::start(&e, &e.root(), &[&id[..4]]);
    c.init(true);
    let r = c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    assert_eq!(r["sessionId"], id.as_str());
    assert!(c.updates("user_message_chunk").contains("before"));
    assert!(c.agent_text().contains("echo: before"));
    // A turn from somebody else.
    e.dk(&["send", &id, "from cli"]).ok();
    c.wait_for("the other prompt", |v| {
        v["params"]["update"]["content"]["text"] == "from cli"
    });
    c.wait_for("its echo", |v| {
        v["params"]["update"]["content"]["text"] == "echo: from cli"
    });
}

#[test]
fn list_and_load_with_replay() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let a = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "one"]));
    let b = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let ended = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    e.dk(&["session", "stop", &ended]).ok();
    e.until("first turn", || {
        e.dk(&["session", "read", &a]).stdout.contains("echo: one")
    });
    let mut c = AcpClient::start(&e, &w, &[]);
    c.init(true);
    let list = c.call("session/list", json!({}));
    let ids: Vec<&str> = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["sessionId"].as_str().unwrap())
        .collect();
    assert!(
        ids.contains(&a.as_str()) && ids.contains(&b.as_str()) && !ids.contains(&ended.as_str()),
        "{list}"
    );
    assert!(list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["cwd"] == w.display().to_string()));
    c.call(
        "session/load",
        json!({"sessionId": a, "cwd": "/", "mcpServers": []}),
    );
    // Each prompt as user_message_chunk, then the agent's updates, in order; the commands the agent reports on
    // starting the session are replayed too, but may land on either side of the first prompt.
    let updates: Vec<&serde_json::Value> = c
        .seen
        .iter()
        .filter(|v| v["method"] == "session/update")
        .collect();
    assert_eq!(
        updates
            .iter()
            .filter(|v| v["params"]["update"]["sessionUpdate"] == "available_commands_update")
            .count(),
        1
    );
    let order: Vec<String> = c
        .seen
        .iter()
        .filter(|v| {
            v["method"] == "session/update"
                && v["params"]["update"]["sessionUpdate"] != "available_commands_update"
        })
        .map(|v| {
            format!(
                "{}:{}",
                v["params"]["update"]["sessionUpdate"].as_str().unwrap(),
                v["params"]["update"]["content"]["text"]
                    .as_str()
                    .unwrap_or("")
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            "user_message_chunk:one",
            "tool_call:",
            "agent_message_chunk:echo: one"
        ]
    );
    // A session of another space cannot be loaded through this target.
    let other = e.project("other", &["web"]);
    e.dk_in(&other, &["ws", "new", "o", "--repo", "web"]).ok();
    let foreign = Env::id(&e.dk_in(&other, &["session", "new", "o"]));
    let id = c.request(
        "session/load",
        json!({"sessionId": foreign, "cwd": "/", "mcpServers": []}),
    );
    assert!(c.response(id)["error"].is_object());
    // Loading an ended session replays it; prompts to it fail with the send message.
    c.call(
        "session/load",
        json!({"sessionId": ended, "cwd": "/", "mcpServers": []}),
    );
    let id = c.request(
        "session/prompt",
        json!({"sessionId": ended, "prompt": prompt("x")}),
    );
    let r = c.response(id);
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is ended; start a new one or fork it"),
        "{r}"
    );
}

#[test]
fn queued_prompts_and_cancel() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let mut a = AcpClient::start(&e, &e.root(), &[&id]);
    a.init(true);
    a.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let mut b = AcpClient::start(&e, &e.root(), &[&id]);
    b.init(true);
    b.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let running = a.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("sleep 5")}),
    );
    a.wait_for("the turn to start", |v| {
        v["params"]["update"]["title"] == "Sleep"
    });
    let queued_a = a.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("from a")}),
    );
    let queued_b = b.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("from b")}),
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    a.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": id}}));
    assert_eq!(a.response(running)["result"]["stopReason"], "cancelled");
    assert_eq!(a.response(queued_a)["result"]["stopReason"], "cancelled");
    // B's queued prompt still runs.
    assert_eq!(b.response(queued_b)["result"]["stopReason"], "end_turn");
    assert!(b.agent_text().contains("echo: from b"));
    assert!(!a.agent_text().contains("echo: from a"));
}

#[test]
fn permission_to_every_client_first_answer_wins() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let mut a = AcpClient::start(&e, &e.root(), &[&id]);
    a.init(false);
    a.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let mut b = AcpClient::start(&e, &e.root(), &[&id]);
    b.init(true);
    b.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    e.dk(&["send", &id, "permission"]).ok();
    let ra = a.wait_for("request at a", |v| {
        v["method"] == "session/request_permission"
    });
    let rb = b.wait_for("request at b", |v| {
        v["method"] == "session/request_permission"
    });
    assert_eq!(ra["params"]["sessionId"], id.as_str());
    b.send(json!({"jsonrpc": "2.0", "id": rb["id"], "result": {"outcome": {"outcome": "selected", "optionId": "reject"}}}));
    a.wait_for("the note", |v| {
        v["params"]["update"]["content"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("answered by") && t.contains("reject"))
    });
    // A's later answer is ignored.
    a.send(json!({"jsonrpc": "2.0", "id": ra["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    e.until("the turn", || {
        e.dk(&["session", "read", &id])
            .stdout
            .contains("permission: reject")
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!e
        .dk(&["session", "read", &id])
        .stdout
        .contains("permission: allow"));
    // The note is not logged.
    let w = p.join("workspaces/w");
    assert!(!e
        .log(&w, &id)
        .iter()
        .any(|l| l.to_string().contains("answered by")));
    // A question goes only to the client with elicitation; the other gets a note.
    e.dk(&["send", &id, "question"]).ok();
    b.wait_for("question at b", |v| v["method"] == "elicitation/create");
    a.wait_for("question note at a", |v| {
        v["params"]["update"]["content"]["text"]
            .as_str()
            .is_some_and(|t| t.contains(&format!("dk session answer {}", &id[..4])))
    });
    assert!(!a.seen.iter().any(|v| v["method"] == "elicitation/create"));
    // Still answerable with dk session answer; B gets the note.
    e.dk(&["session", "answer", &id, "x.md"]).ok();
    b.wait_for("answered note at b", |v| {
        v["params"]["update"]["content"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("answered by"))
    });
}

#[test]
fn an_open_request_is_sent_on_attach() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "permission"]));
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "10"]).code, 2);
    let mut c = AcpClient::start(&e, &e.root(), &[&id]);
    c.init(true);
    c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let r = c.wait_for("the open request", |v| {
        v["method"] == "session/request_permission"
    });
    c.send(json!({"jsonrpc": "2.0", "id": r["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    e.until("the answer", || {
        e.dk(&["session", "read", &id])
            .stdout
            .contains("permission: allow")
    });
}

#[test]
fn stays_attached_after_an_interrupt_and_resumes_on_prompt() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let mut c = AcpClient::start(&e, &e.root(), &[&id]);
    c.init(true);
    c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    e.dk(&["send", &id, "crash"]).ok();
    e.until("interrupted", || e.state_of(&w, &id) == "interrupted");
    let again = c.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("again")}),
    );
    assert_eq!(c.response(again)["result"]["stopReason"], "end_turn");
    assert!(c.agent_text().contains("echo: again"));
}

#[test]
fn interrupted_while_queued_gives_the_send_again_error() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let mut c = AcpClient::start(&e, &e.root(), &[&id]);
    c.init(true);
    c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    // A turn that takes a while, so that the crash and the prompt after it are both queued before the crash.
    c.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("sleep 1")}),
    );
    let running = c.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("crash")}),
    );
    let queued = c.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": prompt("after")}),
    );
    let r = c.response(running);
    assert_eq!(r["result"]["stopReason"], "cancelled", "{r}");
    let q = c.response(queued);
    assert!(
        q["error"]["message"]
            .as_str()
            .unwrap()
            .contains("was interrupted; send again"),
        "{q}"
    );
}

#[test]
fn disconnect_changes_nothing_and_stopping_serve_ends_dk_acp() {
    let mut e = Env::serving();
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    {
        let mut c = AcpClient::start(&e, &e.root(), &[&id]);
        c.init(true);
        c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
        c.request(
            "session/prompt",
            json!({"sessionId": id, "prompt": prompt("sleep 1")}),
        );
        c.wait_for("the turn to start", |v| {
            v["params"]["update"]["title"] == "Sleep"
        });
    }
    e.until("the turn to finish anyway", || {
        e.dk(&["session", "read", &id]).stdout.contains("slept 1")
    });
    assert_eq!(e.state_of(&w, &id), "active");
    // Attached and idle.
    let mut c = AcpClient::start(&e, &e.root(), &[&id]);
    c.init(true);
    c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    // Not attached at all.
    let mut idle = AcpClient::start(&e, &w, &[]);
    idle.init(true);
    e.dk(&["serve", "stop"]).ok();
    e.kill_serve();
    assert!(c.exits_within(5), "attached dk acp did not exit");
    assert!(idle.exits_within(5), "idle dk acp did not exit");
}
