//! Slice 2: launchers, sessions, the session log and `dk session` commands.

mod common;
use common::Env;
use std::path::PathBuf;

/// A project with one repository and an active workspace `w`.
fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

fn new_session(e: &Env, p: &std::path::Path, extra: &[&str]) -> String {
    let mut args = vec!["session", "new", "w"];
    args.extend_from_slice(extra);
    let out = e.dk_in(p, &args);
    out.ok();
    Env::id(&out)
}

fn launcher_env(e: &Env, id: &str) -> Vec<String> {
    std::fs::read_to_string(e.root().join(format!("launcher-env-{id}")))
        .unwrap()
        .lines()
        .filter(|l| {
            !l.starts_with("DOCKET_STATE_DIR=")
                && !l.starts_with("DOCKET_CONFIG_DIR=")
                && !l.starts_with("DOCKET_TIMEOUT_SCALE=")
        })
        .map(str::to_string)
        .collect()
}

fn read(e: &Env, id: &str, all: bool) -> String {
    let mut args = vec!["session", "read", id];
    if all {
        args.push("--all");
    }
    let out = e.dk(&args);
    out.ok();
    out.stdout
}

fn wait(e: &Env, id: &str, timeout: Option<&str>) -> i32 {
    let mut args = vec!["session", "wait", id];
    if let Some(t) = timeout {
        args.extend(["--timeout", t]);
    }
    e.dk(&args).code
}

#[test]
fn launcher_gets_exactly_the_variables_in_the_space_folder() {
    let mut e = Env::new();
    e.write_config(&format!(
        "bots = []\nprojects = []\nharness = \"fake\"\n[launchers]\nfake = [\"{}\"]\n",
        e.launcher().display()
    ));
    // Identity variables in dk serve's own environment do not leak.
    e.start_serve_with(&[
        ("DOCKET_NAME", "leak"),
        ("DOCKET_BOT_ID", "leak"),
        ("DOCKET_PORT_OFFSET", "9"),
    ]);
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &[]);
    assert_eq!(id.len(), 12);
    assert!(id
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    let env = launcher_env(&e, &id);
    let want = vec![
        format!("DOCKET_DIR={}", w.display()),
        "DOCKET_HARNESS=fake".to_string(),
        "DOCKET_KIND=workspace".to_string(),
        "DOCKET_NAME=w".to_string(),
        "DOCKET_PORT_OFFSET=100".to_string(),
        format!("DOCKET_PROJECT_DIR={}", p.display()),
        format!("DOCKET_SESSION={id}"),
        "DOCKET_STARTED_BY=me".to_string(),
    ];
    assert_eq!(env, want);
    let cwd = std::fs::read_to_string(e.root().join(format!("launcher-cwd-{id}"))).unwrap();
    assert_eq!(cwd.trim(), w.display().to_string());
    let r = e.record(&w, &id);
    assert_eq!(r["state"].as_str(), Some("active"));
    assert_eq!(r["harness"].as_str(), Some("fake"));
    assert_eq!(r["started_by"].as_str(), Some("me"));
    assert!(r["acp_session_id"].as_str().unwrap().starts_with("fake-"));
    assert_eq!(
        r["launcher"]["acp"][0].as_str(),
        Some(e.launcher().to_str().unwrap())
    );
}

#[test]
fn send_read_wait_and_the_log() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "hello"]);
    assert_eq!(wait(&e, &id, Some("10")), 0);
    assert_eq!(read(&e, &id, false).trim(), "echo: hello");
    // A handle of 4 characters works.
    e.dk(&["session", "send", &id[..4], "second"]).ok();
    assert_eq!(wait(&e, &id, Some("10")), 0);
    e.until("the second turn", || {
        read(&e, &id, false).contains("echo: second")
    });
    let all = read(&e, &id, true);
    assert!(
        all.contains("> hello") && all.contains("[Read notes]") && all.contains("> second"),
        "{all}"
    );
    // The log: prompts out, updates in, turn ends in.
    let log = e.log(&w, &id);
    let prompts: Vec<_> = log
        .iter()
        .filter(|l| l["message"]["method"] == "session/prompt")
        .collect();
    assert_eq!(prompts.len(), 2);
    assert!(prompts
        .iter()
        .all(|l| l["dir"] == "out" && l["time"].is_string()));
    assert!(log
        .iter()
        .any(|l| l["dir"] == "in" && l["message"]["result"]["stopReason"] == "end_turn"));
    assert!(log
        .iter()
        .any(|l| l["dir"] == "in"
            && l["message"]["params"]["update"]["sessionUpdate"] == "tool_call"));
    // Listing.
    let ls = e.dk(&["session", "ls"]);
    assert!(
        ls.stdout.contains("active")
            && ls.stdout.contains("idle")
            && ls.stdout.contains("fake")
            && ls.stdout.contains("me"),
        "{}",
        ls.stdout
    );
}

#[test]
fn sends_queue_in_order() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "sleep 1"]);
    e.dk(&["session", "send", &id, "a"]).ok();
    e.dk(&["session", "send", &id, "b"]).ok();
    let ls = e.dk(&["session", "ls", "w", "--project", "proj"]);
    assert!(ls.stdout.contains("working"), "{}", ls.stdout);
    e.until("both queued turns", || {
        read(&e, &id, false).contains("echo: b")
    });
    let log = e.log(&w, &id);
    let texts: Vec<String> = log
        .iter()
        .filter(|l| l["message"]["method"] == "session/prompt")
        .map(|l| {
            l["message"]["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(texts, ["sleep 1", "a", "b"]);
    // Each prompt went out only after the turn before it ended.
    let idx = |pred: &dyn Fn(&serde_json::Value) -> bool| log.iter().position(pred).unwrap();
    let slept = idx(&|l| l["message"]["params"]["update"]["content"]["text"] == "slept 1");
    let a = idx(&|l| l["message"]["params"]["prompt"][0]["text"] == "a");
    assert!(a > slept);
}

#[test]
fn wait_exit_codes_and_permission_answers() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = new_session(&e, &p, &[]);
    assert_eq!(wait(&e, &id, None), 0, "idle returns at once");
    e.dk(&["session", "send", &id, "sleep 5"]).ok();
    assert_eq!(wait(&e, &id, Some("0.5")), 3);
    e.dk(&["session", "stop", &id]).ok();
    assert_eq!(wait(&e, &id, None), 4);
    let id = new_session(&e, &p, &["--prompt", "permission"]);
    assert_eq!(wait(&e, &id, Some("10")), 2);
    assert_eq!(wait(&e, &id, None), 2, "an open request returns 2 at once");
    let r = read(&e, &id, false);
    assert!(
        r.contains("Permission: Run rm -rf build")
            && r.contains("1. Allow (allow)")
            && r.contains("2. Reject (reject)"),
        "{r}"
    );
    let out = e.dk(&["session", "answer", &id, "3"]);
    out.fails();
    e.dk(&["session", "answer", &id, "1"]).ok();
    assert_eq!(wait(&e, &id, Some("10")), 0);
    e.until("the answer", || {
        read(&e, &id, false).contains("permission: allow")
    });
    e.dk(&["session", "send", &id, "permission"]).ok();
    assert_eq!(wait(&e, &id, Some("10")), 2);
    e.dk(&["session", "answer", &id, "reject"]).ok();
    e.until("the answer", || {
        read(&e, &id, false).contains("permission: reject")
    });
    // The request and its answer are in the log.
    let w = p.join("workspaces/w");
    let log = e.log(&w, &id);
    assert!(log
        .iter()
        .any(|l| l["dir"] == "in" && l["message"]["method"] == "session/request_permission"));
    assert!(log
        .iter()
        .any(|l| l["dir"] == "out" && l["message"]["result"]["outcome"]["optionId"] == "allow"));
}

#[test]
fn questions_take_text_or_json() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "question"]);
    assert_eq!(wait(&e, &id, Some("10")), 2);
    assert!(read(&e, &id, false).contains("Question: Name the new file?"));
    e.dk(&["session", "answer", &id, "notes.md"]).ok();
    e.until("the answer", || {
        read(&e, &id, false).contains(r#"answer: {"name":"notes.md"}"#)
            // The turn ends before the next one is asked for.
            && wait(&e, &id, Some("10")) == 0
    });
    e.dk(&["session", "send", &id, "question2"]).ok();
    assert_eq!(wait(&e, &id, Some("10")), 2);
    // Not matching the schema: refused, and the question stays open.
    e.dk(&["session", "answer", &id, "plain"]).fails();
    e.dk(&["session", "answer", &id, r#"{"other": 1}"#]).fails();
    e.dk(&["session", "answer", &id, r#"{"size": 1}"#]).fails();
    assert_eq!(wait(&e, &id, None), 2);
    e.dk(&["session", "answer", &id, r#"{"name": "a", "size": 3}"#])
        .ok();
    e.until("the answer", || {
        read(&e, &id, false).contains(r#""size":3"#)
    });
}

#[test]
fn stop_ends_the_session() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "sleep 10"]);
    e.dk(&["session", "stop", &id]).ok();
    let r = e.record(&w, &id);
    assert_eq!(r["state"].as_str(), Some("ended"));
    assert!(r["ended"].is_str());
    let out = e.dk(&["session", "send", &id, "more"]);
    out.fails();
    assert!(
        out.stderr.contains(&format!(
            "session {} is ended; start a new one or fork it",
            &id[..4]
        )),
        "{}",
        out.stderr
    );
    let ls = e.dk(&["session", "ls"]);
    assert!(!ls.stdout.contains(&id[..4]), "{}", ls.stdout);
    let ls = e.dk(&["session", "ls", "--all"]);
    assert!(ls.stdout.contains(&id[..4]), "{}", ls.stdout);
}

#[test]
fn launcher_precedence_and_harness_choice() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let marker = |name: &str| {
        format!(
            "[\"sh\", \"-c\", \"touch {root}/{name}-$DOCKET_SESSION; exec {l}\"]",
            root = e.root().display(),
            l = e.launcher().display()
        )
    };
    // The project's launcher for the same harness wins over the user's.
    std::fs::write(
        p.join("docket.toml"),
        format!("[launchers]\nfake = {}\n", marker("project")),
    )
    .unwrap();
    let id = new_session(&e, &p, &[]);
    assert!(e.root().join(format!("project-{id}")).exists());
    // The project's harness wins over the user's; --harness over both.
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"other\"\n[launchers]\nother = {}\nthird = {}\n",
            marker("other"),
            marker("third")
        ),
    )
    .unwrap();
    let id = new_session(&e, &p, &[]);
    assert!(e.root().join(format!("other-{id}")).exists());
    assert_eq!(e.record(&w, &id)["harness"].as_str(), Some("other"));
    let id = new_session(&e, &p, &["--harness", "third"]);
    assert!(e.root().join(format!("third-{id}")).exists());
    // A harness without a launcher fails and names where launchers are set.
    let out = e.dk_in(&p, &["session", "new", "w", "--harness", "nope"]);
    out.fails();
    assert!(
        out.stderr.contains("no launcher for harness nope") && out.stderr.contains("docket.toml"),
        "{}",
        out.stderr
    );
    // A running session keeps the launcher it started with: editing config does not change its record.
    let r = e.record(&w, &id);
    assert_eq!(r["launcher"]["acp"][0].as_str(), Some("sh"));
}

#[test]
fn builtin_launchers_and_default_harness() {
    let mut e = Env::new();
    // No npx on dk serve's PATH, so the built-in launcher fails without downloading anything.
    e.start_serve_with(&[("PATH", "/usr/bin:/bin")]);
    let (p, w) = workspace(&e);
    // With no harness anywhere, claude is chosen; its built-in launcher is recorded.
    let _ = e.dk_in(&p, &["session", "new", "w"]);
    let recs: Vec<_> = std::fs::read_dir(w.join(".docket/sessions"))
        .unwrap()
        .filter_map(|f| f.ok())
        .filter(|f| f.path().extension().is_some_and(|x| x == "toml"))
        .collect();
    assert_eq!(recs.len(), 1);
    let r: toml::Value = toml::from_str(&std::fs::read_to_string(recs[0].path()).unwrap()).unwrap();
    assert_eq!(r["harness"].as_str(), Some("claude"));
    let acp: Vec<&str> = r["launcher"]["acp"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        acp,
        [
            "npx",
            "--yes",
            "@agentclientprotocol/claude-agent-acp@0.117.1"
        ]
    );
    let tui: Vec<&str> = r["launcher"]["tui"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        tui,
        [
            "sh",
            "-c",
            "exec claude --resume \"$DOCKET_ACP_SESSION_ID\""
        ]
    );
    let _ = e.dk(&["session", "stop", r["id"].as_str().unwrap()]);
}

#[test]
fn a_launcher_that_exits_or_hangs_fails_with_its_stderr() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "[launchers]\nbroken = [\"env\", \"FAKE_LAUNCHER_FAIL=boom\", \"{l}\"]\nhangs = [\"env\", \"FAKE_LAUNCHER_HANG=1\", \"{l}\"]\n",
            l = e.launcher().display()
        ),
    )
    .unwrap();
    let out = e.dk_in(&p, &["session", "new", "w", "--harness", "broken"]);
    out.fails();
    assert!(
        out.stderr.contains("launcher broke: boom"),
        "{}",
        out.stderr
    );
    let ls = e.dk(&["session", "ls", "--all"]);
    assert!(ls.stdout.contains("error"), "{}", ls.stdout);
    // 120 s scaled by 0.05 is 6 s.
    let t = std::time::Instant::now();
    let out = e.dk_in(&p, &["session", "new", "w", "--harness", "hangs"]);
    out.fails();
    assert!(out.stderr.contains("120 seconds"), "{}", out.stderr);
    assert!(t.elapsed().as_secs() < 20);
    let errors = std::fs::read_dir(w.join(".docket/sessions"))
        .unwrap()
        .filter_map(|f| f.ok())
        .filter(|f| f.path().extension().is_some_and(|x| x == "toml"))
        .filter(|f| {
            std::fs::read_to_string(f.path())
                .unwrap()
                .contains("state = \"error\"")
        })
        .count();
    assert_eq!(errors, 2);
}

#[test]
fn started_by_follows_the_caller() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let out = e.dk_env(
        &p,
        &[("DOCKET_STARTED_BY", "bot:po")],
        &["session", "new", "w"],
    );
    out.ok();
    let id = Env::id(&out);
    assert_eq!(e.record(&w, &id)["started_by"].as_str(), Some("bot:po"));
    assert!(launcher_env(&e, &id).contains(&"DOCKET_STARTED_BY=bot:po".to_string()));
    let out = e.dk_env(
        &p,
        &[("DOCKET_BOT_ID", "rev"), ("DOCKET_STARTED_BY", "me")],
        &["session", "new", "w"],
    );
    out.ok();
    assert_eq!(
        e.record(&w, &Env::id(&out))["started_by"].as_str(),
        Some("bot:rev")
    );
}

#[test]
fn a_crashed_launcher_makes_it_interrupted_and_send_resumes() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "first"]);
    e.until("the first turn", || {
        read(&e, &id, false).contains("echo: first")
    });
    e.dk(&["session", "send", &id, "crash"]).ok();
    e.until("interrupted", || e.state_of(&w, &id) == "interrupted");
    assert_eq!(wait(&e, &id, None), 4);
    e.dk(&["session", "send", &id, "recall"]).ok();
    e.until("the recall", || {
        read(&e, &id, false).contains("recall: first, crash")
    });
    assert_eq!(e.state_of(&w, &id), "active");
}

#[test]
fn resume_by_load_does_not_log_the_replay() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "[launchers]\nfake = [\"env\", \"DOCKET_FAKE_LOAD_ONLY=1\", \"{}\"]\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    let id = new_session(&e, &p, &["--prompt", "first"]);
    e.until("the first turn", || {
        read(&e, &id, false).contains("echo: first")
    });
    e.dk(&["session", "send", &id, "crash"]).ok();
    e.until("interrupted", || e.state_of(&w, &id) == "interrupted");
    e.dk(&["session", "send", &id, "recall"]).ok();
    e.until("the recall", || {
        read(&e, &id, false).contains("recall: first")
    });
    let log = e.log(&w, &id);
    let echoes = log
        .iter()
        .filter(|l| l["message"]["params"]["update"]["content"]["text"] == "echo: first")
        .count();
    assert_eq!(echoes, 1, "replay was logged");
    assert!(!log
        .iter()
        .any(|l| l["message"]["params"]["update"]["sessionUpdate"] == "user_message_chunk"));
}

#[test]
fn killed_serve_leaves_interrupted_and_a_failed_resume_is_error() {
    let mut e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "first"]);
    e.until("the first turn", || {
        read(&e, &id, false).contains("echo: first")
    });
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "[launchers]\nnoresume = [\"env\", \"DOCKET_FAKE_NO_RESUME=1\", \"{}\"]\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    let bad = new_session(&e, &p, &["--harness", "noresume"]);
    e.kill_serve();
    e.start_serve();
    e.until("both sessions interrupted", || {
        e.state_of(&w, &id) == "interrupted" && e.state_of(&w, &bad) == "interrupted"
    });
    e.dk(&["session", "send", &id, "recall"]).ok();
    e.until("the recall", || {
        read(&e, &id, false).contains("recall: first")
    });
    let out = e.dk(&["session", "send", &bad, "x"]);
    out.fails();
    assert!(out.stderr.contains("cannot resume"), "{}", out.stderr);
    assert_eq!(e.state_of(&w, &bad), "error");
    let out = e.dk(&["session", "send", &bad, "x"]);
    assert!(
        out.stderr.contains("is error; start a new one or fork it"),
        "{}",
        out.stderr
    );
}

#[test]
fn sessions_start_only_in_active_workspaces() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let t = w.join(".docket/workspace.toml");
    let s = std::fs::read_to_string(&t).unwrap();
    std::fs::write(&t, s.replace("state = \"active\"", "state = \"deleting\"")).unwrap();
    let out = e.dk_in(&p, &["session", "new", "w"]);
    out.fails();
    assert!(out.stderr.contains("deleting"), "{}", out.stderr);
}

#[test]
fn export_holds_space_record_repos_and_conversation() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = new_session(&e, &p, &["--prompt", "hi"]);
    e.until("the turn", || read(&e, &id, false).contains("echo: hi"));
    assert_eq!(wait(&e, &id, Some("10")), 0);
    let f = e.root().join("export.json");
    e.dk(&["session", "export", &id, "--out", f.to_str().unwrap()])
        .ok();
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(v["space"]["kind"], "workspace");
    assert_eq!(v["space"]["name"], "w");
    assert_eq!(v["session"]["id"], id.as_str());
    assert!(v["launcher"]["acp"].is_array());
    assert_eq!(v["repos"]["api"]["base"], "main");
    assert_eq!(v["repos"]["api"]["head"].as_str().unwrap().len(), 40);
    let conv = v["conversation"].as_array().unwrap();
    assert_eq!(conv.len(), e.log(&w, &id).len());
    assert!(conv
        .iter()
        .any(|l| l["message"]["params"]["prompt"][0]["text"] == "hi"));
    let out = e.dk(&["session", "export", &id]);
    out.ok();
    assert_eq!(out.json()["session"]["id"], id.as_str());
}
