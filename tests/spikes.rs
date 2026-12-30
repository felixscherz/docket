//! The spike of terminals (docs/spikes/terminal.md). Not NORMATIVE; these check that it does what its note says.

mod common;
use base64::Engine;
use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A serving environment whose terminals run `/bin/sh`.
fn env() -> Env {
    let mut e = Env::new();
    e.start_serve_with(&[("SHELL", "/bin/sh")]);
    e
}

fn workspace(e: &Env) -> std::path::PathBuf {
    let p = e.project("proj", &["app"]);
    e.dk_in(&p, &["ws", "new", "feat", "--repo", "app"]).ok();
    p.join("workspaces/feat")
}

/// A client attached to a terminal over dk serve's socket.
struct Attached {
    stream: UnixStream,
    rx: mpsc::Receiver<Value>,
    output: String,
}

impl Attached {
    fn new(e: &Env, id: &str) -> Attached {
        let stream = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
        let mut w = stream.try_clone().unwrap();
        let req = json!({"op": "term_attach", "id": id,
            "ctx": {"cwd": e.root(), "caller": common::me(), "session": null, "dir": null}});
        writeln!(w, "{req}").unwrap();
        let (tx, rx) = mpsc::channel();
        let r = stream.try_clone().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(r).lines() {
                let Ok(l) = l else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&l) {
                    let _ = tx.send(v);
                }
            }
        });
        Attached {
            stream,
            rx,
            output: String::new(),
        }
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stream, "{v}").unwrap();
    }

    /// Wait for a message of `ty`, collecting output on the way; with `text`, for output containing it.
    fn wait(&mut self, ty: &str, text: Option<&str>) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Ok(m) = self.rx.recv_timeout(left) else {
                break;
            };
            if m["type"] == "output" {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(m["data"].as_str().unwrap())
                    .unwrap();
                self.output.push_str(&String::from_utf8_lossy(&bytes));
            }
            if m["type"] == ty && text.is_none_or(|t| self.output.contains(t)) {
                return m;
            }
        }
        panic!(
            "timed out waiting for {ty} {text:?}; output so far:\n{}",
            self.output
        );
    }
}

#[test]
fn a_terminal_runs_a_shell_in_the_workspace_and_outlives_its_clients() {
    let e = env();
    let ws = workspace(&e);
    let out = e.dk_in(&ws, &["term", "new", "feat"]).ok().stdout.clone();
    let id = out.split_whitespace().nth(2).unwrap().to_string();
    let ls = e.dk(&["term", "ls"]).ok().stdout.clone();
    assert!(ls.contains(&id), "{ls}");

    let mut a = Attached::new(&e, &id);
    let attached = a.wait("attached", None);
    assert_eq!(attached["terminal"]["name"], "feat");
    a.send(json!({"type": "resize", "cols": 100, "rows": 30}));
    a.send(json!({"type": "input", "data": "echo \"[$DOCKET_NAME|$(pwd)|$(stty size)]\"\n"}));
    let want = format!("[feat|{}|30 100]", ws.display());
    a.wait("output", Some(&want));
    drop(a);

    // A second client gets the recent output first.
    let mut b = Attached::new(&e, &id);
    b.wait("attached", None);
    b.wait("output", Some(&want));

    // Killing it ends it for attached clients, and it is gone from the list.
    e.dk(&["term", "kill", &id]).ok();
    b.wait("exit", None);
    e.until("the terminal to leave the list", || {
        !e.dk(&["term", "ls"]).stdout.contains(&id)
    });
    let mut c = Attached::new(&e, &id);
    let m = c.wait("fatal", None);
    assert!(
        m["message"].as_str().unwrap().contains("no terminal"),
        "{m}"
    );
}

#[test]
fn deleting_a_workspace_ends_its_terminals() {
    let e = env();
    let ws = workspace(&e);
    let out = e.dk_in(&ws, &["term", "new", "feat"]).ok().stdout.clone();
    let id = out.split_whitespace().nth(2).unwrap().to_string();
    let mut a = Attached::new(&e, &id);
    a.wait("attached", None);
    e.dk_in(&e.root().join("proj"), &["ws", "rm", "feat"]).ok();
    a.wait("exit", None);
    assert!(!e.dk(&["term", "ls"]).stdout.contains(&id));
}

#[test]
fn a_client_that_falls_behind_gets_a_reset_and_the_recent_output() {
    let e = env();
    let ws = workspace(&e);
    let out = e.dk_in(&ws, &["term", "new", "feat"]).ok().stdout.clone();
    let id = out.split_whitespace().nth(2).unwrap().to_string();
    // Attach, ask for a flood of output, and read nothing for a while.
    let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    let req = json!({"op": "term_attach", "id": id,
        "ctx": {"cwd": e.root(), "caller": common::me(), "session": null, "dir": null}});
    writeln!(s, "{req}").unwrap();
    let input = json!({"type": "input", "data": "head -c 40000000 /dev/zero | tr '\\0' x; echo; echo FLOOD-DONE\n"});
    writeln!(s, "{input}").unwrap();
    std::thread::sleep(Duration::from_secs(4));
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reset = false;
    let mut tail = String::new();
    for l in BufReader::new(s).lines() {
        let Ok(l) = l else { break };
        let m: Value = serde_json::from_str(&l).unwrap();
        if m["type"] == "reset" {
            reset = true;
        }
        if m["type"] == "output" {
            let b = base64::engine::general_purpose::STANDARD
                .decode(m["data"].as_str().unwrap())
                .unwrap();
            tail.push_str(&String::from_utf8_lossy(&b));
            if tail.len() > 4096 {
                tail = tail[tail.len() - 4096..].to_string();
            }
            if reset && tail.contains("FLOOD-DONE\r\n") {
                return;
            }
        }
    }
    panic!("no reset, or the output did not finish (reset: {reset})");
}
