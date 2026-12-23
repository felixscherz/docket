//! docs/specs/project-sessions.md: sessions in a project folder.

mod common;
use common::{git, Env};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A project folder with several repositories' layout (no repositories yet), in the inventory.
fn multi(e: &Env, name: &str) -> PathBuf {
    let p = e.root().join(name);
    std::fs::create_dir_all(&p).unwrap();
    e.dk_in(&p, &["init"]).ok();
    p
}

/// A single-repository project: a clone of a fresh remote, `dk init` in it.
fn single(e: &Env, name: &str) -> PathBuf {
    let url = e.remote(name);
    let c = e.root().join(name);
    git(&e.root(), &["clone", "-q", &url, c.to_str().unwrap()]);
    e.dk_in(&c, &["init"]).ok();
    c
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

fn launcher_cwd(e: &Env, id: &str) -> String {
    std::fs::read_to_string(e.root().join(format!("launcher-cwd-{id}")))
        .unwrap()
        .trim()
        .to_string()
}

fn read(e: &Env, id: &str) -> String {
    let out = e.dk(&["session", "read", id]);
    out.ok();
    out.stdout
}

/// Send a prompt and return the agent's text once the turn ends.
fn ask(e: &Env, id: &str, text: &str) -> String {
    e.dk(&["session", "send", id, text]).ok();
    assert_eq!(e.dk(&["session", "wait", id, "--timeout", "30"]).code, 0);
    read(e, id)
}

fn expected_env(p: &Path, id: &str) -> Vec<String> {
    let name = p.file_name().unwrap().to_string_lossy();
    vec![
        format!("DOCKET_DIR={}", p.display()),
        "DOCKET_HARNESS=fake".into(),
        "DOCKET_KIND=project".into(),
        format!("DOCKET_NAME={name}"),
        format!("DOCKET_PROJECT_DIR={}", p.display()),
        format!("DOCKET_SESSION={id}"),
        "DOCKET_STARTED_BY=me".into(),
    ]
}

/// Delete a space's folder while its session runs, which may still write a file there meanwhile.
fn remove_in_use(e: &Env, dir: &Path) {
    e.until("the folder to be deleted", || {
        std::fs::remove_dir_all(dir).is_ok() || !dir.exists()
    });
}

#[test]
fn a_session_runs_in_a_multi_repository_project_folder_by_name_and_path() {
    let e = Env::serving();
    let p = multi(&e, "acme");
    for arg in [
        "project:acme".to_string(),
        format!("project:{}", p.display()),
    ] {
        let id = Env::id(e.dk(&["session", "new", &arg]).ok());
        assert_eq!(launcher_cwd(&e, &id), p.display().to_string());
        assert_eq!(launcher_env(&e, &id), expected_env(&p, &id));
        assert_eq!(e.state_of(&p, &id), "active");
        e.dk(&["session", "stop", &id]).ok();
    }
    // A relative path from the current directory, and --project ignored with project:.
    let id = Env::id(
        e.dk_in(&p, &["session", "new", "project:.", "--project", "nope"])
            .ok(),
    );
    assert_eq!(launcher_cwd(&e, &id), p.display().to_string());
    // Listed under its label.
    let ls = e.dk(&["session", "ls", "project:acme"]);
    ls.ok();
    assert!(ls.stdout.contains(&id[..4]), "{}", ls.stdout);
    let all = e.dk(&["session", "ls"]);
    assert!(all.stdout.contains("project:acme"), "{}", all.stdout);
    // dk project ls counts the project's own sessions that are not ended.
    let pl = e.dk(&["project", "ls"]);
    pl.ok();
    assert!(pl.stdout.contains("sessions 1 "), "{}", pl.stdout);
}

#[test]
fn a_session_in_a_single_repository_project_works_in_the_clone() {
    let e = Env::serving();
    let c = single(&e, "app");
    // The exclude line is gone, as in a project whose docket.toml was written by hand.
    let exclude = c.join(".git/info/exclude");
    let kept: String = std::fs::read_to_string(&exclude)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.trim() != "/.docket/")
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(&exclude, kept).unwrap();
    let id = Env::id(e.dk(&["session", "new", "project:app"]).ok());
    assert_eq!(launcher_cwd(&e, &id), c.display().to_string());
    assert_eq!(launcher_env(&e, &id), expected_env(&c, &id));
    assert!(std::fs::read_to_string(&exclude)
        .unwrap()
        .lines()
        .any(|l| l == "/.docket/"));
    // docket.toml is the user's own change; .docket/ is not in git status.
    let st = git(&c, &["status", "--porcelain"]);
    assert!(!st.contains(".docket"), "{st}");
    // The agent sees the clone's files.
    let out = ask(&e, &id, "sh ls");
    assert!(out.contains("README.md"), "{out}");
}

#[test]
fn naming_a_project_that_is_ambiguous_unknown_or_unavailable_fails() {
    let e = Env::serving();
    let a = e.root().join("a/proj");
    let b = e.root().join("b/proj");
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
        e.dk_in(d, &["init"]).ok();
    }
    let out = e.dk(&["session", "new", "project:proj"]);
    out.fails();
    assert!(
        out.stderr.contains("ambiguous")
            && out.stderr.contains(&a.display().to_string())
            && out.stderr.contains(&b.display().to_string()),
        "{}",
        out.stderr
    );
    let out = e.dk(&["session", "new", "project:nope"]);
    out.fails();
    assert!(
        out.stderr
            .contains("no project named nope in the inventory"),
        "{}",
        out.stderr
    );
    // Not in the inventory.
    let stray = e.root().join("stray");
    std::fs::create_dir_all(&stray).unwrap();
    std::fs::write(stray.join("docket.toml"), "").unwrap();
    let out = e.dk(&["session", "new", &format!("project:{}", stray.display())]);
    out.fails();
    assert!(
        out.stderr
            .contains("project stray is unavailable: not in the inventory"),
        "{}",
        out.stderr
    );
    // No docket.toml, by name.
    let nt = multi(&e, "notoml");
    std::fs::remove_file(nt.join("docket.toml")).unwrap();
    let out = e.dk(&["session", "new", "project:notoml"]);
    out.fails();
    assert!(
        out.stderr
            .contains("project notoml is unavailable: no docket.toml"),
        "{}",
        out.stderr
    );
    // Its folder gone, by name and by path.
    let gone = multi(&e, "gone");
    std::fs::remove_dir_all(&gone).unwrap();
    for arg in [
        "project:gone".to_string(),
        format!("project:{}", gone.display()),
    ] {
        let out = e.dk(&["session", "new", &arg]);
        out.fails();
        assert!(
            out.stderr.contains(&format!(
                "project gone is unavailable: {} does not exist",
                gone.display()
            )),
            "{}",
            out.stderr
        );
    }
    assert!(!gone.exists(), "a failed start never makes the folder");
}

#[test]
fn an_unreadable_docket_toml_blocks_only_a_launcher_that_would_come_from_it() {
    let mut e = Env::new();
    // No npx on dk serve's PATH: the built-in launcher is chosen and then fails to run.
    e.write_config(&format!(
        "bots = []\nprojects = []\nharness = \"fake\"\n[launchers]\nfake = [\"{}\"]\n",
        e.launcher().display()
    ));
    e.start_serve_with(&[("PATH", "/usr/bin:/bin")]);
    let p = multi(&e, "proj");
    std::fs::write(
        p.join("docket.toml"),
        "harness = \"projects\"\nfrobnicate = 1\n[launchers]\nprojects = [\"/nowhere\"]\n",
    )
    .unwrap();
    // The harness falls back to the user's, whose launcher starts.
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    assert_eq!(e.record(&p, &id)["harness"].as_str(), Some("fake"));
    // A launcher only the project has: fails naming the setting.
    let out = e.dk(&["session", "new", "project:proj", "--harness", "projects"]);
    out.fails();
    assert!(out.stderr.contains("frobnicate"), "{}", out.stderr);
    // A built-in launcher is resolved (and recorded) even so.
    let _ = e.dk(&["session", "new", "project:proj", "--harness", "claude"]);
    let recs: Vec<toml::Value> = std::fs::read_dir(p.join(".docket/sessions"))
        .unwrap()
        .filter_map(|f| f.ok())
        .filter(|f| f.path().extension().is_some_and(|x| x == "toml"))
        .map(|f| toml::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap())
        .collect();
    assert!(
        recs.iter().any(|r| r["harness"].as_str() == Some("claude")
            && r["launcher"]["acp"][0].as_str() == Some("npx")),
        "{recs:?}"
    );
    // harness_ls still lists the user's and the built-in harnesses.
    let hl = e.dk(&["harness", "ls", "project:proj"]);
    hl.ok();
    assert!(
        hl.stdout.contains("fake") && hl.stdout.contains("claude"),
        "{}",
        hl.stdout
    );
}

#[test]
fn forks_and_dk_session_open_in_a_project() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    let src = Env::id(
        e.dk(&["session", "new", "project:proj", "--prompt", "one"])
            .ok(),
    );
    assert_eq!(e.dk(&["session", "wait", &src, "--timeout", "30"]).code, 0);
    let fork = Env::id(
        e.dk(&[
            "session",
            "new",
            "project:proj",
            "--fork",
            &src,
            "--prompt",
            "recall",
        ])
        .ok(),
    );
    e.until("the fork's recall", || {
        read(&e, &fork).contains("recall: one")
    });
    assert_eq!(e.record(&p, &fork)["forked_from"].as_str(), Some(&src[..]));
    let out = e.dk(&["session", "open", &src]);
    assert_eq!(out.code, 5, "the TUI's exit status: {}", out.stderr);
    assert_eq!(
        std::fs::read_to_string(e.root().join("tui-cwd"))
            .unwrap()
            .trim(),
        p.display().to_string()
    );
    let env = std::fs::read_to_string(e.root().join("tui-env")).unwrap();
    assert!(env.lines().any(|l| l == "DOCKET_KIND=project"), "{env}");
    assert_eq!(e.state_of(&p, &src), "handed_over");
}

#[test]
fn an_agent_in_a_project_session_creates_workspaces_there() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    // The dk under test, not one on PATH.
    let cmd = format!("sh '{}' ws new feat --repo api", common::dk_bin().display());
    let out = ask(&e, &id, &cmd);
    assert!(out.contains("exit 0"), "{out}");
    let w: toml::Value = toml::from_str(
        &std::fs::read_to_string(p.join("workspaces/feat/.docket/workspace.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(w["created_by"].as_str(), Some("me"));
    assert_eq!(w["state"].as_str(), Some("active"));
}

#[test]
fn events_handlers_and_exports_of_a_project_session() {
    let e = Env::serving();
    e.capture_events();
    let p = multi(&e, "proj");
    let marker = e.root().join("project-handler");
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"fake\"\n[[on]]\nevent = \"session.started\"\nrun = \"touch '{}'\"\n",
            marker.display()
        ),
    )
    .unwrap();
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    let ev = e.wait_event("session.started", |v| {
        v["event"] == "session.started" && v["session"]["id"] == id.as_str()
    });
    assert_eq!(
        ev["space"],
        serde_json::json!({"kind": "project", "name": "proj", "dir": p, "project": p, "created_by": null})
    );
    e.until("the project's handler", || marker.exists());
    // The export: docket.toml as JSON, no repos.
    let ex: Value = serde_json::from_str(&e.dk(&["session", "export", &id]).ok().stdout).unwrap();
    assert_eq!(ex["space"]["kind"], "project");
    assert_eq!(ex["space"]["dir"], serde_json::json!(p));
    assert_eq!(ex["space"]["record"]["harness"], "fake");
    assert_eq!(ex["space"]["record"]["on"][0]["event"], "session.started");
    assert!(ex.get("repos").is_none(), "{ex}");
    // Unreadable: handlers skipped with a note, the user's still run; the export's record is null.
    std::fs::remove_file(&marker).unwrap();
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(p.join("docket.toml"), format!("frobnicate = 1\n{t}")).unwrap();
    let id2 = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    e.wait_event("the user's handler", |v| {
        v["event"] == "session.started" && v["session"]["id"] == id2.as_str()
    });
    e.until("the note in serve.log", || {
        std::fs::read_to_string(e.root().join("state/serve.log"))
            .unwrap_or_default()
            .contains("session.started: skipped the handlers of")
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!marker.exists(), "the unreadable project's handler ran");
    let ex: Value = serde_json::from_str(&e.dk(&["session", "export", &id2]).ok().stdout).unwrap();
    assert_eq!(ex["space"]["record"], Value::Null);
}

/// `dk acp` without a target in a folder: the error at `initialize`, or the folder of the space whose session
/// `session/new` started.
fn acp_space_of(e: &Env, cwd: &Path, spaces: &[&Path]) -> Result<PathBuf, String> {
    acp_target_space(e, cwd, &[], spaces)
}

/// `dk acp` with these arguments: the error at `initialize`, or the folder of the space whose session `session/new`
/// started.
fn acp_target_space(
    e: &Env,
    cwd: &Path,
    args: &[&str],
    spaces: &[&Path],
) -> Result<PathBuf, String> {
    let mut c = common::AcpClient::start(e, cwd, args);
    let id = c.request(
        "initialize",
        serde_json::json!({"protocolVersion": 1, "clientCapabilities": {}}),
    );
    let r = c.response(id);
    if let Some(m) = r["error"]["message"].as_str() {
        return Err(m.to_string());
    }
    let r = c.call(
        "session/new",
        serde_json::json!({"cwd": "/", "mcpServers": []}),
    );
    let sid = r["result"]["sessionId"]
        .as_str()
        .or(r["sessionId"].as_str())
        .unwrap_or_else(|| panic!("{r}"))
        .to_string();
    let found = spaces
        .iter()
        .find(|s| s.join(format!(".docket/sessions/{sid}.toml")).exists())
        .map(|s| s.to_path_buf())
        .unwrap_or_else(|| panic!("session {sid} in none of {spaces:?}"));
    e.dk(&["session", "stop", &sid]).ok();
    Ok(found)
}

#[test]
fn the_space_around_the_current_directory() {
    let e = Env::serving();
    // In a project folder and below it.
    let p = e.project("proj", &["api"]);
    assert_eq!(acp_space_of(&e, &p, &[&p]).unwrap(), p);
    assert_eq!(
        acp_space_of(&e, &p.join("repositories/api"), &[&p]).unwrap(),
        p
    );
    // In a checkout holding a docket.toml inside a multi-repository workspace: the workspace.
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    std::fs::write(w.join("api/docket.toml"), "").unwrap();
    assert_eq!(acp_space_of(&e, &w.join("api"), &[&p, &w]).unwrap(), w);
    // A bot.toml inside a workspace: still the workspace.
    std::fs::write(w.join("api/bot.toml"), "name = \"inner\"\n").unwrap();
    assert_eq!(acp_space_of(&e, &w.join("api"), &[&p, &w]).unwrap(), w);
    // In a workspace of a single-repository project whose docket.toml is committed: the workspace.
    let c = single(&e, "app");
    git(&c, &["add", "docket.toml"]);
    git(&c, &["commit", "-q", "-m", "docket"]);
    git(&c, &["push", "-q", "origin", "HEAD:main"]);
    e.dk_in(&c, &["ws", "new", "x"]).ok();
    let x = e.root().join("app-workspaces/x");
    assert!(x.join("docket.toml").exists());
    assert_eq!(acp_space_of(&e, &x, &[&c, &x]).unwrap(), x);
    assert_eq!(acp_space_of(&e, &c, &[&c, &x]).unwrap(), c);
    // A folder with bot.toml and docket.toml: the bot.
    let b = e.bot("po");
    std::fs::write(b.join("docket.toml"), "").unwrap();
    assert_eq!(acp_space_of(&e, &b, &[&b]).unwrap(), b);
    // A docket.toml folder the inventory does not match is no space.
    let stray = e.root().join("stray");
    std::fs::create_dir_all(stray.join("sub")).unwrap();
    std::fs::write(stray.join("docket.toml"), "").unwrap();
    let err = acp_space_of(&e, &stray.join("sub"), &[]).unwrap_err();
    assert!(
        err.contains(&format!(
            "{} is not in the inventory; run dk init there",
            stray.display()
        )),
        "{err}"
    );
}

#[test]
fn a_running_session_outlives_its_project_becoming_unavailable() {
    let mut e = Env::serving();
    let p = multi(&e, "proj");
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    let crasher = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    std::fs::remove_file(p.join("docket.toml")).unwrap();
    // Listed, sent to, waited on, read.
    let ls = e.dk(&["session", "ls"]);
    ls.ok();
    assert!(
        ls.stdout.contains("project:proj") && ls.stdout.contains(&id[..4]),
        "{}",
        ls.stdout
    );
    assert!(ask(&e, &id[..4], "hello").contains("echo: hello"));
    // Naming the project now fails, for a listing and a new session alike.
    for args in [
        vec!["session", "ls", "project:proj"],
        vec!["session", "new", "project:proj"],
        vec!["session", "new", "project:proj", "--fork", &id],
    ] {
        let out = e.dk(&args);
        out.fails();
        assert!(
            out.stderr
                .contains("project proj is unavailable: no docket.toml"),
            "{args:?}: {}",
            out.stderr
        );
    }
    // A session that became interrupted is not resumed.
    let _ = e.dk(&["session", "send", &crasher, "crash"]);
    e.until("the crash", || e.state_of(&p, &crasher) == "interrupted");
    let out = e.dk(&["session", "send", &crasher, "again"]);
    out.fails();
    assert!(
        out.stderr
            .contains("project proj is unavailable: no docket.toml"),
        "{}",
        out.stderr
    );
    // Stopped.
    e.dk(&["session", "stop", &id]).ok();
    assert_eq!(e.state_of(&p, &id), "ended");
    // After dk serve restarts, not found.
    e.kill_serve();
    e.start_serve();
    let out = e.dk(&["session", "read", &crasher]);
    out.fails();
    assert!(out.stderr.contains("no session"), "{}", out.stderr);
}

#[test]
fn a_removed_project_folder_is_never_made_again() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    remove_in_use(&e, &p);
    // Sent to and waited on; with no log written, there is no text to read back.
    e.dk(&["session", "send", &id, "hello"]).ok();
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "30"]).code, 0);
    e.dk(&["session", "stop", &id]).ok();
    let ls = e.dk(&["session", "ls", "--all"]);
    assert!(ls.stdout.contains(&id[..4]), "{}", ls.stdout);
    assert!(!p.exists(), "the folder was made again");
    let log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    assert!(
        log.contains(&format!("{} no longer exists", p.display())),
        "{log}"
    );
}

#[test]
fn answers_reach_a_session_whose_project_is_unavailable_and_deleting_a_workspace_leaves_it() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    // Deleting a workspace of the project does not touch the project's sessions.
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    assert_eq!(e.state_of(&p, &id), "active");
    assert!(e.launcher_alive(&id));
    // Unavailable, it still takes an answer.
    std::fs::remove_file(p.join("docket.toml")).unwrap();
    e.dk(&["session", "send", &id, "permission"]).ok();
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "30"]).code, 2);
    e.dk(&["session", "answer", &id, "1"]).ok();
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "30"]).code, 0);
    assert!(
        read(&e, &id).contains("permission: allow"),
        "{}",
        read(&e, &id)
    );
    assert!(p.is_dir() && p.join(".docket/sessions").is_dir());
}

#[test]
fn a_held_session_is_still_found_when_its_project_folder_is_made_again() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    remove_in_use(&e, &p);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("docket.toml"), toml).unwrap();
    let ls = e.dk(&["session", "ls"]);
    ls.ok();
    assert!(ls.stdout.contains(&id[..4]), "{}", ls.stdout);
    e.dk(&["session", "send", &id[..4], "hi"]).ok();
    assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "30"]).code, 0);
    e.dk(&["session", "stop", &id]).ok();
    e.until("the launcher ends", || !e.launcher_alive(&id));
}

#[test]
fn a_session_start_keeps_an_info_exclude_that_is_not_utf8() {
    let e = Env::serving();
    let c = single(&e, "app");
    let exclude = c.join(".git/info/exclude");
    let mine: &[u8] = b"# mine\n/caf\xe9/\n*.log\n";
    std::fs::write(&exclude, mine).unwrap();
    let id = Env::id(e.dk(&["session", "new", "project:app"]).ok());
    let after = std::fs::read(&exclude).unwrap();
    assert!(
        after.starts_with(mine),
        "{:?}",
        String::from_utf8_lossy(&after)
    );
    assert!(
        after.ends_with(b"/.docket/\n"),
        "{:?}",
        String::from_utf8_lossy(&after)
    );
    // Started again: the line is not added twice.
    e.dk(&["session", "stop", &id]).ok();
    e.dk(&["session", "new", "project:app"]).ok();
    assert_eq!(std::fs::read(&exclude).unwrap(), after);
}

/// The rule for a missing folder holds for every kind of space: a bot's folder removed by hand is not made again
/// when its session's launcher exits.
#[test]
fn a_removed_bot_folder_is_never_made_again_either() {
    let e = Env::serving();
    let b = e.bot("po");
    let id = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    remove_in_use(&e, &b);
    let _ = e.dk(&["session", "send", &id, "crash"]);
    e.until("the session interrupted", || {
        e.dk(&["session", "ls", "--all"])
            .stdout
            .lines()
            .any(|l| l.contains(&id[..4]) && l.contains("interrupted"))
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!b.exists(), "the bot folder was made again");
}

fn serve_log(e: &Env) -> String {
    std::fs::read_to_string(e.root().join("state/serve.log")).unwrap_or_default()
}

#[test]
fn a_session_of_a_project_the_inventory_no_longer_matches_is_found_until_a_restart() {
    let mut e = Env::serving();
    let p = multi(&e, "proj");
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    let config = std::fs::read_to_string(e.config_path()).unwrap();
    e.write_config(&config.replace(&format!("\"{}\"", p.display()), ""));
    assert!(!e.dk(&["project", "ls"]).stdout.contains("proj"));
    let ls = e.dk(&["session", "ls"]);
    assert!(
        ls.stdout.contains("project:proj") && ls.stdout.contains(&id[..4]),
        "{}",
        ls.stdout
    );
    assert!(ask(&e, &id, "hello").contains("echo: hello"));
    let out = e.dk(&["session", "new", "project:proj"]);
    out.fails();
    assert!(
        out.stderr
            .contains("no project named proj in the inventory"),
        "{}",
        out.stderr
    );
    e.dk(&["session", "stop", &id]).ok();
    assert_eq!(e.state_of(&p, &id), "ended");
    e.kill_serve();
    e.start_serve();
    let out = e.dk(&["session", "read", &id]);
    out.fails();
    assert!(
        out.stderr.contains(&format!("no session {id}")),
        "{}",
        out.stderr
    );
}

#[test]
fn harness_ls_gives_the_default_in_a_readable_and_an_unreadable_project() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"mine\"\n[launchers]\nmine = [\"{}\"]\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    let default = |e: &Env| -> String {
        let out = e.dk(&["harness", "ls", "project:proj"]);
        out.ok();
        out.stdout
            .lines()
            .find(|l| l.starts_with('*'))
            .unwrap_or_else(|| panic!("{}", out.stdout))
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_string()
    };
    assert_eq!(default(&e), "mine");
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(p.join("docket.toml"), format!("frobnicate = 1\n{t}")).unwrap();
    assert_eq!(default(&e), "fake");
    // Without a space, from the project folder: the same.
    let out = e.dk_in(&p, &["harness", "ls"]);
    out.ok();
    assert!(
        out.stdout.lines().any(|l| l.starts_with("* fake")),
        "{}",
        out.stdout
    );
}

#[test]
fn availability_is_checked_again_holding_the_lock() {
    let mut e = Env::serving();
    let waiting = e.root().join("lock-waiting");
    e.kill_serve();
    e.start_serve_with(&[("DOCKET_TEST_LOCK_WAITING", waiting.to_str().unwrap())]);
    let p = multi(&e, "proj");
    std::fs::create_dir_all(p.join(".docket")).unwrap();
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(p.join(".docket/lock"))
        .unwrap();
    use std::os::unix::io::AsRawFd;
    assert_eq!(unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) }, 0);
    let start = e.spawn_dk_out(&e.root(), &["session", "new", "project:proj"]);
    // The start has passed the check before the lock (docket.toml was there) and now waits for the lock; only
    // then is docket.toml removed, so the refusal can only come from the check made holding the lock.
    e.until("the start waiting for the lock", || waiting.exists());
    std::fs::remove_file(p.join("docket.toml")).unwrap();
    drop(f);
    let out = start.wait_with_output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("project proj is unavailable: no docket.toml"),
        "{err}"
    );
    assert!(!p.join(".docket/sessions").exists(), "no record written");
}

#[test]
fn dk_acp_with_a_project_target_and_a_bot_outside_the_inventory() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    let elsewhere = e.root().join("home");
    assert_eq!(
        acp_target_space(&e, &elsewhere, &["project:proj"], &[&p]).unwrap(),
        p
    );
    assert_eq!(
        acp_target_space(
            &e,
            &elsewhere,
            &[&format!("project:{}", p.display())],
            &[&p]
        )
        .unwrap(),
        p
    );
    // A bot.toml folder the inventory does not match is still a space.
    let b = e.root().join("loose-bot");
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("bot.toml"), "name = \"loose\"\n").unwrap();
    assert_eq!(acp_space_of(&e, &b, &[&b]).unwrap(), b);
}

#[test]
fn a_project_sessions_own_notify_carries_the_project_space() {
    let e = Env::serving();
    e.capture_events();
    let p = multi(&e, "proj");
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    let cmd = format!("sh '{}' notify all done", common::dk_bin().display());
    assert!(ask(&e, &id, &cmd).contains("exit 0"));
    let ev = e.wait_event("notify", |v| v["event"] == "notify");
    assert_eq!(ev["data"]["text"], "all done");
    assert_eq!(ev["session"]["id"], id.as_str());
    assert_eq!(
        ev["space"],
        serde_json::json!({"kind": "project", "name": "proj", "dir": p, "project": p, "created_by": null})
    );
}

#[test]
fn the_launcher_comes_from_the_project_and_the_harness_defaults_to_claude() {
    let mut e = Env::new();
    e.write_config("bots = []\nprojects = []\n");
    e.start_serve_with(&[("PATH", "/usr/bin:/bin")]);
    let p = multi(&e, "proj");
    std::fs::write(
        p.join("docket.toml"),
        format!("[launchers]\nmine = [\"{}\"]\n", e.launcher().display()),
    )
    .unwrap();
    let id = Env::id(
        e.dk(&["session", "new", "project:proj", "--harness", "mine"])
            .ok(),
    );
    let r = e.record(&p, &id);
    assert_eq!(
        r["launcher"]["acp"][0].as_str(),
        Some(e.launcher().to_str().unwrap())
    );
    e.dk(&["session", "stop", &id]).ok();
    // Nothing sets a harness: claude, with its built-in launcher (which cannot run here).
    let _ = e.dk(&["session", "new", "project:proj"]);
    let claude = std::fs::read_dir(p.join(".docket/sessions"))
        .unwrap()
        .filter_map(|f| f.ok())
        .filter(|f| f.path().extension().is_some_and(|x| x == "toml"))
        .map(|f| {
            toml::from_str::<toml::Value>(&std::fs::read_to_string(f.path()).unwrap()).unwrap()
        })
        .any(|r| r["harness"].as_str() == Some("claude"));
    assert!(claude);
}

#[test]
fn a_removed_folder_refuses_open_and_is_noted_once() {
    let e = Env::serving();
    let p = multi(&e, "proj");
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    remove_in_use(&e, &p);
    let out = e.dk(&["session", "open", &id]);
    out.fails();
    assert!(
        out.stderr.contains(&format!(
            "project proj is unavailable: {} does not exist",
            p.display()
        )),
        "{}",
        out.stderr
    );
    for t in ["one", "two"] {
        e.dk(&["session", "send", &id, t]).ok();
        assert_eq!(e.dk(&["session", "wait", &id, "--timeout", "30"]).code, 0);
    }
    e.dk(&["session", "stop", &id]).ok();
    let note = format!("{} no longer exists", p.display());
    assert_eq!(serve_log(&e).matches(&note).count(), 1, "{}", serve_log(&e));
    assert!(!p.exists());
}

#[test]
fn handler_notes_and_the_export_when_docket_toml_is_missing_or_unreadable() {
    let e = Env::serving();
    e.capture_events();
    let p = multi(&e, "proj");
    // Missing: handlers skipped without a note, and the export's record is null.
    let id = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    std::fs::remove_file(p.join("docket.toml")).unwrap();
    assert!(ask(&e, &id, "hello").contains("echo: hello"));
    e.wait_event("the turn's end", |v| {
        v["event"] == "session.done" && v["session"]["id"] == id.as_str()
    });
    assert!(
        !serve_log(&e).contains("skipped the handlers"),
        "{}",
        serve_log(&e)
    );
    let ex: Value = serde_json::from_str(&e.dk(&["session", "export", &id]).ok().stdout).unwrap();
    assert_eq!(ex["space"]["record"], Value::Null);
    e.dk(&["session", "stop", &id]).ok();
    // Unreadable: one line per event of the project's sessions.
    std::fs::write(p.join("docket.toml"), "frobnicate = 1\n").unwrap();
    let id2 = Env::id(e.dk(&["session", "new", "project:proj"]).ok());
    assert!(ask(&e, &id2, "hello").contains("echo: hello"));
    e.dk(&["session", "stop", &id2]).ok();
    e.wait_event("the end", |v| {
        v["event"] == "session.ended" && v["session"]["id"] == id2.as_str()
    });
    let events: Vec<String> = e
        .events()
        .into_iter()
        .filter(|v| v["session"]["id"] == id2.as_str())
        .map(|v| v["event"].as_str().unwrap().to_string())
        .collect();
    let log = serve_log(&e);
    let notes: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("skipped the handlers"))
        .collect();
    assert_eq!(notes.len(), events.len(), "{events:?}\n{log}");
    for ev in &events {
        assert!(
            notes.iter().any(|l| l.contains(&format!("{ev}: skipped"))),
            "{ev}: {log}"
        );
    }
}

#[test]
fn a_workspace_folder_without_its_record_is_no_space() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let left = p.join("workspaces/left");
    std::fs::create_dir_all(left.join(".docket")).unwrap();
    std::fs::create_dir_all(left.join("sub")).unwrap();
    for cwd in [left.clone(), left.join("sub")] {
        let err = acp_space_of(&e, &cwd, &[]).unwrap_err();
        assert!(
            err.contains(&format!("{} is not a workspace", left.display())),
            "{err}"
        );
        let out = e.dk_in(&cwd, &["session", "new", "left"]);
        out.fails();
    }
    assert!(
        !p.join(".docket/sessions").exists(),
        "a session started in the project"
    );
    assert!(!left.join(".docket/sessions").exists());
}

/// A bot or a project folder directly inside a workspace folder is that bot or project, not a workspace without its
/// record.
#[test]
fn a_bot_or_project_in_a_workspace_folder_is_a_space() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let folder = p.join("workspaces");
    let b = folder.join("helper");
    e.dk(&["bot", "new", "helper", "--in", folder.to_str().unwrap()])
        .ok();
    std::fs::create_dir_all(b.join(".docket")).unwrap();
    assert_eq!(acp_space_of(&e, &b, &[&b]).unwrap(), b);
    let q = folder.join("inner");
    std::fs::create_dir_all(q.join(".docket")).unwrap();
    e.dk_in(&q, &["init"]).ok();
    assert_eq!(acp_space_of(&e, &q, &[&q]).unwrap(), q);
}

/// An `info/exclude` that cannot be read is left as it is, and that is noted; the session still starts.
#[test]
fn an_unreadable_info_exclude_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::serving();
    let c = single(&e, "app");
    let exclude = c.join(".git/info/exclude");
    std::fs::write(&exclude, "# mine\n*.log\n").unwrap();
    std::fs::set_permissions(&exclude, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&exclude).is_ok() {
        // Running as root: nothing is unreadable.
        return;
    }
    let id = Env::id(e.dk(&["session", "new", "project:app"]).ok());
    assert_eq!(e.state_of(&c, &id), "active");
    std::fs::set_permissions(&exclude, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&exclude).unwrap(),
        "# mine\n*.log\n"
    );
    let log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    assert!(
        log.contains(&format!("did not add /.docket/ to {}", exclude.display())),
        "{log}"
    );
}
