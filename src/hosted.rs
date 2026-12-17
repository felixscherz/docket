//! A session hosted by `dk serve` over ACP: one adapter process per session.

use crate::acp::{Conn, Incoming};
use crate::events::{emit, Event, SessionRef};
use crate::project::{Request, RequestOption, SessionRecord};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

pub struct Hosted {
    pub harness: String,
    pub project: PathBuf,
    pub goal: String,
    pub goal_dir: PathBuf,
    conn: Arc<Conn>,
    child: Mutex<Option<Child>>,
    st: Mutex<State>,
}

struct State {
    record: SessionRecord,
    /// The open request's JSON-RPC id and parameters.
    pending: Option<(Value, Value)>,
    /// The agent's text since its last tool call: the message a turn ends with.
    segment: String,
    after_tool: bool,
    alive: bool,
    loading: bool,
    closing: bool,
    /// What the running (or last) turn did: the agent's text and tool calls, in order.
    turn: Vec<Step>,
    /// The commands the adapter last announced.
    commands: Vec<AgentCommand>,
    /// A prompt is open: its turn's updates are its progress.
    in_prompt: bool,
    /// When the agent last sent an update with no prompt open: a turn it started itself.
    outside_at: Option<std::time::Instant>,
}

/// A command the agent offers, invoked by a prompt `/<name> <input>` (ACP `available_commands_update`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct AgentCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// What to write after the name, when the command takes input.
    #[serde(default)]
    pub hint: Option<String>,
}

fn agent_commands(u: &Value) -> Vec<AgentCommand> {
    u["availableCommands"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let name = c["name"].as_str()?.trim_start_matches('/').to_string();
                    (!name.is_empty()).then(|| AgentCommand {
                        name,
                        description: c["description"].as_str().unwrap_or("").to_string(),
                        hint: c["input"]["hint"].as_str().map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One entry of a turn's progress.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    Text {
        text: String,
    },
    Tool {
        id: String,
        title: String,
        status: String,
    },
}

const MAX_STEPS: usize = 400;

pub enum Start {
    New,
    Load(String),
}

impl Hosted {
    /// Start an adapter, initialize it, and create or load the session.
    pub async fn start(
        adapter: Vec<String>,
        harness: &str,
        project: PathBuf,
        goal: String,
        goal_dir: PathBuf,
        start: Start,
    ) -> Result<Arc<Self>> {
        let (cmd, args) = adapter
            .split_first()
            .ok_or_else(|| anyhow!("empty adapter command"))?;
        let log_dir = crate::paths::state_dir().join("adapters");
        std::fs::create_dir_all(&log_dir)?;
        let log_path = log_dir.join(format!("{harness}.log"));
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)?;
        let log_start = log.metadata().map(|m| m.len()).unwrap_or(0);
        let env = crate::project::Goal::load(&goal_dir)
            .map(|g| g.session_env())
            .unwrap_or_default();
        let mut child = Command::new(cmd)
            .args(args)
            .envs(env)
            .current_dir(&goal_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log))
            .kill_on_drop(true)
            .spawn()
            .with_context(|| {
                format!("starting the {harness} ACP adapter ({})", adapter.join(" "))
            })?;
        let conn = Arc::new(Conn::new(child.stdin.take().unwrap()));
        let stdout = child.stdout.take().unwrap();

        let existing = match &start {
            Start::Load(id) => SessionRecord::load(&goal_dir, id),
            Start::New => None,
        };
        let me = Arc::new(Self {
            harness: harness.into(),
            project,
            goal,
            goal_dir: goal_dir.clone(),
            conn: conn.clone(),
            child: Mutex::new(Some(child)),
            st: Mutex::new(State {
                record: existing.unwrap_or_default(),
                pending: None,
                segment: String::new(),
                after_tool: false,
                alive: true,
                loading: matches!(start, Start::Load(_)),
                closing: false,
                turn: Vec::new(),
                commands: Vec::new(),
                in_prompt: false,
                outside_at: None,
            }),
        });

        // Read until the adapter exits.
        let reader = me.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match reader.conn.dispatch(&line) {
                    // Updates in order, as they stream.
                    Some(Incoming::Notification { method, params })
                        if method == "session/update" =>
                    {
                        reader.update(&params["update"])
                    }
                    Some(Incoming::Notification { .. }) | None => {}
                    // Requests from the agent must not block reading the responses they wait on.
                    Some(req) => {
                        let r = reader.clone();
                        tokio::spawn(async move { r.incoming(req).await });
                    }
                }
            }
            reader.exited();
        });

        let init = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
                "elicitation": {"form": {}}
            },
            "clientInfo": {"name": "docket", "version": env!("CARGO_PKG_VERSION")}
        });
        let handshake = async {
            let timeout = Duration::from_secs(120);
            tokio::time::timeout(timeout, conn.request("initialize", init))
                .await
                .context("initialize timed out")??;
            let cwd = goal_dir.to_string_lossy().to_string();
            let id = match start {
                Start::New => {
                    let r = tokio::time::timeout(
                        timeout,
                        conn.request("session/new", json!({"cwd": cwd, "mcpServers": []})),
                    )
                    .await
                    .context("session/new timed out")??;
                    r["sessionId"]
                        .as_str()
                        .ok_or_else(|| anyhow!("session/new returned no sessionId"))?
                        .to_string()
                }
                Start::Load(id) => {
                    tokio::time::timeout(
                        timeout,
                        conn.request(
                            "session/load",
                            json!({"sessionId": id, "cwd": cwd, "mcpServers": []}),
                        ),
                    )
                    .await
                    .context("session/load timed out")??;
                    id
                }
            };
            Ok::<_, anyhow::Error>(id)
        };
        let id = match handshake.await {
            Ok(id) => id,
            Err(e) => {
                me.kill();
                let said = stderr_since(&log_path, log_start);
                return Err(if said.is_empty() {
                    e
                } else {
                    anyhow!("{e}; the adapter ({}) said:\n{said}", adapter.join(" "))
                });
            }
        };

        {
            let mut st = me.st.lock().unwrap();
            st.loading = false;
            let replayed = std::mem::take(&mut st.segment);
            st.record.id = id;
            st.record.harness = me.harness.clone();
            st.record.hosted = true;
            if st.record.created == 0 {
                st.record.created = crate::paths::now_ms();
            }
            if st.record.last_message.is_none() && !replayed.trim().is_empty() {
                st.record.last_message = Some(replayed.trim().to_string());
            }
            st.record.activity = Some("idle".into());
            st.record.request = None;
            st.record.error = None;
            st.record.closed = None;
        }
        me.save();
        Ok(me)
    }

    /// Stop the adapter process, if it still runs.
    fn kill(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.start_kill();
        }
    }

    pub fn id(&self) -> String {
        self.st.lock().unwrap().record.id.clone()
    }

    fn sref(&self, activity: &str) -> SessionRef {
        SessionRef {
            id: self.id(),
            harness: self.harness.clone(),
            place: "hosted".into(),
            activity: activity.into(),
        }
    }

    fn emit(&self, event: &str, activity: &str, data: Value) {
        emit(Event::new(
            event,
            &self.project,
            Some(&self.goal),
            Some(self.sref(activity)),
            data,
        ));
    }

    fn save(&self) {
        let rec = self.st.lock().unwrap().record.clone();
        if !rec.id.is_empty() {
            let _ = rec.save(&self.goal_dir);
        }
        crate::changes::notify();
    }

    /// The running or last turn's text and tool calls.
    pub fn progress(&self) -> Vec<Step> {
        self.st.lock().unwrap().turn.clone()
    }

    /// The commands the adapter last announced.
    pub fn commands(&self) -> Vec<AgentCommand> {
        self.st.lock().unwrap().commands.clone()
    }

    pub fn record(&self) -> SessionRecord {
        self.st.lock().unwrap().record.clone()
    }

    pub fn alive(&self) -> bool {
        self.st.lock().unwrap().alive
    }

    pub fn activity(&self) -> String {
        self.st
            .lock()
            .unwrap()
            .record
            .activity
            .clone()
            .unwrap_or_else(|| "idle".into())
    }

    /// Whether a turn the agent started itself has sent nothing for `quiet`; clears it when so.
    pub fn outside_turn_quiet(&self, quiet: Duration) -> bool {
        let mut st = self.st.lock().unwrap();
        match st.outside_at {
            Some(at) if !st.in_prompt && at.elapsed() >= quiet => {
                st.outside_at = None;
                true
            }
            _ => false,
        }
    }

    /// A turn the agent started itself ended with `message`: record it and the turn's end,
    /// so the session is unread, and emit `session.done`. Nothing when the message is not new.
    pub fn outside_turn_ended(&self, message: String) {
        {
            let mut st = self.st.lock().unwrap();
            if st.in_prompt || st.record.last_message.as_deref() == Some(message.as_str()) {
                return;
            }
            st.record.last_message = Some(message.clone());
            st.record.turn_ended_at = Some(crate::paths::now_ms());
            if !matches!(st.record.activity.as_deref(), Some("waiting")) {
                st.record.activity = Some("idle".into());
            }
        }
        self.save();
        self.emit(
            "session.done",
            "unread",
            json!({"message": message, "stopReason": "end_turn"}),
        );
    }

    pub fn mark_seen(&self) {
        self.st.lock().unwrap().record.last_seen = Some(crate::paths::now_ms());
        self.save();
    }

    fn set_activity(&self, a: &str) {
        self.st.lock().unwrap().record.activity = Some(a.into());
    }

    async fn incoming(self: &Arc<Self>, msg: Incoming) {
        match msg {
            Incoming::Notification { method, params } if method == "session/update" => {
                self.update(&params["update"])
            }
            Incoming::Notification { .. } => {}
            Incoming::Request { id, method, params } => match method.as_str() {
                "session/request_permission" => self.ask(id, params, "permission"),
                "elicitation/create" => self.ask(id, params, "question"),
                _ => {
                    let _ = self
                        .conn
                        .respond_error(id, -32601, "not supported by docket")
                        .await;
                }
            },
        }
    }

    fn update(&self, u: &Value) {
        {
            let mut st = self.st.lock().unwrap();
            let kind = u["sessionUpdate"].as_str().unwrap_or("");
            // A turn the agent started itself: not the last turn's progress.
            // Its message is read from the store once it goes quiet (see `outside_turn_quiet`).
            if !st.loading
                && !st.in_prompt
                && matches!(
                    kind,
                    "agent_message_chunk"
                        | "tool_call"
                        | "tool_call_update"
                        | "agent_thought_chunk"
                )
            {
                st.outside_at = Some(std::time::Instant::now());
                return;
            }
            let live = !st.loading;
            match kind {
                "agent_message_chunk" => {
                    if let Some(t) = u["content"]["text"].as_str() {
                        if st.after_tool {
                            st.segment.clear();
                            st.after_tool = false;
                        }
                        st.segment.push_str(t);
                        if live {
                            match st.turn.last_mut() {
                                Some(Step::Text { text }) => text.push_str(t),
                                _ => st.turn.push(Step::Text {
                                    text: t.to_string(),
                                }),
                            }
                        }
                    }
                }
                "available_commands_update" => st.commands = agent_commands(u),
                "user_message_chunk" if st.loading => {
                    st.segment.clear();
                    st.after_tool = false;
                }
                "tool_call" => {
                    st.after_tool = true;
                    if live {
                        st.turn.push(Step::Tool {
                            id: u["toolCallId"].as_str().unwrap_or("").to_string(),
                            title: tool_title(u),
                            status: u["status"].as_str().unwrap_or("pending").to_string(),
                        });
                    }
                }
                "tool_call_update" if live => {
                    let id = u["toolCallId"].as_str().unwrap_or("");
                    let new_title = u["title"].as_str().map(|_| tool_title(u));
                    let new_status = u["status"].as_str().map(str::to_string);
                    for step in st.turn.iter_mut().rev() {
                        if let Step::Tool {
                            id: sid,
                            title,
                            status,
                        } = step
                        {
                            if sid == id {
                                if let Some(t) = new_title {
                                    *title = t;
                                }
                                if let Some(s) = new_status {
                                    *status = s;
                                }
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
            let n = st.turn.len();
            if n > MAX_STEPS {
                st.turn.drain(..n - MAX_STEPS);
            }
        }
        crate::changes::notify();
    }

    fn ask(&self, rpc_id: Value, params: Value, kind: &str) {
        let req = if kind == "permission" {
            permission_request(&params)
        } else {
            question_request(&params)
        };
        let message = req.message.clone();
        {
            let mut st = self.st.lock().unwrap();
            st.pending = Some((rpc_id, params));
            st.record.request = Some(req);
            st.record.activity = Some("waiting".into());
        }
        self.save();
        self.emit(
            "session.waiting",
            "waiting",
            json!({"message": message, "kind": kind}),
        );
    }

    /// Send a prompt; returns once the turn has started. The turn runs in the background.
    pub fn prompt(self: &Arc<Self>, text: String) {
        let me = self.clone();
        {
            let mut st = me.st.lock().unwrap();
            st.segment.clear();
            st.after_tool = false;
            st.turn.clear();
            st.in_prompt = true;
            st.outside_at = None;
            st.record.activity = Some("working".into());
            st.record.error = None;
        }
        me.save();
        me.emit("session.working", "working", json!({}));
        tokio::spawn(async move {
            let r = me
                .conn
                .request(
                    "session/prompt",
                    json!({"sessionId": me.id(), "prompt": [{"type": "text", "text": text}]}),
                )
                .await;
            me.st.lock().unwrap().in_prompt = false;
            if !me.alive() {
                return; // `exited` reports it.
            }
            match r {
                Ok(v) => {
                    let stop = v["stopReason"].as_str().unwrap_or("end_turn").to_string();
                    let next = {
                        let mut st = me.st.lock().unwrap();
                        let seg = st.segment.trim().to_string();
                        if !seg.is_empty() {
                            st.record.last_message = Some(seg);
                        }
                        st.record.turn_ended_at = Some(crate::paths::now_ms());
                        st.record.activity = Some("idle".into());
                        st.record.request = None;
                        st.pending = None;
                        if st.record.queued.is_empty() {
                            None
                        } else {
                            Some(st.record.queued.remove(0))
                        }
                    };
                    me.save();
                    let msg = me.record().last_message.unwrap_or_default();
                    me.emit(
                        "session.done",
                        "unread",
                        json!({"message": msg, "stopReason": stop}),
                    );
                    if let Some(q) = next {
                        me.prompt(q);
                    }
                }
                Err(e) => {
                    {
                        let mut st = me.st.lock().unwrap();
                        st.record.activity = Some("error".into());
                        st.record.error = Some(e.to_string());
                        st.record.request = None;
                        st.pending = None;
                    }
                    me.save();
                    me.emit("session.error", "error", json!({"message": e.to_string()}));
                }
            }
        });
    }

    /// Answer the open request, prompt an idle session, or queue the reply while it works.
    pub async fn reply(self: &Arc<Self>, text: &str) -> Result<String> {
        let (activity, pending, req) = {
            let st = self.st.lock().unwrap();
            (
                st.record.activity.clone().unwrap_or_default(),
                st.pending.clone(),
                st.record.request.clone(),
            )
        };
        if let (Some((rpc_id, params)), Some(req)) = (pending, req) {
            let result = if req.kind == "permission" {
                let opt = pick_option(&req, text)
                    .ok_or_else(|| anyhow!("choose an option: {}", option_list(&req)))?;
                json!({"outcome": {"outcome": "selected", "optionId": opt.id}})
            } else {
                json!({"action": "accept", "content": answer_form(&params, &req, text)?})
            };
            self.conn.respond(rpc_id, result).await?;
            {
                let mut st = self.st.lock().unwrap();
                st.pending = None;
                st.record.request = None;
                st.record.activity = Some("working".into());
            }
            self.save();
            self.emit("session.working", "working", json!({}));
            return Ok("answered".into());
        }
        if activity == "working" {
            self.st.lock().unwrap().record.queued.push(text.to_string());
            self.save();
            return Ok("queued: it is sent when the running turn ends".into());
        }
        self.prompt(text.to_string());
        Ok("sent".into())
    }

    /// Cancel the running turn, answering an open request with "cancelled".
    pub async fn cancel(&self) -> Result<()> {
        let (pending, kind) = {
            let mut st = self.st.lock().unwrap();
            let kind = st.record.request.as_ref().map(|r| r.kind.clone());
            (st.pending.take(), kind)
        };
        if let Some((rpc_id, _)) = pending {
            let result = if kind.as_deref() == Some("question") {
                json!({"action": "cancel"})
            } else {
                json!({"outcome": {"outcome": "cancelled"}})
            };
            let _ = self.conn.respond(rpc_id, result).await;
        }
        self.conn
            .notify("session/cancel", json!({"sessionId": self.id()}))
            .await
    }

    /// Wait until no turn is running.
    pub async fn wait_idle(&self) {
        loop {
            let a = self.activity();
            if !self.alive() || !(a == "working" || a == "waiting") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Close the session and stop the adapter; with `hide`, also mark its record closed (`dk close`).
    /// The conversation stays in the harness's store.
    pub async fn close(&self, hide: bool) {
        {
            // Marked here, not only by the caller: the save when the adapter's output ends
            // writes this record and must not drop the mark.
            let mut st = self.st.lock().unwrap();
            st.closing = true;
            if hide {
                let now = crate::paths::now_ms();
                st.record.closed = Some(now);
                st.record.last_seen = Some(now);
            }
        }
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            self.conn
                .request("session/close", json!({"sessionId": self.id()})),
        )
        .await;
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            let _ = c.start_kill();
            let _ = c.wait().await;
        }
        {
            let mut st = self.st.lock().unwrap();
            st.alive = false;
            if matches!(
                st.record.activity.as_deref(),
                Some("working") | Some("waiting")
            ) {
                st.record.activity = Some("idle".into());
            }
            st.record.request = None;
        }
        self.save();
    }

    /// The adapter's output ended.
    fn exited(&self) {
        self.conn.close_pending();
        let interrupted = {
            let mut st = self.st.lock().unwrap();
            st.alive = false;
            let cut = !st.closing
                && matches!(
                    st.record.activity.as_deref(),
                    Some("working") | Some("waiting")
                );
            if cut {
                st.record.activity = Some("interrupted".into());
                st.record.request = None;
            }
            st.pending = None;
            cut
        };
        if !self.id().is_empty() {
            self.save();
            if interrupted {
                self.emit(
                    "session.interrupted",
                    "interrupted",
                    json!({"message": "the adapter exited during a turn"}),
                );
            }
        }
        let _ = self.set_activity_if_unset();
    }

    fn set_activity_if_unset(&self) -> Option<()> {
        let empty = self.st.lock().unwrap().record.activity.is_none();
        if empty {
            self.set_activity("idle");
        }
        Some(())
    }
}

fn permission_request(params: &Value) -> Request {
    let tc = &params["toolCall"];
    let title = tc["title"].as_str().unwrap_or("").to_string();
    let detail = tc["rawInput"]["command"]
        .as_str()
        .or(tc["rawInput"]["file_path"].as_str())
        .unwrap_or("");
    let message = match (title.is_empty(), detail.is_empty()) {
        (false, false) if !title.contains(detail) => format!("{title}: {detail}"),
        (false, _) => title,
        (true, false) => detail.to_string(),
        (true, true) => "Permission requested".into(),
    };
    let options = params["options"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|o| RequestOption {
                    id: o["optionId"].as_str().unwrap_or("").into(),
                    label: o["name"]
                        .as_str()
                        .or(o["kind"].as_str())
                        .unwrap_or("")
                        .into(),
                })
                .collect()
        })
        .unwrap_or_default();
    Request {
        kind: "permission".into(),
        message,
        options,
        free_text: false,
    }
}

/// The schema property offering choices, and the one taking free text, of an elicitation form.
fn form_fields(params: &Value) -> (Option<(String, Vec<RequestOption>)>, Option<String>) {
    let props = params["requestedSchema"]["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut choice = None;
    let mut text = None;
    for (name, p) in &props {
        let opts: Vec<RequestOption> = if let Some(one) = p["oneOf"].as_array() {
            one.iter()
                .map(|o| {
                    let id = o["const"].as_str().unwrap_or("").to_string();
                    let label = o["title"].as_str().unwrap_or(&id).to_string();
                    let label = match o["description"].as_str() {
                        Some(d) if !d.is_empty() && d != label => format!("{label} — {d}"),
                        _ => label,
                    };
                    RequestOption { id, label }
                })
                .collect()
        } else if let Some(en) = p["enum"].as_array() {
            en.iter()
                .filter_map(|v| v.as_str())
                .map(|s| RequestOption {
                    id: s.into(),
                    label: s.into(),
                })
                .collect()
        } else {
            Vec::new()
        };
        if !opts.is_empty() {
            if choice.is_none() {
                choice = Some((name.clone(), opts));
            }
        } else if p["type"].as_str() == Some("string") && text.is_none() {
            text = Some(name.clone());
        }
    }
    (choice, text)
}

fn question_request(params: &Value) -> Request {
    let (choice, text) = form_fields(params);
    Request {
        kind: "question".into(),
        message: params["message"]
            .as_str()
            .unwrap_or("The agent asks a question")
            .into(),
        options: choice.map(|c| c.1).unwrap_or_default(),
        free_text: text.is_some(),
    }
}

fn pick_option<'a>(req: &'a Request, text: &str) -> Option<&'a RequestOption> {
    let t = text.trim();
    if let Ok(n) = t.parse::<usize>() {
        return req.options.get(n.checked_sub(1)?);
    }
    req.options
        .iter()
        .find(|o| o.id == t || o.label.eq_ignore_ascii_case(t))
}

fn option_list(req: &Request) -> String {
    req.options
        .iter()
        .enumerate()
        .map(|(i, o)| format!("{} = {}", i + 1, o.label))
        .collect::<Vec<_>>()
        .join(", ")
}

fn answer_form(params: &Value, req: &Request, text: &str) -> Result<Value> {
    let (choice, free) = form_fields(params);
    if let (Some((field, _)), Some(opt)) = (&choice, pick_option(req, text)) {
        return Ok(json!({ field.clone(): opt.id }));
    }
    if let Some(field) = free {
        return Ok(json!({ field: text }));
    }
    bail!("choose an option: {}", option_list(req))
}

/// The last lines an adapter wrote to its log since `start`, for an error message.
fn stderr_since(path: &std::path::Path, start: u64) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(bytes.get(start as usize..).unwrap_or_default());
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(5)..]
        .iter()
        .map(|l| format!("  {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A short title for a tool call: its title, else its kind.
fn tool_title(u: &Value) -> String {
    let t = u["title"].as_str().or(u["kind"].as_str()).unwrap_or("tool");
    let t: String = t.chars().take(200).collect();
    t
}
