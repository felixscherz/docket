//! Several people on one docket (docs/specs/identities.md): several daemons on one machine, linked as different people.

mod common;
use common::{Env, Out};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// A docket with a name and an owner of its own.
fn docket(name: &str, owner: &str) -> Env {
    let e = Env::serving();
    e.append_config(&format!(
        "\n[machine]\nname = \"{name}\"\nowner = \"{owner}\"\n"
    ));
    e
}

/// Link `e` to `to`, as one of the people there, or as nobody named.
fn link(e: &Env, name: &str, to: &Env, person: Option<&str>, more: &str) {
    let as_ = person.map_or(String::new(), |p| format!(", \"--as\", \"{p}\""));
    e.append_config(&format!(
        "\n[machines.{name}]\nlink = [\"env\", \"DOCKET_SOCKET={}\", \"{}\", \"__link\"{as_}]\n{more}",
        to.root().join("state/dk.sock").display(),
        to.bin.display()
    ));
}

fn state(e: &Env, name: &str) -> Value {
    let ls = e.dk(&["machine", "ls", "--json"]).ok().json();
    let mut all = ls.as_array().unwrap().iter();
    all.find(|m| m["name"] == name).cloned().unwrap_or_default()
}

fn connected(e: &Env, name: &str) {
    e.until(&format!("{name} to be linked"), || {
        state(e, name)["state"] == "connected"
    });
}

fn away(e: &Env, name: &str, reason: &str) {
    e.until(&format!("{name} to be away: {reason}"), || {
        let m = state(e, name);
        m["state"] == "away" && m["reason"].as_str().unwrap_or("").contains(reason)
    });
}

/// Felix's server with Anna on it, and the laptops of both.
struct Team {
    felix: Env,
    anna: Env,
    server: Env,
    app: PathBuf,
}

fn team() -> Team {
    let server = docket("server", "felix");
    server.capture_events();
    server.dk(&["person", "add", "anna"]).ok();
    let felix = docket("felix-laptop", "felix");
    let anna = docket("anna-laptop", "anna");
    link(&felix, "server", &server, None, "");
    link(&anna, "server", &server, Some("anna"), "");
    connected(&felix, "server");
    connected(&anna, "server");
    let app = server.project("app", &["repo"]);
    Team {
        felix,
        anna,
        server,
        app,
    }
}

fn raw(e: &Env, req: Value) -> Value {
    let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    s.write_all(format!("{req}\n").as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let last = BufReader::new(s).lines().last().unwrap().unwrap();
    serde_json::from_str(&last).unwrap()
}

fn fails_with(o: &Out, text: &str) {
    o.fails();
    assert!(o.stderr.contains(text), "{text:?} not in: {}", o.stderr);
}

fn workspace(app: &Path, slug: &str) -> toml::Value {
    let f = app
        .join("workspaces")
        .join(slug)
        .join(".docket/workspace.toml");
    let text = std::fs::read_to_string(f).unwrap_or_else(|x| panic!("{slug}: {x}"));
    toml::from_str(&text).unwrap()
}

/// Who made something, and whom it is for.
fn by_for(t: &toml::Value, by: &str) -> (String, Option<String>) {
    let text = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
    (text(by).unwrap(), text("for"))
}

fn pair(by: &str, whom: Option<&str>) -> (String, Option<String>) {
    (by.into(), whom.map(str::to_string))
}

fn sessions(space: &Path) -> Vec<String> {
    let dir = std::fs::read_dir(space.join(".docket/sessions"));
    let files = dir.into_iter().flatten().flatten().map(|f| f.path());
    files
        .filter(|f| f.extension().is_some_and(|x| x == "toml"))
        .map(|f| f.file_stem().unwrap().to_string_lossy().to_string())
        .collect()
}

fn text(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[test]
fn a_docket_with_only_its_owner_needs_no_setup() {
    let e = Env::serving();
    let p = e.project("app", &["repo"]);
    let ls = e.dk(&["person", "ls"]).ok().stdout.clone();
    assert!(ls.starts_with(&common::owner()), "{ls}");
    assert_eq!(ls.lines().count(), 1, "{ls}");
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let me = common::owner();
    assert_eq!(
        by_for(&workspace(&p, "w"), "created_by"),
        pair(&common::me(), Some(&me))
    );
    // Another name holds from then on; the record keeps the old one.
    e.dk(&["person", "owner", "felix"]).ok();
    assert_eq!(e.dk(&["person", "owner"]).ok().stdout.trim(), "felix");
    e.dk_in(&p, &["ws", "new", "x"]).ok();
    assert_eq!(
        by_for(&workspace(&p, "x"), "created_by"),
        pair("user:felix", Some("felix"))
    );
    assert_eq!(
        by_for(&workspace(&p, "w"), "created_by"),
        pair(&common::me(), Some(&me))
    );
}

#[test]
fn the_people_of_a_docket() {
    let e = docket("server", "felix");
    for (name, why) in [
        ("all", "a person cannot be called all"),
        ("nobody", "a person cannot be called nobody"),
        ("Anna B", "person's name"),
        ("felix", "felix"),
    ] {
        fails_with(&e.dk(&["person", "add", name]), why);
    }
    e.append_config("\n[people.ben]\nname = \"Ben B.\"\n");
    e.dk(&["person", "add", "anna"]).ok();
    fails_with(&e.dk(&["person", "add", "anna"]), "anna");
    let ls = e.dk(&["person", "ls"]).ok().stdout.clone();
    let names: Vec<&str> = ls
        .lines()
        .map(|l| l.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(names, ["felix", "anna", "ben"], "{ls}");
    assert!(ls.contains("Ben B."), "{ls}");
    fails_with(&e.dk(&["person", "rm", "felix"]), "owner");
    fails_with(&e.dk(&["person", "rm", "carl"]), "no person carl");
    e.dk(&["person", "rm", "anna"]).ok();
    assert!(!e.dk(&["person", "ls"]).ok().stdout.contains("anna"));
}

#[test]
fn the_line_for_authorized_keys() {
    let e = docket("server", "felix");
    let key = e.root().join("anna.pub");
    std::fs::write(
        &key,
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6 anna@laptop\n",
    )
    .unwrap();
    let o = e.dk(&["person", "add", "anna", "--key", key.to_str().unwrap()]);
    let line = format!(
        "command=\"{} __link --as anna\",restrict ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6 anna@laptop",
        e.root().join("state/bin/dk").display()
    );
    assert!(o.ok().stdout.contains(&line), "{}", o.stdout);
    // A second machine of the same person.
    let o = e.dk(&["person", "add", "anna", "--key", key.to_str().unwrap()]);
    assert!(o.ok().stdout.contains(&line), "{}", o.stdout);
    assert!(!e.root().join("home/.ssh").exists());
    // A private key, and two keys.
    std::fs::write(
        &key,
        "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    let o = e.dk(&["person", "add", "ben", "--key", key.to_str().unwrap()]);
    fails_with(&o, "not one public key");
    assert!(!e.dk(&["person", "ls"]).ok().stdout.contains("ben"));
}

#[test]
fn everything_over_a_link_is_for_its_person() {
    let t = team();
    let ls = t.anna.dk(&["machine", "ls"]).ok().stdout.clone();
    assert!(ls.contains("as anna"), "{ls}");
    let ls = t.server.dk(&["person", "ls"]).ok().stdout.clone();
    assert!(ls.contains("linked from anna-laptop"), "{ls}");

    let new = |e: &Env, slug: &str| {
        let at = format!("{slug}@server");
        e.dk(&["ws", "new", &at, "--project", "app"]).ok();
    };
    new(&t.anna, "a");
    new(&t.felix, "f");
    let made = |slug: &str| by_for(&workspace(&t.app, slug), "created_by");
    assert_eq!(made("a"), pair("user:anna", Some("anna")));
    assert_eq!(made("f"), pair("user:felix", Some("felix")));

    // Whatever the request says.
    let r = raw(
        &t.anna,
        json!({"op": "ws_new", "slug": "s", "project": "app", "on": "server",
               "ctx": {"caller": "user:felix", "for": "felix"}}),
    );
    assert_eq!(r["type"], "result", "{r}");
    assert_eq!(made("s"), pair("user:anna", Some("anna")));

    // Each sees both, and can ask for their own.
    let ls = |e: &Env, more: &[&str]| {
        let mut a = vec!["--on", "server", "ws", "ls"];
        a.extend(more);
        let o = e.dk(&a).ok().stdout.clone();
        ["a", "f", "s"]
            .into_iter()
            .filter(|s| o.contains(&format!("  {s}@server ")))
            .collect::<String>()
    };
    assert_eq!(ls(&t.anna, &[]), "afs");
    assert_eq!(ls(&t.anna, &["--for", "anna"]), "as");
    assert_eq!(ls(&t.felix, &["--for", "felix"]), "f");

    let id = Env::id(
        t.anna
            .dk(&["session", "new", "f@server", "--project", "app"])
            .ok(),
    );
    let f = t.app.join("workspaces/f");
    let own = id.trim_end_matches("@server");
    assert_eq!(
        by_for(&t.server.record(&f, own), "started_by"),
        pair("user:anna", Some("anna"))
    );
    let has = |whom: &str| {
        let o = t
            .anna
            .dk(&["--on", "server", "session", "ls", "--for", whom]);
        o.ok().stdout.contains("user:anna")
    };
    assert!(has("anna") && !has("felix"));

    // Who is here is not decided from elsewhere.
    fails_with(
        &t.anna.dk(&["--on", "server", "person", "add", "carl"]),
        "server",
    );
    for op in [
        json!({"op": "person_add", "name": "carl", "on": "server"}),
        json!({"op": "person_rm", "name": "felix", "on": "server"}),
        json!({"op": "person_owner", "name": "anna", "on": "server"}),
    ] {
        let r = raw(&t.anna, op);
        assert_eq!(r["error"], "another machine cannot do this", "{r}");
    }
}

#[test]
fn no_link_for_somebody_unknown_and_none_after_a_person_is_removed() {
    let mut t = team();
    let carl = docket("carl-laptop", "carl");
    link(&carl, "server", &t.server, Some("carl"), "");
    away(&carl, "server", "no person carl on server");

    t.anna
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    t.server.dk(&["person", "rm", "anna"]).ok();
    away(&t.anna, "server", "no person anna on server");
    // Her work stays, and is everyone's.
    assert_eq!(
        by_for(&workspace(&t.app, "a"), "created_by"),
        pair("user:anna", Some("anna"))
    );
    // The other link is there again, and the docket no longer shared.
    t.felix.until("felix to be linked again", || {
        let m = state(&t.felix, "server");
        m["state"] == "connected" && m["shared"] == false
    });
    // Without a restart, and after one.
    t.server.dk(&["person", "add", "anna"]).ok();
    connected(&t.anna, "server");
    t.server.kill_serve();
    t.server.start_serve();
    connected(&t.anna, "server");
}

/// A shared bot works for whoever wrote to it, and so does what it starts.
#[test]
fn a_shared_bot_works_for_who_asks() {
    let t = team();
    let bot = t.server.bot("po");
    let start = |slug: &str| {
        format!(
            "sh {} ws new {slug} --project {p} && {} session new {slug} --project {p}",
            t.server.bin.display(),
            t.server.bin.display(),
            p = t.app.display()
        )
    };
    // One right after the other: the second waits for the first's turn.
    t.anna.dk(&["send", "bot:po@server", &start("a")]).ok();
    t.felix.dk(&["send", "bot:po@server", &start("f")]).ok();
    let of = |slug: &str| t.app.join("workspaces").join(slug);
    let agent = |slug: &str| {
        t.server.until(&format!("the agent of {slug}"), || {
            sessions(&of(slug)).len() == 1
        });
        sessions(&of(slug)).remove(0)
    };
    for (slug, who) in [("a", "anna"), ("f", "felix")] {
        let id = agent(slug);
        assert_eq!(
            by_for(&workspace(&t.app, slug), "created_by"),
            pair("bot:po", Some(who))
        );
        assert_eq!(
            by_for(&t.server.record(&of(slug), &id), "started_by"),
            pair("bot:po", Some(who))
        );
    }

    // Both report, in the other order, and what the bot does then is for the one the report is about.
    let main = text(&bot.join(".docket/main")).trim().to_string();
    let report = |slug: &str, next: &str| {
        let id = agent(slug);
        let env = [("DOCKET_SESSION", id.as_str())];
        let o = t
            .server
            .dk_env(&of(slug), &env, &["send", "bot:po", &start(next)]);
        o.ok();
    };
    report("f", "f2");
    report("a", "a2");
    for (slug, who) in [("f2", "felix"), ("a2", "anna")] {
        agent(slug);
        assert_eq!(
            by_for(&workspace(&t.app, slug), "created_by"),
            pair("bot:po", Some(who))
        );
    }
    let whom: Vec<Value> = t
        .server
        .log(&bot, &main)
        .iter()
        .filter(|l| !l["message_id"].is_null())
        .map(|l| l["for"].clone())
        .collect();
    assert_eq!(whom, ["anna", "felix", "felix", "anna"]);

    // Somebody goes on with another one's session: its turns are for them, and the session stays who it was for.
    let id = agent("a");
    let at = format!("{id}@server");
    t.felix.dk(&["send", &at, "permission"]).ok();
    let ev = t.server.wait_event("the question", |v| {
        v["event"] == "session.waiting" && v["session"]["id"] == id.as_str()
    });
    assert_eq!(
        (&ev["for"], &ev["session"]["for"]),
        (&json!("felix"), &json!("anna"))
    );
}

#[test]
fn messages_of_two_people_wait_through_a_restart() {
    let mut t = team();
    let bot = t.server.bot("po");
    let id = Env::id(t.server.dk(&["bot", "start", "po"]).ok());
    t.server.dk(&["send", "bot:po", "sleep 30"]).ok();
    t.server.until("the turn", || {
        t.server.dk(&["session", "ls"]).stdout.contains("working")
    });
    t.anna.dk(&["send", "bot:po@server", "from anna"]).ok();
    t.felix.dk(&["send", "bot:po@server", "from felix"]).ok();
    t.server.kill_serve();
    t.server.start_serve();
    let whom = || -> Vec<(String, Value)> {
        t.server
            .log(&bot, &id)
            .iter()
            .filter(|l| !l["message_id"].is_null())
            .map(|l| {
                let text = &l["message"]["params"]["prompt"][0]["text"];
                (text.as_str().unwrap_or("").to_string(), l["for"].clone())
            })
            .filter(|(t, _)| t.ends_with("\nfrom anna") || t.ends_with("\nfrom felix"))
            .collect()
    };
    t.server
        .until("the messages to be delivered", || whom().len() == 2);
    assert_eq!(whom()[0].1, "anna");
    assert_eq!(whom()[1].1, "felix");
}

#[test]
fn a_name_belongs_to_the_first_laptop_that_has_it() {
    let server = docket("server", "felix");
    server.dk(&["person", "add", "anna"]).ok();
    let mut first = docket("laptop", "felix");
    let second = docket("laptop", "anna");
    link(&first, "server", &server, None, "");
    connected(&first, "server");
    // Also while the first is away.
    first.kill_serve();
    link(&second, "server", &server, Some("anna"), "");
    away(
        &second,
        "server",
        "laptop is the name of another machine here; rename this one with dk machine name",
    );
    // Freed by hand, it is the other one's.
    server.dk(&["machine", "rm", "laptop"]).ok();
    connected(&second, "server");
    first.start_serve();
    away(
        &first,
        "server",
        "laptop is the name of another machine here",
    );
    first.dk(&["machine", "name", "tower"]).ok();
    connected(&first, "server");
    fails_with(&server.dk(&["machine", "rm", "box"]), "no machine box");
}

#[test]
fn a_shared_server_reaches_no_laptop() {
    let server = docket("server", "felix");
    let laptop = docket("laptop", "felix");
    link(&laptop, "server", &server, None, "");
    connected(&laptop, "server");
    let back = || {
        let o = server.dk(&["--on", "laptop", "bot", "ls"]);
        fails_with(&o, "laptop is not among the machines of server");
    };
    back();
    // It becomes shared while linked.
    server.dk(&["person", "add", "anna"]).ok();
    laptop.until("the laptop to hear of it", || {
        let m = state(&laptop, "server");
        m["state"] == "connected" && m["shared"] == true
    });
    back();
}

#[test]
fn terminals_setups_and_hooks_are_for_a_person() {
    let t = team();
    let toml = t.app.join("docket.toml");
    let out = t.server.root().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let show = |f: &str| {
        format!(
            "echo $DOCKET_FOR > {}/{f}; {} notify from-{f}",
            out.display(),
            t.server.bin.display()
        )
    };
    let before = text(&toml);
    let more = format!(
        "\n[[on]]\nevent = \"workspace.created\"\nrun = \"{}\"\n\n[[before_delete]]\nrun = \"{}\"\n",
        show("handler"),
        show("hook")
    );
    std::fs::write(
        &toml,
        format!("setup = \"{}\"\n{before}{more}", show("setup")),
    )
    .unwrap();
    t.anna
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    let said = |f: &str| {
        let ev = t.server.wait_event(f, |v| {
            v["event"] == "notify" && v["data"]["text"] == format!("from-{f}")
        });
        (text(&out.join(f)).trim().to_string(), ev["for"].clone())
    };
    assert_eq!(said("setup"), ("anna".into(), json!("anna")));
    // A handler reacts for nobody in particular.
    assert_eq!(said("handler"), (String::new(), Value::Null));

    // A terminal is Anna's, for `dk` in it too.
    let term = raw(
        &t.anna,
        json!({"op": "term_new", "space": "a", "project": "app", "on": "server"}),
    );
    let id = term["data"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{term}"));
    let mut s = UnixStream::connect(t.server.root().join("state/dk.sock")).unwrap();
    for line in [
        json!({"op": "term_attach", "id": id.trim_end_matches("@server")}),
        json!({"type": "input", "data": format!("{}; {} ws new b\n", show("term"), t.server.bin.display())}),
    ] {
        s.write_all(format!("{line}\n").as_bytes()).unwrap();
    }
    assert_eq!(said("term"), ("anna".into(), json!("anna")));
    t.server.until("the workspace", || {
        t.app.join("workspaces/b/.docket/workspace.toml").exists()
    });
    assert_eq!(
        by_for(&workspace(&t.app, "b"), "created_by"),
        pair("user:anna", Some("anna"))
    );

    // A hook is for whom its workspace is, whoever deletes it.
    let rm = [
        "ws",
        "rm",
        "a@server",
        "--project",
        "app",
        "--force",
        "--theirs",
    ];
    t.felix.dk(&rm).ok();
    assert_eq!(said("hook"), ("anna".into(), json!("anna")));
}

#[test]
fn the_page_gets_everybodys_names() {
    let t = team();
    t.anna
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    let first = |e: &Env, on: bool| {
        let mut req = json!({"op": "watch"});
        if on {
            req["on"] = json!("server");
        }
        let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
        s.write_all(format!("{req}\n").as_bytes()).unwrap();
        BufReader::new(s)
            .lines()
            .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
            .find(|l| l["type"] == "snapshot")
            .unwrap()["snapshot"]
            .clone()
    };
    let there = first(&t.anna, true);
    assert_eq!(there["you"], "anna");
    let names: Vec<&str> = there["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["felix", "anna"]);
    assert_eq!(there["projects"][0]["workspaces"][0]["for"], "anna");
    assert_eq!(first(&t.felix, true)["you"], "felix");
    let own = first(&t.anna, false);
    assert_eq!(own["you"], "anna");
    assert_eq!(own["people"].as_array().unwrap().len(), 1);
}

#[test]
fn a_handler_names_the_people_it_is_for() {
    let e = docket("server", "felix");
    let p = e.project("app", &["repo"]);
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let seen = e.root().join("seen");
    let on = |by: &str, tag: &str| {
        e.append_config(&format!(
            "\n[[on]]\nevent = \"session.started\"\nstarted_by = {by} # kept\nrun = \"echo {tag} >> '{}'\"\n",
            seen.display()
        ));
    };
    on("\"user:felix\"", "one");
    on("[\"bot:po\", \"user:felix\", \"user:fscherz\"]", "list");
    on("\"user:anna\"", "other");
    let started = |n: usize| {
        e.dk_in(&p, &["session", "new", "w"]).ok();
        e.until("the handlers", || text(&seen).lines().count() == n);
        let all = text(&seen);
        assert_eq!(all.matches("one").count(), n / 2, "{all}");
        assert_eq!(all.matches("list").count(), n / 2, "{all}");
    };
    started(2);
    // Another name for the owner is taken over, so that notifications do not stop.
    e.dk(&["person", "owner", "fw"]).ok();
    let config = text(&e.config_path());
    assert!(
        config.contains("started_by = \"user:fw\" # kept"),
        "{config}"
    );
    assert!(
        config.contains("[\"bot:po\", \"user:fw\", \"user:fscherz\"] # kept"),
        "{config}"
    );
    started(4);
}

/// `me` has no way over: the docket starts, shows its records, and names what has to change.
#[test]
fn records_and_handlers_from_before() {
    let mut e = Env::serving();
    let p = e.project("app", &["repo"]);
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let id = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    let w = p.join("workspaces/w");
    e.kill_serve();
    let me = common::me();
    let whom = format!("for = \"{}\"\n", common::owner());
    for f in [
        w.join(".docket/workspace.toml"),
        w.join(format!(".docket/sessions/{id}.toml")),
    ] {
        let old = text(&f).replace(&me, "me").replace(&whom, "");
        assert!(old.contains("\"me\"") && !old.contains("for ="), "{old}");
        std::fs::write(&f, old).unwrap();
    }
    e.append_config("\n[[on]]\nevent = \"notify\"\nstarted_by = \"me\"\nrun = \"true\"\n");
    e.start_serve();
    let ls = e.dk_in(&p, &["ws", "ls"]).ok().stdout.clone();
    assert!(ls.contains("  w ") && ls.contains(" me "), "{ls}");
    let show = e.dk(&["session", "show", &id]).ok().stdout.clone();
    assert!(show.contains("started by  me\n"), "{show}");
    let log = text(&e.root().join("state/serve.log"));
    assert!(log.contains(&format!("write \"{me}\"")), "{log}");
    // It still is a docket one can use.
    e.dk(&["send", &id, "hello"]).ok();
}

/// The line that `dk person add` prints, in front of a real `sshd` where there is one.
#[test]
fn sshd_ties_a_key_to_its_person() {
    let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"];
    let Some(sshd) = sshd.into_iter().find(|p| Path::new(p).exists()) else {
        eprintln!("no sshd here");
        return;
    };
    let run = |c: &mut std::process::Command| {
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let server = docket("server", "felix");
    server.project("app", &["repo"]);
    let dir = server.root().join("ssh");
    std::fs::create_dir_all(&dir).unwrap();
    for k in ["host", "anna"] {
        run(std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(dir.join(k)));
    }
    let key = dir.join("anna.pub");
    let o = server.dk(&["person", "add", "anna", "--key", key.to_str().unwrap()]);
    let line = o.ok().stdout.lines().last().unwrap().to_string();
    assert!(line.starts_with("command="), "{line}");
    std::fs::write(dir.join("authorized_keys"), line + "\n").unwrap();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let d = dir.display();
    std::fs::write(
        dir.join("config"),
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/authorized_keys\n\
             StrictModes no\nUsePAM no\nPasswordAuthentication no\nPidFile none\nSetEnv DOCKET_SOCKET={}\n",
            server.root().join("state/dk.sock").display()
        ),
    )
    .unwrap();
    // One that cannot run at all, as without the folder that it wants when started by root, says nothing about docket.
    let check = std::process::Command::new(sshd)
        .args(["-t", "-f"])
        .arg(dir.join("config"))
        .output()
        .unwrap();
    if !check.status.success() {
        let why = String::from_utf8_lossy(&check.stderr).to_string();
        eprintln!("sshd cannot run here: {why}");
        return;
    }
    // Killed when the test ends, however it does.
    struct Sshd(std::process::Child);
    impl Drop for Sshd {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _sshd = Sshd(
        std::process::Command::new(sshd)
            .args(["-D", "-q", "-f"])
            .arg(dir.join("config"))
            .spawn()
            .unwrap(),
    );
    server.until("sshd", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });

    // What the laptop asks sshd to run, and as whom, does not matter.
    let laptop = docket("laptop", "anna");
    let user = run(std::process::Command::new("id").arg("-un"));
    laptop.append_config(&format!(
        "\n[machines.server]\nlink = [\"ssh\", \"-T\", \"-F\", \"none\", \"-i\", \"{d}/anna\", \"-p\", \"{port}\", \
         \"-o\", \"IdentitiesOnly=yes\", \"-o\", \"IdentityAgent=none\", \"-o\", \"StrictHostKeyChecking=no\", \
         \"-o\", \"UserKnownHostsFile=/dev/null\", \"-o\", \"LogLevel=ERROR\", \"{user}@127.0.0.1\", \
         \"dk __link --as felix\"]\n"
    ));
    connected(&laptop, "server");
    assert_eq!(state(&laptop, "server")["you"], "anna");
    laptop
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    let app = server.root().join("app");
    assert_eq!(
        by_for(&workspace(&app, "a"), "created_by"),
        pair("user:anna", Some("anna"))
    );
}

/// What an agent got, one text per prompt.
fn prompts(e: &Env, space: &Path, id: &str) -> Vec<String> {
    let log = e.log(space, id);
    let own = log
        .iter()
        .filter(|l| l["dir"] == "out" && l["message"]["method"] == "session/prompt");
    own.map(|l| {
        let t = &l["message"]["params"]["prompt"][0]["text"];
        t.as_str().unwrap().to_string()
    })
    .collect()
}

#[test]
fn an_agent_is_told_which_person_speaks() {
    let t = team();
    let bot = t.server.bot("po");
    let send = |e: &Env, to: &str, text: &str, more: &[&str]| {
        let to = format!("{to}@server");
        let mut a = vec!["send", &to, text];
        a.extend(more);
        e.dk(&a).ok();
    };
    // In a bot, everybody; a command of the harness stays one.
    send(&t.anna, "bot:po", "one", &[]);
    send(&t.felix, "bot:po", "two\nlines", &[]);
    send(&t.anna, "bot:po", "/compact", &[]);
    let reply = ["send", "bot:po", "three", "--reply-to", "bot:po"];
    t.server.dk(&reply).ok();
    let main = text(&bot.join(".docket/main")).trim().to_string();
    let line = |who: &str| {
        format!("[docket: message from {who}, a user. To answer, reply in this chat.]\n")
    };
    let want = [
        line("anna") + "one",
        line("felix") + "two\nlines",
        "/compact".into(),
        "[docket: message from felix, a user. To reply: dk send bot:po \"<text>\"]\nthree".into(),
    ];
    t.server.until("the prompts", || {
        prompts(&t.server, &bot, &main).len() == want.len()
    });
    assert_eq!(prompts(&t.server, &bot, &main), want);
    let log = t.server.log(&bot, &main);
    let headers: Vec<&Value> = log
        .iter()
        .filter(|l| !l["message_id"].is_null())
        .map(|l| &l["header"])
        .collect();
    assert_eq!(headers, [true, true, false, true]);

    // Elsewhere, only who the session is not for: typed in a chat or sent.
    t.anna
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    let a = t.app.join("workspaces/a");
    let new = ["session", "new", "a@server", "--project", "app"];
    let id = Env::id(t.anna.dk(&new).ok());
    let own = id.trim_end_matches("@server");
    let count = std::cell::Cell::new(0);
    let next = || {
        count.set(count.get() + 1);
        t.server.until("the next prompt", || {
            prompts(&t.server, &a, own).len() == count.get()
        });
        prompts(&t.server, &a, own).pop().unwrap()
    };
    send(&t.anna, own, "hers", &[]);
    assert_eq!(next(), "hers");
    send(&t.felix, own, "his", &[]);
    assert_eq!(next(), line("felix") + "his");
    let typed = |e: &Env, blocks: Value| {
        let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .unwrap();
        let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
        let mut say = |v: Value| s.write_all(format!("{v}\n").as_bytes()).unwrap();
        let mut until = |f: &dyn Fn(&Value) -> bool| loop {
            let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            if f(&v) {
                return;
            }
        };
        say(json!({"op": "attach", "id": own, "on": "server"}));
        until(&|v| v["type"] == "attached");
        say(json!({"op": "prompt", "pid": 1, "blocks": blocks}));
        until(&|v| v["type"] == "end");
    };
    typed(&t.anna, json!([{"type": "text", "text": "typed"}]));
    assert_eq!(next(), "typed");
    typed(
        &t.felix,
        json!([{"type": "text", "text": "typed"}, {"type": "text", "text": "more"}]),
    );
    assert_eq!(next(), line("felix") + "typed");
    typed(&t.felix, json!([{"type": "text", "text": "/compact"}]));
    assert_eq!(next(), "/compact");

    // Another agent says whom it works for: here Felix, who wrote to it last.
    let env = [("DOCKET_SESSION", own)];
    t.server
        .dk_env(&a, &env, &["send", "bot:po", "a report"])
        .ok();
    t.server.until("the report", || {
        prompts(&t.server, &bot, &main).len() == want.len() + 1
    });
    let last = prompts(&t.server, &bot, &main).pop().unwrap();
    assert!(
        last.contains("of project app, working for felix, not from the user."),
        "{last}"
    );
}

#[test]
fn with_one_person_agents_are_told_nothing_new() {
    let e = docket("server", "felix");
    let bot = e.bot("po");
    e.dk(&["send", "bot:po", "one"]).ok();
    let main = text(&bot.join(".docket/main")).trim().to_string();
    let other = Env::id(e.dk(&["session", "new", "bot:po"]).ok());
    let env = [("DOCKET_SESSION", other.as_str()), ("DOCKET_BOT_ID", "po")];
    e.dk_env(&bot, &env, &["send", "bot:po", "two"]).ok();
    e.until("both", || prompts(&e, &bot, &main).len() == 2);
    let got = prompts(&e, &bot, &main);
    assert_eq!(got[0], "one");
    assert!(!got[1].contains("working for"), "{}", got[1]);
}

#[test]
fn what_waits_is_for_whom_the_turn_is() {
    let t = team();
    t.anna
        .dk(&["ws", "new", "a@server", "--project", "app"])
        .ok();
    let a = t.app.join("workspaces/a");
    let new = ["session", "new", "a@server", "--project", "app"];
    let id = Env::id(t.anna.dk(&new).ok());
    let own = id.trim_end_matches("@server");
    let waits_for = || {
        let mut s = UnixStream::connect(t.server.root().join("state/dk.sock")).unwrap();
        s.write_all(b"{\"op\": \"watch\"}\n").unwrap();
        let first = BufReader::new(s).lines().next().unwrap().unwrap();
        let v: Value = serde_json::from_str(&first).unwrap();
        v["snapshot"]["projects"][0]["workspaces"][0]["sessions"][0]["request"].clone()
    };
    t.felix.dk(&["send", &id, "permission"]).ok();
    t.server.until("the question", || !waits_for().is_null());
    assert_eq!(waits_for()["for"], "felix");
    // Anybody can answer; the log says who did.
    t.anna.dk(&["session", "answer", &id, "1"]).ok();
    let answer = || {
        let log = t.server.log(&a, own);
        log.into_iter()
            .find(|l| l["dir"] == "out" && !l["message"]["result"]["outcome"].is_null())
    };
    t.server.until("the answer", || answer().is_some());
    assert_eq!(answer().unwrap()["by"], "user:anna");
}

#[test]
fn notify_tells_whom_the_caller_works_for_or_somebody_named() {
    let t = team();
    let on = ["--on", "server", "notify"];
    let say = |more: &[&str]| {
        let mut a = on.to_vec();
        a.extend(more);
        t.anna.dk(&a)
    };
    say(&["own"]).ok();
    say(&["--to", "felix", "named"]).ok();
    say(&["--to", "all", "everyone"]).ok();
    fails_with(&say(&["--to", "carl", "x"]), "no person carl on server");
    for (text, whom) in [
        ("own", json!("anna")),
        ("named", json!("felix")),
        ("everyone", Value::Null),
    ] {
        let ev = t.server.wait_event(text, |v| v["data"]["text"] == text);
        assert_eq!(ev["for"], whom, "{text}");
        assert_eq!(ev["data"]["from"], "user:anna");
    }
}

#[test]
fn what_is_for_somebody_else_ends_only_when_i_say_so() {
    let t = team();
    let new = |slug: &str| {
        let at = format!("{slug}@server");
        t.anna.dk(&["ws", "new", &at, "--project", "app"]).ok();
        Env::id(t.anna.dk(&["session", "new", &at, "--project", "app"]).ok())
    };
    let (id, own) = (new("a"), new("b"));
    let short = &id[..4];
    fails_with(
        &t.felix.dk(&["session", "stop", &id]),
        &format!("{short} is anna's; --theirs stops it anyway"),
    );
    let rm = ["ws", "rm", "a@server", "--project", "app"];
    fails_with(&t.felix.dk(&rm), "a is anna's; --theirs deletes it anyway");
    // By its path too, and --force is about something else.
    let path = t.app.join("workspaces/a");
    fails_with(
        &t.server
            .dk(&["ws", "rm", path.to_str().unwrap(), "--force"]),
        "a is anna's",
    );
    t.felix.dk(&["session", "stop", &id, "--theirs"]).ok();
    let mut theirs = rm.to_vec();
    theirs.push("--theirs");
    t.felix.dk(&theirs).ok();
    assert!(!path.exists());
    // Her own needs nothing, and somebody who was removed guards nothing.
    t.anna.dk(&["session", "stop", &own]).ok();
    t.server.dk(&["person", "rm", "anna"]).ok();
    let rm = ["ws", "rm", "b", "--project", "app"];
    t.server.dk(&rm).ok();
}

/// Laptops hear of a shared server what is for their person or for everyone, and one who dismisses a notice dismisses
/// it for themselves.
#[test]
fn a_laptop_is_told_what_is_for_its_person() {
    let t = team();
    for e in [&t.felix, &t.anna] {
        let f = e.root().join("told");
        e.append_config(&format!(
            "\n[[on]]\nevent = \"notify\"\nrun = \"grep -o 'to-[a-z]*' >> '{}'\"\n",
            f.display()
        ));
    }
    for (who, what) in [
        ("anna", "to-anna"),
        ("felix", "to-felix"),
        ("all", "to-everyone"),
    ] {
        t.server.dk(&["notify", "--to", who, what]).ok();
    }
    let told = |e: &Env| {
        let mut l: Vec<String> = text(&e.root().join("told"))
            .lines()
            .map(str::to_string)
            .collect();
        l.sort();
        l
    };
    t.felix.until("both to be told", || {
        told(&t.felix).len() >= 2 && told(&t.anna).len() >= 2
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(told(&t.felix), ["to-everyone", "to-felix"]);
    assert_eq!(told(&t.anna), ["to-anna", "to-everyone"]);

    let kept = || -> Value {
        let f = t.server.root().join("state/notices.json");
        serde_json::from_str(&text(&f)).unwrap()
    };
    let all = kept();
    let id = |what: &str| {
        let mut l = all.as_array().unwrap().iter();
        l.find(|n| n["event"]["data"]["text"] == what).unwrap()["id"].clone()
    };
    let dismiss = |e: &Env, what: &str| {
        let r = raw(
            e,
            json!({"op": "notice_dismiss", "id": id(what), "on": "server"}),
        );
        assert_eq!(r["ok"], true, "{r}");
        kept().as_array().unwrap().len()
    };
    // Somebody else's stays for them; everyone's until all have seen it.
    assert_eq!(dismiss(&t.felix, "to-anna"), 3);
    assert_eq!(dismiss(&t.anna, "to-anna"), 2);
    assert_eq!(dismiss(&t.felix, "to-everyone"), 2);
    assert_eq!(dismiss(&t.anna, "to-everyone"), 1);
}
