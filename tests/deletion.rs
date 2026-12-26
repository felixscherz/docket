//! docs/specs/projects.md: Removing checkouts, Deleting a workspace, and When the project is unreadable.

mod common;
use common::{git, Env};
use std::path::Path;
use std::time::Duration;

fn record(dir: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(dir.join(".docket/workspace.toml")).unwrap()).unwrap()
}

fn write_ignored(p: &Path, text: &str) {
    std::fs::write(p, text).unwrap();
}

fn break_project(p: &Path) -> String {
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(p.join("docket.toml"), format!("{t}\nfrobnicate = 1\n")).unwrap();
    t
}

#[test]
fn dk_ws_rm_by_slug_and_by_path_and_refusing_other_folders() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "a"]).ok();
    e.dk_in(&p, &["ws", "new", "b"]).ok();
    e.dk_in(&p, &["ws", "rm", "a"]).ok();
    assert!(!p.join("workspaces/a").exists());
    // A relative path, from the project.
    e.dk_in(&p, &["ws", "rm", "workspaces/b"]).ok();
    assert!(!p.join("workspaces/b").exists());
    // "." in the project folder, and a plain folder.
    let out = e.dk_in(&p, &["ws", "rm", "."]);
    out.fails();
    assert_eq!(
        out.stderr.trim(),
        format!("dk: {} is not a workspace", p.display())
    );
    let plain = p.join("workspaces/plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("notes.txt"), "mine").unwrap();
    let out = e.dk_in(&p, &["ws", "rm", plain.to_str().unwrap()]);
    out.fails();
    assert!(out
        .stderr
        .contains(&format!("{} is not a workspace", plain.display())));
    assert!(plain.join("notes.txt").exists());
    let out = e.dk_in(&p, &["ws", "rm", "plain"]);
    assert!(out.stderr.contains("is not a workspace"), "{}", out.stderr);
    // A slug nobody has, and no folder.
    let out = e.dk_in(&p, &["ws", "rm", "nope"]);
    assert!(
        out.stderr
            .contains(&format!("no workspace nope in {}", p.display())),
        "{}",
        out.stderr
    );
}

#[test]
fn leftover_folders_from_step_two_are_removed_even_in_an_unreadable_project() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "first"]).ok();
    let clone = p.join("repositories/api");
    // Only .docket/.
    let lo = p.join("workspaces/lo");
    std::fs::create_dir_all(lo.join(".docket")).unwrap();
    // A .git file naming a worktree entry that points back (the "." checkout's start).
    let lo2 = p.join("workspaces/lo2");
    git(
        &clone,
        &[
            "worktree",
            "add",
            "-q",
            "--no-checkout",
            "--detach",
            lo2.to_str().unwrap(),
        ],
    );
    std::fs::create_dir_all(lo2.join(".docket")).unwrap();
    let saved = break_project(&p);
    e.dk_in(&p, &["ws", "rm", "lo"]).ok();
    assert!(!lo.exists());
    let out = e.dk_in(&p, &["ws", "rm", lo2.to_str().unwrap()]);
    out.ok();
    assert!(!lo2.exists());
    assert!(!git(&clone, &["worktree", "list"]).contains("lo2"));
    // dk ws ls there lists the workspace and the reason.
    let ls = e.dk_in(&p, &["ws", "ls", "--project", p.to_str().unwrap()]);
    ls.ok();
    assert!(
        ls.stdout.contains("unreadable") && ls.stdout.contains("frobnicate"),
        "{}",
        ls.stdout
    );
    assert!(ls.stdout.contains("first"), "{}", ls.stdout);
    std::fs::write(p.join("docket.toml"), saved).unwrap();
    // A .git file whose entry does not point back is refused.
    let lo3 = p.join("workspaces/lo3");
    std::fs::create_dir_all(&lo3).unwrap();
    std::fs::write(
        lo3.join(".git"),
        format!("gitdir: {}/.git/worktrees/first\n", clone.display()),
    )
    .unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "lo3"]);
    assert!(out.stderr.contains("is not a workspace"), "{}", out.stderr);
    assert!(lo3.exists());
}

#[test]
fn an_unreadable_project_stops_deletion_at_its_hooks_unless_forced() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "a"]).ok();
    e.dk_in(&p, &["ws", "new", "b"]).ok();
    break_project(&p);
    let out = e.dk_in(&p, &["ws", "rm", "a"]);
    out.fails();
    assert!(
        out.stderr
            .contains("the project's before_delete hooks cannot be read"),
        "{}",
        out.stderr
    );
    let a = p.join("workspaces/a");
    assert_eq!(record(&a)["state"].as_str(), Some("deleting"));
    e.dk_in(&p, &["ws", "rm", "a", "--force"]).ok();
    assert!(!a.exists());
    e.dk_in(
        &p,
        &[
            "ws",
            "rm",
            p.join("workspaces/b").to_str().unwrap(),
            "--force",
        ],
    )
    .ok();
    assert!(!p.join("workspaces/b").exists());
    assert!(git(&p.join("repositories/api"), &["branch", "--list", "a", "b"]).is_empty());
}

#[test]
fn checkouts_mid_merge_rebase_bisect_and_locked_are_removed_with_their_branches() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    for s in ["merge", "rebase", "bisect", "locked"] {
        e.dk_in(&p, &["ws", "new", s]).ok();
    }
    let c = |s: &str| p.join(format!("workspaces/{s}/api"));
    // Two conflicting commits.
    let conflict = |dir: &Path, other: &str| {
        git(dir, &["checkout", "-q", "-b", other]);
        write_ignored(&dir.join("README.md"), "theirs\n");
        git(dir, &["commit", "-q", "-am", "theirs"]);
        git(dir, &["checkout", "-q", "-"]);
        write_ignored(&dir.join("README.md"), "ours\n");
        git(dir, &["commit", "-q", "-am", "ours"]);
    };
    conflict(&c("merge"), "m-other");
    let _ = std::process::Command::new("git")
        .args(["merge", "m-other"])
        .current_dir(c("merge"))
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output();
    assert!(!git(&c("merge"), &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_empty());
    conflict(&c("rebase"), "r-other");
    let _ = std::process::Command::new("git")
        .args(["rebase", "r-other"])
        .current_dir(c("rebase"))
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output();
    git(&c("bisect"), &["bisect", "start"]);
    git(&c("bisect"), &["bisect", "bad"]);
    git(&clone, &["worktree", "lock", c("locked").to_str().unwrap()]);
    for s in ["merge", "rebase", "bisect", "locked"] {
        let out = e.dk_in(&p, &["ws", "rm", s]);
        out.ok();
        assert!(!p.join(format!("workspaces/{s}")).exists(), "{s}");
        assert!(
            git(&clone, &["branch", "--list", s]).is_empty(),
            "branch {s} deleted"
        );
    }
    assert_eq!(git(&clone, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn branches_missing_checked_out_elsewhere_and_a_missing_clone() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    let clone = p.join("repositories/api");
    e.dk_in(&p, &["ws", "new", "gone", "--repo", "api"]).ok();
    e.dk_in(&p, &["ws", "new", "busy", "--repo", "api"]).ok();
    e.dk_in(&p, &["ws", "new", "lost", "--repo", "api", "--repo", "web"])
        .ok();
    // A branch that is not there any more is skipped.
    git(
        &p.join("workspaces/gone/api"),
        &["checkout", "-q", "--detach"],
    );
    git(&clone, &["branch", "-D", "gone"]);
    e.dk_in(&p, &["ws", "rm", "gone"]).ok();
    assert!(!p.join("workspaces/gone").exists());
    // A branch checked out in another worktree (the clone) is kept, with its message.
    git(
        &p.join("workspaces/busy/api"),
        &["checkout", "-q", "--detach"],
    );
    git(&clone, &["checkout", "-q", "busy"]);
    let out = e.dk_in(&p, &["ws", "rm", "busy"]);
    out.ok();
    assert!(
        out.stdout.contains(&format!(
            "kept branch busy of api: it is checked out in {}",
            clone.display()
        )),
        "{}",
        out.stdout
    );
    assert!(!git(&clone, &["branch", "--list", "busy"]).is_empty());
    git(&clone, &["checkout", "-q", "main"]);
    // A clone that is gone: its checkout removed directly, with a warning.
    let web = p.join("repositories/web");
    let moved = e.root().join("web-moved");
    std::fs::rename(&web, &moved).unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "lost"]);
    out.ok();
    assert!(
        out.stdout.contains(&format!(
            "clone {} of web is missing; removed its checkout",
            web.display()
        )),
        "{}",
        out.stdout
    );
    assert!(!p.join("workspaces/lost").exists());
    assert!(git(&clone, &["branch", "--list", "lost"]).is_empty());
}

#[test]
fn a_rerun_finishes_a_dot_checkout_whose_branch_is_already_deleted() {
    let e = Env::serving();
    let bare = e.remote("app");
    let clone = e.root().join("app");
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            clone.to_str().unwrap(),
        ],
    );
    e.dk_in(&clone, &["init"]).ok();
    e.dk_in(&clone, &["ws", "new", "w"]).ok();
    let w = e.root().join("app-workspaces/w");
    // As if dk serve stopped after step 2 of Removing checkouts: deleting, HEAD detached, the branch deleted.
    let mut r = record(&w);
    r["state"] = toml::Value::String("deleting".into());
    std::fs::write(
        w.join(".docket/workspace.toml"),
        toml::to_string(&r).unwrap(),
    )
    .unwrap();
    std::fs::write(w.join(".docket/removing"), "").unwrap();
    let head = git(&w, &["rev-parse", "HEAD"]);
    git(&w, &["update-ref", "--no-deref", "HEAD", &head]);
    git(&clone, &["branch", "-D", "w"]);
    e.dk_in(&clone, &["ws", "rm", "w"]).ok();
    assert!(!w.exists());
    assert_eq!(git(&clone, &["worktree", "list"]).lines().count(), 1);
}

fn hanging_serve(e: &mut Env) {
    e.kill_serve();
    let fake = e.fake_git_dir();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
}

#[test]
fn dk_ws_rm_waits_past_ten_seconds_for_a_creation() {
    let mut e = Env::serving_with_short_timeouts();
    let p = e.project("proj", &["api"]);
    hanging_serve(&mut e);
    std::fs::write(e.root().join("hang-fetch"), "").unwrap();
    let create = e.spawn_dk_out(&p, &["ws", "new", "w"]);
    e.until("the fetch", || e.root().join("fetch-hanging").exists());
    let rm = e.spawn_dk_out(&p, &["ws", "rm", "w"]);
    // DOCKET_TIMEOUT_SCALE makes 10 seconds 0.5; it waits well past that.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(p.join("workspaces/w").exists());
    std::fs::remove_file(e.root().join("hang-fetch")).unwrap();
    assert!(create.wait_with_output().unwrap().status.success());
    let out = rm.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!p.join("workspaces/w").exists());
}

#[test]
fn dk_ws_rm_waiting_on_a_creation_that_rolls_back_finds_no_workspace() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    hanging_serve(&mut e);
    std::fs::write(e.root().join("hang-fetch"), "").unwrap();
    std::fs::write(e.root().join("fail-fetch"), "").unwrap();
    let create = e.spawn_dk_out(&p, &["ws", "new", "w"]);
    e.until("the fetch", || e.root().join("fetch-hanging").exists());
    let rm = e.spawn_dk_out(&p, &["ws", "rm", "w"]);
    std::thread::sleep(Duration::from_millis(300));
    std::fs::remove_file(e.root().join("hang-fetch")).unwrap();
    let c = create.wait_with_output().unwrap();
    assert!(!c.status.success());
    assert!(String::from_utf8_lossy(&c.stderr).contains("fetch failed"));
    let out = rm.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains(&format!("no workspace w in {}", p.display())),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!p.join("workspaces/w").exists());
}

#[test]
fn sessions_and_dk_ws_show_in_an_unreadable_project() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"projects\"\n{t}\n[launchers]\nprojects = {{ acp = [\"/nowhere\"] }}\n"
        ),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    break_project(&p);
    // The user's harness and launcher, not the project's.
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w"]));
    assert_eq!(
        e.record(&p.join("workspaces/w"), &id)["harness"].as_str(),
        Some("fake")
    );
    // A harness nobody but the project has: the reason the project is unreadable.
    let out = e.dk_in(&p, &["session", "new", "w", "--harness", "projects"]);
    out.fails();
    assert!(out.stderr.contains("frobnicate"), "{}", out.stderr);
    let show = e.dk_in(&p, &["ws", "show", "w"]);
    show.ok();
    assert!(
        show.stdout.contains("state = \"active\""),
        "{}",
        show.stdout
    );
}

#[test]
fn a_checkout_folder_that_is_not_a_registered_worktree_goes_with_the_workspace_and_a_warning() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = p.join("workspaces/w");
    // The worktree goes, and a folder of someone else's takes its place.
    git(
        &clone,
        &[
            "worktree",
            "remove",
            "--force",
            w.join("api").to_str().unwrap(),
        ],
    );
    std::fs::create_dir_all(w.join("api")).unwrap();
    std::fs::write(w.join("api/notes.txt"), "mine").unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(
        out.stdout.contains(&format!(
            "{}: not a checkout of api's clone; removed with the workspace folder",
            w.join("api").display()
        )),
        "{}",
        out.stdout
    );
    assert!(
        !w.exists(),
        "deleting removes everything in the workspace folder"
    );
}

#[test]
fn a_symlink_at_a_checkout_path_is_removed_as_a_link_and_the_clone_is_untouched() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    std::fs::write(clone.join("uncommitted.txt"), "keep me").unwrap();
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = p.join("workspaces/w");
    git(
        &clone,
        &[
            "worktree",
            "remove",
            "--force",
            w.join("api").to_str().unwrap(),
        ],
    );
    std::os::unix::fs::symlink(&clone, w.join("api")).unwrap();
    let head = git(&clone, &["symbolic-ref", "HEAD"]);
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(
        out.stdout.contains(&format!(
            "{} was a symlink, not a checkout of api; removed the link",
            w.join("api").display()
        )),
        "{}",
        out.stdout
    );
    assert!(!w.exists());
    assert!(clone.join("README.md").exists(), "tracked files kept");
    assert_eq!(
        std::fs::read_to_string(clone.join("uncommitted.txt")).unwrap(),
        "keep me"
    );
    assert_eq!(
        git(&clone, &["symbolic-ref", "HEAD"]),
        head,
        "HEAD not detached"
    );
    assert_eq!(
        git(&clone, &["status", "--porcelain"]),
        "?? uncommitted.txt"
    );

    // A symlink on the way to a nested checkout path: not followed either.
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        t.replacen("[repos.api]\n", "[repos.api]\ncheckout = \"src/api\"\n", 1),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "v"]).ok();
    let v = p.join("workspaces/v");
    git(
        &clone,
        &[
            "worktree",
            "remove",
            "--force",
            v.join("src/api").to_str().unwrap(),
        ],
    );
    std::fs::remove_dir(v.join("src")).unwrap();
    let outside = e.root().join("outside");
    std::fs::create_dir_all(outside.join("api")).unwrap();
    std::fs::write(outside.join("api/precious.txt"), "p").unwrap();
    std::os::unix::fs::symlink(&outside, v.join("src")).unwrap();
    e.dk_in(&p, &["ws", "rm", "v"]).ok();
    assert!(!v.exists());
    assert!(outside.join("api/precious.txt").exists());
}

#[test]
fn deleting_never_gets_stuck_on_a_new_clone_or_a_clone_git_cannot_read() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    e.dk_in(&p, &["ws", "new", "x", "--repo", "web"]).ok();
    // A clone made again: it knows nothing of w's checkout.
    let clone = p.join("repositories/api");
    std::fs::remove_dir_all(&clone).unwrap();
    e.dk_in(&p, &["repo", "clone", "api"]).ok();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(
        out.stdout.contains("not a checkout of api's clone"),
        "{}",
        out.stdout
    );
    assert!(!p.join("workspaces/w").exists());
    assert_eq!(git(&clone, &["worktree", "list"]).lines().count(), 1);
    // A clone whose worktrees git cannot list.
    let web = p.join("repositories/web");
    std::fs::write(web.join(".git/HEAD"), "garbage\n").unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "x"]);
    out.ok();
    assert!(
        out.stdout
            .contains("cannot list the worktrees of web's clone"),
        "{}",
        out.stdout
    );
    assert!(!p.join("workspaces/x").exists());
}

#[test]
fn a_rollback_leaves_what_it_did_not_make() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    e.kill_serve();
    let fake = e.fake_git_dir();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
    std::fs::write(e.root().join("hang-fetch"), "").unwrap();
    std::fs::write(e.root().join("fail-fetch"), "").unwrap();
    let add = e.spawn_dk_out(&p, &["ws", "add", "w", "web"]);
    e.until("the fetch", || e.root().join("fetch-hanging").exists());
    // After dk ws add checked the path, something else puts a folder there.
    std::fs::create_dir_all(w.join("web")).unwrap();
    std::fs::write(w.join("web/notes.txt"), "precious").unwrap();
    std::fs::remove_file(e.root().join("hang-fetch")).unwrap();
    let out = add.wait_with_output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!(
            "{}: not a checkout of web's clone; left as it is",
            w.join("web").display()
        )),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(w.join("web/notes.txt")).unwrap(),
        "precious"
    );
}

#[test]
fn a_dot_checkout_that_cannot_be_removed_is_reported_and_a_rerun_finishes() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::serving();
    let bare = e.remote("app");
    let clone = e.root().join("app");
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            clone.to_str().unwrap(),
        ],
    );
    e.dk_in(&clone, &["init"]).ok();
    e.dk_in(&clone, &["ws", "new", "w"]).ok();
    let w = e.root().join("app-workspaces/w");
    // A folder git cannot empty.
    let stuck = w.join("stuck");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("f"), "f").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = e.dk_in(&clone, &["ws", "rm", "w"]);
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
    out.fails();
    assert!(
        out.stderr
            .contains(&format!("{}: Permission denied", stuck.display())),
        "the failure is reported: {}",
        out.stderr
    );
    assert_eq!(
        record(&w)["state"].as_str(),
        Some("deleting"),
        "the record stays"
    );
    assert!(
        out.stderr.contains("run dk ws rm again to continue"),
        "{}",
        out.stderr
    );
    e.dk_in(&clone, &["ws", "rm", "w"]).ok();
    assert!(!w.exists());
}

#[test]
fn a_rollback_reports_the_branches_it_kept() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    e.kill_serve();
    let fake = e.fake_git_dir();
    // The fake git also fails `worktree add` while `fail-add` exists, after the branch is made.
    let script = std::fs::read_to_string(fake.join("git")).unwrap();
    let r = e.root().display().to_string();
    std::fs::write(
        fake.join("git"),
        script.replacen(
            "#!/bin/sh\n",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = worktree ] && [ \"$2\" = add ] && [ -e '{r}/fail-add' ]; then \
                 git -C '{c}' checkout -q --ignore-other-worktrees s 2>/dev/null; echo 'add failed' >&2; exit 1; fi\n",
                c = clone.display()
            ),
            1,
        ),
    )
    .unwrap();
    let path = e.path_with(&fake);
    e.start_serve_with(&[("PATH", &path)]);
    std::fs::write(e.root().join("fail-add"), "").unwrap();
    let out = e.dk_in(&p, &["ws", "new", "s"]);
    out.fails();
    assert!(out.stderr.contains("add failed"), "{}", out.stderr);
    assert!(
        out.stderr.contains(&format!(
            "kept branch s of api: it is checked out in {}",
            clone.display()
        )),
        "{}",
        out.stderr
    );
    git(&clone, &["checkout", "-q", "main"]);
}

#[test]
fn a_session_start_against_a_deleted_workspace_leaves_nothing_behind() {
    let mut e = Env::serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = p.join("workspaces/w");
    // dk ws rm holds the lock in a hook while a session start waits for it (10 seconds, unscaled).
    let gate = e.root().join("hook-gate");
    std::fs::write(&gate, "").unwrap();
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "{t}\n[[before_delete]]\nrun = \"touch '{r}/in-hook'; while [ -e '{g}' ]; do sleep 0.05; done\"\n",
            r = e.root().display(),
            g = gate.display()
        ),
    )
    .unwrap();
    e.kill_serve();
    e.start_serve_with(&[("DOCKET_TIMEOUT_SCALE", "1")]);
    let rm = e.spawn_dk_out(&p, &["ws", "rm", "w"]);
    e.until("the hook", || e.root().join("in-hook").exists());
    let start = e.spawn_dk_out(&p, &["session", "new", "w"]);
    std::thread::sleep(Duration::from_millis(500));
    std::fs::remove_file(&gate).unwrap();
    assert!(rm.wait_with_output().unwrap().status.success());
    let out = start.wait_with_output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("no workspace w in {}", p.display())),
        "{err}"
    );
    assert!(!w.exists(), "no .docket/ made again");
}

fn set_record_checkout(w: &Path, repo: &str, checkout: &str) {
    let mut r = record(w);
    r["repos"][repo]["checkout"] = toml::Value::String(checkout.into());
    std::fs::write(
        w.join(".docket/workspace.toml"),
        toml::to_string(&r).unwrap(),
    )
    .unwrap();
}

#[test]
fn a_missing_clone_never_leads_removal_through_a_symlinked_parent() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        t.replacen("[repos.api]\n", "[repos.api]\ncheckout = \"libs/api\"\n", 1),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = p.join("workspaces/w");
    std::fs::rename(p.join("repositories/api"), e.root().join("moved-clone")).unwrap();
    let outside = e.root().join("outside");
    std::fs::create_dir_all(outside.join("api")).unwrap();
    std::fs::write(outside.join("api/precious.txt"), "p").unwrap();
    std::fs::remove_dir_all(w.join("libs")).unwrap();
    std::os::unix::fs::symlink(&outside, w.join("libs")).unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(
        out.stdout
            .contains("of api is missing; removed its checkout"),
        "{}",
        out.stdout
    );
    assert!(!w.exists());
    assert!(outside.join("api/precious.txt").exists());
}

#[test]
fn a_record_checkout_with_dotdot_is_never_removed_with_or_without_its_clone() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let outside = e.root().join("outside");
    std::fs::create_dir_all(outside.join("api")).unwrap();
    std::fs::write(outside.join("api/precious.txt"), "p").unwrap();
    // Without its clone: the path resolves outside the workspace folder.
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = p.join("workspaces/w");
    set_record_checkout(&w, "api", "../../../outside/api");
    let clone = p.join("repositories/api");
    let moved = e.root().join("moved-clone");
    std::fs::rename(&clone, &moved).unwrap();
    let out = e.dk_in(&p, &["ws", "rm", "w"]);
    out.ok();
    assert!(
        out.stdout.contains("in the record:") && out.stdout.contains("not removed as a checkout"),
        "{}",
        out.stdout
    );
    assert!(!w.exists());
    assert!(outside.join("api/precious.txt").exists());
    std::fs::rename(&moved, &clone).unwrap();
    git(&clone, &["worktree", "prune"]);
    // With its clone: the path resolves to another workspace's registered checkout.
    e.dk_in(&p, &["ws", "new", "a"]).ok();
    e.dk_in(&p, &["ws", "new", "b"]).ok();
    let a = p.join("workspaces/a");
    let b = p.join("workspaces/b");
    set_record_checkout(&a, "api", "../b/api");
    e.dk_in(&p, &["ws", "rm", "a"]).ok();
    assert!(!a.exists());
    assert!(
        b.join("api/README.md").exists(),
        "the other workspace survives"
    );
    assert_eq!(
        git(&b.join("api"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "b"
    );
    assert!(git(&clone, &["worktree", "list"]).contains(&b.join("api").display().to_string()));
    e.dk_in(&p, &["ws", "rm", "b"]).ok();
    assert!(!b.exists());
}
