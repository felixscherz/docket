//! What the first test drive asked for (docs/feedback.md): the model and launcher of a session, the harnesses a
//! space can use, and a project's details. Not NORMATIVE.

mod common;
use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

/// One request to dk serve, as dk-web sends it.
fn request(e: &Env, req: Value) -> Value {
    let mut s = UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    let mut req = req;
    req["ctx"] = json!({"cwd": e.root(), "caller": "me", "session": null, "dir": null});
    writeln!(s, "{req}").unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    v["data"].clone()
}

fn session_in(e: &Env, id: &str) -> Value {
    let all = request(e, json!({"op": "session_ls"}));
    for sp in all.as_array().unwrap() {
        for s in sp["sessions"].as_array().unwrap() {
            if s["id"] == id {
                return s.clone();
            }
        }
    }
    panic!("no session {id} in {all}");
}

#[test]
fn a_session_shows_the_model_its_agent_reports_and_its_launcher() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let id = Env::id(e.dk_in(&p, &["session", "new", "w"]).ok());
    // From session/new.
    let s = session_in(&e, &id);
    assert_eq!(
        s["model"],
        json!({"id": "fake/small", "name": "Fake Small"})
    );
    assert_eq!(s["launcher"][0], e.launcher().display().to_string());
    // From a config_option_update, with the name found inside an option group.
    e.dk_in(&p, &["session", "send", &id, "model fake/large"])
        .ok();
    e.dk_in(&p, &["session", "wait", &id]).ok();
    assert_eq!(
        session_in(&e, &id)["model"],
        json!({"id": "fake/large", "name": "Fake Large"})
    );
    // After a restart, before the session runs again, from its log.
    e.kill_serve();
    e.start_serve();
    assert_eq!(session_in(&e, &id)["model"]["id"], "fake/large");
}

#[test]
fn harness_ls_lists_every_launcher_with_its_source_and_the_default() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("{toml}\n[launchers]\nacme = {{ acp = [\"opencode\", \"acp\", \"--profile\", \"acme\"] }}\n"),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let v = request(&e, json!({"op": "harness_ls", "space": "w", "project": p}));
    assert_eq!(v["default"], "fake");
    let by = |n: &str| {
        v["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["name"] == n)
            .cloned()
            .unwrap_or_else(|| panic!("no {n} in {v}"))
    };
    assert_eq!(by("acme")["source"], "project");
    assert_eq!(by("acme")["acp"][3], "acme");
    assert_eq!(by("fake")["source"], "user");
    assert_eq!(by("fake")["default"], true);
    assert_eq!(by("claude")["source"], "builtin");
    let text = e.dk_in(&p, &["harness", "ls", "w"]).ok().stdout.clone();
    assert!(text.contains("* fake"), "{text}");
    assert!(text.contains("opencode acp --profile acme"), "{text}");
}

#[test]
fn project_show_says_where_the_project_is_configured() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"opencode\"\n{}",
            toml.replace("[repos.api]\n", "[repos.api]\nforge = \"gh\"\n")
        ),
    )
    .unwrap();
    let v = e.dk_in(&p, &["project", "show"]).ok().json();
    assert_eq!(Value::String(p.display().to_string()), v["path"]);
    assert!(v["config"].as_str().unwrap().ends_with("proj/docket.toml"));
    assert!(v["config_text"]
        .as_str()
        .unwrap()
        .contains("harness = \"opencode\""));
    assert_eq!(v["inventory"].as_array().unwrap().len(), 1);
    assert_eq!(v["repos"][0]["name"], "api");
    assert!(v["repos"][0]["remote"]
        .as_str()
        .unwrap()
        .ends_with("remotes/api.git"));
    assert_eq!(v["repos"][0]["forge"], "gh");
    assert_eq!(v["harnesses"]["default"], "opencode");
}

#[test]
fn harness_ls_user_lists_only_the_users_and_the_built_in_harnesses() {
    let e = Env::serving();
    let p = e.project("proj", &[]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("harness = \"own\"\n{toml}\n[launchers]\nown = [\"x\"]\n"),
    )
    .unwrap();
    let v = request(&e, json!({"op": "harness_ls", "user": true}));
    let got: Vec<(&str, &str)> = v["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["name"].as_str().unwrap(), h["source"].as_str().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            ("claude", "builtin"),
            ("fake", "user"),
            ("opencode", "builtin")
        ]
    );
    assert_eq!(v["default"], "fake");
    // Also from inside a project, whose launchers it leaves out.
    let text = e
        .dk_in(&p, &["harness", "ls", "--user"])
        .ok()
        .stdout
        .clone();
    assert!(text.contains("* fake") && !text.contains("own"), "{text}");
    for args in [
        &["harness", "ls", "--user", "w"][..],
        &["harness", "ls", "--user", "--project", "proj"],
    ] {
        let out = e.dk(args);
        assert!(
            out.fails()
                .stderr
                .contains("--user does not go with a space or a project"),
            "{}",
            out.stderr
        );
    }
}

#[test]
fn a_new_bots_folder_may_start_from_the_home_folder() {
    let e = Env::serving();
    e.dk(&["bot", "new", "~/bots/ada", "--name", "ada"]).ok();
    assert!(e.root().join("home/bots/ada/bot.toml").is_file());
}
