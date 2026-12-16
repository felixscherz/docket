//! Running a harness's api command, and finding processes and tmux panes.
//! What each harness reads with it is in `harness/`.

use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Where sessions docket does not host are read from: a harness's api command, run in a project root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    pub api: Vec<String>,
    pub root: PathBuf,
}

impl Source {
    /// How the command is named in messages.
    pub fn name(&self) -> String {
        format!("`{}`", self.api.join(" "))
    }
}

/// Starts the reason when an api command does not exist.
pub const NOT_FOUND: &str = "not found: ";

/// How long an api command may take before it counts as failed.
pub const API_TIMEOUT: Duration = Duration::from_secs(5);

/// Run `source`'s api command with `args` appended, in its project root, and read JSON from its stdout.
/// Fails with a one-line reason when it cannot start, runs past `API_TIMEOUT`, exits non-zero,
/// or prints no JSON.
/// A reason that starts with `NOT_FOUND` means the command does not exist.
pub fn run_api(source: &Source, args: &[&str]) -> Result<Value, String> {
    let name = source.name();
    let (cmd, pre) = source
        .api
        .split_first()
        .ok_or_else(|| format!("{name} is empty"))?;
    let mut child = Command::new(cmd)
        .args(pre)
        .args(args)
        .current_dir(&source.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{NOT_FOUND}{name} could not start: {e}"),
            _ => format!("{name} could not start: {e}"),
        })?;
    let deadline = Instant::now() + API_TIMEOUT;
    // Read both pipes on threads: a large answer would otherwise fill the pipe and stall the command.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let timed_out = || format!("{name} did not answer within {}s", API_TIMEOUT.as_secs());
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(timed_out());
            }
            Err(e) => return Err(format!("{name}: {e}")),
        }
    };
    // A child the command left running may hold the pipes open: wait only until the deadline.
    let left = || deadline.saturating_duration_since(Instant::now());
    let stdout = out.recv_timeout(left()).map_err(|_| timed_out())?;
    if !status.success() {
        let stderr = err.recv_timeout(left()).unwrap_or_default();
        let text = String::from_utf8_lossy(&stderr);
        let line = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .find(|l| !l.starts_with("at "))
            .map(str::to_string)
            .unwrap_or_else(|| status.to_string());
        return Err(format!("{name} failed: {line}"));
    }
    serde_json::from_slice(&stdout).map_err(|_| format!("{name} printed no JSON"))
}

pub fn pid_alive(pid: i64) -> bool {
    pid > 0 && unsafe { libc::kill(pid as i32, 0) == 0 }
}

// ---------- tmux ----------

#[derive(Debug, Clone)]
pub struct Pane {
    pub id: String,
    /// `session:window.pane`
    pub target: String,
    pub pid: i64,
}

pub fn tmux_panes() -> Vec<Pane> {
    let Ok(out) = Command::new("tmux")
        .args([
            "list-panes",
            "-a",
            "-F",
            "#{pane_id} #{session_name}:#{window_index}.#{pane_index} #{pane_pid}",
        ])
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some(Pane {
                id: it.next()?.into(),
                target: it.next()?.into(),
                pid: it.next()?.parse().ok()?,
            })
        })
        .collect()
}

/// Parent of every process, from `ps`.
pub fn parents() -> HashMap<i64, i64> {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output() else {
        return HashMap::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
        .collect()
}

/// The tmux pane a process runs in: the pane whose shell is the process or one of its ancestors.
pub fn pane_of(pid: i64, panes: &[Pane], parents: &HashMap<i64, i64>) -> Option<Pane> {
    let mut p = pid;
    for _ in 0..64 {
        if let Some(pane) = panes.iter().find(|x| x.pid == p) {
            return Some(pane.clone());
        }
        p = *parents.get(&p)?;
        if p <= 1 {
            return None;
        }
    }
    None
}
