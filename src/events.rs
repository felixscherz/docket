//! Events and the commands that handle them.
//!
//! Each handler runs through `sh -c` in the project root, with the event as JSON on stdin and
//! `DOCKET_EVENT` set to its name. Handlers run in the background; docket never waits on one.
//! A handler is killed after 10 seconds; failures are logged and not retried.

use crate::config::{GlobalConfig, Handler, ProjectConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub const HANDLER_TIMEOUT: Duration = Duration::from_secs(10);

pub const EVENTS: &[&str] = &[
    "goal.created",
    "goal.done",
    "worktree.created",
    "session.started",
    "session.working",
    "session.waiting",
    "session.done",
    "session.interrupted",
    "session.error",
    "pr.opened",
    "pr.merged",
    "ci.failed",
    "ci.passed",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRef {
    pub id: String,
    pub harness: String,
    pub place: String,
    pub activity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
    pub time: String,
    pub project: String,
    pub goal: Option<String>,
    pub session: Option<SessionRef>,
    pub data: Value,
}

impl Event {
    pub fn new(
        event: &str,
        project: &Path,
        goal: Option<&str>,
        session: Option<SessionRef>,
        data: Value,
    ) -> Self {
        Self {
            event: event.into(),
            time: crate::paths::now_rfc3339(),
            project: project.to_string_lossy().into(),
            goal: goal.map(str::to_string),
            session,
            data,
        }
    }
}

fn log(line: &str) {
    let path = crate::paths::events_log();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{} {line}", crate::paths::now_rfc3339());
    }
}

/// Deliver an event: log it, run the built-in notification and every matching handler.
/// Returns at once; handlers run on the tokio runtime.
pub fn emit(ev: Event) {
    let json = serde_json::to_string(&ev).unwrap_or_default();
    log(&format!("event {json}"));
    let root = PathBuf::from(&ev.project);
    let global = GlobalConfig::load().unwrap_or_default();
    let project = ProjectConfig::load(&root).unwrap_or_default();
    let mut handlers: Vec<Handler> = global.on.clone();
    handlers.extend(project.on.clone());

    if global.notify.unwrap_or(true) && std::env::var_os("DOCKET_NO_NOTIFY").is_none() {
        if let Some((title, body)) = notification(&ev) {
            tokio::spawn(notify_macos(title, body));
        }
    }
    for h in handlers.into_iter().filter(|h| h.matches(&ev.event)) {
        let json = json.clone();
        let name = ev.event.clone();
        let root = root.clone();
        tokio::spawn(async move { run_handler(h, name, json, root).await });
    }
}

async fn run_handler(h: Handler, name: String, json: String, root: PathBuf) {
    let child = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(&h.run)
        .current_dir(&root)
        .env("DOCKET_EVENT", &name)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            return log(&format!(
                "handler {:?} for {name} could not start: {e}",
                h.run
            ))
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(format!("{json}\n").as_bytes()).await;
    }
    match tokio::time::timeout(HANDLER_TIMEOUT, child.wait_with_output()).await {
        Err(_) => log(&format!(
            "handler {:?} for {name} killed after {}s",
            h.run,
            HANDLER_TIMEOUT.as_secs()
        )),
        Ok(Err(e)) => log(&format!("handler {:?} for {name} failed: {e}", h.run)),
        Ok(Ok(out)) if !out.status.success() => log(&format!(
            "handler {:?} for {name} exited with {}: {}",
            h.run,
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(Ok(_)) => {}
    }
}

pub(crate) fn notification(ev: &Event) -> Option<(String, String)> {
    let goal = ev.goal.clone().unwrap_or_default();
    let msg = ev
        .data
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    let short: String = msg.chars().take(140).collect();
    match ev.event.as_str() {
        "session.waiting" => Some((format!("docket: {goal} waits on you"), short)),
        "session.done" => Some((format!("docket: {goal} finished a turn"), short)),
        "ci.failed" => Some((
            format!("docket: {goal} CI failed"),
            ev.data
                .get("repo")
                .and_then(|r| r.as_str())
                .unwrap_or("")
                .into(),
        )),
        _ => None,
    }
}

async fn notify_macos(title: String, body: String) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        esc(&body),
        esc(&title)
    );
    let _ = tokio::time::timeout(
        HANDLER_TIMEOUT,
        tokio::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .kill_on_drop(true)
            .output(),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_notification_covers_waiting_done_and_failed_ci() {
        let ev = |name: &str| {
            Event::new(
                name,
                Path::new("/p"),
                Some("G"),
                None,
                serde_json::json!({"message": "m", "repo": "api"}),
            )
        };
        assert!(notification(&ev("session.waiting"))
            .unwrap()
            .0
            .contains("waits on you"));
        assert!(notification(&ev("session.done")).is_some());
        assert!(notification(&ev("ci.failed")).unwrap().1.contains("api"));
        assert!(notification(&ev("session.working")).is_none());
        assert!(notification(&ev("goal.created")).is_none());
    }
}
