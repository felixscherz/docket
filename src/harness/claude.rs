//! Claude Code: `claude agents --json` for running sessions, transcripts under
//! `~/.claude/projects/` for ended ones, and a hook for "waiting on me".

use super::{
    command, tool_title, Builder, Ended, Harness, History, HookReport, Kind, Message, Observed,
    Role,
};
use crate::config::Commands;
use crate::observe::{pid_alive, run_api, Source};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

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

    fn history(
        &self,
        id: &str,
        goal_dir: &Path,
        before: Option<&str>,
        limit: usize,
    ) -> Result<History, String> {
        let Some((_, path)) = transcripts(goal_dir).into_iter().find(|(i, _)| i == id) else {
            return Ok(History::default());
        };
        let all = conversation_cached(&path)?;
        Ok(page(&all, before, limit))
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
pub(crate) fn folder_name(path: &Path) -> String {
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

/// A page of `all` by index: the cursor is the index of the first message of the page after it.
pub(crate) fn page(all: &[Message], before: Option<&str>, limit: usize) -> History {
    let end = before
        .and_then(|b| b.parse::<usize>().ok())
        .unwrap_or(all.len())
        .min(all.len());
    let start = end.saturating_sub(limit.max(1));
    History {
        messages: all[start..end].to_vec(),
        before: (start > 0).then(|| start.to_string()),
    }
}

type Cache = HashMap<PathBuf, (u64, std::time::SystemTime, std::sync::Arc<Vec<Message>>)>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// The conversation of a transcript, read again only when the file changed.
fn conversation_cached(path: &Path) -> Result<std::sync::Arc<Vec<Message>>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let key = (meta.len(), meta.modified().map_err(|e| e.to_string())?);
    if let Some((len, at, msgs)) = CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(path)
    {
        if (*len, *at) == key {
            return Ok(msgs.clone());
        }
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let msgs = std::sync::Arc::new(conversation(&text)?);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() > 32 {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), (key.0, key.1, msgs.clone()));
    Ok(msgs)
}

fn time_of(e: &Value) -> Option<i64> {
    let t = e["timestamp"].as_str()?;
    chrono::DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|d| d.timestamp_millis())
}

/// The text between `<tag>` and `</tag>`.
fn tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(text[start..end].trim())
}

/// The messages of a Claude Code transcript, along the branch that ends at its newest entry.
/// Lines that do not parse are skipped; a transcript with lines but none that parse is an error.
pub(crate) fn conversation(text: &str) -> Result<Vec<Message>, String> {
    let mut entries: Vec<Value> = Vec::new();
    let mut lines = 0;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        lines += 1;
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            entries.push(v);
        }
    }
    if lines > 0 && entries.is_empty() {
        return Err("no line of the transcript parses".into());
    }
    let chain = branch(&entries);
    let mut b = Builder::default();
    for e in chain {
        let id = e["uuid"].as_str().unwrap_or("");
        let time = time_of(e);
        let t = e["type"].as_str().unwrap_or("");
        if e["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        if e["isCompactSummary"].as_bool() == Some(true)
            || (t == "system" && e["subtype"].as_str() == Some("compact_boundary"))
        {
            if b.last_text() != Some(COMPACTED) {
                b.push(id, time, Role::Notice, COMPACTED);
            }
            continue;
        }
        match t {
            "user" => {
                if e["isMeta"].as_bool() == Some(true) {
                    continue;
                }
                let content = &e["message"]["content"];
                let text = match content {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => {
                        if a.iter().any(|c| c["type"] == "tool_result") {
                            continue;
                        }
                        a.iter()
                            .filter(|c| c["type"] == "text")
                            .filter_map(|c| c["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                    _ => continue,
                };
                match e["origin"]["kind"].as_str() {
                    Some("task-notification") => {
                        let summary = tag(&text, "summary").unwrap_or("A background task finished");
                        b.push(id, time, Role::Notice, summary);
                    }
                    Some("peer" | "coordinator" | "observer" | "observer-activity") => {}
                    _ => {
                        if let Some(cmd) = tag(&text, "command-name") {
                            let args = tag(&text, "command-args").unwrap_or("");
                            b.push(id, time, Role::You, &format!("{cmd} {args}"));
                        } else if text.trim_start().starts_with("<local-command")
                            || text.trim_start().starts_with("<system-reminder>")
                        {
                        } else {
                            b.push(id, time, Role::You, &text);
                        }
                    }
                }
            }
            "assistant" => {
                for c in e["message"]["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => b.text(id, time, c["text"].as_str().unwrap_or("")),
                        Some("tool_use") => b.tool(
                            id,
                            time,
                            c["name"].as_str().unwrap_or("tool"),
                            tool_title(&c["input"]),
                        ),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(b.done())
}

const COMPACTED: &str = "Conversation compacted";

/// The entries along the branch that ends at the newest conversation entry, oldest first.
/// A compaction starts a new root that names the old branch as its logical parent;
/// the walk goes on through it. Without parent links it is the file's order.
fn branch(entries: &[Value]) -> Vec<&Value> {
    let by_id: HashMap<&str, &Value> = entries
        .iter()
        .filter_map(|e| Some((e["uuid"].as_str()?, e)))
        .collect();
    let Some(last) = entries.iter().rev().find(|e| {
        matches!(e["type"].as_str(), Some("user" | "assistant"))
            && e["isSidechain"].as_bool() != Some(true)
            && e["uuid"].is_string()
    }) else {
        return Vec::new();
    };
    let mut out = vec![last];
    let mut seen: HashSet<&str> = HashSet::new();
    let mut cur = last;
    loop {
        let parent = cur["parentUuid"]
            .as_str()
            .or_else(|| cur["logicalParentUuid"].as_str());
        let Some(next) = parent.and_then(|p| by_id.get(p)) else {
            break;
        };
        if !seen.insert(next["uuid"].as_str().unwrap_or("")) {
            break;
        }
        out.push(next);
        cur = next;
    }
    out.reverse();
    out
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

    /// Shaped like Claude Code 2.1.348's transcripts: a prompt, a background command whose
    /// notification starts a turn of its own, a rewound branch, a compaction, a subagent's sidechain,
    /// a slash command, meta entries, and a line that does not parse.
    const TRANSCRIPT: &str = r#"{"type":"permission-mode","cwd":"/p/goals/g"}
{"type":"user","uuid":"a1","parentUuid":null,"timestamp":"2026-12-16T13:00:00Z","origin":{"kind":"human"},"message":{"role":"user","content":"Run the tests in the background"}}
{"type":"assistant","uuid":"a2","parentUuid":"a1","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"}]}}
{"type":"assistant","uuid":"a3","parentUuid":"a2","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test","description":"Run the tests","run_in_background":true}}]}}
{"type":"user","uuid":"a4","parentUuid":"a3","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"Command running in background"}]}}
{"type":"assistant","uuid":"a5","parentUuid":"a4","message":{"role":"assistant","content":[{"type":"text","text":"Started the tests."}]}}
{"type":"system","uuid":"a6","parentUuid":"a5","subtype":"stop_hook_summary"}
{"type":"user","uuid":"a7","parentUuid":"a6","isMeta":true,"message":{"role":"user","content":"<system-reminder>x</system-reminder>"}}
{"type":"user","uuid":"a8","parentUuid":"a7","origin":{"kind":"task-notification"},"message":{"role":"user","content":"<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Run the tests\" completed (exit code 0)</summary>\n</task-notification>"}}
{"type":"assistant","uuid":"a9","parentUuid":"a8","message":{"role":"assistant","content":[{"type":"text","text":"All tests pass."}]}}
{"type":"user","uuid":"s1","parentUuid":"a9","isSidechain":true,"message":{"role":"user","content":"subagent prompt"}}
not json
{"type":"user","uuid":"b1","parentUuid":"a9","origin":{"kind":"human"},"message":{"role":"user","content":"Old branch, rewound"}}
{"type":"system","uuid":"c0","parentUuid":null,"logicalParentUuid":"a9","subtype":"compact_boundary"}
{"type":"user","uuid":"c1","parentUuid":"c0","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued..."}}
{"type":"user","uuid":"c2","parentUuid":"c1","message":{"role":"user","content":"<command-name>/review</command-name>\n<command-args>the diff</command-args>"}}
{"type":"user","uuid":"c3","parentUuid":"c2","message":{"role":"user","content":"<local-command-stdout>ok</local-command-stdout>"}}
{"type":"assistant","uuid":"c4","parentUuid":"c3","message":{"role":"assistant","content":[{"type":"text","text":"Looks good."},{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"src/lib.rs"}}]}}
{"type":"assistant","uuid":"c5","parentUuid":"c4","message":{"role":"assistant","content":[{"type":"text","text":"One nit."}]}}
"#;

    fn summary(msgs: &[Message]) -> Vec<(Role, String, usize)> {
        msgs.iter()
            .map(|m| (m.role, m.text.clone(), m.tools.len()))
            .collect()
    }

    #[test]
    fn a_transcript_reads_as_the_conversation_on_its_newest_branch() {
        let msgs = conversation(TRANSCRIPT).unwrap();
        assert_eq!(
            summary(&msgs),
            vec![
                (Role::You, "Run the tests in the background".into(), 0),
                (Role::Agent, "Started the tests.".into(), 1),
                (
                    Role::Notice,
                    "Background command \"Run the tests\" completed (exit code 0)".into(),
                    0
                ),
                (Role::Agent, "All tests pass.".into(), 0),
                (Role::Notice, "Conversation compacted".into(), 0),
                (Role::You, "/review the diff".into(), 0),
                (Role::Agent, "Looks good.\n\nOne nit.".into(), 1),
            ]
        );
        assert_eq!(msgs[1].tools[0].title, "Run the tests");
        assert_eq!(msgs[6].tools[0].title, "src/lib.rs");
        assert_eq!(msgs[0].id, "a1");
        assert!(msgs[0].time.is_some());
    }

    #[test]
    fn a_transcript_that_does_not_parse_is_an_error_and_an_empty_one_is_empty() {
        assert!(conversation("garbage\nmore garbage\n").is_err());
        assert_eq!(conversation("").unwrap(), Vec::new());
    }

    #[test]
    fn pages_go_back_from_the_newest() {
        let msgs = conversation(TRANSCRIPT).unwrap();
        let p1 = page(&msgs, None, 3);
        assert_eq!(p1.messages, msgs[4..].to_vec());
        let p2 = page(&msgs, p1.before.as_deref(), 3);
        assert_eq!(p2.messages, msgs[1..4].to_vec());
        let p3 = page(&msgs, p2.before.as_deref(), 3);
        assert_eq!(p3.messages, msgs[..1].to_vec());
        assert_eq!(p3.before, None);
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
