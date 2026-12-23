//! docs/specs/projects.md: `dk ws add`.

mod common;
use common::{git, Env};
use std::path::Path;

fn record(dir: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(dir.join(".docket/workspace.toml")).unwrap()).unwrap()
}

/// A setup that records DOCKET_CHECKOUTS, and fails while `<root>/setup-fail` exists.
fn with_setup(e: &Env, p: &Path) {
    let r = e.root().display().to_string();
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "setup = \"printf '%s' \\\"$DOCKET_CHECKOUTS\\\" > '{r}/checkouts'; test ! -e '{r}/setup-fail'\"\n{t}"
        ),
    )
    .unwrap();
}

#[test]
fn messages_without_setup() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web", "doc"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    out.ok();
    assert_eq!(out.stdout.trim(), "added web to w");
    let out = e.dk_in(&p, &["ws", "add", "w", "doc", "--no-wait"]);
    out.ok();
    assert_eq!(out.stdout.trim(), "added doc to w");
    assert_eq!(
        record(&p.join("workspaces/w"))["state"].as_str(),
        Some("active")
    );
}

#[test]
fn setup_runs_over_every_checkout_and_a_failure_keeps_them() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api", "web", "doc"]);
    with_setup(&e, &p);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    out.ok();
    assert_eq!(out.stdout.trim(), "added web to w");
    assert_eq!(
        std::fs::read_to_string(e.root().join("checkouts")).unwrap(),
        format!(
            "api\t{}\tw\nweb\t{}\tw\n",
            w.join("api").display(),
            w.join("web").display()
        )
    );
    e.until("two setup_done", || {
        e.events()
            .iter()
            .filter(|v| v["event"] == "workspace.setup_done")
            .count()
            == 2
    });
    // Setup fails: the checkout stays, the state is setup_failed.
    std::fs::write(e.root().join("setup-fail"), "").unwrap();
    let out = e.dk_in(&p, &["ws", "add", "w", "doc"]);
    out.fails();
    assert!(
        out.stderr
            .contains("setup failed; fix it and run dk ws setup w, or dk ws rm w"),
        "{}",
        out.stderr
    );
    assert!(w.join("doc/README.md").exists());
    let r = record(&w);
    assert_eq!(r["state"].as_str(), Some("setup_failed"));
    assert!(r["repos"].get("doc").is_some());
    std::fs::remove_file(e.root().join("setup-fail")).unwrap();
    // --no-wait with setup.
    e.dk_in(&p, &["ws", "setup", "w"]).ok();
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    e.dk_in(&p, &["ws", "new", "v", "--repo", "api"]).ok();
    let out = e.dk_in(&p, &["ws", "add", "v", "web", "--no-wait"]);
    out.ok();
    assert_eq!(
        out.stdout.trim(),
        "added web to v; setup runs in dk serve, dk ws ls shows its state"
    );
    let v = p.join("workspaces/v");
    e.until("active", || record(&v)["state"].as_str() == Some("active"));
}

#[test]
fn refusals_and_a_failure_restoring_the_record() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    let before = std::fs::read_to_string(w.join(".docket/workspace.toml")).unwrap();
    for (args, want) in [
        (vec!["api"], "api is already in w".to_string()),
        (vec!["web", "web"], "web named more than once".into()),
        (
            vec!["nope"],
            format!("no repository nope in {}", p.display()),
        ),
        (
            vec!["web="],
            "--repo takes <repo> or <repo>=<branch>".into(),
        ),
    ] {
        let mut a = vec!["ws", "add", "w"];
        a.extend(args.iter().copied());
        let out = e.dk_in(&p, &a);
        assert_eq!(out.stderr.trim(), format!("dk: {want}"), "{args:?}");
    }
    // Step 4 fails (the new branch exists on the remote): the record is restored and nothing is left.
    let src = e.root().join("src-web");
    git(
        &src,
        &[
            "push",
            "-q",
            &format!("{}/remotes/web.git", e.root().display()),
            "main:w",
        ],
    );
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    out.fails();
    assert!(
        out.stderr.contains("branch w exists in web"),
        "{}",
        out.stderr
    );
    assert_eq!(
        std::fs::read_to_string(w.join(".docket/workspace.toml")).unwrap(),
        before
    );
    assert!(!w.join("web").exists());
    // Without a clone.
    std::fs::remove_dir_all(p.join("repositories/web")).unwrap();
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    assert_eq!(
        out.stderr.trim(),
        "dk: web is not cloned; run dk repo clone web"
    );
}

#[test]
fn dk_ws_add_holds_the_lock_against_another_add_and_setup() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api", "web", "doc"]);
    with_setup(&e, &p);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    e.kill_serve();
    let fake = e.fake_git_dir();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
    std::fs::write(e.root().join("hang-fetch"), "").unwrap();
    let add = e.spawn_dk_out(&p, &["ws", "add", "w", "web"]);
    e.until("the fetch", || e.root().join("fetch-hanging").exists());
    assert_eq!(
        record(&p.join("workspaces/w"))["state"].as_str(),
        Some("active"),
        "the state does not change until setup starts"
    );
    for args in [vec!["ws", "add", "w", "doc"], vec!["ws", "setup", "w"]] {
        let out = e.dk_in(&p, &args);
        assert_eq!(
            out.stderr.trim(),
            "dk: workspace w is being changed",
            "{args:?}"
        );
    }
    std::fs::remove_file(e.root().join("hang-fetch")).unwrap();
    assert!(add.wait_with_output().unwrap().status.success());
}

#[test]
fn a_checkout_path_that_exists_is_refused_and_its_files_kept() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    let before = std::fs::read_to_string(w.join(".docket/workspace.toml")).unwrap();
    std::fs::create_dir_all(w.join("web")).unwrap();
    std::fs::write(w.join("web/notes.txt"), "precious").unwrap();
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    out.fails();
    assert_eq!(
        out.stderr.trim(),
        format!(
            "dk: checkout path web of web is taken: {} exists",
            w.join("web").display()
        )
    );
    assert_eq!(
        std::fs::read_to_string(w.join("web/notes.txt")).unwrap(),
        "precious"
    );
    assert_eq!(
        std::fs::read_to_string(w.join(".docket/workspace.toml")).unwrap(),
        before
    );
}

#[test]
fn without_setup_dk_ws_add_makes_a_setup_failed_workspace_active() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api", "web"]);
    let plain = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    with_setup(&e, &p);
    std::fs::write(e.root().join("setup-fail"), "").unwrap();
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).fails();
    let w = p.join("workspaces/w");
    assert_eq!(record(&w)["state"].as_str(), Some("setup_failed"));
    // The project drops its setup; dk ws add goes on as step 7.
    std::fs::write(p.join("docket.toml"), plain).unwrap();
    e.dk_in(&p, &["ws", "add", "w", "web"]).ok();
    let r = record(&w);
    assert_eq!(r["state"].as_str(), Some("active"));
    assert_eq!(r["ready"].as_bool(), Some(true));
    e.until("created", || {
        e.events().iter().any(|v| v["event"] == "workspace.created")
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let evs = e.events();
    assert_eq!(
        evs.iter()
            .filter(|v| v["event"] == "workspace.created")
            .count(),
        1
    );
    assert_eq!(
        evs.iter()
            .filter(|v| v["event"] == "workspace.setup_done")
            .count(),
        0,
        "no setup ran"
    );
}
