//! `dk new` and `dk done`: the goal workspace, all-or-nothing creation, and safe closing.

mod common;
use common::*;
use std::path::Path;

fn branch_exists(repo: &Path, b: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{b}"),
        ])
        .status()
        .unwrap()
        .success()
}

#[test]
fn new_creates_the_workspace_from_the_forge_default_branch() {
    let env = Env::new();
    let api = env.repo("api", "develop");
    std::fs::write(api.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(api.join("build.log"), "x\n").unwrap();
    std::fs::write(api.join(".worktreeinclude"), ".env\nREADME.md\n").unwrap();

    let out = env.dk_ok(&[
        "new",
        "ACME-1",
        "Retry uploads on 503\n\nDetails.",
        "--repo",
        "api",
    ]);
    assert!(out.contains("Created goal ACME-1"));
    let g = env.root.join("goals/ACME-1");
    assert_eq!(
        std::fs::read_to_string(g.join("GOAL.md")).unwrap(),
        "Retry uploads on 503\n\nDetails.\n"
    );
    let toml = std::fs::read_to_string(g.join(".goal/goal.toml")).unwrap();
    assert!(toml.contains("state = \"active\""), "{toml}");
    assert!(toml.contains("title = \"Retry uploads on 503\""));
    assert_eq!(
        git(&g.join("api"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "ACME-1"
    );
    // Based on origin/develop, the forge's default.
    assert_eq!(
        git(&g.join("api"), &["rev-parse", "HEAD"]),
        git(&api, &["rev-parse", "origin/develop"])
    );
    // .worktreeinclude: ignored and listed is copied; listed but tracked is git's; ignored but not listed is not.
    assert_eq!(
        std::fs::read_to_string(g.join("api/.env")).unwrap(),
        "SECRET=1\n"
    );
    assert!(!g.join("api/build.log").exists());
    // The project root's .gitignore is untouched here (not a git repository), events were emitted.
    let ev = env.events();
    assert!(ev.contains("\"event\":\"worktree.created\""), "{ev}");
    assert!(ev.contains("\"event\":\"goal.created\""), "{ev}");
}

#[test]
fn new_follows_a_changed_default_branch() {
    let env = Env::new();
    let api = env.repo("api", "develop");
    // The forge's default moves to main after the clone: origin/HEAD in the clone is stale.
    let seed = env.base().join("seed-api");
    git(&seed, &["checkout", "-q", "-b", "main"]);
    std::fs::write(seed.join("main.txt"), "m\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "main"]);
    git(&seed, &["push", "-q", "origin", "main"]);
    git(
        &env.remote("api"),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    assert_eq!(
        git(
            &api,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]
        ),
        "origin/develop"
    );

    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    assert!(
        env.root.join("goals/G/api/main.txt").exists(),
        "branch should start from the new default, main"
    );
}

#[test]
fn new_uses_the_base_override() {
    let env = Env::new();
    let _api = env.repo("api", "main");
    let seed = env.base().join("seed-api");
    git(&seed, &["checkout", "-q", "-b", "release"]);
    std::fs::write(seed.join("release.txt"), "r\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "release"]);
    git(&seed, &["push", "-q", "origin", "release"]);
    let cfg = env.root.join("docket.toml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("{text}\n[repos.api]\nbase = \"release\"\n")).unwrap();

    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    assert!(env.root.join("goals/G/api/release.txt").exists());
}

#[test]
fn new_rolls_back_everything_when_a_later_repository_fails() {
    let env = Env::new();
    let api = env.repo("api", "main");
    let _web = env.repo("web", "main");
    // The goal's branch already exists on web's remote.
    let seed = env.base().join("seed-web");
    git(&seed, &["push", "-q", "origin", "main:G"]);

    let out = env.dk(&["new", "G", "goal", "--repo", "api", "--repo", "web"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("already exists on origin"), "{err}");
    assert!(err.contains("Nothing was created"), "{err}");
    assert!(!env.root.join("goals/G").exists());
    assert!(
        !branch_exists(&api, "G"),
        "api's branch must be rolled back"
    );
    assert_eq!(git(&api, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn new_stops_when_the_fetch_fails() {
    let env = Env::new();
    let api = env.repo("api", "main");
    git(
        &api,
        &["remote", "set-url", "origin", "/nonexistent/remote.git"],
    );
    let out = env.dk(&["new", "G", "goal", "--repo", "api"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("fetching origin failed"),
        "{}",
        stderr(&out)
    );
    assert!(!env.root.join("goals/G").exists());
    assert!(!branch_exists(&api, "G"));
}

#[test]
fn new_refuses_an_existing_or_archived_slug() {
    let env = Env::new();
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let out = env.dk(&["new", "G", "again", "--repo", "api"]);
    assert!(stderr(&out).contains("already exists"));
    env.dk_ok(&["done", "G"]);
    let out = env.dk(&["new", "G", "again", "--repo", "api"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("closed goal"), "{}", stderr(&out));
}

#[test]
fn a_goal_left_in_creating_shows_as_incomplete() {
    let env = Env::new();
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let p = env.root.join("goals/G/.goal/goal.toml");
    let t = std::fs::read_to_string(&p)
        .unwrap()
        .replace("state = \"active\"", "state = \"creating\"");
    std::fs::write(&p, t).unwrap();
    let ls = env.ls_json();
    assert_eq!(ls[0]["status"], "incomplete");
    // dk done --force removes it.
    env.dk_ok(&["done", "G", "--force"]);
    assert!(!env.root.join("goals/G").exists());
}

#[test]
fn done_refuses_uncommitted_work_and_force_goes_on() {
    let env = Env::new();
    let api = env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    std::fs::write(env.root.join("goals/G/api/new.txt"), "work\n").unwrap();

    let out = env.dk(&["done", "G"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("uncommitted changes"),
        "{}",
        stderr(&out)
    );
    assert!(env.root.join("goals/G/api/new.txt").exists());

    let out = env.dk(&["done", "G", "--force"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("closing anyway"));
    assert!(!env.root.join("goals/G").exists());
    assert!(!branch_exists(&api, "G"));
    let archive = env.root.join("goals/.archive/G");
    assert!(archive.join("GOAL.md").exists());
    assert!(std::fs::read_to_string(archive.join(".goal/goal.toml"))
        .unwrap()
        .contains("state = \"done\""));
    assert!(env.events().contains("\"event\":\"goal.done\""));
}

#[test]
fn done_refuses_unpushed_commits_until_they_are_pushed() {
    let env = Env::new();
    let api = env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    std::fs::write(wt.join("f.txt"), "1\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "work"]);

    let out = env.dk(&["done", "G"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("not pushed"), "{}", stderr(&out));

    git(&wt, &["push", "-q", "origin", "G"]);
    // Pushed, but the forge says its PR is open.
    env.set_forge(r#"{"G": {"number": 7, "state": "open", "url": "https://forge/pr/7", "head_sha": "x", "ci": "pending"}}"#);
    let out = env.dk(&["done", "G"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("PR #7 is open"), "{}", stderr(&out));

    env.set_forge("{}");
    env.dk_ok(&["done", "G"]);
    assert!(!branch_exists(&api, "G"));
    // Not merged: the remote branch stays.
    assert!(git(&env.remote("api"), &["branch", "--list", "G"]).contains('G'));
}

#[test]
fn done_accepts_a_squash_merged_branch_whose_remote_branch_was_deleted() {
    let env = Env::new();
    let api = env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    std::fs::write(wt.join("f.txt"), "1\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "work"]);
    git(&wt, &["push", "-q", "origin", "G"]);
    let head = git(&wt, &["rev-parse", "HEAD"]);
    // The forge squash-merged it into main and deleted the branch.
    let seed = env.base().join("seed-api");
    git(&seed, &["pull", "-q", "origin", "main"]);
    std::fs::write(seed.join("f.txt"), "1\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "squash"]);
    git(&seed, &["push", "-q", "origin", "main"]);
    git(&env.remote("api"), &["branch", "-D", "G"]);
    env.set_forge(&format!(r#"{{"G": {{"number": 8, "state": "merged", "url": "u", "head_sha": "{head}", "ci": "passing"}}}}"#));

    let ls = env.ls_json();
    assert_eq!(ls[0]["status"], "merged");
    env.dk_ok(&["done", "G"]);
    assert!(!env.root.join("goals/G").exists());
    assert!(!branch_exists(&api, "G"));
}

#[test]
fn done_deletes_the_remote_branch_only_after_a_merge() {
    let env = Env::new();
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    let wt = env.root.join("goals/G/api");
    std::fs::write(wt.join("f.txt"), "1\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-qm", "work"]);
    git(&wt, &["push", "-q", "origin", "G"]);
    let head = git(&wt, &["rev-parse", "HEAD"]);
    env.set_forge(&format!(r#"{{"G": {{"number": 9, "state": "merged", "url": "u", "head_sha": "{head}", "ci": "passing"}}}}"#));
    let out = env.dk_ok(&["done", "G"]);
    assert!(out.contains("deleted origin/G"), "{out}");
    assert!(git(&env.remote("api"), &["branch", "--list", "G"]).is_empty());
}

#[test]
fn done_finishes_a_close_that_stopped_partway() {
    let env = Env::new();
    let api = env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    // Stopped after removing the worktree, in state closing.
    let p = env.root.join("goals/G/.goal/goal.toml");
    let t = std::fs::read_to_string(&p)
        .unwrap()
        .replace("state = \"active\"", "state = \"closing\"");
    std::fs::write(&p, t).unwrap();
    git(
        &api,
        &[
            "worktree",
            "remove",
            "--force",
            env.root.join("goals/G/api").to_str().unwrap(),
        ],
    );
    assert_eq!(env.ls_json()[0]["status"], "closing");
    env.dk_ok(&["done", "G"]);
    assert!(!env.root.join("goals/G").exists());
    assert!(!branch_exists(&api, "G"));

    // Stopped after archiving: only the folder is left.
    env.dk_ok(&["new", "H", "goal", "--repo", "api"]);
    env.dk_ok(&["done", "H"]);
    std::fs::create_dir_all(env.root.join("goals/H/leftover")).unwrap();
    let out = env.dk_ok(&["done", "H"]);
    assert!(out.contains("Finished closing H"));
    assert!(!env.root.join("goals/H").exists());
}

#[test]
fn ls_shows_forge_failures_as_unknown_without_blocking() {
    let env = Env::new();
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "goal", "--repo", "api"]);
    env.set_forge(r#"{"G": {"error": "gh: not logged in"}}"#);
    let t = std::time::Instant::now();
    let out = env.dk_ok(&["ls"]);
    assert!(t.elapsed().as_secs() < 10);
    assert!(out.contains('?'), "{out}");
    let ls = env.ls_json();
    assert!(ls[0]["repos"][0]["forge_error"]
        .as_str()
        .unwrap()
        .contains("not logged in"));
}

#[test]
fn init_ignores_goals_in_a_project_that_is_a_git_repository() {
    let env = Env::new();
    git(&env.root, &["init", "-q"]);
    env.dk_ok(&["init"]);
    let gi = std::fs::read_to_string(env.root.join(".gitignore")).unwrap();
    assert!(gi.lines().any(|l| l == "/goals/"), "{gi}");
}
