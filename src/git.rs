//! Running git.

use anyhow::{bail, Result};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Run git in `dir`; return trimmed stdout, or an error carrying stderr.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            dir.display(),
            err
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether a git command succeeds (for checks such as `show-ref --verify`).
pub fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Run git with `input` on stdin; return raw stdout. Exit code 1 counts as success with no output.
pub fn git_stdin(dir: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(input)?;
    let out = child.wait_with_output()?;
    match out.status.code() {
        Some(0) => Ok(out.stdout),
        Some(1) => Ok(Vec::new()),
        _ => bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

pub fn branch_exists_local(repo: &Path, branch: &str) -> bool {
    git_ok(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

pub fn branch_exists_remote(repo: &Path, branch: &str) -> bool {
    git_ok(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{branch}"),
        ],
    )
}

/// The branch checked out in a worktree, or None when HEAD is detached.
pub fn current_branch(worktree: &Path) -> Option<String> {
    let b = git(worktree, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    (b != "HEAD").then_some(b)
}

pub fn head(worktree: &Path) -> Option<String> {
    git(worktree, &["rev-parse", "HEAD"]).ok()
}

pub fn is_ancestor(dir: &Path, a: &str, b: &str) -> bool {
    git_ok(dir, &["merge-base", "--is-ancestor", a, b])
}

/// The forge's default branch as `origin/<name>`, from `refs/remotes/origin/HEAD`.
pub fn origin_head(repo: &Path) -> Result<String> {
    git(
        repo,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
}
