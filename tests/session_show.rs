//! docs/specs/spaces.md, "Showing a session": `dk session show`.

mod common;
use common::Env;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

/// Run `dk` as the agent of a session: with exactly the variables its launcher got.
fn as_agent(e: &Env, id: &str, cwd: &Path, args: &[&str]) -> common::Out {
    let env = std::fs::read_to_string(e.root().join(format!("launcher-env-{id}"))).unwrap();
    let vars: Vec<(&str, &str)> = env.lines().filter_map(|l| l.split_once('=')).collect();
    e.dk_env(cwd, &vars, args)
}

fn show(e: &Env, id: &str) -> String {
    let out = as_agent(e, id, &e.root(), &["session", "show"]);
    out.ok();
    out.stdout
}

fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|l| l.trim_end() == line),
        "{line:?} missing:\n{text}"
    );
}

fn commands(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|l| *l != "commands")
        .skip(1)
        .map(|l| l.trim().split("  ").next().unwrap().to_string())
        .collect()
}

#[test]
fn an_agent_in_a_workspace_sees_its_session_and_what_is_around_it() {
    let e = Env::serving();
    e.bot("po");
    let (p, w) = workspace(&e);
    let new = ["session", "new", "w"];
    let id = Env::id(e.dk_env(&p, &[("DOCKET_BOT_ID", "po")], &new).ok());
    let other = Env::id(e.dk_in(&p, &new).ok());
    let ended = Env::id(e.dk_in(&p, &new).ok());
    e.dk(&["session", "stop", &ended]).ok();

    let text = show(&e, &id);
    has(
        &text,
        &format!("session     {id} (handle {}), this session", &id[..4]),
    );
    has(&text, "state       active, idle");
    has(&text, "harness     fake");
    has(&text, "started by  bot:po");
    has(&text, "space       workspace w");
    has(&text, &format!("folder      {}", w.display()));
    has(&text, &format!("project     proj  {}", p.display()));
    has(&text, "ports       offset 100");
    assert!(
        text.contains("other sessions here") && text.contains(&other[..4]),
        "{text}"
    );
    assert!(!text.contains(&ended[..4]), "{text}");
    assert_eq!(
        commands(&text),
        [
            format!("dk ws show w --project {}", p.display()),
            format!("dk session read {}", &other[..4]),
            "dk notify \"<text>\"".into(),
        ]
    );
    // The commands work as printed.
    as_agent(
        &e,
        &id,
        &e.root(),
        &["ws", "show", "w", "--project", p.to_str().unwrap()],
    )
    .ok();

    // JSON: the same facts, without the commands.
    let v: Value = as_agent(&e, &id, &w, &["session", "show", "--json"])
        .ok()
        .json();
    assert_eq!(v["session"]["id"], json!(id));
    assert_eq!(v["session"]["handle"], json!(id[..4]));
    assert_eq!(v["session"]["current"], true);
    assert_eq!(v["session"]["started_by"], "bot:po");
    assert_eq!(
        v["space"],
        json!({"kind": "workspace", "name": "w", "dir": w, "project": p, "port_offset": 100})
    );
    assert_eq!(v["others"].as_array().unwrap().len(), 1);
    assert_eq!(v["others"][0]["id"], json!(other));
    assert!(v.get("commands").is_none());
}

#[test]
fn a_named_session_is_shown_without_commands_unless_it_is_the_current_one() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let a = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    let b = Env::id(e.dk_in(&p, &["session", "new", "w", "--fork", &a]).ok());

    // From outside any session, by handle.
    let text = e.dk(&["session", "show", &b[..4]]).ok().stdout.clone();
    assert!(text.starts_with(&format!("session     {b} ")), "{text}");
    has(&text, &format!("forked from {a}"));
    assert!(
        !text.contains("this session") && !text.contains("commands"),
        "{text}"
    );
    // From another session.
    let out = as_agent(&e, &a, &p, &["session", "show", &b]);
    assert!(!out.ok().stdout.contains("commands"), "{}", out.stdout);
    // The current one, named.
    let out = as_agent(&e, &a, &p, &["session", "show", &a]);
    assert!(out.ok().stdout.contains("commands"), "{}", out.stdout);
}

#[test]
fn an_agent_in_a_bot_sees_whether_it_is_the_main_session() {
    let e = Env::serving();
    let bot = e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let text = show(&e, &main);
    assert!(
        text.contains("this session, the bot's main session"),
        "{text}"
    );
    has(&text, "space       bot:po");
    has(&text, &format!("folder      {}", bot.display()));
    assert!(
        !text.contains("\nproject ") && !text.contains("\nports "),
        "{text}"
    );
    assert_eq!(commands(&text), ["dk ws ls", "dk notify \"<text>\""]);

    // A second session the bot starts in itself. Nothing offers the bot as the one to reply to: messages say where.
    let own = [("DOCKET_BOT_ID", "po")];
    let second = Env::id(e.dk_env(&bot, &own, &["session", "new", "bot:po"]).ok());
    let text = show(&e, &second);
    assert!(!text.contains("the bot's main session"), "{text}");
    assert!(
        !text.contains("dk bot start") && !text.contains("dk send"),
        "{text}"
    );

    // A main session the bot started itself.
    e.dk_env(&bot, &own, &["bot", "clear", "po"]).ok();
    let main = std::fs::read_to_string(bot.join(".docket/main")).unwrap();
    let text = show(&e, main.trim());
    has(&text, "started by  bot:po");
    // Messages waiting are counted.
    assert!(!text.contains("\nwaiting "), "{text}");
    for t in ["sleep 30", "a", "b"] {
        e.dk(&["send", "bot:po", t]).ok();
    }
    has(&show(&e, main.trim()), "waiting     2 messages");
}

#[test]
fn an_agent_in_a_project_folder_sees_the_project_with_its_path_quoted() {
    let e = Env::serving();
    let p = e.project("my proj", &[]);
    let id = Env::id(
        e.dk(&["session", "new", &format!("project:{}", p.display())])
            .ok(),
    );
    let text = show(&e, &id);
    has(&text, "space       project:my proj");
    has(&text, &format!("folder      {}", p.display()));
    assert!(!text.contains("other sessions here"), "{text}");
    assert_eq!(
        commands(&text)[0],
        format!("dk ws ls --project '{}'", p.display())
    );
}

#[test]
fn it_fails_outside_a_session_for_an_unknown_one_and_without_dk_serve() {
    let mut e = Env::serving();
    let (p, _) = workspace(&e);
    let id = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    for env in [&[][..], &[("DOCKET_SESSION", "")][..]] {
        let out = e.dk_env(&p, env, &["session", "show"]);
        assert_eq!(out.code, 1);
        assert_eq!(
            out.stderr.trim(),
            "dk: not in a docket session (DOCKET_SESSION is not set); name one: dk session show <id>"
        );
    }
    let gone = [("DOCKET_SESSION", "ffffffffffff")];
    let out = e.dk_env(&p, &gone, &["session", "show"]);
    assert!(
        out.fails().stderr.contains("ffffffffffff"),
        "{}",
        out.stderr
    );
    e.kill_serve();
    let out = as_agent(&e, &id, &p, &["session", "show"]);
    assert!(
        out.fails().stderr.contains("dk serve is not running"),
        "{}",
        out.stderr
    );
}
