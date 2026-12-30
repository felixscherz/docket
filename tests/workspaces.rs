//! Slice 1: dk serve, projects, the inventory and workspaces.

mod common;
use common::{git, Env};
use std::path::Path;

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

/// A process that a killed `dk serve` was just starting can hold its socket open for a moment: nobody answers there.
#[test]
fn a_socket_that_nobody_answers_on_does_not_stop_dk_serve() {
    let mut e = Env::new();
    let state = e.root().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let dead = std::os::unix::net::UnixListener::bind(state.join("dk.sock")).unwrap();
    e.serve = Some(e.spawn_dk(&e.root(), &["serve"]));
    // dk serve could connect; then the other process lets go of the socket.
    drop(dead.accept().unwrap());
    drop(dead);
    e.until("dk serve to answer", || e.dk(&["ws", "ls"]).code == 0);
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
    e.dk_in(&p, &["init", "--no-repo"]).ok();
    assert!(p.join("docket.toml").exists());
    assert!(!p.join("repositories").exists());
    let gi = std::fs::read_to_string(p.join(".gitignore")).unwrap();
    for l in ["/workspaces/", "/repositories/", "/.docket/"] {
        assert!(gi.lines().any(|x| x == l), "{gi}");
    }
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
fn init_in_a_clone_names_it_and_outside_git_names_nothing() {
    let e = Env::serving();
    let c = e.root().join("docket");
    std::fs::create_dir_all(&c).unwrap();
    git(&c, &["init", "-q", "-b", "main"]);
    e.dk_in(&c, &["init"]).ok();
    let t = std::fs::read_to_string(c.join("docket.toml")).unwrap();
    let v: toml::Value = toml::from_str(&t).unwrap();
    assert_eq!(
        v["workspaces"].as_str(),
        Some("../docket-workspaces"),
        "{t}"
    );
    assert_eq!(v["repos"]["docket"]["path"].as_str(), Some("."), "{t}");
    assert_eq!(v["repos"]["docket"]["checkout"].as_str(), Some("."), "{t}");
    let ex = std::fs::read_to_string(c.join(".git/info/exclude")).unwrap();
    assert_eq!(ex.matches("/.docket/\n").count(), 1, "{ex}");
    assert!(!c.join(".gitignore").exists());
    // Again: the file is kept and the exclude line not repeated.
    e.dk_in(&c, &["init"]).ok();
    assert_eq!(std::fs::read_to_string(c.join("docket.toml")).unwrap(), t);
    let ex = std::fs::read_to_string(c.join(".git/info/exclude")).unwrap();
    assert_eq!(ex.matches("/.docket/\n").count(), 1, "{ex}");
    // Outside git: no repository, no .gitignore.
    let o = e.root().join("plain");
    std::fs::create_dir_all(&o).unwrap();
    e.dk_in(&o, &["init"]).ok();
    let v: toml::Value =
        toml::from_str(&std::fs::read_to_string(o.join("docket.toml")).unwrap()).unwrap();
    assert!(v.get("repos").is_none());
    assert!(!o.join(".gitignore").exists());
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
fn dk_ws_show_outside_a_project_finds_a_slug_only_one_project_has() {
    let e = Env::serving();
    let (a, b) = (e.project("a", &["api"]), e.project("b", &["web"]));
    e.dk_in(&a, &["ws", "new", "one", "--repo", "api"]).ok();
    e.dk_in(&a, &["ws", "new", "both", "--repo", "api"]).ok();
    e.dk_in(&b, &["ws", "new", "both", "--repo", "web"]).ok();
    let home = e.root().join("home");
    let show = |cwd: &Path, args: &[&str]| e.dk_in(cwd, &[&["ws", "show"], args].concat());
    let dir = |p: &Path, slug: &str| p.join("workspaces").join(slug).display().to_string();
    assert!(show(&home, &["one"])
        .ok()
        .stdout
        .starts_with(&dir(&a, "one")));
    // In several projects it fails, naming them; --project chooses.
    let out = show(&home, &["both"]);
    out.fails();
    for want in [
        "is in several projects",
        "--project",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
    ] {
        assert!(out.stderr.contains(want), "{want}: {}", out.stderr);
    }
    assert!(show(&home, &["both", "--project", "b"])
        .ok()
        .stdout
        .starts_with(&dir(&b, "both")));
    let out = show(&home, &["none"]);
    out.fails();
    assert!(
        out.stderr.contains("no workspace none in any project"),
        "{}",
        out.stderr
    );
    // In a project, only that one is searched, and the commands that change a workspace still need one.
    show(&b, &["one"]).fails();
    let out = e.dk_in(&home, &["ws", "rm", "one"]);
    out.fails();
    assert!(out.stderr.contains("no project"), "{}", out.stderr);
    assert!(a.join("workspaces/one").exists());
}

#[test]
fn ws_new_creates_worktrees_on_branch_and_records_bases() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    let clone = p.join("repositories/api");
    assert!(clone.join(".git").is_dir(), "a normal clone");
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
    assert_eq!(t["ready"].as_bool(), Some(true));
    assert_eq!(t["id"].as_str().unwrap().len(), 12);
    assert_eq!(t["project"].as_str(), Some(p.to_str().unwrap()));
    assert_eq!(t["title"].as_str(), Some("Feature"));
    assert_eq!(t["created_by"].as_str(), Some(common::me().as_str()));
    assert_eq!(t["port_offset"].as_integer(), Some(100));
    let api = &t["repos"]["api"];
    assert_eq!(api["clone"].as_str(), Some(clone.to_str().unwrap()));
    assert_eq!(api["checkout"].as_str(), Some("api"));
    assert_eq!(api["branch"].as_str(), Some("feat-1"));
    assert_eq!(api["branch_created"].as_bool(), Some(true));
    assert_eq!(api["base"].as_str(), Some("main"));
    assert_eq!(api["base_commit"].as_str().unwrap().len(), 40);
    let folders = std::fs::read_to_string(p.join(".docket/workspace-folders")).unwrap();
    assert_eq!(folders, format!("{}\n", p.join("workspaces").display()));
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
        if !bare.join(".git").exists() {
            continue;
        }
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
        &p.join("repositories/web"),
        &["remote", "get-url", "origin"],
    );
    let url = url.trim_start_matches("file://").to_string();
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
    // The branch w exists on lib's remote: adding lib fails and changes nothing.
    let url = git(
        &p.join("repositories/lib"),
        &["remote", "get-url", "origin"],
    );
    git(
        &e.root().join("src-lib"),
        &[
            "push",
            "-q",
            url.trim_start_matches("file://"),
            "HEAD:refs/heads/w",
        ],
    );
    e.dk_in(&p, &["ws", "add", "w", "lib"]).fails();
    assert_eq!(
        std::fs::read_to_string(p.join("workspaces/w/.docket/workspace.toml")).unwrap(),
        before
    );
    assert!(!p.join("workspaces/w/lib").exists());
    assert!(git(&p.join("repositories/lib"), &["branch", "--list", "w"]).is_empty());
}

#[test]
fn killed_creation_stays_creating_and_rm_removes_it() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.kill_serve();
    let fake = e.fake_git_dir();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
    std::fs::write(e.root().join("hang-fetch"), "").unwrap();
    let mut child = e.spawn_dk(&p, &["ws", "new", "k", "--repo", "api"]);
    e.until("the fetch to hang", || {
        e.root().join("fetch-hanging").exists()
    });
    e.kill_serve();
    let _ = child.kill();
    let _ = child.wait();
    std::fs::remove_file(e.root().join("hang-fetch")).unwrap();
    e.start_serve();
    let ls = e.dk_in(&p, &["ws", "ls"]);
    assert!(ls.stdout.contains("incomplete"), "{}", ls.stdout);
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
        "po",
        "--in",
        p.parent().unwrap().to_str().unwrap(),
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
    let q = e.root().join("full/q");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(q.join("x"), "").unwrap();
    e.dk(&[
        "bot",
        "new",
        "q",
        "--in",
        q.parent().unwrap().to_str().unwrap(),
    ])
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
    let e = Env::serving_with_short_timeouts();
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
    let out = e.dk_in(&p, &["session", "new", "l"]);
    let add = e.dk_in(&p, &["ws", "add", "l", "api"]);
    let _ = holder.kill();
    let _ = holder.wait();
    out.fails();
    assert!(
        out.stderr.contains("another command is changing"),
        "{}",
        out.stderr
    );
    // dk ws add does not wait at all.
    assert!(
        add.stderr.contains("workspace l is being changed"),
        "{}",
        add.stderr
    );
}

#[test]
fn project_ls_lists_every_project_with_repos_workspaces_and_sessions() {
    let e = Env::serving();
    let api = e.project("api", &["svc", "web"]);
    let t = std::fs::read_to_string(api.join("docket.toml")).unwrap();
    std::fs::write(api.join("docket.toml"), format!("harness = \"fake\"\n{t}")).unwrap();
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
