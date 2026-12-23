//! Slice 3: bots and their main sessions, forks, and the TUI handover.

mod common;
use common::{AcpClient, Env};
use serde_json::json;
use std::path::{Path, PathBuf};

fn main_of(bot: &Path) -> String {
    std::fs::read_to_string(bot.join(".docket/main"))
        .unwrap()
        .trim()
        .to_string()
}

fn read(e: &Env, id: &str) -> String {
    e.dk(&["session", "read", id]).stdout
}

fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

#[test]
fn bot_start_creates_resumes_and_replaces_the_main_session() {
    let e = Env::serving();
    let p = e.project("proj", &[]);
    let bot = e.root().join("bots/po");
    e.dk(&[
        "bot",
        "new",
        "po",
        "--in",
        bot.parent().unwrap().to_str().unwrap(),
        "--project",
        "proj",
    ])
    .ok();
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    assert_eq!(main_of(&bot), id);
    let env = std::fs::read_to_string(e.root().join(format!("launcher-env-{id}"))).unwrap();
    for want in [
        "DOCKET_BOT_ID=po".to_string(),
        "DOCKET_KIND=bot".to_string(),
        "DOCKET_NAME=po".to_string(),
        "DOCKET_STARTED_BY=me".to_string(),
        format!("DOCKET_DIR={}", bot.display()),
        format!("DOCKET_PROJECT_DIR={}", p.display()),
    ] {
        assert!(env.lines().any(|l| l == want), "{want} missing:\n{env}");
    }
    assert!(!env.contains("DOCKET_PORT_OFFSET"), "{env}");
    let cwd = std::fs::read_to_string(e.root().join(format!("launcher-cwd-{id}"))).unwrap();
    assert_eq!(cwd.trim(), bot.display().to_string());
    // Again: the same session; a prompt is sent.
    let again = Env::id(e.dk(&["bot", "start", "po", "--prompt", "hello"]).ok());
    assert_eq!(again, id);
    e.until("the prompt", || read(&e, &id).contains("echo: hello"));
    // Crashed: resumed, same ID.
    e.dk(&["session", "send", &id, "crash"]).ok();
    e.until("interrupted", || e.state_of(&bot, &id) == "interrupted");
    let again = Env::id(e.dk(&["bot", "start", "po", "--prompt", "recall"]).ok());
    assert_eq!(again, id);
    e.until("the recall", || {
        read(&e, &id).contains("recall: hello, crash")
    });
    // Ended: a new main session.
    e.dk(&["session", "stop", &id]).ok();
    let new = Env::id(e.dk(&["bot", "start", "po"]).ok());
    assert_ne!(new, id);
    assert_eq!(main_of(&bot), new);
    // bot ls shows it.
    let ls = e.dk(&["bot", "ls"]);
    assert!(
        ls.stdout.contains(&new) && ls.stdout.contains("active"),
        "{}",
        ls.stdout
    );
}

#[test]
fn bot_clear_stops_and_starts_a_new_main_session() {
    let e = Env::serving();
    let bot = e.bot("po");
    // With no main session it just starts one.
    let first = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    assert_eq!(main_of(&bot), first);
    let second = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    assert_ne!(first, second);
    assert_eq!(e.state_of(&bot, &first), "ended");
    assert_eq!(e.state_of(&bot, &second), "active");
    assert!(!e.launcher_alive(&first));
}

#[test]
fn a_main_session_that_cannot_be_resumed_is_replaced() {
    let mut e = Env::serving();
    e.capture_events();
    let bot = e.bot("po");
    std::fs::write(
        bot.join("bot.toml"),
        format!(
            "name = \"po\"\n[launchers]\nfake = [\"env\", \"DOCKET_FAKE_NO_RESUME=1\", \"{}\"]\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    let old = Env::id(e.dk(&["bot", "start", "po"]).ok());
    e.kill_serve();
    e.start_serve();
    let new = Env::id(e.dk(&["bot", "start", "po"]).ok());
    assert_ne!(new, old);
    assert_eq!(main_of(&bot), new);
    assert_eq!(e.state_of(&bot, &old), "error");
    let ev = e.wait_event("session.error", |v| {
        v["event"] == "session.error" && v["session"]["id"] == old.as_str()
    });
    assert!(
        ev["data"]["reason"].as_str().unwrap().contains("resume"),
        "{ev}"
    );
}

#[test]
fn the_bots_launcher_wins_and_a_bot_session_in_itself_is_the_bots() {
    let e = Env::serving();
    let bot = e.bot("po");
    std::fs::write(
        bot.join("bot.toml"),
        format!(
            "name = \"po\"\n[launchers]\nfake = [\"sh\", \"-c\", \"touch {root}/bot-launcher-$DOCKET_SESSION; exec {l}\"]\n",
            root = e.root().display(),
            l = e.launcher().display()
        ),
    )
    .unwrap();
    let out = e.dk_env(
        &bot,
        &[("DOCKET_BOT_ID", "po")],
        &["session", "new", "bot:po"],
    );
    out.ok();
    let id = Env::id(&out);
    assert!(e.root().join(format!("bot-launcher-{id}")).exists());
    assert_eq!(e.record(&bot, &id)["started_by"].as_str(), Some("bot:po"));
}

#[test]
fn a_bot_project_that_is_not_found_leaves_project_dir_unset() {
    let e = Env::serving();
    let bot = e.root().join("bots/lost");
    e.dk(&[
        "bot",
        "new",
        "lost",
        "--in",
        bot.parent().unwrap().to_str().unwrap(),
        "--project",
        "nowhere",
    ])
    .ok();
    let id = Env::id(e.dk(&["bot", "start", "lost"]).ok());
    let env = std::fs::read_to_string(e.root().join(format!("launcher-env-{id}"))).unwrap();
    assert!(!env.contains("DOCKET_PROJECT_DIR"), "{env}");
    let log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    assert!(log.contains("warning: bot lost"), "{log}");
}

#[test]
fn a_bot_cannot_create_a_workspace_without_a_project() {
    let e = Env::serving();
    let bot = e.root().join("bots/po");
    let p = e.project("proj", &["api"]);
    e.dk(&[
        "bot",
        "new",
        "po",
        "--in",
        bot.parent().unwrap().to_str().unwrap(),
        "--project",
        p.to_str().unwrap(),
    ])
    .ok();
    // From the bot's folder, the bot's project is not a default.
    let out = e.dk_env(
        &bot,
        &[("DOCKET_BOT_ID", "po")],
        &["ws", "new", "x", "--repo", "api"],
    );
    out.fails();
    assert!(out.stderr.contains("no project"), "{}", out.stderr);
}

#[test]
fn forks_of_running_and_stopped_sessions() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let src = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "one"]));
    e.until("first turn", || read(&e, &src).contains("echo: one"));
    let out = e.dk_in(
        &p,
        &[
            "session",
            "new",
            "w",
            "--fork",
            &src[..4],
            "--prompt",
            "recall",
        ],
    );
    out.ok();
    let fork = Env::id(&out);
    assert_ne!(fork, src);
    let r = e.record(&w, &fork);
    assert_eq!(r["forked_from"].as_str(), Some(src.as_str()));
    assert_ne!(r["acp_session_id"], e.record(&w, &src)["acp_session_id"]);
    // A process of its own.
    assert!(e.root().join(format!("launcher-pid-{fork}")).exists());
    e.until("the fork's recall", || {
        read(&e, &fork).contains("recall: one")
    });
    // Its log starts with a copy of the source's; the load replay is not logged.
    let src_log = e.log(&w, &src);
    let fork_log = e.log(&w, &fork);
    assert_eq!(&fork_log[..src_log.len()], &src_log[..]);
    assert!(!fork_log
        .iter()
        .any(|l| l["message"]["params"]["update"]["sessionUpdate"] == "user_message_chunk"));
    // The source does not know the fork's prompt.
    e.dk(&["session", "send", &src, "recall"]).ok();
    e.until("the source's recall", || {
        read(&e, &src).contains("recall: one")
    });
    assert!(!read(&e, &src).contains("recall: one, recall"));
    // A stopped source: loaded only for the fork, and stays ended.
    e.dk(&["session", "stop", &src]).ok();
    let fork2 = Env::id(
        e.dk_in(
            &p,
            &["session", "new", "w", "--fork", &src, "--prompt", "recall"],
        )
        .ok(),
    );
    e.until("the second fork's recall", || {
        read(&e, &fork2).contains("recall: one, recall")
    });
    assert_eq!(e.state_of(&w, &src), "ended");
}

#[test]
fn forks_that_must_fail_create_nothing() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let src = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let count = || {
        std::fs::read_dir(w.join(".docket/sessions"))
            .unwrap()
            .filter(|f| {
                f.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "toml")
            })
            .count()
    };
    let before = count();
    let out = e.dk_in(
        &p,
        &["session", "new", "w", "--fork", &src, "--harness", "fake"],
    );
    out.fails();
    assert!(out.stderr.contains("--harness"), "{}", out.stderr);
    // Another space's session.
    e.dk_in(&p, &["ws", "new", "w2", "--repo", "api"]).ok();
    e.dk_in(&p, &["session", "new", "w2", "--fork", &src])
        .fails();
    // Without the fork capability.
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "[launchers]\nnofork = [\"env\", \"DOCKET_FAKE_NO_FORK=1\", \"{}\"]\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    let nf = Env::id(&e.dk_in(&p, &["session", "new", "w", "--harness", "nofork"]));
    let before2 = count();
    let out = e.dk_in(&p, &["session", "new", "w", "--fork", &nf]);
    out.fails();
    assert!(
        out.stderr.contains("fork") && out.stderr.contains("loadSession"),
        "{}",
        out.stderr
    );
    assert_eq!(count(), before2);
    // Stopped, without the capability: still nothing.
    e.dk(&["session", "stop", &nf]).ok();
    e.dk_in(&p, &["session", "new", "w", "--fork", &nf]).fails();
    assert_eq!(count(), before2);
    assert_eq!(before + 1, before2);
}

#[test]
fn open_hands_the_session_to_its_tui_for_good() {
    let mut e = Env::serving();
    let (p, w) = workspace(&e);
    std::fs::write(
        p.join("docket.toml"),
        format!("[launchers]\nnotui = [\"{}\"]\n", e.launcher().display()),
    )
    .unwrap();
    // Without tui: refused.
    let nt = Env::id(&e.dk_in(&p, &["session", "new", "w", "--harness", "notui"]));
    let out = e.dk(&["session", "open", &nt]);
    out.fails();
    assert!(out.stderr.contains("no tui"), "{}", out.stderr);
    // While working: refused.
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "sleep 2"]));
    let out = e.dk(&["session", "open", &id]);
    out.fails();
    assert!(
        out.stderr
            .contains(&format!("session {} is working; wait or stop it", &id[..4])),
        "{}",
        out.stderr
    );
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "10"]).code, 0);
    e.capture_events();
    let acp_id = e.record(&w, &id)["acp_session_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Open: the TUI runs here with the session's variables, the launcher ends.
    let out = e.dk_env(
        &e.root(),
        &[("DOCKET_NAME", "leak"), ("DOCKET_BOT_ID", "leak")],
        &["session", "open", &id[..4]],
    );
    assert_eq!(out.code, 5, "the TUI's exit status: {}", out.stderr);
    let env = std::fs::read_to_string(e.root().join("tui-env")).unwrap();
    for want in [
        format!("DOCKET_ACP_SESSION_ID={acp_id}"),
        format!("DOCKET_SESSION={id}"),
        "DOCKET_NAME=w".into(),
        "DOCKET_KIND=workspace".into(),
        "DOCKET_HARNESS=fake".into(),
    ] {
        assert!(env.lines().any(|l| l == want), "{want} missing:\n{env}");
    }
    assert!(!env.contains("DOCKET_BOT_ID"), "{env}");
    assert_eq!(
        std::fs::read_to_string(e.root().join("tui-cwd"))
            .unwrap()
            .trim(),
        w.display().to_string()
    );
    assert_eq!(e.state_of(&w, &id), "handed_over");
    e.until("the launcher to end", || !e.launcher_alive(&id));
    let log = e.log(&w, &id);
    assert_eq!(log.last().unwrap()["note"], "handed to its TUI");
    e.wait_event("session.handed_over", |v| {
        v["event"] == "session.handed_over" && v["session"]["id"] == id.as_str()
    });
    // Never hosted again.
    let out = e.dk(&["session", "send", &id, "x"]);
    out.fails();
    assert!(
        out.stderr.contains(&format!(
            "session {} was handed to its TUI; open it with dk session open",
            &id[..4]
        )),
        "{}",
        out.stderr
    );
    e.dk_in(&p, &["session", "new", "w", "--fork", &id]).fails();
    assert_eq!(e.dk(&["session", "wait", &id]).code, 4);
    let mut c = AcpClient::start(&e, &e.root(), &[&id]);
    c.init(true);
    c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let r = c.request(
        "session/prompt",
        json!({"sessionId": id, "prompt": [{"type": "text", "text": "x"}]}),
    );
    assert!(c.response(r)["error"]["message"]
        .as_str()
        .unwrap()
        .contains("handed to its TUI"));
    drop(c);
    // It stays so across a restart, and opening again runs the TUI again.
    e.kill_serve();
    e.start_serve();
    assert_eq!(e.state_of(&w, &id), "handed_over");
    std::fs::remove_file(e.root().join("tui-env")).unwrap();
    assert_eq!(e.dk(&["session", "open", &id]).code, 5);
    assert!(e.root().join("tui-env").exists());
    assert_eq!(
        e.log(&w, &id)
            .iter()
            .filter(|l| l["note"].is_string())
            .count(),
        1
    );
    // Stopping marks it ended.
    e.dk(&["session", "stop", &id]).ok();
    assert_eq!(e.state_of(&w, &id), "ended");
}

#[test]
fn a_handed_over_main_session_blocks_bot_start_until_clear() {
    let e = Env::serving();
    let bot = e.bot("po");
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    assert_eq!(e.dk(&["session", "open", &id]).code, 5);
    let out = e.dk(&["bot", "start", "po"]);
    out.fails();
    assert!(out.stderr.contains("handed to its TUI"), "{}", out.stderr);
    let new = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    assert_ne!(new, id);
    assert_eq!(e.state_of(&bot, &id), "ended");
}

#[test]
fn dk_acp_with_a_bot_target_attaches_to_its_main_session() {
    let e = Env::serving();
    let bot = e.bot("po");
    let mut c = AcpClient::start(&e, &e.root(), &["bot:po"]);
    c.init(true);
    let r = c.call("session/new", json!({"cwd": "/", "mcpServers": []}));
    let id = r["sessionId"].as_str().unwrap().to_string();
    assert_eq!(main_of(&bot), id);
    let mut c2 = AcpClient::start(&e, &e.root(), &["bot:po"]);
    c2.init(true);
    assert_eq!(
        c2.call("session/new", json!({"cwd": "/", "mcpServers": []}))["sessionId"],
        id.as_str()
    );
}
