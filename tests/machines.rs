//! Links between dockets on several machines (docs/specs/machines.md), here several daemons on one.

mod common;
use common::{Env, Out};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A docket with a name of its own.
fn machine(name: &str) -> Env {
    let e = Env::serving();
    e.append_config(&format!("\n[machine]\nname = \"{name}\"\n"));
    e
}

/// The command of a link to `to`, as a list in TOML.
fn link_to(to: &Env) -> String {
    format!(
        "link = [\"env\", \"DOCKET_SOCKET={}\", \"{}\", \"__link\"]",
        to.root().join("state/dk.sock").display(),
        to.bin.display()
    )
}

fn entry(e: &Env, name: &str, to: &Env) {
    e.append_config(&format!("\n[machines.{name}]\n{}\n", link_to(to)));
}

fn state(e: &Env, name: &str) -> Value {
    e.dk(&["machine", "ls", "--json"])
        .ok()
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .cloned()
        .unwrap_or_default()
}

fn connected(e: &Env, name: &str) {
    e.until(&format!("{name} to be linked"), || {
        let m = state(e, name);
        // Not just linked from there.
        m["state"] == "connected" && m["dialled_this"] != true
    });
}

fn away(e: &Env, name: &str) -> String {
    e.until(&format!("{name} to be away"), || {
        state(e, name)["state"] == "away"
    });
    state(e, name)["reason"].as_str().unwrap().to_string()
}

/// `laptop`, linked to `server`.
fn two() -> (Env, Env) {
    let (laptop, server) = (machine("laptop"), machine("server"));
    entry(&laptop, "server", &server);
    connected(&laptop, "server");
    (laptop, server)
}

/// One request on the socket of `e` itself, and every line that comes back.
fn raw(e: &Env, req: Value) -> Vec<Value> {
    let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    s.write_all(format!("{req}\n").as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    BufReader::new(s)
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

fn fails_with(o: &Out, text: &str) {
    o.fails();
    assert!(o.stderr.contains(text), "{:?} not in: {}", text, o.stderr);
}

/// `dk watch --machines`, or one on a machine.
struct Watch {
    child: std::process::Child,
    rx: mpsc::Receiver<Value>,
}

impl Watch {
    fn start(e: &Env) -> Watch {
        let mut child = e.spawn_dk(&e.root(), &["watch", "--machines"]);
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&l).unwrap());
            }
        });
        Watch { child, rx }
    }

    fn wait_for(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(v) if f(&v) => return v,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        panic!("timed out waiting for {what}");
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn work_on_another_machine_through_names_and_on() {
    let (laptop, server) = two();
    let app = server.project("app", &["repo"]);
    server.bot("po");

    // Made with --on, and named on the other machine only.
    let o = laptop.dk(&["--on", "server", "ws", "new", "fix", "--project", "app"]);
    assert!(
        o.ok().stdout.contains("created workspace fix@server in "),
        "{}",
        o.stdout
    );
    assert!(app.join("workspaces/fix").is_dir());
    fails_with(
        &laptop.dk(&["ws", "show", "fix"]),
        "no workspace fix in any project on laptop",
    );
    fails_with(
        &laptop.dk(&["ws", "show", "other@server"]),
        "no workspace other in any project on server",
    );
    laptop.dk(&["ws", "show", "fix@server"]).ok();

    // IDs, handles and addresses work as printed.
    let id = Env::id(
        laptop
            .dk(&[
                "session",
                "new",
                "fix@server",
                "--project",
                "app",
                "--prompt",
                "hello",
            ])
            .ok(),
    );
    let (own, m) = id.split_once('@').unwrap();
    assert_eq!(m, "server");
    laptop.dk(&["session", "wait", &id]).ok();
    let there = server.dk(&["session", "read", own]).ok().stdout.clone();
    assert!(!there.is_empty());
    assert_eq!(laptop.dk(&["session", "read", &id]).ok().stdout, there);
    let ls = laptop
        .dk(&["--on", "server", "session", "ls"])
        .ok()
        .stdout
        .clone();
    let handle = ls
        .split_whitespace()
        .find(|w| w.ends_with("@server") && own.starts_with(w.trim_end_matches("@server")))
        .unwrap_or_else(|| panic!("{ls}"));
    let show = laptop.dk(&["session", "show", handle]).ok().stdout.clone();
    assert!(
        show.contains(&id) && show.contains("workspace fix@server"),
        "{show}"
    );
    // A link without a person is the owner's there.
    let by = format!("started by  {}@server\n", common::me());
    assert!(show.contains(&by), "{show}");

    let sent = laptop.dk(&["send", "bot:po@server", "hello"]);
    assert!(
        sent.ok().stdout.trim().ends_with("@server"),
        "{}",
        sent.stdout
    );
    assert!(
        sent.stderr.contains("sent to bot:po@server"),
        "{}",
        sent.stderr
    );

    let stopped = laptop.dk(&["session", "stop", &id]);
    assert_eq!(stopped.ok().stdout.trim(), format!("stopped {handle}"));
    laptop
        .dk(&["ws", "rm", "fix@server", "--project", "app", "--force"])
        .ok();
    assert!(!app.join("workspaces/fix").exists());

    // This machine's own name is the same as none.
    laptop.bot("here");
    laptop.dk(&["bot", "start", "here@laptop"]).ok();
    laptop.dk(&["--on", "laptop", "bot", "ls"]).ok();
}

#[test]
fn what_does_not_reach_another_machine() {
    let (laptop, server) = two();
    let app = server.project("app", &[]);
    let clone = laptop.root().join("clone");
    std::fs::create_dir_all(&clone).unwrap();

    fails_with(&laptop.dk(&["--on", "box", "ws", "ls"]), "no machine box");
    fails_with(
        &laptop.dk(&["session", "stop", "abcd@box"]),
        "no machine box",
    );
    fails_with(
        &laptop.dk(&["ws", "show", "a@server", "--project", "app@box"]),
        "the arguments name different machines",
    );
    fails_with(
        &laptop.dk(&["--on", "server", "ws", "show", "a@laptop"]),
        "the arguments name different machines",
    );
    fails_with(
        &laptop.dk(&["--on", "server", "project", "add", "clone"]),
        "clone is relative; name the path on server",
    );
    // Nothing from the folder I am in, though a project of that path is there too.
    fails_with(
        &laptop.dk_in(&clone, &["--on", "server", "project", "show"]),
        "no project",
    );
    let o = laptop.dk(&["--on", "server", "project", "show", app.to_str().unwrap()]);
    o.ok();
    for args in [
        &["serve", "status"][..],
        &["machine", "ls"],
        &["session", "open", "abcd"],
        &["init"],
        &["debug", "paths"],
    ] {
        let mut a = vec!["--on", "server"];
        a.extend(args);
        fails_with(&laptop.dk(&a), "on server");
    }
    fails_with(
        &laptop.dk(&["session", "open", "abcd@server"]),
        "run dk session open abcd on server",
    );
    fails_with(
        &laptop.dk(&["--on", "server", "session", "show"]),
        "name the session on server",
    );

    // A request cannot stop the other daemon, be passed on, or say where it comes from.
    for op in ["stop", "link", "person_ls"] {
        let r = raw(&laptop, json!({"op": op, "on": "server"}));
        assert_eq!(r[0]["error"], "another machine cannot do this", "{r:?}");
    }
    server.dk(&["bot", "ls"]).ok();
}

#[test]
fn list_every_machine() {
    let (laptop, mut server) = two();
    let box_ = machine("box");
    entry(&laptop, "box", &box_);
    connected(&laptop, "box");
    laptop.bot("one");
    server.bot("two");
    box_.bot("three");
    let o = laptop.dk(&["--on", "all", "bot", "ls"]);
    let names: Vec<&str> = o
        .ok()
        .stdout
        .lines()
        .map(|l| l.split(' ').next().unwrap())
        .collect();
    // This one first, the others in the order of the configuration.
    assert_eq!(names, ["one@laptop", "two@server", "three@box"]);
    server.kill_serve();
    away(&laptop, "server");
    let o = laptop.dk(&["--on", "all", "bot", "ls"]);
    assert!(!o.ok().stdout.contains("two"), "{}", o.stdout);
    assert!(o.stderr.contains("server is away: "), "{}", o.stderr);
    fails_with(
        &laptop.dk(&["--on", "all", "ws", "new", "x"]),
        "--on all goes with",
    );
}

/// Who a request is from, on the machine that gets it.
#[test]
fn a_bot_is_named_with_its_machine() {
    let (laptop, server) = two();
    laptop.bot("po");
    server.project("app", &["repo"]);
    let po = Env::id(laptop.dk(&["bot", "start", "po"]).ok());
    let env = [("DOCKET_SESSION", po.as_str()), ("DOCKET_BOT_ID", "po")];
    let run = |args: &[&str]| laptop.dk_env(&laptop.root(), &env, args);
    run(&["--on", "server", "ws", "new", "w", "--project", "app"]).ok();
    let id = Env::id(
        run(&[
            "session",
            "new",
            "w@server",
            "--project",
            "app",
            "--prompt",
            "hello",
        ])
        .ok(),
    );
    let own = id.trim_end_matches("@server");
    let show = server.dk(&["session", "show", own]).ok().stdout.clone();
    assert!(show.contains("started by  bot:po@laptop"), "{show}");
    // Printed on the laptop, it is a bot here.
    let show = laptop.dk(&["session", "show", &id]).ok().stdout.clone();
    assert!(show.contains("started by  bot:po\n"), "{show}");

    server.dk(&["session", "wait", own]).ok();
    let log = server.dk(&["session", "export", own]).ok().stdout.clone();
    assert!(
        log.contains(&format!(
            "another agent, bot:po, session {po} on machine laptop, not from the user"
        )),
        "{log}"
    );
    assert!(log.contains("cannot receive replies"), "{log}");

    // Not before messages go both ways.
    for more in [&["--reply-to", "bot:po"][..], &["--follow"]] {
        let mut a = vec!["send", id.as_str(), "hello"];
        a.extend(more);
        fails_with(&run(&a), "across machines yet");
    }
    // A name the request claims for itself is not believed.
    let r = raw(
        &laptop,
        json!({"op": "ws_ls", "project": "app", "on": "server",
               "ctx": {"session": "feedfeedfeed"}}),
    );
    assert_eq!(
        r[0]["error"],
        "DOCKET_SESSION names no session: feedfeedfeed"
    );
}

/// What the machine that was dialled cannot do yet.
#[test]
fn the_way_back_is_closed() {
    let (laptop, server) = two();
    let m = state(&server, "laptop");
    assert_eq!(
        (&m["state"], &m["dialled_this"]),
        (&json!("connected"), &json!(true)),
        "{m}"
    );
    fails_with(
        &server.dk(&["--on", "laptop", "bot", "ls"]),
        "laptop is linked to this machine, but takes no requests from it yet",
    );
    drop(laptop);
}

#[test]
fn a_link_that_ends_and_comes_back() {
    let (laptop, mut server) = two();
    let app = server.project("app", &["repo"]);
    server.dk_in(&app, &["ws", "new", "w"]).ok();
    let id = Env::id(
        server
            .dk(&["session", "new", "w", "--project", app.to_str().unwrap()])
            .ok(),
    );
    let watch = Watch::start(&laptop);
    let has = |v: &Value| v["machine"] == "server" && v.to_string().contains(&id);
    let first = watch.wait_for("the snapshot of server", |v| {
        v["type"] == "snapshot" && has(v)
    });
    assert!(first["as_of"].is_null(), "{first}");
    // Events name their machine; those of this one do not.
    server.dk(&["notify", "from the server"]).ok();
    watch.wait_for("its event", |v| {
        v["type"] == "event"
            && v["machine"] == "server"
            && v.to_string().contains("from the server")
    });
    laptop.dk(&["notify", "from here"]).ok();
    let own = watch.wait_for("an event here", |v| {
        v["type"] == "event" && v.to_string().contains("from here")
    });
    assert!(own["machine"].is_null(), "{own}");

    // A request that waits there when the link ends.
    let waiting = laptop.spawn_dk_out(&laptop.root(), &["--on", "server", "session", "wait", &id]);
    laptop.dk(&["send", &format!("{id}@server"), "wait"]).ok();
    let waiting2 = laptop.spawn_dk_out(&laptop.root(), &["--on", "server", "watch"]);
    std::thread::sleep(Duration::from_millis(500));
    server.kill_serve();
    let _ = waiting.wait_with_output();
    let out: Out = waiting2.wait_with_output().unwrap().into();
    fails_with(
        &out,
        "lost the connection to server; the request may have run",
    );
    let line = watch.wait_for("server to be away", |v| {
        v["type"] == "machines" && v["machines"][1]["state"] == "away"
    });
    assert_eq!(line["machines"][0]["name"], "laptop");
    let old = watch.wait_for("its last snapshot", |v| !v["as_of"].is_null() && has(v));
    assert_eq!(old["type"], "snapshot");
    fails_with(
        &laptop.dk(&["--on", "server", "ws", "ls"]),
        "server is away: ",
    );
    drop(watch);

    // It outlives this daemon too.
    let mut laptop = laptop;
    laptop.kill_serve();
    laptop.start_serve();
    let watch = Watch::start(&laptop);
    watch.wait_for("the kept snapshot", |v| !v["as_of"].is_null() && has(v));

    server.start_serve();
    connected(&laptop, "server");
    watch.wait_for("a new snapshot", |v| {
        v["type"] == "snapshot" && v["as_of"].is_null() && has(v)
    });

    // Without `machines`, nothing about others.
    let plain = raw(&laptop, json!({"op": "machine_ls"}));
    assert_eq!(plain[0]["data"].as_array().unwrap().len(), 2);

    // Unlinked: its snapshot goes, and what runs there stays.
    laptop.dk(&["machine", "rm", "server"]).ok();
    laptop.until("server to be gone", || state(&laptop, "server").is_null());
    laptop.until("its snapshot to be gone", || {
        !laptop.root().join("state/machines/server.json").exists()
    });
    server.dk(&["session", "show", &id]).ok();
    fails_with(
        &laptop.dk(&["machine", "rm", "server"]),
        "no machine server",
    );
}

/// A `ws new` whose link is cut goes on there, and says here that it may have.
#[test]
fn a_link_cut_during_a_long_request() {
    let (laptop, server) = two();
    let app = server.project("app", &["repo"]);
    let toml = format!(
        "setup = \"touch {r}/started; while [ ! -e {r}/go ]; do sleep 0.1; done\"\n{}",
        std::fs::read_to_string(app.join("docket.toml")).unwrap(),
        r = server.root().display()
    );
    std::fs::write(app.join("docket.toml"), toml).unwrap();
    let new = laptop.spawn_dk_out(
        &laptop.root(),
        &["ws", "new", "w@server", "--project", "app"],
    );
    server.until("setup to run", || server.root().join("started").exists());
    laptop.dk(&["machine", "rm", "server"]).ok();
    let out: Out = new.wait_with_output().unwrap().into();
    fails_with(
        &out,
        "lost the connection to server; the request may have run",
    );
    std::fs::write(server.root().join("go"), "").unwrap();
    server.until("the workspace to be ready", || {
        let ls = server.dk_in(&app, &["ws", "ls"]).ok().stdout.clone();
        ls.contains(" active ")
    });
}

#[test]
fn links_that_are_refused() {
    let (laptop, server) = (machine("laptop"), machine("server"));
    // The machine itself, under another name.
    entry(&laptop, "me2", &laptop);
    assert_eq!(away(&laptop, "me2"), "that is this machine");
    entry(&laptop, "other", &server);
    assert_eq!(away(&laptop, "other"), "other calls itself server");
    let twin = machine("laptop");
    entry(&laptop, "twin", &twin);
    assert!(away(&laptop, "twin").starts_with("this machine is called laptop too"));
    // A name is set without a restart, and the link follows by itself.
    twin.dk(&["machine", "name", "twin"]).ok();
    assert_eq!(twin.dk(&["machine", "name"]).ok().stdout.trim(), "twin");
    connected(&laptop, "twin");
    fails_with(
        &twin.dk(&["machine", "name", "all"]),
        "a machine cannot be called all",
    );

    let hello = |version: u32, development: bool| json!({"name": "old", "id": "x", "version": version, "build": "b", "development": development});
    let answer = |name: &str, before: &str, line: &str| {
        let f = laptop.root().join(format!("{name}.sh"));
        std::fs::write(&f, format!("{before}\necho '{line}'\nsleep 1\n")).unwrap();
        laptop.append_config(&format!(
            "\n[machines.{name}]\nlink = [\"sh\", \"{}\"]\n",
            f.display()
        ));
        away(&laptop, name)
    };
    assert_eq!(
        answer(
            "newer",
            "echo Welcome",
            &format!("docket-link {}", hello(99, true))
        ),
        "old has link version 99, this docket 4; update docket on laptop"
    );
    assert_eq!(
        answer("older", "", &format!("docket-link {}", hello(0, true))),
        "old has link version 0, this docket 4; update docket on old"
    );
    assert_eq!(
        answer("installed", "", &format!("docket-link {}", hello(4, false))),
        "a development docket and an installed one do not link"
    );
    assert!(answer(
        "ancient",
        "",
        r#"{"ok": false, "error": "unknown request link"}"#
    )
    .contains("unknown request link"));
    assert!(answer("loud", "yes | head -c 70000", "x").contains("64 KB"));
    assert_eq!(
        answer("broken", "echo 'dk: no such thing' >&2; exit 1", ""),
        "no such thing"
    );
    laptop.append_config("\n[machines.none]\nlink = [\"/no/such/command\"]\n");
    assert!(away(&laptop, "none").starts_with("cannot run /no/such/command"));
    laptop.append_config("\n[machines.empty]\n");
    assert!(away(&laptop, "empty").contains("set either ssh or link"));
}

#[test]
fn two_machines_that_dial_each_other() {
    let (laptop, server) = two();
    entry(&server, "laptop", &laptop);
    connected(&server, "laptop");
    laptop.bot("one");
    server.bot("two");
    assert!(laptop
        .dk(&["--on", "server", "bot", "ls"])
        .ok()
        .stdout
        .contains("two@server"));
    assert!(server
        .dk(&["--on", "laptop", "bot", "ls"])
        .ok()
        .stdout
        .contains("one@laptop"));
}

/// `dk machine add` through a fake `ssh`, which runs its command here.
#[test]
fn add_a_machine_with_ssh() {
    let mut laptop = Env::serving();
    let server = machine("server");
    let bin = laptop.root().join("sshbin");
    std::fs::create_dir_all(&bin).unwrap();
    let ssh = bin.join("ssh");
    // The first dk is not on that machine's PATH.
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\necho \"$@\" >> \"{r}/ssh-args\"\n[ -e \"{r}/refuse\" ] && {{ echo 'Permission denied' >&2; exit 255; }}\n\
             for a; do p=$c; c=$a; done\n\
             [ \"$p\" = '~/.cargo/bin/dk' ] || exit 127\n\
             echo 'Last login: today'\nDOCKET_SOCKET=\"{s}/state/dk.sock\" exec \"{dk}\" __link\n",
            r = laptop.root().display(),
            s = server.root().display(),
            dk = server.bin.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = laptop.path_with(&bin);
    laptop.kill_serve();
    laptop.start_serve_with(&[("PATH", &path)]);
    let dk = |args: &[&str]| laptop.dk_env(Path::new("/"), &[("PATH", &path)], args);

    std::fs::write(laptop.root().join("refuse"), "").unwrap();
    let before = std::fs::read_to_string(laptop.config_path()).unwrap();
    fails_with(&dk(&["machine", "add", "me@server"]), "Permission denied");
    assert_eq!(
        std::fs::read_to_string(laptop.config_path()).unwrap(),
        before
    );
    std::fs::remove_file(laptop.root().join("refuse")).unwrap();
    fails_with(
        &dk(&["machine", "add", "--", "-oProxyCommand=x"]),
        "not an ssh destination",
    );

    let o = dk(&["machine", "add", "me@server"]);
    assert!(o.ok().stdout.starts_with("added server\n"), "{}", o.stdout);
    assert!(o.stdout.contains("connected"), "{}", o.stdout);
    let config = std::fs::read_to_string(laptop.config_path()).unwrap();
    assert!(
        config.contains("[machines.server]\nssh = \"me@server\"\ndk = \"~/.cargo/bin/dk\"\n"),
        "{config}"
    );
    let args = std::fs::read_to_string(laptop.root().join("ssh-args")).unwrap();
    assert_eq!(
        args.lines().last().unwrap(),
        "-T -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 me@server ~/.cargo/bin/dk __link"
    );
    fails_with(
        &dk(&["machine", "add", "me@server"]),
        "there is a machine server already",
    );
    server.bot("po");
    assert!(dk(&["--on", "server", "bot", "ls"])
        .ok()
        .stdout
        .contains("po@server"));
}

/// The far end does not start a daemon, and says that none runs.
#[test]
fn the_far_end_needs_a_daemon() {
    let e = Env::new();
    fails_with(&e.dk(&["__link"]), "dk serve is not running");
}

/// A stream that ends because the other side is done is not a lost connection.
#[test]
fn a_stream_that_ends_by_itself_is_no_lost_connection() {
    let (laptop, server) = two();
    server.project("app", &[]);
    let t = raw(
        &laptop,
        json!({"op": "term_new", "space": "project:app", "on": "server"}),
    );
    let id = t[0]["data"]["id"].as_str().unwrap().to_string();
    let mut s = UnixStream::connect(laptop.root().join("state/dk.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    for line in [
        json!({"op": "term_attach", "id": id, "on": "server"}),
        json!({"type": "input", "data": "exit 3\n"}),
    ] {
        s.write_all(format!("{line}\n").as_bytes()).unwrap();
    }
    let last: Value = BufReader::new(s)
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .last()
        .unwrap();
    assert_eq!((&last["type"], &last["code"]), (&json!("exit"), &json!(3)));
}

#[test]
fn a_group_on_another_machine() {
    let (laptop, server) = two();
    server.bot("po");
    laptop.bot("mine");
    laptop.dk(&["group", "new", "plan@server", "po"]).ok();
    assert!(laptop.dk(&["group", "ls"]).ok().stdout.is_empty());
    assert!(laptop
        .dk(&["--on", "all", "group", "ls"])
        .ok()
        .stdout
        .contains("plan@server"));
    let o = laptop.dk(&["send", "group:plan@server", "@po hello"]);
    assert!(
        o.ok()
            .stderr
            .contains("posted to group:plan@server as 1; woke po"),
        "{}",
        o.stderr
    );
    server.until("the wake", || {
        let v = server.dk(&["group", "show", "plan", "--json"]).ok().json();
        v["members"][0]["activity"] == "idle" && v["members"][0]["state"] == "active"
    });
    // Members are bots of its own machine.
    fails_with(
        &laptop.dk(&["group", "add", "plan@server", "mine@laptop"]),
        "different machines",
    );
    let id = Env::id(laptop.dk(&["bot", "start", "mine"]).ok());
    let o = laptop.dk_env(
        &laptop.root(),
        &[("DOCKET_SESSION", &id), ("DOCKET_BOT_ID", "mine")],
        &["send", "group:plan@server", "hi"],
    );
    fails_with(
        &o,
        "bot:mine@laptop is not in group plan: members are bots on this machine",
    );
}
