//! Setting up a goal's workspace: bare repositories (`dk repo add`), overlays and `setup.sh`,
//! port offsets, and change summaries.

mod common;
use common::*;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Add `remotes/<name>.git` (default branch `default`) as a bare repository with `dk repo add`.
fn bare(env: &Env, name: &str, default: &str) -> PathBuf {
    let remote = env.make_remote(name, default);
    env.dk_ok(&["repo", "add", remote.to_str().unwrap()]);
    env.root.join(format!("repositories/{name}.git"))
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn script(path: &Path, body: &str) {
    write(path, &format!("#!/bin/sh\n{body}\n"));
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn goal_toml(env: &Env, slug: &str) -> String {
    std::fs::read_to_string(env.root.join(format!("goals/{slug}/.goal/goal.toml"))).unwrap()
}

fn goal_json(env: &Env, slug: &str) -> serde_json::Value {
    env.ls_json()
        .into_iter()
        .find(|g| g["slug"] == slug)
        .unwrap_or_else(|| panic!("no goal {slug} in dk ls"))
}

// ---------- dk repo add ----------

#[test]
fn repo_add_clones_bare_with_remote_tracking_and_the_forge_default() {
    let env = Env::new();
    let remote = env.make_remote("api", "develop");
    let out = env.dk_ok(&["repo", "add", remote.to_str().unwrap()]);
    let r = env.root.join("repositories/api.git");
    assert!(out.contains("Added"), "{out}");
    assert_eq!(git(&r, &["rev-parse", "--is-bare-repository"]), "true");
    assert_eq!(
        git(&r, &["config", "remote.origin.fetch"]),
        "+refs/heads/*:refs/remotes/origin/*"
    );
    assert_eq!(
        git(&r, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]),
        "origin/develop"
    );
    // The clone's copies of the remote's branches are gone: a local branch is a goal's.
    assert_eq!(git(&r, &["for-each-ref", "refs/heads/"]), "");

    // A name of my own.
    env.dk_ok(&["repo", "add", remote.to_str().unwrap(), "backend"]);
    assert!(env.root.join("repositories/backend.git/HEAD").is_file());
}

#[test]
fn repo_add_refuses_a_name_in_use_and_leaves_nothing_when_the_clone_fails() {
    let env = Env::new();
    let remote = env.make_remote("api", "main");
    env.dk_ok(&["repo", "add", remote.to_str().unwrap()]);
    let out = env.dk(&["repo", "add", remote.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("exists"), "{}", stderr(&out));

    // A checkout of the same name counts too.
    env.repo("web", "main");
    let web = env.remote("web");
    let out = env.dk(&["repo", "add", web.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!env.root.join("repositories/web.git").exists());

    let missing = env.base().join("remotes/nothing.git");
    let out = env.dk(&["repo", "add", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("Nothing was added"),
        "{}",
        stderr(&out)
    );
    assert!(!env.root.join("repositories/nothing.git").exists());
}

#[test]
fn a_goal_from_a_bare_repository_is_created_and_closed() {
    let env = Env::new();
    let r = bare(&env, "api", "develop");
    // A .worktreeinclude has nothing to copy from in a bare repository.
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "G");
    assert_eq!(
        git(&wt, &["rev-parse", "HEAD"]),
        git(&r, &["rev-parse", "origin/develop"])
    );
    // Nothing changed, nothing pushed: done closes it and deletes the branch.
    env.dk_ok(&["done", "G"]);
    assert!(!wt.exists());
    assert_eq!(git(&r, &["for-each-ref", "refs/heads/"]), "");
    assert!(env.root.join("goals/.archive/G/GOAL.md").exists());
}

#[test]
fn a_repository_that_is_both_bare_and_a_checkout_is_refused() {
    let env = Env::new();
    env.repo("api", "main");
    let remote = env.remote("api");
    git(
        &env.root.join("repositories"),
        &["clone", "-q", "--bare", remote.to_str().unwrap(), "api.git"],
    );
    let out = env.dk(&["new", "G", "goal", "--repo", "api"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("api.git") && err.contains("both"), "{err}");
    assert!(!env.root.join("goals/G").exists());
}

// ---------- overlays ----------

#[test]
fn overlays_link_files_copy_dot_copy_files_and_keep_them_out_of_git() {
    let env = Env::new();
    bare(&env, "api", "main");
    let ov = env.root.join("overlays/api");
    write(&ov.join(".env.local"), "SECRET=1\n");
    write(&ov.join("config/dev.yml"), "dev: true\n");
    write(&ov.join("seed.db.copy"), "rows\n");

    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    let link = std::fs::read_link(wt.join(".env.local")).unwrap();
    assert_eq!(link, ov.canonicalize().unwrap().join(".env.local"));
    let nested = std::fs::read_link(wt.join("config/dev.yml")).unwrap();
    assert_eq!(nested, ov.canonicalize().unwrap().join("config/dev.yml"));
    // A copy, without the suffix: changing it leaves the overlay alone.
    let copy = wt.join("seed.db");
    assert!(!copy.symlink_metadata().unwrap().file_type().is_symlink());
    std::fs::write(&copy, "changed\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(ov.join("seed.db.copy")).unwrap(),
        "rows\n"
    );
    assert!(!wt.join("seed.db.copy").exists());

    // git sees none of them, `git add -A` stages none, and done does not count them as work.
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
    git(&wt, &["add", "-A"]);
    assert_eq!(git(&wt, &["diff", "--cached", "--name-only"]), "");
    let exclude =
        std::fs::read_to_string(env.root.join("repositories/api.git/info/exclude")).unwrap();
    for p in ["/.env.local", "/config/dev.yml", "/seed.db"] {
        assert_eq!(exclude.lines().filter(|l| *l == p).count(), 1, "{exclude}");
    }

    // A second goal adds no duplicate excludes.
    env.dk_ok(&["new", "H", "goal", "--repo", "api"]);
    let again =
        std::fs::read_to_string(env.root.join("repositories/api.git/info/exclude")).unwrap();
    assert_eq!(exclude, again);

    env.dk_ok(&["done", "G"]);
    assert!(!wt.exists());
    // The overlay itself is untouched.
    assert_eq!(
        std::fs::read_to_string(ov.join(".env.local")).unwrap(),
        "SECRET=1\n"
    );
}

#[test]
fn overlays_apply_to_checkouts_too() {
    let env = Env::new();
    env.repo("api", "main");
    write(&env.root.join("overlays/api/.env.local"), "X=1\n");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    assert!(std::fs::read_link(wt.join(".env.local")).is_ok());
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn an_overlay_never_replaces_a_file_and_the_goal_is_rolled_back() {
    let env = Env::new();
    let r = bare(&env, "api", "main");
    // README.md is tracked in the repository.
    write(&env.root.join("overlays/api/README.md"), "mine\n");
    let out = env.dk(&["new", "G", "goal", "--repo", "api"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("README.md") && err.contains("never replaces"),
        "{err}"
    );
    assert!(err.contains("Nothing was created"), "{err}");
    assert!(!env.root.join("goals/G").exists());
    assert_eq!(git(&r, &["for-each-ref", "refs/heads/"]), "");
}

// ---------- setup.sh ----------

#[test]
fn setup_runs_in_each_worktree_after_all_exist_with_the_goal_in_its_environment() {
    let env = Env::new();
    bare(&env, "api", "main");
    bare(&env, "web", "main");
    let log = env.base().join("setup.log");
    let body = format!(
        "echo \"$DOCKET_REPO $(pwd) $DOCKET_GOAL $DOCKET_GOAL_DIR $DOCKET_PROJECT_DIR $DOCKET_PORT_OFFSET\" >> {}\n\
         test -d \"$DOCKET_GOAL_DIR/api\" && test -d \"$DOCKET_GOAL_DIR/web\" || exit 3\n\
         test -L .env.local || exit 4",
        log.display()
    );
    for repo in ["api", "web"] {
        script(&env.root.join(format!("overlays/{repo}/setup.sh")), &body);
        write(
            &env.root.join(format!("overlays/{repo}/.env.local")),
            "X=1\n",
        );
    }
    env.dk_ok(&["new", "G", "goal", "--repo", "web", "--repo", "api"]);
    let g = env.root.join("goals/G");
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    // In the order the repositories were named.
    assert_eq!(
        lines,
        vec![
            format!(
                "web {} G {} {} 100",
                g.join("web").display(),
                g.display(),
                env.root.display()
            ),
            format!(
                "api {} G {} {} 100",
                g.join("api").display(),
                g.display(),
                env.root.display()
            ),
        ]
    );
    // setup.sh itself is not put into the worktree.
    assert!(!g.join("api/setup.sh").exists());
}

#[test]
fn a_failing_setup_rolls_back_every_worktree_and_shows_its_output() {
    let env = Env::new();
    let api = bare(&env, "api", "main");
    let web = bare(&env, "web", "main");
    script(
        &env.root.join("overlays/web/setup.sh"),
        "echo installing\necho 'npm ERR! no network' >&2\nexit 7",
    );
    let out = env.dk(&["new", "G", "goal", "--repo", "api", "--repo", "web"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("exit code 7"), "{err}");
    assert!(
        err.contains("installing") && err.contains("npm ERR! no network"),
        "{err}"
    );
    assert!(err.contains("Nothing was created"), "{err}");
    assert!(!env.root.join("goals/G").exists());
    for r in [&api, &web] {
        assert_eq!(git(r, &["for-each-ref", "refs/heads/"]), "");
        assert_eq!(git(r, &["worktree", "list"]).lines().count(), 1);
    }
}

#[test]
fn a_setup_that_is_not_executable_fails_the_goal() {
    let env = Env::new();
    bare(&env, "api", "main");
    write(&env.root.join("overlays/api/setup.sh"), "#!/bin/sh\ntrue\n");
    let out = env.dk(&["new", "G", "goal", "--repo", "api"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("not executable"), "{}", stderr(&out));
    assert!(!env.root.join("goals/G").exists());
}

// ---------- port offsets ----------

#[test]
fn port_offsets_are_the_smallest_free_and_freed_by_done() {
    let env = Env::new();
    bare(&env, "api", "main");
    for slug in ["A", "B", "C"] {
        env.dk_ok(&["new", slug, "goal", "--repo", "api"]);
    }
    assert!(goal_toml(&env, "A").contains("port_offset = 100"));
    assert!(goal_toml(&env, "B").contains("port_offset = 200"));
    assert!(goal_toml(&env, "C").contains("port_offset = 300"));
    assert_eq!(goal_json(&env, "B")["port_offset"], 200);
    assert!(env.dk_ok(&["show", "B"]).contains("port offset 200"));

    env.dk_ok(&["done", "B"]);
    env.dk_ok(&["new", "D", "goal", "--repo", "api"]);
    assert!(goal_toml(&env, "D").contains("port_offset = 200"));
    // A goal in another state still holds its offset.
    let a = env.root.join("goals/A/.goal/goal.toml");
    let text = goal_toml(&env, "A").replace("state = \"active\"", "state = \"closing\"");
    std::fs::write(&a, text).unwrap();
    env.dk_ok(&["new", "E", "goal", "--repo", "api"]);
    assert!(goal_toml(&env, "E").contains("port_offset = 400"));
}

#[test]
fn goals_created_at_once_never_share_an_offset() {
    let env = Env::new();
    bare(&env, "api", "main");
    env.ls_json(); // dk serve runs before the goals race to it
    let children: Vec<_> = (0..4)
        .map(|i| {
            env.cmd(
                &env.root,
                &["new", &format!("P{i}"), "goal", "--repo", "api"],
            )
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
        })
        .collect();
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
    let mut offsets: Vec<String> = (0..4)
        .map(|i| {
            goal_toml(&env, &format!("P{i}"))
                .lines()
                .find(|l| l.starts_with("port_offset"))
                .unwrap()
                .to_string()
        })
        .collect();
    offsets.sort();
    offsets.dedup();
    assert_eq!(offsets.len(), 4, "{offsets:?}");
}

#[test]
fn a_goal_from_before_offsets_holds_none() {
    let env = Env::new();
    bare(&env, "api", "main");
    env.dk_ok(&["new", "OLD", "goal", "--repo", "api"]);
    let p = env.root.join("goals/OLD/.goal/goal.toml");
    let text: String = goal_toml(&env, "OLD")
        .lines()
        .filter(|l| !l.starts_with("port_offset"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(&p, text).unwrap();
    env.dk_ok(&["new", "NEW", "goal", "--repo", "api"]);
    assert!(goal_toml(&env, "NEW").contains("port_offset = 100"));
    assert!(goal_json(&env, "OLD")["port_offset"].is_null());
}

#[test]
fn sessions_docket_starts_get_the_port_offset() {
    let env = Env::new();
    bare(&env, "api", "main");
    env.dk_ok(&["new", "A", "goal", "--repo", "api"]);
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);

    // Hosted: the adapter's environment.
    let out = env.dk_ok(&["run", "G", "env"]);
    let h = out
        .split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let s = env.wait_activity("G", &h, &["unread"], 20);
    assert_eq!(s["last_message"], "DOCKET_PORT_OFFSET=200");

    // The TUI of `dk run --tui`.
    let tui = env.fake_tui();
    let out = env
        .cmd(&env.root, &["run", "G", "hi", "--tui"])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    // And the TUI `dk open` resumes a session in.
    let out = env
        .cmd(&env.root, &["open", &h])
        .env("DOCKET_CLAUDE_TUI", &tui)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        env.tui_env_log(),
        "DOCKET_PORT_OFFSET=200\nDOCKET_PORT_OFFSET=200\n"
    );
}

// ---------- change summaries ----------

#[test]
fn the_change_summary_counts_committed_and_uncommitted_tracked_changes() {
    let env = Env::new();
    let r = bare(&env, "api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    let changes = |env: &Env| goal_json(env, "G")["repos"][0]["changes"].clone();
    assert_eq!(
        changes(&env),
        serde_json::json!({"files": 0, "added": 0, "removed": 0})
    );

    // Committed: a new file of two lines.
    std::fs::write(wt.join("a.txt"), "1\n2\n").unwrap();
    git(&wt, &["add", "a.txt"]);
    git(&wt, &["commit", "-qm", "a"]);
    // Uncommitted: README.md rewritten. Untracked: not counted.
    std::fs::write(wt.join("README.md"), "bye\n").unwrap();
    std::fs::write(wt.join("untracked.txt"), "x\n").unwrap();
    assert!(wait_for(10, || changes(&env)
        == serde_json::json!({"files": 2, "added": 3, "removed": 1})));
    let ls = env.dk_ok(&["ls"]);
    assert!(ls.contains("CHANGES") && ls.contains("+3 -1"), "{ls}");
    assert!(env.dk_ok(&["show", "G"]).contains("+3 -1 (2 files)"));

    // A base that cannot be resolved is unknown, not zero.
    git(
        &r,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    assert!(wait_for(10, || changes(&env).is_null()));
    assert!(env.dk_ok(&["show", "G"]).contains("  ?  "));
}
