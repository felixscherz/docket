//! Running git (docs/specs/onboarding.md, "Git and credentials"). git uses the configuration and credentials of
//! `dk serve`'s user, and never has a terminal to wait for an answer on.

use crate::paths;
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tokio::process::Command;

/// How long a remote has to answer an access check.
const ACCESS_SECS: u64 = 30;

/// `git` in `dir`, in a session of its own: ssh asks on `/dev/tty` whatever git is told, so there must be none.
/// How I configured git (`core.sshCommand`, `GIT_ASKPASS`, credential helpers) is left alone.
pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null());
    unsafe {
        c.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    c
}

fn result(args: &[&str], out: Output) -> Result<String> {
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Run git in `dir`; its trimmed stdout, or an error with its stderr.
pub async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = command(dir, args)
        .output()
        .await
        .with_context(|| format!("running git {}", args.join(" ")))?;
    result(args, out)
}

/// Does git succeed (e.g. a ref exists)?
pub async fn git_ok(dir: &Path, args: &[&str]) -> bool {
    command(dir, args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The process groups of git commands that talk to a remote, ended when `dk serve` stops: in sessions of their own,
/// Ctrl-C does not reach them.
static REMOTE: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
static STOPPING: AtomicBool = AtomicBool::new(false);

struct Group(u32);

impl Group {
    fn new(pid: u32) -> Group {
        REMOTE
            .lock()
            .unwrap()
            .get_or_insert_with(HashSet::new)
            .insert(pid);
        Group(pid)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(s) = REMOTE.lock().unwrap().as_mut() {
            s.remove(&self.0);
        }
    }
}

/// End every git that talks to a remote. What waited for one never goes on, so nothing is rolled back halfway
/// while `dk serve` exits; its next start finds the state as it was.
pub async fn end_all() {
    STOPPING.store(true, Ordering::SeqCst);
    let groups: Vec<u32> = REMOTE.lock().unwrap().iter().flatten().copied().collect();
    let tasks: Vec<_> = groups
        .into_iter()
        .map(|g| tokio::spawn(crate::setup::end_group(g)))
        .collect();
    for t in tasks {
        let _ = t.await;
    }
}

/// Run a git command that talks to a remote, for at most `limit` seconds when given.
async fn remote(dir: &Path, args: &[&str], limit: Option<u64>) -> Result<String> {
    if STOPPING.load(Ordering::SeqCst) {
        std::future::pending::<()>().await;
    }
    let child = command(dir, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running git")?;
    let pid = child.id().unwrap_or(0);
    let _group = Group::new(pid);
    let mut done = std::pin::pin!(child.wait_with_output());
    let out = match limit {
        None => done.await,
        Some(secs) => match tokio::time::timeout(paths::timeout(secs), &mut done).await {
            Ok(o) => o,
            Err(_) => {
                // ssh and askpass programs are git's children, so the group goes. Waiting on reaps git meanwhile.
                tokio::select! {
                    _ = crate::setup::end_group(pid) => {}
                    _ = async { let _ = done.await; std::future::pending::<()>().await } => {}
                }
                bail!("no answer within {secs} seconds; git may be waiting for a password");
            }
        },
    };
    if STOPPING.load(Ordering::SeqCst) {
        std::future::pending::<()>().await;
    }
    let out = out.context("running git")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// git could not reach a remote. `check` is the command that shows whether it can.
#[derive(Debug)]
pub struct RemoteError {
    reason: String,
    pub check: String,
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for RemoteError {}

/// What to do when git cannot reach a remote, printed once per command.
pub fn help(check: &str) -> String {
    format!(
        "docket uses your git setup and cannot answer prompts. This must work without asking anything:\n  \
         {check}\n\
         If it does in your terminal, dk serve runs with a different environment (SSH_AUTH_SOCK, PATH). Restarting it \
         from\nthat terminal fixes this, but interrupts every running session, so it is for the user to do, not for an \
         agent."
    )
}

/// The check command of a [`RemoteError`] anywhere in an error.
pub fn check_of(e: &anyhow::Error) -> Option<String> {
    e.chain()
        .find_map(|c| c.downcast_ref::<RemoteError>())
        .map(|r| r.check.clone())
}

/// An error with [`help`] below it, when it is about reaching a remote.
pub fn with_help(e: anyhow::Error) -> anyhow::Error {
    match check_of(&e) {
        Some(c) => anyhow!("{e:#}\n{}", help(&c)),
        None => e,
    }
}

/// A word as a shell needs it.
fn quoted(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:@%~".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn cannot(check: String) -> impl FnOnce(anyhow::Error) -> anyhow::Error {
    move |e| {
        RemoteError {
            reason: format!("{e:#}"),
            check,
        }
        .into()
    }
}

/// Can git read this URL? Whether the repository has any branch yet.
pub async fn check_url(dir: &Path, url: &str) -> Result<bool> {
    let check = format!("git ls-remote {}", quoted(&without_password(url)));
    let head = remote(dir, &["ls-remote", "--", url, "HEAD"], Some(ACCESS_SECS))
        .await
        .map_err(cannot(check.clone()))?;
    if !head.is_empty() {
        return Ok(true);
    }
    // No HEAD: an empty repository, or one whose HEAD names a branch it does not have.
    let heads = remote(dir, &["ls-remote", "--heads", "--", url], Some(ACCESS_SECS))
        .await
        .map_err(cannot(check))?;
    Ok(!heads.is_empty())
}

/// `git fetch origin` in a clone, after checking that `origin` answers.
pub async fn fetch_origin(clone: &Path, repo: &str) -> Result<()> {
    let check = format!(
        "git -C {} ls-remote origin",
        quoted(&clone.display().to_string())
    );
    let r: Result<()> = async {
        remote(clone, &["ls-remote", "origin", "HEAD"], Some(ACCESS_SECS)).await?;
        remote(clone, &["fetch", "-q", "origin"], None).await?;
        Ok(())
    }
    .await;
    r.map_err(cannot(check))
        .with_context(|| format!("fetching {repo}"))
        .map_err(with_help)
}

/// `git ls-remote --symref origin HEAD` in a clone.
pub async fn origin_head(clone: &Path) -> Result<String> {
    remote(
        clone,
        &["ls-remote", "--symref", "origin", "HEAD"],
        Some(ACCESS_SECS),
    )
    .await
}

/// The temporary folders of clones that are running.
static CLONING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Clone `url` to `dest`, a missing or empty folder. The clone is made beside it and renamed when it is done, so one
/// that was cut off never looks finished; what such clones left is removed first.
pub async fn clone(url: &str, dest: &Path) -> Result<()> {
    let dest = dest.canonicalize().unwrap_or_else(|_| dest.to_path_buf());
    let (Some(parent), Some(name)) = (dest.parent(), dest.file_name()) else {
        bail!("cannot clone to {}", dest.display());
    };
    std::fs::create_dir_all(parent)?;
    let prefix = format!(".{}.clone-", name.to_string_lossy());
    let tmp = parent.join(format!("{prefix}{}", crate::names::new_id()));
    {
        let mut running = CLONING.lock().unwrap();
        for e in std::fs::read_dir(parent)?.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with(&prefix) && !running.contains(&p) {
                let _ = std::fs::remove_dir_all(&p);
            }
        }
        running.push(tmp.clone());
    }
    let tmp_s = tmp.display().to_string();
    let r = remote(parent, &["clone", "-q", "--", url, &tmp_s], None)
        .await
        .map_err(cannot(format!(
            "git ls-remote {}",
            quoted(&without_password(url))
        )))
        .and_then(|_| {
            std::fs::rename(&tmp, &dest).with_context(|| format!("moving to {}", dest.display()))
        });
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    CLONING.lock().unwrap().retain(|p| *p != tmp);
    r
}

/// Where the password is in a URL (`scheme://user:password@host/…`).
fn password_range(url: &str) -> Option<std::ops::Range<usize>> {
    let start = url.find("://")? + 3;
    let end = url[start..].find('/').map_or(url.len(), |i| start + i);
    let at = start + url[start..end].rfind('@')?;
    let colon = start + url[start..at].find(':')?;
    (colon + 1 < at).then_some(colon + 1..at)
}

pub fn has_password(url: &str) -> bool {
    password_range(url).is_some()
}

/// The URL as it can be shown.
pub fn without_password(url: &str) -> String {
    match password_range(url) {
        Some(r) => format!("{}…{}", &url[..r.start], &url[r.end..]),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        for (url, shown) in [
            ("https://me:s3cret@host/a.git", "https://me:…@host/a.git"),
            ("https://me:p@ss@host/a.git", "https://me:…@host/a.git"),
            ("https://:tok@host/a", "https://:…@host/a"),
        ] {
            assert!(has_password(url), "{url}");
            assert_eq!(without_password(url), shown);
        }
        for url in [
            "https://me@host/a.git",
            "https://host:8443/a.git",
            "ssh://git@host:22/a@b.git",
            "git@host:a/b.git",
            "file:///x/y.git",
        ] {
            assert!(!has_password(url), "{url}");
            assert_eq!(without_password(url), url);
        }
    }
}
