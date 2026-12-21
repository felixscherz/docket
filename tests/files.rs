//! docs/specs/projects.md: Files, step 5 of creation.

mod common;
use common::{git, Env};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn write(p: &Path, text: &str) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, text).unwrap();
}

/// A clone with a committed `.gitignore`, ignored files of every kind, and a tracked file.
fn prepare(e: &Env, clone: &Path) {
    let src = e.root().join("src-api");
    write(
        &src.join(".gitignore"),
        ".env\nconfig/\nlink\nbin.sh\nnested/\nother.txt\njunk.log\nsecrets/\nwss/\n",
    );
    write(&src.join("tracked.txt"), "tracked");
    git(&src, &["add", "."]);
    git(&src, &["commit", "-q", "-m", "ignore"]);
    git(
        &src,
        &[
            "push",
            "-q",
            &format!("{}/remotes/api.git", e.root().display()),
            "main",
        ],
    );
    git(clone, &["pull", "-q", "origin", "main"]);
    write(&clone.join(".env"), "SECRET=1");
    write(&clone.join("config/a.json"), "{}");
    write(&clone.join("config/deep/b.json"), "{}");
    write(&clone.join("config/skip.txt"), "skip");
    write(&clone.join("secrets/a.txt"), "a");
    write(&clone.join("secrets/b.txt"), "b");
    write(&clone.join("bin.sh"), "#!/bin/sh\n");
    std::fs::set_permissions(clone.join("bin.sh"), std::fs::Permissions::from_mode(0o751)).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", clone.join("link")).unwrap();
    write(&clone.join("other.txt"), "other");
    write(&clone.join("junk.log"), "junk");
    let nested = clone.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    git(&nested, &["init", "-q"]);
    write(&nested.join("n.txt"), "n");
}

#[test]
fn included_files_are_copied_with_their_mode_and_links() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    prepare(&e, &clone);
    // An untracked .worktreeinclude, then the include setting.
    write(
        &clone.join(".worktreeinclude"),
        "# what to copy\n.env\n\nconfig/\n!config/skip.txt\nsecrets/*\n!secrets/b.txt\n/link\nbin.sh\nnested/\ntracked.txt\n",
    );
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        t.replacen(
            "[repos.api]\n",
            "[repos.api]\ninclude = [\"other.txt\", \"**/*.json\"]\n",
            1,
        ),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let c = p.join("workspaces/w/api");
    assert_eq!(std::fs::read_to_string(c.join(".env")).unwrap(), "SECRET=1");
    assert!(c.join("config/a.json").exists());
    assert!(c.join("config/deep/b.json").exists());
    assert!(
        c.join("config/skip.txt").exists(),
        "a ! pattern cannot take a file out of a folder a pattern selected"
    );
    assert!(c.join("secrets/a.txt").exists());
    assert!(
        !c.join("secrets/b.txt").exists(),
        "a ! pattern after secrets/*"
    );
    assert_eq!(
        std::fs::metadata(c.join("bin.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );
    let link = c.join("link");
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("/etc/hosts"));
    assert_eq!(
        std::fs::read_to_string(c.join("other.txt")).unwrap(),
        "other"
    );
    assert!(!c.join("junk.log").exists(), "ignored but not selected");
    assert!(!c.join("nested").exists(), "a nested repository");
    assert!(
        !c.join(".worktreeinclude").exists(),
        "untracked and not ignored"
    );
    assert_eq!(
        git(&c, &["status", "--porcelain"]),
        "",
        "the copies are ignored in the checkout too"
    );
}

#[test]
fn without_patterns_nothing_is_copied_and_workspace_folders_never_are() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    prepare(&e, &clone);
    e.dk_in(&p, &["ws", "new", "none"]).ok();
    assert!(!p.join("workspaces/none/api/.env").exists());
    // Workspaces inside the clone are not copied into the next workspace.
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "workspaces = \"repositories/api/wss\"\n{}",
            t.replacen(
                "[repos.api]\n",
                "[repos.api]\ninclude = [\"wss/\", \".env\"]\n",
                1
            )
        ),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "a"]).ok();
    e.dk_in(&p, &["ws", "new", "b"]).ok();
    let b = clone.join("wss/b/api");
    assert!(b.join(".env").exists());
    assert!(
        !b.join("wss").exists(),
        "a workspace folder is never copied"
    );
}

#[test]
fn a_path_the_branch_tracks_fails_creation_and_leaves_nothing() {
    let e = Env::serving();
    e.capture_events();
    let p = e.project("proj", &["api"]);
    let clone = p.join("repositories/api");
    prepare(&e, &clone);
    write(&clone.join(".worktreeinclude"), ".env\n");
    // A branch that tracks .env.
    let src = e.root().join("src-api");
    git(&src, &["checkout", "-q", "-b", "withenv"]);
    write(&src.join(".env"), "TRACKED=1");
    git(&src, &["add", "-f", ".env"]);
    git(&src, &["commit", "-q", "-m", "env"]);
    git(
        &src,
        &[
            "push",
            "-q",
            &format!("{}/remotes/api.git", e.root().display()),
            "withenv",
        ],
    );
    let out = e.dk_in(&p, &["ws", "new", "x", "--repo", "api=withenv"]);
    assert_eq!(out.code, 1);
    assert!(
        out.stderr
            .contains("cannot copy .env into the checkout of api: it exists there"),
        "{}",
        out.stderr
    );
    assert!(!p.join("workspaces/x").exists());
    assert!(git(&clone, &["branch", "--list", "withenv"]).is_empty());
    let ev = e.wait_event("workspace.error", |v| v["event"] == "workspace.error");
    assert!(ev["data"]["reason"].as_str().unwrap().contains(".env"));
}
