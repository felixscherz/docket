//! docs/specs/projects.md: States, Setup, the streamed requests, and `dk serve` stopping during setup.

mod common;
use common::{git, Env};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

/// A setup script driven by files in the test's root: it records what it sees, prints 30 lines, and then fails
/// (`setup-fail`), waits (`setup-hang`, ignoring SIGTERM with `setup-trap`) or succeeds.
fn setup_script(e: &Env, p: &Path) {
    let r = e.root().display().to_string();
    let script = format!(
        "#!/bin/sh\n\
         pwd > '{r}/setup-cwd'\n\
         env | grep '^DOCKET_' | sort > '{r}/setup-env'\n\
         printf '%s' \"$DOCKET_CHECKOUTS\" > '{r}/setup-checkouts'\n\
         cat > '{r}/setup-stdin'\n\
         echo $$ > '{r}/setup-pid'\n\
         for i in $(seq 1 30); do echo line$i; done\n\
         echo to-stderr >&2\n\
         if [ -e '{r}/setup-trap' ]; then trap '' TERM; fi\n\
         if [ -e '{r}/setup-hang' ]; then touch '{r}/setup-hanging'; while [ -e '{r}/setup-hang' ]; do sleep 0.05; done; fi\n\
         if [ -e '{r}/setup-fail' ]; then exit 3; fi\n\
         echo done >> '{r}/setup-runs'\n"
    );
    std::fs::write(p.join("setup.sh"), script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p.join("setup.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("setup = \"\\\"$DOCKET_PROJECT_DIR/setup.sh\\\"\"\n{t}"),
    )
    .unwrap();
}

fn record(dir: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(dir.join(".docket/workspace.toml")).unwrap()).unwrap()
}

fn state(dir: &Path) -> String {
    record(dir)["state"].as_str().unwrap().to_string()
}

fn touch(e: &Env, name: &str) {
    std::fs::write(e.root().join(name), "").unwrap();
}

fn rm(e: &Env, name: &str) {
    let _ = std::fs::remove_file(e.root().join(name));
}

fn events_of(e: &Env, event: &str) -> Vec<Value> {
    e.events()
        .into_iter()
        .filter(|v| v["event"] == event)
        .collect()
}

/// The process group of a process. The script need not lead it: some shells run it in a process of its own.
fn group(pid: &str) -> String {
    let o = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", pid.trim()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .status()
        .unwrap()
        .success()
}

#[test]
fn setup_runs_in_the_workspace_with_its_variables_stdin_and_log() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api", "web"]);
    setup_script(&e, &p);
    let out = e.dk_in(&p, &["ws", "new", "s", "--repo", "api", "--repo", "web"]);
    out.ok();
    // The output is streamed by dk ws new.
    assert!(
        out.stdout.contains("line1\n")
            && out.stdout.contains("line30\n")
            && out.stdout.contains("to-stderr"),
        "{}",
        out.stdout
    );
    let w = p.join("workspaces/s");
    assert_eq!(
        std::fs::read_to_string(e.root().join("setup-cwd"))
            .unwrap()
            .trim(),
        w.display().to_string()
    );
    let env = std::fs::read_to_string(e.root().join("setup-env")).unwrap();
    for want in [
        format!("DOCKET_DIR={}", w.display()),
        "DOCKET_KIND=workspace".into(),
        "DOCKET_NAME=s".into(),
        format!("DOCKET_PROJECT_DIR={}", p.display()),
        "DOCKET_PORT_OFFSET=100".into(),
    ] {
        assert!(env.contains(&want), "{want} missing:\n{env}");
    }
    for not in [
        "DOCKET_SESSION=",
        "DOCKET_HARNESS=",
        "DOCKET_STARTED_BY=",
        "DOCKET_BOT_ID=",
    ] {
        assert!(!env.contains(not), "{not} present:\n{env}");
    }
    assert_eq!(
        std::fs::read_to_string(e.root().join("setup-checkouts")).unwrap(),
        format!(
            "api\t{}\ts\nweb\t{}\ts\n",
            w.join("api").display(),
            w.join("web").display()
        )
    );
    let stdin: Value =
        serde_json::from_str(&std::fs::read_to_string(e.root().join("setup-stdin")).unwrap())
            .unwrap();
    assert_eq!(stdin["kind"], "workspace");
    assert_eq!(stdin["name"], "s");
    assert_eq!(stdin["dir"], json!(w));
    assert_eq!(stdin["record"]["state"], "setting_up");
    assert_eq!(stdin["record"]["repos"]["api"]["checkout"], "api");
    assert_eq!(stdin["record"]["repos"]["api"]["branch"], "s");
    let log = std::fs::read_to_string(w.join(".docket/setup.log")).unwrap();
    assert!(log.contains("line30") && log.contains("to-stderr"), "{log}");
    assert!(!w.join(".docket/setup.pid").exists());
    assert_eq!(state(&w), "active");
    // Events: setup_started, setup_done, created once. Their handlers run side by side, so they come in any order.
    e.until("the events of the setup", || {
        ["setup_started", "setup_done", "created"]
            .iter()
            .all(|n| !events_of(&e, &format!("workspace.{n}")).is_empty())
    });
    assert_eq!(events_of(&e, "workspace.setup_started").len(), 1);
    assert_eq!(events_of(&e, "workspace.setup_done").len(), 1);
    assert_eq!(
        events_of(&e, "workspace.setup_done")[0]["data"]["by"],
        common::me()
    );
    // Again: setup.log moves to setup.log.1; created is not emitted again.
    std::fs::write(w.join(".docket/setup.log"), "the first run\n").unwrap();
    e.dk_in(&p, &["ws", "setup", "s"]).ok();
    assert_eq!(
        std::fs::read_to_string(w.join(".docket/setup.log.1")).unwrap(),
        "the first run\n"
    );
    e.until("a second setup_done", || {
        events_of(&e, "workspace.setup_done").len() == 2
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(events_of(&e, "workspace.created").len(), 1);
    // dk ws show: the folder, the record, the end of setup.log.
    let show = e.dk_in(&p, &["ws", "show", "s"]);
    show.ok();
    assert!(
        show.stdout.starts_with(&w.display().to_string()),
        "{}",
        show.stdout
    );
    assert!(
        show.stdout.contains("state = \"active\""),
        "{}",
        show.stdout
    );
    assert!(
        show.stdout.contains("line30") && !show.stdout.contains("line10\n"),
        "{}",
        show.stdout
    );
}

#[test]
fn a_failing_setup_keeps_the_workspace_in_setup_failed() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    setup_script(&e, &p);
    touch(&e, "setup-fail");
    let out = e.dk_in(&p, &["ws", "new", "f"]);
    assert_eq!(out.code, 1);
    assert!(
        out.stderr.contains("setup exited with 3")
            && out.stderr.contains("line30")
            && out.stderr.contains("to-stderr")
            && out.stderr.contains("line12\n")
            && !out.stderr.contains("line11\n")
            && out
                .stderr
                .contains("setup failed; fix it and run dk ws setup f, or dk ws rm f"),
        "{}",
        out.stderr
    );
    let w = p.join("workspaces/f");
    assert_eq!(state(&w), "setup_failed");
    assert_eq!(record(&w)["ready"].as_bool(), Some(false));
    assert!(w.join("api/README.md").exists(), "the checkouts stay");
    let ev = e.wait_event("setup_failed", |v| v["event"] == "workspace.setup_failed");
    assert_eq!(ev["data"]["reason"], "setup exited with 3");
    assert_eq!(ev["data"]["by"], common::me());
    assert!(events_of(&e, "workspace.error").is_empty());
    assert!(events_of(&e, "workspace.created").is_empty());
    // A session and a terminal start in it.
    e.dk_in(&p, &["session", "new", "f"]).ok();
    // dk ws setup succeeds afterwards; created is emitted now, once.
    rm(&e, "setup-fail");
    e.dk_in(&p, &["ws", "setup", "f"]).ok();
    assert_eq!(state(&w), "active");
    assert_eq!(record(&w)["ready"].as_bool(), Some(true));
    e.until("created", || events_of(&e, "workspace.created").len() == 1);
    // A signal is a failure too.
    touch(&e, "setup-hang");
    let child = e.spawn_dk(&p, &["ws", "setup", "f"]);
    e.until("setup to hang", || e.root().join("setup-hanging").exists());
    // Kill the whole group, the shell docket started included.
    let recorded = std::fs::read_to_string(w.join(".docket/setup.pid")).unwrap();
    let pgid = recorded.split_whitespace().next().unwrap().to_string();
    std::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{pgid}")])
        .status()
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    rm(&e, "setup-hang");
    e.until("setup_failed", || state(&w) == "setup_failed");
    e.until("the second setup_failed", || {
        events_of(&e, "workspace.setup_failed").len() == 2
    });
    let ev = events_of(&e, "workspace.setup_failed");
    assert_eq!(ev[1]["data"]["reason"], "setup was ended by signal 9");
}

#[test]
fn no_wait_returns_before_setup_and_without_one() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    // Without setup.
    let out = e.dk_in(&p, &["ws", "new", "a", "--no-wait"]);
    out.ok();
    assert_eq!(out.stdout.trim(), "created a");
    assert_eq!(state(&p.join("workspaces/a")), "active");
    // dk ws setup without a setup command is refused.
    let out = e.dk_in(&p, &["ws", "setup", "a"]);
    out.fails();
    assert!(
        out.stderr
            .contains(&format!("{} has no setup command", p.display())),
        "{}",
        out.stderr
    );
    // With setup, returning while it runs.
    setup_script(&e, &p);
    touch(&e, "setup-hang");
    let out = e.dk_in(&p, &["ws", "new", "b", "--no-wait"]);
    out.ok();
    assert_eq!(
        out.stdout.trim(),
        "created b; setup runs in dk serve, dk ws ls shows its state"
    );
    let w = p.join("workspaces/b");
    assert_eq!(state(&w), "setting_up");
    assert!(w.join(".docket/setup.pid").exists());
    let ls = e.dk_in(&p, &["ws", "ls"]);
    assert!(ls.stdout.contains("setting_up"), "{}", ls.stdout);
    rm(&e, "setup-hang");
    e.until("active", || state(&w) == "active");
    assert!(!w.join(".docket/setup.pid").exists());
    // dk ws setup --no-wait.
    touch(&e, "setup-hang");
    let out = e.dk_in(&p, &["ws", "setup", "b", "--no-wait"]);
    out.ok();
    assert_eq!(
        out.stdout.trim(),
        "setup runs in dk serve, dk ws ls shows its state"
    );
    rm(&e, "setup-hang");
    e.until("active", || state(&w) == "active");
    // Failing before setup (step 4) fails as without --no-wait.
    let url = git(
        &p.join("repositories/api"),
        &["remote", "get-url", "origin"],
    );
    git(
        &e.root().join("src-api"),
        &[
            "push",
            "-q",
            url.trim_start_matches("file://"),
            "HEAD:refs/heads/c",
        ],
    );
    let out = e.dk_in(&p, &["ws", "new", "c", "--no-wait"]);
    out.fails();
    assert!(
        out.stderr.contains("branch c exists in api"),
        "{}",
        out.stderr
    );
}

/// Each row of the States table, with its messages.
#[test]
fn the_states_table() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    setup_script(&e, &p);
    let try_all = |e: &Env, slug: &str| -> (String, String, String, String) {
        let s = e.dk_in(&p, &["session", "new", slug]);
        let t = e.dk_in(&p, &["term", "new", slug]);
        let a = e.dk_in(&p, &["ws", "add", slug, "web"]);
        let u = e.dk_in(&p, &["ws", "setup", slug]);
        let msg = |o: &common::Out| {
            if o.code == 0 {
                "ok".to_string()
            } else {
                o.stderr.trim().trim_start_matches("dk: ").to_string()
            }
        };
        (msg(&s), msg(&t), msg(&a), msg(&u))
    };
    // setting_up.
    touch(&e, "setup-hang");
    e.dk_in(&p, &["ws", "new", "su", "--repo", "api", "--no-wait"])
        .ok();
    let (s, t, a, u) = try_all(&e, "su");
    assert_eq!(s, "workspace su is setting_up");
    assert_eq!(t, "workspace su is setting_up");
    assert_eq!(a, "setup is running in su");
    assert_eq!(u, "setup is running in su");
    rm(&e, "setup-hang");
    let su = p.join("workspaces/su");
    e.until("active", || state(&su) == "active");
    // active: everything starts (ws add runs setup over the whole workspace).
    let (s, t, a, u) = try_all(&e, "su");
    assert_eq!(
        (s.as_str(), t.as_str(), a.as_str(), u.as_str()),
        ("ok", "ok", "ok", "ok")
    );
    // setup_failed: as active.
    e.dk_in(&p, &["ws", "new", "sf", "--repo", "api"]).ok();
    touch(&e, "setup-fail");
    e.dk_in(&p, &["ws", "setup", "sf"]).fails();
    let sf = p.join("workspaces/sf");
    assert_eq!(state(&sf), "setup_failed");
    let s = e.dk_in(&p, &["session", "new", "sf"]);
    s.ok();
    e.dk_in(&p, &["term", "new", "sf"]).ok();
    rm(&e, "setup-fail");
    e.dk_in(&p, &["ws", "add", "sf", "web"]).ok();
    // deleting: a failing hook leaves it there.
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("{t}\n[[before_delete]]\nrun = \"exit 2\"\n"),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "rm", "sf"]).fails();
    assert_eq!(state(&sf), "deleting");
    let (s, t2, a, u) = try_all(&e, "sf");
    assert_eq!(s, "workspace sf is deleting");
    assert_eq!(t2, "workspace sf is deleting");
    assert_eq!(a, "workspace sf is deleting");
    assert_eq!(u, "workspace sf is deleting");
    e.dk_in(&p, &["ws", "rm", "sf", "--force"]).ok();
    assert!(!sf.exists(), "dk ws rm continues");
    std::fs::write(p.join("docket.toml"), &t).unwrap();
    // creating: dk serve stopped during the fetch.
    e.kill_serve();
    let fake = e.fake_git_dir();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
    touch(&e, "hang-fetch");
    let mut child = e.spawn_dk(&p, &["ws", "new", "cr", "--repo", "api"]);
    e.until("the fetch", || e.root().join("fetch-hanging").exists());
    // While the creation holds the lock, dk ws add and dk ws setup fail at once.
    let a = e.dk_in(&p, &["ws", "add", "cr", "web"]);
    assert!(
        a.stderr.contains("workspace cr is being changed"),
        "{}",
        a.stderr
    );
    e.kill_serve();
    let _ = child.kill();
    let _ = child.wait();
    rm(&e, "hang-fetch");
    e.start_serve();
    let (s, t, a, u) = try_all(&e, "cr");
    assert_eq!(s, "workspace cr is creating");
    assert_eq!(t, "workspace cr is creating");
    assert_eq!(a, "workspace cr is creating");
    assert_eq!(u, "workspace cr is creating");
    e.dk_in(&p, &["ws", "rm", "cr"]).ok();
    assert!(!p.join("workspaces/cr").exists());
}

#[test]
fn resuming_and_forking_count_as_starting_while_running_sessions_go_on() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let running = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let stopped = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    // `stopped` becomes interrupted when dk serve restarts; `running` is resumed first.
    e.kill_serve();
    e.start_serve();
    e.dk(&["send", &running, "hello"]).ok();
    setup_script(&e, &p);
    touch(&e, "setup-hang");
    e.dk_in(&p, &["ws", "setup", "w", "--no-wait"]).ok();
    let w = p.join("workspaces/w");
    assert_eq!(state(&w), "setting_up");
    // A running session keeps taking prompts.
    e.dk(&["send", &running, "again"]).ok();
    e.dk(&["session", "wait", &running]).ok();
    // Resuming and forking are refused.
    let out = e.dk(&["send", &stopped, "hello"]);
    out.fails();
    assert!(
        out.stderr.contains("workspace w is setting_up"),
        "{}",
        out.stderr
    );
    let out = e.dk_in(&p, &["session", "new", "w", "--fork", &running]);
    out.fails();
    assert!(
        out.stderr.contains("workspace w is setting_up"),
        "{}",
        out.stderr
    );
    rm(&e, "setup-hang");
    e.until("active", || state(&w) == "active");
}

#[test]
fn dk_serve_stopped_during_setup_ends_it_on_restart() {
    let mut e = Env::serving_with_short_timeouts();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    setup_script(&e, &p);
    touch(&e, "setup-hang");
    touch(&e, "setup-trap");
    e.dk_in(&p, &["ws", "new", "k", "--no-wait"]).ok();
    e.until("setup to hang", || e.root().join("setup-hanging").exists());
    let pid = std::fs::read_to_string(e.root().join("setup-pid")).unwrap();
    let w = p.join("workspaces/k");
    let recorded = std::fs::read_to_string(w.join(".docket/setup.pid")).unwrap();
    assert_eq!(
        recorded.split_whitespace().next(),
        Some(group(&pid).as_str())
    );
    e.kill_serve();
    assert!(
        alive(&pid),
        "setup outlives a killed dk serve until the next start"
    );
    e.start_serve();
    // The group is ended (with SIGKILL: it traps SIGTERM), the file removed, the state failed.
    e.until("setup to end", || !alive(&pid));
    assert!(!w.join(".docket/setup.pid").exists());
    assert_eq!(state(&w), "setup_failed");
    let ev = e.wait_event("setup_failed", |v| v["event"] == "workspace.setup_failed");
    assert_eq!(ev["data"]["reason"], "dk serve stopped during setup");
    assert!(ev["data"]["by"].is_null());
    rm(&e, "setup-hang");
    rm(&e, "setup-trap");
    // dk serve stop ends a running setup (one that does not trap SIGTERM) and leaves the state to the next start,
    // whose sweep fails the workspace.
    touch(&e, "setup-hang");
    rm(&e, "setup-hanging");
    e.dk_in(&p, &["ws", "setup", "k", "--no-wait"]).ok();
    e.until("setup to hang", || e.root().join("setup-hanging").exists());
    let pid = std::fs::read_to_string(e.root().join("setup-pid")).unwrap();
    e.dk(&["serve", "stop"]).ok();
    if let Some(mut c) = e.serve.take() {
        let _ = c.wait();
    }
    // The process can stay for a moment after it ended, until the init process collects it.
    e.until("dk serve stop to end the setup", || !alive(&pid));
    assert_eq!(
        state(&w),
        "setting_up",
        "the stop leaves the state to the next start"
    );
    assert_eq!(events_of(&e, "workspace.setup_failed").len(), 1);
    e.start_serve();
    assert_eq!(state(&w), "setup_failed");
    e.until("the sweep's event", || {
        events_of(&e, "workspace.setup_failed").len() == 2
    });
    let ev = &events_of(&e, "workspace.setup_failed")[1];
    assert_eq!(ev["data"]["reason"], "dk serve stopped during setup");
    assert!(ev["data"]["by"].is_null());
    rm(&e, "setup-hang");
}

#[test]
fn dk_ws_rm_during_setup_ends_it_and_creation_says_so() {
    let e = Env::serving_with_short_timeouts();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    setup_script(&e, &p);
    // A setup_failed workspace with a session, set up again: rm during that setup stops the session too.
    touch(&e, "setup-fail");
    e.dk_in(&p, &["ws", "new", "x"]).fails();
    rm(&e, "setup-fail");
    let id = Env::id(&e.dk_in(&p, &["session", "new", "x"]));
    touch(&e, "setup-hang");
    touch(&e, "setup-trap");
    rm(&e, "setup-hanging");
    let child = e.spawn_dk_out(&p, &["ws", "setup", "x"]);
    e.until("setup to hang", || e.root().join("setup-hanging").exists());
    let pid = std::fs::read_to_string(e.root().join("setup-pid")).unwrap();
    let w = p.join("workspaces/x");
    e.dk_in(&p, &["ws", "rm", "x"]).ok();
    e.until(
        "setup to be ended, with SIGKILL since it traps SIGTERM",
        || !alive(&pid),
    );
    assert!(!w.exists());
    assert!(e.root().join(format!("launcher-pid-{id}")).exists());
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("workspace x was deleted during setup"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ended = e.wait_event("session ended", |v| {
        v["event"] == "session.ended" && v["session"]["id"] == id.as_str()
    });
    assert_eq!(ended["space"]["name"], "x");
    rm(&e, "setup-trap");
}

/// The same slug created again while an old creation of it still waits to finish its setup: the old creation finds
/// another `id` and leaves the new workspace alone.
#[test]
fn an_old_creation_leaves_a_new_workspace_of_its_slug_alone() {
    let mut e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    setup_script(&e, &p);
    let gate = e.root().join("gate");
    e.kill_serve();
    e.start_serve_with(&[("DOCKET_TEST_SETUP_END_GATE", gate.to_str().unwrap())]);
    touch(&e, "gate");
    let old = e.spawn_dk_out(&p, &["ws", "new", "y"]);
    // Its setup ends at once; the creation then waits at the gate, before it takes the lock again.
    e.until("the old setup", || e.root().join("setup-runs").exists());
    let y = p.join("workspaces/y");
    assert_eq!(state(&y), "setting_up");
    let old_id = record(&y)["id"].as_str().unwrap().to_string();
    e.dk_in(&p, &["ws", "rm", "y"]).ok();
    e.dk_in(&p, &["ws", "new", "y", "--no-wait"]).ok();
    // The new creation's setup waits at the gate too; let both go.
    rm(&e, "gate");
    let out = old.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("workspace y was deleted during setup"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    e.until("the new y active", || state(&y) == "active");
    assert_ne!(record(&y)["id"].as_str().unwrap(), old_id);
    let created = || {
        events_of(&e, "workspace.created")
            .into_iter()
            .filter(|v| v["space"]["name"] == "y")
            .count()
    };
    e.until("the new y's workspace.created", || created() > 0);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(created(), 1, "only the new y is created");
}

#[test]
fn a_streamed_request_ends_with_one_result_line() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let talk = |line: Value| -> Vec<Value> {
        let mut s =
            std::os::unix::net::UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
        let mut l = line.to_string();
        l.push('\n');
        s.write_all(l.as_bytes()).unwrap();
        BufReader::new(s)
            .lines()
            .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
            .collect()
    };
    let ctx = json!({"cwd": p, "caller": common::me()});
    let lines = talk(json!({"op": "ws_new", "slug": "s", "ctx": ctx}));
    assert_eq!(lines.last().unwrap()["type"], "result");
    assert_eq!(lines.last().unwrap()["ok"], true);
    assert_eq!(lines.iter().filter(|l| l["type"] == "result").count(), 1);
    // The old repos shape does not parse, and still ends with a result.
    let lines = talk(json!({"op": "ws_new", "slug": "t", "repos": ["api"], "ctx": ctx}));
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["type"], "result");
    assert_eq!(lines[0]["ok"], false);
    assert!(lines[0]["error"]
        .as_str()
        .unwrap()
        .contains("bad request ws_new"));
    let lines = talk(json!({"op": "ws_setup", "slug": "s", "frobnicate": 1, "ctx": ctx}));
    assert_eq!(lines[0]["type"], "result");
    // A failure is a result too, also with no_wait.
    let lines = talk(json!({"op": "ws_new", "slug": "s", "no_wait": true, "ctx": ctx}));
    assert_eq!(lines.last().unwrap()["ok"], false);
    assert!(lines.last().unwrap()["error"]
        .as_str()
        .unwrap()
        .contains("exists"));
}

/// PR polling follows the States table: `active` and `setup_failed` are polled, `setting_up` is not.
#[test]
fn pr_polling_follows_the_states() {
    let mut e = Env::new();
    let root = e.root();
    let gh = root.join("bin/gh");
    std::fs::write(
        &gh,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{r}/gh-args'\necho '[]'\n",
            r = root.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.write_config("bots = []\nprojects = []\n[forge]\ninterval = 0\n");
    let path = e.path_with(&root.join("bin"));
    e.start_serve_with(&[("PATH", &path)]);
    let p = e.project("proj", &["api"]);
    setup_script(&e, &p);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(p.join("docket.toml"), format!("forge = \"gh\"\n{t}")).unwrap();
    touch(&e, "setup-hang");
    e.dk_in(&p, &["ws", "new", "w", "--no-wait"]).ok();
    let v = e
        .dk_in(&p, &["pr", "ls", "w", "--refresh", "--json"])
        .ok()
        .json();
    assert!(
        v[0]["error"]
            .as_str()
            .unwrap_or("")
            .contains("workspace w is setting_up"),
        "{v}"
    );
    rm(&e, "setup-hang");
    let w = p.join("workspaces/w");
    e.until("active", || state(&w) == "active");
    touch(&e, "setup-fail");
    e.dk_in(&p, &["ws", "setup", "w"]).fails();
    let v = e
        .dk_in(&p, &["pr", "ls", "w", "--refresh", "--json"])
        .ok()
        .json();
    assert!(v[0]["error"].is_null(), "{v}");
    assert_eq!(v[0]["repos"]["api"]["branch"], "w");
    let args = std::fs::read_to_string(root.join("gh-args")).unwrap();
    assert!(args.contains("--head w"), "{args}");
}
