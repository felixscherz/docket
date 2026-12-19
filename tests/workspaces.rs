//! Slice 1: dk serve, projects, the inventory and workspaces.

mod common;
use common::{git, Env};
use std::os::unix::fs::PermissionsExt;

#[test]
fn every_command_needs_dk_serve() {
    let e = Env::new();
    let out = e.dk(&["ws", "ls"]);
    out.fails();
    assert!(
        out.stderr
            .contains("dk serve is not running; start it with dk serve"),
        "{}",
        out.stderr
    );
    // And nothing started it.
    assert!(!e.root().join("state/dk.sock").exists());
}

#[test]
fn serve_refuses_inside_a_session_and_a_second_instance() {
    let mut e = Env::new();
    let out = e.dk_env(&e.root(), &[("DOCKET_SESSION", "abc")], &["serve"]);
    out.fails();
    assert!(out.stderr.contains("DOCKET_SESSION"), "{}", out.stderr);
    e.start_serve();
    let out = e.dk(&["serve"]);
    out.fails();
    assert!(
        out.stderr.contains("dk serve is already running"),
        "{}",
        out.stderr
    );
}

#[test]
fn stale_socket_is_replaced_and_stop_works() {
    let mut e = Env::new();
    std::fs::write(e.root().join("state/dk.sock"), "").unwrap();
    e.start_serve();
    e.dk(&["ws", "ls"]).ok();
    e.dk(&["serve", "stop"]).ok();
    e.until("serve to exit", || e.dk(&["ws", "ls"]).code != 0);
    e.serve = None;
}

#[test]
fn init_writes_project_and_inventory_keeping_comments() {
    let e = Env::serving();
    e.write_config("# my comment\nbots = []\nprojects = [] # trailing\n");
    let p = e.root().join("proj");
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q"]);
    e.dk_in(&p, &["init"]).ok();
    assert!(p.join("docket.toml").exists());
    assert!(p.join("repositories").is_dir());
    let gi = std::fs::read_to_string(p.join(".gitignore")).unwrap();
    assert!(
        gi.lines().any(|l| l == "/workspaces/") && gi.lines().any(|l| l == "/.docket/"),
        "{gi}"
    );
    let cfg = std::fs::read_to_string(e.config_path()).unwrap();
    assert!(
        cfg.contains("# my comment") && cfg.contains("# trailing"),
        "{cfg}"
    );
    assert!(cfg.contains(&p.display().to_string()), "{cfg}");
    // A second init keeps docket.toml and adds no second entry.
    std::fs::write(p.join("docket.toml"), "harness = \"x\"\n").unwrap();
    e.dk_in(&p, &["init"]).ok();
    assert_eq!(
        std::fs::read_to_string(p.join("docket.toml")).unwrap(),
        "harness = \"x\"\n"
    );
    let cfg = std::fs::read_to_string(e.config_path()).unwrap();
    assert_eq!(cfg.matches(&p.display().to_string()).count(), 1, "{cfg}");
}

#[test]
fn project_must_be_in_the_inventory() {
    let e = Env::serving();
    let p = e.root().join("loose");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("docket.toml"), "").unwrap();
    let out = e.dk_in(&p, &["ws", "new", "a", "--repo", "x"]);
    out.fails();
    assert!(
        out.stderr
            .contains("is not in the inventory; run dk init there"),
        "{}",
        out.stderr
    );
    let out = e.dk_in(&e.root().join("home"), &["ws", "new", "a", "--repo", "x"]);
    out.fails();
    assert!(
        out.stderr
            .contains("no project; run it in a project or pass --project"),
        "{}",
        out.stderr
    );
}

#[test]
fn ws_new_creates_worktrees_on_branch_and_records_bases() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    assert!(p.join("repositories/api.git").is_dir());
    let bare = p.join("repositories/api.git");
    assert!(!git(&bare, &["for-each-ref", "refs/remotes/origin/"]).is_empty());
    e.dk_in(
        &p,
        &[
            "ws", "new", "feat-1", "--repo", "api", "--repo", "web", "--title", "Feature",
        ],
    )
    .ok();
    let ws = p.join("workspaces/feat-1");
    for r in ["api", "web"] {
        assert_eq!(
            git(&ws.join(r), &["rev-parse", "--abbrev-ref", "HEAD"]),
            "feat-1"
        );
        assert!(ws.join(r).join("README.md").exists());
    }
    let t: toml::Value =
        toml::from_str(&std::fs::read_to_string(ws.join(".docket/workspace.toml")).unwrap())
            .unwrap();
    assert_eq!(t["state"].as_str(), Some("active"));
    assert_eq!(t["title"].as_str(), Some("Feature"));
    assert_eq!(t["created_by"].as_str(), Some("me"));
    assert_eq!(t["port_offset"].as_integer(), Some(100));
    assert_eq!(t["repos"]["api"]["base"].as_str(), Some("main"));
    assert_eq!(t["repos"]["api"]["base_commit"].as_str().unwrap().len(), 40);
    // From another folder with --project, by name.
    e.dk(&["ws", "new", "feat-2", "--repo", "api", "--project", "proj"])
        .ok();
    let t: toml::Value = toml::from_str(
        &std::fs::read_to_string(p.join("workspaces/feat-2/.docket/workspace.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(t["port_offset"].as_integer(), Some(200));
    let ls = e.dk_in(&p, &["ws", "ls"]);
    ls.ok();
    assert!(
        ls.stdout.contains("feat-1") && ls.stdout.contains("feat-2"),
        "{}",
        ls.stdout
    );
}

#[test]
fn created_by_comes_from_the_bot_id() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_env(
        &p,
        &[("DOCKET_BOT_ID", "po")],
        &["ws", "new", "b1", "--repo", "api"],
    )
    .ok();
    let s = std::fs::read_to_string(p.join("workspaces/b1/.docket/workspace.toml")).unwrap();
    assert!(s.contains("created_by = \"bot:po\""), "{s}");
}

#[test]
fn ws_new_refuses_bad_input_creating_nothing() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "x", "--repo", "api", "--repo", "api"])
        .fails();
    e.dk_in(&p, &["ws", "new", "x", "--repo", "nope"]).fails();
    e.dk_in(&p, &["ws", "new", "Bad_Slug", "--repo", "api"])
        .fails();
    assert!(!p.join("workspaces/x").exists());
    e.dk_in(&p, &["ws", "new", "x", "--repo", "api"]).ok();
    let out = e.dk_in(&p, &["ws", "new", "x", "--repo", "api"]);
    out.fails();
    assert!(out.stderr.contains("exists"), "{}", out.stderr);
}

/// A failed creation leaves no folder, worktree or branch.
fn assert_clean(p: &std::path::Path, slug: &str) {
    assert!(
        !p.join("workspaces").join(slug).exists(),
        "folder left behind"
    );
    for r in std::fs::read_dir(p.join("repositories")).unwrap() {
        let bare = r.unwrap().path();
        let refs = git(
            &bare,
            &["for-each-ref", "--format=%(refname)", "refs/heads/"],
        );
        assert!(
            !refs.lines().any(|l| l == format!("refs/heads/{slug}")),
            "branch left in {}",
            bare.display()
        );
        let wts = git(&bare, &["worktree", "list"]);
        assert!(
            !wts.contains(&format!("workspaces/{slug}")),
            "worktree left: {wts}"
        );
    }
}

#[test]
fn creation_failing_at_each_step_leaves_nothing() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    // Step 3: the fetch fails (the remote is gone) for the second repository.
    let url = git(
        &p.join("repositories/web.git"),
        &["remote", "get-url", "origin"],
    );
    std::fs::rename(&url, format!("{url}.moved")).unwrap();
    let out = e.dk_in(&p, &["ws", "new", "s3", "--repo", "api", "--repo", "web"]);
    out.fails();
    assert!(out.stderr.contains("fetching web"), "{}", out.stderr);
    assert_clean(&p, "s3");
    std::fs::rename(format!("{url}.moved"), &url).unwrap();
    // Step 4: the branch exists on the remote.
    let src = e.root().join("src-web");
    git(&src, &["push", "-q", &url, "HEAD:refs/heads/s4"]);
    let out = e.dk_in(&p, &["ws", "new", "s4", "--repo", "api", "--repo", "web"]);
    out.fails();
    assert!(
        out.stderr.contains("branch s4 exists in web"),
        "{}",
        out.stderr
    );
    assert_clean(&p, "s4");
    // Step 5: an overlay would replace a file.
    std::fs::create_dir_all(p.join("overlays/web")).unwrap();
    std::fs::write(p.join("overlays/web/README.md"), "x").unwrap();
    let out = e.dk_in(&p, &["ws", "new", "s5", "--repo", "api", "--repo", "web"]);
    out.fails();
    assert!(out.stderr.contains("would replace"), "{}", out.stderr);
    assert_clean(&p, "s5");
    std::fs::remove_file(p.join("overlays/web/README.md")).unwrap();
    // Step 6: setup.sh fails; the error carries its last 20 lines.
    let setup = p.join("overlays/web/setup.sh");
    std::fs::write(
        &setup,
        "#!/bin/sh\nfor i in $(seq 1 30); do echo line$i; done\nexit 4\n",
    )
    .unwrap();
    std::fs::set_permissions(&setup, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = e.dk_in(&p, &["ws", "new", "s6", "--repo", "api", "--repo", "web"]);
    out.fails();
    assert!(
        out.stderr.contains("line30") && out.stderr.contains("line11"),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("line10\n"), "{}", out.stderr);
    assert_clean(&p, "s6");
    // setup.sh not executable.
    std::fs::set_permissions(&setup, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = e.dk_in(&p, &["ws", "new", "s7", "--repo", "web"]);
    out.fails();
    assert!(out.stderr.contains("not executable"), "{}", out.stderr);
    assert_clean(&p, "s7");
}

#[test]
fn overlays_and_setup() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let o = p.join("overlays/api");
    std::fs::create_dir_all(o.join("conf")).unwrap();
    std::fs::write(o.join(".env.copy"), "A=1\n").unwrap();
    std::fs::write(o.join("conf/local.toml"), "x").unwrap();
    std::fs::write(
        o.join("setup.sh"),
        format!(
            "#!/bin/sh\nenv | grep '^DOCKET_' | sort > \"{}/setup-env\"\npwd >> \"{}/setup-env\"\n",
            e.root().display(),
            e.root().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(o.join("setup.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    e.dk_in(&p, &["ws", "new", "ov", "--repo", "api"]).ok();
    let wt = p.join("workspaces/ov/api");
    assert!(!wt
        .join(".env")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(wt.join(".env")).unwrap(), "A=1\n");
    let link = std::fs::read_link(wt.join("conf/local.toml")).unwrap();
    assert_eq!(link, o.join("conf/local.toml"));
    assert!(!wt.join("setup.sh").exists());
    let excl = std::fs::read_to_string(p.join("repositories/api.git/info/exclude")).unwrap();
    assert_eq!(excl.matches("/.env\n").count(), 1);
    assert_eq!(excl.matches("/conf/local.toml\n").count(), 1);
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
    let env = std::fs::read_to_string(e.root().join("setup-env")).unwrap();
    for want in [
        "DOCKET_KIND=workspace",
        "DOCKET_NAME=ov",
        "DOCKET_PORT_OFFSET=100",
        "DOCKET_REPO=api",
    ] {
        assert!(env.contains(want), "{want} missing:\n{env}");
    }
    assert!(
        env.contains(&format!("DOCKET_DIR={}", p.join("workspaces/ov").display())),
        "{env}"
    );
    for not in [
        "DOCKET_SESSION",
        "DOCKET_HARNESS",
        "DOCKET_STARTED_BY",
        "DOCKET_BOT_ID",
    ] {
        assert!(!env.contains(not), "{not} present:\n{env}");
    }
    assert!(env.ends_with(&format!("{}\n", wt.display())), "{env}");
    // A second workspace adds no duplicate exclude lines.
    e.dk_in(&p, &["ws", "new", "ov2", "--repo", "api"]).ok();
    let excl = std::fs::read_to_string(p.join("repositories/api.git/info/exclude")).unwrap();
    assert_eq!(excl.matches("/.env\n").count(), 1);
}

#[test]
fn port_offsets_fill_gaps_and_ignore_unreadable_folders() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    for s in ["a", "b", "c"] {
        e.dk_in(&p, &["ws", "new", s, "--repo", "api"]).ok();
    }
    e.dk_in(&p, &["ws", "rm", "b"]).ok();
    std::fs::create_dir_all(p.join("workspaces/junk")).unwrap();
    e.dk_in(&p, &["ws", "new", "d", "--repo", "api"]).ok();
    let s = std::fs::read_to_string(p.join("workspaces/d/.docket/workspace.toml")).unwrap();
    assert!(s.contains("port_offset = 200"), "{s}");
}

#[test]
fn ws_add_adds_and_restores_on_failure() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web", "lib"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    e.dk_in(&p, &["ws", "add", "w", "web"]).ok();
    assert_eq!(
        git(
            &p.join("workspaces/w/web"),
            &["rev-parse", "--abbrev-ref", "HEAD"]
        ),
        "w"
    );
    let before = std::fs::read_to_string(p.join("workspaces/w/.docket/workspace.toml")).unwrap();
    assert!(before.contains("[repos.web]"));
    std::fs::create_dir_all(p.join("overlays/lib")).unwrap();
    std::fs::write(p.join("overlays/lib/README.md"), "x").unwrap();
    e.dk_in(&p, &["ws", "add", "w", "lib"]).fails();
    assert_eq!(
        std::fs::read_to_string(p.join("workspaces/w/.docket/workspace.toml")).unwrap(),
        before
    );
    assert!(!p.join("workspaces/w/lib").exists());
    assert!(git(&p.join("repositories/lib.git"), &["branch", "--list", "w"]).is_empty());
}

#[test]
fn killed_creation_stays_creating_and_rm_removes_it() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    let setup = p.join("overlays/api/setup.sh");
    std::fs::create_dir_all(setup.parent().unwrap()).unwrap();
    std::fs::write(&setup, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&setup, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut child = std::process::Command::new(common::dk_bin())
        .current_dir(&p)
        .env("HOME", e.root().join("home"))
        .env("DOCKET_CONFIG_DIR", e.root().join("config"))
        .env("DOCKET_STATE_DIR", e.root().join("state"))
        .args(["ws", "new", "k", "--repo", "api"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let wt = p.join("workspaces/k/api");
    e.until("the worktree", || wt.join("README.md").exists());
    std::thread::sleep(std::time::Duration::from_millis(300));
    e.kill_serve();
    let _ = child.wait();
    // setup.sh's sleep may still hold the worktree; that's fine for git.
    e.start_serve();
    let ls = e.dk_in(&p, &["ws", "ls"]);
    assert!(ls.stdout.contains("incomplete"), "{}", ls.stdout);
    std::fs::remove_file(&setup).unwrap();
    e.dk_in(&p, &["ws", "rm", "k"]).ok();
    assert_clean(&p, "k");
}

#[test]
fn ws_ls_outside_a_project_groups_all() {
    let e = Env::serving();
    let a = e.project("pa", &["api"]);
    let b = e.project("pb", &["web"]);
    e.dk_in(&a, &["ws", "new", "one", "--repo", "api"]).ok();
    e.dk_in(&b, &["ws", "new", "two", "--repo", "web"]).ok();
    let out = e.dk_in(&e.root().join("home"), &["ws", "ls"]);
    out.ok();
    assert!(
        out.stdout.contains(&a.display().to_string())
            && out.stdout.contains(&b.display().to_string())
    );
    assert!(out.stdout.contains("one") && out.stdout.contains("two"));
    let out = e.dk_in(&a, &["ws", "ls"]);
    assert!(!out.stdout.contains("two"), "{}", out.stdout);
}

#[test]
fn ambiguous_project_name_lists_both() {
    let e = Env::serving();
    let a = e.root().join("x/same");
    let b = e.root().join("y/same");
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
        e.dk_in(d, &["init"]).ok();
    }
    let out = e.dk(&["ws", "ls", "--project", "same"]);
    out.fails();
    assert!(
        out.stderr.contains(&a.display().to_string())
            && out.stderr.contains(&b.display().to_string()),
        "{}",
        out.stderr
    );
}

#[test]
fn ws_rm_removes_worktrees_branches_and_folder() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "gone", "--repo", "api"]).ok();
    std::fs::write(p.join("workspaces/gone/api/unpushed.txt"), "x").unwrap();
    e.dk_in(&p, &["ws", "rm", "gone"]).ok();
    assert_clean(&p, "gone");
}

#[test]
fn inventory_globs_missing_invalid_and_conflicts() {
    let e = Env::serving();
    let bots = e.root().join("bots");
    for (dir, toml) in [
        ("a", "name = \"alpha\"\n"),
        ("b", "name = \"alpha\"\n"),
        ("c", "name = [\n"),
        ("d", ""),
    ] {
        std::fs::create_dir_all(bots.join(dir)).unwrap();
        if dir != "d" {
            std::fs::write(bots.join(dir).join("bot.toml"), toml).unwrap();
        }
    }
    std::fs::create_dir_all(e.root().join("solo")).unwrap();
    std::fs::write(e.root().join("solo/bot.toml"), "name = \"solo\"\n").unwrap();
    e.write_config(&format!(
        "bots = [\"{}/*\", \"{}/missing\", \"{}/solo\"]\nprojects = []\n",
        bots.display(),
        e.root().display(),
        e.root().display()
    ));
    let out = e.dk(&["bot", "ls"]);
    out.ok();
    let s = &out.stdout;
    assert!(
        s.contains("conflict")
            && s.contains(&bots.join("a").display().to_string())
            && s.contains(&bots.join("b").display().to_string()),
        "{s}"
    );
    assert!(
        s.contains(&format!("{}  unavailable", bots.join("c").display())),
        "{s}"
    );
    assert!(s.contains("missing") && s.contains("unavailable"), "{s}");
    assert!(
        !s.contains(&bots.join("d").display().to_string()),
        "glob match without bot.toml listed: {s}"
    );
    assert!(s.contains("solo"), "{s}");
    // No session starts for a conflicting or unavailable bot.
    e.dk(&["bot", "start", "alpha"]).fails();
}

#[test]
fn bot_new_add_and_ls() {
    let e = Env::serving();
    let p = e.root().join("bots/po");
    e.dk(&[
        "bot",
        "new",
        p.to_str().unwrap(),
        "--name",
        "po",
        "--harness",
        "fake",
    ])
    .ok();
    assert_eq!(
        std::fs::read_link(p.join("CLAUDE.md")).unwrap(),
        std::path::PathBuf::from("AGENTS.md")
    );
    assert!(p.join("memory").is_dir());
    assert_eq!(
        std::fs::read_to_string(p.join(".gitignore")).unwrap(),
        ".docket/\n"
    );
    let agents = std::fs::read_to_string(p.join("AGENTS.md")).unwrap();
    assert!(agents.contains("home") && agents.contains("memory/") && agents.contains("same time"));
    let out = e.dk(&["bot", "ls"]);
    assert!(
        out.stdout.contains("po") && out.stdout.contains("none"),
        "{}",
        out.stdout
    );
    // Not empty: refused, config unchanged.
    let cfg = std::fs::read_to_string(e.config_path()).unwrap();
    let q = e.root().join("full");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(q.join("x"), "").unwrap();
    e.dk(&["bot", "new", q.to_str().unwrap(), "--name", "q"])
        .fails();
    assert_eq!(std::fs::read_to_string(e.config_path()).unwrap(), cfg);
    // bot add: an existing folder; adding again changes nothing and says so.
    let r = e.root().join("other");
    std::fs::create_dir_all(&r).unwrap();
    std::fs::write(r.join("bot.toml"), "name = \"other\"\n").unwrap();
    e.dk(&["bot", "add", r.to_str().unwrap()]).ok();
    let out = e.dk(&["bot", "add", r.to_str().unwrap()]);
    out.ok();
    assert!(out.stdout.contains("already"), "{}", out.stdout);
    let cfg = std::fs::read_to_string(e.config_path()).unwrap();
    assert_eq!(cfg.matches(&r.display().to_string()).count(), 1);
}

#[test]
fn locks_time_out_with_a_message() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "l", "--repo", "api"]).ok();
    let lock = p.join("workspaces/l/.docket/lock");
    // Hold the lock from another process.
    let mut holder = std::process::Command::new("perl")
        .args(["-e", "use Fcntl qw(:flock); open(F, '>>', $ARGV[0]) or die; flock(F, LOCK_EX) or die; print \"locked\\n\"; $| = 1; sleep 30;", lock.to_str().unwrap()])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut buf = [0u8; 7];
    use std::io::Read;
    holder
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut buf)
        .unwrap();
    let out = e.dk_in(&p, &["ws", "add", "l", "api"]);
    let _ = holder.kill();
    let _ = holder.wait();
    out.fails();
    assert!(
        out.stderr.contains("another command is changing"),
        "{}",
        out.stderr
    );
}

#[test]
fn project_ls_lists_every_project_with_repos_workspaces_and_sessions() {
    let e = Env::serving();
    let api = e.project("api", &["svc", "web"]);
    std::fs::write(api.join("docket.toml"), "harness = \"fake\"\n").unwrap();
    e.project("empty", &[]);
    let gone = e.project("gone", &[]);
    std::fs::remove_file(gone.join("docket.toml")).unwrap();
    let broken = e.project("broken", &[]);
    std::fs::write(broken.join("docket.toml"), "harness = [\n").unwrap();
    e.dk_in(&api, &["ws", "new", "w", "--repo", "svc"]).ok();
    e.dk_in(&api, &["session", "new", "w"]).ok();

    // From anywhere, outside every project.
    let out = e.dk_in(&e.root().join("home"), &["project", "ls"]);
    out.ok();
    let line = |name: &str| {
        out.stdout
            .lines()
            .find(|l| l.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("no line for {name}:\n{}", out.stdout))
            .to_string()
    };
    let a = line("api");
    assert!(
        a.contains(&api.display().to_string())
            && a.contains("repos svc,web")
            && a.contains("workspaces 1")
            && a.contains("sessions 1")
            && a.contains("harness fake"),
        "{a}"
    );
    let em = line("empty");
    assert!(
        em.contains("repos -") && em.contains("workspaces 0") && em.contains("sessions 0"),
        "{em}"
    );
    assert!(
        line("gone").contains("missing: no docket.toml"),
        "{}",
        out.stdout
    );
    assert!(line("broken").contains("unreadable: "), "{}", out.stdout);
}
