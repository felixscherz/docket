//! `dk add`: adding repositories to a goal that exists, all or nothing, and closing such a goal.

mod common;
use common::*;
use docket::project::goal_id;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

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

/// The repositories `goal.toml` lists.
fn listed(env: &Env, slug: &str) -> Vec<String> {
    let v: toml::Value = toml::from_str(&goal_toml(env, slug)).unwrap();
    v["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap().to_string())
        .collect()
}

fn set_goal_toml(env: &Env, slug: &str, text: &str) {
    std::fs::write(env.root.join(format!("goals/{slug}/.goal/goal.toml")), text).unwrap();
}

fn local_branches(repo: &Path) -> String {
    git(
        repo,
        &["for-each-ref", "--format=%(refname)", "refs/heads/"],
    )
}

/// Add `remotes/<name>.git` (default branch `default`) as a bare repository with `dk repo add`.
fn bare(env: &Env, name: &str, default: &str) -> PathBuf {
    let remote = env.make_remote(name, default);
    env.dk_ok(&["repo", "add", remote.to_str().unwrap()]);
    env.root.join(format!("repositories/{name}.git"))
}

/// A goal `G` with a worktree of `api`, which has a commit of its own so a rollback that touched it would show.
fn goal_with_api(env: &Env) -> PathBuf {
    bare(env, "api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    write(&wt.join("work.txt"), "w\n");
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "work"]);
    wt
}

/// The goal's `api` worktree is as `goal_with_api` left it.
fn api_intact(env: &Env) {
    let wt = env.root.join("goals/G/api");
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "G");
    assert_eq!(git(&wt, &["log", "-1", "--format=%s"]), "work");
    assert!(wt.join("work.txt").exists());
}

#[test]
fn add_makes_a_worktree_as_new_does_and_lists_it_in_the_goal() {
    let env = Env::new();
    goal_with_api(&env);
    // A checkout whose forge default is develop, with a .worktreeinclude and an overlay.
    let web = env.repo("web", "develop");
    write(&web.join(".env"), "SECRET=1\n");
    write(&web.join(".worktreeinclude"), ".env\n");
    write(&env.root.join("overlays/web/.env.local"), "X=1\n");

    let out = env.dk_ok(&["add", "G", "web"]);
    assert!(out.contains("  web/  worktree on branch G"), "{out}");

    let wt = env.root.join("goals/G/web");
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "G");
    assert_eq!(
        git(&wt, &["rev-parse", "HEAD"]),
        git(&web, &["rev-parse", "origin/develop"])
    );
    assert_eq!(
        std::fs::read_to_string(wt.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert!(wt
        .join(".env.local")
        .symlink_metadata()
        .unwrap()
        .is_symlink());
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");

    let toml = goal_toml(&env, "G");
    assert_eq!(listed(&env, "G"), ["api", "web"], "{toml}");
    assert!(toml.contains("state = \"active\""), "{toml}");
    api_intact(&env);
    let shown = env.show_json("G");
    let repos: Vec<String> = shown["goal"]["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["repo"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(repos, ["api", "web"], "{shown:#}");
}

#[test]
fn add_uses_the_base_override() {
    let env = Env::new();
    goal_with_api(&env);
    env.repo("web", "main");
    let seed = env.base().join("seed-web");
    git(&seed, &["checkout", "-q", "-b", "release"]);
    write(&seed.join("release.txt"), "r\n");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "release"]);
    git(&seed, &["push", "-q", "origin", "release"]);
    let cfg = env.root.join("docket.toml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("{text}\n[repos.web]\nbase = \"release\"\n")).unwrap();

    env.dk_ok(&["add", "G", "web"]);
    assert!(env.root.join("goals/G/web/release.txt").exists());
}

#[test]
fn add_emits_worktree_created_per_repository() {
    let env = Env::new();
    goal_with_api(&env);
    bare(&env, "web", "main");
    bare(&env, "lib", "main");
    env.dk_ok(&["add", "G", "web", "lib"]);
    let ev: Vec<serde_json::Value> = env
        .events()
        .lines()
        .filter_map(|l| serde_json::from_str(l.split_once(" event ")?.1).ok())
        .filter(|e: &serde_json::Value| e["event"] == "worktree.created")
        .collect();
    let added: Vec<&serde_json::Value> = ev.iter().filter(|e| e["data"]["repo"] != "api").collect();
    assert_eq!(added.len(), 2, "{ev:?}");
    for (e, repo) in added.iter().zip(["web", "lib"]) {
        assert_eq!(e["goal"], "G");
        assert_eq!(e["data"]["repo"], repo);
        assert_eq!(e["data"]["branch"], "G");
        assert_eq!(
            e["data"]["path"],
            env.root.join(format!("goals/G/{repo}")).to_str().unwrap()
        );
    }
}

#[test]
fn add_takes_a_prefix_of_the_goal_id() {
    let env = Env::new();
    goal_with_api(&env);
    bare(&env, "web", "main");
    let handle = &goal_id("G")[..4];
    let out = env.dk_ok(&["add", handle, "web"]);
    assert!(out.contains("  web/  worktree on branch G"), "{out}");
    assert!(env.root.join("goals/G/web").is_dir());
    assert!(goal_toml(&env, "G").contains("\"web\""));
}

#[test]
fn setup_runs_after_every_new_worktree_exists_in_the_order_named_and_sees_the_repos_listed() {
    let env = Env::new();
    goal_with_api(&env);
    bare(&env, "web", "main");
    bare(&env, "lib", "main");
    let log = env.base().join("setup.log");
    let body = format!(
        "echo \"$DOCKET_REPO $(pwd) $DOCKET_GOAL $DOCKET_GOAL_DIR $DOCKET_PROJECT_DIR $DOCKET_PORT_OFFSET\" >> {log}\n\
         test -d \"$DOCKET_GOAL_DIR/web\" && test -d \"$DOCKET_GOAL_DIR/lib\" || exit 3\n\
         grep -q '\"lib\"' \"$DOCKET_GOAL_DIR/.goal/goal.toml\" || exit 4",
        log = log.display()
    );
    for repo in ["api", "web", "lib"] {
        script(&env.root.join(format!("overlays/{repo}/setup.sh")), &body);
    }
    env.dk_ok(&["add", "G", "lib", "web"]);
    let g = env.root.join("goals/G");
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    // Only the new repositories, in the order named; the goal's own setup.sh is not run again.
    assert_eq!(
        lines,
        ["lib", "web"]
            .iter()
            .map(|r| format!(
                "{r} {} G {} {} 100",
                g.join(r).display(),
                g.display(),
                env.root.display()
            ))
            .collect::<Vec<_>>()
    );
}

/// Every refusal leaves the goal as it was: `goal.toml`, its folder, and the repositories' branches.
fn assert_refused(env: &Env, args: &[&str], why: &str, before: &str) {
    let out = env.dk(args);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains(why), "{args:?}: {err}");
    assert_eq!(goal_toml(env, "G"), before, "{args:?}");
    api_intact(env);
}

#[test]
fn add_refuses_before_changing_anything() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    let before = goal_toml(&env, "G");

    // Already in the goal.
    assert_refused(&env, &["add", "G", "api"], "already in goal G", &before);
    // Named twice.
    assert_refused(&env, &["add", "G", "web", "web"], "named twice", &before);
    // Unknown.
    assert_refused(
        &env,
        &["add", "G", "web", "nope"],
        "no repository \"nope\"",
        &before,
    );
    // goals/G/web exists.
    write(&env.root.join("goals/G/web/notes.txt"), "mine\n");
    assert_refused(&env, &["add", "G", "web"], "already exists", &before);
    assert_eq!(
        std::fs::read_to_string(env.root.join("goals/G/web/notes.txt")).unwrap(),
        "mine\n"
    );
    std::fs::remove_dir_all(env.root.join("goals/G/web")).unwrap();
    // Both bare and a checkout.
    let other = env.make_remote("both", "main");
    git(
        &env.root.join("repositories"),
        &["clone", "-q", "--bare", other.to_str().unwrap(), "both.git"],
    );
    git(
        &env.root.join("repositories"),
        &["clone", "-q", other.to_str().unwrap(), "both"],
    );
    assert_refused(&env, &["add", "G", "web", "both"], "both", &before);
    // Not active: creating, then closing.
    for state in ["creating", "closing"] {
        let t = before.replace("state = \"active\"", &format!("state = \"{state}\""));
        set_goal_toml(&env, "G", &t);
        assert_refused(&env, &["add", "G", "web"], "not active", &t);
    }
    set_goal_toml(&env, "G", &before);
    // No goal.
    let out = env.dk(&["add", "nope", "web"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("no goal"), "{}", stderr(&out));

    assert_eq!(local_branches(&web), "");
    assert!(!env.root.join("goals/G/web").exists());
    assert_eq!(goal_toml(&env, "G"), before);
}

#[test]
fn a_branch_on_origin_rolls_back_this_calls_worktrees_only() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    let lib = bare(&env, "lib", "main");
    // lib's remote already has a branch G.
    git(
        &env.base().join("seed-lib"),
        &["push", "-q", "origin", "HEAD:refs/heads/G"],
    );
    let before = goal_toml(&env, "G");

    let out = env.dk(&["add", "G", "web", "lib"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("lib: branch \"G\" already exists on origin"),
        "{err}"
    );
    assert!(err.contains("Nothing was added"), "{err}");
    // web was made and taken back again.
    assert!(!env.root.join("goals/G/web").exists());
    assert!(!env.root.join("goals/G/lib").exists());
    assert_eq!(local_branches(&web), "");
    assert_eq!(local_branches(&lib), "");
    assert_eq!(git(&web, &["worktree", "list"]).lines().count(), 1);
    assert_eq!(goal_toml(&env, "G"), before);
    api_intact(&env);
}

#[test]
fn a_local_branch_stops_add() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    git(&web, &["branch", "G", "origin/main"]);
    let before = goal_toml(&env, "G");
    let out = env.dk(&["add", "G", "web"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("web: branch \"G\" already exists locally"),
        "{}",
        stderr(&out)
    );
    assert!(!env.root.join("goals/G/web").exists());
    assert_eq!(goal_toml(&env, "G"), before);
    api_intact(&env);
}

#[test]
fn a_failed_fetch_stops_add_without_a_local_fallback() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    std::fs::rename(env.remote("web"), env.base().join("gone.git")).unwrap();
    let before = goal_toml(&env, "G");
    let out = env.dk(&["add", "G", "web"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("fetching origin failed"),
        "{}",
        stderr(&out)
    );
    assert!(!env.root.join("goals/G/web").exists());
    assert_eq!(local_branches(&web), "");
    assert_eq!(goal_toml(&env, "G"), before);
    api_intact(&env);
}

#[test]
fn a_failing_setup_rolls_back_shows_its_output_and_leaves_the_other_worktrees() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    let lib = bare(&env, "lib", "main");
    script(
        &env.root.join("overlays/lib/setup.sh"),
        "echo installing\necho 'npm ERR! no network' >&2\nexit 7",
    );
    let before = goal_toml(&env, "G");
    let out = env.dk(&["add", "G", "web", "lib"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("exit code 7"), "{err}");
    assert!(
        err.contains("installing") && err.contains("npm ERR! no network"),
        "{err}"
    );
    assert!(err.contains("Nothing was added"), "{err}");
    for (r, name) in [(&web, "web"), (&lib, "lib")] {
        assert_eq!(local_branches(r), "", "{name}");
        assert_eq!(git(r, &["worktree", "list"]).lines().count(), 1, "{name}");
        assert!(!env.root.join("goals/G").join(name).exists());
    }
    assert_eq!(goal_toml(&env, "G"), before);
    api_intact(&env);
}

#[test]
fn a_failed_rollback_lists_what_was_left_behind() {
    let env = Env::new();
    goal_with_api(&env);
    bare(&env, "web", "main");
    // setup.sh makes the goal folder read-only, so the new worktree cannot be removed.
    script(
        &env.root.join("overlays/web/setup.sh"),
        "chmod 555 \"$DOCKET_GOAL_DIR\"\nexit 1",
    );
    let out = env.dk(&["add", "G", "web"]);
    let g = env.root.join("goals/G");
    std::fs::set_permissions(&g, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("Rolling back failed; left behind:"), "{err}");
    assert!(
        err.contains(&format!("worktree {}", g.join("web").display())),
        "{err}"
    );
}

#[test]
fn done_closes_a_goal_listing_a_repository_whose_worktree_is_missing() {
    let env = Env::new();
    goal_with_api(&env);
    git(
        &env.root.join("goals/G/api"),
        &["push", "-q", "origin", "G"],
    );
    let web = bare(&env, "web", "main");
    // As a `dk add` killed after listing web leaves it: listed, no worktree, no branch.
    let t = goal_toml(&env, "G").replace("\"api\"", "\"api\", \"web\"");
    set_goal_toml(&env, "G", &t);
    assert!(goal_toml(&env, "G").contains("\"web\""));
    env.dk_ok(&["done", "G"]);
    assert!(!env.root.join("goals/G").exists());
    assert_eq!(local_branches(&web), "");

    // Killed after the worktree was made: listed, worktree and branch there; done removes both.
    env.dk_ok(&["new", "H", "goal", "--repo", "api"]);
    git(
        &env.root.join("goals/H/api"),
        &["push", "-q", "origin", "H"],
    );
    let t = goal_toml(&env, "H").replace("\"api\"", "\"api\", \"web\"");
    set_goal_toml(&env, "H", &t);
    let wt = env.root.join("goals/H/web");
    git(
        &web,
        &[
            "worktree",
            "add",
            "-q",
            "--no-track",
            "-b",
            "H",
            wt.to_str().unwrap(),
            "origin/main",
        ],
    );
    env.dk_ok(&["done", "H", "--force"]);
    assert!(!env.root.join("goals/H").exists());
    assert_eq!(local_branches(&web), "");
    assert_eq!(git(&web, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn done_waits_for_a_running_add_and_then_closes_what_it_added() {
    let env = Env::new();
    goal_with_api(&env);
    let web = bare(&env, "web", "main");
    let started = env.base().join("started");
    // setup.sh signals it runs, waits, and then writes into its worktree, which must still be there.
    script(
        &env.root.join("overlays/web/setup.sh"),
        &format!("touch {}\nsleep 2\necho ok > ready.txt", started.display()),
    );
    let add = env
        .cmd(&env.root, &["add", "G", "web"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    assert!(wait_for(20, || started.exists()), "setup.sh never ran");
    let done = env.dk(&["done", "G", "--force"]);
    let add = add.wait_with_output().unwrap();
    assert!(add.status.success(), "dk add: {}", stderr(&add));
    assert!(done.status.success(), "dk done: {}", stderr(&done));
    assert!(!env.root.join("goals/G").exists());
    assert_eq!(local_branches(&web), "");
    assert_eq!(git(&web, &["worktree", "list"]).lines().count(), 1);
}
