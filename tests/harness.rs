//! One harness per project: the project's harness is the only one docket starts, reads, and lists.

mod common;
use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::time::Duration;

fn goal(env: &Env) {
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "Retry uploads", "--repo", "api"]);
}

/// The fake `claude agents` also leaves a mark that it was asked.
fn mark_claude_reads(env: &Env) -> std::path::PathBuf {
    let mark = env.base().join("claude-was-read");
    let fake = env.base().join("fake-claude");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\ntouch {}\ncat {}\n",
            mark.display(),
            env.base().join("agents.json").display()
        ),
    )
    .unwrap();
    mark
}

fn records(env: &Env) -> Vec<String> {
    std::fs::read_dir(env.root.join("goals/G/.goal/sessions"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_project_ignores_sessions_of_other_harnesses() {
    let env = Env::new();
    goal(&env);
    // The test environment's opencode does not exist, so the project sees no sessions of its own.
    env.set_harness("opencode");
    let mark = mark_claude_reads(&env);
    let cwd = env.root.join("goals/G");

    // A Claude Code TUI working in the goal folder,
    env.set_claude_agents(
        &json!([{"pid": std::process::id(), "cwd": cwd, "kind": "interactive",
                 "sessionId": "11111111-aaaa", "status": "busy"}])
        .to_string(),
    );
    // an ended Claude Code session's transcript,
    let folder: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let tdir = env.base().join("claude-projects").join(folder);
    std::fs::create_dir_all(&tdir).unwrap();
    std::fs::write(
        tdir.join("22222222-bbbb.jsonl"),
        format!(
            "{}\n",
            json!({"cwd": cwd, "type": "assistant",
            "message": {"content": [{"type": "text", "text": "done"}]}})
        ),
    )
    .unwrap();
    // and a record of a Claude Code session with a turn I have not read.
    std::fs::write(
        cwd.join(".goal/sessions/33333333-cccc.toml"),
        "id = \"33333333-cccc\"\nharness = \"claude\"\nhosted = false\ncreated = 1\nturn_ended_at = 5\n",
    )
    .unwrap();

    assert!(env.sessions("G").is_empty(), "{:?}", env.sessions("G"));
    // A hook report from a Claude Code session in the goal folder changes nothing.
    let mut c = env
        .cmd(&env.root, &["hook", "claude"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(
            json!({"hook_event_name": "Stop", "session_id": "44444444-dddd", "cwd": cwd})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    assert!(c.wait().unwrap().success());
    // Let dk serve poll a few times.
    std::thread::sleep(Duration::from_secs(7));

    assert!(env.sessions("G").is_empty(), "{:?}", env.sessions("G"));
    let g = &env.ls_json()[0];
    assert_ne!(g["status"], "needs-you", "{g}");
    assert!(
        !mark.exists(),
        "dk serve read Claude Code for an opencode project"
    );
    assert_eq!(records(&env), vec!["33333333-cccc.toml".to_string()]);
    assert!(!env.events().contains("\"session."), "{}", env.events());

    // A handle that names only a foreign record says so.
    let out = env.dk(&["show", "33333333"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("session 33333333 belongs to claude; this project uses opencode"),
        "{}",
        stderr(&out)
    );

    // dk done neither refuses because of them nor stops them.
    let out = env.dk(&["done", "G"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(!stdout(&out).contains("stopped"), "{}", stdout(&out));
}

#[test]
fn a_hosted_session_of_another_harness_stays_listed_until_closed() {
    let env = Env::new();
    goal(&env);
    let out = env.dk_ok(&["run", "G", "hello"]);
    let h = out
        .split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    env.wait_activity("G", &h, &["unread"], 20);

    env.set_harness("opencode");
    let s = env.session("G", &h);
    assert_eq!(s["place"], "hosted", "{s}");
    assert_eq!(s["harness"], "claude", "{s}");
    // It cannot be resumed in this project's harness.
    let out = env.dk(&["open", &h]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("belongs to claude; this project uses opencode"),
        "{}",
        stderr(&out)
    );
    assert_eq!(env.session("G", &h)["place"], "hosted");

    env.dk_ok(&["close", &h]);
    assert!(env.sessions("G").is_empty(), "{:?}", env.sessions("G"));
    let out = env.dk(&["reply", &h, "again"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("belongs to claude; this project uses opencode"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn run_cannot_pick_another_harness() {
    let env = Env::new();
    goal(&env);
    for flag in ["--claude", "--opencode"] {
        let out = env.dk(&["run", "G", "hi", flag]);
        assert!(!out.status.success());
        assert!(
            stderr(&out)
                .contains("the harness is set per project: harness = \"claude\" in docket.toml"),
            "{}",
            stderr(&out)
        );
    }
    assert!(env.sessions("G").is_empty());
}

#[test]
fn an_unknown_harness_fails_every_request_in_its_project_only() {
    let env = Env::new();
    goal(&env);
    let other = env.base().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let out = env.cmd(&other, &["init"]).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));

    env.set_harness("pi");
    let want = "unknown harness \"pi\" in docket.toml; docket knows claude, opencode";
    for args in [vec!["ls"], vec!["show", "G"], vec!["run", "G", "hi"]] {
        let out = env.dk(&args);
        assert!(!out.status.success(), "{args:?}");
        assert!(stderr(&out).contains(want), "{args:?}: {}", stderr(&out));
    }
    // The other project carries on, and so does dk serve's poll.
    std::thread::sleep(Duration::from_secs(4));
    let out = env.cmd(&other, &["ls", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.as_array().unwrap().is_empty());
}
