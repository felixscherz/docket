//! Sessions: hosted over ACP (through the fake agent), followed from the harnesses, and events.

mod common;
use common::*;
use serde_json::Value;
use std::process::Command;

fn goal(env: &Env) {
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "Retry uploads", "--repo", "api"]);
}

/// Start a hosted session and return its handle.
fn run(env: &Env, prompt: &str) -> String {
    let out = env.dk_ok(&["run", "G", prompt]);
    out.split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_hosted_session_runs_ends_unread_and_is_read_by_show() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "hello there");
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["place"], "hosted");
    // The message the turn ended with: the text after the last tool call.
    assert_eq!(s["last_message"], "echo: hello there");
    assert_eq!(env.ls_json()[0]["status"], "needs-you");

    let shown = env.dk_ok(&["show", "G"]);
    assert!(shown.contains("echo: hello there"), "{shown}");
    assert!(shown.contains("hosted by docket"), "{shown}");
    // Showing it marks it read.
    assert_eq!(env.session("G", &h)["activity"], "idle");
    assert_eq!(env.ls_json()[0]["status"], "idle");

    // The record is on disk in the goal.
    let rec = std::fs::read_to_string(env.root.join(format!(
        "goals/G/.goal/sessions/{}.toml",
        s["id"].as_str().unwrap()
    )))
    .unwrap();
    assert!(rec.contains("hosted = true"), "{rec}");
    let ev = env.events();
    for e in ["session.started", "session.working", "session.done"] {
        assert!(
            ev.contains(&format!("\"event\":\"{e}\"")),
            "missing {e}: {ev}"
        );
    }
}

#[test]
fn the_default_prompt_points_the_agent_at_goal_md() {
    let env = Env::new();
    goal(&env);
    let out = env.dk_ok(&["run", "G"]);
    let h = out
        .split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert!(
        s["last_message"].as_str().unwrap().contains("Read GOAL.md"),
        "{s}"
    );
}

#[test]
fn reply_answers_a_permission_request_by_number() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "permission");
    let s = env.wait_activity("G", &h, &["waiting"], 20);
    assert_eq!(s["request"]["kind"], "permission");
    assert!(s["request"]["message"]
        .as_str()
        .unwrap()
        .contains("rm -rf build"));
    let shown = env.dk_ok(&["show", &h]);
    assert!(
        shown.contains("1. Allow") && shown.contains("2. Reject"),
        "{shown}"
    );
    assert!(env.events().contains("\"event\":\"session.waiting\""));

    let out = env.dk(&["reply", &h, "7"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("choose an option"),
        "{}",
        stderr(&out)
    );

    env.dk_ok(&["reply", &h, "1"]);
    let s = env.wait_activity("G", &h, &["unread", "idle"], 20);
    assert_eq!(s["last_message"], "permission: allow");
}

#[test]
fn reply_answers_a_question_with_an_option_or_free_text() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "question");
    let s = env.wait_activity("G", &h, &["waiting"], 20);
    assert_eq!(s["request"]["kind"], "question");
    assert_eq!(s["request"]["message"], "Name the new file?");
    assert_eq!(s["request"]["free_text"], true);
    env.dk_ok(&["reply", &h, "2"]);
    let s = env.wait_activity("G", &h, &["unread", "idle"], 20);
    assert_eq!(s["last_message"], r#"answer: {"q0":"b.txt"}"#);

    env.dk_ok(&["reply", &h, "question"]);
    env.wait_activity("G", &h, &["waiting"], 20);
    env.dk_ok(&["reply", &h, "call", "it", "notes.md"]);
    let s = env.wait_activity("G", &h, &["unread", "idle"], 20);
    assert_eq!(
        s["last_message"],
        r#"answer: {"q0_custom":"call it notes.md"}"#
    );
}

#[test]
fn a_reply_while_working_is_queued_and_sent_when_the_turn_ends() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "sleep 2");
    env.wait_activity("G", &h, &["working"], 20);
    let out = env.dk_ok(&["reply", &h, "next please"]);
    assert!(out.contains("queued"), "{out}");
    assert_eq!(env.session("G", &h)["queued"][0], "next please");
    assert!(env.dk_ok(&["show", &h]).contains("queued: next please"));
    assert!(wait_for(20, || env.session("G", &h)["last_message"]
        == "echo: next please"));
}

#[test]
fn cancel_needs_the_explicit_command_and_stops_the_turn() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "sleep 60");
    env.wait_activity("G", &h, &["working"], 20);
    let t = std::time::Instant::now();
    env.dk_ok(&["cancel", &h]);
    env.wait_activity("G", &h, &["unread", "idle"], 10);
    assert!(t.elapsed().as_secs() < 10);
}

#[test]
fn a_failed_prompt_shows_as_error() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "fail");
    let s = env.wait_activity("G", &h, &["error"], 20);
    assert!(
        s["error"].as_str().unwrap().contains("quota exceeded"),
        "{s}"
    );
    assert!(env.events().contains("\"event\":\"session.error\""));
    assert_eq!(env.ls_json()[0]["status"], "needs-you");
}

#[test]
fn an_adapter_crash_interrupts_the_session_and_a_reply_resumes_it() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "crash");
    let s = env.wait_activity("G", &h, &["interrupted"], 20);
    assert_eq!(s["place"], "ended");
    assert!(env.events().contains("\"event\":\"session.interrupted\""));
    env.dk_ok(&["reply", &h, "carry on"]);
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["place"], "hosted");
    assert_eq!(s["last_message"], "echo: carry on");
}

#[test]
fn when_dk_serve_dies_mid_turn_the_session_is_interrupted_on_restart() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "sleep 60");
    env.wait_activity("G", &h, &["working"], 20);
    let pid = env.server_pid().expect("server pid");
    unsafe { libc::kill(pid, libc::SIGKILL) };
    assert!(wait_for(5, || env.server_pid().is_none()));
    // The next command starts dk serve again, which marks the cut-off turn.
    let s = env.wait_activity("G", &h, &["interrupted"], 20);
    assert_eq!(s["place"], "ended");
    env.dk_ok(&["reply", &h, "again"]);
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["last_message"], "echo: again");
}

/// A Claude Code TUI running in the goal folder, as `claude agents --json` reports it.
fn tui_session(env: &Env, id: &str, busy: bool) {
    let cwd = env.root.join("goals/G");
    let pid = std::process::id();
    env.set_claude_agents(&format!(
        r#"[{{"pid": {pid}, "cwd": "{}", "kind": "interactive", "startedAt": 1, "sessionId": "{id}", "name": "x", "status": "{}"}}]"#,
        cwd.display(),
        if busy { "busy" } else { "idle" }
    ));
}

#[test]
fn sessions_docket_did_not_start_are_found_by_folder() {
    let env = Env::new();
    goal(&env);
    tui_session(&env, "11111111-aaaa", true);
    let s = env.wait_activity("G", "11111111", &["working"], 10);
    assert_eq!(s["harness"], "claude");
    // "pane" when the tests themselves run inside tmux.
    assert!(s["place"] == "terminal" || s["place"] == "pane", "{s}");
    assert_eq!(s["hosted"], false);
    // A session elsewhere is not shown.
    env.set_claude_agents(&format!(
        r#"[{{"pid": {}, "cwd": "/tmp", "kind": "interactive", "startedAt": 1, "sessionId": "22222222-bbbb", "name": "x", "status": "busy"}}]"#,
        std::process::id()
    ));
    assert!(wait_for(5, || env.session("G", "22222222").is_null()));
}

#[test]
fn reply_and_host_refuse_a_session_running_in_a_tui() {
    let env = Env::new();
    goal(&env);
    tui_session(&env, "33333333-cccc", false);
    env.wait_activity("G", "33333333", &["idle", "unread"], 10);
    let out = env.dk(&["reply", "33333333", "hi"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("dk open"), "{}", stderr(&out));
    let out = env.dk(&["host", "33333333"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("still runs in"), "{}", stderr(&out));
    // dk done refuses while it runs.
    let out = env.dk(&["done", "G"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("still runs in"), "{}", stderr(&out));
}

#[test]
fn hooks_report_a_tui_session_waiting_and_answered() {
    let env = Env::new();
    goal(&env);
    let id = "44444444-dddd";
    tui_session(&env, id, true);
    env.wait_activity("G", "44444444", &["working"], 10);
    let cwd = env.root.join("goals/G");
    let hook = |payload: Value| {
        use std::io::Write;
        let mut c = env
            .cmd(&env.root, &["hook", "claude"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        assert!(c.wait().unwrap().success());
    };
    hook(
        serde_json::json!({"hook_event_name": "Notification", "session_id": id, "cwd": cwd, "notification_type": "permission_prompt", "message": "Claude needs your permission to use Bash"}),
    );
    let s = env.wait_activity("G", "44444444", &["waiting"], 10);
    assert_eq!(
        s["waiting_message"],
        "Claude needs your permission to use Bash"
    );
    assert!(env
        .dk_ok(&["show", "G"])
        .contains("waiting: Claude needs your permission"));
    hook(serde_json::json!({"hook_event_name": "PostToolUse", "session_id": id, "cwd": cwd}));
    env.wait_activity("G", "44444444", &["working"], 10);
    // Busy to idle ends a turn: unread until looked at.
    tui_session(&env, id, false);
    env.wait_activity("G", "44444444", &["unread"], 10);
    hook(serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": id, "cwd": cwd}));
    env.wait_activity("G", "44444444", &["idle"], 10);
}

#[test]
fn the_hook_does_nothing_outside_a_goal_or_without_dk_serve() {
    let env = Env::new();
    env.dk_ok(&["serve", "stop"]);
    use std::io::Write;
    let mut c = env
        .cmd(&env.root, &["hook", "claude"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(br#"{"hook_event_name":"Stop","session_id":"x","cwd":"/tmp"}"#)
        .unwrap();
    assert!(c.wait().unwrap().success());
    let mut c = env
        .cmd(&env.root, &["hook", "claude"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(b"not json").unwrap();
    assert!(c.wait().unwrap().success());
    assert!(
        env.server_pid().is_none(),
        "the hook must not start dk serve"
    );
}

#[test]
fn done_closes_hosted_sessions_and_refuses_while_one_works() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "sleep 60");
    env.wait_activity("G", &h, &["working"], 20);
    let out = env.dk(&["done", "G"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("is working"), "{}", stderr(&out));
    let out = env.dk(&["done", "G", "--force"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("closed hosted session"));
    // The conversation's record is archived, not deleted.
    assert!(
        env.root
            .join("goals/.archive/G/.goal/sessions")
            .read_dir()
            .unwrap()
            .count()
            > 0
    );
}

#[test]
fn event_handlers_get_json_and_a_hanging_one_is_killed() {
    let env = Env::new();
    let base = env.base();
    let cfg = env.root.join("docket.toml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        format!(
            "{text}\n[[on]]\nevent = \"session.*\"\nrun = \"cat >> {0}/handled.jsonl; echo $DOCKET_EVENT >> {0}/names.txt\"\n\n[[on]]\nevent = \"goal.created\"\nrun = \"sleep 30\"\n\n[[on]]\nevent = \"goal.created\"\nrun = \"exit 3\"\n",
            base.display()
        ),
    )
    .unwrap();
    goal(&env);
    let h = run(&env, "hi");
    env.wait_activity("G", &h, &["unread"], 20);
    assert!(wait_for(10, || std::fs::read_to_string(
        base.join("names.txt")
    )
    .unwrap_or_default()
    .contains("session.done")));
    let handled = std::fs::read_to_string(base.join("handled.jsonl")).unwrap();
    let first: Value = serde_json::from_str(handled.lines().next().unwrap()).unwrap();
    assert_eq!(first["goal"], "G");
    assert!(first["session"]["id"].is_string());
    assert!(
        first["time"].is_string() && first["project"].is_string() && first.get("data").is_some()
    );
    // The hanging handler did not block dk; it is killed after 10 seconds, the failing one is logged.
    assert!(
        wait_for(20, || env.events().contains("killed after 10s")),
        "{}",
        env.events()
    );
    assert!(env.events().contains("exited with"), "{}", env.events());
}

#[test]
fn open_waits_for_the_turn_then_hands_the_session_to_the_tui() {
    let env = Env::new();
    goal(&env);
    let tui = env.fake_tui();
    let h = run(&env, "sleep 2");
    let s = env.wait_activity("G", &h, &["working"], 20);
    let id = s["id"].as_str().unwrap().to_string();
    let t = std::time::Instant::now();
    let out = env
        .cmd(&env.root, &["open", &h])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("waiting for the running turn to end"));
    assert!(
        t.elapsed().as_millis() >= 1000,
        "open must wait for the turn"
    );
    // The turn finished in docket before the hand-over, and docket no longer runs it.
    assert!(
        env.tui_log().contains(&format!("goals/G --resume {id}")),
        "{}",
        env.tui_log()
    );
    let s = env.session("G", &h);
    assert_eq!(s["place"], "ended");
    assert_eq!(s["last_message"], "slept 2");
}

#[test]
fn open_with_cancel_cuts_the_turn_off() {
    let env = Env::new();
    goal(&env);
    let tui = env.fake_tui();
    let h = run(&env, "sleep 60");
    env.wait_activity("G", &h, &["working"], 20);
    let t = std::time::Instant::now();
    let out = env
        .cmd(&env.root, &["open", &h, "--cancel"])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(t.elapsed().as_secs() < 10);
    assert!(env.tui_log().contains("--resume"));
}

#[test]
fn open_resumes_an_ended_session_and_host_brings_it_back() {
    let env = Env::new();
    goal(&env);
    let tui = env.fake_tui();
    let h = run(&env, "hi");
    env.wait_activity("G", &h, &["unread"], 20);
    // Hand it to the TUI (closes it in docket), then take it back once the TUI is gone.
    env.cmd(&env.root, &["open", &h])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert_eq!(env.session("G", &h)["place"], "ended");
    env.cmd(&env.root, &["open", &h])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert_eq!(env.tui_log().lines().count(), 2);
    env.dk_ok(&["host", &h]);
    assert_eq!(env.session("G", &h)["place"], "hosted");
    let out = env.dk(&["host", &h]);
    assert!(stderr(&out).contains("already hosted"));
    env.dk_ok(&["reply", &h, "back again"]);
    assert!(wait_for(20, || env.session("G", &h)["last_message"]
        == "echo: back again"));
}

#[test]
fn open_switches_to_a_session_running_in_a_pane_instead_of_starting_a_copy() {
    let env = Env::new();
    goal(&env);
    let tui = env.fake_tui();
    tui_session(&env, "55555555-eeee", false);
    env.wait_activity("G", "55555555", &["idle", "unread"], 10);
    let out = env
        .cmd(&env.root, &["open", "55555555"])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("runs in"), "{}", stdout(&out));
    assert!(env.tui_log().is_empty(), "no second copy may be started");
}

#[test]
fn setup_installs_the_hook_only_after_confirming_and_only_once() {
    let env = Env::new();
    let claude = env.base().join("claude-home");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(claude.join("settings.json"), r#"{"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "other"}]}]}}"#).unwrap();
    let setup = |args: &[&str], input: &str| {
        use std::io::Write;
        let mut c = env
            .cmd(&env.root, args)
            .env("CLAUDE_CONFIG_DIR", &claude)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        c.wait_with_output().unwrap()
    };
    // Not a terminal and no --yes: nothing is written.
    let out = setup(&["setup"], "y\n");
    assert!(!out.status.success());
    let s: Value =
        serde_json::from_str(&std::fs::read_to_string(claude.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 1);
    // Confirmed: added beside the existing hooks, with a backup.
    let out = setup(&["setup", "--yes"], "");
    assert!(out.status.success(), "{}", stderr(&out));
    let s: Value =
        serde_json::from_str(&std::fs::read_to_string(claude.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(s["model"], "x");
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert!(s["hooks"]["Notification"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .ends_with(" hook claude"));
    assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], "AskUserQuestion");
    assert!(claude.join("settings.json.docket-backup").exists());
    // Again: nothing changes.
    let out = setup(&["setup", "--yes"], "");
    assert!(stdout(&out).contains("already installed"));
    let s: Value =
        serde_json::from_str(&std::fs::read_to_string(claude.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 2);
}

#[test]
fn handlers_in_the_user_config_run_too() {
    let env = Env::new();
    let base = env.base();
    let cfg = base.join("cfg/config.toml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        format!(
            "{text}\n[[on]]\nevent = \"goal.created\"\nrun = \"cat > {}/global.json\"\n",
            base.display()
        ),
    )
    .unwrap();
    goal(&env);
    assert!(wait_for(10, || std::fs::read_to_string(
        base.join("global.json")
    )
    .map(|t| t.contains("goal.created"))
    .unwrap_or(false)));
}

/// Write an executable script into the test's folder.
fn script(env: &Env, name: &str, body: &str) -> String {
    let p = env.base().join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::process::Command::new("chmod")
        .arg("+x")
        .arg(&p)
        .status()
        .unwrap();
    p.display().to_string()
}

#[test]
fn a_projects_adapter_wins_over_the_users() {
    let env = Env::new();
    goal(&env);
    // The user's config points opencode at the fake agent; the project points it at a wrapper
    // that leaves a mark, then runs the fake agent.
    let mark = env.base().join("project-adapter-ran");
    let wrapper = script(
        &env,
        "project-adapter",
        &format!(
            "touch {}\nexec {} __fake-agent",
            mark.display(),
            dk_bin().display()
        ),
    );
    env.set_harness("opencode");
    let cfg = env.root.join("docket.toml");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    text.push_str(&format!("\n[adapters]\nopencode = [\"{wrapper}\"]\n"));
    std::fs::write(&cfg, text).unwrap();

    let out = env.dk_ok(&["run", "G", "hi"]);
    let h = out
        .split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    env.wait_activity("G", &h, &["unread"], 20);
    assert!(mark.exists(), "the project's adapter did not run");
}

#[test]
fn an_adapter_that_fails_to_start_shows_what_it_said() {
    let env = Env::new();
    goal(&env);
    let broken = script(
        &env,
        "broken-adapter",
        "echo 'ocenv: acp is not supported here' >&2\nexit 1",
    );
    env.set_harness("opencode");
    let cfg = env.root.join("docket.toml");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    text.push_str(&format!("\n[adapters]\nopencode = [\"{broken}\"]\n"));
    std::fs::write(&cfg, text).unwrap();

    let out = env.dk(&["run", "G", "hi"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("acp is not supported here"), "{err}");
    assert!(err.contains("broken-adapter"), "{err}");
    assert!(env.sessions("G").is_empty(), "{:?}", env.sessions("G"));
}

#[test]
fn close_stops_a_hosted_session_hides_it_and_reply_brings_it_back() {
    let env = Env::new();
    goal(&env);
    // Full IDs: with two sessions, the short handles `dk run` printed may stop being unique.
    let h = run(&env, "first");
    let h = env.wait_activity("G", &h, &["unread"], 20)["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other = run(&env, "second");
    let other = env.wait_activity("G", &other, &["unread"], 20)["id"]
        .as_str()
        .unwrap()
        .to_string();

    let out = env.dk_ok(&["close", &h]);
    assert!(out.contains("stopped its adapter"), "{out}");
    let s = env.session("G", &h);
    assert_eq!(s["closed"], true, "{s}");
    assert_eq!(s["place"], "ended", "{s}");
    let rec = std::fs::read_to_string(env.root.join(format!(
        "goals/G/.goal/sessions/{}.toml",
        s["id"].as_str().unwrap()
    )))
    .unwrap();
    assert!(rec.contains("closed = "), "{rec}");

    // Hidden behind a count; listed with --all; left out of the goal's status.
    let handle = |id: &str| env.session("G", id)["handle"].as_str().unwrap().to_string();
    let (hh, oh) = (handle(&h), handle(&other));
    let shown = env.dk_ok(&["show", "G"]);
    assert!(!shown.contains(&hh), "{shown}");
    assert!(shown.contains(&oh), "{shown}");
    assert!(
        shown.contains("1 closed session; `dk show G --all` lists it."),
        "{shown}"
    );
    let all = env.dk_ok(&["show", "G", "--all"]);
    assert!(all.contains(&hh) && all.contains("(closed)"), "{all}");
    env.dk_ok(&["close", &other]);
    assert_eq!(env.ls_json()[0]["status"], "idle");
    assert!(env.dk_ok(&["ls"]).contains('–'));

    // Replying loads it again and it is no longer closed.
    env.dk_ok(&["reply", &h, "again"]);
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["closed"], false, "{s}");
    assert_eq!(s["place"], "hosted", "{s}");
    assert_eq!(s["last_message"], "echo: again");
}

#[test]
fn close_refuses_a_running_turn_unless_cancelled() {
    let env = Env::new();
    goal(&env);
    let h = run(&env, "sleep 60");
    env.wait_activity("G", &h, &["working"], 10);
    let out = env.dk(&["close", &h]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--cancel"), "{}", stderr(&out));
    assert_eq!(env.session("G", &h)["closed"], false);

    env.dk_ok(&["close", &h, "--cancel"]);
    let s = env.session("G", &h);
    assert_eq!(s["closed"], true, "{s}");
    assert_eq!(s["place"], "ended", "{s}");
}

#[test]
fn a_closed_tui_session_reappears_when_it_works_again() {
    let env = Env::new();
    goal(&env);
    tui_session(&env, "44444444-dddd", true);
    env.wait_activity("G", "44444444", &["working"], 10);
    // Working in a TUI: docket cannot stop it, so it refuses.
    let out = env.dk(&["close", "44444444"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("once its turn ends"),
        "{}",
        stderr(&out)
    );

    tui_session(&env, "44444444-dddd", false);
    env.wait_activity("G", "44444444", &["idle", "unread"], 10);
    let out = env.dk_ok(&["close", "44444444"]);
    assert!(!out.contains("stopped"), "{out}");
    assert_eq!(env.session("G", "44444444")["closed"], true);
    assert!(!env.dk_ok(&["show", "G"]).contains("444444"));

    // You type in the TUI again: it is back.
    tui_session(&env, "44444444-dddd", true);
    let s = env.wait_activity("G", "44444444", &["working"], 10);
    assert_eq!(s["closed"], false, "{s}");
    assert!(env.dk_ok(&["show", "G"]).contains("444444"));
}

/// Commit the project to opencode and set `[harnesses.opencode]` in its docket.toml.
fn set_opencode(env: &Env, keys: &str) {
    env.set_harness("opencode");
    let toml = env.root.join("docket.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{text}\n[harnesses.opencode]\n{keys}\n")).unwrap();
}

/// A stand-in for a wrapper such as ocenv, as opencode's api command: it answers
/// `GET /api/session?limit=200` from sessions.json only when run in the project root,
/// and does what `mode` (a file next to it) says: `ok`, `fail`, or `hang`.
fn fake_opencode_api(env: &Env, session: &str) -> std::path::PathBuf {
    let base = env.base();
    std::fs::write(
        base.join("sessions.json"),
        format!(
            r#"{{"data": [{{"id": "{session}", "location": {{"directory": "{}"}}, "time": {{"idle": 1}}}}]}}"#,
            env.root.join("goals/G").display()
        ),
    )
    .unwrap();
    std::fs::write(base.join("mode"), "ok").unwrap();
    let fake = base.join("fake-wrapper");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\n\
             [ \"$(pwd -P)\" = \"{root}\" ] || {{ echo \"wrong folder $(pwd)\" >&2; exit 1; }}\n\
             case \"$(cat {base}/mode)\" in\n\
             fail) echo 'Error: Server at http://127.0.0.1:1 rejected the password' >&2; echo '    at x' >&2; exit 1;;\n\
             hang) sleep 30;;\n\
             esac\n\
             [ \"$1 $2 $3\" = \"api GET /api/session?limit=200\" ] && exec cat {base}/sessions.json\n\
             exit 1\n",
            root = env.root.display(),
            base = base.display()
        ),
    )
    .unwrap();
    Command::new("chmod").arg("+x").arg(&fake).status().unwrap();
    fake
}

fn goal_json(env: &Env) -> Value {
    env.show_json("G")["goal"].clone()
}

#[test]
fn opencode_sessions_are_read_with_the_harness_command_in_the_project_root() {
    let env = Env::new();
    goal(&env);
    let fake = fake_opencode_api(&env, "ses_44444444dddd");
    set_opencode(&env, &format!("command = [\"{}\"]", fake.display()));
    let s = env.wait_activity("G", "ses_44444444", &["idle", "unread"], 10);
    assert_eq!(s["harness"], "opencode");
    assert_eq!(s["place"], "opencode");
    assert_eq!(s["stale"], false);
    assert!(goal_json(&env).get("harness_errors").is_none());
    let out = env.dk(&["host", "44444444"]);
    assert!(!stderr(&out).contains("no session"), "{}", stderr(&out));
}

#[test]
fn a_session_docket_hosted_takes_a_reply_from_opencodes_service_list_unless_it_runs_there() {
    let env = Env::new();
    goal(&env);
    let fake = fake_opencode_api(&env, "ses_none");
    set_opencode(&env, &format!("api = [\"{}\", \"api\"]", fake.display()));
    let h = run(&env, "hi");
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["replyable"], true, "{s}");
    let id = s["id"].as_str().unwrap().to_string();
    // opencode's service lists every stored session, the one docket hosted included.
    let list = |busy: bool| {
        let time = if busy {
            r#"{"idle": 1, "busy": 2}"#
        } else {
            r#"{"idle": 2, "busy": 1}"#
        };
        std::fs::write(
            env.base().join("sessions.json"),
            format!(
                r#"{{"data": [{{"id": "{id}", "location": {{"directory": "{}"}}, "time": {time}}}]}}"#,
                env.root.join("goals/G").display()
            ),
        )
        .unwrap();
    };
    list(false);
    env.dk_ok(&["serve", "stop"]);
    assert!(wait_for(5, || env.server_pid().is_none()));

    // After the restart, nothing hosts it and the service shows it idle: it takes a reply.
    assert!(wait_for(10, || env.session("G", &h)["place"] == "opencode"));
    let s = env.session("G", &h);
    assert_eq!(s["hosted"], true, "{s}");
    assert_eq!(s["replyable"], true, "{s}");

    // Working in the service, it runs there: no reply.
    list(true);
    let s = env.wait_activity("G", &h, &["working"], 10);
    assert_eq!(s["replyable"], false, "{s}");
    let out = env.dk(&["reply", &h, "no"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("runs in opencode's service"),
        "{}",
        stderr(&out)
    );

    // Idle again, a reply loads it back into docket.
    list(false);
    assert!(wait_for(10, || env.session("G", &h)["replyable"] == true));
    env.dk_ok(&["reply", &h, "carry on"]);
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["place"], "hosted");
    assert_eq!(s["last_message"], "echo: carry on");
}

#[test]
fn a_failing_api_command_is_shown_and_its_sessions_keep_their_last_known_state() {
    let env = Env::new();
    goal(&env);
    let fake = fake_opencode_api(&env, "ses_55555555eeee");
    set_opencode(&env, &format!("api = [\"{}\", \"api\"]", fake.display()));
    env.wait_activity("G", "ses_55555555", &["idle", "unread"], 10);
    std::fs::write(env.base().join("mode"), "fail").unwrap();
    assert!(wait_for(10, || goal_json(&env)["harness_errors"].is_array()));
    let errors = goal_json(&env)["harness_errors"].to_string();
    assert!(errors.contains("opencode: `"), "{errors}");
    assert!(errors.contains("rejected the password"), "{errors}");
    assert!(errors.contains("as of"), "{errors}");
    let s = env.session("G", "ses_55555555");
    assert_eq!(s["place"], "opencode", "{s}");
    assert_eq!(s["stale"], true, "{s}");
    assert!(env.dk_ok(&["ls"]).contains("rejected the password"));
    assert!(env.dk_ok(&["show", "G"]).contains("(last known)"));
    // Once it answers again, the error goes away.
    std::fs::write(env.base().join("mode"), "ok").unwrap();
    assert!(wait_for(10, || goal_json(&env)
        .get("harness_errors")
        .is_none()));
    assert_eq!(env.session("G", "ses_55555555")["stale"], false);
}

#[test]
fn a_hanging_api_command_times_out() {
    let env = Env::new();
    goal(&env);
    let fake = fake_opencode_api(&env, "ses_66666666ffff");
    std::fs::write(env.base().join("mode"), "hang").unwrap();
    set_opencode(&env, &format!("api = [\"{}\", \"api\"]", fake.display()));
    assert!(wait_for(20, || goal_json(&env)["harness_errors"]
        .to_string()
        .contains("did not answer within 5s")));
    let t = std::time::Instant::now();
    env.dk_ok(&["ls"]);
    assert!(t.elapsed().as_secs() < 8, "ls took {:?}", t.elapsed());
}

#[test]
fn a_missing_harness_is_not_reported_unless_configured() {
    let env = Env::new();
    goal(&env);
    // The test environment's default opencode does not exist.
    env.set_harness("opencode");
    env.dk_ok(&["ls"]);
    assert!(goal_json(&env).get("harness_errors").is_none());
    set_opencode(&env, "command = [\"/nonexistent/ocenv\"]");
    assert!(wait_for(10, || goal_json(&env)["harness_errors"]
        .to_string()
        .contains("/nonexistent/ocenv api")));
}

#[test]
fn the_tui_command_starts_and_resumes_sessions() {
    let env = Env::new();
    goal(&env);
    let tui = env.fake_tui();
    set_opencode(
        &env,
        &format!("tui = [\"{}\", \"--wrapped\"]", tui.display()),
    );
    env.dk_ok(&["run", "G", "hi", "--tui"]);
    let log = env.tui_log();
    assert!(
        log.contains(&format!(
            "{} --wrapped --prompt hi",
            env.root.join("goals/G").display()
        )),
        "{log}"
    );
}
