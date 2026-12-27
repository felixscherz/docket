//! Following a message (docs/specs/follow.md): notices about the turn it starts.

mod common;
use common::{Env, Out};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const HEADER: &str = "[docket: message from docket. It cannot receive replies.]";

/// A project `proj` with the workspace `w`, a bot `po` with its main session, and an agent in `w`.
struct World {
    e: Env,
    p: PathBuf,
    w: PathBuf,
    bot: PathBuf,
    main: String,
    agent: String,
}

fn world() -> World {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    let bot = e.bot("po");
    let main = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let agent = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    World {
        e,
        p,
        w,
        bot,
        main,
        agent,
    }
}

fn dk_as(e: &Env, id: &str, args: &[&str]) -> Out {
    e.dk_env(&e.root(), &[("DOCKET_SESSION", id)], args)
}

fn says(o: Out, want: &str) {
    o.fails();
    assert!(o.stderr.contains(want), "{want}: {}", o.stderr);
}

/// The prompts from docket a session's agent got.
fn notices(e: &Env, dir: &Path, id: &str) -> Vec<String> {
    e.log(dir, id)
        .iter()
        .filter(|l| l["from"] == "docket" && l["message"]["method"] == "session/prompt")
        .map(|l| {
            let t = l["message"]["params"]["prompt"][0]["text"].as_str();
            t.unwrap().to_string()
        })
        .collect()
}

fn notice(who: &str, id: &str, what: &str) -> String {
    format!("{HEADER}\nYou follow {who}. It {what}. To see what it last said: dk session read {id}")
}

impl World {
    /// The notice about the agent in the workspace.
    fn about(&self, what: &str) -> String {
        let id = &self.agent;
        notice(
            &format!("session {id} in workspace w of project proj"),
            id,
            what,
        )
    }

    /// The bot's main session sends the agent a message it follows.
    fn follow(&self, text: &str) {
        dk_as(
            &self.e,
            &self.main,
            &["send", &self.agent, text, "--follow"],
        )
        .ok();
    }

    /// Exactly these notices reach the bot's main session, and no more come.
    fn expect(&self, want: &[&str]) {
        let want: Vec<String> = want.iter().map(|w| self.about(w)).collect();
        self.e.until(&format!("the notices {want:?}"), || {
            notices(&self.e, &self.bot, &self.main).len() >= want.len()
        });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(notices(&self.e, &self.bot, &self.main), want);
    }

    fn wait_activity(&self, id: &str, want: &str) {
        self.e.until(&format!("{id} to be {want}"), || {
            self.e.dk(&["session", "show", id, "--json"]).json()["session"]["activity"] == want
        });
    }

    fn followed_by(&self, id: &str) -> Value {
        self.e.dk(&["session", "show", id, "--json"]).ok().json()["session"]["followed_by"].clone()
    }
}

#[test]
fn each_way_a_turn_ends_gives_its_notice() {
    let x = world();
    x.follow("hello");
    x.expect(&["ended its turn"]);
    x.follow("stop max_tokens");
    x.expect(&["ended its turn", "ended its turn early: max_tokens"]);
    x.follow("fail");
    x.e.until("the failure", || notices(&x.e, &x.bot, &x.main).len() == 3);
    let got = notices(&x.e, &x.bot, &x.main).pop().unwrap();
    assert!(
        got.starts_with(&format!(
            "{HEADER}\nYou follow session {} in workspace w of project proj. It failed: ",
            x.agent
        )) && got.contains("quota exceeded (fake)"),
        "{got}"
    );
    x.follow("crash");
    x.e.until("the crash", || notices(&x.e, &x.bot, &x.main).len() == 4);
    assert_eq!(
        notices(&x.e, &x.bot, &x.main)[3],
        x.about("was interrupted and its turn is lost")
    );
}

#[test]
fn stopping_a_session_tells_the_followers_of_its_turn_and_of_the_messages_waiting() {
    let x = world();
    x.follow("sleep 60");
    x.wait_activity(&x.agent, "working");
    x.follow("never read");
    assert_eq!(x.followed_by(&x.agent), json!(["bot:po"]));
    let show = x.e.dk(&["session", "show", &x.agent]);
    assert!(
        show.ok().stdout.contains("followed by bot:po"),
        "{}",
        show.stdout
    );
    x.e.dk(&["session", "stop", &x.agent]).ok();
    x.expect(&["was stopped", "is ended and did not get your message"]);
    assert_eq!(x.followed_by(&x.agent), json!([]));
}

#[test]
fn waiting_is_told_once_and_the_end_after_it() {
    let x = world();
    x.follow("twice");
    x.wait_activity(&x.agent, "waiting");
    let waits = "waits on an answer, which the user sees in docket";
    x.expect(&[waits]);
    x.e.dk(&["session", "answer", &x.agent, "allow"]).ok();
    x.e.until("the second request", || {
        x.e.dk(&["session", "read", &x.agent])
            .stdout
            .contains("Second")
    });
    x.expect(&[waits]);
    x.e.dk(&["session", "answer", &x.agent, "allow"]).ok();
    x.expect(&[waits, "ended its turn"]);
}

#[test]
fn only_the_turn_of_the_followed_message_is_told() {
    let x = world();
    x.follow("one");
    x.expect(&["ended its turn"]);
    // Mine, and one from the bot without --follow.
    x.e.dk(&["send", &x.agent, "two"]).ok();
    dk_as(&x.e, &x.main, &["send", &x.agent, "three"]).ok();
    x.e.until("the third turn", || {
        x.e.dk(&["session", "read", &x.agent])
            .stdout
            .contains("three")
    });
    x.expect(&["ended its turn"]);
}

#[test]
fn a_reply_and_the_notice_both_arrive_and_reply_to_does_not_move_the_notice() {
    let x = world();
    x.e.bot("other");
    let dk = common::dk_bin().display().to_string();
    let text = format!("sh DOCKET_SESSION={} '{dk}' send bot:po report", x.agent);
    dk_as(
        &x.e,
        &x.main,
        &[
            "send",
            &x.agent,
            &text,
            "--follow",
            "--reply-to",
            "bot:other",
        ],
    )
    .ok();
    x.expect(&["ended its turn"]);
    let log = x.e.log(&x.bot, &x.main);
    assert!(
        log.iter().any(|l| l["from"] == x.agent.as_str()),
        "the reply came too"
    );
    let prompt =
        x.e.log(&x.w, &x.agent)
            .into_iter()
            .find(|l| l["message_id"].is_string())
            .unwrap();
    assert_eq!(prompt["follow"], "bot:po");
    assert_eq!(prompt["reply_to"], "bot:other");
}

#[test]
fn prompts_can_be_followed_and_a_thread_gets_its_own_notices() {
    let x = world();
    let thread = Env::id(x.e.dk(&["session", "new", "bot:po"]).ok());
    let args = [
        "session",
        "new",
        "w",
        "--project",
        "proj",
        "--prompt",
        "hi",
        "--follow",
    ];
    let new = Env::id(dk_as(&x.e, &thread, &args).ok());
    let want = notice(
        &format!("session {new} in workspace w of project proj"),
        &new,
        "ended its turn",
    );
    x.e.until("the notice", || {
        notices(&x.e, &x.bot, &thread) == [want.clone()]
    });
    // A bot that is followed is named as in the header.
    let other = x.e.bot("other");
    let args = ["bot", "start", "other", "--prompt", "hi", "--follow"];
    let id = Env::id(dk_as(&x.e, &x.agent, &args).ok());
    let want = notice(&format!("bot:other, session {id}"), &id, "ended its turn");
    x.e.until("the notice about the bot", || {
        notices(&x.e, &x.w, &x.agent) == [want.clone()]
    });
    assert!(notices(&x.e, &x.bot, &x.main).is_empty());
    assert!(notices(&x.e, &other, &id).is_empty());
}

#[test]
fn follow_is_refused_without_a_session_or_a_prompt() {
    let x = world();
    let sessions = || {
        std::fs::read_dir(x.w.join(".docket/sessions"))
            .unwrap()
            .filter(|f| {
                f.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|e| e == "toml")
            })
            .count()
    };
    let before = sessions();
    let needs = "--follow needs a session to tell; run it in one";
    says(x.e.dk(&["send", &x.agent, "x", "--follow"]), needs);
    let new = ["session", "new", "w", "--project", "proj", "--follow"];
    says(x.e.dk(&[&new[..], &["--prompt", "x"]].concat()), needs);
    says(dk_as(&x.e, &x.main, &new), "--prompt");
    says(
        dk_as(&x.e, &x.main, &["bot", "start", "po", "--follow"]),
        "--prompt",
    );
    assert_eq!(sessions(), before);
    // A thread in its TUI can send, but takes no notices.
    let thread = Env::id(x.e.dk(&["session", "new", "bot:po"]).ok());
    x.e.dk(&["session", "open", &thread]);
    says(
        dk_as(&x.e, &thread, &["send", &x.agent, "x", "--follow"]),
        "cannot take notices",
    );
    let log = x.e.log(&x.w, &x.agent);
    assert!(!log
        .iter()
        .any(|l| l["message"]["method"] == "session/prompt"));
}

#[test]
fn follow_is_a_flag_only_before_or_after_the_text() {
    let x = world();
    let to = x.agent.as_str();
    let sent: [(&[&str], &str, bool); 6] = [
        (&["send", to, "--follow", "a"], "a", true),
        (&["send", "--follow", to, "b"], "b", true),
        (
            &["send", to, "c", "--follow", "--reply-to", "bot:po"],
            "c",
            true,
        ),
        (
            &["send", to, "d", "--reply-to=bot:po", "--follow"],
            "d",
            true,
        ),
        (&["send", to, "e", "--follow", "f"], "e --follow f", false),
        (&["send", to, "g --follow"], "g --follow", false),
    ];
    for (args, _, _) in &sent {
        dk_as(&x.e, &x.main, args).ok();
    }
    let prompts = || -> Vec<Value> {
        let log = x.e.log(&x.w, &x.agent);
        log.into_iter()
            .filter(|l| l["message"]["method"] == "session/prompt")
            .collect()
    };
    x.e.until("every message", || prompts().len() == sent.len());
    for (l, (args, text, followed)) in prompts().iter().zip(&sent) {
        let got = l["message"]["params"]["prompt"][0]["text"]
            .as_str()
            .unwrap();
        assert_eq!(got.split_once('\n').unwrap().1, *text, "{args:?}");
        assert_eq!(l["follow"] == "bot:po", *followed, "{args:?}");
    }
}

#[test]
fn a_follow_survives_a_killed_serve_while_it_waits_and_while_it_runs() {
    let mut x = world();
    x.follow("sleep 60");
    x.wait_activity(&x.agent, "working");
    x.follow("later");
    x.e.kill_serve();
    x.e.start_serve();
    x.expect(&["was interrupted and its turn is lost", "ended its turn"]);
    // Not told again by the next start.
    x.e.kill_serve();
    x.e.start_serve();
    x.expect(&["was interrupted and its turn is lost", "ended its turn"]);
}

#[test]
fn a_turn_that_dk_serve_stop_ends_is_told_lost_once() {
    let mut x = world();
    x.follow("sleep 60");
    x.wait_activity(&x.agent, "working");
    x.e.dk(&["serve", "stop"]).ok();
    if let Some(mut c) = x.e.serve.take() {
        let _ = c.wait();
    }
    x.e.start_serve();
    x.expect(&["was interrupted and its turn is lost"]);
}

#[test]
fn a_fork_of_a_followed_turn_gives_no_notice_of_its_own() {
    let mut x = world();
    let fork = Env::id(
        x.e.dk_in(&x.p, &["session", "new", "w", "--fork", &x.agent])
            .ok(),
    );
    x.follow("sleep 60");
    x.wait_activity(&x.agent, "working");
    x.e.kill_serve();
    // As when it was forked during the turn, which the fake agent cannot do: a fork starts with its source's log.
    let log = |id: &str| x.w.join(format!(".docket/sessions/{id}.jsonl"));
    std::fs::copy(log(&x.agent), log(&fork)).unwrap();
    x.e.start_serve();
    x.expect(&["was interrupted and its turn is lost"]);
}

#[test]
fn a_cleared_bot_and_an_interrupted_thread_are_woken_and_an_ended_one_is_not() {
    let x = world();
    // The bot's next main session gets it.
    x.follow("sleep 2");
    let new = Env::id(x.e.dk(&["bot", "clear", "po"]).ok());
    x.e.until("the notice in the new main session", || {
        notices(&x.e, &x.bot, &new) == [x.about("ended its turn")]
    });
    // An interrupted thread is resumed.
    let thread = Env::id(x.e.dk(&["session", "new", "bot:po"]).ok());
    dk_as(&x.e, &thread, &["send", &x.agent, "sleep 2", "--follow"]).ok();
    x.e.dk(&["send", &thread, "crash"]).ok();
    x.e.until("the thread to be interrupted", || {
        x.e.state_of(&x.bot, &thread) == "interrupted"
    });
    x.e.until("the notice in the thread", || {
        notices(&x.e, &x.bot, &thread) == [x.about("ended its turn")]
    });
    // An ended one is left alone, which serve.log says.
    dk_as(&x.e, &thread, &["send", &x.agent, "sleep 1", "--follow"]).ok();
    x.e.dk(&["session", "stop", &thread]).ok();
    let log = x.e.root().join("state/serve.log");
    x.e.until("the dropped notice in serve.log", || {
        std::fs::read_to_string(&log)
            .is_ok_and(|s| s.contains(&format!("a notice to {thread} was dropped")))
    });
    assert_eq!(notices(&x.e, &x.bot, &thread).len(), 1);
    assert_eq!(x.e.state_of(&x.w, &x.agent), "active");
}

#[test]
fn a_notice_for_a_bot_that_cannot_run_waits_in_its_queue() {
    let x = world();
    x.follow("sleep 2");
    assert_eq!(x.e.dk(&["session", "open", &x.main]).code, 5);
    let queue = x.bot.join(".docket/queue.jsonl");
    x.e.until("the notice in the queue", || {
        std::fs::read_to_string(&queue).is_ok_and(|s| s.contains("ended its turn"))
    });
    let new = Env::id(x.e.dk(&["bot", "clear", "po"]).ok());
    x.e.until("the notice", || {
        notices(&x.e, &x.bot, &new) == [x.about("ended its turn")]
    });
}

#[test]
fn two_sessions_that_follow_each_other_both_hear() {
    let x = world();
    let b = Env::id(x.e.dk_in(&x.p, &["session", "new", "w"]).ok());
    dk_as(&x.e, &x.agent, &["send", &b, "sleep 1", "--follow"]).ok();
    dk_as(&x.e, &b, &["send", &x.agent, "sleep 1", "--follow"]).ok();
    for (follower, about) in [(&x.agent, &b), (&b, &x.agent)] {
        let want = notice(
            &format!("session {about} in workspace w of project proj"),
            about,
            "ended its turn",
        );
        x.e.until("the notice", || {
            notices(&x.e, &x.w, follower) == [want.clone()]
        });
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(notices(&x.e, &x.w, &x.agent).len(), 1);
}
