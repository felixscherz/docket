//! Wake-ups (docs/specs/triggers.md, "Wake-ups").

mod common;
use common::{Env, Out};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A bot `po` with its main session and a thread, both able to ask for wake-ups.
struct World {
    e: Env,
    bot: PathBuf,
    main: String,
    thread: String,
}

fn world_in(e: Env) -> World {
    e.capture_events();
    let bot = e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let thread = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    World {
        e,
        bot,
        main,
        thread,
    }
}

fn world() -> World {
    world_in(Env::serving())
}

fn dk_as(e: &Env, id: &str, args: &[&str]) -> Out {
    e.dk_env(&e.root(), &[("DOCKET_SESSION", id)], args)
}

fn says(o: Out, want: &str) {
    o.fails();
    assert!(o.stderr.contains(want), "{want}: {}", o.stderr);
}

/// The prompts a session's agent got from docket.
fn prompts(e: &Env, dir: &Path, id: &str) -> Vec<String> {
    e.log(dir, id)
        .iter()
        .filter(|l| l["from"] == "docket" && l["message"]["method"] == "session/prompt")
        .map(|l| {
            let t = l["message"]["params"]["prompt"][0]["text"].as_str();
            t.unwrap().to_string()
        })
        .collect()
}

/// A prompt without the header of a wake-up, which it must have.
fn body(prompt: &str) -> &str {
    let (header, body) = prompt.split_once('\n').unwrap();
    let asked = header
        .strip_prefix("[docket: the wake-up you asked for at ")
        .and_then(|h| h.strip_suffix(". It cannot receive replies.]"))
        .unwrap_or_else(|| panic!("{header}"));
    // 2026-12-30T14:02+01:00
    assert_eq!(asked.len(), 22, "{asked}");
    assert_eq!((&asked[10..11], &asked[13..14]), ("T", ":"), "{asked}");
    body
}

impl World {
    fn wake(&self, id: &str, args: &[&str]) -> String {
        let all: Vec<&str> = ["wake"].iter().chain(args).copied().collect();
        Env::id(dk_as(&self.e, id, &all).ok())
    }

    /// Exactly these texts wake a session, and no more come.
    fn expect(&self, id: &str, want: &[&str]) {
        self.e.until(&format!("the wake-ups {want:?}"), || {
            prompts(&self.e, &self.bot, id).len() >= want.len()
        });
        std::thread::sleep(Duration::from_millis(500));
        let got = prompts(&self.e, &self.bot, id);
        assert_eq!(got.iter().map(|p| body(p)).collect::<Vec<_>>(), want);
    }

    fn file(&self) -> PathBuf {
        self.bot.join(".docket/wakes.json")
    }

    fn on_disk(&self) -> Vec<Value> {
        let s = std::fs::read_to_string(self.file()).unwrap_or("[]".into());
        serde_json::from_str(&s).unwrap()
    }

    /// Start a command that writes its process ID to a file and then sleeps; returns that ID.
    fn sleeper(&self, id: &str, text: &str) -> String {
        let pid = self.e.root().join(format!("pid-{text}"));
        self.wake(
            id,
            &[
                "--after",
                &format!("echo $$ > '{}'; sleep 60", pid.display()),
                text,
            ],
        );
        self.e.until("the command to run", || {
            std::fs::read_to_string(&pid).is_ok_and(|s| s.ends_with('\n'))
        });
        let s = std::fs::read_to_string(&pid).unwrap();
        s.trim().to_string()
    }

    fn until_ended(&self, pid: &str) {
        self.e.until("the command to end", || !alive(pid));
    }
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn a_session_is_woken_once_at_a_time() {
    let x = world();
    let o = dk_as(&x.e, &x.thread, &["wake", "--in", "2s", "look", "again"]);
    let id = Env::id(o.ok());
    assert!(
        o.stderr.contains("wakes this session at 20"),
        "{}",
        o.stderr
    );
    assert_eq!(x.on_disk()[0]["id"], id.as_str());
    assert!(prompts(&x.e, &x.bot, &x.thread).is_empty());
    x.expect(&x.thread, &["look again"]);
    // Its message has its ID, nothing is left of it, and the bot's main session heard nothing.
    let log = x.e.log(&x.bot, &x.thread);
    assert!(log.iter().any(|l| l["message_id"] == id.as_str()));
    x.e.until("the file to go", || !x.file().exists());
    assert!(prompts(&x.e, &x.bot, &x.main).is_empty());
}

#[test]
fn a_command_that_ended_wakes_with_its_status_and_the_end_of_its_output() {
    let x = world();
    let sub = x.e.root().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let run = |command: &str, text: &str| {
        x.e.dk_env(
            &sub,
            &[("DOCKET_SESSION", &x.thread)],
            &["wake", "--after", command, text],
        )
        .ok();
    };
    // In the caller's folder, as the session, with the `dk` of this docket.
    run(
        "pwd; echo $DOCKET_SESSION $DOCKET_BOT_ID >&2; dk wake ls | wc -l | tr -d ' '; exit 4",
        "one",
    );
    let one = format!(
        "one\nThe command exited with 4. The end of its output:\n{}\n{} po\n1",
        sub.display(),
        x.thread
    );
    x.expect(&x.thread, &[&one]);
    run("true", "two");
    let two = "two\nThe command exited with 0. It printed nothing.";
    x.expect(&x.thread, &[&one, two]);
    run("kill -9 $$", "three");
    let three = "three\nThe command was ended by signal 9. It printed nothing.";
    x.expect(&x.thread, &[&one, two, three]);
}

#[test]
fn a_wake_up_waits_for_the_turn_that_runs() {
    let x = world();
    x.e.dk(&["send", &x.thread, "sleep 3"]).ok();
    x.wake(&x.thread, &["--after", "true", "done"]);
    x.e.until("the message to wait", || {
        x.e.dk(&["session", "show", &x.thread, "--json"]).json()["session"]["queued"] == 1
    });
    assert!(prompts(&x.e, &x.bot, &x.thread).is_empty());
    x.expect(
        &x.thread,
        &["done\nThe command exited with 0. It printed nothing."],
    );
}

#[test]
fn a_main_session_is_woken_as_its_bot_also_after_a_clear() {
    let x = world();
    let go = x.e.root().join("go");
    let wait = format!("while [ ! -e '{}' ]; do sleep 0.1; done", go.display());
    x.wake(&x.main, &["--after", &wait, "go on"]);
    assert_eq!(x.on_disk()[0]["to"], "bot:po");
    let new = Env::id(x.e.dk(&["bot", "clear", "po"]).ok());
    std::fs::write(&go, "").unwrap();
    x.expect(
        &new,
        &["go on\nThe command exited with 0. It printed nothing."],
    );
    assert!(prompts(&x.e, &x.bot, &x.main).is_empty());
}

#[test]
fn a_session_that_was_interrupted_is_resumed() {
    let x = world();
    x.wake(&x.thread, &["--in", "3s", "still there"]);
    x.e.dk(&["send", &x.thread, "crash"]).ok();
    x.e.until("the crash", || {
        x.e.state_of(&x.bot, &x.thread) == "interrupted"
    });
    x.expect(&x.thread, &["still there"]);
}

#[test]
fn a_session_that_ends_loses_its_wake_ups_and_their_commands() {
    let x = world();
    let pid = x.sleeper(&x.thread, "never");
    x.wake(&x.thread, &["--in", "1h", "never"]);
    x.wake(&x.main, &["--in", "1h", "mine"]);
    x.e.dk(&["session", "stop", &x.thread]).ok();
    x.until_ended(&pid);
    let left = x.on_disk();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["to"], "bot:po");
    says(
        dk_as(&x.e, &x.thread, &["wake", "--in", "1h", "x"]),
        "is ended and cannot be woken",
    );
    // Removing the bot drops the rest.
    let pid = x.sleeper(&x.main, "bot");
    x.e.dk(&["bot", "rm", "po"]).ok();
    x.until_ended(&pid);
    assert!(!x.file().exists());
}

#[test]
fn a_time_that_passed_while_dk_serve_did_not_run_is_made_up_for() {
    let mut x = world();
    x.wake(&x.thread, &["--in", "2s", "late"]);
    x.wake(&x.thread, &["--in", "1h", "later"]);
    x.e.kill_serve();
    std::thread::sleep(Duration::from_millis(2500));
    x.e.start_serve();
    x.expect(&x.thread, &["late"]);
    assert_eq!(x.on_disk().len(), 1);
}

const LOST: &str = "The command was lost when docket restarted; run it again if you still need it.";

#[test]
fn a_command_is_lost_with_dk_serve_and_does_not_run_again() {
    let mut x = world();
    let pid = x.sleeper(&x.thread, "crash");
    x.e.kill_serve();
    assert!(alive(&pid), "a crash ends nothing");
    std::fs::remove_file(x.e.root().join("pid-crash")).unwrap();
    x.e.start_serve();
    x.expect(&x.thread, &[&format!("crash\n{LOST}")]);
    x.until_ended(&pid);
    assert!(!x.e.root().join("pid-crash").exists());

    let pid = x.sleeper(&x.thread, "stop");
    x.e.dk(&["serve", "stop"]).ok();
    x.e.serve.take().unwrap().wait().unwrap();
    assert!(!alive(&pid));
    x.e.start_serve();
    x.expect(
        &x.thread,
        &[&format!("crash\n{LOST}"), &format!("stop\n{LOST}")],
    );
}

#[test]
fn a_message_accepted_just_before_a_crash_is_not_sent_again() {
    let mut x = world();
    // As if dk serve died after the message was accepted and before the wake-up was removed: once with the message in
    // the log, once with it still waiting.
    x.wake(&x.thread, &["--in", "3s", "logged"]);
    let logged = std::fs::read_to_string(x.file()).unwrap();
    x.expect(&x.thread, &["logged"]);
    x.e.kill_serve();
    std::fs::write(x.file(), &logged).unwrap();
    x.e.start_serve();
    x.e.until("the wake-up to go", || !x.file().exists());
    x.expect(&x.thread, &["logged"]);

    x.e.dk(&["send", &x.thread, "sleep 60"]).ok();
    x.wake(&x.thread, &["--in", "3s", "waiting"]);
    let waiting = std::fs::read_to_string(x.file()).unwrap();
    x.e.until("the message to wait", || !x.file().exists());
    x.e.kill_serve();
    std::fs::write(x.file(), &waiting).unwrap();
    x.e.start_serve();
    x.e.until("the wake-up to go", || !x.file().exists());
    x.expect(&x.thread, &["logged", "waiting"]);
}

#[test]
fn a_wake_up_waits_while_its_bot_is_unavailable() {
    let x = world_in(Env::serving_with_short_timeouts());
    let toml = x.bot.join("bot.toml");
    let good = std::fs::read_to_string(&toml).unwrap();
    x.wake(&x.main, &["--in", "1s", "back"]);
    std::fs::write(&toml, "name = ").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(x.on_disk().len(), 1);
    assert!(prompts(&x.e, &x.bot, &x.main).is_empty());
    std::fs::write(&toml, good).unwrap();
    x.expect(&x.main, &["back"]);
}

#[test]
fn deleting_a_workspace_ends_the_commands_in_it() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let agent = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    let pid = e.root().join("pid");
    let command = format!("echo $$ > '{}'; sleep 60", pid.display());
    dk_as(&e, &agent, &["wake", "--after", &command, "x"]).ok();
    e.until("the command to run", || {
        std::fs::read_to_string(&pid).is_ok_and(|s| s.ends_with('\n'))
    });
    let pid = std::fs::read_to_string(&pid).unwrap().trim().to_string();
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    e.until("the command to end", || !alive(&pid));
    assert!(!p.join("workspaces/w").exists());
    assert_eq!(e.dk(&["wake", "ls"]).ok().stdout, "");
}

#[test]
fn a_session_sees_and_removes_its_own_and_i_every_one() {
    let x = world();
    let pid = x.sleeper(&x.thread, "slow");
    let soon = x.wake(&x.thread, &["--in", "1h", "first\nsecond"]);
    let bots = x.wake(&x.main, &["--at", "2099-01-02 08:00", "far"]);
    let own = dk_as(&x.e, &x.thread, &["wake", "ls"]).ok().stdout.clone();
    let lines: Vec<&str> = own.lines().collect();
    assert_eq!(lines.len(), 2, "{own}");
    assert!(lines[0].starts_with(&soon) && lines[0].ends_with("  first"));
    assert!(lines[1].contains("after 'echo $$ >") && lines[1].ends_with("  slow"));
    let all = x.e.dk(&["wake", "ls"]).ok().stdout.clone();
    assert_eq!(all.lines().count(), 3);
    assert!(all.contains("bot:po"), "{all}");
    assert!(all.contains("at 2099-01-02 08:00:00  far"), "{all}");

    says(
        dk_as(&x.e, &x.thread, &["wake", "rm", &bots]),
        &format!("no wake-up {bots}"),
    );
    x.e.dk(&["wake", "rm", &bots]).ok();
    dk_as(&x.e, &x.thread, &["wake", "rm", &soon]).ok();
    let slow = lines[1].split(' ').next().unwrap();
    dk_as(&x.e, &x.thread, &["wake", "rm", slow]).ok();
    x.until_ended(&pid);
    assert!(!x.file().exists());
    // A command that was removed says nothing.
    x.expect(&x.thread, &[]);
}

#[test]
fn what_is_refused_and_what_is_text() {
    let x = world();
    let t = |args: &[&str]| dk_as(&x.e, &x.thread, args);
    says(
        x.e.dk(&["wake", "--in", "1h", "x"]),
        "dk wake wakes the session it is run in; run it in one",
    );
    says(
        dk_as(&x.e, "0123456789ab", &["wake", "--in", "1h", "x"]),
        "DOCKET_SESSION names no session: 0123456789ab",
    );
    says(t(&["wake", "x"]), "--in <DURATION>|--at <TIME>");
    says(t(&["wake", "--in", "1h"]), "<TEXT>");
    says(
        t(&["wake", "--in", "1h", "--at", "17:30", "x"]),
        "cannot be used with",
    );
    says(t(&["wake", "--in", "1h", " "]), "nothing to say");
    says(t(&["wake", "--in", "soon", "x"]), "is no duration");
    says(
        t(&["wake", "--at", "2020-01-01 08:00", "x"]),
        "2020-01-01 08:00 has passed",
    );
    says(t(&["wake", "--after", " ", "x"]), "--after needs a command");
    says(
        t(&["--on", "server", "wake", "--in", "1h", "x"]),
        "--on does not go with this command",
    );
    assert!(!x.file().exists());
    // Everything after the text's first word is text, so when comes first.
    says(t(&["wake", "text", "--in", "2h"]), "--in <DURATION>|--at");
    // Words that are commands or look like flags are text once it says when.
    t(&["wake", "--in", "1h", "ls", "-x"]).ok();
    let texts: Vec<Value> = x.on_disk().iter().map(|w| w["text"].clone()).collect();
    assert_eq!(texts, ["ls -x"]);
}

/// Whom the session's prompts were for, in order.
fn prompts_for(x: &World) -> Vec<Value> {
    let log = x.e.log(&x.bot, &x.thread);
    log.iter()
        .filter(|l| l["message"]["method"] == "session/prompt")
        .map(|l| l["for"].clone())
        .collect()
}

#[test]
fn a_wake_up_is_for_whom_the_turn_was_that_asked_for_it() {
    let mut x = world();
    x.e.dk(&["person", "add", "anna"]).ok();
    let root = x.e.root();
    x.e.dk_env(&root, &[("DOCKET_FOR", "anna")], &["send", &x.thread, "hi"])
        .ok();
    x.e.dk(&["session", "wait", &x.thread]).ok();
    x.wake(&x.thread, &["--in", "4s", "for anna"]);
    x.wake(&x.main, &["--in", "1h", "for me"]);
    let on_disk = x.on_disk();
    assert_eq!(on_disk[0]["for"], "anna");
    assert_eq!(on_disk[1]["for"], common::owner());
    // Somebody else goes on with the session, and docket restarts: it stays hers.
    x.e.dk(&["send", &x.thread, "mine"]).ok();
    x.e.dk(&["session", "wait", &x.thread]).ok();
    x.e.kill_serve();
    x.e.start_serve();
    x.expect(&x.thread, &["for anna"]);
    assert_eq!(
        prompts_for(&x),
        ["anna", &common::owner(), "anna"].map(Value::from)
    );
}
