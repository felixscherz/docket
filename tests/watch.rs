//! The `watch` operation and `dk watch` (docs/specs/gui.md, "The core: watch").

mod common;
use common::Env;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::Child;
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Watch {
    child: Child,
    rx: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl Watch {
    fn start(e: &Env) -> Watch {
        let mut child = e.spawn_dk(&e.root(), &["watch"]);
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines() {
                let Ok(l) = l else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&l) {
                    let _ = tx.send(v);
                }
            }
        });
        Watch {
            child,
            rx,
            seen: Vec::new(),
        }
    }

    /// The next line that satisfies `f`, or panic after 15 seconds.
    fn wait_for(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(v) => {
                    self.seen.push(v.clone());
                    if f(&v) {
                        return v;
                    }
                }
                Err(_) => break,
            }
        }
        panic!("timed out waiting for {what}; saw {:#?}", self.seen);
    }
}

/// The session `id` in a snapshot, wherever it is.
fn session_in(snap: &Value, id: &str) -> Option<Value> {
    let mut all = Vec::new();
    for b in snap["bots"].as_array().unwrap() {
        all.extend(b["sessions"].as_array().unwrap().iter().cloned());
    }
    for p in snap["projects"].as_array().unwrap() {
        all.extend(p["sessions"].as_array().unwrap().iter().cloned());
        for w in p["workspaces"].as_array().unwrap() {
            all.extend(w["sessions"].as_array().unwrap().iter().cloned());
        }
    }
    all.into_iter().find(|s| s["id"] == id)
}

fn snapshot_with(id: &str, f: impl Fn(&Value) -> bool) -> impl Fn(&Value) -> bool {
    let id = id.to_string();
    move |v: &Value| {
        v["type"] == "snapshot"
            && session_in(&v["snapshot"], &id)
                .map(|s| f(&s))
                .unwrap_or(false)
    }
}

#[test]
fn the_first_line_is_a_snapshot_of_bots_projects_and_workspaces() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api", "--title", "The W"])
        .ok();
    let bot = e.bot("po");
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    let mut w = Watch::start(&e);
    let first = w.wait_for("a line", |_| true);
    assert_eq!(first["type"], "snapshot", "{first}");
    let snap = &first["snapshot"];
    let b = &snap["bots"][0];
    assert_eq!(b["name"], "po");
    assert_eq!(b["path"], bot.display().to_string());
    assert_eq!(b["status"], "ok");
    assert!(b["main"].is_null());
    assert_eq!(b["sessions"], serde_json::json!([]));
    let pr = &snap["projects"][0];
    assert_eq!(pr["path"], p.display().to_string());
    assert_eq!(pr["name"], "proj");
    assert_eq!(pr["available"], true);
    let ws = &pr["workspaces"][0];
    assert_eq!(ws["slug"], "w");
    assert_eq!(ws["title"], "The W");
    assert_eq!(ws["state"], "active");
    assert_eq!(ws["created_by"], common::me());
    assert_eq!(
        ws["repos"],
        serde_json::json!({"api": {"checkout": "api", "branch": "w"}})
    );
    let s = &ws["sessions"][0];
    assert_eq!(s["id"], id.as_str());
    assert_eq!(s["harness"], "fake");
    assert_eq!(s["started_by"], common::me());
    assert_eq!(s["state"], "active");
    assert_eq!(s["activity"], "idle");
    assert_eq!(s["space"], "proj/w");
    assert_eq!(s["main"], false);
    assert!(s["handle"].is_string());
    assert!(s["request"].is_null());
}

#[test]
fn events_and_snapshots_follow_a_session() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let mut w = Watch::start(&e);
    w.wait_for("the first snapshot", |v| v["type"] == "snapshot");

    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    w.wait_for("session.started", |v| {
        v["type"] == "event" && v["event"]["event"] == "session.started"
    });
    w.wait_for(
        "the new session",
        snapshot_with(&id, |s| s["activity"] == "idle"),
    );

    e.dk(&["send", &id, "sleep 1"]).ok();
    w.wait_for(
        "working",
        snapshot_with(&id, |s| s["activity"] == "working"),
    );
    w.wait_for(
        "idle again",
        snapshot_with(&id, |s| s["activity"] == "idle"),
    );

    e.dk(&["send", &id, "permission"]).ok();
    let ev = w.wait_for("session.waiting", |v| {
        v["type"] == "event" && v["event"]["event"] == "session.waiting"
    });
    assert_eq!(ev["event"]["session"]["id"], id.as_str());
    let snap = w.wait_for(
        "waiting with the request",
        snapshot_with(&id, |s| s["activity"] == "waiting"),
    );
    let s = session_in(&snap["snapshot"], &id).unwrap();
    assert_eq!(s["request"]["method"], "session/request_permission");
    assert!(s["request"]["rid"].is_u64());
    assert!(s["request"]["params"]["options"].is_array());

    e.dk(&["session", "answer", &id, "1"]).ok();
    w.wait_for("session.done", |v| {
        v["type"] == "event" && v["event"]["event"] == "session.done"
    });
    w.wait_for(
        "the request gone",
        snapshot_with(&id, |s| s["activity"] == "idle" && s["request"].is_null()),
    );

    e.dk(&["session", "stop", &id]).ok();
    w.wait_for("the ended session left out", |v| {
        v["type"] == "snapshot" && session_in(&v["snapshot"], &id).is_none()
    });
}

#[test]
fn snapshots_come_at_most_every_100_ms() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let start = Instant::now();
    let mut w = Watch::start(&e);
    w.wait_for("the first snapshot", |v| v["type"] == "snapshot");
    for i in 0..5 {
        e.dk_in(&p, &["ws", "new", &format!("w{i}"), "--repo", "api"])
            .ok();
    }
    w.wait_for("all five workspaces", |v| {
        v["type"] == "snapshot"
            && v["snapshot"]["projects"][0]["workspaces"]
                .as_array()
                .map(|a| a.len() == 5)
                .unwrap_or(false)
    });
    // Many changes in quick succession.
    std::thread::scope(|t| {
        for _ in 0..4 {
            t.spawn(|| {
                for _ in 0..10 {
                    e.dk(&["notify", "x"]).ok();
                }
            });
        }
    });
    for _ in 0..40 {
        w.wait_for("each notification", |v| {
            v["type"] == "event" && v["event"]["event"] == "notify"
        });
    }
    // The first snapshot, then at most one for every 100 ms that passed.
    let most = 1 + start.elapsed().as_millis() / 100;
    let snaps = w.seen.iter().filter(|v| v["type"] == "snapshot").count();
    assert!(snaps >= 2, "{snaps}");
    assert!(
        snaps as u128 <= most,
        "{snaps} snapshots, at most {most} in the time that passed"
    );
}

#[test]
fn dk_watch_exits_0_when_dk_serve_stops() {
    let e = Env::serving();
    let mut w = Watch::start(&e);
    w.wait_for("the first snapshot", |v| v["type"] == "snapshot");
    e.dk(&["serve", "stop"]).ok();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(st) = w.child.try_wait().unwrap() {
            assert_eq!(st.code(), Some(0));
            break;
        }
        assert!(Instant::now() < deadline, "dk watch did not exit");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn dk_watch_without_dk_serve_fails_like_every_command() {
    let e = Env::new();
    let out = e.dk(&["watch"]);
    out.fails();
    assert!(
        out.stderr
            .contains("dk serve is not running; start it with dk serve"),
        "{}",
        out.stderr
    );
}

/// docs/specs/project-sessions.md, "The GUI": each available project's own sessions; none for an unavailable one.
#[test]
fn the_snapshot_gives_each_available_project_its_sessions() {
    let e = Env::serving();
    let p = e.project("proj", &[]);
    let gone = e.project("gone", &[]);
    let id = Env::id(&e.dk(&["session", "new", "project:proj"]));
    let mut w = Watch::start(&e);
    let snap = w.wait_for("the project's session", |v| {
        v["type"] == "snapshot" && v["snapshot"]["projects"][0]["sessions"][0]["id"] == id.as_str()
    });
    let pr = &snap["snapshot"]["projects"][0];
    assert_eq!(pr["path"], p.display().to_string());
    let s = &pr["sessions"][0];
    assert_eq!(s["space"], "project:proj");
    assert_eq!(s["harness"], "fake");
    assert_eq!(s["started_by"], common::me());
    assert!(s.get("request").is_some() && s.get("activity").is_some());
    // An unavailable project has none, even with a session still running there.
    let gid = Env::id(&e.dk(&["session", "new", "project:gone"]));
    std::fs::remove_file(gone.join("docket.toml")).unwrap();
    e.dk(&["send", &gid, "hi"]).ok();
    let snap = w.wait_for("gone unavailable", |v| {
        v["type"] == "snapshot" && v["snapshot"]["projects"][1]["available"] == false
    });
    assert_eq!(
        snap["snapshot"]["projects"][1]["sessions"],
        serde_json::json!([])
    );
    let _ = w.child.kill();
}
