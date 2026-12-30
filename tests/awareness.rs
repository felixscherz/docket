//! How agents know about docket (docs/specs/awareness.md): the note for bots, and `dk skill`.

mod common;

use common::{dk_bin, Env};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_file(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// The note as the spec has it.
fn note() -> String {
    let spec = repo_file("docs/specs/awareness.md");
    let (_, rest) = spec
        .split_once("### The note (NORMATIVE)\n\n```\n")
        .unwrap();
    rest.split_once("\n```").unwrap().0.to_string()
}

fn append() -> Value {
    json!({"mode": "append", "content": [{"type": "text", "text": note()}]})
}

/// `dk serve` whose fake agents record their requests.
fn recording(env: &[(&str, &str)]) -> Env {
    let mut e = Env::serving();
    restart(&mut e, env);
    e
}

fn restart(e: &mut Env, env: &[(&str, &str)]) {
    e.kill_serve();
    let file = e.root().join("requests").display().to_string();
    let mut all = vec![("DOCKET_FAKE_REQUESTS", file.as_str())];
    all.extend(env);
    e.start_serve_with(&all);
}

/// The requests with this method that a session's agent got.
fn requests(e: &Env, session: &str, method: &str) -> Vec<Value> {
    std::fs::read_to_string(e.root().join("requests"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["session"] == session && r["method"] == method)
        .map(|r| r["params"].clone())
        .collect()
}

fn the_request(e: &Env, session: &str, method: &str) -> Value {
    let all = requests(e, session, method);
    assert_eq!(all.len(), 1, "{method}: {all:?}");
    all[0].clone()
}

fn says(e: &Env, session: &str, text: &str) {
    e.until(text, || {
        e.dk(&["session", "read", session]).stdout.contains(text)
    });
}

fn launcher_env(e: &Env, session: &str) -> String {
    std::fs::read_to_string(e.root().join(format!("launcher-env-{session}"))).unwrap()
}

/// A project with a workspace `w`.
fn workspace(e: &Env) -> PathBuf {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    p
}

const TAKES: (&str, &str) = ("DOCKET_FAKE_SYSTEM_PROMPT", "1");

#[test]
fn every_way_to_open_a_bots_session_carries_the_note() {
    let mut e = recording(&[TAKES]);
    e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let other = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    for id in [&main, &other] {
        assert_eq!(the_request(&e, id, "session/new")["systemPrompt"], append());
    }
    // Resumed in a new process, then loaded by an agent that cannot resume.
    restart(&mut e, &[TAKES]);
    e.dk(&["send", &main, "two"]).ok();
    says(&e, &main, "echo: two");
    assert_eq!(
        the_request(&e, &main, "session/resume")["systemPrompt"],
        append()
    );
    restart(&mut e, &[TAKES, ("DOCKET_FAKE_LOAD_ONLY", "1")]);
    e.dk(&["send", &main, "three"]).ok();
    says(&e, &main, "echo: three");
    assert_eq!(
        the_request(&e, &main, "session/load")["systemPrompt"],
        append()
    );
}

#[test]
fn a_fork_gets_the_note_when_it_is_loaded() {
    let e = recording(&[TAKES]);
    e.bot("po");
    let src = Env::id(e.dk(&["session", "new", "bot:po", "--prompt", "one"]).ok());
    says(&e, &src, "echo: one");
    let fork = Env::id(e.dk(&["session", "new", "bot:po", "--fork", &src]).ok());
    assert_eq!(
        the_request(&e, &fork, "session/load")["systemPrompt"],
        append()
    );
    let asked = the_request(&e, &src, "session/fork");
    assert!(asked.get("systemPrompt").is_none(), "{asked}");
    // A stopped source is loaded first, in a process of its own, also with the note.
    e.dk(&["session", "stop", &src]).ok();
    let fork = Env::id(e.dk(&["session", "new", "bot:po", "--fork", &src]).ok());
    assert_eq!(
        the_request(&e, &src, "session/load")["systemPrompt"],
        append()
    );
    assert_eq!(
        the_request(&e, &fork, "session/load")["systemPrompt"],
        append()
    );
    for asked in requests(&e, &src, "session/fork") {
        assert!(asked.get("systemPrompt").is_none(), "{asked}");
    }
}

#[test]
fn an_agent_that_does_not_advertise_it_gets_no_system_prompt() {
    let mut e = recording(&[]);
    e.bot("po");
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let fork = Env::id(e.dk(&["session", "new", "bot:po", "--fork", &id]).ok());
    restart(&mut e, &[]);
    e.dk(&["send", &id, "two"]).ok();
    says(&e, &id, "echo: two");
    for (id, method) in [
        (&id, "session/new"),
        (&id, "session/resume"),
        (&fork, "session/load"),
    ] {
        let asked = the_request(&e, id, method);
        assert!(asked.get("systemPrompt").is_none(), "{asked}");
    }
    // Its launcher is still told where the note is.
    assert!(launcher_env(&e, &id).contains("DOCKET_NOTE="));
}

#[test]
fn sessions_outside_bots_get_nothing_whoever_starts_them() {
    // Also when dk serve itself was started with a note, as by a bot's agent.
    let e = recording(&[TAKES, ("DOCKET_NOTE", "/somewhere/note.md")]);
    let p = workspace(&e);
    let bot = [
        ("DOCKET_BOT_ID", "po"),
        ("DOCKET_NOTE", "/somewhere/note.md"),
    ];
    let target = format!("project:{}", p.display());
    for args in [["session", "new", "w"], ["session", "new", &target]] {
        let id = Env::id(e.dk_env(&p, &bot, &args).ok());
        let asked = the_request(&e, &id, "session/new");
        assert!(asked.get("systemPrompt").is_none(), "{asked}");
        let env = launcher_env(&e, &id);
        assert!(env.contains("DOCKET_STARTED_BY=bot:po"), "{env}");
        assert!(!env.contains("DOCKET_NOTE"), "{env}");
    }
}

#[test]
fn an_agent_that_refuses_the_note_fails_the_start_and_the_resume() {
    let mut e = recording(&[TAKES]);
    let bot = e.bot("po");
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    restart(&mut e, &[("DOCKET_FAKE_SYSTEM_PROMPT", "refuse")]);
    let out = e.dk(&["session", "new", "bot:po"]);
    out.fails();
    assert!(
        out.stderr.contains("cannot apply the system prompt (fake)"),
        "{}",
        out.stderr
    );
    e.dk(&["send", &id, "two"]);
    e.until("the failed resume", || {
        e.record(&bot, &id)["state"].as_str() == Some("error")
    });
}

#[test]
fn the_launcher_of_a_bots_session_gets_the_note_as_a_file() {
    let e = recording(&[TAKES]);
    let bot = e.bot("po");
    e.append_config(&format!(
        "\n[[on]]\nevent = \"session.done\"\nrun = \"env > '{root}/handler-env.new'; mv '{root}/handler-env.new' '{root}/handler-env'\"\n\
         \n[[before_delete]]\nrun = \"env > '{root}/hook-env'\"\n",
        root = e.root().display()
    ));
    let id = Env::id(e.dk(&["bot", "start", "po", "--prompt", "one"]).ok());
    says(&e, &id, "echo: one");
    let file = e.root().join("state/note.md");
    let env = launcher_env(&e, &id);
    assert!(
        env.contains(&format!("DOCKET_NOTE={}\n", file.display())),
        "{env}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), note());
    // Nothing else is left of writing it.
    let left = std::fs::read_dir(e.root().join("state")).unwrap();
    let left = left.filter(|f| {
        f.as_ref()
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("note.md")
    });
    assert_eq!(left.count(), 1);
    // No TUI, also when a bot's agent opens it, no handler and no hook.
    let given = [("DOCKET_NOTE", "/somewhere/note.md")];
    // The reply is there before its turn has ended, and a session with a turn running is not handed over.
    e.dk(&["session", "wait", &id]).ok();
    e.dk_env(&bot, &given, &["session", "open", &id]);
    let tui = std::fs::read_to_string(e.root().join("tui-env")).unwrap();
    assert!(
        tui.contains("DOCKET_SESSION=") && !tui.contains("DOCKET_NOTE"),
        "{tui}"
    );
    e.until("the handler", || e.root().join("handler-env").exists());
    e.dk(&["bot", "rm", "po", "--force"]).ok();
    for f in ["handler-env", "hook-env"] {
        let env = std::fs::read_to_string(e.root().join(f)).unwrap();
        assert!(!env.contains("DOCKET_NOTE"), "{f}: {env}");
    }
}

#[test]
fn without_the_file_the_bot_runs_and_has_no_variable() {
    let mut e = Env::serving();
    e.kill_serve();
    let file = e.root().join("state/note.md");
    std::fs::remove_file(&file).unwrap();
    // A folder in its place, which cannot be replaced by a file.
    std::fs::create_dir(&file).unwrap();
    e.start_serve_with(&[TAKES, ("DOCKET_NOTE", "/somewhere/note.md")]);
    e.bot("po");
    let id = Env::id(e.dk(&["bot", "start", "po", "--prompt", "one"]).ok());
    says(&e, &id, "echo: one");
    assert!(!launcher_env(&e, &id).contains("DOCKET_NOTE"));
    // `dk serve` logs to stderr, which `dk serve restart` sends to serve.log.
    e.kill_serve();
    e.dk(&["serve", "restart"]).ok();
    let log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    assert!(log.contains("cannot write the note for bots"), "{log}");
    e.dk(&["serve", "stop"]).ok();
}

#[test]
fn the_log_has_the_first_prompt_as_typed_and_no_note() {
    let e = recording(&[TAKES]);
    let bot = e.bot("po");
    let id = Env::id(e.dk(&["bot", "start", "po", "--prompt", "one"]).ok());
    says(&e, &id, "echo: one");
    let log = e.log(&bot, &id);
    let prompt = log
        .iter()
        .find(|l| l["message"]["method"] == "session/prompt")
        .unwrap();
    assert_eq!(
        prompt["message"]["params"]["prompt"],
        json!([{"type": "text", "text": "one"}])
    );
    let start = note().lines().next().unwrap().to_string();
    assert!(!log.iter().any(|l| l.to_string().contains(&start)));
    let shown = e.dk(&["session", "read", &id]).stdout;
    assert!(!shown.contains(&start), "{shown}");
}

/// A stub `opencode` that writes the configuration it gets to `<root>/oc-<session>`.
fn stub_opencode(e: &Env) -> PathBuf {
    let dir = e.root().join("oc");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("opencode");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n\
             printf '%s' \"$1:${{OPENCODE_CONFIG_CONTENT-unset}}\" > \"{}/oc-$DOCKET_SESSION\"\n\
             exec \"{}\" __fake-agent\n",
            e.root().display(),
            dk_bin().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    common::first_run(&p);
    dir
}

#[test]
fn the_opencode_launcher_adds_the_note_to_its_instructions() {
    let mut e = Env::serving();
    let path = e.path_with(&stub_opencode(&e));
    e.kill_serve();
    e.start_serve_with(&[("PATH", &path)]);
    let p = workspace(&e);
    e.bot("po");
    let got = |e: &Env, target: &str| {
        let out = e.dk_in(&p, &["session", "new", target, "--harness", "opencode"]);
        std::fs::read_to_string(e.root().join(format!("oc-{}", Env::id(out.ok())))).unwrap()
    };
    let config = got(&e, "bot:po");
    let config: Value = serde_json::from_str(config.strip_prefix("acp:").unwrap()).unwrap();
    let file = e.root().join("state/note.md");
    assert_eq!(config, json!({"instructions": [file]}));
    assert_eq!(got(&e, "w"), "acp:unset");
    // One that is set, even to nothing, stays as it is.
    for set in [r#"{"theme":"x"}"#, ""] {
        e.kill_serve();
        e.start_serve_with(&[("PATH", &path), ("OPENCODE_CONFIG_CONTENT", set)]);
        assert_eq!(got(&e, "bot:po"), format!("acp:{set}"));
    }
}

#[test]
fn the_opencode_launcher_leaves_out_a_path_json_would_need_escaped() {
    let e = Env::new();
    let dir = stub_opencode(&e);
    // The command as docket runs it.
    let acp = docket::config::builtin_launcher("opencode").unwrap().acp;
    for (note, reaches) in [
        ("/a b/note.md", true),
        ("/a\"b/note.md", false),
        ("/a\\b/note.md", false),
    ] {
        let st = Command::new(&acp[0])
            .args(&acp[1..])
            .env("PATH", e.path_with(&dir))
            .env("DOCKET_NOTE", note)
            .env("DOCKET_SESSION", "x")
            .env_remove("OPENCODE_CONFIG_CONTENT")
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(st.success());
        let got = std::fs::read_to_string(e.root().join("oc-x")).unwrap();
        let want = match reaches {
            true => format!("acp:{}", json!({"instructions": [note]})),
            false => "acp:unset".to_string(),
        };
        assert_eq!(got, want);
    }
}

#[test]
fn dk_skill_prints_the_skill_without_a_docket() {
    let e = Env::new();
    let file = repo_file("skills/dk/SKILL.md");
    let (front, body) = file
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap();
    // Outside a session, inside one, and where dk could not even tell which docket it talks to.
    let nowhere = e.root().join("nowhere/dk.sock").display().to_string();
    let envs: [&[(&str, &str)]; 3] = [
        &[],
        &[("DOCKET_SESSION", "abc"), ("DOCKET_SOCKET", &nowhere)],
        &[("DOCKET_STATE_DIR", "/a"), ("DOCKET_CONFIG_DIR", "/b/c")],
    ];
    for env in envs {
        let out = e.dk_env(&e.root(), env, &["skill"]);
        out.ok();
        assert_eq!(out.stdout, body.trim_start());
        assert_eq!(out.stderr, "");
    }
    // The description makes an agent with the skill installed load it for a message.
    let description = front
        .lines()
        .find(|l| l.starts_with("description:"))
        .unwrap();
    assert!(description.contains("[docket: message from"));
}
