//! opencode: sessions, permission requests, and questions from its service's API (`opencode api`).

use super::{command, tool_title, Builder, Harness, History, Kind, Observed, Role};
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

    fn history(
        &self,
        id: &str,
        _goal_dir: &Path,
        before: Option<&str>,
        limit: usize,
    ) -> Result<History, String> {
        let mut path = format!("/api/session/{id}/message?limit={}", limit.max(1));
        if let Some(c) = before {
            path.push_str(&format!("&cursor={c}"));
        }
        let v = self.api(&path)?;
        Ok(history_page(&v, limit))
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

/// One page of opencode's message list (newest first) as a conversation page (oldest first).
pub(crate) fn history_page(v: &Value, limit: usize) -> History {
    let list = v["data"].as_array().cloned().unwrap_or_default();
    let mut b = Builder::default();
    for m in list.iter().rev() {
        let id = m["id"].as_str().unwrap_or("");
        let time = m["time"]["created"].as_i64();
        match m["type"].as_str().unwrap_or("") {
            "user" => b.push(id, time, Role::You, m["text"].as_str().unwrap_or("")),
            "assistant" => {
                for c in m["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => b.text(id, time, c["text"].as_str().unwrap_or("")),
                        Some("tool") => b.tool(
                            id,
                            time,
                            c["name"].as_str().unwrap_or("tool"),
                            tool_title(&c["state"]["input"]),
                        ),
                        _ => {}
                    }
                }
            }
            "synthetic" => {
                let md = &m["metadata"];
                let what = m["description"].as_str().unwrap_or("");
                let text = match md["source"].as_str() {
                    Some(source) => {
                        let state = md["state"].as_str().unwrap_or("finished");
                        let exit = md["exit"]
                            .as_i64()
                            .map(|e| format!(" (exit code {e})"))
                            .unwrap_or_default();
                        format!("Background {source} `{what}` {state}{exit}")
                    }
                    None if !what.is_empty() => what.to_string(),
                    None => continue,
                };
                b.push(id, time, Role::Notice, &text);
            }
            _ => {}
        }
    }
    History {
        messages: b.done(),
        before: if list.len() >= limit.max(1) {
            v["cursor"]["next"].as_str().map(str::to_string)
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Role;

    /// Shaped like opencode 2.5.1's `/api/session/<id>/message`, newest first.
    const PAGE: &str = r#"{"data":[
      {"id":"m7","time":{"created":7},"type":"idle","outcome":"succeeded"},
      {"id":"m6","time":{"created":6},"type":"assistant","content":[{"type":"text","text":"DONE"}]},
      {"id":"m5","time":{"created":5},"type":"synthetic","description":"sleep 30; echo hi","metadata":{"source":"shell","state":"completed","exit":0},"text":"<background-result>hi</background-result>"},
      {"id":"m4","time":{"created":4},"type":"idle","outcome":"succeeded"},
      {"id":"m3","time":{"created":3},"type":"assistant","content":[{"type":"text","text":"STARTED"}]},
      {"id":"m2","time":{"created":2},"type":"assistant","content":[{"type":"reasoning","text":""},{"type":"tool","name":"shell","state":{"status":"completed","input":{"command":"sleep 30; echo hi","background":true}}}]},
      {"id":"m1","time":{"created":1},"type":"user","text":"Run it in the background","files":[]}
    ],"cursor":{"previous":"p","next":"older"}}"#;

    #[test]
    fn a_message_page_reads_as_the_conversation() {
        let v: Value = serde_json::from_str(PAGE).unwrap();
        let h = history_page(&v, 7);
        let got: Vec<(Role, &str, usize)> = h
            .messages
            .iter()
            .map(|m| (m.role, m.text.as_str(), m.tools.len()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Role::You, "Run it in the background", 0),
                (Role::Agent, "STARTED", 1),
                (
                    Role::Notice,
                    "Background shell `sleep 30; echo hi` completed (exit code 0)",
                    0
                ),
                (Role::Agent, "DONE", 0),
            ]
        );
        assert_eq!(h.messages[1].tools[0].title, "sleep 30; echo hi");
        assert_eq!(h.messages[1].id, "m2");
        assert_eq!(h.before.as_deref(), Some("older"));
        // A short page is the last one.
        assert_eq!(history_page(&v, 50).before, None);
    }
}
