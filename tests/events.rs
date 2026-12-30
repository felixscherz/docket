//! Slice 3: events and handlers, `dk notify`, deleting workspaces with hooks, removing bots.

mod common;
use common::Env;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn workspace(e: &Env) -> (PathBuf, PathBuf) {
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    (p, w)
}

fn names(e: &Env, id: &str) -> Vec<String> {
    e.events()
        .iter()
        .filter(|v| v["session"]["id"] == id)
        .map(|v| v["event"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn session_events_have_the_documented_shape() {
    let e = Env::serving();
    e.capture_events();
    e.append_config(&format!(
        "\n[[on]]\nevent = \"session.started\"\nrun = \"{{ echo $DOCKET_EVENT; env | grep '^DOCKET_' | sort; pwd; }} > '{}/handler-env'\"\n",
        e.root().display()
    ));
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "permission"]));
    let waiting = e.wait_event("session.waiting", |v| v["event"] == "session.waiting");
    assert_eq!(waiting["space"]["kind"], "workspace");
    assert_eq!(waiting["space"]["name"], "w");
    assert_eq!(waiting["space"]["dir"], w.display().to_string());
    assert_eq!(waiting["space"]["project"], p.display().to_string());
    assert_eq!(waiting["space"]["created_by"], common::me());
    assert_eq!(waiting["session"]["id"], id.as_str());
    assert_eq!(waiting["session"]["harness"], "fake");
    assert_eq!(waiting["session"]["started_by"], common::me());
    assert_eq!(waiting["session"]["state"], "active");
    assert!(waiting["time"].is_string());
    assert!(
        waiting["data"].to_string().contains("Run rm -rf build"),
        "{waiting}"
    );
    e.dk(&["session", "answer", &id, "1"]).ok();
    e.wait_event("session.done", |v| {
        v["event"] == "session.done" && v["session"]["id"] == id.as_str()
    });
    e.dk(&["send", &id, "crash"]).ok();
    e.wait_event("session.interrupted", |v| {
        v["event"] == "session.interrupted"
    });
    e.dk(&["session", "stop", &id]).ok();
    e.wait_event("session.ended", |v| v["event"] == "session.ended");
    let n = names(&e, &id);
    for want in [
        "session.started",
        "session.working",
        "session.waiting",
        "session.done",
        "session.interrupted",
        "session.ended",
    ] {
        assert!(n.iter().any(|x| x == want), "{want} missing from {n:?}");
    }
    // The handler: DOCKET_EVENT, no identity variable, the space's folder.
    let env = std::fs::read_to_string(e.root().join("handler-env")).unwrap();
    let lines: Vec<&str> = env.lines().collect();
    assert_eq!(lines[0], "session.started");
    let ids: Vec<&&str> = lines
        .iter()
        .filter(|l| {
            l.starts_with("DOCKET_")
                && !l.starts_with("DOCKET_EVENT")
                && !l.starts_with("DOCKET_SOCKET=")
                && !l.starts_with("DOCKET_TIMEOUT_SCALE")
        })
        .collect();
    // What it does with `dk` is for nobody in particular.
    assert_eq!(ids, [&"DOCKET_FOR="]);
    assert_eq!(*lines.last().unwrap(), w.display().to_string());
}

#[test]
fn workspace_and_bot_events() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    e.dk_env(
        &p,
        &[("DOCKET_BOT_ID", "po")],
        &["ws", "new", "w", "--repo", "api"],
    )
    .ok();
    let c = e.wait_event("workspace.created", |v| v["event"] == "workspace.created");
    assert_eq!(c["data"]["by"], "bot:po");
    assert_eq!(c["space"]["created_by"], "bot:po");
    assert!(c["session"].is_null());
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    let d = e.wait_event("workspace.deleted", |v| v["event"] == "workspace.deleted");
    assert_eq!(d["data"]["by"], common::me());
    assert_eq!(d["space"]["created_by"], "bot:po");
    let url = common::git(
        &p.join("repositories/api"),
        &["remote", "get-url", "origin"],
    );
    common::git(
        &e.root().join("src-api"),
        &[
            "push",
            "-q",
            url.trim_start_matches("file://"),
            "HEAD:refs/heads/bad",
        ],
    );
    e.dk_in(&p, &["ws", "new", "bad", "--repo", "api"]).fails();
    let er = e.wait_event("workspace.error", |v| v["event"] == "workspace.error");
    assert!(er["data"]["reason"]
        .as_str()
        .unwrap()
        .contains("branch bad exists"));
    let bot = e.bot("po");
    let a = e.wait_event("bot.added", |v| v["event"] == "bot.added");
    assert_eq!(a["space"]["kind"], "bot");
    assert!(a["space"]["created_by"].is_null() && a["space"]["project"].is_null());
    e.dk(&["bot", "rm", "po"]).ok();
    e.wait_event("bot.removed", |v| v["event"] == "bot.removed");
    assert!(bot.exists());
}

#[test]
fn handlers_filter_by_started_by_and_come_from_project_and_bot() {
    let e = Env::serving();
    let root = e.root().display().to_string();
    let me = common::me();
    e.append_config(&format!(
        "\n[[on]]\nevent = \"session.*\"\nstarted_by = [\"{me}\", \"user:other\"]\nrun = \"echo $DOCKET_EVENT >> '{root}/mine'\"\n\
         [[on]]\nevent = \"workspace.created\"\nstarted_by = [\"{me}\", \"user:other\"]\nrun = \"echo x >> '{root}/never'\"\n"
    ));
    let (p, _) = workspace(&e);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("{t}\n[[on]]\nevent = \"session.started\"\nrun = \"echo $DOCKET_EVENT >> '{root}/project'\"\n"),
    )
    .unwrap();
    let bot = e.bot("po");
    std::fs::write(
        bot.join("bot.toml"),
        format!("name = \"po\"\n[[on]]\nevent = \"session.started\"\nrun = \"cat >> '{root}/bot'; echo >> '{root}/bot'\"\n\
                 [[on]]\nevent = \"workspace.created\"\nrun = \"echo created >> '{root}/bot-ws'\"\n"),
    )
    .unwrap();
    // Mine: the started_by handler and the project handler; not the bot's.
    let mine = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    e.until("my handler", || {
        std::fs::read_to_string(e.root().join("mine")).is_ok_and(|s| s.contains("session.started"))
    });
    e.until("the project handler", || e.root().join("project").exists());
    // The bot's session in the workspace: the bot's handler sees it; mine does not.
    let theirs = Env::id(&e.dk_env(&p, &[("DOCKET_BOT_ID", "po")], &["session", "new", "w"]));
    e.until("the bot handler", || {
        std::fs::read_to_string(e.root().join("bot")).is_ok_and(|s| s.contains(&theirs))
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    let bot_seen = std::fs::read_to_string(e.root().join("bot")).unwrap();
    assert!(!bot_seen.contains(&mine), "bot handler saw my session");
    assert_eq!(
        std::fs::read_to_string(e.root().join("mine"))
            .unwrap()
            .matches("session.started")
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(e.root().join("project"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    // A workspace the bot created reaches its handlers; a started_by handler never sees workspace events.
    e.dk_env(
        &p,
        &[("DOCKET_BOT_ID", "po")],
        &["ws", "new", "w2", "--repo", "api"],
    )
    .ok();
    e.until("the bot's workspace handler", || {
        e.root().join("bot-ws").exists()
    });
    e.dk_in(&p, &["ws", "new", "w3", "--repo", "api"]).ok();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(
        std::fs::read_to_string(e.root().join("bot-ws"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert!(!e.root().join("never").exists());
}

#[test]
fn notify_and_handler_failures_and_timeouts() {
    let e = Env::serving_with_short_timeouts();
    e.capture_events();
    e.append_config(
        "\n[[on]]\nevent = \"notify\"\nrun = \"exit 3\"\n[[on]]\nevent = \"notify\"\nrun = \"sleep 5\"\n",
    );
    e.append_config(&format!(
        "[[on]]\nevent = \"notify\"\nrun = \"pwd > '{}/notify-cwd'\"\n",
        e.root().display()
    ));
    let t = std::time::Instant::now();
    e.dk(&["notify", "hello", "there"]).ok();
    assert!(t.elapsed().as_secs() < 3, "dk notify waited for handlers");
    let ev = e.wait_event("notify", |v| v["event"] == "notify");
    assert_eq!(ev["data"]["text"], "hello there");
    assert_eq!(ev["data"]["from"], common::me());
    assert!(ev["space"].is_null() && ev["session"].is_null());
    e.until("the cwd", || e.root().join("notify-cwd").exists());
    assert_eq!(
        std::fs::read_to_string(e.root().join("notify-cwd"))
            .unwrap()
            .trim(),
        e.root().join("home").display().to_string()
    );
    // From inside a session: its space and session.
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    e.dk_env(
        &w,
        &[
            ("DOCKET_DIR", w.to_str().unwrap()),
            ("DOCKET_SESSION", &id),
            ("DOCKET_STARTED_BY", "bot:po"),
        ],
        &["notify", "from", "agent"],
    )
    .ok();
    let ev = e.wait_event("notify from a session", |v| {
        v["event"] == "notify" && v["data"]["text"] == "from agent"
    });
    assert_eq!(ev["space"]["name"], "w");
    assert_eq!(ev["session"]["id"], id.as_str());
    assert_eq!(ev["data"]["from"], "bot:po");
    // Failures and timeouts (10 s scaled to 0.5 s) go to serve.log.
    let log = e.root().join("state/serve.log");
    e.until("the failure in serve.log", || {
        std::fs::read_to_string(&log).is_ok_and(|s| s.contains("exit 3"))
    });
    e.until("the timeout in serve.log", || {
        std::fs::read_to_string(&log)
            .is_ok_and(|s| s.contains("sleep 5") && s.contains("killed after 10 seconds"))
    });
}

#[test]
#[cfg(target_os = "macos")]
fn default_handlers_are_written_with_a_new_config() {
    let e = Env::serving_installed();
    std::fs::remove_file(e.config_path()).unwrap();
    let p = e.root().join("proj");
    std::fs::create_dir_all(&p).unwrap();
    e.dk_in(&p, &["init"]).ok();
    let cfg: toml::Value =
        toml::from_str(&std::fs::read_to_string(e.config_path()).unwrap()).unwrap();
    let on = cfg["on"].as_array().unwrap();
    let pairs: Vec<(String, bool)> = on
        .iter()
        .map(|h| {
            (
                h["event"].as_str().unwrap().to_string(),
                h.get("started_by").and_then(|b| b.as_str()) == Some(common::me().as_str()),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        [
            ("session.waiting".to_string(), true),
            ("session.done".to_string(), true),
            ("notify".to_string(), false)
        ]
    );
    assert!(on.iter().all(|h| h["run"].as_str() == Some("dk __notify")));
    // Removing the file again for the rest of the test run: nothing emits events here.
    std::fs::remove_file(e.config_path()).unwrap();
}

/// Hooks that record their order, environment and stdin, and copy the exports.
fn hooks(e: &Env, p: &Path) {
    let root = e.root().display().to_string();
    e.append_config(&format!(
        "\n[[before_delete]]\nrun = \"echo user >> '{root}/hook-order'; env | grep '^DOCKET_' | sort > '{root}/hook-env'; pwd >> '{root}/hook-env'; cat > '{root}/hook-stdin'; mkdir -p '{root}/archive'; cp -R .docket/sessions '{root}/archive/'\"\n"
    ));
    std::fs::write(
        p.join("docket.toml"),
        format!("[[before_delete]]\nrun = \"echo project >> '{root}/hook-order'\"\n"),
    )
    .unwrap();
}

#[test]
fn deleting_stops_exports_runs_hooks_and_tells_bots() {
    let e = Env::serving();
    e.capture_events();
    let (p, w) = workspace(&e);
    hooks(&e, &p);
    let bot = e.bot("po");
    let busy = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "sleep 30"]));
    let bots = Env::id(&e.dk_env(
        &p,
        &[("DOCKET_STARTED_BY", "bot:po")],
        &["session", "new", "w", "--prompt", "hi"],
    ));
    e.until("the bot's turn", || {
        e.dk(&["session", "read", &bots])
            .stdout
            .contains("echo: hi")
    });
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(!w.exists());
    // Hooks: user first, with the space's variables, in the folder, the record on stdin.
    assert_eq!(
        std::fs::read_to_string(e.root().join("hook-order")).unwrap(),
        "user\nproject\n"
    );
    let env = std::fs::read_to_string(e.root().join("hook-env")).unwrap();
    assert!(
        env.contains("DOCKET_NAME=w")
            && env.contains("DOCKET_PORT_OFFSET=100")
            && env.contains("DOCKET_KIND=workspace"),
        "{env}"
    );
    for not in [
        "DOCKET_SESSION",
        "DOCKET_HARNESS",
        "DOCKET_STARTED_BY",
        "DOCKET_BOT_ID",
    ] {
        assert!(!env.contains(not), "{env}");
    }
    assert!(env.trim_end().ends_with(&w.display().to_string()), "{env}");
    let stdin: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(e.root().join("hook-stdin")).unwrap())
            .unwrap();
    assert_eq!(stdin["kind"], "workspace");
    assert_eq!(stdin["name"], "w");
    // Exports, written before the hooks, with both sessions ended.
    for id in [&busy, &bots] {
        let ex: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(e.root().join(format!("archive/sessions/{id}/export.json")))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(ex["session"]["state"], "ended");
        assert!(!ex["conversation"].as_array().unwrap().is_empty());
    }
    // The bot that started a session hears about it in its main session.
    e.until("the bot's main session", || {
        bot.join(".docket/main").exists()
    });
    let main = std::fs::read_to_string(bot.join(".docket/main"))
        .unwrap()
        .trim()
        .to_string();
    e.until("the message", || {
        e.log(&bot, &main).iter().any(|l| {
            l["message"]["params"]["prompt"][0]["text"] == format!("[docket: message from docket. It cannot receive replies.]\nworkspace w of proj was deleted by {}", common::me())
        })
    });
    e.wait_event("workspace.deleted", |v| v["event"] == "workspace.deleted");
}

#[test]
fn the_caller_bot_is_not_told_and_unavailable_bots_are_skipped() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let bot = e.bot("po");
    let _s = Env::id(&e.dk_env(
        &p,
        &[("DOCKET_STARTED_BY", "bot:po")],
        &["session", "new", "w"],
    ));
    let _g = Env::id(&e.dk_env(
        &p,
        &[("DOCKET_STARTED_BY", "bot:ghost")],
        &["session", "new", "w"],
    ));
    e.dk_env(&p, &[("DOCKET_BOT_ID", "po")], &["ws", "rm", "w"])
        .ok();
    assert!(!w.exists());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        !bot.join(".docket/main").exists(),
        "the caller bot was told"
    );
    let log = std::fs::read_to_string(e.root().join("state/serve.log")).unwrap();
    assert!(log.contains("not told bot ghost"), "{log}");
}

#[test]
fn a_failing_export_or_hook_stops_and_force_continues() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    // The export cannot be written: its path is a non-empty folder.
    std::fs::create_dir_all(w.join(format!(".docket/sessions/{id}/export.json/x"))).unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.fails();
    assert!(
        out.stderr.contains("export of") && out.stderr.contains("--force"),
        "{}",
        out.stderr
    );
    assert!(w.join("api/README.md").exists());
    assert!(std::fs::read_to_string(w.join(".docket/workspace.toml"))
        .unwrap()
        .contains("state = \"deleting\""));
    // No sessions start in a workspace being deleted.
    e.dk_in(&p, &["session", "new", "w"]).fails();
    std::fs::remove_dir_all(w.join(format!(".docket/sessions/{id}/export.json"))).unwrap();
    // A failing hook stops too.
    std::fs::write(
        p.join("docket.toml"),
        "[[before_delete]]\nrun = \"echo nope >&2; exit 2\"\n",
    )
    .unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.fails();
    assert!(
        out.stderr.contains("nope") || out.stderr.contains("exit"),
        "{}",
        out.stderr
    );
    assert!(w.exists());
    let out = e.dk_in(&p, &["ws", "rm", "w", "--force"]);
    out.ok();
    assert!(out.stdout.contains("skipped"), "{}", out.stdout);
    assert!(!w.exists());
}

#[test]
fn a_failing_removal_is_finished_by_a_rerun() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let root = e.root().display().to_string();
    std::fs::write(
        p.join("docket.toml"),
        format!("[[before_delete]]\nrun = \"echo ran >> '{root}/hook-runs'\"\n"),
    )
    .unwrap();
    // A folder that cannot be emptied.
    let stuck = w.join("api/stuck");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("f"), "x").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
    out.fails();
    assert!(
        out.stderr.contains("stays in deleting") && out.stderr.contains("run dk ws rm again"),
        "{}",
        out.stderr
    );
    assert!(w.exists());
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    assert!(!w.exists());
    assert_eq!(
        std::fs::read_to_string(e.root().join("hook-runs")).unwrap(),
        "ran\n",
        "hooks ran again"
    );
}

#[test]
fn deleting_from_a_session_inside_returns_at_once() {
    let e = Env::serving();
    let (p, w) = workspace(&e);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let out = e.dk_env(
        &w,
        &[("DOCKET_SESSION", &id), ("DOCKET_DIR", w.to_str().unwrap())],
        &["ws", "rm", "w", "--project", "proj"],
    );
    out.ok();
    assert!(
        out.stdout.contains("dk serve finishes it"),
        "{}",
        out.stdout
    );
    e.until("the folder to go", || !w.exists());
    // The log line is written just after the folder goes.
    e.until("the log line", || {
        std::fs::read_to_string(e.root().join("state/serve.log"))
            .unwrap_or_default()
            .contains("deleted workspace w")
    });
}

#[test]
fn removing_bots() {
    let e = Env::serving();
    let root = e.root().display().to_string();
    e.append_config(&format!(
        "\n[[before_delete]]\nrun = \"echo user >> '{root}/bot-hooks'\"\n"
    ));
    let bot = e.bot("po");
    std::fs::write(
        bot.join("bot.toml"),
        format!("name = \"po\"\n[[before_delete]]\nrun = \"echo bot >> '{root}/bot-hooks'\"\n"),
    )
    .unwrap();
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    e.dk(&["bot", "rm", "po"]).ok();
    assert_eq!(e.state_of(&bot, &id), "ended");
    assert!(bot
        .join(format!(".docket/sessions/{id}/export.json"))
        .exists());
    assert_eq!(
        std::fs::read_to_string(e.root().join("bot-hooks")).unwrap(),
        "user\nbot\n"
    );
    assert!(!std::fs::read_to_string(e.config_path())
        .unwrap()
        .contains(&bot.display().to_string()));
    assert!(bot.exists());
    // Matched only by a glob: refused without --delete, before anything is stopped.
    let globbed = e.root().join("many/gb");
    std::fs::create_dir_all(&globbed).unwrap();
    std::fs::write(globbed.join("bot.toml"), "name = \"gb\"\n").unwrap();
    e.append_config("");
    let cfg = std::fs::read_to_string(e.config_path()).unwrap();
    e.write_config(&cfg.replacen("bots = [", &format!("bots = [\"{}/many/*\", ", root), 1));
    let gid = Env::id(e.dk(&["bot", "start", "gb"]).ok());
    let out = e.dk(&["bot", "rm", "gb"]);
    out.fails();
    assert!(out.stderr.contains("glob"), "{}", out.stderr);
    assert_eq!(e.state_of(&globbed, &gid), "active");
    e.dk(&["bot", "rm", "gb", "--delete"]).ok();
    assert!(!globbed.exists());
}
