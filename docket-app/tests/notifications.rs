//! The app's notifications (docs/specs/app.md, "Notifications"), through `docket-app __notifications`: the real rules,
//! `app.sock`, `dk serve` and `dk __notify` as its handler, with a stub in place of macOS and the window, and one on
//! `PATH` in place of `osascript`. Run `cargo build --workspace` at the root first. What macOS does with them is
//! checked by hand (CHECKLIST.md).

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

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
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A docket of its own with a project `proj`, `dk serve`, and the default handlers.
struct Docket {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    serve: Option<Child>,
}

impl Docket {
    fn new() -> Docket {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["state", "config", "proj", "bin"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let dk = dk_bin();
        script(
            &root.join("bin/osascript"),
            &format!("#!/bin/sh\necho \"$2\" >> '{}/osascript'\n", root.display()),
        );
        script(
            &root.join("bin/launcher"),
            &format!("#!/bin/sh\nexec '{}' __fake-agent\n", dk.display()),
        );
        let on = |event: &str, by: &str| {
            // As the default configuration has them.
            format!("[[on]]\nevent = \"{event}\"\n{by}run = \"dk __notify\"\n")
        };
        let mine = "started_by = \"user:felix\"\n";
        std::fs::write(
            root.join("config/config.toml"),
            format!(
                "bots = []\nprojects = []\nharness = \"fake\"\n[machine]\nowner = \"felix\"\n{}{}{}[launchers]\nfake = {{ acp = [\"{}\"] }}\n",
                on("session.waiting", mine),
                on("session.done", mine),
                on("notify", ""),
                root.join("bin/launcher").display()
            ),
        )
        .unwrap();
        let mut d = Docket {
            _tmp: tmp,
            root,
            serve: None,
        };
        d.start_serve();
        d.dk(&["init"]);
        d
    }

    fn start_serve(&mut self) {
        let c = self
            .command(&dk_bin(), &["serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.serve = Some(c);
        let sock = self.root.join("state/dk.sock");
        wait_for("dk serve", || {
            std::os::unix::net::UnixStream::connect(&sock).is_ok()
        });
    }

    fn command(&self, program: &Path, args: &[&str]) -> Command {
        let mut c = Command::new(program);
        c.args(args).current_dir(self.root.join("proj"));
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("DOCKET_")) {
            c.env_remove(k);
        }
        let path = std::env::var("PATH").unwrap_or_default();
        c.env("DOCKET_STATE_DIR", self.root.join("state"))
            .env("DOCKET_CONFIG_DIR", self.root.join("config"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            );
        c
    }

    fn dk(&self, args: &[&str]) -> String {
        let o = self.command(&dk_bin(), args).output().unwrap();
        assert!(
            o.status.success(),
            "dk {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// A session of mine with a first prompt for the fake agent.
    fn session(&self, prompt: &str) -> String {
        self.dk(&["session", "new", "project:proj", "--prompt", prompt])
    }

    fn osascript(&self) -> String {
        std::fs::read_to_string(self.root.join("osascript")).unwrap_or_default()
    }

    fn app(&self) -> App {
        self.app_with(&json!([]))
    }

    /// The app, with the notifications left from before.
    fn app_with(&self, delivered: &Value) -> App {
        let mut child = self
            .command(&app_bin(), &["__notifications", &delivered.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&l).unwrap());
            }
        });
        let sock = self.root.join("state/app.sock");
        wait_for("app.sock", || {
            std::os::unix::net::UnixStream::connect(&sock).is_ok()
        });
        App {
            stdin: child.stdin.take().unwrap(),
            child,
            rx,
        }
    }
}

impl Drop for Docket {
    fn drop(&mut self) {
        let _ = self.command(&dk_bin(), &["serve", "stop"]).output();
        if let Some(mut c) = self.serve.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

struct App {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
}

impl App {
    /// What macOS or the page says from now on, or a click.
    fn say(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
    }

    /// The next thing the app is told to do with this key.
    fn next(&self, key: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) if !v[key].is_null() || v.as_object().unwrap().contains_key(key) => {
                    return v[key].clone()
                }
                Ok(_) => {}
                Err(e) => panic!("the app did not {key}: {e}"),
            }
        }
    }

    /// Nothing with this key for a while.
    fn never(&self, key: &str) {
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) => assert!(v[key].is_null(), "the app did {v}"),
                Err(RecvTimeoutError::Timeout) => return,
                Err(e) => panic!("{e}"),
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn page(looking: Option<&str>, needs: u64, dismissed: &[&str]) -> Value {
    json!({"page": {"looking": looking, "needs": needs, "dismissed": dismissed}})
}

#[test]
fn a_waiting_session_is_shown_and_withdrawn_once_it_is_answered_elsewhere() {
    let d = Docket::new();
    let mut app = d.app();
    let mode = std::fs::metadata(d.root.join("state/app.sock"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let id = d.session("permission");
    let n = app.next("show");
    assert_eq!(n["kind"], "waiting");
    assert_eq!(n["title"], "proj · waits for you");
    assert!(
        n["body"].as_str().unwrap().starts_with("Permission: "),
        "{n}"
    );
    assert_eq!(d.osascript(), "", "shown twice");
    // The turn's end, which would take its place, is not shown here.
    app.say(json!({"refuse": true}));
    std::thread::sleep(Duration::from_millis(100));
    d.dk(&["session", "answer", &id, "allow"]);
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
}

#[test]
fn a_finished_turn_takes_the_place_of_the_request() {
    let d = Docket::new();
    let app = d.app();
    let id = d.session("permission");
    let n = app.next("show");
    d.dk(&["session", "answer", &id, "allow"]);
    let done = app.next("show");
    assert_eq!(
        (&done["kind"], &done["id"], &done["title"]),
        (&json!("done"), &n["id"], &json!("proj · turn done"))
    );
    app.never("withdraw");
}

#[test]
fn a_finished_turn_is_withdrawn_when_the_next_starts_and_when_the_session_ends() {
    let d = Docket::new();
    let app = d.app();
    let id = d.session("hello");
    let n = app.next("show");
    assert_eq!(n["kind"], "done");
    d.dk(&["send", &id, "permission"]);
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
    assert_eq!(app.next("show")["kind"], "waiting");
    d.dk(&["session", "stop", &id]);
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
}

#[test]
fn looking_at_the_chat_withdraws_its_notification_and_shows_no_new_one() {
    let d = Docket::new();
    let mut app = d.app();
    let id = d.session("permission");
    let n = app.next("show");
    app.say(page(Some(&id), 1, &[]));
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
    // Its next events are left out, and osascript does not show them either.
    d.dk(&["session", "answer", &id, "allow"]);
    app.never("show");
    assert_eq!(d.osascript(), "");
    // Another session's are shown.
    d.session("hello");
    assert_eq!(app.next("show")["kind"], "done");
}

#[test]
fn a_notify_event_goes_when_it_is_dismissed_or_clicked() {
    let d = Docket::new();
    let mut app = d.app();
    d.dk(&["notify", "look", "here"]);
    let n = app.next("show");
    assert_eq!(
        (&n["kind"], &n["title"], &n["body"]),
        (
            &json!("own"),
            &json!("docket · notify"),
            &json!("look here")
        )
    );
    // The page names what I dismissed by the event's key; another event's changes nothing.
    app.say(page(
        None,
        1,
        &["notify|2020-01-01T00:00:00Z||me|look here"],
    ));
    app.never("withdraw");
    // Without a session, a click opens "Needs you".
    app.say(json!({"click": n["id"]}));
    assert_eq!(app.next("front"), true);
    assert_eq!(app.next("open"), Value::Null);
}

#[test]
fn a_click_opens_the_session_once_the_page_is_there() {
    let d = Docket::new();
    let mut app = d.app();
    let id = d.session("permission");
    let n = app.next("show");
    app.say(json!({"click": n["id"]}));
    assert_eq!(app.next("front"), true);
    app.never("open");
    app.say(page(None, 1, &[]));
    assert_eq!(app.next("open"), id.as_str());
    app.never("open");
}

#[test]
fn notifications_from_before_the_app_quit_are_checked_when_it_opens() {
    let d = Docket::new();
    let (waits, over) = (d.session("permission"), d.session("permission"));
    // Both were offered with no app there.
    wait_for("osascript", || d.osascript().lines().count() == 2);
    d.dk(&["session", "stop", &over]);
    // As the app would have shown them, after a third one's.
    let app = d.app();
    let third = d.session("permission");
    let n = app.next("show");
    assert!(n["id"].as_str().unwrap().ends_with(&third), "{n}");
    drop(app);
    let as_for = |id: &str| {
        let mut m = n.clone();
        m["id"] = json!(n["id"].as_str().unwrap().replace(&third, id));
        m
    };
    let foreign = json!({"id": "docket/0/s/abc", "kind": "done", "title": "", "body": ""});
    let mut app = d.app_with(&json!([as_for(&waits), as_for(&over), foreign]));
    // Only the one that no longer holds, and nothing of another docket.
    assert_eq!(app.next("withdraw"), json!([as_for(&over)["id"]]));
    app.never("withdraw");
    app.say(page(None, 0, &[]));
    app.say(json!({"click": as_for(&waits)["id"]}));
    assert_eq!(app.next("open"), waits.as_str());
}

#[test]
fn without_permission_or_when_macos_refuses_osascript_shows_the_event() {
    let d = Docket::new();
    let mut app = d.app();
    for (i, says) in [
        json!({"permission": false}),
        json!({"permission": null}),
        json!({"permission": true, "refuse": true}),
    ]
    .into_iter()
    .enumerate()
    {
        app.say(says);
        std::thread::sleep(Duration::from_millis(100));
        d.dk(&["notify", "look"]);
        wait_for("osascript", || d.osascript().lines().count() == i + 1);
    }
    app.never("show");
}

#[test]
fn an_offer_whose_sender_has_gone_is_not_shown() {
    let d = Docket::new();
    let mut app = d.app();
    // The page takes longer to answer than the sender waits.
    app.say(json!({"slow": 1500}));
    std::thread::sleep(Duration::from_millis(100));
    d.session("permission");
    wait_for("osascript", || !d.osascript().is_empty());
    app.never("show");
    assert_eq!(d.osascript().lines().count(), 1);
}

#[test]
fn the_dock_has_the_number_on_needs_you() {
    let d = Docket::new();
    let mut app = d.app();
    app.say(page(None, 3, &[]));
    assert_eq!(app.next("badge"), 3);
    app.never("badge");
    app.say(page(None, 0, &[]));
    assert_eq!(app.next("badge"), 0);
}

#[test]
fn a_second_app_leaves_the_first_its_socket() {
    let d = Docket::new();
    let first = d.app();
    let second = d.app();
    d.dk(&["notify", "look"]);
    assert_eq!(first.next("show")["body"], "look");
    second.never("show");
}

#[test]
fn a_handler_that_runs_another_dk_is_named() {
    let d = Docket::new();
    let note = || {
        let o = d.command(&app_bin(), &["__handlers"]).output().unwrap();
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    // `dk` by name is the daemon's.
    assert_eq!(note(), Value::Null);
    let config = d.root.join("config/config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let with = |dk: &Path| {
        let run = format!("'{}' __notify", dk.display());
        std::fs::write(&config, text.replacen("dk __notify", &run, 1)).unwrap();
    };
    // Its path, of this build.
    with(&dk_bin());
    assert_eq!(note(), Value::Null);
    // An older one, as an earlier configuration can name, and one that is gone.
    let old = d.root.join("bin/old-dk");
    script(&old, "#!/bin/sh\necho dk 0.1.0\n");
    with(&old);
    let n = note();
    assert!(
        n.as_str().unwrap().contains(&old.display().to_string()),
        "{n}"
    );
    with(&d.root.join("gone/dk"));
    assert!(note().is_string());
}

/// A session on a linked machine, whose own docket has no app: it is named with its machine, as the page does it.
#[test]
fn a_session_on_a_linked_machine_is_shown_withdrawn_and_opened_like_one_here() {
    let (d, other) = (Docket::new(), Docket::new());
    let name = |d: &Docket, text: &str| {
        let f = d.root.join("config/config.toml");
        let t = std::fs::read_to_string(&f).unwrap();
        std::fs::write(f, t.replace("[machine]\n", text)).unwrap();
    };
    name(&other, "[machine]\nname = \"server\"\n");
    let link = format!(
        "[machines.server]\nlink = [\"env\", \"DOCKET_SOCKET={}\", \"{}\", \"__link\"]\n[machine]\nname = \"laptop\"\n",
        other.root.join("state/dk.sock").display(),
        dk_bin().display()
    );
    name(&d, &link);
    wait_for("the link", || {
        let ls = d.dk(&["machine", "ls"]);
        ls.lines()
            .any(|l| l.starts_with("server") && l.contains(" connected"))
    });
    let mut app = d.app();
    let id = other.session("permission");
    let n = app.next("show");
    assert_eq!(n["title"], "proj on server · waits for you");
    app.say(page(None, 1, &[]));
    app.say(json!({"click": n["id"]}));
    assert_eq!(app.next("open"), json!(format!("server|{id}")));
    // Answered there, its turn ends and the next starts.
    other.dk(&["session", "answer", &id, "allow"]);
    let done = app.next("show");
    assert_eq!(
        (&done["id"], &done["title"]),
        (&n["id"], &json!("proj on server · turn done"))
    );
    other.dk(&["send", &id, "permission"]);
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
    assert_eq!(app.next("show")["kind"], "waiting");
    // What I look at is not shown.
    app.say(page(Some(&format!("server|{id}")), 1, &[]));
    assert_eq!(app.next("withdraw"), json!([n["id"]]));
    other.dk(&["session", "answer", &id, "allow"]);
    app.never("show");
    other.dk(&["notify", "look"]);
    assert_eq!(app.next("show")["title"], "docket on server · notify");
}
