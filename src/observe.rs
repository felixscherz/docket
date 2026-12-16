//! Reading the state of sessions docket does not host: Claude Code, opencode, and tmux.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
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

// ---------- Claude Code ----------

#[derive(Debug, Clone)]
pub struct ClaudeAgent {
    pub pid: i64,
    pub cwd: PathBuf,
    pub kind: String,
    pub session_id: String,
    pub busy: bool,
    /// Where it was read from.
    pub source: Source,
    /// Kept from an earlier read because the last one failed.
    pub stale: bool,
}

/// Running Claude Code sessions, from `claude agents --json`.
pub fn claude_agents(source: &Source) -> Result<Vec<ClaudeAgent>, String> {
    let list = match run_api(source, &["--json"])? {
        Value::Array(list) => list,
        _ => return Err(format!("{} printed no list", source.name())),
    };
    Ok(list
        .iter()
        .filter_map(|a| {
            Some(ClaudeAgent {
                pid: a["pid"].as_i64().unwrap_or(0),
                cwd: PathBuf::from(a["cwd"].as_str()?),
                kind: a["kind"].as_str().unwrap_or("interactive").into(),
                session_id: a["sessionId"].as_str()?.into(),
                busy: a["status"].as_str() == Some("busy"),
                source: source.clone(),
                stale: false,
            })
            .filter(|a| a.pid == 0 || pid_alive(a.pid))
        })
        .collect())
}

/// Claude Code names a project's transcript folder after its path, with every other character as `-`.
fn claude_folder_name(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Transcripts of Claude Code sessions whose working directory is inside `goal_dir`: (session ID, path).
pub fn claude_transcripts(goal_dir: &Path) -> Vec<(String, PathBuf)> {
    let base = crate::paths::claude_projects_dir();
    let name = claude_folder_name(goal_dir);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&base) else {
        return out;
    };
    for e in entries.flatten() {
        let folder = e.file_name().to_string_lossy().to_string();
        if folder != name && !folder.starts_with(&format!("{name}-")) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(e.path()) else {
            continue;
        };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let id = p.file_stem().unwrap().to_string_lossy().to_string();
            // The folder name is lossy; the transcript's own cwd decides.
            match transcript_cwd(&p) {
                Some(cwd) if cwd.starts_with(goal_dir) => out.push((id, p)),
                Some(_) => {}
                None if folder == name => out.push((id, p)),
                None => {}
            }
        }
    }
    out
}

pub fn transcript_cwd(path: &Path) -> Option<PathBuf> {
    let f = std::fs::File::open(path).ok()?;
    for line in std::io::BufReader::new(f)
        .lines()
        .take(50)
        .map_while(Result::ok)
    {
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if let Some(c) = v["cwd"].as_str() {
                return Some(PathBuf::from(c));
            }
        }
    }
    None
}

/// The text of the last assistant message in a Claude Code transcript.
pub fn claude_last_message(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(2 * 1024 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = String::new();
    f.read_to_string(&mut buf).ok()?;
    for line in buf.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["type"].as_str() != Some("assistant") {
            continue;
        }
        let texts: Vec<&str> = v["message"]["content"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|c| c["type"] == "text")
                    .filter_map(|c| c["text"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        let text = texts.join("\n").trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

// ---------- opencode ----------

#[derive(Debug, Clone)]
pub struct OcSession {
    pub id: String,
    pub dir: PathBuf,
    pub busy: bool,
    /// When its last turn ended, in milliseconds.
    pub idle_at: Option<i64>,
    pub viewed_at: Option<i64>,
    /// Where it was read from, to ask about it again.
    pub source: Source,
    /// Kept from an earlier read because the last one failed.
    pub stale: bool,
}

fn opencode_api(source: &Source, path: &str) -> Result<Value, String> {
    run_api(source, &["GET", path])
}

/// Recent opencode sessions known to the server `source` talks to.
pub fn opencode_sessions(source: &Source) -> Result<Vec<OcSession>, String> {
    let v = opencode_api(source, "/api/session?limit=200")?;
    let list = v["data"].as_array().cloned().unwrap_or_default();
    Ok(list
        .iter()
        .filter_map(|s| {
            let t = &s["time"];
            let busy_at = t["busy"].as_i64();
            let idle_at = t["idle"].as_i64();
            Some(OcSession {
                id: s["id"].as_str()?.into(),
                dir: PathBuf::from(s["location"]["directory"].as_str()?),
                busy: matches!((busy_at, idle_at), (Some(b), Some(i)) if b > i)
                    || (busy_at.is_some() && idle_at.is_none()),
                idle_at,
                viewed_at: t["viewed"].as_i64(),
                source: source.clone(),
                stale: false,
            })
        })
        .collect())
}

/// An open permission request or question for an opencode session.
pub fn opencode_waiting(session: &OcSession) -> Option<String> {
    let loc = session.dir.to_string_lossy();
    if let Ok(v) = opencode_api(
        &session.source,
        &format!("/api/permission/request?location={loc}"),
    ) {
        for r in v["data"].as_array().cloned().unwrap_or_default() {
            if r["sessionID"].as_str() == Some(&session.id) {
                let msg = r["title"]
                    .as_str()
                    .or(r["permission"].as_str())
                    .unwrap_or("Permission requested");
                return Some(msg.to_string());
            }
        }
    }
    if let Ok(v) = opencode_api(
        &session.source,
        &format!("/api/session/{}/form", session.id),
    ) {
        for f in v["data"].as_array().cloned().unwrap_or_default() {
            let open = f["status"]
                .as_str()
                .map(|s| s == "pending" || s == "open")
                .unwrap_or(true);
            if open {
                let msg = f["title"]
                    .as_str()
                    .or(f["message"].as_str())
                    .unwrap_or("The agent asks a question");
                return Some(msg.to_string());
            }
        }
    }
    None
}

pub fn opencode_last_message(source: &Source, id: &str) -> Option<String> {
    let v = opencode_api(
        source,
        &format!("/api/session/{id}/message?order=desc&limit=30"),
    )
    .ok()?;
    for m in v["data"].as_array()? {
        if m["type"].as_str() != Some("assistant") {
            continue;
        }
        let texts: Vec<&str> = m["content"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|c| c["type"] == "text")
                    .filter_map(|c| c["text"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        let text = texts.join("\n").trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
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
