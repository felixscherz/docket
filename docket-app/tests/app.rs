//! The app and `dk serve` (docs/specs/app.md, "`dk serve` and the app"), through the binary's `__startup` and
//! `__busy`, which run what the window runs. Each test has a docket of its own, with the real `dk` beside the app in
//! Cargo's target folder: run `cargo build --workspace` at the root first. One test opens the window, which needs a
//! logged-in macOS desktop; the rest of the window's parts are checked by hand (CHECKLIST.md).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Docket {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

fn app_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_docket-app"))
}

fn dk_bin() -> PathBuf {
    let dk = app_bin().with_file_name("dk");
    assert!(
        dk.is_file(),
        "{} is missing: run cargo build --workspace at the root",
        dk.display()
    );
    dk
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Docket {
    /// Folders of its own, a login shell that adds `LOGIN_MARK`, and a launcher that records its environment.
    fn new() -> Docket {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["state", "config", "proj"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        script(
            &root.join("login-shell"),
            "#!/bin/sh\n# Called as: login-shell -l -i -c <command>\nexport LOGIN_MARK=from-login\nexec /bin/sh -c \"$4\"\n",
        );
        script(
            &root.join("launcher"),
            &format!(
                "#!/bin/sh\nenv > '{r}/launcher-env'\nexec '{dk}' __fake-agent\n",
                r = root.display(),
                dk = dk_bin().display()
            ),
        );
        std::fs::write(
            root.join("config/config.toml"),
            format!(
                "bots = []\nprojects = []\nharness = \"rec\"\n[launchers]\nrec = {{ acp = [\"{}/launcher\"] }}\n",
                root.display()
            ),
        )
        .unwrap();
        Docket { _tmp: tmp, root }
    }

    fn command(&self, program: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        self.prepare(program, args, env).output().unwrap()
    }

    fn prepare(&self, program: &Path, args: &[&str], env: &[(&str, &str)]) -> Command {
        let mut c = Command::new(program);
        c.args(args).current_dir(self.root.join("proj"));
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("DOCKET_")) {
            c.env_remove(k);
        }
        c.env("DOCKET_STATE_DIR", self.root.join("state"))
            .env("DOCKET_CONFIG_DIR", self.root.join("config"))
            .env("SHELL", self.root.join("login-shell"));
        for (k, v) in env {
            c.env(k, v);
        }
        c
    }

    fn app(&self, args: &[&str], env: &[(&str, &str)]) -> Value {
        let o = self.command(&app_bin(), args, env);
        assert!(
            o.status.success(),
            "docket-app {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        serde_json::from_slice(&o.stdout).unwrap()
    }

    fn startup(&self) -> Value {
        self.app(&["__startup"], &[])
    }

    fn dk(&self, args: &[&str]) -> String {
        let o = self.command(&dk_bin(), args, &[]);
        assert!(
            o.status.success(),
            "dk {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn sock(&self) -> PathBuf {
        self.root.join("state/dk.sock")
    }

    fn running(&self) -> bool {
        std::os::unix::net::UnixStream::connect(self.sock()).is_ok()
    }

    fn pid(&self) -> i64 {
        let v: Value = serde_json::from_str(&self.dk(&["serve", "status", "--json"])).unwrap();
        v["pid"].as_i64().unwrap()
    }
}

impl Drop for Docket {
    fn drop(&mut self) {
        if self.running() {
            let _ = self.command(&dk_bin(), &["serve", "stop"], &[]);
        }
    }
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The window, with a WebKit store of its own (a development instance's ends with the app, so no cookie from earlier
/// runs can log it in), shows docket's page logged in: the page's own script ran, rather than the bridge's 401 page.
#[test]
fn the_window_shows_docket_page_logged_in() {
    use std::io::BufRead;
    let d = Docket::new();
    let mut child = d
        .prepare(&app_bin(), &[], &[])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut log = Vec::new();
    let shown = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(l) if l.starts_with("docket: the window shows") => {
                log.push(l.clone());
                break Some(l);
            }
            Ok(l) => log.push(l),
            Err(_) => break None,
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let log = log.join("\n");
    assert_eq!(
        shown.as_deref(),
        Some("docket: the window shows docket's page"),
        "{log}"
    );
}

#[test]
fn the_app_refuses_to_start_in_a_session() {
    let d = Docket::new();
    let o = d.command(&app_bin(), &[], &[("DOCKET_SESSION", "abc")]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("docket refuses to start inside a session"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!d.running());
    // The same for what the window would do first.
    let o = d.command(&app_bin(), &["__startup"], &[("DOCKET_SESSION", "abc")]);
    assert_eq!(o.status.code(), Some(1));
    assert!(!d.running());
}

#[test]
fn the_app_connects_to_a_running_dk_serve() {
    let d = Docket::new();
    let first = d.startup();
    assert_eq!(first["state"], "ready");
    let pid = d.pid();
    let v = d.startup();
    assert_eq!(
        (&v["state"], &v["started"]),
        (&"ready".into(), &false.into())
    );
    assert_eq!(d.pid(), pid, "the same dk serve");
}

#[test]
fn the_app_starts_dk_serve_detached_with_the_login_shells_environment() {
    let d = Docket::new();
    assert!(!d.running());
    let v = d.startup();
    assert_eq!(
        (&v["state"], &v["started"], &v["note"]),
        (&"ready".into(), &true.into(), &Value::Null)
    );
    assert!(d.running());
    // A session of its own: it outlives the app, which has already exited here, and its process group.
    let pid = d.pid() as i32;
    assert_eq!(
        unsafe { libc::getsid(pid) },
        pid,
        "dk serve leads a session of its own"
    );
    assert_ne!(unsafe { libc::getsid(0) }, pid);
    // What it starts has the login shell's environment.
    d.dk(&["init"]);
    let id = d.dk(&["session", "new", "project:proj"]);
    assert!(!id.is_empty());
    let env = d.root.join("launcher-env");
    wait_for("the launcher", || env.is_file());
    let env = std::fs::read_to_string(env).unwrap();
    assert!(env.lines().any(|l| l == "LOGIN_MARK=from-login"), "{env}");
}

#[test]
fn a_login_shell_that_hangs_gives_the_apps_own_environment_and_a_note() {
    let d = Docket::new();
    script(&d.root.join("login-shell"), "#!/bin/sh\nsleep 30\n");
    let t = Instant::now();
    let v = d.app(&["__startup"], &[("DOCKET_TIMEOUT_SCALE", "0.2")]);
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    assert_eq!(
        (&v["state"], &v["started"]),
        (&"ready".into(), &true.into())
    );
    let note = v["note"].as_str().unwrap();
    assert!(note.contains("gave no environment within 1 s"), "{note}");
    assert!(note.contains("the app's own environment"), "{note}");
    assert!(d.running());
}

#[test]
fn a_process_the_login_shell_leaves_running_does_not_hold_the_app_up() {
    let d = Docket::new();
    // As a shell's startup files can: it keeps the shell's output open.
    script(
        &d.root.join("login-shell"),
        "#!/bin/sh\nsleep 30 &\nexport LOGIN_MARK=from-login\nexec /bin/sh -c \"$4\"\n",
    );
    let t = Instant::now();
    let v = d.startup();
    assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
    assert_eq!(
        (&v["state"], &v["started"], &v["note"]),
        (&"ready".into(), &true.into(), &Value::Null)
    );
}

#[test]
fn when_the_busy_sessions_cannot_be_listed_the_app_says_so() {
    let d = Docket::new();
    // A daemon that does not know the request.
    let listener = std::os::unix::net::UnixListener::bind(d.sock()).unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        for mut s in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let _ = s.write_all(b"{\"ok\":false,\"error\":\"unknown op\"}\n");
        }
    });
    let v = d.app(&["__busy"], &[]);
    assert_eq!(v["busy"], Value::Null);
    let text = v["text"].as_str().unwrap();
    assert!(
        text.contains("could not find out") && text.contains("unknown op"),
        "{text}"
    );
    std::fs::remove_file(d.sock()).unwrap();
}

#[test]
fn when_dk_serve_does_not_start_the_app_says_so_with_the_end_of_its_log() {
    let d = Docket::new();
    // dk serve fails when it cannot write instance.toml.
    std::fs::create_dir_all(d.root.join("state/instance.toml")).unwrap();
    let v = d.startup();
    assert_eq!(v["state"], "failed");
    assert!(v["error"].as_str().unwrap().contains("serve.log"), "{v}");
    assert!(v["log"].as_str().unwrap().contains("instance.toml"), "{v}");
    assert!(!d.running());
    // "Try again" goes the same way, and works once the cause is gone.
    std::fs::remove_dir(d.root.join("state/instance.toml")).unwrap();
    assert_eq!(d.startup()["state"], "ready");
    assert!(d.running());
}

#[test]
fn a_dk_serve_of_another_build_is_named() {
    let d = Docket::new();
    // A daemon from before build ids: its answer to ping has none.
    let listener = std::os::unix::net::UnixListener::bind(d.sock()).unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        for mut s in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let _ = s.write_all(b"{\"ok\":true,\"data\":\"pong\"}\n");
        }
    });
    let v = d.startup();
    assert_eq!(
        (&v["state"], &v["build"]),
        (&"other_build".into(), &Value::Null)
    );
    std::fs::remove_file(d.sock()).unwrap();
}

#[test]
fn a_stop_names_the_sessions_that_are_working_or_waiting() {
    let d = Docket::new();
    assert_eq!(d.startup()["state"], "ready");
    d.dk(&["init"]);
    let busy = |d: &Docket| d.app(&["__busy"], &[]);
    assert_eq!(busy(&d)["text"], "No session is working or waiting.");
    d.dk(&["session", "new", "project:proj"]);
    let waiting = d.dk(&["session", "new", "project:proj", "--prompt", "permission"]);
    wait_for("a waiting session", || {
        busy(&d)["busy"].as_array().unwrap().len() == 1
    });
    let v = busy(&d);
    let line = v["busy"][0].as_str().unwrap();
    assert!(
        line.starts_with("project:proj › ") && line.ends_with("(waiting)"),
        "{line}"
    );
    assert!(line.contains(&waiting[..4]), "{line} names {waiting}");
    assert!(
        v["text"].as_str().unwrap().contains("would be interrupted"),
        "{v}"
    );
}

/// Every shortcut is an item of the menu that macOS finds for its keys, `⌘⇧[` too, whose key types `{`.
#[test]
fn every_shortcut_reaches_its_menu_item() {
    let d = Docket::new();
    let o = d.command(&app_bin(), &["__shortcuts"], &[]);
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let lines: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let of = |what: &str| -> Vec<String> {
        let ids = lines.iter().filter_map(|l| l[what].as_str());
        ids.map(String::from).collect()
    };
    let all: Vec<String> = docket_app::FILE
        .iter()
        .chain(docket_app::GO)
        .map(|s| s.id.to_string())
        .collect();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(of("pressed"), all, "{out}{err}");
    assert_eq!(of("chosen"), all, "{out}{err}");
}
