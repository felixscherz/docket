//! A project's setup command in a workspace (docs/specs/projects.md, "Setup"): run through `sh -c` in a process
//! group of its own recorded in `.docket/setup.pid`, its output in `.docket/setup.log`, followed for streaming.

use crate::paths;
use crate::space::{self, Space, WorkspaceToml};
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// Where streamed text goes: one line per message (warnings and setup's output).
pub type Out = UnboundedSender<String>;

/// Send a line to the caller, if one still listens.
pub fn say(out: &Out, text: impl Into<String>) {
    let _ = out.send(text.into());
}

pub fn log_path(dir: &Path) -> PathBuf {
    dir.join(".docket/setup.log")
}

pub fn pid_path(dir: &Path) -> PathBuf {
    dir.join(".docket/setup.pid")
}

/// The setups this `dk serve` started: workspace folder → process group.
fn running() -> &'static Mutex<HashMap<PathBuf, u32>> {
    static R: OnceLock<Mutex<HashMap<PathBuf, u32>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// When a process started, as a string that differs for a later process with the same ID; `None` when it is gone.
pub fn start_time(pid: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let n = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                &mut info as *mut _ as *mut libc::c_void,
                size,
            )
        };
        if n != size {
            return None;
        }
        Some(format!(
            "{}.{:06}",
            info.pbi_start_tvsec, info.pbi_start_tvusec
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The fields after the command name, which is in parentheses and may hold spaces.
        let rest = &stat[stat.rfind(')')? + 2..];
        // starttime is field 22 of the whole line, so the 20th after the command name.
        rest.split_whitespace().nth(19).map(str::to_string)
    }
}

/// Is any process of the group still there?
fn group_alive(pgid: u32) -> bool {
    unsafe { libc::kill(-(pgid as i32), 0) == 0 }
}

/// End a process group: `SIGTERM`, then `SIGKILL` after 10 seconds (scaled) when it is still there.
pub async fn end_group(pgid: u32) {
    if pgid == 0 {
        return;
    }
    unsafe {
        libc::kill(-(pgid as i32), libc::SIGTERM);
    }
    let deadline = tokio::time::Instant::now() + paths::timeout(10);
    while group_alive(pgid) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if group_alive(pgid) {
        unsafe {
            libc::kill(-(pgid as i32), libc::SIGKILL);
        }
    }
}

/// The process group and start time in a `setup.pid`.
pub fn read_pid(dir: &Path) -> Option<(u32, String)> {
    let s = std::fs::read_to_string(pid_path(dir)).ok()?;
    let mut it = s.split_whitespace();
    let pgid = it.next()?.parse().ok()?;
    let start = it.next().unwrap_or("").to_string();
    Some((pgid, start))
}

/// End the setup recorded in a workspace's `setup.pid`, when that process is still the one recorded.
pub async fn end_recorded(dir: &Path) {
    if let Some((pgid, start)) = read_pid(dir) {
        if start_time(pgid).is_some_and(|s| s == start) {
            end_group(pgid).await;
        }
    }
    let _ = std::fs::remove_file(pid_path(dir));
}

/// `DOCKET_CHECKOUTS`: one line per checkout, `<repo>\t<path>\t<branch>`.
fn checkouts_var(dir: &Path, ws: &WorkspaceToml) -> String {
    ws.repos
        .iter()
        .map(|(repo, r)| {
            format!(
                "{repo}\t{}\t{}\n",
                space::checkout_path(dir, &r.checkout).display(),
                r.branch
            )
        })
        .collect()
}

/// A setup that runs.
pub struct Running {
    child: tokio::process::Child,
    pgid: u32,
    dir: PathBuf,
}

/// Start the setup command in a workspace and write `setup.pid`. The caller holds the workspace's lock.
pub fn start(space: &Space, ws: &WorkspaceToml, command: &str) -> Result<Running> {
    let dir = &space.dir;
    let log = log_path(dir);
    if log.exists() {
        std::fs::rename(&log, dir.join(".docket/setup.log.1"))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .with_context(|| format!("opening {}", log.display()))?;
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(file.try_clone()?)
        .stderr(file)
        .process_group(0);
    for v in crate::names::IDENTITY_VARS {
        cmd.env_remove(v);
    }
    cmd.env("DOCKET_DIR", dir)
        .env("DOCKET_KIND", "workspace")
        .env("DOCKET_NAME", &ws.slug)
        .env("DOCKET_PROJECT_DIR", &ws.project)
        .env("DOCKET_PORT_OFFSET", ws.port_offset.to_string())
        .env(crate::names::FOR_VAR, ws.whom.as_deref().unwrap_or(""))
        .env("DOCKET_CHECKOUTS", checkouts_var(dir, ws));
    let mut child = cmd.spawn().context("starting setup")?;
    let pgid = child.id().unwrap_or(0);
    let started = start_time(pgid).unwrap_or_default();
    paths::write_atomic(&pid_path(dir), &format!("{pgid} {started}\n"))?;
    running().lock().unwrap().insert(dir.clone(), pgid);
    // The record on stdin, as in an export's `space`.
    let mut v = space.record_json();
    v["record"] = serde_json::to_value(ws)?;
    if let Some(mut stdin) = child.stdin.take() {
        let text = serde_json::to_vec(&v)?;
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&text).await;
            let _ = stdin.shutdown().await;
        });
    }
    Ok(Running {
        child,
        pgid,
        dir: dir.clone(),
    })
}

impl Running {
    /// Wait for the setup to end, streaming whole lines of `setup.log` to `out` as they come.
    pub async fn wait(mut self, out: Out) -> Result<()> {
        let log = log_path(&self.dir);
        let mut follower = Follower::default();
        let status = loop {
            tokio::select! {
                s = self.child.wait() => break s,
                _ = tokio::time::sleep(Duration::from_millis(100)) => follower.pump(&log, &out, false),
            }
        };
        follower.pump(&log, &out, true);
        running().lock().unwrap().remove(&self.dir);
        // Only remove the pid file this setup wrote.
        if read_pid(&self.dir).is_some_and(|(p, _)| p == self.pgid) {
            let _ = std::fs::remove_file(pid_path(&self.dir));
        }
        let status = status.context("waiting for setup")?;
        if status.success() {
            return Ok(());
        }
        use std::os::unix::process::ExitStatusExt;
        Err(match (status.code(), status.signal()) {
            (Some(c), _) => anyhow!("setup exited with {c}"),
            (None, Some(s)) => anyhow!("setup was ended by signal {s}"),
            _ => anyhow!("setup failed"),
        })
    }
}

/// Reads what was added to a file since the last time, line by line.
#[derive(Default)]
struct Follower {
    offset: u64,
    partial: String,
}

impl Follower {
    fn pump(&mut self, path: &Path, out: &Out, end: bool) {
        use std::io::{Read, Seek, SeekFrom};
        if let Ok(mut f) = std::fs::File::open(path) {
            if f.seek(SeekFrom::Start(self.offset)).is_ok() {
                let mut buf = Vec::new();
                if let Ok(n) = f.read_to_end(&mut buf) {
                    self.offset += n as u64;
                    self.partial.push_str(&String::from_utf8_lossy(&buf));
                }
            }
        }
        while let Some(i) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=i).collect();
            say(out, line.trim_end_matches('\n'));
        }
        if end && !self.partial.is_empty() {
            say(out, std::mem::take(&mut self.partial));
        }
    }
}

/// The last `n` lines of a workspace's `setup.log` (all of them when fewer; none without the file).
pub fn tail(dir: &Path, n: usize) -> Vec<String> {
    let text = std::fs::read_to_string(log_path(dir)).unwrap_or_default();
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether `dk serve` is stopping on request, so a setup that ends now leaves its workspace's state alone.
pub fn stopping() -> bool {
    STOPPING.load(std::sync::atomic::Ordering::SeqCst)
}

/// When `dk serve` stops on request: end every setup it started, leaving the states to its next start.
pub async fn end_all() {
    // Set before any setup is signalled, so the setup's waiting task sees it when the setup ends.
    STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    let groups: Vec<u32> = running().lock().unwrap().values().copied().collect();
    let ends: Vec<_> = groups
        .into_iter()
        .map(|g| tokio::spawn(end_group(g)))
        .collect();
    for e in ends {
        let _ = e.await;
    }
}
