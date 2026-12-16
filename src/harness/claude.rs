//! Claude Code: `claude agents --json` for running sessions, transcripts under
//! `~/.claude/projects/` for ended ones, and a hook for "waiting on me".

use super::{command, Ended, Harness, HookReport, Kind, Observed};
use crate::config::Commands;
use crate::observe::{pid_alive, run_api, Source};
use serde_json::Value;
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct ClaudeCode {
    pub(super) commands: Commands,
    pub(super) source: Source,
}

impl Harness for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn commands(&self) -> &Commands {
        &self.commands
    }

    fn source(&self) -> &Source {
        &self.source
    }

    fn read(&self) -> Result<Vec<Observed>, String> {
        let list = match run_api(&self.source, &["--json"])? {
            Value::Array(list) => list,
            _ => return Err(format!("{} printed no list", self.source.name())),
        };
        Ok(list
            .iter()
            .filter_map(|a| {
                let pid = a["pid"].as_i64().filter(|p| *p > 0);
                if pid.is_some_and(|p| !pid_alive(p)) {
                    return None;
                }
                let interactive = a["kind"].as_str().unwrap_or("interactive") == "interactive";
                Some(Observed {
                    harness: "claude",
                    id: a["sessionId"].as_str()?.into(),
                    cwd: PathBuf::from(a["cwd"].as_str()?),
                    pid,
                    kind: if interactive {
                        Kind::Tui
                    } else {
                        Kind::Background
                    },
                    busy: a["status"].as_str() == Some("busy"),
                    turn_ended_at: None,
                    viewed_at: None,
                    source: self.source.clone(),
                    stale: false,
                })
            })
            .collect())
    }

    fn lists_all(&self) -> bool {
        true
    }

    fn ended_in(&self, goal_dir: &Path) -> Vec<Ended> {
        transcripts(goal_dir)
            .into_iter()
            .map(|(id, path)| Ended {
                id,
                cwd: transcript_cwd(&path),
            })
            .collect()
    }

    fn last_message(&self, id: &str, goal_dir: &Path) -> Option<String> {
        let (_, path) = transcripts(goal_dir).into_iter().find(|(i, _)| i == id)?;
        last_message(&path)
    }

    fn last_message_is_cheap(&self) -> bool {
        true
    }

    fn hook_report(&self, req: &Value) -> Option<HookReport> {
        match req["event"].as_str().unwrap_or("") {
            "Notification" => {
                let kind = req["notification_type"].as_str().unwrap_or("");
                let msg = req["message"].as_str().unwrap_or("").to_string();
                let waits = matches!(kind, "permission_prompt" | "elicitation_dialog")
                    || (kind.is_empty() && msg.to_lowercase().contains("permission"));
                waits.then_some(HookReport::Waiting(msg))
            }
            "PreToolUse" if req["tool_name"].as_str() == Some("AskUserQuestion") => {
                let q = req["tool_input"]["questions"][0]["question"]
                    .as_str()
                    .unwrap_or("The agent asks a question");
                Some(HookReport::Waiting(q.to_string()))
            }
            "PostToolUse" => Some(HookReport::Cleared),
            "UserPromptSubmit" => Some(HookReport::Prompted),
            "Stop" => Some(HookReport::TurnEnded),
            _ => None,
        }
    }

    fn tui_new(&self, prompt: &str) -> Command {
        let mut c = command(&self.commands.tui);
        c.arg(prompt);
        c
    }

    fn tui_resume(&self, id: &str) -> Command {
        let mut c = command(&self.commands.tui);
        c.args(["--resume", id]);
        c
    }

    fn tui_attach(&self, id: &str) -> Option<Command> {
        let mut c = command(&self.commands.tui);
        c.args(["attach", id]);
        Some(c)
    }

    fn stop(&self, s: &Observed) -> Option<String> {
        match (s.kind, s.pid) {
            (Kind::Tui, Some(pid)) => {
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                Some(format!("stopped Claude Code session {} (pid {pid})", s.id))
            }
            (Kind::Background, _) => {
                let _ = command(&self.commands.tui).args(["stop", &s.id]).output();
                Some(format!("stopped Claude Code background session {}", s.id))
            }
            _ => None,
        }
    }
}

/// Claude Code names a project's transcript folder after its path, with every other character as `-`.
fn folder_name(path: &Path) -> String {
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
fn transcripts(goal_dir: &Path) -> Vec<(String, PathBuf)> {
    let base = crate::paths::claude_projects_dir();
    let name = folder_name(goal_dir);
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

fn transcript_cwd(path: &Path) -> Option<PathBuf> {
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
fn last_message(path: &Path) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude() -> ClaudeCode {
        let commands = crate::config::GlobalConfig::default_commands("claude");
        ClaudeCode {
            source: Source {
                api: commands.api.clone(),
                root: PathBuf::from("/"),
            },
            commands,
        }
    }

    #[test]
    fn hook_reports_map_to_waiting_and_turns() {
        let c = claude();
        let r = |v: Value| c.hook_report(&v);
        assert_eq!(
            r(
                json!({"event": "Notification", "notification_type": "permission_prompt", "message": "May I?"})
            ),
            Some(HookReport::Waiting("May I?".into()))
        );
        assert_eq!(
            r(
                json!({"event": "Notification", "notification_type": "idle_prompt", "message": "idle"})
            ),
            None
        );
        assert_eq!(
            r(
                json!({"event": "PreToolUse", "tool_name": "AskUserQuestion",
                     "tool_input": {"questions": [{"question": "Which?"}]}})
            ),
            Some(HookReport::Waiting("Which?".into()))
        );
        assert_eq!(
            r(json!({"event": "PostToolUse"})),
            Some(HookReport::Cleared)
        );
        assert_eq!(
            r(json!({"event": "UserPromptSubmit"})),
            Some(HookReport::Prompted)
        );
        assert_eq!(r(json!({"event": "Stop"})), Some(HookReport::TurnEnded));
    }
}
