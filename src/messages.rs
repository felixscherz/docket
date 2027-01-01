//! Messages between sessions (docs/specs/messages.md): the header a message starts with, and the queues it waits in.
//!
//! A queue is a file with one message per line, and the file is the truth: it is read whenever it is needed and
//! written whole. Only `dk serve` touches it.

use crate::space::{Kind, SessionRecord, Space};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// A message waiting for its turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    /// Its place among everything sent to sessions: later is larger, also after a restart.
    pub seq: u64,
    /// The address it was sent to: a session ID, or `bot:<name>`.
    pub to: String,
    /// `user:<name>`, `docket`, or the sender's own address.
    pub from: String,
    /// The person the turn it starts is for, or everyone (docs/specs/identities.md).
    #[serde(rename = "for", default)]
    pub whom: Option<String>,
    /// The address its header tells the receiver to reply to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// The address told what becomes of the turn this starts (docs/specs/follow.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
    /// Whether the text's first line is a header.
    #[serde(default)]
    pub header: bool,
    /// What the agent gets, header included.
    pub text: String,
}

impl Message {
    /// What a log entry and an attached client get beside the prompt.
    pub fn meta(&self) -> Value {
        let mut v = json!({"message_id": self.id, "from": self.from, "for": self.whom,
            "reply_to": self.reply_to, "header": self.header});
        if let Some(f) = &self.follow {
            v["follow"] = json!(f);
        }
        v
    }
}

/// Who sends a message.
#[derive(Clone, Debug)]
pub enum Sender {
    /// A person: `user:<name>`.
    Person(String),
    Docket,
    /// A session, with whether it is its bot's main session.
    Session {
        space: Space,
        record: Box<SessionRecord>,
        main: bool,
    },
    /// A session itself, which asked for a wake-up at that time (docs/specs/triggers.md, "Wake-ups").
    Wake {
        asked: String,
    },
    /// A session on another machine (docs/specs/machines.md): its address with the machine, and how a header names it.
    Remote {
        address: String,
        who: String,
        /// The ID of its follow there.
        follow: Option<String>,
        /// Whether this machine can send to that one.
        reachable: bool,
    },
}

/// A message before it has an address: who sends it, what it says, and where the reply goes when not to the sender.
#[derive(Clone, Debug)]
pub struct Draft {
    pub sender: Sender,
    pub text: String,
    pub reply_to: Option<String>,
    /// Whether the sender asks for notices about the turn it starts.
    pub follow: bool,
    /// Whom it is for.
    pub whom: Option<String>,
}

impl Draft {
    pub fn from_docket(text: String, whom: Option<String>) -> Draft {
        Draft {
            sender: Sender::Docket,
            text,
            reply_to: None,
            follow: false,
            whom,
        }
    }

    /// The message for an address. With `named`, a person's text says which one it is, when the
    /// docket is shared.
    pub fn to(&self, address: &str, named: bool) -> Message {
        let shared = crate::people::shared();
        let (mut header, from, reply_to) = header(
            &self.sender,
            self.reply_to.as_deref(),
            self.whom.as_deref().filter(|_| shared),
        );
        if let (Sender::Person(p), true) = (&self.sender, named && shared) {
            header = person_line(p, &self.text, self.reply_to.as_deref());
        }
        Message {
            id: crate::names::new_id(),
            seq: next_seq(),
            to: address.to_string(),
            follow: self.follow.then(|| match &self.sender {
                Sender::Remote {
                    follow: Some(f), ..
                } => crate::follows::follower(&from, f),
                _ => from.clone(),
            }),
            from,
            whom: self.whom.clone(),
            reply_to,
            header: header.is_some(),
            text: match header {
                Some(h) => format!("{h}\n{}", self.text),
                None => self.text.clone(),
            },
        }
    }
}

/// Whether an agent is told which person a text is by (docs/specs/identities.md, "What an agent is told"): on a shared
/// docket, in a bot, and elsewhere when it is not the person the session is for.
pub fn tells_people_apart(space: &Space, session_for: Option<&str>, by: &str) -> bool {
    let Some(name) = by.strip_prefix("user:") else {
        return false;
    };
    (space.kind == Kind::Bot || session_for != Some(name)) && crate::people::shared()
}

/// The line before what a person wrote. A command of the harness goes without one, or the harness would not see it.
pub fn person_line(by: &str, text: &str, reply_to: Option<&str>) -> Option<String> {
    if text.starts_with('/') {
        return None;
    }
    let name = by.strip_prefix("user:").unwrap_or(by);
    let answer = match reply_to {
        Some(a) => format!("To reply: dk send {a} \"<text>\""),
        None => "To answer, reply in this chat.".into(),
    };
    Some(format!("[docket: message from {name}, a user. {answer}]"))
}

/// The states in which a session takes no messages.
pub fn refuses(state: &str) -> bool {
    matches!(state, "error" | "ended" | "handed_over")
}

/// A session as a header names it.
pub fn describe(space: &Space, id: &str) -> String {
    let project = || {
        space
            .project
            .as_deref()
            .and_then(Path::file_name)
            .map(|f| one_line(&f.to_string_lossy()))
            .unwrap_or_default()
    };
    match space.kind {
        Kind::Bot => format!("bot:{}, session {id}", space.name),
        Kind::Workspace => format!(
            "session {id} in workspace {} of project {}",
            space.name,
            project()
        ),
        Kind::Project => format!("session {id} in project {}", project()),
    }
}

/// What became of a followed message (docs/specs/follow.md, "Notices").
#[derive(Clone, Debug)]
pub enum Outcome {
    /// The turn ended with this stop reason.
    Ended(String),
    Failed(String),
    Lost,
    Stopped,
    /// The session came into this state before the message's turn.
    Undelivered(String),
    /// Not an end yet: the turn waits on a request or question.
    Waits,
}

/// The text of a notice about a session. `machine` is this one's name when the follower is on another.
pub fn notice(space: &Space, id: &str, outcome: &Outcome, machine: Option<&str>) -> String {
    let what = match outcome {
        Outcome::Ended(r) if r == "end_turn" => "ended its turn".to_string(),
        Outcome::Ended(r) => format!("ended its turn early: {}", one_line(r)),
        Outcome::Failed(e) => {
            let first = e.lines().next().unwrap_or("");
            format!(
                "failed: {}",
                one_line(first).chars().take(200).collect::<String>()
            )
        }
        Outcome::Lost => "was interrupted and its turn is lost".into(),
        Outcome::Stopped => "was stopped".into(),
        Outcome::Undelivered(state) => format!("is {state} and did not get your message"),
        // The user may see nothing of this machine, so the follower is who hears of it.
        Outcome::Waits if machine.is_some() => {
            "waits on an answer, which only you were told".into()
        }
        Outcome::Waits => "waits on an answer, which the user sees in docket".into(),
    };
    let (who, id) = match machine {
        Some(m) => (
            format!("{} on machine {m}", describe(space, id)),
            format!("{id}@{m}"),
        ),
        None => (describe(space, id), id.to_string()),
    };
    let more = match (outcome, machine) {
        (Outcome::Waits, Some(_)) => format!(
            "To see the question: dk session read {id}. To answer it: dk session answer {id} <answer>"
        ),
        _ => format!("To see what it last said: dk session read {id}"),
    };
    format!("You follow {who}. It {what}. {more}")
}

/// The header line (none for a message from a person without a reply address), who it is from, and the reply address.
/// `whom` is the person another agent works for, when there are several.
fn header(
    sender: &Sender,
    reply_to: Option<&str>,
    whom: Option<&str>,
) -> (Option<String>, String, Option<String>) {
    if let Sender::Wake { asked } = sender {
        let line =
            format!("[docket: the wake-up you asked for at {asked}. It cannot receive replies.]");
        return (Some(line), "docket".into(), None);
    }
    let (who, from, own) = match sender {
        Sender::Wake { .. } => unreachable!("has a header of its own"),
        Sender::Person(p) => ("the user".to_string(), p.clone(), None),
        Sender::Docket => ("docket".to_string(), "docket".to_string(), None),
        Sender::Session {
            space,
            record,
            main,
        } => {
            let id = &record.id;
            let address = if *main { space.label() } else { id.clone() };
            let own = (!refuses(&record.state)).then(|| address.clone());
            (describe(space, id), address, own)
        }
        Sender::Remote {
            address,
            who,
            reachable,
            ..
        } => (
            who.clone(),
            address.clone(),
            reachable.then(|| address.clone()),
        ),
    };
    let reply = reply_to.map(str::to_string).or(own);
    if matches!(sender, Sender::Person(_)) && reply.is_none() {
        return (None, from, None);
    }
    // An agent easily takes a prompt for the user's and answers in its chat. The wording was measured
    // (docs/specs/messages.md, "Reasoning"); a change to it needs measuring again.
    let (who, answer) = match sender {
        Sender::Session { .. } | Sender::Remote { .. } => (
            match whom {
                Some(p) => format!("another agent, {who}, working for {p}, not from the user"),
                None => format!("another agent, {who}, not from the user"),
            },
            "It does not see this chat: the only way to answer it is to run",
        ),
        _ => (who, "To reply:"),
    };
    let how = match &reply {
        Some(a) => format!("{answer} dk send {a} \"<text>\""),
        None => "It cannot receive replies.".to_string(),
    };
    (
        Some(format!("[docket: message from {who}. {how}]")),
        from,
        reply,
    )
}

pub fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A place after every earlier one: the time in microseconds, moved on when two come at once.
pub fn next_seq() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64;
    let last = LAST
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |l| Some(now.max(l + 1)))
        .unwrap_or(0);
    now.max(last + 1)
}

/// The queue of messages sent to a session's ID.
pub fn session_queue(space: &Space, id: &str) -> PathBuf {
    space.sessions_dir().join(format!("{id}.queue.jsonl"))
}

/// The queue of messages sent to `bot:<name>`.
pub fn bot_queue(bot: &Space) -> PathBuf {
    bot.docket_dir().join("queue.jsonl")
}

/// Held while a queue file is read or written. It holds the messages to spaces whose folder is gone while a session there
/// still runs (docs/specs/project-sessions.md, "When the project becomes unavailable"): they wait in memory, since
/// docket writes nothing into such a folder.
static FILES: Mutex<BTreeMap<PathBuf, Vec<Message>>> = Mutex::new(BTreeMap::new());

fn load(path: &Path) -> Vec<Message> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn save(path: &Path, list: &[Message]) -> Result<()> {
    if list.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    let mut text = String::new();
    for m in list {
        text.push_str(&serde_json::to_string(m)?);
        text.push('\n');
    }
    crate::paths::write_atomic(path, &text)?;
    Ok(())
}

/// The messages waiting in a queue, oldest first.
pub fn waiting(path: &Path) -> Vec<Message> {
    let memory = FILES.lock().unwrap();
    let mut list = load(path);
    list.extend(memory.get(path).into_iter().flatten().cloned());
    list.sort_by_key(|m| m.seq);
    list
}

/// Add a message to a queue of a space: once this returns, it is on disk, or in memory when the space's folder is gone,
/// which is never made again.
pub fn add(space: &Space, path: &Path, m: &Message) -> Result<()> {
    let mut memory = FILES.lock().unwrap();
    if crate::space::gone(&space.dir) {
        memory
            .entry(path.to_path_buf())
            .or_default()
            .push(m.clone());
        return Ok(());
    }
    let mut list = load(path);
    list.push(m.clone());
    list.sort_by_key(|m| m.seq);
    save(path, &list).with_context(|| format!("writing {}", path.display()))
}

/// Remove the messages with these IDs from a queue.
pub fn remove(path: &Path, ids: &HashSet<String>) {
    let mut memory = FILES.lock().unwrap();
    if let Some(l) = memory.get_mut(path) {
        l.retain(|m| !ids.contains(&m.id));
        if l.is_empty() {
            memory.remove(path);
        }
    }
    let mut list = load(path);
    let before = list.len();
    list.retain(|m| !ids.contains(&m.id));
    if list.len() != before {
        if let Err(e) = save(path, &list) {
            crate::paths::log(&format!("writing {}: {e:#}", path.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sender(kind: Kind, name: &str, project: Option<&str>, main: bool, state: &str) -> Sender {
        let record: SessionRecord =
            serde_json::from_value(json!({"id": "3f9a1c2b7d10", "harness": "fake",
            "launcher": {"acp": ["x"]}, "started_by": "user:felix", "created": "", "state": state}))
            .unwrap();
        Sender::Session {
            space: Space {
                kind,
                name: name.into(),
                dir: "/x".into(),
                project: project.map(Into::into),
            },
            record: Box::new(record),
            main,
        }
    }

    fn line(s: &Sender, reply_to: Option<&str>) -> String {
        header(s, reply_to, None).0.unwrap_or_default()
    }

    #[test]
    fn the_header_for_each_sender_and_reply_address() {
        let thread = sender(Kind::Bot, "po", None, false, "active");
        assert_eq!(
            line(&thread, None),
            "[docket: message from another agent, bot:po, session 3f9a1c2b7d10, not from the user. It does not see this chat: the only way to answer it is to run dk send 3f9a1c2b7d10 \"<text>\"]"
        );
        let main = sender(Kind::Bot, "po", None, true, "active");
        assert_eq!(
            line(&main, None),
            "[docket: message from another agent, bot:po, session 3f9a1c2b7d10, not from the user. It does not see this chat: the only way to answer it is to run dk send bot:po \"<text>\"]"
        );
        let ws = sender(Kind::Workspace, "w", Some("/p/ac\nme"), false, "active");
        assert_eq!(
            line(&ws, None),
            "[docket: message from another agent, session 3f9a1c2b7d10 in workspace w of project ac me, not from the user. It does not see this chat: the only way to answer it is to run dk send 3f9a1c2b7d10 \"<text>\"]"
        );
        let proj = sender(Kind::Project, "acme", Some("/p/acme"), false, "active");
        assert_eq!(
            line(&proj, Some("bot:reviewer")),
            "[docket: message from another agent, session 3f9a1c2b7d10 in project acme, not from the user. It does not see this chat: the only way to answer it is to run dk send bot:reviewer \"<text>\"]"
        );
        let felix = Sender::Person("user:felix".into());
        assert_eq!(line(&felix, None), "");
        assert_eq!(
            line(&felix, Some("bot:po")),
            "[docket: message from the user. To reply: dk send bot:po \"<text>\"]"
        );
        assert_eq!(
            line(&Sender::Docket, None),
            "[docket: message from docket. It cannot receive replies.]"
        );
        for state in ["handed_over", "ended", "error"] {
            let gone = sender(Kind::Bot, "po", None, false, state);
            assert_eq!(
                line(&gone, None),
                "[docket: message from another agent, bot:po, session 3f9a1c2b7d10, not from the user. It cannot receive replies.]"
            );
            assert!(line(&gone, Some("bot:po")).contains("to run dk send bot:po "));
        }
    }

    #[test]
    fn a_notice_says_what_became_of_the_turn_in_one_line() {
        let ws = Space {
            kind: Kind::Workspace,
            name: "w".into(),
            dir: "/p/acme/workspaces/w".into(),
            project: Some("/p/acme".into()),
        };
        let text = |o: Outcome| {
            let t = notice(&ws, "3f9a1c2b7d10", &o, None);
            t.strip_prefix("You follow session 3f9a1c2b7d10 in workspace w of project acme. It ")
                .and_then(|t| {
                    t.strip_suffix(". To see what it last said: dk session read 3f9a1c2b7d10")
                })
                .unwrap()
                .to_string()
        };
        assert_eq!(text(Outcome::Ended("end_turn".into())), "ended its turn");
        assert_eq!(
            text(Outcome::Ended("refusal".into())),
            "ended its turn early: refusal"
        );
        assert_eq!(
            text(Outcome::Failed("no\tquota\nmore".into())),
            "failed: no quota"
        );
        assert_eq!(
            text(Outcome::Failed("é".repeat(300))),
            format!("failed: {}", "é".repeat(200))
        );
        assert_eq!(text(Outcome::Lost), "was interrupted and its turn is lost");
        assert_eq!(text(Outcome::Stopped), "was stopped");
        assert_eq!(
            text(Outcome::Undelivered("ended".into())),
            "is ended and did not get your message"
        );
        assert_eq!(
            text(Outcome::Waits),
            "waits on an answer, which the user sees in docket"
        );
    }

    #[test]
    fn places_only_grow() {
        let a: Vec<u64> = (0..1000).map(|_| next_seq()).collect();
        assert!(a.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_queue_keeps_order_drops_broken_lines_and_leaves_no_empty_file() {
        let tmp = tempfile::tempdir().unwrap();
        let space = crate::space::project_space(tmp.path());
        let q = session_queue(&space, "abc");
        let d = Draft::from_docket("x".into(), None);
        let (a, b) = (d.to("abc", false), d.to("abc", false));
        add(&space, &q, &b).unwrap();
        add(&space, &q, &a).unwrap();
        assert_eq!(waiting(&q), vec![a.clone(), b.clone()]);
        std::fs::write(&q, format!("{}\n{{\"id\": \"cut", json!(a))).unwrap();
        assert_eq!(waiting(&q), vec![a.clone()]);
        remove(&q, &HashSet::from([a.id]));
        assert!(!q.exists());
        let gone = crate::space::project_space(&tmp.path().join("gone"));
        // With the folder gone, it waits in memory and the folder stays gone.
        let q = session_queue(&gone, "abc");
        add(&gone, &q, &b).unwrap();
        assert_eq!(waiting(&q), vec![b.clone()]);
        remove(&q, &HashSet::from([b.id]));
        assert!(waiting(&q).is_empty() && !gone.dir.exists());
    }
}
