//! opencode: sessions, permission requests, and questions from its service's API (`opencode api`).

use super::{command, Harness, Kind, Observed};
use crate::config::Commands;
use crate::observe::{run_api, Source};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Opencode {
    pub(super) commands: Commands,
    pub(super) source: Source,
}

impl Opencode {
    fn api(&self, path: &str) -> Result<Value, String> {
        run_api(&self.source, &["GET", path])
    }
}

impl Harness for Opencode {
    fn name(&self) -> &'static str {
        "opencode"
    }

    fn commands(&self) -> &Commands {
        &self.commands
    }

    fn source(&self) -> &Source {
        &self.source
    }

    /// Recent sessions known to the server the api command talks to.
    fn read(&self) -> Result<Vec<Observed>, String> {
        let v = self.api("/api/session?limit=200")?;
        let list = v["data"].as_array().cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|s| {
                let t = &s["time"];
                let busy_at = t["busy"].as_i64();
                let idle_at = t["idle"].as_i64();
                Some(Observed {
                    harness: "opencode",
                    id: s["id"].as_str()?.into(),
                    cwd: PathBuf::from(s["location"]["directory"].as_str()?),
                    pid: None,
                    kind: Kind::Service,
                    busy: matches!((busy_at, idle_at), (Some(b), Some(i)) if b > i)
                        || (busy_at.is_some() && idle_at.is_none()),
                    turn_ended_at: idle_at,
                    viewed_at: t["viewed"].as_i64(),
                    source: self.source.clone(),
                    stale: false,
                })
            })
            .collect())
    }

    /// The list is capped, so a session missing from it may still exist.
    fn lists_all(&self) -> bool {
        false
    }

    fn waiting(&self, s: &Observed) -> Option<String> {
        let loc = s.cwd.to_string_lossy();
        if let Ok(v) = self.api(&format!("/api/permission/request?location={loc}")) {
            for r in v["data"].as_array().cloned().unwrap_or_default() {
                if r["sessionID"].as_str() == Some(&s.id) {
                    let msg = r["title"]
                        .as_str()
                        .or(r["permission"].as_str())
                        .unwrap_or("Permission requested");
                    return Some(msg.to_string());
                }
            }
        }
        if let Ok(v) = self.api(&format!("/api/session/{}/form", s.id)) {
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

    fn last_message(&self, id: &str, _goal_dir: &Path) -> Option<String> {
        let v = self
            .api(&format!("/api/session/{id}/message?order=desc&limit=30"))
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

    fn tui_new(&self, prompt: &str) -> Command {
        let mut c = command(&self.commands.tui);
        c.args(["--prompt", prompt]);
        c
    }

    /// For a session live in opencode's service this attaches to it there,
    /// which opencode allows between clients of its service.
    fn tui_resume(&self, id: &str) -> Command {
        let mut c = command(&self.commands.tui);
        c.args(["-s", id]);
        c
    }
}
