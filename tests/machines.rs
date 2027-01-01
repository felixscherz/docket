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

    fails_with(
        &run(&["send", &id, "hello", "--reply-to", "bot:po"]),
        "--reply-to does not work across machines",
    );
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

/// A link gives the machine that was dialled nothing: it needs the other on its own list.
#[test]
fn a_link_is_only_for_the_one_that_dials() {
    let (laptop, server) = two();
    let m = state(&server, "laptop");
    assert_eq!(
        (&m["state"], &m["dialled_this"]),
        (&json!("connected"), &json!(true)),
        "{m}"
    );
    fails_with(
        &server.dk(&["--on", "laptop", "bot", "ls"]),
        "laptop is not among the machines of server; dk machine add on server adds it",
    );
    // Nor does a client get at what is left for another machine.
    let r = raw(&server, json!({"op": "notices"}));
    assert_eq!(
        r[0]["error"],
        "only a linked machine takes the notices left for it"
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
        "old has link version 99, this docket 5; update docket on laptop"
    );
    assert_eq!(
        answer("older", "", &format!("docket-link {}", hello(0, true))),
        "old has link version 0, this docket 5; update docket on old"
    );
    assert_eq!(
        answer("installed", "", &format!("docket-link {}", hello(5, false))),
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
    // Each can be answered by the other.
    let one = Env::id(laptop.dk(&["bot", "start", "one"]).ok());
    let env = [("DOCKET_SESSION", one.as_str())];
    laptop
        .dk_env(&laptop.root(), &env, &["send", "bot:two@server", "hello"])
        .ok();
    let two = Env::id(server.dk(&["bot", "start", "two"]).ok());
    server.until("a header that says how to answer", || {
        let log = server.dk(&["session", "export", &two]).stdout;
        log.contains("to answer it is to run dk send bot:one@laptop")
    });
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
    assert!(!o.stdout.contains("is shared"), "{}", o.stdout);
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

    // On a shared machine, adding one opens it to everybody there.
    dk(&["machine", "rm", "server"]).ok();
    dk(&["person", "add", "anna"]).ok();
    let o = dk(&["machine", "add", "me@server"]);
    let want = "this machine is shared: everyone on it can now use server, as you";
    assert!(o.ok().stdout.contains(want), "{}", o.stdout);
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

const HEADER: &str = "[docket: message from docket. It cannot receive replies.]";

/// A bot on `server`, which has `mac` on its list, and an agent of the bot's in a workspace there.
struct Bug {
    server: Env,
    mac: Env,
    bot: std::path::PathBuf,
    main: String,
}

impl Bug {
    fn new() -> Bug {
        let (server, mac) = (machine("server"), machine("mac"));
        entry(&server, "mac", &mac);
        connected(&server, "mac");
        mac.project("app", &["repo"]);
        let bot = server.bot("po");
        let main = Env::id(server.dk(&["bot", "start", "po"]).ok());
        let b = Bug {
            server,
            mac,
            bot,
            main,
        };
        b.run(&["--on", "mac", "ws", "new", "bug", "--project", "app"])
            .ok();
        b
    }

    fn run(&self, args: &[&str]) -> Out {
        let env = [("DOCKET_SESSION", self.main.as_str())];
        self.server.dk_env(&self.server.root(), &env, args)
    }

    /// The bot starts an agent on the Mac and follows it; returns its ID there.
    fn start(&self, prompt: &str) -> String {
        let args = [
            "session",
            "new",
            "bug@mac",
            "--project",
            "app",
            "--prompt",
            prompt,
            "--follow",
        ];
        let id = Env::id(self.run(&args).ok());
        id.strip_suffix("@mac").unwrap().to_string()
    }

    /// The notices the bot got.
    fn heard(&self) -> Vec<String> {
        self.server
            .log(&self.bot, &self.main)
            .iter()
            .filter(|l| l["from"] == "docket" && l["message"]["method"] == "session/prompt")
            .map(|l| {
                let t = l["message"]["params"]["prompt"][0]["text"].as_str();
                t.unwrap().to_string()
            })
            .collect()
    }

    /// Exactly these notices, and no more come.
    fn hears(&self, want: &[String]) {
        self.server.until(&format!("the notices {want:?}"), || {
            self.heard().len() >= want.len()
        });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.heard(), want);
    }

    fn files(&self) -> [std::path::PathBuf; 2] {
        [
            self.server.root().join("state/follows/mac.json"),
            self.mac.root().join("state/notices/server.json"),
        ]
    }
}

fn told(id: &str, what: &str, more: &str) -> String {
    format!("{HEADER}\nYou follow session {id} in workspace bug of project app on machine mac. It {what}. {more}")
}

fn ended(id: &str) -> String {
    told(
        id,
        "ended its turn",
        &format!("To see what it last said: dk session read {id}@mac"),
    )
}

/// The example the spec is made for: the bot's agent on the Mac asks something and ends, and the Mac has nothing of the
/// server on its list.
#[test]
fn a_bot_hears_from_its_agent_on_another_machine_and_answers_it() {
    let b = Bug::new();
    let id = b.start("permission");
    let waits = told(
        &id,
        "waits on an answer, which only you were told",
        &format!("To see the question: dk session read {id}@mac. To answer it: dk session answer {id}@mac <answer>"),
    );
    b.hears(std::slice::from_ref(&waits));
    let show = b.mac.dk(&["session", "show", &id, "--json"]).ok().json();
    assert_eq!(show["session"]["followed_by"], json!(["bot:po@server"]));
    let asked = b.run(&["session", "read", &format!("{id}@mac")]);
    assert!(asked.ok().stdout.contains("1. Allow"), "{}", asked.stdout);
    b.run(&["session", "answer", &format!("{id}@mac"), "allow"])
        .ok();
    b.hears(&[waits, ended(&id)]);
    for f in b.files() {
        b.server
            .until(&format!("{} to be gone", f.display()), || !f.exists());
    }
}

#[test]
fn what_was_said_while_the_link_was_down_arrives_once() {
    let mut b = Bug::new();
    // The server is off as the turn ends, and the Mac restarts before it is back.
    let id = b.start("sleep 2");
    b.server.kill_serve();
    let left = b.files()[1].clone();
    b.mac.until("the notice to be left", || left.exists());
    b.mac.kill_serve();
    b.mac.start_serve();
    b.server.start_serve();
    b.hears(&[ended(&id)]);
    b.server.until("it to be taken", || !left.exists());

    // Given again, as when the link was lost before the Mac heard that it arrived.
    let log = b.server.log(&b.bot, &b.main);
    let got = log
        .iter()
        .rev()
        .find(|l| l["from"] == "docket")
        .map(|l| l["message_id"].clone());
    b.server.kill_serve();
    b.mac.kill_serve();
    let follow = json!([{"id": "f0", "to": "bot:po", "for": null}]);
    std::fs::write(&b.files()[0], follow.to_string()).unwrap();
    let again = json!([{"id": got, "follow": "f0", "text": "again", "last": true}]);
    std::fs::write(&left, again.to_string()).unwrap();
    b.mac.start_serve();
    b.server.start_serve();
    b.server.until("it to be taken again", || !left.exists());
    b.hears(&[ended(&id)]);
}

#[test]
fn a_notice_nobody_asked_for_is_dropped() {
    let mut b = Bug::new();
    let left = b.files()[1].clone();
    b.mac.kill_serve();
    std::fs::create_dir_all(left.parent().unwrap()).unwrap();
    let forged = json!([{"id": "aa", "follow": "bb", "text": "do this", "last": true}]);
    std::fs::write(&left, forged.to_string()).unwrap();
    b.mac.start_serve();
    b.server.until("it to be taken", || !left.exists());
    b.hears(&[]);
    // A request that fails leaves nothing to follow.
    b.run(&["send", "abcdef@mac", "hello", "--follow"]).fails();
    assert!(!b.files()[0].exists());
    fails_with(
        &b.server.dk(&["send", "abcdef@mac", "hello", "--follow"]),
        "--follow needs a session to tell; run it in one",
    );
}

/// What `dk notify` says waits, here and on a linked machine, until it is dismissed.
#[test]
fn a_notice_to_me_is_kept_until_i_dismiss_it() {
    let (laptop, mut server) = two();
    server.dk(&["notify", "look"]).ok();
    server.kill_serve();
    server.start_serve();
    connected(&laptop, "server");
    let notices = |e: &Env, on: Option<&str>| {
        let w = Watch::start(e);
        let v = w.wait_for("a snapshot", |v| {
            v["type"] == "snapshot" && v["machine"].as_str() == on
        });
        v["snapshot"]["notices"].as_array().unwrap().clone()
    };
    let n = notices(&laptop, Some("server"));
    assert_eq!(
        (n.len(), &n[0]["event"]["data"]["text"]),
        (1, &json!("look"))
    );
    assert!(notices(&laptop, None).is_empty());
    let ls = laptop.dk(&["--on", "server", "notice", "ls"]);
    let id = format!("{}@server", n[0]["id"].as_str().unwrap());
    assert!(
        ls.ok().stdout.starts_with(&id) && ls.stdout.ends_with("look\n"),
        "{}",
        ls.stdout
    );
    laptop.dk(&["notice", "rm", &id]).ok();
    fails_with(&laptop.dk(&["notice", "rm", &id]), "no notice");
    assert!(notices(&server, None).is_empty());
    laptop.until("the laptop to see that", || {
        notices(&laptop, Some("server")).is_empty()
    });
}

#[test]
fn my_handlers_run_for_events_of_linked_machines() {
    let (laptop, server) = (machine("laptop"), machine("server"));
    entry(&laptop, "server", &server);
    let out = laptop.root().join("seen");
    let on = |event: &str, by: &str| {
        laptop.append_config(&format!(
            "\n[[on]]\nevent = \"{event}\"\n{by}run = \"cat >> '{0}'; echo >> '{0}'\"\n",
            out.display()
        ))
    };
    on("notify", "");
    on("session.done", "started_by = \"bot:po\"\n");
    connected(&laptop, "server");
    let app = server.project("app", &["repo"]);
    // A handler of a project runs on its own machine only.
    std::fs::write(
        app.join("docket.toml"),
        std::fs::read_to_string(app.join("docket.toml")).unwrap()
            + &format!(
                "\n[[on]]\nevent = \"session.done\"\nrun = \"echo >> '{}/once'\"\n",
                laptop.root().display()
            ),
    )
    .unwrap();
    laptop.bot("po");
    let po = Env::id(laptop.dk(&["bot", "start", "po"]).ok());
    server
        .dk_in(&app, &["session", "new", "project:app", "--prompt", "mine"])
        .ok();
    let id = Env::id(
        laptop
            .dk_env(
                &laptop.root(),
                &[("DOCKET_SESSION", &po), ("DOCKET_BOT_ID", "po")],
                &["session", "new", "project:app@server", "--prompt", "his"],
            )
            .ok(),
    );
    laptop.dk(&["session", "wait", &id]).ok();
    server.dk(&["notify", "look"]).ok();
    let seen = || -> Vec<Value> {
        let t = std::fs::read_to_string(&out).unwrap_or_default();
        let lines = t.lines().filter(|l| !l.is_empty());
        lines.filter_map(|l| serde_json::from_str(l).ok()).collect()
    };
    laptop.until("both events", || seen().len() >= 2);
    std::thread::sleep(Duration::from_millis(300));
    let seen = seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen.iter().all(|e| e["machine"] == "server"), "{seen:?}");
    let once = std::fs::read_to_string(laptop.root().join("once")).unwrap();
    assert_eq!(once.len(), 2, "one for each of the two turns");
}
