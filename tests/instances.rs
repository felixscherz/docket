//! Which docket a `dk` talks to (docs/specs/instances.md).

mod common;
use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

fn sock(e: &Env) -> String {
    e.root().join("state/dk.sock").display().to_string()
}

/// The environment a script wrote with `env`.
fn read_env(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The socket, no folder variables, and docket's `dk` first on `PATH`.
fn check_child_env(e: &Env, what: &str, env: &[String]) {
    let get = |k: &str| {
        env.iter()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    assert_eq!(get("DOCKET_SOCKET"), Some(sock(e)), "{what}");
    assert_eq!(get("DOCKET_STATE_DIR"), None, "{what}");
    assert_eq!(get("DOCKET_CONFIG_DIR"), None, "{what}");
    let bin = e.root().join("state/bin").display().to_string();
    let path = get("PATH").unwrap();
    assert!(path.starts_with(&format!("{bin}:")), "{what}: {path}");
}

/// One request straight to the socket, as an older `dk` sends it.
fn raw(e: &Env, req: Value) -> Value {
    let mut s = std::os::unix::net::UnixStream::connect(sock(e)).unwrap();
    s.write_all(format!("{req}\n").as_bytes()).unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn everything_the_daemon_starts_gets_its_socket_and_its_dk() {
    use std::os::unix::fs::PermissionsExt;
    let mut e = Env::new_installed();
    let root = e.root();
    let dump = |name: &str| {
        format!(
            "env > '{}/{name}.tmp'; mv '{0}/{name}.tmp' '{0}/{name}'",
            root.display()
        )
    };
    let script = |name: &str| {
        let p = root.join(format!("bin/{name}"));
        std::fs::write(&p, format!("#!/bin/sh\n{}\n", dump(name))).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let (shell, tui) = (script("terminal"), script("tui"));
    e.write_config(&format!(
        "bots = []\nprojects = []\nharness = \"fake\"\n[launchers]\n\
         fake = {{ acp = [\"{}\"], tui = [\"{}\"] }}\n\
         [[on]]\nevent = \"session.started\"\nrun = \"{}\"\n[[before_delete]]\nrun = \"{}\"\n",
        e.launcher().display(),
        tui.display(),
        dump("handler"),
        dump("hook"),
    ));
    e.start_serve_with(&[("SHELL", shell.to_str().unwrap())]);
    let p = e.project("proj", &["api"]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    let setup = toml::Value::String(dump("setup"));
    std::fs::write(p.join("docket.toml"), format!("setup = {setup}\n{toml}")).unwrap();
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let id = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    e.dk(&["send", &id, &format!("sh {}", dump("launcher"))])
        .ok();
    e.dk(&["session", "wait", &id]);
    e.dk_in(&p, &["term", "new", "w"]).ok();
    // The TUI runs in the client, whose own folder variables do not reach it.
    e.dk(&["session", "open", &id]).ok();
    e.until("the terminal and the handler", || {
        root.join("terminal").exists() && root.join("handler").exists()
    });
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    for what in ["setup", "launcher", "terminal", "tui", "handler", "hook"] {
        check_child_env(&e, what, &read_env(&root.join(what)));
    }
}

#[test]
fn the_daemon_records_itself_and_cannot_run_without_it() {
    let mut e = Env::serving_installed();
    let file = e.root().join("state/instance.toml");
    let recorded = || -> toml::Value { std::fs::read_to_string(&file).unwrap().parse().unwrap() };
    let dk = e.bin.canonicalize().unwrap();
    assert_eq!(recorded()["binary"].as_str(), dk.to_str());
    assert_eq!(
        recorded()["config"].as_str(),
        e.root().join("config").to_str()
    );
    e.dk(&["serve", "stop"]).ok();
    e.kill_serve();
    recorded();
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let out = e.dk(&["serve"]);
    out.fails();
    assert!(out.stderr.contains("instance.toml"), "{}", out.stderr);
    assert!(!e.root().join("state/dk.sock").exists());
}

#[test]
fn a_client_uses_the_socket_it_is_given() {
    let (a, b) = (Env::serving_installed(), Env::serving_installed());
    a.bot("only-a");
    // b's folders, but a's socket.
    let out = b.dk_env(&b.root(), &[("DOCKET_SOCKET", &sock(&a))], &["bot", "ls"]);
    assert!(out.ok().stdout.contains("only-a"), "{}", out.stdout);
    assert!(!b.dk(&["bot", "ls"]).ok().stdout.contains("only-a"));
    // An empty variable is none.
    assert!(!b
        .dk_env(&b.root(), &[("DOCKET_SOCKET", "")], &["bot", "ls"])
        .ok()
        .stdout
        .contains("only-a"));
}

#[test]
fn status_says_which_docket_it_is() {
    let mut e = Env::new_installed();
    let status = |e: &Env, env: &[(&str, &str)]| {
        let out = e.dk_env(&e.root(), env, &["serve", "status", "--json"]);
        (out.code, out.json())
    };
    // Nothing answers: what is known, and exit 1.
    let (code, v) = status(&e, &[]);
    assert_eq!((code, &v["running"]), (1, &json!(false)));
    assert_eq!(v["socket"], sock(&e));
    assert_eq!(v["chosen_by"], "DOCKET_STATE_DIR");
    let out = e.dk(&["serve", "status"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.contains("not running"), "{}", out.stdout);
    let (_, v) = status(&e, &[("DOCKET_STATE_DIR", "")]);
    assert_eq!(v["chosen_by"], "default");
    let home = e.root().join("home/.local/state/docket/dk.sock");
    assert_eq!(v["socket"], home.display().to_string());

    e.start_serve();
    let pid = e.serve.as_ref().unwrap().id();
    let (code, v) = status(
        &e,
        &[("DOCKET_SOCKET", &sock(&e)), ("DOCKET_STATE_DIR", "")],
    );
    assert_eq!((code, &v["running"]), (0, &json!(true)));
    assert_eq!(v["chosen_by"], "DOCKET_SOCKET");
    assert_eq!(v["instance"], "installed");
    assert_eq!(v["pid"], pid);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["build"], docket::BUILD);
    let dk = e.bin.canonicalize().unwrap();
    assert_eq!(v["binary"], dk.display().to_string());
    assert_eq!(v["config"], e.root().join("config").display().to_string());
    let text = e.dk(&["serve", "status"]).ok().stdout.clone();
    for part in [
        &sock(&e),
        &format!("process {pid}"),
        &dk.display().to_string(),
    ] {
        assert!(text.contains(part.as_str()), "{part} in {text}");
    }
}

#[test]
fn a_command_without_a_daemon_names_the_socket_it_tried() {
    let e = Env::new_installed();
    let out = e.dk(&["ws", "ls"]);
    out.fails();
    let want = format!("start it with dk serve (tried {})", sock(&e));
    assert!(out.stderr.contains(&want), "{}", out.stderr);
}

#[test]
fn a_daemon_is_not_ended_from_inside_it() {
    let mut e = Env::serving_installed();
    let s = sock(&e);
    for action in ["stop", "restart"] {
        for (session, what) in [("abc", "session"), ("", "terminal")] {
            let env = [("DOCKET_SOCKET", s.as_str()), ("DOCKET_SESSION", session)];
            let out = e.dk_env(&e.root(), &env, &["serve", action]);
            out.fails();
            let want =
                format!("dk serve {action} would end the {what} it runs in; run it outside docket");
            assert!(out.stderr.contains(&want), "{}", out.stderr);
        }
    }
    // A dk that does not check is refused by the daemon, for a session of its own.
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let id = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    let stop = |session: &str| json!({"op": "stop", "ctx": {"cwd": "/", "caller": common::me(), "session": session}});
    let r = raw(&e, stop(&id));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("run it outside docket"),
        "{r}"
    );
    e.dk(&["ws", "ls"]).ok();
    // A session it does not know is another docket's.
    assert_eq!(raw(&e, stop("ffffffffffff"))["ok"], true);
    e.until("dk serve to stop", || e.dk(&["ws", "ls"]).code != 0);
    e.kill_serve();
}

#[test]
fn a_daemon_starts_in_a_session_of_another_docket_only() {
    let a = Env::serving_installed();
    let mut b = Env::new_installed();
    let own = sock(&b);
    let refused = b.dk_env(
        &b.root(),
        &[("DOCKET_SOCKET", &own), ("DOCKET_SESSION", "abc")],
        &["serve"],
    );
    refused.fails();
    assert!(
        refused.stderr.contains("DOCKET_SESSION"),
        "{}",
        refused.stderr
    );
    b.start_serve_with(&[
        ("DOCKET_SOCKET", &sock(&a)),
        ("DOCKET_SESSION", "abc"),
        ("DOCKET_BOT_ID", "po"),
    ]);
    // It listens on its own folders, not at the address it was given.
    let v = b.dk(&["serve", "status", "--json"]).ok().json();
    assert_eq!(v["pid"], b.serve.as_ref().unwrap().id());
    assert_eq!(v["socket"], own);
    a.dk(&["ws", "ls"]).ok();
}

#[test]
fn a_restart_keeps_the_instances_configuration() {
    let mut e = Env::new_installed();
    let other = e.root().join("other-config");
    std::fs::create_dir(&other).unwrap();
    std::fs::rename(e.config_path(), other.join("config.toml")).unwrap();
    let other = other.display().to_string();
    e.start_serve_with(&[("DOCKET_CONFIG_DIR", &other)]);
    let mut old = e.serve.take().unwrap();
    e.dk(&["serve", "restart"]).ok();
    old.wait().unwrap();
    let v = e.dk(&["serve", "status", "--json"]).ok().json();
    e.dk(&["serve", "stop"]).ok();
    assert_eq!(v["config"], other);
    assert_ne!(v["pid"], old.id());
}

#[test]
fn debug_paths_in_a_session_shows_that_dockets_configuration() {
    let e = Env::serving_installed();
    let elsewhere: PathBuf = e.root().join("elsewhere");
    let env = [
        ("DOCKET_SOCKET", sock(&e)),
        ("DOCKET_CONFIG_DIR", elsewhere.display().to_string()),
    ];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let out = e.dk_env(&e.root(), &env, &["debug", "paths"]);
    let want = format!("config  {}\n", e.config_path().display());
    assert_eq!(out.ok().stdout, want);
}

/// docs/specs/app.md: `dk serve` says its build in the answer to `ping`, beside `data`, which stays "pong" for clients
/// that read only it; `dk --version` says the same build.
#[test]
fn ping_says_the_build() {
    let mut e = Env::new();
    e.start_serve();
    let v = raw(&e, json!({"op": "ping"}));
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"], "pong");
    assert_eq!(v["build"], docket::BUILD);
    assert!(docket::BUILD.starts_with(env!("CARGO_PKG_VERSION")));
    let out = e.dk(&["--version"]).ok().stdout.clone();
    assert_eq!(out.trim(), format!("dk {}", docket::BUILD));
}

/// A daemon that says it stops but goes on answering: `stop` and `restart` fail, and `restart` starts no other.
#[test]
fn a_daemon_that_does_not_stop_is_not_reported_as_stopped() {
    let mut e = Env::new();
    e.scale = common::SHORT_SCALE;
    let listener = std::os::unix::net::UnixListener::bind(sock(&e)).unwrap();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let _ = s.write_all(b"{\"ok\":true,\"data\":\"stopping\"}\n");
        }
    });
    for action in ["stop", "restart"] {
        let out = e.dk(&["serve", action]);
        assert_eq!(out.code, 1, "{action}: {}", out.stdout);
        assert!(out.stderr.contains("still runs after"), "{}", out.stderr);
        assert_eq!(out.stdout, "", "{action}");
    }
    assert!(!e.root().join("state/serve.log").exists());
}
