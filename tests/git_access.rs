//! docs/specs/onboarding.md, "Git and credentials": git in `dk serve` never waits for an answer.

mod common;
use common::{git, Env};
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn script(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    // macOS checks a new program when it first runs, which can take longer than the tests' short timeouts.
    if at.ends_with("git") {
        let _ = Command::new(at).arg("--version").output();
    }
}

fn real_git() -> String {
    let o = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// A server that answers every request with 401, and its address.
fn asks_for_a_password() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    format!("http://{at}/a.git")
}

fn project(e: &Env) -> PathBuf {
    let p = e.root().join("proj");
    std::fs::create_dir_all(&p).unwrap();
    e.dk_in(&p, &["init"]).ok();
    p
}

/// No configuration of the machine the tests run on: a credential helper there would answer.
fn no_git_config(e: &mut Env, more: &[(&str, &str)]) {
    e.dk(&["serve", "stop"]).ok();
    e.serve.take().unwrap().wait().unwrap();
    let mut env = vec![
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
    ];
    env.extend_from_slice(more);
    e.start_serve_with(&env);
}

/// With `dk serve` in a terminal, every git it runs has no terminal to ask on, also the fetch of `dk ws new`.
#[test]
fn git_has_no_terminal_although_dk_serve_has_one() {
    let mut e = Env::serving();
    let config = std::fs::read_to_string(e.config_path()).unwrap();
    e.dk(&["serve", "stop"]).ok();
    e.serve.take().unwrap().wait().unwrap();
    e.write_config(&config);
    let root = e.root();
    let bin = root.join("ttygit");
    script(
        &bin.join("git"),
        &format!(
            "#!/bin/sh\nif (: < /dev/tty) 2>/dev/null; then echo \"tty: $*\"; else echo \"none: $*\"; fi >> '{}/git-calls'\n\
             exec '{}' \"$@\"\n",
            root.display(),
            real_git()
        ),
    );
    let (mut a, mut b) = (0, 0);
    let ok = unsafe {
        libc::openpty(
            &mut a,
            &mut b,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(ok, 0);
    let (_ours, theirs) = unsafe { (OwnedFd::from_raw_fd(a), OwnedFd::from_raw_fd(b)) };
    let path = e.path_with(&bin);
    e.start_serve_in_terminal(theirs, &[("PATH", &path)]);
    let p = project(&e);
    let url = format!("file://{}", e.remote("api"));
    e.dk_in(&p, &["repo", "add", &url]).ok();
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let calls = std::fs::read_to_string(root.join("git-calls")).unwrap();
    assert!(!calls.contains("tty: "), "{calls}");
    for what in ["none: clone", "none: fetch", "none: ls-remote"] {
        assert!(calls.contains(what), "{what} in {calls}");
    }
}

#[test]
fn a_remote_that_asks_for_a_password_fails_with_what_to_do() {
    let mut e = Env::serving();
    no_git_config(&mut e, &[]);
    let p = project(&e);
    let before = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    let url = asks_for_a_password();
    let other = url.replace("a.git", "b.git");
    let out = e.dk_in(&p, &["repo", "add", &url, &other]);
    assert_eq!(out.code, 1);
    assert!(
        out.stdout.contains("could not read Username"),
        "git's own reason: {}",
        out.stdout
    );
    assert!(out.stdout.contains(&format!("  git ls-remote {url}\n")));
    assert_eq!(
        out.stdout.matches("docket uses your git setup").count(),
        1,
        "once per command: {}",
        out.stdout
    );
    assert!(out.stdout.contains("interrupts every running session"));
    assert_eq!(
        std::fs::read_to_string(p.join("docket.toml")).unwrap(),
        before
    );
    assert!(!p.join("repositories").exists());
}

/// An askpass program that never answers is ended with git after the time limit, before a clone and a fetch.
#[test]
fn a_password_program_that_never_answers_runs_out_of_time() {
    let mut e = Env::serving();
    let p = project(&e);
    let file = format!("file://{}", e.remote("api"));
    e.dk_in(&p, &["repo", "add", &file]).ok();
    let ask = e.root().join("bin/ask");
    let pid = e.root().join("ask-pid");
    script(
        &ask,
        &format!(
            "#!/bin/sh\n[ \"$1\" = warm ] && exit\necho $$ > '{}'\nexec sleep 60\n",
            pid.display()
        ),
    );
    // macOS can take long to check a program it runs for the first time; the scaled time limit is short.
    assert!(Command::new(&ask).arg("warm").status().unwrap().success());
    no_git_config(&mut e, &[("GIT_ASKPASS", ask.to_str().unwrap())]);
    let url = asks_for_a_password();
    let clone = p.join("repositories/api");
    git(&clone, &["remote", "set-url", "origin", &url]);
    let limit = "no answer within 30 seconds; git may be waiting for a password";
    let gone = |what: &str| {
        let id = std::fs::read_to_string(&pid).unwrap();
        e.until(what, || {
            !Command::new("kill")
                .args(["-0", id.trim()])
                .output()
                .unwrap()
                .status
                .success()
        });
        std::fs::remove_file(&pid).unwrap();
    };
    let start = Instant::now();
    let out = e.dk_in(&p, &["repo", "add", &url, "--name", "b"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.contains(limit), "{}", out.stdout);
    gone("the askpass program of the clone to end");
    let out = e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]);
    out.fails();
    assert!(
        out.stderr.contains(limit) && out.stderr.contains("ls-remote origin"),
        "{}",
        out.stderr
    );
    gone("the askpass program of the fetch to end");
    assert!(!p.join("workspaces/w").exists());
    assert!(start.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_url_with_a_password_is_refused_without_repeating_it() {
    let e = Env::serving();
    let p = project(&e);
    let out = e.dk_in(&p, &["repo", "add", "https://me:s3cret@example.com/a.git"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.contains("has a password in it"));
    assert!(!format!("{}{}", out.stdout, out.stderr).contains("s3cret"));
    assert!(!std::fs::read_to_string(p.join("docket.toml"))
        .unwrap()
        .contains("example.com"));
}

/// A clone cut off by `dk serve` stopping is not cloned, its git is ended, and what it left goes with the next clone.
#[test]
fn a_clone_cut_off_by_a_stop_never_looks_finished() {
    let mut e = Env::serving();
    let p = project(&e);
    let url = format!("file://{}", e.remote("api"));
    std::fs::write(
        p.join("docket.toml"),
        format!("[repos.api]\nurl = \"{url}\"\n"),
    )
    .unwrap();
    let root = e.root();
    let bin = root.join("slowgit");
    // A clone that has made its folder and then takes long.
    script(
        &bin.join("git"),
        &format!(
            "#!/bin/sh\nif [ \"$1\" = clone ]; then for d; do :; done; mkdir -p \"$d/.git\"; echo $$ > '{}/clone-pid'; exec sleep 60; fi\n\
             exec '{}' \"$@\"\n",
            root.display(),
            real_git()
        ),
    );
    let path = e.path_with(&bin);
    no_git_config(&mut e, &[("PATH", &path)]);
    let mut c = e.spawn_dk_out(&p, &["repo", "clone"]);
    e.until("the clone to run", || root.join("clone-pid").exists());
    let pid = std::fs::read_to_string(root.join("clone-pid")).unwrap();
    e.dk(&["serve", "stop"]).ok();
    e.serve.take().unwrap().wait().unwrap();
    assert!(!c.wait().unwrap().success());
    let alive = Command::new("kill")
        .args(["-0", pid.trim()])
        .output()
        .unwrap();
    assert!(!alive.status.success(), "the clone's git is ended");
    e.start_serve();
    let ls = e.dk(&["project", "ls"]);
    assert!(ls.stdout.contains("api (not cloned)"), "{}", ls.stdout);
    e.dk_in(&p, &["repo", "clone"]).ok();
    let names: Vec<_> = std::fs::read_dir(p.join("repositories"))
        .unwrap()
        .flatten()
        .map(|x| x.file_name())
        .collect();
    assert_eq!(names, ["api"], "no leftovers");
}
