//! Reading the state of sessions docket does not host: Claude Code, opencode, and tmux.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn run_json(cmd: &str, args: &[&str]) -> Option<Value> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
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
}

/// Running Claude Code sessions, from `claude agents --json`.
pub fn claude_agents() -> Vec<ClaudeAgent> {
    let cmd = std::env::var("DOCKET_CLAUDE").unwrap_or_else(|_| "claude".into());
    let Some(Value::Array(list)) = run_json(&cmd, &["agents", "--json"]) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|a| {
            Some(ClaudeAgent {
                pid: a["pid"].as_i64().unwrap_or(0),
                cwd: PathBuf::from(a["cwd"].as_str()?),
                kind: a["kind"].as_str().unwrap_or("interactive").into(),
                session_id: a["sessionId"].as_str()?.into(),
                busy: a["status"].as_str() == Some("busy"),
            })
            .filter(|a| a.pid == 0 || pid_alive(a.pid))
        })
        .collect()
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
}

fn opencode_api(path: &str) -> Option<Value> {
    let cmd = std::env::var("DOCKET_OPENCODE").unwrap_or_else(|_| "opencode".into());
    run_json(&cmd, &["api", "GET", path])
}

/// Recent opencode sessions known to its background service.
pub fn opencode_sessions() -> Vec<OcSession> {
    let Some(v) = opencode_api("/api/session?limit=200") else {
        return Vec::new();
    };
    let list = v["data"].as_array().cloned().unwrap_or_default();
    list.iter()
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
            })
        })
        .collect()
}

/// An open permission request or question for an opencode session.
pub fn opencode_waiting(session: &OcSession) -> Option<String> {
    let loc = session.dir.to_string_lossy();
    if let Some(v) = opencode_api(&format!("/api/permission/request?location={loc}")) {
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
    if let Some(v) = opencode_api(&format!("/api/session/{}/form", session.id)) {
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

pub fn opencode_last_message(id: &str) -> Option<String> {
    let v = opencode_api(&format!("/api/session/{id}/message?order=desc&limit=30"))?;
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
