//! The spikes on the `ade` branch: PR polling (docs/spikes/prs.md) and terminals (docs/spikes/terminal.md).
//! Not NORMATIVE; these check the spikes do what their notes say.

mod common;
use base64::Engine;
use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn exe(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A serving environment whose `dk serve` finds a fake `gh` and `glab` first on PATH and uses `/bin/sh`.
fn env_with_fakes() -> Env {
    let mut e = Env::new();
    let root = e.root();
    // The fakes print the file the test writes, and record their arguments and folder.
    exe(
        &root.join("bin/gh"),
        &format!(
            "#!/bin/sh\necho \"$@\" > '{r}/gh-args'\npwd > '{r}/gh-cwd'\n\
             if [ -f '{r}/gh-slow' ]; then sleep 2; fi\n\
             if [ -f '{r}/gh-fail' ]; then echo 'gh: not logged in' >&2; exit 4; fi\ncat '{r}/gh-out.json'\n",
            r = root.display()
        ),
    );
    exe(
        &root.join("bin/glab"),
        &format!(
            "#!/bin/sh\necho \"$@\" > '{r}/glab-args'\ncat '{r}/glab-out.json'\n",
            r = root.display()
        ),
    );
    e.write_config("bots = []\nprojects = []\n[forge]\ninterval = 0\n");
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    e.start_serve_with(&[("PATH", &path), ("SHELL", "/bin/sh")]);
    e
}

fn workspace(e: &Env, forge: &str) -> std::path::PathBuf {
    let p = e.project("proj", &["app"]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("forge = \"{forge}\"\n{toml}"),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "feat", "--repo", "app"]).ok();
    p.join("workspaces/feat")
}

fn gh_pr(state: &str) -> Value {
    json!([{"number": 7, "title": "Add feat", "state": state, "url": "https://github.com/o/app/pull/7",
        "isDraft": false, "updatedAt": "2026-12-19T10:00:00Z", "reviewDecision": "REVIEW_REQUIRED",
        "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}]}])
}

#[test]
fn pr_ls_polls_gh_for_the_worktree_branch_and_emits_changes() {
    let e = env_with_fakes();
    e.capture_events();
    let ws = workspace(&e, "gh");
    std::fs::write(e.root().join("gh-out.json"), gh_pr("OPEN").to_string()).unwrap();

    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let app = &v[0]["repos"]["app"];
    assert_eq!(app["forge"], "gh");
    assert_eq!(app["branch"], "feat");
    assert_eq!(app["prs"][0]["number"], 7);
    assert_eq!(app["prs"][0]["state"], "open");
    assert_eq!(app["prs"][0]["checks"], "pass");
    assert_eq!(app["prs"][0]["review"], "review_required");
    let args = std::fs::read_to_string(e.root().join("gh-args")).unwrap();
    assert!(args.contains("pr list --head feat --state all"), "{args}");
    let cwd = std::fs::read_to_string(e.root().join("gh-cwd")).unwrap();
    assert_eq!(Path::new(cwd.trim()), ws.join("app"));
    // The last poll is a file in the workspace, and is what dk pr ls shows without --refresh.
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(ws.join(".docket/prs.json")).unwrap())
            .unwrap();
    assert_eq!(saved["repos"]["app"]["prs"][0]["number"], 7);
    let text = e.dk_in(&ws, &["pr", "ls", "feat"]).ok().stdout.clone();
    assert!(text.contains("#7") && text.contains("open"), "{text}");

    // An unchanged poll emits nothing; a state change emits workspace.pr with the previous state.
    e.dk_in(&ws, &["pr", "ls", "feat", "--refresh"]).ok();
    std::fs::write(e.root().join("gh-out.json"), gh_pr("MERGED").to_string()).unwrap();
    e.dk_in(&ws, &["pr", "ls", "feat", "--refresh"]).ok();
    e.until("two workspace.pr events", || {
        e.events()
            .iter()
            .filter(|v| v["event"] == "workspace.pr")
            .count()
            >= 2
    });
    std::thread::sleep(Duration::from_millis(300));
    let prs: Vec<Value> = e
        .events()
        .into_iter()
        .filter(|v| v["event"] == "workspace.pr")
        .collect();
    assert_eq!(prs.len(), 2, "{prs:#?}");
    assert_eq!(prs[0]["data"]["state"], "open");
    assert_eq!(prs[0]["data"]["previous"], Value::Null);
    assert_eq!(prs[1]["data"]["state"], "merged");
    assert_eq!(prs[1]["data"]["previous"], "open");
    assert_eq!(prs[1]["data"]["repo"], "app");
    assert_eq!(prs[1]["space"]["name"], "feat");
}

/// A project keeps the `prs.json` of the last docket that polled it, which can be days old.
#[test]
fn adding_a_project_polls_its_workspaces_at_once() {
    let e = env_with_fakes();
    let ws = workspace(&e, "gh");
    let p = e.root().join("proj");
    std::fs::write(e.root().join("gh-out.json"), gh_pr("OPEN").to_string()).unwrap();
    e.dk_in(&ws, &["pr", "ls", "feat", "--refresh"]).ok();
    std::fs::write(e.root().join("gh-out.json"), gh_pr("MERGED").to_string()).unwrap();
    let saved = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(ws.join(".docket/prs.json")).unwrap())
            .unwrap()
    };
    let state = || saved()["repos"]["app"]["prs"][0]["state"].clone();
    // The poller's first round, 2 s after the start, finds polling off and waits 60 s, so it is not what polls below.
    std::thread::sleep(Duration::from_secs(3));

    // With polling off, adding the project asks no forge.
    e.write_config("bots = []\nprojects = []\n[forge]\ninterval = 0\n");
    e.dk(&["project", "add", p.to_str().unwrap()]).ok();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(state(), "open");

    e.write_config("bots = []\nprojects = []\n[forge]\ninterval = 3600\n");
    e.dk(&["project", "add", p.to_str().unwrap()]).ok();
    // Well before the poller's next round.
    let deadline = Instant::now() + Duration::from_secs(30);
    while state() != "merged" {
        assert!(Instant::now() < deadline, "the project was not polled");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn pr_ls_reports_a_failing_cli_per_repository() {
    let e = env_with_fakes();
    let ws = workspace(&e, "gh");
    std::fs::write(e.root().join("gh-fail"), "").unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let err = v[0]["repos"]["app"]["error"].as_str().unwrap();
    assert!(err.contains("not logged in"), "{err}");
}

#[test]
fn pr_ls_uses_glab_and_reports_an_unknown_remote() {
    let e = env_with_fakes();
    let ws = workspace(&e, "glab");
    std::fs::write(
        e.root().join("glab-out.json"),
        json!([{"iid": 3, "title": "MR", "state": "opened", "web_url": "https://gitlab.com/g/app/-/merge_requests/3", "draft": true}]).to_string(),
    )
    .unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let pr = &v[0]["repos"]["app"]["prs"][0];
    assert_eq!(pr["number"], 3);
    assert_eq!(pr["state"], "open");
    assert_eq!(pr["draft"], true);
    let args = std::fs::read_to_string(e.root().join("glab-args")).unwrap();
    assert!(
        args.contains("mr list --source-branch feat --all"),
        "{args}"
    );

    // Without a forge setting, a local remote cannot be told apart.
    let p = e.root().join("proj");
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        toml.replace("forge = \"glab\"\n", ""),
    )
    .unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let app = &v[0]["repos"]["app"];
    assert_eq!(app["error"], Value::Null);
    assert!(
        app["note"]
            .as_str()
            .unwrap()
            .contains("cannot tell the forge"),
        "{app}"
    );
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
    let e = env_with_fakes();
    let ws = workspace(&e, "none");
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
    let e = env_with_fakes();
    let ws = workspace(&e, "none");
    let out = e.dk_in(&ws, &["term", "new", "feat"]).ok().stdout.clone();
    let id = out.split_whitespace().nth(2).unwrap().to_string();
    let mut a = Attached::new(&e, &id);
    a.wait("attached", None);
    e.dk_in(&e.root().join("proj"), &["ws", "rm", "feat"]).ok();
    a.wait("exit", None);
    assert!(!e.dk(&["term", "ls"]).stdout.contains(&id));
}

#[test]
fn a_poll_that_ends_after_its_workspace_is_deleted_writes_nothing() {
    let e = env_with_fakes();
    let ws = workspace(&e, "gh");
    std::fs::write(e.root().join("gh-out.json"), gh_pr("OPEN").to_string()).unwrap();
    std::fs::write(e.root().join("gh-slow"), "").unwrap();
    let poll = e.spawn_dk(&ws, &["pr", "ls", "feat", "--refresh"]);
    e.until("gh to be asked", || e.root().join("gh-args").exists());
    e.dk_in(&e.root().join("proj"), &["ws", "rm", "feat"]).ok();
    let out = poll.wait_with_output().unwrap();
    assert!(out.status.success());
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !ws.exists(),
        "the poll made the deleted workspace's folder again"
    );
}

#[test]
fn a_client_that_falls_behind_gets_a_reset_and_the_recent_output() {
    let e = env_with_fakes();
    let ws = workspace(&e, "none");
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
