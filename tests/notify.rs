//! `dk __notify` and the Mac app (docs/specs/app.md, "Notifications"): it offers the event at `app.sock`, and shows
//! it through `osascript` when the app does not take it. A stub on `PATH` stands in for `osascript`, and a listener
//! for the app; the app's side is tested in docket-app.

mod common;
use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

fn event() -> Value {
    json!({
        "event": "session.waiting",
        "time": "2026-12-26T12:00:00Z",
        "space": {"kind": "workspace", "name": "w"},
        "session": {"id": "abc", "started_by": "user:felix"},
        "data": {},
    })
}

/// Run `dk __notify` with the event on stdin; returns what `osascript` was given, if it ran, and the time taken.
fn notify(e: &Env, scale: &str) -> (Option<String>, Duration) {
    let bin = e.root().join("stubs");
    let said = e.root().join("osascript-said");
    let _ = std::fs::remove_file(&said);
    if !bin.exists() {
        std::fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("osascript");
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho \"$2\" > '{}'\n",
                said.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        common::first_run(&stub);
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let t = Instant::now();
    let mut child = e
        .command(&["__notify"])
        .env("PATH", path)
        .env("DOCKET_TIMEOUT_SCALE", scale)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event().to_string().as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    (std::fs::read_to_string(said).ok(), t.elapsed())
}

/// An app at `app.sock` that does `then` with each offer, and gives the offers.
fn app(e: &Env, then: impl Fn(&mut UnixStream) + Send + 'static) -> Receiver<Value> {
    let l = UnixListener::bind(e.root().join("state/app.sock")).unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let _ = tx.send(serde_json::from_str(&line).unwrap_or_default());
            then(&mut s);
        }
    });
    rx
}

#[test]
fn an_event_the_app_handles_is_not_shown_twice() {
    let e = Env::new();
    let offers = app(&e, |s| {
        let _ = s.write_all(b"{\"answer\":\"handled\"}\n");
    });
    assert_eq!(notify(&e, "5").0, None);
    // The app gets the event as a handler does.
    assert_eq!(offers.recv().unwrap(), event());
}

#[test]
fn without_an_app_osascript_shows_the_event() {
    let e = Env::new();
    let said = notify(&e, "1").0.expect("osascript ran");
    assert!(
        said.contains("waiting for an answer") && said.contains("subtitle \"w\""),
        "{said}"
    );
    // The same with a socket left by an app that is gone.
    drop(UnixListener::bind(e.root().join("state/app.sock")).unwrap());
    assert!(notify(&e, "1").0.is_some());
}

#[test]
fn an_app_without_permission_leaves_the_event_to_osascript() {
    let e = Env::new();
    let _offers = app(&e, |s| {
        let _ = s.write_all(b"{\"answer\":\"no_permission\"}\n");
    });
    assert!(notify(&e, "5").0.is_some());
}

#[test]
fn an_app_that_does_not_answer_within_a_second_leaves_the_event_to_osascript() {
    let e = Env::new();
    let (tx, gone) = channel();
    let _offers = app(&e, move |s| {
        // The sender closes its end before osascript shows the event, so the app can tell it has gone.
        let _ = tx.send(matches!(s.read(&mut [0u8; 8]), Ok(0)));
    });
    let (said, took) = notify(&e, "1");
    assert!(said.is_some());
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(5),
        "{took:?}"
    );
    assert!(gone.recv().unwrap());
}
