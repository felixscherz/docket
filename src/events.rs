//! Events and their `[[on]]` handlers, and `before_delete` hooks. Both run in `dk serve`.

use crate::config::{self, Handler, Hook};
use crate::paths;
use crate::space::{Kind, SessionRecord, Space};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

static BUS: OnceLock<broadcast::Sender<Value>> = OnceLock::new();

/// Everything `watch` streams: `{"type": "event", "event": …}` for each event emitted, and
/// `{"type": "changed"}` when a session's state or activity changes.
pub fn bus() -> &'static broadcast::Sender<Value> {
    BUS.get_or_init(|| broadcast::channel(4096).0)
}

/// Tell `watch` clients that something changed.
pub fn changed() {
    let _ = bus().send(json!({"type": "changed"}));
}

pub fn session_json(r: &SessionRecord) -> Value {
    json!({"id": r.id, "harness": r.harness, "started_by": r.started_by, "for": r.whom, "state": r.state})
}

/// Does a handler's `event` (a name, or a prefix such as `session.*`) match?
fn event_matches(pattern: &str, event: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix('*') {
        Some(prefix) => event.starts_with(prefix),
        None => pattern == event,
    }
}

/// The handlers that see an event: the user's; the project's for its workspaces and its own sessions; a bot's for
/// events in it, of sessions it started, and of workspaces it created.
fn handlers_for(
    event: &str,
    space: Option<&Space>,
    created_by: Option<&str>,
    session: Option<&SessionRecord>,
) -> Vec<Handler> {
    let mut out = Vec::new();
    let Ok(user) = config::load_user() else {
        return out;
    };
    out.extend(user.on.iter().cloned());
    let mut bot_dirs: Vec<PathBuf> = Vec::new();
    let mut add_bot = |name: &str| {
        if let Ok((dir, _)) = crate::inventory::find_bot(&user, name) {
            if !bot_dirs.contains(&dir) {
                bot_dirs.push(dir);
            }
        }
    };
    if let Some(s) = space {
        match s.kind {
            Kind::Workspace => {
                if let Some(p) = &s.project {
                    if let Ok(pc) = config::load_project(p) {
                        out.extend(pc.on);
                    }
                }
                if let Some(by) = created_by {
                    if let Some(b) = by.strip_prefix("bot:") {
                        add_bot(b);
                    }
                }
            }
            Kind::Bot => add_bot(&s.name),
            // docs/specs/project-sessions.md: an unreadable docket.toml's handlers are skipped with a note in
            // serve.log; a missing one has none.
            Kind::Project => match config::load_project(&s.dir) {
                Ok(pc) => out.extend(pc.on),
                Err(e) if s.dir.join("docket.toml").is_file() => paths::log(&format!(
                    "{event}: skipped the handlers of {}: {e:#}",
                    s.dir.join("docket.toml").display()
                )),
                Err(_) => {}
            },
        }
    }
    if let Some(r) = session {
        if let Some(b) = r.started_by.strip_prefix("bot:") {
            add_bot(b);
        }
    }
    for d in bot_dirs {
        if let Ok(b) = config::load_bot(&d) {
            out.extend(b.on);
        }
    }
    out
}

/// Emit an event: hand it to its handlers, each run asynchronously and killed after 10 seconds. It is for whom its
/// session or else its workspace is.
pub fn emit(event: &str, space: Option<&Space>, session: Option<&SessionRecord>, data: Value) {
    let whom = match session {
        Some(r) => r.whom.clone(),
        None => space.and_then(|s| s.whom()),
    };
    emit_for(whom, event, space, session, data)
}

/// `emit`, for whom the turn or the caller it is about is.
pub fn emit_for(
    whom: Option<String>,
    event: &str,
    space: Option<&Space>,
    session: Option<&SessionRecord>,
    data: Value,
) {
    let created_by = space.and_then(|s| s.created_by());
    emit_as(event, space, created_by, whom, session, data)
}

/// `emit_for`, with the workspace's creator given (for a workspace whose files are gone).
pub fn emit_as(
    event: &str,
    space: Option<&Space>,
    created_by: Option<String>,
    whom: Option<String>,
    session: Option<&SessionRecord>,
    data: Value,
) {
    let space_json = space.map(|s| {
        let mut v = s.event_json();
        v["created_by"] = json!(created_by);
        v
    });
    let ev = json!({
        "event": event,
        "time": paths::now_rfc3339(),
        "space": space_json,
        "session": session.map(session_json),
        "for": whom,
        "data": data,
    });
    if event == "notify" {
        crate::notices::keep(&ev);
    }
    let _ = bus().send(json!({"type": "event", "event": ev.clone()}));
    let cwd = space
        .map(|s| s.dir.clone())
        .filter(|d| d.is_dir())
        .unwrap_or_else(paths::home);
    let handlers = handlers_for(event, space, created_by.as_deref(), session);
    run_handlers(handlers, ev, session.map(|r| r.started_by.as_str()), &cwd);
}

/// An event of a linked machine: my own handlers run for it, when it is for me there, as `you`, or for everyone
/// (docs/specs/machines.md, "Watching several machines"). `started_by` is who started its session, as this machine
/// names them.
pub fn linked(ev: Value, you: Option<&str>, started_by: Option<&str>) {
    if ev["for"].as_str().is_some_and(|p| Some(p) != you) {
        return;
    }
    if let Ok(user) = config::load_user() {
        run_handlers(user.on, ev, started_by, &paths::home());
    }
}

/// Run those of the handlers that are for this event.
fn run_handlers(
    handlers: Vec<Handler>,
    ev: Value,
    started_by: Option<&str>,
    cwd: &std::path::Path,
) {
    let event = ev["event"].as_str().unwrap_or("").to_string();
    for h in handlers {
        if !event_matches(&h.event, &event) {
            continue;
        }
        if let Some(want) = &h.started_by {
            if !started_by.is_some_and(|by| want.iter().any(|w| w == by)) {
                continue;
            }
        }
        let ev = ev.clone();
        let cwd = cwd.to_path_buf();
        let event = event.clone();
        tokio::spawn(async move {
            if let Err(e) = run_handler(&h, &event, &ev, &cwd).await {
                paths::log(&format!("handler for {event} ({}) failed: {e:#}", h.run));
            }
        });
    }
}

async fn run_handler(h: &Handler, event: &str, ev: &Value, cwd: &std::path::Path) -> Result<()> {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg(&h.run)
        .current_dir(cwd)
        .env("DOCKET_EVENT", event)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    for v in crate::names::IDENTITY_VARS {
        cmd.env_remove(v);
    }
    // What a handler asks for is for nobody in particular.
    cmd.env(crate::names::FOR_VAR, "");
    let mut child = cmd.spawn()?;
    let pgid = child.id().unwrap_or(0) as i32;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(ev.to_string().as_bytes()).await;
    }
    let res = tokio::time::timeout(paths::timeout(10), child.wait_with_output()).await;
    if res.is_err() && pgid > 0 {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
    match res {
        Ok(Ok(out)) if out.status.success() => Ok(()),
        Ok(Ok(out)) => bail!(
            "exit {}: {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => bail!("killed after 10 seconds"),
    }
}

/// The `before_delete` hooks of a space: the user's first, then the project's or the bot's.
pub fn hooks_for(space: &Space) -> Vec<Hook> {
    hooks_or_unreadable(space).0
}

/// The `before_delete` hooks of a space, and why the project's could not be read when they could not
/// (docs/specs/projects.md, "When the project is unreadable": a failed hook).
pub fn hooks_or_unreadable(space: &Space) -> (Vec<Hook>, Option<String>) {
    let mut out = Vec::new();
    let mut unreadable = None;
    if let Ok(u) = config::load_user() {
        out.extend(u.before_delete);
    }
    match space.kind {
        Kind::Workspace => {
            if let Some(p) = &space.project {
                match config::load_project(p) {
                    Ok(pc) => out.extend(pc.before_delete),
                    Err(e) => {
                        unreadable = Some(format!(
                            "the project's before_delete hooks cannot be read: {e:#}"
                        ))
                    }
                }
            }
        }
        Kind::Bot => {
            if let Ok(b) = config::load_bot(&space.dir) {
                out.extend(b.before_delete);
            }
        }
        // A project is never deleted by docket; only the user's hooks apply.
        Kind::Project => {}
    }
    (out, unreadable)
}

/// Run one hook synchronously; a non-zero exit or more than 5 minutes is a failure.
pub async fn run_hook(space: &Space, hook: &Hook) -> Result<()> {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg(&hook.run)
        .current_dir(&space.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for v in crate::names::IDENTITY_VARS {
        cmd.env_remove(v);
    }
    cmd.envs(space.env())
        .env(crate::names::FOR_VAR, space.whom().unwrap_or_default());
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin
            .write_all(space.record_json().to_string().as_bytes())
            .await;
    }
    match tokio::time::timeout(paths::timeout(300), child.wait_with_output()).await {
        Ok(Ok(out)) if out.status.success() => Ok(()),
        Ok(Ok(out)) => bail!(
            "hook `{}` exited {}: {}",
            hook.run,
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => bail!("hook `{}` ran longer than 5 minutes", hook.run),
    }
}

/// How long the app has to answer an offer (docs/specs/app.md, "Notifications"): a second, scaled by
/// `DOCKET_TIMEOUT_SCALE`.
pub fn offer_limit() -> Duration {
    paths::timeout(1)
}

/// Offer an event to the app: one JSON line with the event, answered by one with `answer`. True when the app says it
/// has `handled` it. False when there is no app, it has no permission, or it does not answer in time; the connection
/// is closed by then, which tells the app not to show it any more.
fn offer_to_app(ev: &Value) -> bool {
    use std::io::{Read, Write};
    let deadline = Instant::now() + offer_limit();
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(paths::app_socket()) else {
        return false;
    };
    let _ = s.set_write_timeout(Some(offer_limit()));
    if s.write_all(format!("{ev}\n").as_bytes()).is_err() {
        return false;
    }
    let (mut line, mut part) = (Vec::new(), [0u8; 256]);
    while !line.contains(&b'\n') {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match s.read(&mut part) {
            Ok(n @ 1..) => line.extend_from_slice(&part[..n]),
            _ => return false,
        }
    }
    serde_json::from_slice::<Value>(&line).is_ok_and(|v| v["answer"] == "handled")
}

/// `dk __notify`: show a macOS notification for the event on stdin, by the app, else through `osascript`.
pub fn notify_mac() -> i32 {
    use std::io::Read;
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    let ev: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    if ev.is_object() && offer_to_app(&ev) {
        return 0;
    }
    let event = ev["event"].as_str().unwrap_or("docket");
    let mut space = ev["space"]["name"].as_str().unwrap_or("").to_string();
    if let Some(m) = ev["machine"].as_str() {
        space = format!("{space} on {m}").trim_start().to_string();
    }
    let text = match event {
        "notify" => ev["data"]["text"].as_str().unwrap_or("").to_string(),
        "session.waiting" => "waiting for an answer".into(),
        "session.done" => "turn done".into(),
        other => other.to_string(),
    };
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"docket\" subtitle \"{}\"",
        esc(&text),
        esc(&space)
    );
    std::process::Command::new("osascript")
        .args(["-e", &script])
        .status()
        .map(|s| s.code().unwrap_or(1))
        .unwrap_or(1)
}
