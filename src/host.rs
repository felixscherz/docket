//! Hosting sessions in `dk serve`: one launcher process per session, the session log, queued prompts,
//! permission requests and questions, resume, forks, stopping, handing over, exports and waiting.

use crate::acp::{Conn, Incoming};
use crate::config::{self, Launcher};
use crate::events::{self, session_json};
use crate::messages::{self, Draft, Message, Outcome, Sender};
use crate::paths;
use crate::people::Asker;
use crate::space::{self, lock, Kind, SessionRecord, Space};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex, Notify};

/// How a prompt ended, for the client that sent it.
#[derive(Clone, Debug)]
pub enum PromptEnd {
    Stop(String),
    Error(String),
}

/// What attached clients see.
#[derive(Clone, Debug)]
pub enum Push {
    /// A `session/update` notification's `update`.
    Update(Value),
    /// A prompt someone sent, with the attached client it came from.
    UserPrompt {
        origin: Option<u64>,
        blocks: Value,
        /// Who sent it and whom it is for; for a message also its ID and reply address.
        meta: Value,
    },
    /// An open permission request or question.
    Request {
        rid: u64,
        method: String,
        params: Value,
    },
    /// The open request was answered.
    Resolved {
        rid: u64,
        by: String,
        answer: String,
    },
    State(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: String,
    pub activity: String,
    pub turns: u64,
}

/// A prompt from an attached client. Messages wait on disk instead (`messages`).
struct Prompt {
    /// Its place among the prompts and messages of the session.
    seq: u64,
    blocks: Value,
    /// Whether docket put a line before it that says who wrote it.
    header: bool,
    origin: Option<u64>,
    who: Asker,
    done: Option<oneshot::Sender<PromptEnd>>,
}

struct Running {
    /// Which turn it is, so what a lost turn leaves behind never touches a later one.
    turn: u64,
    done: Option<oneshot::Sender<PromptEnd>>,
    /// Whom it is for (docs/specs/identities.md).
    whom: Option<String>,
    /// The address that follows it (docs/specs/follow.md).
    follow: Option<String>,
    /// Whether the follower has heard that the turn waits.
    told_waiting: bool,
}

/// A notice on its way to a follower.
struct Notice {
    to: String,
    whom: Option<String>,
    text: String,
}

#[derive(Clone)]
struct OpenReq {
    rid: u64,
    agent_id: Value,
    method: String,
    params: Value,
}

struct Proc {
    conn: Arc<Conn>,
    caps: Value,
    pgid: u32,
    gen: u64,
}

struct Inner {
    record: SessionRecord,
    proc: Option<Proc>,
    queue: VecDeque<Prompt>,
    running: Option<Running>,
    open: Option<OpenReq>,
    stopping: bool,
    /// A turn failed: messages wait until something new is sent (docs/specs/messages.md, "Delivery").
    paused: bool,
    /// The launcher process that exited last, so one that dies before it is taken into use is noticed.
    exited: u64,
}

pub struct Sess {
    pub id: String,
    pub space: Space,
    /// Held while the session is resumed, stopped or handed over, so these exclude each other.
    life: Mutex<()>,
    /// Told when the session is being stopped, so a resume under way gives up.
    give_up: Notify,
    inner: Mutex<Inner>,
    status: watch::Sender<Status>,
    pub bcast: broadcast::Sender<Push>,
    /// The process group of the launcher started last, so a start that times out can end it.
    last_pgid: AtomicU32,
    /// The last 20 lines of that launcher's stderr.
    stderr_tail: Arc<StdMutex<VecDeque<String>>>,
}

impl Sess {
    fn tail(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap()
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Sess {
    /// The queues this session works through: its own, and its bot's when it is the main session.
    fn queues(&self) -> Vec<PathBuf> {
        let mut q = vec![messages::session_queue(&self.space, &self.id)];
        if self.space.main_session().as_deref() == Some(self.id.as_str()) {
            q.push(messages::bot_queue(&self.space));
        }
        q
    }

    /// The message to run next, with the queue it is in.
    fn next_message(&self) -> Option<(PathBuf, Message)> {
        self.queues()
            .into_iter()
            .filter_map(|q| messages::waiting(&q).into_iter().next().map(|m| (q, m)))
            .min_by_key(|(_, m)| m.seq)
    }

    /// Will a prompt or a message run without anything new being sent?
    fn has_next(&self, inner: &Inner) -> bool {
        !inner.queue.is_empty()
            || (inner.proc.is_some() && !inner.paused && self.next_message().is_some())
    }

    /// The number of messages waiting.
    pub fn waiting(&self) -> usize {
        self.queues()
            .iter()
            .map(|q| messages::waiting(q).len())
            .sum()
    }

    /// Who follows the running turn and the messages waiting, each once.
    pub async fn followed_by(&self) -> Vec<String> {
        let i = self.inner.lock().await;
        let running = i.running.as_ref().and_then(|r| r.follow.clone());
        let waiting = self
            .queues()
            .into_iter()
            .flat_map(|q| messages::waiting(&q))
            .filter_map(|m| m.follow);
        let mut out: Vec<String> = Vec::new();
        for f in running.into_iter().chain(waiting) {
            if !out.contains(&f) {
                out.push(f);
            }
        }
        out
    }

    fn publish(&self, inner: &Inner) {
        let activity = if inner.open.is_some() {
            "waiting"
        } else if inner.running.is_some() || self.has_next(inner) {
            "working"
        } else {
            "idle"
        };
        self.status.send_modify(|s| {
            s.state = inner.record.state.clone();
            s.activity = activity.into();
        });
        crate::events::changed();
    }

    pub fn subscribe_status(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    /// Whom what this session asks for is for: whom its running turn is, else its last one, else the session itself.
    pub async fn whom(&self) -> Option<String> {
        let i = self.inner.lock().await;
        if let Some(r) = &i.running {
            return r.whom.clone();
        }
        let acp = i.record.acp_session_id.as_str();
        read_log(&self.space.log_path(&self.id))
            .iter()
            .rev()
            // A fork's log starts with its source's.
            .find(|e| {
                let m = &e["message"];
                e["dir"] == "out"
                    && m["method"] == "session/prompt"
                    && m["params"]["sessionId"] == acp
            })
            .map(|e| e["for"].as_str().map(str::to_string))
            .unwrap_or_else(|| i.record.whom.clone())
    }

    pub async fn record(&self) -> SessionRecord {
        self.inner.lock().await.record.clone()
    }

    /// The open request, for a client attaching.
    pub async fn open_request(&self) -> Option<(u64, String, Value)> {
        let i = self.inner.lock().await;
        i.open
            .as_ref()
            .map(|o| (o.rid, o.method.clone(), o.params.clone()))
    }
}

pub struct Host {
    sessions: StdMutex<HashMap<String, Arc<Sess>>>,
    next_rid: AtomicU64,
    next_gen: AtomicU64,
    /// The model each session's agent reports, `{id, name}` or null, by docket session ID
    /// (from the test drive, docs/feedback.md: harness and model visibility).
    models: StdMutex<HashMap<String, Value>>,
    /// One lock per bot folder, held while its main session is resumed, started or cleared.
    mains: StdMutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    next_turn: AtomicU64,
    /// Notices to followers. Sending one never waits, so it is safe while a session is locked; `send_notices` delivers.
    notices: mpsc::UnboundedSender<Notice>,
    notices_rx: StdMutex<Option<mpsc::UnboundedReceiver<Notice>>>,
    /// `dk serve` is stopping: the turns it ends are lost, which the next start says.
    shutting_down: AtomicBool,
}

/// The model an ACP message reports: a config option of category `model` (in `session/new`, `session/load` and
/// `config_option_update`), else the unstable `models` field. `{id, name}`, or None when it says nothing.
pub fn model_of(v: &Value) -> Option<Value> {
    fn named(opts: &Value, cur: &Value) -> Option<Value> {
        for o in opts.as_array().into_iter().flatten() {
            // Options may be grouped: {group, name, options}.
            if let Some(n) = named(&o["options"], cur) {
                return Some(n);
            }
            if &o["value"] == cur {
                return Some(o["name"].clone());
            }
        }
        None
    }
    if let Some(opts) = v["configOptions"].as_array() {
        if let Some(o) = opts
            .iter()
            .find(|o| o["category"] == "model" || o["id"] == "model")
        {
            let cur = &o["currentValue"];
            let name = named(&o["options"], cur).unwrap_or_else(|| cur.clone());
            return Some(json!({"id": cur, "name": name}));
        }
    }
    let cur = &v["models"]["currentModelId"];
    if cur.is_string() {
        let name = v["models"]["availableModels"]
            .as_array()
            .and_then(|a| a.iter().find(|m| &m["modelId"] == cur))
            .map(|m| m["name"].clone())
            .unwrap_or_else(|| cur.clone());
        return Some(json!({"id": cur, "name": name}));
    }
    None
}

/// The space folder of a session's log, `<space>/.docket/sessions/<id>.jsonl`, when it is gone: nothing is written.
fn space_gone(log: &Path) -> bool {
    log.ancestors()
        .nth(3)
        .is_some_and(|d| !d.as_os_str().is_empty() && space::gone(d))
}

/// Append an entry to a session log: `time`, `dir`, and the fields given.
/// Put a line before a prompt that says which person wrote it, unless it is a command of the harness.
fn say_who(blocks: &mut Value, by: &str) -> bool {
    let Some(list) = blocks.as_array_mut() else {
        return false;
    };
    let text = list
        .first()
        .and_then(|b| b["text"].as_str())
        .map(str::to_string);
    let Some(line) = messages::person_line(by, text.as_deref().unwrap_or(""), None) else {
        return false;
    };
    match text {
        Some(t) => list[0]["text"] = json!(format!("{line}\n{t}")),
        None => list.insert(0, json!({"type": "text", "text": format!("{line}\n")})),
    }
    true
}

fn log_entry(path: &Path, dir: &str, fields: &[(&str, &Value)]) {
    if space_gone(path) {
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let mut line = json!({"time": paths::now_rfc3339(), "dir": dir});
        for (k, v) in fields {
            line[*k] = (*v).clone();
        }
        let _ = writeln!(f, "{line}");
    }
}

fn log_note(path: &Path, note: &str) {
    log_entry(path, "out", &[("note", &json!(note))]);
}

/// The note in a session's log when a turn was lost with its agent.
const TURN_LOST: &str = "turn lost";

/// The log entry of the prompt whose turn has not ended, when a log ends with one.
fn turn_open(log: &[Value]) -> Option<&Value> {
    let mut open: Option<&Value> = None;
    for e in log {
        let m = &e["message"];
        if e["note"] == TURN_LOST {
            open = None;
        } else if e["dir"] == "out" && m["method"] == "session/prompt" {
            open = Some(e);
        } else if e["dir"] == "in"
            && m.get("method").is_none()
            && open.map(|o| &o["message"]["id"]) == m.get("id")
        {
            open = None;
        }
    }
    open
}

fn kill_group(pgid: u32) {
    unsafe {
        libc::kill(-(pgid as i32), libc::SIGTERM);
    }
    let pgid = pgid as i32;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    });
}

/// Did a request fail because the agent's process is gone, not because the agent answered with an error?
fn agent_gone(e: &anyhow::Error) -> bool {
    let e = e.to_string();
    e.contains("exited") || e.contains("gone")
}

/// The folder in the state folder whose `dk` is the binary `dk serve` runs from.
pub fn bin_dir() -> PathBuf {
    paths::state_dir().join("bin")
}

/// Point `bin/dk` at this binary (docs/specs/messages.md, "Finding `dk`").
pub fn link_dk() -> Result<()> {
    let dir = bin_dir();
    std::fs::create_dir_all(&dir)?;
    let new = dir.join(format!("dk.{}", std::process::id()));
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(std::env::current_exe()?, &new)?;
    std::fs::rename(&new, dir.join("dk"))?;
    Ok(())
}

/// A session became `ended`, `error` or `handed_over`: the messages waiting for its ID are not delivered. Each goes to
/// its log and, unless its space is being deleted, becomes an event. Its follower is told. Its wake-ups are dropped.
fn undelivered(host: &Host, space: &Space, record: &SessionRecord, deleting: bool) {
    crate::wakes::drop_session(space, &record.id);
    let queue = messages::session_queue(space, &record.id);
    for m in messages::waiting(&queue) {
        // What was said in a group is still there. One that failed is woken for it again, one that was ended is not.
        if let Some(g) = &m.group {
            messages::remove(&queue, &HashSet::from([m.id.clone()]));
            if record.state != "error" {
                crate::groups::let_go(space, g);
            }
            continue;
        }
        log_entry(
            &space.log_path(&record.id),
            "out",
            &[
                ("note", &json!("undelivered")),
                ("text", &json!(m.text)),
                ("message_id", &json!(m.id)),
            ],
        );
        messages::remove(&queue, &HashSet::from([m.id]));
        host.tell(
            m.follow,
            m.whom.clone(),
            space,
            &record.id,
            Outcome::Undelivered(record.state.clone()),
        );
        if !deleting {
            paths::log(&format!(
                "session {} is {}: a message from {} was not delivered",
                record.id, record.state, m.from
            ));
            events::emit_for(
                m.whom,
                "message.undelivered",
                Some(space),
                Some(record),
                json!({"from": m.from, "to": m.to, "text": m.text}),
            );
        }
    }
}

fn cap(caps: &Value, path: &[&str]) -> bool {
    let mut v = caps;
    for p in path {
        v = &v[*p];
    }
    !v.is_null() && v != &Value::Bool(false)
}

fn with_note(space: &Space, caps: &Value, params: Value) -> Value {
    let takes = cap(caps, &["sessionCapabilities", "systemPrompt"]);
    crate::awareness::with_note(space, takes, params)
}

pub fn handle_of(id: &str) -> String {
    let all = config::load_user()
        .map(|c| session_ids(&c))
        .unwrap_or_default();
    crate::names::handle(id, &all)
}

/// The IDs of every session this `dk serve` holds, whatever its space has become.
fn held_ids() -> &'static StdMutex<std::collections::HashSet<String>> {
    static HELD: std::sync::OnceLock<StdMutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    HELD.get_or_init(Default::default)
}

/// Every session ID handles are counted among: those of every available space, and those `dk serve` holds.
pub fn session_ids(cfg: &config::UserConfig) -> Vec<String> {
    let mut ids = space::all_session_ids(cfg);
    ids.extend(held_ids().lock().unwrap().iter().cloned());
    ids.sort();
    ids.dedup();
    ids
}

/// The launcher for a harness in a space: the bot's, the project's, the user's, then the built-in one.
pub fn resolve_launcher(space: &Space, harness: &str) -> Result<Launcher> {
    // An unreadable project's launchers are ignored; its reason is the error when nothing else has one.
    let mut unreadable = None;
    match space.kind {
        Kind::Bot => {
            if let Ok(b) = config::load_bot(&space.dir) {
                if let Some(l) = b.launchers.get(harness) {
                    return Ok(l.clone().into());
                }
            }
        }
        Kind::Workspace | Kind::Project => {
            if let Some(p) = &space.project {
                match config::load_project(p) {
                    Ok(pc) => {
                        if let Some(l) = pc.launchers.get(harness) {
                            return Ok(l.clone().into());
                        }
                    }
                    Err(e) => unreadable = Some(e),
                }
            }
        }
    }
    match (user_launcher(harness)?, unreadable) {
        (Some(l), _) => Ok(l),
        (None, Some(e)) => Err(e),
        (None, None) => Err(no_launcher(harness)),
    }
}

/// The launcher the user configuration, else docket itself, has for a harness.
pub fn user_launcher(harness: &str) -> Result<Option<Launcher>> {
    Ok(match config::load_user()?.launchers.get(harness) {
        Some(l) => Some(l.clone().into()),
        None => config::builtin_launcher(harness),
    })
}

pub fn no_launcher(harness: &str) -> anyhow::Error {
    anyhow!(
        "no launcher for harness {harness}; set one under [launchers] in bot.toml, docket.toml or {}",
        paths::user_config().display()
    )
}

/// The harness of a new session: asked, else the bot's or the project's, else the user's, else the default one.
pub fn resolve_harness(space: &Space, asked: Option<&str>) -> Result<String> {
    if let Some(h) = asked {
        return Ok(h.to_string());
    }
    let own = match space.kind {
        Kind::Bot => config::load_bot(&space.dir)?.harness,
        Kind::Workspace | Kind::Project => match &space.project {
            // An unreadable project's harness is ignored.
            Some(p) => config::load_project(p).ok().and_then(|pc| pc.harness),
            None => None,
        },
    };
    if let Some(h) = own {
        return Ok(h);
    }
    Ok(config::load_user()?
        .harness
        .unwrap_or_else(|| config::DEFAULT_HARNESS.into()))
}

/// Take a space's lock to start a session. A workspace's lock file is never made again, and its record is read
/// again after the lock is taken: a missing record or another `id` means it was deleted meanwhile.
pub async fn lock_space(space: &Space) -> Result<crate::space::Lock> {
    if space.kind == Kind::Project {
        return lock_project(space).await;
    }
    if space.kind != Kind::Workspace {
        return lock(&space.lock_path(), "the space").await;
    }
    let gone = || {
        anyhow!(
            "no workspace {} in {}",
            space.name,
            space.project.as_deref().unwrap_or(Path::new("?")).display()
        )
    };
    let id = space.workspace_toml().map_err(|_| gone())?.id;
    let l = match crate::space::lock_with(&space.lock_path(), false, crate::space::Wait::Ten).await
    {
        Ok(l) => l,
        Err(crate::space::LockError::Missing) => return Err(gone()),
        Err(crate::space::LockError::Held) => {
            bail!("another command is changing the space; try again")
        }
        Err(crate::space::LockError::Other(e)) => return Err(e),
    };
    match space.workspace_toml() {
        Ok(w) if w.id == id => Ok(l),
        _ => Err(gone()),
    }
}

/// Take a project's lock, making `.docket/` when it is missing but never the project folder itself
/// (docs/specs/project-sessions.md, "Starting and running").
async fn lock_project(space: &Space) -> Result<crate::space::Lock> {
    let gone = || {
        anyhow!(
            "project {} is unavailable: {} does not exist",
            space.name,
            space.dir.display()
        )
    };
    if !space.dir.is_dir() {
        return Err(gone());
    }
    match std::fs::create_dir(space.docket_dir()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(gone()),
        Err(e) => return Err(e.into()),
    }
    // The lock file is made without its folders, so a folder removed meanwhile is not made again.
    if let Err(e) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(space.lock_path())
    {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Err(gone());
        }
        return Err(e.into());
    }
    let first = crate::space::lock_with(&space.lock_path(), false, crate::space::Wait::Never).await;
    let res = match first {
        Err(crate::space::LockError::Held) => {
            // For tests only: say that this start passed its first check and waits for the lock.
            if let Some(f) = std::env::var_os("DOCKET_TEST_LOCK_WAITING") {
                let _ = std::fs::write(f, "");
            }
            crate::space::lock_with(&space.lock_path(), false, crate::space::Wait::Ten).await
        }
        other => other,
    };
    match res {
        Ok(l) => Ok(l),
        Err(crate::space::LockError::Missing) => Err(gone()),
        Err(crate::space::LockError::Held) => {
            bail!("another command is changing the project; try again")
        }
        Err(crate::space::LockError::Other(e)) => Err(e),
    }
}

/// The workspace states in which sessions and terminals start (docs/specs/projects.md, "States").
pub fn starts_in(state: &str) -> bool {
    matches!(state, "active" | "setup_failed")
}

/// Refuse to start a session (a new one, a resume or a fork) in a workspace whose state does not allow it.
/// In a project, refuse unless the project is available (docs/specs/project-sessions.md).
pub fn check_sessions_start(space: &Space) -> Result<()> {
    match space.kind {
        Kind::Workspace => {
            let st = space.state();
            if !starts_in(&st) {
                bail!("workspace {} is {st}", space.name);
            }
        }
        Kind::Project => space::check_project_available(&config::load_user()?, &space.dir)?,
        Kind::Bot => {}
    }
    Ok(())
}

/// In a project folder that is the root of a git working tree, keep `.docket/` out of `git status`.
async fn exclude_docket(space: &Space) {
    if space.kind != Kind::Project || !space.dir.join(".git").exists() {
        return;
    }
    let res = async {
        let exclude = crate::project::info_exclude(&space.dir).await?;
        crate::project::add_line(&exclude, "/.docket/")?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = res {
        paths::log(&format!(
            "warning: could not exclude /.docket/ in {}: {e:#}",
            space.dir.display()
        ));
    }
}

/// The per-session launcher variables.
pub fn session_env(space: &Space, r: &SessionRecord) -> Vec<(String, String)> {
    let mut env = space.env();
    env.push(("DOCKET_HARNESS".into(), r.harness.clone()));
    env.push(("DOCKET_SESSION".into(), r.id.clone()));
    env.push(("DOCKET_STARTED_BY".into(), r.started_by.clone()));
    if space.kind == Kind::Bot {
        env.push(("DOCKET_BOT_ID".into(), space.name.clone()));
    }
    env
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    pub fn new() -> Self {
        let (notices, notices_rx) = mpsc::unbounded_channel();
        Host {
            sessions: StdMutex::new(HashMap::new()),
            next_rid: AtomicU64::new(1),
            next_gen: AtomicU64::new(1),
            models: StdMutex::new(HashMap::new()),
            mains: StdMutex::new(HashMap::new()),
            next_turn: AtomicU64::new(1),
            notices,
            notices_rx: StdMutex::new(Some(notices_rx)),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// Tell the follower of a message, if it has one, what became of it.
    fn tell(
        &self,
        follower: Option<String>,
        whom: Option<String>,
        space: &Space,
        id: &str,
        outcome: Outcome,
    ) {
        if let Some(to) = follower {
            let text = messages::notice(space, id, &outcome);
            let _ = self.notices.send(Notice { to, whom, text });
        }
    }

    /// Deliver notices for as long as `dk serve` runs: those to one follower in order, those to different followers
    /// side by side, since waking a follower can take long.
    pub async fn send_notices(self: Arc<Self>) {
        let Some(mut rx) = self.notices_rx.lock().unwrap().take() else {
            return;
        };
        let mut followers: HashMap<String, mpsc::UnboundedSender<Notice>> = HashMap::new();
        while let Some(notice) = rx.recv().await {
            let to = notice.to.clone();
            let tx = followers.entry(to.clone()).or_insert_with(|| {
                let (tx, mut rx) = mpsc::unbounded_channel::<Notice>();
                let host = self.clone();
                tokio::spawn(async move {
                    while let Some(Notice { whom, text, .. }) = rx.recv().await {
                        if let Err(e) = host.send_notice(&to, whom, &text).await {
                            paths::log(&format!("a notice to {to} was dropped: {e:#}\n  {text}"));
                        }
                    }
                });
                tx
            });
            let _ = tx.send(notice);
        }
    }

    async fn send_notice(
        self: &Arc<Self>,
        to: &str,
        whom: Option<String>,
        text: &str,
    ) -> Result<()> {
        let cfg = config::load_user()?;
        let draft = Draft::from_docket(text.to_string(), whom);
        let stopping = self.shutting_down.load(Ordering::SeqCst);
        if let Some(name) = to.strip_prefix("bot:") {
            let bot = space::find_bot_space(&cfg, name)?;
            if stopping {
                return messages::add(&bot, &messages::bot_queue(&bot), &draft.to(to, false));
            }
            if let Err(e) = self
                .message_bot(&bot, &Asker::new(bot.label(), draft.whom.clone()), &draft)
                .await?
            {
                paths::log(&format!("a notice waits for {to}: {e:#}"));
            }
            return Ok(());
        }
        let (space, record) = self.find_session(&cfg, to).await?;
        if messages::refuses(&record.state) {
            return Err(Self::state_error(to, &record.state));
        }
        if stopping {
            // The next dk serve wakes it.
            return messages::add(
                &space,
                &messages::session_queue(&space, to),
                &draft.to(to, false),
            );
        }
        self.message_session(&space, to, &draft).await
    }

    /// Remember the model a message from a session's agent reports, if it reports one.
    fn note_model(&self, id: &str, v: &Value) {
        if let Some(m) = model_of(v) {
            let old = self
                .models
                .lock()
                .unwrap()
                .insert(id.to_string(), m.clone());
            if old.as_ref() != Some(&m) {
                crate::events::changed();
            }
        }
    }

    /// The model of a session: what its agent last reported, else the last one in its log, else null.
    pub fn model(&self, space: &Space, id: &str) -> Value {
        if let Some(m) = self.models.lock().unwrap().get(id) {
            return m.clone();
        }
        let mut found = Value::Null;
        for e in read_log(&space.log_path(id)) {
            if e["message"]["method"] == "session/update" {
                if let Some(m) = model_of(&e["message"]["params"]["update"]) {
                    found = m;
                }
            }
        }
        self.models
            .lock()
            .unwrap()
            .entry(id.to_string())
            .or_insert(found)
            .clone()
    }

    /// Mark records left `starting` or `active` by an earlier `dk serve` as `interrupted`, with an event for each
    /// turn that was lost, and drop queued messages that had already started a turn. Returns every session and bot
    /// with messages waiting, for `deliver_waiting`.
    pub fn sweep(&self) -> Vec<(Space, Option<String>)> {
        let Ok(cfg) = config::load_user() else {
            return Vec::new();
        };
        let mut waiting = Vec::new();
        for s in space::all_spaces(&cfg) {
            let records = s.records();
            for r in &records {
                if r.state == "starting" || r.state == "active" {
                    let mut r = r.clone();
                    r.state = "interrupted".into();
                    let _ = s.write_record(&r);
                    let log = s.log_path(&r.id);
                    if let Some(prompt) = turn_open(&read_log(&log)) {
                        log_note(&log, TURN_LOST);
                        let whom = prompt["for"].as_str().map(str::to_string);
                        // A fork starts with a copy of its source's log, whose open turn is not its own.
                        if prompt["message"]["params"]["sessionId"] == r.acp_session_id.as_str() {
                            let follower = prompt["follow"].as_str().map(str::to_string);
                            let whom = whom.clone();
                            self.tell(follower, whom, &s, &r.id, Outcome::Lost);
                        }
                        events::emit_for(
                            whom,
                            "session.interrupted",
                            Some(&s),
                            Some(&r),
                            json!({"lost_turn": true}),
                        );
                    }
                }
            }
            let mut queues: Vec<(PathBuf, Option<String>)> = records
                .iter()
                .map(|r| (messages::session_queue(&s, &r.id), Some(r.id.clone())))
                .collect();
            if s.kind == Kind::Bot {
                queues.push((messages::bot_queue(&s), None));
            }
            queues.retain(|(q, _)| q.exists());
            if queues.is_empty() {
                continue;
            }
            let started: HashSet<String> = records
                .iter()
                .flat_map(|r| read_log(&s.log_path(&r.id)))
                .filter_map(|e| e["message_id"].as_str().map(str::to_string))
                .collect();
            for (q, id) in queues {
                messages::remove(&q, &started);
                if !messages::waiting(&q).is_empty() {
                    waiting.push((s.clone(), id));
                }
            }
        }
        waiting
    }

    /// When `dk serve` starts: try once to run each session and bot that has messages waiting. What fails waits, as
    /// after any failure.
    pub async fn deliver_waiting(self: Arc<Self>, list: Vec<(Space, Option<String>)>) {
        let mut tasks = tokio::task::JoinSet::new();
        for (space, id) in list {
            while tasks.len() >= 4 {
                tasks.join_next().await;
            }
            let host = self.clone();
            tasks.spawn(async move {
                let r = match &id {
                    None => host
                        .ensure_main(&space, &Asker::new(space.label(), None))
                        .await
                        .map(|_| ()),
                    Some(id) => host.deliver_to_session(&space, id).await,
                };
                if let Err(e) = r {
                    paths::log(&format!(
                        "messages wait for {}: {e:#}",
                        id.unwrap_or_else(|| space.label())
                    ));
                }
            });
        }
        while tasks.join_next().await.is_some() {}
    }

    async fn deliver_to_session(self: &Arc<Self>, space: &Space, id: &str) -> Result<()> {
        let sess = self.sess(space, id)?;
        let record = sess.record().await;
        if messages::refuses(&record.state) {
            // An earlier dk serve died before it could say so.
            undelivered(self, space, &record, false);
            return Ok(());
        }
        self.ensure_running(&sess).await?;
        self.kick(&sess).await;
        Ok(())
    }

    /// The runtime of a session, made on first use from its record.
    pub fn sess(&self, space: &Space, id: &str) -> Result<Arc<Sess>> {
        let mut map = self.sessions.lock().unwrap();
        if let Some(s) = map.get(id) {
            return Ok(s.clone());
        }
        let record = space.record(id)?;
        let (status, _) = watch::channel(Status {
            state: record.state.clone(),
            activity: "idle".into(),
            turns: 0,
        });
        let (bcast, _) = broadcast::channel(1024);
        let s = Arc::new(Sess {
            id: id.to_string(),
            space: space.clone(),
            inner: Mutex::new(Inner {
                record,
                proc: None,
                queue: VecDeque::new(),
                running: None,
                open: None,
                stopping: false,
                paused: false,
                exited: 0,
            }),
            life: Mutex::new(()),
            give_up: Notify::new(),
            status,
            bcast,
            last_pgid: AtomicU32::new(0),
            stderr_tail: Arc::default(),
        });
        map.insert(id.to_string(), s.clone());
        held_ids().lock().unwrap().insert(id.to_string());
        Ok(s)
    }

    /// The sessions `dk serve` holds that are not among `found` (the ones read from disk): until it restarts, it
    /// finds every session it holds, whatever became of its space (docs/specs/project-sessions.md, "When the
    /// project becomes unavailable").
    pub async fn held_missing(
        &self,
        found: &std::collections::HashSet<String>,
    ) -> Vec<(Space, SessionRecord)> {
        let list: Vec<Arc<Sess>> = self.sessions.lock().unwrap().values().cloned().collect();
        let mut out = Vec::new();
        for s in list {
            if !found.contains(&s.id) {
                out.push((s.space.clone(), s.record().await));
            }
        }
        out.sort_by(|a, b| a.1.created.cmp(&b.1.created).then(a.1.id.cmp(&b.1.id)));
        out
    }

    /// A session by ID or handle: in every available space, and among the sessions `dk serve` holds that the disk
    /// does not show.
    pub async fn find_session(
        &self,
        cfg: &config::UserConfig,
        id: &str,
    ) -> Result<(Space, SessionRecord)> {
        let found: std::collections::HashSet<String> =
            space::all_session_ids(cfg).into_iter().collect();
        let mut hits = space::session_hits(cfg, id);
        hits.extend(
            self.held_missing(&found)
                .await
                .into_iter()
                .filter(|(_, r)| r.id.starts_with(id)),
        );
        space::pick_session(hits, id)
    }

    /// The open request of a session as `{rid, method, params}`, or null, without making a runtime for it.
    pub async fn request_of(&self, id: &str) -> Value {
        let sess = self.sessions.lock().unwrap().get(id).cloned();
        match sess {
            Some(s) => match s.open_request().await {
                Some((rid, method, params)) => {
                    // Who has to answer is whom the turn is for, not the session.
                    json!({"rid": rid, "method": method, "params": params, "for": s.whom().await})
                }
                None => Value::Null,
            },
            None => Value::Null,
        }
    }

    /// The activity of a session without making a runtime for it.
    pub fn activity(&self, id: &str) -> String {
        self.sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|s| s.status.borrow().activity.clone())
            .unwrap_or_else(|| "idle".into())
    }

    /// Start a launcher process for a session and initialize it. With `tap`, the session log is written.
    async fn spawn(
        self: &Arc<Self>,
        sess: &Arc<Sess>,
        launcher: &Launcher,
        record: &SessionRecord,
        tap: bool,
    ) -> Result<(
        Arc<Conn>,
        Value,
        u32,
        u64,
        Arc<AtomicBool>,
        Arc<StdMutex<VecDeque<String>>>,
    )> {
        let (prog, args) = launcher
            .acp
            .split_first()
            .ok_or_else(|| anyhow!("empty launcher for {}", record.harness))?;
        let mut cmd = tokio::process::Command::new(prog);
        cmd.args(args)
            .current_dir(&sess.space.dir)
            .envs(session_env(&sess.space, record))
            .envs(crate::awareness::launcher_env(&sess.space))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(false);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting launcher {}", launcher.acp.join(" ")))?;
        let pgid = child.id().unwrap_or(0);
        sess.last_pgid.store(pgid, Ordering::SeqCst);
        let conn = Arc::new(Conn::new(child.stdin.take().unwrap()));
        let loading = Arc::new(AtomicBool::new(false));
        let stderr_tail = sess.stderr_tail.clone();
        stderr_tail.lock().unwrap().clear();
        if tap {
            let path = sess.space.log_path(&sess.id);
            let loading = loading.clone();
            let prompt_ids: Arc<StdMutex<HashSet<u64>>> = Arc::default();
            let req_ids: Arc<StdMutex<HashSet<String>>> = Arc::default();
            conn.set_tap(Box::new(move |dir, msg, meta| {
                let method = msg.get("method").and_then(|m| m.as_str());
                let id = msg.get("id");
                let log = match (dir, method) {
                    ("out", Some("session/prompt")) => {
                        if let Some(i) = id.and_then(|i| i.as_u64()) {
                            prompt_ids.lock().unwrap().insert(i);
                        }
                        true
                    }
                    ("out", None) => id
                        .map(|i| req_ids.lock().unwrap().remove(&i.to_string()))
                        .unwrap_or(false),
                    ("in", Some("session/update")) => !loading.load(Ordering::SeqCst),
                    ("in", Some("session/request_permission"))
                    | ("in", Some("elicitation/create")) => {
                        if let Some(i) = id {
                            req_ids.lock().unwrap().insert(i.to_string());
                        }
                        true
                    }
                    ("in", None) => id
                        .and_then(|i| i.as_u64())
                        .map(|i| prompt_ids.lock().unwrap().remove(&i))
                        .unwrap_or(false),
                    _ => false,
                };
                if log {
                    let mut fields = vec![("message", msg)];
                    if let Some(m) = meta.as_object() {
                        fields.extend(m.iter().map(|(k, v)| (k.as_str(), v)));
                    }
                    log_entry(&path, dir, &fields);
                }
            }));
        }
        let gen = self.next_gen.fetch_add(1, Ordering::SeqCst);
        // stderr: keep the last 20 lines.
        if let Some(err) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let mut t = tail.lock().unwrap();
                    t.push_back(l);
                    if t.len() > 20 {
                        t.pop_front();
                    }
                }
            });
        }
        // stdout: the agent's messages.
        let out = child.stdout.take().unwrap();
        {
            let host = self.clone();
            let sess = sess.clone();
            let conn = conn.clone();
            let loading = loading.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(inc) = conn.dispatch(&line) {
                        host.incoming(&sess, &conn, gen, &loading, inc).await;
                    }
                }
                conn.close_pending();
            });
        }
        // Exit watcher.
        {
            let host = self.clone();
            let sess = sess.clone();
            tokio::spawn(async move {
                let _ = child.wait().await;
                host.on_exit(&sess, gen).await;
            });
        }
        let init = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
                "elicitation": {"form": {}}
            },
            "clientInfo": {"name": "docket", "version": env!("CARGO_PKG_VERSION")}
        });
        let r = conn.request("initialize", init).await;
        let caps = match r {
            Ok(v) => v["agentCapabilities"].clone(),
            Err(e) => {
                kill_group(pgid);
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                let tail: Vec<String> = stderr_tail.lock().unwrap().iter().cloned().collect();
                bail!("{e}\n{}", tail.join("\n"));
            }
        };
        Ok((conn, caps, pgid, gen, loading, stderr_tail))
    }

    async fn incoming(
        &self,
        sess: &Arc<Sess>,
        conn: &Arc<Conn>,
        gen: u64,
        loading: &AtomicBool,
        inc: Incoming,
    ) {
        match inc {
            Incoming::Notification { method, params } => {
                if method == "session/update" {
                    // Also while loading: the last model reported is the current one.
                    self.note_model(&sess.id, &params["update"]);
                }
                if method == "session/update" && !loading.load(Ordering::SeqCst) {
                    let _ = sess.bcast.send(Push::Update(params["update"].clone()));
                }
            }
            Incoming::Request { id, method, params } => {
                if method == "session/request_permission" || method == "elicitation/create" {
                    let rid = self.next_rid.fetch_add(1, Ordering::SeqCst);
                    let (record, whom) = {
                        let mut i = sess.inner.lock().await;
                        if i.proc.as_ref().map(|p| p.gen) != Some(gen) {
                            return;
                        }
                        i.open = Some(OpenReq {
                            rid,
                            agent_id: id,
                            method: method.clone(),
                            params: params.clone(),
                        });
                        if let Some(r) = i.running.as_mut().filter(|r| !r.told_waiting) {
                            r.told_waiting = true;
                            self.tell(
                                r.follow.clone(),
                                r.whom.clone(),
                                &sess.space,
                                &sess.id,
                                Outcome::Waits,
                            );
                        }
                        sess.publish(&i);
                        (
                            i.record.clone(),
                            i.running.as_ref().and_then(|r| r.whom.clone()),
                        )
                    };
                    let _ = sess.bcast.send(Push::Request {
                        rid,
                        method: method.clone(),
                        params: params.clone(),
                    });
                    events::emit_for(
                        whom,
                        "session.waiting",
                        Some(&sess.space),
                        Some(&record),
                        json!({"method": method, "request": params}),
                    );
                } else {
                    let _ = conn
                        .respond_error(id, -32601, "not supported by docket")
                        .await;
                }
            }
        }
    }

    async fn on_exit(&self, sess: &Arc<Sess>, gen: u64) {
        let mut i = sess.inner.lock().await;
        i.exited = i.exited.max(gen);
        if i.proc.as_ref().map(|p| p.gen) != Some(gen) {
            return;
        }
        i.proc = None;
        i.paused = true;
        if i.stopping {
            return;
        }
        if i.record.state == "active" || i.record.state == "starting" {
            i.record.state = "interrupted".into();
            let _ = sess.space.write_record(&i.record);
            let mut whom = i.record.whom.clone();
            if let Some(mut r) = i.running.take() {
                whom = r.whom.clone();
                log_note(&sess.space.log_path(&sess.id), TURN_LOST);
                self.tell(
                    r.follow.take(),
                    r.whom.take(),
                    &sess.space,
                    &sess.id,
                    Outcome::Lost,
                );
                if let Some(d) = r.done.take() {
                    let _ = d.send(PromptEnd::Stop("cancelled".into()));
                }
            }
            let h = handle_of(&sess.id);
            for mut p in i.queue.drain(..) {
                if let Some(d) = p.done.take() {
                    let _ = d.send(PromptEnd::Error(format!(
                        "session {h} was interrupted; send again"
                    )));
                }
            }
            i.open = None;
            sess.publish(&i);
            let record = i.record.clone();
            drop(i);
            let _ = sess.bcast.send(Push::State("interrupted".into()));
            events::emit_for(
                whom,
                "session.interrupted",
                Some(&sess.space),
                Some(&record),
                json!({}),
            );
        }
    }

    /// Write a new session record (state `starting`), holding the space's lock while checking its state.
    async fn new_record(
        &self,
        space: &Space,
        harness: &str,
        launcher: Launcher,
        who: &Asker,
        forked_from: Option<String>,
        group: Option<&str>,
    ) -> Result<SessionRecord> {
        if space.kind == Kind::Project {
            // Checked before the lock too, so a start in an unavailable project makes nothing.
            check_sessions_start(space)?;
        }
        let _l = lock_space(space).await?;
        check_sessions_start(space)?;
        exclude_docket(space).await;
        let r = SessionRecord {
            id: crate::names::new_id(),
            harness: harness.to_string(),
            launcher,
            acp_session_id: String::new(),
            started_by: who.by.clone(),
            whom: who.whom.clone(),
            forked_from,
            group: group.map(str::to_string),
            created: paths::now_rfc3339(),
            ended: None,
            state: "starting".into(),
        };
        space.write_record(&r)?;
        Ok(r)
    }

    async fn fail_start(&self, sess: &Arc<Sess>, why: String) -> anyhow::Error {
        let pgid = sess.last_pgid.load(Ordering::SeqCst);
        if pgid != 0 && sess.inner.lock().await.proc.as_ref().map(|p| p.pgid) != Some(pgid) {
            kill_group(pgid);
        }
        let mut i = sess.inner.lock().await;
        i.record.state = "error".into();
        i.record.ended = Some(paths::now_rfc3339());
        let _ = sess.space.write_record(&i.record);
        undelivered(self, &sess.space, &i.record, false);
        sess.publish(&i);
        let record = i.record.clone();
        drop(i);
        events::emit(
            "session.error",
            Some(&sess.space),
            Some(&record),
            json!({"reason": why}),
        );
        anyhow!("{why}")
    }

    /// Start a new session in a space; returns its docket ID.
    pub async fn start_new(
        self: &Arc<Self>,
        space: &Space,
        harness: Option<&str>,
        who: &Asker,
    ) -> Result<String> {
        self.start(space, harness, who, None).await
    }

    /// A bot's session for a group chat (docs/specs/groups.md).
    pub async fn start_in_group(
        self: &Arc<Self>,
        bot: &Space,
        who: &Asker,
        group: &str,
    ) -> Result<String> {
        self.start(bot, None, who, Some(group)).await
    }

    async fn start(
        self: &Arc<Self>,
        space: &Space,
        harness: Option<&str>,
        who: &Asker,
        group: Option<&str>,
    ) -> Result<String> {
        let harness = resolve_harness(space, harness)?;
        let launcher = resolve_launcher(space, &harness)?;
        let r = self
            .new_record(space, &harness, launcher.clone(), who, None, group)
            .await?;
        let sess = self.sess(space, &r.id)?;
        let start = async {
            let (conn, caps, pgid, gen, loading, tail) =
                self.spawn(&sess, &launcher, &r, true).await?;
            let params = json!({"cwd": space.dir, "mcpServers": []});
            let created = conn
                .request("session/new", with_note(space, &caps, params))
                .await;
            match created {
                Ok(v) => {
                    self.note_model(&r.id, &v);
                    Ok((
                        conn,
                        caps,
                        pgid,
                        gen,
                        loading,
                        v["sessionId"].as_str().unwrap_or("").to_string(),
                    ))
                }
                Err(e) => {
                    kill_group(pgid);
                    let t: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
                    Err(anyhow!("{e}\n{}", t.join("\n")))
                }
            }
        };
        let res = tokio::time::timeout(paths::timeout(120), start).await;
        let (conn, caps, pgid, gen, _loading, acp_id) = match res {
            Ok(Ok(x)) => x,
            Ok(Err(e)) => {
                return Err(self
                    .fail_start(&sess, format!("the launcher failed: {e:#}"))
                    .await)
            }
            Err(_) => {
                return Err(self
                    .fail_start(
                        &sess,
                        format!(
                            "the launcher did not create a session within 120 seconds\n{}",
                            sess.tail()
                        ),
                    )
                    .await)
            }
        };
        {
            let mut i = sess.inner.lock().await;
            if i.record.state != "starting" {
                kill_group(pgid);
                return Err(Self::state_error(&r.id, &i.record.state.clone()));
            }
            i.record.acp_session_id = acp_id;
            i.record.state = "active".into();
            sess.space.write_record(&i.record)?;
            i.proc = Some(Proc {
                conn,
                caps,
                pgid,
                gen,
            });
            sess.publish(&i);
        }
        let record = sess.record().await;
        events::emit("session.started", Some(space), Some(&record), json!({}));
        Ok(r.id)
    }

    /// Make sure a session runs, resuming it when it is `interrupted`; one that is `starting` is waited for. A session
    /// in any other state fails.
    async fn ensure_running(self: &Arc<Self>, sess: &Arc<Sess>) -> Result<()> {
        let mut status = sess.subscribe_status();
        let _ = tokio::time::timeout(
            paths::timeout(120),
            status.wait_for(|s| s.state != "starting"),
        )
        .await;
        let _life = sess.life.lock().await;
        let (state, running) = {
            let i = sess.inner.lock().await;
            (i.record.state.clone(), i.proc.is_some())
        };
        match state.as_str() {
            "active" if running => Ok(()),
            "active" | "interrupted" => self.resume(sess).await,
            s => Err(Self::state_error(&sess.id, s)),
        }
    }

    /// Resume an `interrupted` session in a new launcher process. The caller holds `life`.
    async fn resume(self: &Arc<Self>, sess: &Arc<Sess>) -> Result<()> {
        let gave_up = sess.give_up.notified();
        check_sessions_start(&sess.space)?;
        let record = sess.record().await;
        let attempt = async {
            let (conn, caps, pgid, gen, loading, tail) =
                self.spawn(sess, &record.launcher, &record, true).await?;
            let params = json!({"sessionId": record.acp_session_id, "cwd": sess.space.dir, "mcpServers": []});
            let params = with_note(&sess.space, &caps, params);
            let r = if cap(&caps, &["sessionCapabilities", "resume"]) {
                conn.request("session/resume", params).await
            } else if cap(&caps, &["loadSession"]) {
                loading.store(true, Ordering::SeqCst);
                let r = conn.request("session/load", params).await;
                loading.store(false, Ordering::SeqCst);
                r
            } else {
                Err(anyhow!("the agent can neither resume nor load sessions"))
            };
            match r {
                Ok(v) => {
                    self.note_model(&record.id, &v);
                    Ok((conn, caps, pgid, gen, loading))
                }
                Err(e) => {
                    kill_group(pgid);
                    let t: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
                    Err(anyhow!("{e}\n{}", t.join("\n")))
                }
            }
        };
        let attempt = tokio::time::timeout(paths::timeout(120), attempt);
        let attempt = tokio::select! {
            r = attempt => r,
            _ = gave_up => {
                kill_group(sess.last_pgid.load(Ordering::SeqCst));
                bail!("session {} is being stopped", handle_of(&sess.id));
            }
        };
        match attempt {
            Ok(Ok((conn, caps, pgid, gen, _loading))) => {
                let mut i = sess.inner.lock().await;
                i.record.state = "active".into();
                i.paused = false;
                sess.space.write_record(&i.record)?;
                i.proc = Some(Proc {
                    conn,
                    caps,
                    pgid,
                    gen,
                });
                sess.publish(&i);
                let died = i.exited == gen;
                drop(i);
                if died {
                    self.on_exit(sess, gen).await;
                    bail!(
                        "the agent of session {} exited as it was resumed\n{}",
                        handle_of(&sess.id),
                        sess.tail()
                    );
                }
                let _ = sess.bcast.send(Push::State("active".into()));
                Ok(())
            }
            Ok(Err(e)) => Err(self.fail_start(sess, format!("cannot resume: {e:#}")).await),
            Err(_) => Err(self
                .fail_start(
                    sess,
                    format!(
                        "cannot resume: no answer within 120 seconds\n{}",
                        sess.tail()
                    ),
                )
                .await),
        }
    }

    fn state_error(id: &str, state: &str) -> anyhow::Error {
        let h = handle_of(id);
        match state {
            "handed_over" => {
                anyhow!("session {h} was handed to its TUI; open it with dk session open")
            }
            s => anyhow!("session {h} is {s}; start a new one or fork it"),
        }
    }

    /// Queue a prompt; resumes an interrupted session first.
    pub async fn send(
        self: &Arc<Self>,
        sess: &Arc<Sess>,
        mut blocks: Value,
        origin: Option<u64>,
        who: Asker,
        done: Option<oneshot::Sender<PromptEnd>>,
    ) -> Result<()> {
        self.ensure_running(sess).await?;
        {
            let mut i = sess.inner.lock().await;
            if i.record.state != "active" {
                return Err(Self::state_error(&sess.id, &i.record.state.clone()));
            }
            let header =
                messages::tells_people_apart(&sess.space, i.record.whom.as_deref(), &who.by)
                    && say_who(&mut blocks, &who.by);
            i.queue.push_back(Prompt {
                seq: messages::next_seq(),
                blocks,
                header,
                origin,
                who,
                done,
            });
            i.paused = false;
            sess.publish(&i);
        }
        self.kick(sess).await;
        Ok(())
    }

    /// Send a message to a session by its ID; once this returns, the message is accepted.
    pub async fn message_session(
        self: &Arc<Self>,
        space: &Space,
        id: &str,
        draft: &Draft,
    ) -> Result<()> {
        let sess = self.sess(space, id)?;
        // A thread of a bot that takes no messages: the bot may.
        let hint = |e: anyhow::Error, state: &str| {
            if space.kind == Kind::Bot
                && messages::refuses(state)
                && space.main_session().as_deref() != Some(id)
            {
                anyhow!("{e:#}; its bot is {}", space.label())
            } else {
                e
            }
        };
        if let Err(e) = self.ensure_running(&sess).await {
            let state = sess.record().await.state;
            return Err(hint(e, &state));
        }
        {
            let mut i = sess.inner.lock().await;
            let state = i.record.state.clone();
            if state != "active" {
                return Err(hint(Self::state_error(id, &state), &state));
            }
            let named = match &draft.sender {
                Sender::Person(p) => {
                    messages::tells_people_apart(space, i.record.whom.as_deref(), p)
                }
                _ => false,
            };
            messages::add(
                space,
                &messages::session_queue(space, id),
                &draft.to(id, named),
            )?;
            i.paused = false;
            sess.publish(&i);
        }
        self.kick(&sess).await;
        Ok(())
    }

    /// Send a message to `bot:<name>`: it is accepted once it is in the bot's queue, and only then is the main session
    /// resumed or started. Returns the main session's ID, or why the bot cannot run now.
    pub async fn message_bot(
        self: &Arc<Self>,
        bot: &Space,
        who: &Asker,
        draft: &Draft,
    ) -> Result<Result<String>> {
        let _main = self.main_lock(bot).await;
        messages::add(
            bot,
            &messages::bot_queue(bot),
            &draft.to(&bot.label(), true),
        )?;
        Ok(self.ensure_main_locked(bot, who).await)
    }

    /// Accept a wake-up's message for a session, whatever keeps the session from running now; `run_accepted` then
    /// delivers it.
    pub async fn accept_for_session(&self, space: &Space, id: &str, m: &Message) -> Result<()> {
        let sess = self.sess(space, id)?;
        // Held, so that a session that ends now has the message among those it does not get.
        let i = sess.inner.lock().await;
        if messages::refuses(&i.record.state) {
            return Err(Self::state_error(id, &i.record.state));
        }
        messages::add(space, &messages::session_queue(space, id), m)?;
        sess.publish(&i);
        Ok(())
    }

    /// Accept a group's wake for a session, unless one waits there already.
    pub async fn accept_wake(&self, space: &Space, id: &str, m: &Message) -> Result<()> {
        let sess = self.sess(space, id)?;
        let i = sess.inner.lock().await;
        if messages::refuses(&i.record.state) {
            return Err(Self::state_error(id, &i.record.state));
        }
        let queue = messages::session_queue(space, id);
        if !messages::waiting(&queue).iter().any(|w| w.group == m.group) {
            messages::add(space, &queue, m)?;
            sess.publish(&i);
        }
        Ok(())
    }

    /// The same for `bot:<name>`; `ensure_main` then delivers it.
    pub async fn accept_for_bot(&self, bot: &Space, m: &Message) -> Result<()> {
        let _main = self.main_lock(bot).await;
        messages::add(bot, &messages::bot_queue(bot), m)
    }

    /// Resume a session if needed and deliver what it has accepted.
    pub async fn run_accepted(self: &Arc<Self>, space: &Space, id: &str) -> Result<()> {
        let sess = self.sess(space, id)?;
        self.ensure_running(&sess).await?;
        {
            let mut i = sess.inner.lock().await;
            i.paused = false;
            sess.publish(&i);
        }
        self.kick(&sess).await;
        Ok(())
    }

    /// Start the next turn when none runs.
    fn kick<'a>(
        self: &'a Arc<Self>,
        sess: &'a Arc<Sess>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let (conn, gen, request, turn, blocks, origin, meta, whom, record) = {
                let mut i = sess.inner.lock().await;
                if i.running.is_some() || i.stopping {
                    return;
                }
                let Some(proc) = &i.proc else { return };
                let (conn, gen) = (proc.conn.clone(), proc.gen);
                // The oldest of the clients' prompts and the messages; messages wait while paused.
                let mut message = if i.paused { None } else { sess.next_message() };
                let prompt_first = match (i.queue.front(), &message) {
                    (Some(p), Some((_, m))) => p.seq < m.seq,
                    (p, _) => p.is_some(),
                };
                // A group's wake gets its text now, or is dropped when nothing is left to wake for.
                let mut shown = None;
                while let Some((queue, m)) =
                    message.take_if(|(_, m)| !prompt_first && m.group.is_some())
                {
                    if let Some((m, n)) = crate::groups::compose(&sess.space, &sess.id, &m) {
                        shown = m.group.clone().map(|g| (g, n));
                        message = Some((queue, m));
                        break;
                    }
                    messages::remove(&queue, &HashSet::from([m.id]));
                    message = sess.next_message();
                }
                let (blocks, origin, done, meta, message) = if prompt_first {
                    let p = i.queue.pop_front().expect("a prompt is first");
                    let meta = json!({"from": p.who.by, "for": p.who.whom, "header": p.header});
                    (p.blocks, p.origin, p.done, meta, None)
                } else {
                    let Some((queue, m)) = message else {
                        sess.publish(&i);
                        return;
                    };
                    let blocks = json!([{"type": "text", "text": m.text}]);
                    let mut meta = m.meta();
                    if let Some((_, n)) = &shown {
                        meta["group_seen"] = json!(n);
                    }
                    (blocks, None, None, meta, Some((queue, m)))
                };
                let whom = meta["for"].as_str().map(str::to_string);
                // Logged here, and the message removed from its queue, before the lock is given up: whoever looks sees
                // it waiting or started, never both or neither.
                let request = conn.prepare(
                    "session/prompt",
                    json!({"sessionId": i.record.acp_session_id, "prompt": blocks}),
                    &meta,
                );
                let follow = message.and_then(|(queue, m)| {
                    messages::remove(&queue, &HashSet::from([m.id]));
                    m.follow
                });
                if let Some((group, n)) = shown {
                    crate::groups::shown(&sess.space, &sess.id, &group, n);
                }
                let turn = self.next_turn.fetch_add(1, Ordering::SeqCst);
                i.running = Some(Running {
                    turn,
                    done,
                    whom: whom.clone(),
                    follow,
                    told_waiting: false,
                });
                sess.publish(&i);
                (
                    conn,
                    gen,
                    request,
                    turn,
                    blocks,
                    origin,
                    meta,
                    whom,
                    i.record.clone(),
                )
            };
            let _ = sess.bcast.send(Push::UserPrompt {
                origin,
                blocks,
                meta,
            });
            events::emit_for(
                whom.clone(),
                "session.working",
                Some(&sess.space),
                Some(&record),
                json!({}),
            );
            let host = self.clone();
            let sess = sess.clone();
            tokio::spawn(async move {
                let res = conn.send_prepared(request).await;
                let (running, record) = {
                    let mut i = sess.inner.lock().await;
                    // on_exit may have ended this turn already, and another one may run by now.
                    let mine = i.running.as_ref().is_some_and(|r| r.turn == turn);
                    let mut r = if mine { i.running.take() } else { None };
                    // A turn this dk serve ends as it stops stays open in the log: the next one finds it lost, and
                    // says so.
                    let stopped = matches!(&res, Err(e) if agent_gone(e))
                        && host.shutting_down.load(Ordering::SeqCst);
                    if let Some(r) = r.as_mut().filter(|_| !stopped) {
                        let outcome = match &res {
                            _ if i.stopping && !host.shutting_down.load(Ordering::SeqCst) => {
                                Outcome::Stopped
                            }
                            Ok(v) => Outcome::Ended(
                                v["stopReason"].as_str().unwrap_or("end_turn").to_string(),
                            ),
                            Err(e) if agent_gone(e) => Outcome::Lost,
                            Err(e) => Outcome::Failed(format!("{e:#}")),
                        };
                        host.tell(
                            r.follow.take(),
                            r.whom.take(),
                            &sess.space,
                            &sess.id,
                            outcome,
                        );
                    }
                    if mine {
                        if let Err(e) = &res {
                            i.paused = true;
                            if agent_gone(e) && !stopped {
                                log_note(&sess.space.log_path(&sess.id), TURN_LOST);
                            }
                        }
                        sess.status.send_modify(|s| s.turns += 1);
                    }
                    sess.publish(&i);
                    (r, i.record.clone())
                };
                if let Some(mut r) = running {
                    let end = match &res {
                        Ok(v) => PromptEnd::Stop(
                            v["stopReason"].as_str().unwrap_or("end_turn").to_string(),
                        ),
                        Err(e) if agent_gone(e) => PromptEnd::Stop("cancelled".into()),
                        Err(e) => PromptEnd::Error(format!("{e:#}")),
                    };
                    let data = match &end {
                        PromptEnd::Stop(s) => json!({"stopReason": s}),
                        PromptEnd::Error(e) => json!({"error": e}),
                    };
                    if record.state == "active" {
                        events::emit_for(
                            whom,
                            "session.done",
                            Some(&sess.space),
                            Some(&record),
                            data,
                        );
                    }
                    crate::prs::stirred(&sess.space);
                    if let Some(d) = r.done.take() {
                        let _ = d.send(end);
                    }
                }
                // Otherwise the next prompt could go to the agent that is gone, and be lost with it.
                if conn.is_closed() {
                    host.on_exit(&sess, gen).await;
                }
                host.kick(&sess).await;
            });
        })
    }

    /// Answer the open request. `by` names who answered; the first answer wins.
    pub async fn answer(
        &self,
        sess: &Arc<Sess>,
        by: &str,
        rid: Option<u64>,
        input: Answer,
    ) -> Result<()> {
        let mut i = sess.inner.lock().await;
        let Some(open) = i.open.clone() else {
            bail!("session {} has no open request", handle_of(&sess.id));
        };
        if let Some(r) = rid {
            if r != open.rid {
                bail!("that request was already answered");
            }
        }
        let Some(proc) = &i.proc else {
            bail!("session is not running")
        };
        let conn = proc.conn.clone();
        let (result, summary) = match input {
            Answer::Raw(v) => {
                let s = summarize(&open.method, &v);
                (v, s)
            }
            Answer::Text(t) => to_result(&open.method, &open.params, &t)?,
        };
        i.open = None;
        sess.publish(&i);
        drop(i);
        conn.respond(open.agent_id, result, &json!({"by": by}))
            .await?;
        let _ = sess.bcast.send(Push::Resolved {
            rid: open.rid,
            by: by.into(),
            answer: summary,
        });
        Ok(())
    }

    /// Cancel the running turn, and the queued prompts of one attached client.
    pub async fn cancel(&self, sess: &Arc<Sess>, origin: Option<u64>) {
        let mut i = sess.inner.lock().await;
        for p in i.queue.iter_mut() {
            if p.origin.is_some() && p.origin == origin {
                if let Some(d) = p.done.take() {
                    let _ = d.send(PromptEnd::Stop("cancelled".into()));
                }
            }
        }
        i.queue
            .retain(|p| !(p.origin.is_some() && p.origin == origin));
        let Some(proc) = &i.proc else { return };
        let conn = proc.conn.clone();
        let acp = i.record.acp_session_id.clone();
        let open = i.open.take();
        let running = i.running.is_some();
        sess.publish(&i);
        drop(i);
        if let Some(o) = open {
            let r = if o.method == "elicitation/create" {
                json!({"action": "cancel"})
            } else {
                json!({"outcome": {"outcome": "cancelled"}})
            };
            let _ = conn.respond(o.agent_id, r, &Value::Null).await;
            let _ = sess.bcast.send(Push::Resolved {
                rid: o.rid,
                by: "cancel".into(),
                answer: "cancelled".into(),
            });
        }
        if running {
            let _ = conn
                .notify("session/cancel", json!({"sessionId": acp}))
                .await;
        }
    }

    /// End the process of a session (close, then kill), without changing its state.
    async fn end_process(&self, sess: &Arc<Sess>) {
        let (proc, running) = {
            let mut i = sess.inner.lock().await;
            i.stopping = true;
            (i.proc.take(), i.running.is_some())
        };
        if let Some(p) = proc {
            let acp = sess.record().await.acp_session_id;
            if running {
                let _ = p
                    .conn
                    .notify("session/cancel", json!({"sessionId": acp}))
                    .await;
            }
            if cap(&p.caps, &["sessionCapabilities", "close"]) {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    p.conn.request("session/close", json!({"sessionId": acp})),
                )
                .await;
            }
            kill_group(p.pgid);
        }
    }

    /// `dk session stop`: cancel, close, end the launcher, mark `ended`.
    pub async fn stop(self: &Arc<Self>, space: &Space, id: &str) -> Result<()> {
        self.stop_for(space, id, false).await
    }

    /// `stop`, saying whether the space is being deleted: then its waiting messages go without an event.
    pub async fn stop_for(self: &Arc<Self>, space: &Space, id: &str, deleting: bool) -> Result<()> {
        let sess = self.sess(space, id)?;
        sess.give_up.notify_waiters();
        let _life = sess.life.lock().await;
        let state = sess.record().await.state;
        if state == "ended" {
            return Ok(());
        }
        self.end_process(&sess).await;
        let mut i = sess.inner.lock().await;
        if let Some(mut r) = i.running.take() {
            self.tell(
                r.follow.take(),
                r.whom.take(),
                &sess.space,
                id,
                Outcome::Stopped,
            );
            if let Some(d) = r.done.take() {
                let _ = d.send(PromptEnd::Stop("cancelled".into()));
            }
        }
        let h = handle_of(id);
        for mut p in i.queue.drain(..) {
            if let Some(d) = p.done.take() {
                let _ = d.send(PromptEnd::Error(format!("session {h} is ended")));
            }
        }
        i.open = None;
        i.record.state = "ended".into();
        i.record.ended = Some(paths::now_rfc3339());
        sess.space.write_record(&i.record)?;
        undelivered(self, &sess.space, &i.record, deleting);
        i.stopping = false;
        sess.publish(&i);
        let record = i.record.clone();
        drop(i);
        let _ = sess.bcast.send(Push::State("ended".into()));
        events::emit("session.ended", Some(space), Some(&record), json!({}));
        Ok(())
    }

    /// `dk session new --fork`: fork in the source's process, close it there, load it in a new one.
    pub async fn fork(
        self: &Arc<Self>,
        space: &Space,
        source: &str,
        who: &Asker,
    ) -> Result<String> {
        check_sessions_start(space)?;
        let src = self.sess(space, source)?;
        let src_rec = src.record().await;
        if src_rec.state == "handed_over" || src_rec.state == "starting" {
            bail!(
                "cannot fork session {}: it is {}",
                handle_of(source),
                src_rec.state
            );
        }
        let running = {
            let i = src.inner.lock().await;
            i.proc.as_ref().map(|p| (p.conn.clone(), p.caps.clone()))
        };
        let fork_params =
            json!({"sessionId": src_rec.acp_session_id, "cwd": space.dir, "mcpServers": []});
        let new_acp = match running {
            Some((conn, caps)) => {
                if !(cap(&caps, &["sessionCapabilities", "fork"]) && cap(&caps, &["loadSession"])) {
                    bail!("the agent does not support forking sessions (fork and loadSession)");
                }
                let v = conn.request("session/fork", fork_params).await?;
                let id = v["sessionId"].as_str().unwrap_or("").to_string();
                if cap(&caps, &["sessionCapabilities", "close"]) {
                    let _ = conn
                        .request("session/close", json!({"sessionId": id}))
                        .await;
                }
                id
            }
            None => {
                // Load the source in a temporary process only for the fork.
                let tmp = self.sess_detached(space, &src_rec);
                let (conn, caps, pgid, _gen, loading, _tail) =
                    self.spawn(&tmp, &src_rec.launcher, &src_rec, false).await?;
                let r: Result<String> = async {
                    if !(cap(&caps, &["sessionCapabilities", "fork"]) && cap(&caps, &["loadSession"])) {
                        bail!("the agent does not support forking sessions (fork and loadSession)");
                    }
                    loading.store(true, Ordering::SeqCst);
                    let params = json!({"sessionId": src_rec.acp_session_id, "cwd": space.dir, "mcpServers": []});
                    conn.request("session/load", with_note(space, &caps, params))
                    .await
                    .context("loading the source")?;
                    let v = conn.request("session/fork", fork_params).await?;
                    Ok(v["sessionId"].as_str().unwrap_or("").to_string())
                }
                .await;
                kill_group(pgid);
                r?
            }
        };
        let r = self
            .new_record(
                space,
                &src_rec.harness,
                src_rec.launcher.clone(),
                who,
                Some(src_rec.id.clone()),
                None,
            )
            .await?;
        let src_log = space.log_path(&src_rec.id);
        if src_log.exists() {
            std::fs::copy(&src_log, space.log_path(&r.id))?;
        }
        let sess = self.sess(space, &r.id)?;
        let load = async {
            let (conn, caps, pgid, gen, loading, tail) =
                self.spawn(&sess, &r.launcher, &r, true).await?;
            loading.store(true, Ordering::SeqCst);
            let params = json!({"sessionId": new_acp, "cwd": space.dir, "mcpServers": []});
            let res = conn
                .request("session/load", with_note(space, &caps, params))
                .await;
            loading.store(false, Ordering::SeqCst);
            match res {
                Ok(v) => {
                    self.note_model(&r.id, &v);
                    Ok((conn, caps, pgid, gen, loading))
                }
                Err(e) => {
                    kill_group(pgid);
                    let t: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
                    Err(anyhow!("{e}\n{}", t.join("\n")))
                }
            }
        };
        let (conn, caps, pgid, gen, _loading) =
            match tokio::time::timeout(paths::timeout(120), load).await {
                Ok(Ok(x)) => x,
                Ok(Err(e)) => {
                    return Err(self
                        .fail_start(&sess, format!("loading the fork failed: {e:#}"))
                        .await)
                }
                Err(_) => {
                    return Err(self
                        .fail_start(&sess, "loading the fork timed out".into())
                        .await)
                }
            };
        {
            let mut i = sess.inner.lock().await;
            if i.record.state != "starting" {
                kill_group(pgid);
                return Err(Self::state_error(&r.id, &i.record.state.clone()));
            }
            i.record.acp_session_id = new_acp;
            i.record.state = "active".into();
            sess.space.write_record(&i.record)?;
            i.proc = Some(Proc {
                conn,
                caps,
                pgid,
                gen,
            });
            sess.publish(&i);
        }
        let record = sess.record().await;
        events::emit(
            "session.started",
            Some(space),
            Some(&record),
            json!({"forked_from": src_rec.id}),
        );
        Ok(r.id)
    }

    /// A runtime not registered in the map, for a temporary process.
    fn sess_detached(&self, space: &Space, record: &SessionRecord) -> Arc<Sess> {
        let (status, _) = watch::channel(Status {
            state: record.state.clone(),
            activity: "idle".into(),
            turns: 0,
        });
        let (bcast, _) = broadcast::channel(16);
        Arc::new(Sess {
            id: record.id.clone(),
            space: space.clone(),
            inner: Mutex::new(Inner {
                record: record.clone(),
                proc: None,
                queue: VecDeque::new(),
                running: None,
                open: None,
                stopping: true,
                paused: false,
                exited: 0,
            }),
            life: Mutex::new(()),
            give_up: Notify::new(),
            status,
            bcast,
            last_pgid: AtomicU32::new(0),
            stderr_tail: Arc::default(),
        })
    }

    /// `dk session open`, steps 1 and 2: hand the session to its TUI for good.
    /// Returns what the CLI needs to run the TUI.
    pub async fn handover(self: &Arc<Self>, space: &Space, id: &str) -> Result<Value> {
        let sess = self.sess(space, id)?;
        let _life = sess.life.lock().await;
        let rec = sess.record().await;
        let Some(tui) = rec.launcher.tui.clone() else {
            bail!(
                "the launcher of session {} has no tui command",
                handle_of(id)
            );
        };
        if rec.state != "handed_over" {
            {
                let i = sess.inner.lock().await;
                if i.record.state != "active" && i.record.state != "interrupted" {
                    return Err(Self::state_error(id, &i.record.state.clone()));
                }
                if i.running.is_some() || sess.has_next(&i) {
                    bail!("session {} is working; wait or stop it", handle_of(id));
                }
            }
            let _l = lock_space(space).await?;
            self.end_process(&sess).await;
            let mut i = sess.inner.lock().await;
            i.record.state = "handed_over".into();
            sess.space.write_record(&i.record)?;
            log_note(&space.log_path(id), "handed to its TUI");
            undelivered(self, space, &i.record, false);
            i.open = None;
            i.stopping = false;
            sess.publish(&i);
            let record = i.record.clone();
            drop(i);
            let _ = sess.bcast.send(Push::State("handed_over".into()));
            events::emit("session.handed_over", Some(space), Some(&record), json!({}));
        }
        let rec = sess.record().await;
        let mut env = session_env(space, &rec);
        env.push(("DOCKET_ACP_SESSION_ID".into(), rec.acp_session_id.clone()));
        env.push((
            crate::instance::SOCKET_VAR.into(),
            paths::socket_path().display().to_string(),
        ));
        Ok(json!({
            "tui": tui,
            "dir": space.dir,
            "env": env.into_iter().collect::<HashMap<_, _>>(),
            "bin": bin_dir(),
        }))
    }

    /// `dk session wait`.
    pub async fn wait(&self, sess: &Arc<Sess>, timeout: Option<f64>) -> i32 {
        let mut rx = sess.subscribe_status();
        let start = rx.borrow().clone();
        let terminal = |s: &str| matches!(s, "interrupted" | "error" | "ended" | "handed_over");
        if terminal(&start.state) {
            return 4;
        }
        if start.activity == "waiting" {
            return 2;
        }
        if start.activity == "idle" {
            return 0;
        }
        let fut = async {
            loop {
                if rx.changed().await.is_err() {
                    return 4;
                }
                let s = rx.borrow().clone();
                if terminal(&s.state) {
                    return 4;
                }
                if s.activity == "waiting" {
                    return 2;
                }
                if s.turns > start.turns && s.activity == "idle" {
                    return 0;
                }
                if s.turns > start.turns && s.activity == "working" {
                    // The next queued turn started; the one we waited for ended.
                    return 0;
                }
            }
        };
        match timeout {
            Some(t) => tokio::time::timeout(std::time::Duration::from_secs_f64(t), fut)
                .await
                .unwrap_or(3),
            None => fut.await,
        }
    }

    /// A session export.
    pub async fn export(&self, space: &Space, id: &str) -> Result<Value> {
        let record = space.record(id)?;
        let conversation = read_log(&space.log_path(id));
        let mut v = json!({
            "space": space.record_json(),
            "session": record,
            "launcher": record.launcher,
            "conversation": conversation,
        });
        if space.kind == Kind::Workspace {
            let mut repos = serde_json::Map::new();
            if let Ok(w) = space.workspace_toml() {
                for (name, st) in w.repos {
                    let checkout = crate::space::checkout_path(&space.dir, &st.checkout);
                    let head = crate::git::git(&checkout, &["rev-parse", "HEAD"])
                        .await
                        .ok();
                    repos.insert(
                        name,
                        json!({"base": st.base, "base_commit": st.base_commit, "head": head}),
                    );
                }
            }
            v["repos"] = Value::Object(repos);
        }
        Ok(v)
    }

    pub async fn write_export(&self, space: &Space, id: &str) -> Result<()> {
        let v = self.export(space, id).await?;
        paths::write_atomic(&space.export_path(id), &serde_json::to_string_pretty(&v)?)?;
        Ok(())
    }

    /// The lock of a bot's main session.
    async fn main_lock(&self, bot: &Space) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self
            .mains
            .lock()
            .unwrap()
            .entry(bot.dir.clone())
            .or_default()
            .clone();
        lock.lock_owned().await
    }

    /// Resume or start a bot's main session; returns its ID. A main session in `ended` or `error` counts as none. The
    /// messages waiting for the bot are then delivered.
    pub async fn ensure_main(self: &Arc<Self>, bot: &Space, who: &Asker) -> Result<String> {
        let _main = self.main_lock(bot).await;
        self.ensure_main_locked(bot, who).await
    }

    async fn ensure_main_locked(self: &Arc<Self>, bot: &Space, who: &Asker) -> Result<String> {
        if let Some(id) = bot.main_session() {
            if let Ok(rec) = bot.record(&id) {
                match rec.state.as_str() {
                    "handed_over" => return Err(Self::state_error(&id, "handed_over")),
                    "active" | "starting" | "interrupted" => {
                        let sess = self.sess(bot, &id)?;
                        match self.ensure_running(&sess).await {
                            Ok(()) => {
                                let mut i = sess.inner.lock().await;
                                i.paused = false;
                                sess.publish(&i);
                                drop(i);
                                self.kick(&sess).await;
                                return Ok(id);
                            }
                            Err(e) => {
                                paths::log(&format!(
                                    "main session {id} of bot {}: {e:#}",
                                    bot.name
                                ));
                                // Handed over while we waited for it: not replaced.
                                let state = sess.record().await.state;
                                if state == "handed_over" {
                                    return Err(e);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.start_main(bot, who).await
    }

    /// Start a new main session, which delivers the messages waiting for the bot. The caller holds the main lock.
    async fn start_main(self: &Arc<Self>, bot: &Space, who: &Asker) -> Result<String> {
        let id = self.start_new(bot, None, who).await?;
        bot.set_main(&id)?;
        self.kick(&self.sess(bot, &id)?).await;
        Ok(id)
    }

    /// `dk bot start`: its prompt is a message to the bot, sent once the main session runs.
    pub async fn bot_start(
        self: &Arc<Self>,
        bot: &Space,
        who: &Asker,
        prompt: Option<Draft>,
    ) -> Result<String> {
        let _main = self.main_lock(bot).await;
        let id = self.ensure_main_locked(bot, who).await?;
        if let Some(d) = prompt {
            let sess = self.sess(bot, &id)?;
            messages::add(bot, &messages::bot_queue(bot), &d.to(&bot.label(), true))?;
            sess.publish(&*sess.inner.lock().await);
            self.kick(&sess).await;
        }
        Ok(id)
    }

    /// `dk bot clear`.
    pub async fn bot_clear(self: &Arc<Self>, bot: &Space, who: &Asker) -> Result<String> {
        let _main = self.main_lock(bot).await;
        if let Some(id) = bot.main_session() {
            if bot.record(&id).is_ok() {
                self.stop(bot, &id).await?;
            }
        }
        self.start_main(bot, who).await
    }

    /// Kill every launcher process, for shutting down. Records stay as they are.
    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let all: Vec<Arc<Sess>> = self.sessions.lock().unwrap().values().cloned().collect();
        for s in all {
            let mut i = s.inner.lock().await;
            i.stopping = true;
            if let Some(p) = i.proc.take() {
                kill_group(p.pgid);
            }
        }
    }
}

/// An answer to an open request: from an ACP client as is, or text from `dk session answer`.
pub enum Answer {
    Raw(Value),
    Text(String),
}

fn summarize(method: &str, v: &Value) -> String {
    if method == "elicitation/create" {
        match v["action"].as_str() {
            Some("accept") => v["content"].to_string(),
            Some(a) => a.to_string(),
            None => v.to_string(),
        }
    } else {
        v["outcome"]["optionId"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v["outcome"]["outcome"].as_str().unwrap_or("?").to_string())
    }
}

/// Turn `dk session answer`'s text into the result the agent expects.
fn to_result(method: &str, params: &Value, text: &str) -> Result<(Value, String)> {
    if method == "session/request_permission" {
        let options = params["options"].as_array().cloned().unwrap_or_default();
        let chosen = options
            .iter()
            .find(|o| o["optionId"].as_str() == Some(text))
            .or_else(|| {
                text.parse::<usize>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .and_then(|n| options.get(n - 1))
            })
            .ok_or_else(|| {
                let ids: Vec<&str> = options
                    .iter()
                    .filter_map(|o| o["optionId"].as_str())
                    .collect();
                anyhow!(
                    "no option {text}; choose 1 to {} or one of {}",
                    options.len(),
                    ids.join(", ")
                )
            })?;
        let id = chosen["optionId"].as_str().unwrap_or("").to_string();
        return Ok((
            json!({"outcome": {"outcome": "selected", "optionId": id}}),
            id,
        ));
    }
    let schema = &params["requestedSchema"];
    let props = schema["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let content = if props.len() == 1
        && props
            .values()
            .next()
            .map(|p| p["type"] == "string")
            .unwrap_or(false)
    {
        let key = props.keys().next().unwrap().clone();
        json!({ key: text })
    } else {
        let v: Value = serde_json::from_str(text)
            .map_err(|_| anyhow!("this question has several fields; answer with a JSON object"))?;
        let obj = v
            .as_object()
            .ok_or_else(|| anyhow!("answer with a JSON object"))?;
        for k in obj.keys() {
            if !props.contains_key(k) {
                bail!("the question has no field {k}");
            }
        }
        for r in schema["required"].as_array().cloned().unwrap_or_default() {
            if let Some(r) = r.as_str() {
                if !obj.contains_key(r) {
                    bail!("the answer needs field {r}");
                }
            }
        }
        v
    };
    let s = content.to_string();
    Ok((json!({"action": "accept", "content": content}), s))
}

/// The entries of a session log.
pub fn read_log(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The text of content blocks.
pub fn blocks_text(blocks: &Value) -> String {
    blocks
        .as_array()
        .map(|a| {
            a.iter()
                .map(|b| match b["type"].as_str() {
                    Some("text") => b["text"].as_str().unwrap_or("").to_string(),
                    Some("resource_link") => format!("[{}]", b["uri"].as_str().unwrap_or("")),
                    _ => String::new(),
                })
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

/// `dk session read`: the last turn's agent text, or the whole conversation.
pub fn render_log(entries: &[Value], all: bool) -> String {
    let start = if all {
        0
    } else {
        entries
            .iter()
            .rposition(|e| e["message"]["method"] == "session/prompt")
            .unwrap_or(0)
    };
    let mut out = String::new();
    let mut text = String::new();
    let flush = |out: &mut String, text: &mut String| {
        if !text.is_empty() {
            out.push_str(text.trim_end());
            out.push('\n');
            text.clear();
        }
    };
    for e in &entries[start..] {
        let m = &e["message"];
        if let Some(n) = e["note"].as_str() {
            flush(&mut out, &mut text);
            out.push_str(&format!("({n})\n"));
            if let (true, Some(t)) = (all, e["text"].as_str()) {
                out.push_str(&format!("> {t}\n"));
            }
            continue;
        }
        match m["method"].as_str() {
            Some("session/prompt") => {
                if all {
                    flush(&mut out, &mut text);
                    out.push_str(&format!("> {}\n", blocks_text(&m["params"]["prompt"])));
                }
            }
            Some("session/update") => {
                let u = &m["params"]["update"];
                match u["sessionUpdate"].as_str() {
                    Some("agent_message_chunk") => {
                        text.push_str(u["content"]["text"].as_str().unwrap_or(""));
                    }
                    Some("tool_call") if all => {
                        flush(&mut out, &mut text);
                        out.push_str(&format!("[{}]\n", u["title"].as_str().unwrap_or("tool")));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    flush(&mut out, &mut text);
    out
}

/// The open request, as `dk session read` shows it.
pub fn render_request(method: &str, params: &Value) -> String {
    if method == "session/request_permission" {
        let mut s = format!(
            "Permission: {}\n",
            params["toolCall"]["title"]
                .as_str()
                .unwrap_or("a tool call")
        );
        for (n, o) in params["options"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            s.push_str(&format!(
                "  {}. {} ({})\n",
                n + 1,
                o["name"].as_str().unwrap_or(""),
                o["optionId"].as_str().unwrap_or("")
            ));
        }
        s
    } else {
        let mut s = format!("Question: {}\n", params["message"].as_str().unwrap_or(""));
        if let Some(p) = params["requestedSchema"]["properties"].as_object() {
            for (k, v) in p {
                s.push_str(&format!("  {k}: {}\n", v["title"].as_str().unwrap_or("")));
            }
        }
        s
    }
}

pub fn session_summary(space: &Space, r: &SessionRecord, activity: &str, handle: &str) -> Value {
    let mut v = session_json(r);
    v["handle"] = json!(handle);
    v["activity"] = json!(activity);
    v["space"] = json!(space.label());
    v["main"] = json!(space.main_session().as_deref() == Some(r.id.as_str()));
    v
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    /// A workspace whose lock file is gone (it is being deleted) is never given one again by a session start or a
    /// handover: lock_space refuses instead.
    #[tokio::test]
    async fn lock_space_never_makes_a_workspace_lock_file() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        let dir = tmp.path().join("w");
        std::fs::create_dir_all(dir.join(".docket")).unwrap();
        std::fs::write(
            dir.join(".docket/workspace.toml"),
            format!(
                "slug = \"w\"\ntitle = \"w\"\ncreated_by = \"me\"\nstate = \"active\"\nid = \"abc\"\n\
                 created = \"2026-12-21T00:00:00Z\"\nport_offset = 100\nproject = \"{}\"\n",
                project.display()
            ),
        )
        .unwrap();
        let space = crate::space::workspace_at(&dir, &project);
        assert!(!dir.join(".docket/lock").exists());
        let err = lock_space(&space).await.err().expect("refused");
        assert!(format!("{err:#}").contains("no workspace w"), "{err:#}");
        assert!(!dir.join(".docket/lock").exists(), "no lock file made");
        // With its lock file, the same workspace is locked.
        std::fs::write(dir.join(".docket/lock"), "").unwrap();
        assert!(lock_space(&space).await.is_ok());
    }

    /// A project's lock never makes the project folder: a missing folder is unavailable; an existing one gets
    /// `.docket/` and its lock file.
    #[tokio::test]
    async fn lock_project_never_makes_the_project_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        let space = crate::space::project_space(&dir);
        let err = lock_space(&space).await.err().expect("refused");
        assert!(
            format!("{err:#}").contains("project proj is unavailable"),
            "{err:#}"
        );
        assert!(!dir.exists(), "the project folder was made");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(lock_space(&space).await.is_ok());
        assert!(dir.join(".docket/lock").is_file());
    }
}
