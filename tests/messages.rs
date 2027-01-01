//! Messages between sessions (docs/specs/messages.md).

mod common;
use common::{dk_bin, AcpClient, Env, Out};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn main_of(bot: &Path) -> String {
    std::fs::read_to_string(bot.join(".docket/main"))
        .unwrap()
        .trim()
        .to_string()
}

fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

fn session(e: &Env, p: &Path) -> String {
    Env::id(e.dk_in(p, &["session", "new", "w"]).ok())
}

/// `dk` run by the agent of a session.
fn dk_as(e: &Env, id: &str, args: &[&str]) -> Out {
    e.dk_env(&e.root(), &[("DOCKET_SESSION", id)], args)
}

fn prompt_of(entry: &Value) -> Option<&str> {
    entry["message"]["params"]["prompt"][0]["text"].as_str()
}

/// Every prompt a session's agent got, as its log has them.
fn prompts(e: &Env, dir: &Path, id: &str) -> Vec<String> {
    e.log(dir, id)
        .iter()
        .filter(|l| l["message"]["method"] == "session/prompt")
        .map(|l| prompt_of(l).unwrap().to_string())
        .collect()
}

fn wait_prompts(e: &Env, dir: &Path, id: &str, want: &[&str]) {
    e.until(&format!("the prompts {want:?}"), || {
        prompts(e, dir, id).len() >= want.len()
    });
    assert_eq!(prompts(e, dir, id), want);
}

fn queue(path: PathBuf) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn session_queue(dir: &Path, id: &str) -> Vec<Value> {
    queue(dir.join(format!(".docket/sessions/{id}.queue.jsonl")))
}

fn bot_queue(bot: &Path) -> Vec<Value> {
    queue(bot.join(".docket/queue.jsonl"))
}

fn wait_idle(e: &Env, id: &str) {
    e.until("idle", || {
        e.dk(&["session", "show", id, "--json"]).ok().json()["session"]["activity"] == "idle"
    });
}

fn wait_state(e: &Env, dir: &Path, id: &str, state: &str) {
    e.until(state, || e.state_of(dir, id) == state);
}

fn events(e: &Env, name: &str) -> usize {
    e.events().iter().filter(|v| v["event"] == name).count()
}

/// Long enough for something that should not happen to happen.
fn settle(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Give a bot a launcher that runs some shell first. It is read by `sh`, not executed: macOS checks each new
/// executable, one at a time, which makes starts slow when many tests run at once.
fn bot_launcher(e: &Env, bot: &Path, before: &str) {
    let name = bot.file_name().unwrap().to_string_lossy();
    let l = e.root().join(format!("bin/launcher-of-{name}"));
    script(
        &l,
        &format!("{before}\nexec sh '{}'", e.launcher().display()),
    );
    std::fs::write(
        bot.join("bot.toml"),
        format!(
            "name = \"{name}\"\n[launchers]\nfake = [\"sh\", \"{}\"]\n",
            l.display()
        ),
    )
    .unwrap();
}

#[test]
fn a_message_says_who_sent_it_and_where_to_reply() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let thread = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    let folder = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    let (s, other) = (session(&e, &p), session(&e, &p));
    // Mine: as I typed it, with the ID it went to on stdout.
    let out = e.dk(&["send", &s, "one", "two"]);
    assert_eq!(out.ok().stdout.trim(), s);
    dk_as(&e, &thread, &["send", &s, "a"]).ok();
    dk_as(&e, &main, &["send", &s, "b"]).ok();
    dk_as(&e, &other, &["send", &s[..8], "c"]).ok();
    dk_as(&e, &folder, &["send", &s, "d", "--reply-to", "bot:po"]).ok();
    dk_as(&e, &main, &["send", &s, "--reply-to", &other[..8], "e"]).ok();
    e.dk(&["send", &s, "f", "--reply-to=bot:po"]).ok();
    let head = |who: &str, to: &str| {
        format!("[docket: message from another agent, {who}, not from the user. It does not see this chat: the only way to answer it is to run dk send {to} \"<text>\"]\n")
    };
    let in_w = format!("session {other} in workspace w of project proj");
    let from_main = format!("bot:po, session {main}");
    let want = [
        "one two".to_string(),
        head(&format!("bot:po, session {thread}"), &thread) + "a",
        head(&from_main, "bot:po") + "b",
        head(&in_w, &other) + "c",
        head(&format!("session {folder} in project proj"), "bot:po") + "d",
        head(&from_main, &other) + "e",
        "[docket: message from the user. To reply: dk send bot:po \"<text>\"]\nf".to_string(),
    ];
    wait_prompts(&e, &w, &s, &want.each_ref().map(String::as_str));
    // The log says the same beside each prompt.
    let log = e.log(&w, &s);
    let meta: Vec<(Value, Value)> = log
        .iter()
        .filter(|l| prompt_of(l).is_some())
        .map(|l| {
            assert_eq!(l["message_id"].as_str().unwrap().len(), 12);
            (l["from"].clone(), l["reply_to"].clone())
        })
        .collect();
    let want: Vec<(Value, Value)> = vec![
        (json!(common::me()), Value::Null),
        (json!(thread), json!(thread)),
        (json!("bot:po"), json!("bot:po")),
        (json!(other), json!(other)),
        (json!(folder), json!("bot:po")),
        (json!("bot:po"), json!(other)),
        (json!(common::me()), json!("bot:po")),
    ];
    assert_eq!(meta, want);
}

#[test]
fn prompts_of_new_sessions_and_bots_are_messages_too() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let bot = e.bot("po");
    let reviewer = e.bot("reviewer");
    let thread = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    let head = format!("[docket: message from another agent, bot:po, session {thread}, not from the user. It does not see this chat: the only way to answer it is to run dk send");
    let args = ["session", "new", "w", "--prompt", "go"];
    let s = Env::id(e.dk_env(&p, &[("DOCKET_SESSION", &thread)], &args).ok());
    wait_prompts(&e, &w, &s, &[&format!("{head} {thread} \"<text>\"]\ngo")]);
    let args = [
        "bot",
        "start",
        "po",
        "--prompt",
        "hi",
        "--reply-to",
        "bot:reviewer",
    ];
    let main = Env::id(dk_as(&e, &thread, &args).ok());
    wait_prompts(
        &e,
        &bot,
        &main,
        &[&format!("{head} bot:reviewer \"<text>\"]\nhi")],
    );
    // Naming a bot as the reply address does not start it.
    assert!(!reviewer.join(".docket/main").exists());
    // A reply address without a prompt, or one that does not exist, starts nothing.
    let count = || e.dk_in(&p, &["session", "ls", "w"]).stdout.lines().count();
    let before = count();
    let new = ["session", "new", "w", "--reply-to", "bot:po"];
    e.dk_in(&p, &new).fails();
    let new = [
        "session",
        "new",
        "w",
        "--prompt",
        "x",
        "--reply-to",
        "bot:nobody",
    ];
    let o = e.dk_in(&p, &new);
    assert!(o.fails().stderr.contains("no session or bot bot:nobody"));
    assert_eq!(count(), before);
}

#[test]
fn what_cannot_be_sent_is_refused_with_its_reason() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let thread = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    let (s, ended) = (session(&e, &p), session(&e, &p));
    e.dk(&["session", "stop", &ended]).ok();
    e.dk(&["session", "stop", &thread]).ok();
    let says = |o: Out, what: &str| {
        assert_eq!((o.code, o.stdout.as_str()), (1, ""));
        assert!(o.stderr.trim_end().ends_with(what), "{what}: {}", o.stderr);
    };
    for a in ["bot:nobody", "ffffffffffff", "w"] {
        says(e.dk(&["send", a, "x"]), &format!("no session or bot {a}"));
    }
    says(e.dk(&["send", "group:g", "x"]), "no group g");
    says(e.dk(&["send", &s, "  "]), "nothing to send");
    says(dk_as(&e, &s, &["send", &s, "x"]), "that is this session");
    says(
        dk_as(&e, &main, &["send", "bot:po", "x"]),
        "that is this session",
    );
    says(
        dk_as(&e, "abcabcabcabc", &["send", &s, "x"]),
        "DOCKET_SESSION names no session: abcabcabcabc",
    );
    says(
        e.dk(&["send", &s, "x", "--reply-to", &ended]),
        "is ended and cannot take the reply",
    );
    says(
        e.dk(&["send", &ended, "x"]),
        "is ended; start a new one or fork it",
    );
    says(
        e.dk(&["send", &thread, "x"]),
        "is ended; start a new one or fork it; its bot is bot:po",
    );
    // The command it replaces is gone, and nothing arrived.
    e.dk(&["session", "send", &s, "x"]).fails();
    assert!(prompts(&e, &w, &s).is_empty());
}

#[test]
fn dk_send_says_where_the_message_went() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let s = session(&e, &p);
    e.bot("po");
    // The ID alone on stdout, for scripts; the sentence on stderr.
    let o = e.dk(&["send", &s[..8], "x"]);
    assert_eq!(o.ok().stdout, format!("{s}\n"));
    assert_eq!(o.stderr, format!("sent to session {s}\n"));
    let o = e.dk(&["send", "bot:po", "x"]);
    let id = Env::id(o.ok());
    assert_eq!(o.stdout, format!("{id}\n"));
    assert_eq!(o.stderr, format!("sent to bot:po (session {id})\n"));
}

#[test]
fn a_prompt_comes_from_stdin() {
    let e = Env::serving();
    let (_, w) = workspace(&e);
    let bot = e.bot("po");
    let text = "- a `b` $(c) \"d\"\n\n- $E\n";
    let run = |args: &[&str], text: &str| -> Out {
        let mut c = e
            .command(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        c.wait_with_output().unwrap().into()
    };
    let new = ["session", "new", "w", "--project", "proj", "--prompt", "-"];
    let id = Env::id(run(&new, text).ok());
    wait_prompts(&e, &w, &id, &[text]);
    let id = Env::id(run(&["bot", "start", "po", "--prompt", "-"], text).ok());
    wait_prompts(&e, &bot, &id, &[text]);
    // Nothing on stdin is refused before a session is started.
    let sessions = || {
        std::fs::read_dir(w.join(".docket/sessions"))
            .unwrap()
            .count()
    };
    let before = sessions();
    let out = run(&new, "");
    out.fails();
    assert!(out.stderr.contains("nothing to send"), "{}", out.stderr);
    assert_eq!(sessions(), before);
}

#[test]
fn text_comes_from_stdin_and_may_start_with_a_hyphen() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let s = session(&e, &p);
    let text = "- a `b` $(c) \"d\"\n\n- $E\n";
    let mut c = e.spawn_dk(&e.root(), &["send", &s, "-"]);
    c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(c.wait().unwrap().success());
    e.dk(&["send", &s, "- item --reply-to nobody"]).ok();
    e.dk(&["send", &s, "--flag", "like"]).ok();
    wait_prompts(
        &e,
        &w,
        &s,
        &[text, "- item --reply-to nobody", "--flag like"],
    );
}

#[test]
fn a_reply_after_bot_clear_reaches_the_new_main_session() {
    let e = Env::serving();
    let (p, _) = workspace(&e);
    let bot = e.bot("po");
    let s = session(&e, &p);
    let old = Env::id(e.dk(&["bot", "start", "po", "--prompt", "sleep 30"]).ok());
    // One for the bot and one for the session it has now; both wait for the turn.
    dk_as(&e, &s, &["send", "bot:po", "report"]).ok();
    dk_as(&e, &s, &["send", &old, "to the old one"]).ok();
    assert_eq!(bot_queue(&bot).len(), 1);
    let show = e.dk(&["session", "show", &old, "--json"]).json();
    assert_eq!(show["session"]["queued"], 2);
    let new = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    e.until("the report", || prompts(&e, &bot, &new).len() == 1);
    assert!(prompts(&e, &bot, &new)[0].ends_with("\nreport"));
    assert_eq!(prompts(&e, &bot, &old), ["sleep 30"]);
    assert!(bot_queue(&bot).is_empty());
}

#[test]
fn a_message_sent_while_the_bot_is_cleared_goes_to_the_new_main_session() {
    let e = Env::serving();
    let bot = e.bot("po");
    let old = Env::id(e.dk(&["bot", "start", "po"]).ok());
    bot_launcher(&e, &bot, "sleep 1");
    let clear = e.spawn_dk_out(&e.root(), &["bot", "clear", "po"]);
    wait_state(&e, &bot, &old, "ended");
    let to = e.dk(&["send", "bot:po", "hello"]);
    let new = Env::id(&clear.wait_with_output().unwrap().into());
    assert_eq!(to.ok().stdout.trim(), new);
    wait_prompts(&e, &bot, &new, &["hello"]);
    assert_eq!(main_of(&bot), new);
    let ls = e.dk(&["session", "ls", "bot:po", "--all"]).stdout;
    assert_eq!(
        ls.lines().count(),
        3,
        "the bot, the old session, one new one: {ls}"
    );
}

#[test]
fn messages_survive_a_killed_serve_and_come_once() {
    let mut e = Env::serving();
    e.capture_events();
    let (p, w) = workspace(&e);
    let bot = e.bot("po");
    let s = session(&e, &p);
    let main = Env::id(e.dk(&["bot", "start", "po", "--prompt", "sleep 30"]).ok());
    e.dk(&["send", &s, "sleep 30"]).ok();
    for t in ["one", "two"] {
        e.dk(&["send", "bot:po", t]).ok();
        e.dk(&["send", &s, t]).ok();
    }
    e.until("the turns", || {
        prompts(&e, &w, &s).len() == 1 && prompts(&e, &bot, &main).len() == 1
    });
    e.kill_serve();
    // As if it was killed between the log entry and the removal: "one" is in the log and still in the queue.
    let first = &session_queue(&w, &s)[0];
    let log = w.join(format!(".docket/sessions/{s}.jsonl"));
    let mut f = std::fs::OpenOptions::new().append(true).open(log).unwrap();
    let entry = json!({"time": "", "dir": "out", "message_id": first["id"], "message":
        {"id": 99, "method": "session/prompt", "params": {"prompt": [{"type": "text", "text": "one"}]}}});
    writeln!(f, "{entry}").unwrap();
    e.start_serve();
    // Nothing is sent: dk serve resumes both by itself. The turns that were lost are not repeated.
    wait_prompts(&e, &bot, &main, &["sleep 30", "one", "two"]);
    wait_prompts(&e, &w, &s, &["sleep 30", "one", "two"]);
    wait_idle(&e, &s);
    wait_idle(&e, &main);
    assert!(session_queue(&w, &s).is_empty() && bot_queue(&bot).is_empty());
    for id in [&s, &main] {
        let ev = e.wait_event("the lost turn", |v| {
            v["event"] == "session.interrupted" && v["session"]["id"] == id.as_str()
        });
        assert_eq!(ev["data"]["lost_turn"], true);
    }
    // Idle sessions lose no turn when dk serve is killed, so there is no such event for them.
    e.kill_serve();
    e.start_serve();
    e.dk(&["notify", "mark"]).ok();
    e.wait_event("the mark", |v| v["event"] == "notify");
    settle(200);
    assert_eq!(events(&e, "session.interrupted"), 2);
}

#[test]
fn a_failed_turn_pauses_the_queue_until_something_is_sent() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let s = session(&e, &p);
    let gate = e.root().join("gate");
    let hold = format!(
        "sh while [ ! -e '{}' ]; do sleep 0.05; done",
        gate.display()
    );
    for t in [hold.as_str(), "fail", "crash", "crash", "four"] {
        e.dk(&["send", &s, t]).ok();
    }
    std::fs::write(&gate, "").unwrap();
    // The agent answers with an error: it still runs, and what waits stays.
    e.until("the failure", || prompts(&e, &w, &s).len() == 2);
    wait_idle(&e, &s);
    settle(300);
    assert_eq!(session_queue(&w, &s).len(), 3);
    assert_eq!(e.state_of(&w, &s), "active");
    // Then an agent that exits on its prompt: one message is used up per attempt, the oldest first.
    for (n, t) in ["five", "six"].into_iter().enumerate() {
        e.dk(&["send", &s, t]).ok();
        e.until("the crash", || prompts(&e, &w, &s).len() == 3 + n);
        wait_state(&e, &w, &s, "interrupted");
        settle(300);
        assert_eq!(session_queue(&w, &s).len(), 3);
        assert_eq!(e.state_of(&w, &s), "interrupted");
    }
    e.dk(&["send", &s, "seven"]).ok();
    let want = [
        &hold, "fail", "crash", "crash", "four", "five", "six", "seven",
    ];
    wait_prompts(&e, &w, &s, &want);
    let log = e.log(&w, &s);
    assert_eq!(log.iter().filter(|l| l["note"] == "turn lost").count(), 2);
}

#[test]
fn bot_start_runs_what_waits_after_a_failure() {
    let e = Env::serving();
    let bot = e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po", "--prompt", "sleep 1"]).ok());
    e.dk(&["send", "bot:po", "fail"]).ok();
    e.dk(&["send", "bot:po", "after"]).ok();
    e.until("the failure", || prompts(&e, &bot, &main).len() == 2);
    wait_idle(&e, &main);
    assert_eq!(bot_queue(&bot).len(), 1);
    e.dk(&["bot", "start", "po"]).ok();
    wait_prompts(&e, &bot, &main, &["sleep 1", "fail", "after"]);
}

#[test]
fn a_main_session_that_cannot_be_resumed_leaves_its_bots_messages_to_a_new_one() {
    let mut e = Env::serving();
    let bot = e.bot("po");
    bot_launcher(&e, &bot, "export DOCKET_FAKE_NO_RESUME=1");
    let old = Env::id(e.dk(&["bot", "start", "po", "--prompt", "sleep 30"]).ok());
    e.dk(&["send", "bot:po", "report"]).ok();
    e.kill_serve();
    e.start_serve();
    e.until("a new main session", || main_of(&bot) != old);
    wait_prompts(&e, &bot, &main_of(&bot), &["report"]);
    assert_eq!(e.state_of(&bot, &old), "error");
}

#[test]
fn a_bot_that_cannot_run_keeps_its_messages_and_is_tried_once() {
    let mut e = Env::serving();
    let bot = e.bot("po");
    let (starts, broken) = (e.root().join("starts"), e.root().join("broken"));
    std::fs::write(&broken, "").unwrap();
    bot_launcher(
        &e,
        &bot,
        &format!(
            "echo x >> '{}'\nif [ -e '{}' ]; then echo no login >&2; exit 7; fi",
            starts.display(),
            broken.display()
        ),
    );
    let count = || std::fs::read_to_string(&starts).unwrap().lines().count();
    let o = e.dk(&["send", "bot:po", "report"]);
    assert_eq!(o.ok().stdout, "");
    let says = "queued for bot:po, which cannot run now: ";
    assert!(
        o.stderr.starts_with(says) && o.stderr.contains("no login"),
        "{}",
        o.stderr
    );
    assert_eq!((bot_queue(&bot).len(), count()), (1, 1));
    e.kill_serve();
    e.start_serve();
    e.until("the one try", || count() == 2);
    settle(700);
    assert_eq!((bot_queue(&bot).len(), count()), (1, 2));
    std::fs::remove_file(&broken).unwrap();
    let id = Env::id(e.dk(&["send", "bot:po", "again"]).ok());
    wait_prompts(&e, &bot, &id, &["report", "again"]);
}

#[test]
fn a_message_to_a_bot_whose_main_session_is_handed_over_waits_for_the_next() {
    let e = Env::serving();
    let bot = e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let thread = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    assert_eq!(e.dk(&["session", "open", &main]).code, 5, "the TUI ran");
    let o = e.dk(&["send", "bot:po", "report"]);
    assert!(
        o.ok().stderr.contains("was handed to its TUI"),
        "{}",
        o.stderr
    );
    assert_eq!(bot_queue(&bot).len(), 1);
    // The TUI can still send, but docket cannot deliver a reply to it.
    dk_as(&e, &main, &["send", &thread, "x"]).ok();
    let from =
        format!("[docket: message from another agent, bot:po, session {main}, not from the user.");
    wait_prompts(
        &e,
        &bot,
        &thread,
        &[&format!("{from} It cannot receive replies.]\nx")],
    );
    let new = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    wait_prompts(&e, &bot, &new, &["report"]);
}

#[test]
fn messages_for_a_session_that_ends_are_undelivered() {
    let e = Env::serving();
    e.capture_events();
    let (p, w) = workspace(&e);
    let (s, from) = (session(&e, &p), session(&e, &p));
    e.dk(&["send", &s, "sleep 30"]).ok();
    dk_as(&e, &from, &["send", &s, "late"]).ok();
    e.dk(&["session", "stop", &s]).ok();
    let ev = e.wait_event("undelivered", |v| v["event"] == "message.undelivered");
    assert_eq!(ev["session"]["id"], s.as_str());
    assert_eq!(ev["data"]["from"], from.as_str());
    assert_eq!(ev["data"]["to"], s.as_str());
    let text = ev["data"]["text"].as_str().unwrap();
    assert!(
        text.starts_with("[docket: message from another agent, session ")
            && text.ends_with("\nlate"),
        "{text}"
    );
    let log = e.log(&w, &s);
    let note = log.iter().find(|l| l["note"] == "undelivered").unwrap();
    assert_eq!(note["dir"], "out");
    assert_eq!(note["text"], text);
    assert!(session_queue(&w, &s).is_empty());
    let serve_log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    let line = format!("session {s} is ended: a message from {from} was not delivered");
    assert!(serve_log.contains(&line), "{serve_log}");
    // Deleting the space deletes them without an event.
    e.dk(&["send", &from, "sleep 30"]).ok();
    e.dk(&["send", &from, "gone"]).ok();
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    e.wait_event("deleted", |v| v["event"] == "workspace.deleted");
    settle(200);
    assert_eq!(events(&e, "message.undelivered"), 1);
}

#[test]
fn a_session_with_a_paused_queue_can_be_handed_over_and_one_at_work_cannot() {
    let e = Env::serving();
    e.capture_events();
    let (p, w) = workspace(&e);
    let s = session(&e, &p);
    for t in ["sleep 1", "crash", "late"] {
        e.dk(&["send", &s, t]).ok();
    }
    let o = e.dk(&["session", "open", &s]);
    assert!(o.fails().stderr.contains("is working; wait or stop it"));
    wait_state(&e, &w, &s, "interrupted");
    assert_eq!(e.dk(&["session", "open", &s]).code, 5, "the TUI ran");
    let ev = e.wait_event("undelivered", |v| v["event"] == "message.undelivered");
    assert_eq!(ev["data"]["text"], "late");
}

#[test]
fn a_session_stopped_or_handed_over_while_it_resumes_ends_up_so() {
    let e = Env::serving();
    let bot = e.bot("po");
    let slow = e.root().join("slow");
    bot_launcher(
        &e,
        &bot,
        &format!("if [ -e '{}' ]; then sleep 1; fi", slow.display()),
    );
    let new = || Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    let (s, t) = (new(), new());
    for id in [&s, &t] {
        e.dk(&["send", id, "crash"]).ok();
        wait_state(&e, &bot, id, "interrupted");
    }
    std::fs::write(&slow, "").unwrap();
    let a = e.spawn_dk_out(&e.root(), &["send", &s, "x"]);
    settle(300);
    e.dk(&["session", "stop", &s]).ok();
    Out::from(a.wait_with_output().unwrap()).fails();
    settle(1200);
    assert_eq!(e.state_of(&bot, &s), "ended");
    assert_eq!(prompts(&e, &bot, &s), ["crash"]);
    // A handover waits for the resume; then it either finds a turn running or has the session for itself.
    let b = e.spawn_dk_out(&e.root(), &["send", &t, "sleep 5"]);
    settle(300);
    let handed = e.dk(&["session", "open", &t]).code == 5;
    let sent = Out::from(b.wait_with_output().unwrap()).code == 0;
    if handed {
        assert_eq!(e.state_of(&bot, &t), "handed_over");
        settle(1700);
        assert!(!e.launcher_alive(&t), "still hosted after the handover");
    } else {
        assert!(sent);
        assert_eq!(e.state_of(&bot, &t), "active");
    }
}

#[test]
fn an_agent_that_exits_as_it_resumes_is_tried_once_and_its_messages_are_accounted_for() {
    let mut e = Env::serving();
    let (p, w) = workspace(&e);
    let s = session(&e, &p);
    e.dk(&["send", &s, "sleep 30"]).ok();
    e.dk(&["send", &s, "waits"]).ok();
    // From now on the launcher answers initialize and the resume, then exits.
    let starts = e.root().join("starts");
    script(
        &e.launcher(),
        &format!(
            "echo x >> '{}'\nread a\n\
             echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"agentCapabilities\":{{\"sessionCapabilities\":{{\"resume\":{{}}}}}}}}}}'\n\
             read b\necho '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{}}}}'",
            starts.display()
        ),
    );
    e.kill_serve();
    e.start_serve();
    e.until("a try", || starts.exists());
    settle(1000);
    assert_eq!(std::fs::read_to_string(&starts).unwrap().lines().count(), 1);
    // Started, or still waiting: never gone without a trace.
    let started = prompts(&e, &w, &s).contains(&"waits".to_string());
    let waiting = session_queue(&w, &s).len() == 1;
    assert!(started != waiting, "started {started}, waiting {waiting}");
    assert_eq!(e.state_of(&w, &s), "interrupted");
}

#[test]
fn an_agent_finds_the_dk_of_this_serve_and_reports_back_with_it() {
    let mut e = Env::new();
    let tui_dk = e.root().join("tui-dk");
    e.write_config(&format!(
        "bots = []\nprojects = []\nharness = \"fake\"\n[launchers]\n\
         fake = {{ acp = [\"{}\"], tui = [\"sh\", \"-c\", \"command -v dk > '{}'\"] }}\n",
        e.launcher().display(),
        tui_dk.display()
    ));
    // No dk on the PATH of dk serve.
    let path = e.path_without_npx();
    e.start_serve_with(&[("PATH", &path)]);
    let bot = e.bot("po");
    let id = Env::id(
        e.dk(&["bot", "start", "po", "--prompt", "sh command -v dk"])
            .ok(),
    );
    let link = e.root().join("state/bin/dk");
    let shown = link.display().to_string();
    e.until("the answer", || {
        e.dk(&["session", "read", &id]).stdout.contains(&shown)
    });
    assert_eq!(
        link.canonicalize().unwrap(),
        dk_bin().canonicalize().unwrap()
    );
    wait_idle(&e, &id);
    e.dk(&["session", "open", &id]).ok();
    assert_eq!(std::fs::read_to_string(tui_dk).unwrap().trim(), shown);
    // An agent sends with it, from its own shell.
    let main = Env::id(e.dk(&["bot", "clear", "po"]).ok());
    let new = [
        "session",
        "new",
        "bot:po",
        "--prompt",
        "sh dk send bot:po done",
    ];
    let worker = Env::id(e.dk(&new).ok());
    let want = format!(
        "[docket: message from another agent, bot:po, session {worker}, not from the user. It does not see this chat: the only way to answer it is to run dk send {worker} \"<text>\"]\ndone"
    );
    wait_prompts(&e, &bot, &main, &[&want]);
}

#[test]
fn prompts_of_attached_clients_run_in_turn_with_messages_and_get_no_header() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let (s, from) = (session(&e, &p), session(&e, &p));
    let mut c = AcpClient::start(&e, &e.root(), &[&s]);
    c.init(false);
    let sid = c.call("session/new", json!({"cwd": "/", "mcpServers": []}))["sessionId"].clone();
    dk_as(&e, &from, &["send", &s, "sleep 1"]).ok();
    let mine = json!({"sessionId": sid, "prompt": [{"type": "text", "text": "mine"}]});
    let r = c.request("session/prompt", mine);
    settle(200);
    e.dk(&["send", &s, "last"]).ok();
    c.response(r);
    e.until("all three", || prompts(&e, &w, &s).len() == 3);
    let got = prompts(&e, &w, &s);
    assert!(got[0].starts_with("[docket: message from another agent, session "));
    assert_eq!(got[1..], ["mine", "last"]);
    // The client sees a message as the agent got it; the log marks only messages as such.
    assert!(c
        .updates("user_message_chunk")
        .contains("[docket: message from another agent, session "));
    let log = e.log(&w, &s);
    let mine = log.iter().find(|l| prompt_of(l) == Some("mine")).unwrap();
    assert!(mine.get("message_id").is_none());
    assert_eq!(mine["from"], common::me());
}

#[test]
fn a_new_bot_is_told_about_dk() {
    let e = Env::serving();
    let text = std::fs::read_to_string(e.bot("po").join("AGENTS.md")).unwrap();
    assert!(
        text.contains("`dk` is the CLI of docket") && text.contains("`dk --help`"),
        "{text}"
    );
}

#[test]
fn a_message_to_a_session_that_is_starting_waits_for_it() {
    let e = Env::serving();
    let bot = e.bot("po");
    bot_launcher(&e, &bot, "sleep 1");
    let new = e.spawn_dk_out(&e.root(), &["session", "new", "bot:po"]);
    let sessions = bot.join(".docket/sessions");
    let mut id = String::new();
    e.until("the record", || {
        id = std::fs::read_dir(&sessions)
            .into_iter()
            .flatten()
            .filter_map(|f| {
                Some(
                    f.ok()?
                        .file_name()
                        .to_str()?
                        .strip_suffix(".toml")?
                        .to_string(),
                )
            })
            .next()
            .unwrap_or_default();
        !id.is_empty()
    });
    assert_eq!(e.state_of(&bot, &id), "starting");
    assert_eq!(e.dk(&["send", &id, "early"]).ok().stdout.trim(), id);
    assert_eq!(Env::id(&new.wait_with_output().unwrap().into()), id);
    wait_prompts(&e, &bot, &id, &["early"]);
}
