//! Group chats (docs/specs/groups.md): a folder with its members in `group.toml`, and what was said in
//! `.docket/chat.jsonl`.
//!
//! Whether a member still has to wake follows from the files alone: an entry that wakes it, after the last one shown to
//! it. So a wake in a session's queue has no text, which is made when its turn starts, and one lost in a crash is made
//! again when `dk serve` starts.

use crate::config::{self, UserConfig};
use crate::host::{self, Host};
use crate::messages::{self, Message};
use crate::people::{self, Asker};
use crate::protocol::Ctx;
use crate::space::{self, Kind, SessionRecord, Space};
use crate::{events, names, paths};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// What a member gets at once of what it has not seen.
const MOST_ENTRIES: usize = 50;
const MOST_CHARS: usize = 20_000;

/// `group.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupToml {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    closed: bool,
}

/// One message in a group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub n: u64,
    pub time: String,
    /// `user:<name>` or `bot:<name>`.
    pub from: String,
    #[serde(rename = "for", default)]
    pub whom: Option<String>,
    /// The session of the bot that wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The members it wakes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wakes: Vec<String>,
    pub text: String,
}

/// What docket knows about a group beside its settings: `.docket/state.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    created: String,
    created_by: Option<String>,
    #[serde(rename = "for")]
    whom: Option<String>,
    members: BTreeMap<String, Seen>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    /// The group session that `seen` is about.
    session: Option<String>,
    /// The last entry it was shown.
    seen: u64,
    /// The last entry any session of the member was shown, or that no longer has to wake it.
    handled: u64,
}

/// Held while a group's files are read or written. Nothing waits while holding it.
static FILES: Mutex<()> = Mutex::new(());

fn files() -> MutexGuard<'static, ()> {
    FILES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A group, as its files have it.
struct Group {
    name: String,
    dir: PathBuf,
    toml: GroupToml,
}

impl Group {
    /// With `FILES` held.
    fn load(cfg: &UserConfig, name: &str) -> Result<Group> {
        names::check_name("group name", name)?;
        let dir = cfg.new_in(config::NewIn::Groups)?.join(name);
        let file = dir.join("group.toml");
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("no group {name}"),
            Err(e) => bail!("reading {}: {e}", file.display()),
        };
        let toml: GroupToml =
            toml::from_str(&text).with_context(|| format!("invalid {}", file.display()))?;
        Ok(Group {
            name: name.into(),
            dir,
            toml,
        })
    }

    fn label(&self) -> String {
        format!("group:{}", self.name)
    }

    fn has(&self, bot: &str) -> bool {
        self.toml.members.iter().any(|m| m == bot)
    }

    /// Change the settings, keeping what else I wrote into the file.
    fn edit(&mut self, toml: GroupToml) -> Result<()> {
        let file = self.dir.join("group.toml");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut doc: toml_edit::DocumentMut = text.parse()?;
        doc["members"] = toml_edit::value(toml.members.iter().collect::<toml_edit::Array>());
        if toml.closed {
            doc["closed"] = toml_edit::value(true);
        } else {
            doc.remove("closed");
        }
        paths::write_atomic(&file, &doc.to_string())
            .with_context(|| format!("writing {}", file.display()))?;
        self.toml = toml;
        Ok(())
    }

    fn state_file(&self) -> PathBuf {
        self.dir.join(".docket/state.json")
    }

    fn state(&self) -> State {
        std::fs::read_to_string(self.state_file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, state: &State) -> Result<()> {
        std::fs::create_dir_all(self.dir.join(".docket"))?;
        paths::write_atomic(&self.state_file(), &serde_json::to_string_pretty(state)?)
            .with_context(|| format!("writing {}", self.state_file().display()))
    }

    fn entries(&self) -> Vec<Entry> {
        std::fs::read_to_string(self.dir.join(".docket/chat.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn append(&self, e: &Entry) -> Result<()> {
        let dir = self.dir.join(".docket");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("chat.jsonl");
        // A crash can have left half a line.
        let torn = std::fs::read(&file).is_ok_and(|b| b.last().is_some_and(|c| *c != b'\n'));
        let line = format!(
            "{}{}\n",
            if torn { "\n" } else { "" },
            serde_json::to_string(e)?
        );
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .with_context(|| format!("writing {}", file.display()))
    }

    /// Nothing said so far wakes these members any more.
    fn settle(&self, bots: &[String]) -> Result<()> {
        let last = self.entries().last().map_or(0, |e| e.n);
        let mut state = self.state();
        for b in bots {
            state.members.entry(b.clone()).or_default().handled = last;
        }
        self.save(&state)
    }

    /// The newest entry that still has to wake a member.
    fn wakes<'a>(&self, state: &State, entries: &'a [Entry], bot: &str) -> Option<&'a Entry> {
        if self.toml.closed || !self.has(bot) {
            return None;
        }
        let handled = state.members.get(bot).map_or(0, |m| m.handled);
        entries
            .iter()
            .rev()
            .take_while(|e| e.n > handled)
            .find(|e| e.wakes.iter().any(|w| w == bot))
    }
}

fn seen_by(state: &State, bot: &str, session: &str) -> u64 {
    match state.members.get(bot) {
        Some(m) if m.session.as_deref() == Some(session) => m.seen,
        _ => 0,
    }
}

fn set_seen(group: &Group, state: &mut State, bot: &str, session: &str, n: u64) -> Result<()> {
    let m = state.members.entry(bot.into()).or_default();
    m.seen = n.max(match m.session.as_deref() == Some(session) {
        true => m.seen,
        false => 0,
    });
    m.session = Some(session.into());
    m.handled = m.handled.max(n);
    group.save(state)
}

fn all_names(cfg: &UserConfig) -> Result<Vec<String>> {
    let dir = cfg.new_in(config::NewIn::Groups)?;
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("group.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| names::check_name("group name", n).is_ok())
        .collect();
    out.sort();
    Ok(out)
}

// ---------- Mentions ----------

/// A text without what is code in it: fenced blocks, and what is between backticks.
fn without_code(text: &str) -> String {
    let mut prose = String::new();
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let t = line.trim_start();
        match fence {
            Some(f) => {
                if t.starts_with(f) {
                    fence = None;
                }
            }
            None if t.starts_with("```") => fence = Some("```"),
            None if t.starts_with("~~~") => fence = Some("~~~"),
            None => {
                prose.push_str(line);
                prose.push('\n');
            }
        }
    }
    let mut out = String::new();
    let mut rest = prose.as_str();
    while let Some(at) = rest.find('`') {
        out.push_str(&rest[..at]);
        let from = &rest[at..];
        let ticks = from.len() - from.trim_start_matches('`').len();
        let inner = &from[ticks..];
        // The same number of them closes it; without that they are only characters.
        let mut end = None;
        let mut i = 0;
        while let Some(p) = inner[i..].find('`') {
            let start = i + p;
            let n = inner[start..].len() - inner[start..].trim_start_matches('`').len();
            if n == ticks {
                end = Some(start + n);
                break;
            }
            i = start + n;
        }
        out.push('`');
        rest = match end {
            Some(e) => &inner[e..],
            None => inner,
        };
    }
    out.push_str(rest);
    out
}

/// The names after an `@`, with the `user:` or `bot:` before them, each once.
fn tags(text: &str) -> Vec<String> {
    let text = without_code(text);
    let name_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let mut out: Vec<String> = Vec::new();
    for (at, _) in text.match_indices('@') {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || "@./_-`".contains(c)) {
            continue;
        }
        let mut rest = &text[at + 1..];
        let mut kind = "";
        for k in ["user:", "bot:"] {
            if let Some(r) = rest.strip_prefix(k) {
                (kind, rest) = (k, r);
            }
        }
        let run = rest.find(|c| !name_char(c)).unwrap_or(rest.len());
        // `@scope/package`, `@a@b`.
        if rest[run..].starts_with(['/', '@']) {
            continue;
        }
        let name = rest[..run].trim_end_matches('.').to_ascii_lowercase();
        let tag = format!("{kind}{name}");
        if !name.is_empty() && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// Whom an entry wakes and tells, and what its writer should know about its mentions.
#[derive(Debug, Default, PartialEq)]
struct Mentions {
    bots: Vec<String>,
    people: Vec<String>,
    notes: Vec<String>,
}

fn mentions(text: &str, from: &str, members: &[String], known: &[String]) -> Mentions {
    let mut out = Mentions::default();
    for tag in tags(text) {
        let bot = tag.strip_prefix("bot:").unwrap_or(&tag);
        let person = tag.strip_prefix("user:").unwrap_or(&tag);
        if tag == "all" {
            if from.starts_with("user:") {
                out.bots = members.to_vec();
            } else {
                out.notes
                    .push("@all wakes nobody: only people can wake everyone".into());
            }
        } else if members.iter().any(|m| m == bot) {
            if !out.bots.iter().any(|b| b == bot) {
                out.bots.push(bot.into());
            }
        } else if known.iter().any(|p| p == person) {
            if !out.people.iter().any(|p| p == person) {
                out.people.push(person.into());
            }
        } else {
            out.notes.push(format!("@{tag} is nobody in this group"));
        }
    }
    out.bots.retain(|b| format!("bot:{b}") != from);
    out.people.retain(|p| format!("user:{p}") != from);
    out
}

// ---------- What a member reads ----------

fn one_or_more(names: &[String], one: &str, more: &str) -> String {
    match names {
        [] => String::new(),
        [n] => format!("{n}, {one}"),
        [first @ .., last] => format!("{} and {last}, {more}", first.join(", ")),
    }
}

fn header(group: &Group, bot: &str, known: &[String]) -> String {
    let mut with: Vec<String> = group
        .toml
        .members
        .iter()
        .filter(|m| *m != bot)
        .map(|m| format!("bot:{m}"))
        .collect();
    with.push(one_or_more(known, "a user", "users"));
    let with = match with.as_slice() {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        w => w.concat(),
    };
    format!(
        "[docket: you were mentioned in group {0}, with {with}. They do not see this chat: the only way to write to them is to run dk send group:{0} \"<text>\". Only @<name> in it wakes a bot.]",
        group.name
    )
}

/// Entries as a member reads them, the newest when there are too many.
fn render(group: &Group, entries: &[&Entry], bot: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut size = 0;
    for e in entries.iter().rev() {
        let who = match e.from.strip_prefix("user:") {
            Some(p) => format!("{p} (user)"),
            None if e.from == format!("bot:{bot}") => format!("{} (you)", e.from),
            None => e.from.clone(),
        };
        let time = DateTime::parse_from_rfc3339(&e.time)
            .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let text: String = e
            .text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let part = format!("#{} {who}, {time}\n{}", e.n, text.trim_end());
        size += part.chars().count();
        // The newest always, however long it is.
        if !parts.is_empty() && (size > MOST_CHARS || parts.len() == MOST_ENTRIES) {
            break;
        }
        parts.push(part);
    }
    let left = entries.len() - parts.len();
    if left > 0 {
        parts.push(format!(
            "[docket: {left} earlier entries are left out; dk group read {} --since {} has them]",
            group.name,
            entries[0].n - 1
        ));
    }
    parts.reverse();
    parts.join("\n\n")
}

/// The text of a wake whose turn starts now, and the last entry in it. None when nothing has to wake the member any more.
pub fn compose(bot: &Space, session: &str, m: &Message) -> Option<(Message, u64)> {
    let name = m.group.as_deref()?;
    let cfg = config::load_user().ok()?;
    let _files = files();
    let group = Group::load(&cfg, name).ok()?;
    let (state, entries) = (group.state(), group.entries());
    let whom = group.wakes(&state, &entries, &bot.name)?.whom.clone();
    let seen = seen_by(&state, &bot.name, session);
    let new: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.n > seen && e.session.as_deref() != Some(session))
        .collect();
    let known = people::state(&cfg).1;
    let text = format!(
        "{}\n\n{}",
        header(&group, &bot.name, &known),
        render(&group, &new, &bot.name)
    );
    let last = new.last()?.n;
    Some((
        Message {
            whom,
            text,
            header: true,
            ..m.clone()
        },
        last,
    ))
}

/// The prompt with the entries up to `n` is in the session's log.
pub fn shown(bot: &Space, session: &str, name: &str, n: u64) {
    let done = (|| {
        let cfg = config::load_user()?;
        let _files = files();
        let group = Group::load(&cfg, name)?;
        set_seen(&group, &mut group.state(), &bot.name, session, n)
    })();
    if let Err(e) = done {
        paths::log(&format!("group {name}: {e:#}"));
    }
}

/// I ended a group session while a wake waited for it: the bot is not woken for that again.
pub fn let_go(bot: &Space, name: &str) {
    let done = (|| {
        let cfg = config::load_user()?;
        let _files = files();
        Group::load(&cfg, name)?.settle(std::slice::from_ref(&bot.name))
    })();
    if let Err(e) = done {
        paths::log(&format!("group {name}: {e:#}"));
    }
}

// ---------- Posting ----------

/// Who posts: the identity, and the session with its space when one does.
async fn writer(
    host: &Arc<Host>,
    cfg: &UserConfig,
    group: &str,
    ctx: &Ctx,
) -> Result<(String, Option<(Space, SessionRecord)>)> {
    if let Some(s) = &ctx.sender {
        bail!(
            "{} is not in group {group}: {}",
            ctx.caller,
            match s.address.starts_with("bot:") {
                true => "members are bots on this machine",
                false => "only people and members post in a group",
            }
        );
    }
    let Some(id) = ctx.session.as_deref().filter(|s| !s.is_empty()) else {
        return Ok((ctx.caller.clone(), None));
    };
    let (space, r) = match host.find_session(cfg, id).await {
        Ok((space, r)) if r.id == id => (space, r),
        _ => bail!("DOCKET_SESSION names no session: {id}"),
    };
    if space.kind != Kind::Bot {
        bail!("only people and members post in a group; report to who asked you");
    }
    Ok((space.label(), Some((space, r))))
}

/// `dk send group:<name>`.
pub async fn post(host: &Arc<Host>, ctx: &Ctx, name: &str, text: String) -> Result<Value> {
    if text.trim().is_empty() {
        bail!("nothing to send");
    }
    let cfg = config::load_user()?;
    let (from, by) = writer(host, &cfg, name, ctx).await?;
    let known = people::state(&cfg).1;
    let (n, m) = {
        let _files = files();
        let group = Group::load(&cfg, name)?;
        if group.toml.closed {
            bail!("group {name} is closed; dk group reopen {name}");
        }
        let bot = from.strip_prefix("bot:");
        if bot.is_some_and(|b| !group.has(b)) {
            bail!("{from} is not in group {name}");
        }
        let entries = group.entries();
        if let Some((space, r)) = by
            .as_ref()
            .filter(|(_, r)| r.group.as_deref() == Some(name))
        {
            let mut state = group.state();
            let seen = seen_by(&state, &space.name, &r.id);
            let new: Vec<&Entry> = entries
                .iter()
                .filter(|e| e.n > seen && e.session.as_deref() != Some(r.id.as_str()))
                .collect();
            if let Some(last) = new.last() {
                set_seen(&group, &mut state, &space.name, &r.id, last.n)?;
                bail!(
                    "not posted: {} in {}. Read {}, and send again if it still holds.\n\n{}",
                    match new.len() {
                        1 => "1 new entry".to_string(),
                        k => format!("{k} new entries"),
                    },
                    group.label(),
                    if new.len() == 1 { "it" } else { "them" },
                    render(&group, &new, &space.name)
                );
            }
        }
        let m = mentions(&text, &from, &group.toml.members, &known);
        let n = entries.last().map_or(0, |e| e.n) + 1;
        group.append(&Entry {
            n,
            time: paths::now_rfc3339(),
            from: from.clone(),
            whom: ctx.whom.clone(),
            session: by.as_ref().map(|(_, r)| r.id.clone()),
            wakes: m.bots.clone(),
            text: text.clone(),
        })?;
        (n, m)
    };
    events::changed();
    let mut notes = m.notes;
    for bot in &m.bots {
        if let Err(e) = space::find_bot_space(&cfg, bot) {
            notes.push(format!("bot:{bot} cannot run now: {e:#}"));
        }
        tokio::spawn(wake_or_log(host.clone(), name.into(), bot.clone()));
    }
    let start: String = text.trim().chars().take(200).collect();
    for p in &m.people {
        events::emit_for(
            Some(p.clone()),
            "notify",
            by.as_ref().map(|(s, _)| s),
            by.as_ref().map(|(_, r)| r),
            json!({"text": format!("Group {name}: {start}"), "from": from}),
        );
    }
    Ok(json!({"group": name, "n": n, "woke": m.bots, "told": m.people, "notes": notes}))
}

/// Whom a text would wake and tell if it was posted now.
pub async fn wakes(host: &Arc<Host>, ctx: &Ctx, name: &str, text: &str) -> Result<Value> {
    let cfg = config::load_user()?;
    let (from, _) = writer(host, &cfg, name, ctx).await?;
    let known = people::state(&cfg).1;
    let _files = files();
    let group = Group::load(&cfg, name)?;
    let m = mentions(text, &from, &group.toml.members, &known);
    Ok(json!({"wakes": m.bots, "tells": m.people, "notes": m.notes}))
}

// ---------- Waking ----------

/// One at a time for a member of a group, so that it gets one session.
fn member_lock(group: &str, bot: &str) -> Arc<tokio::sync::Mutex<()>> {
    type Locks = BTreeMap<(String, String), Arc<tokio::sync::Mutex<()>>>;
    static LOCKS: Mutex<Locks> = Mutex::new(BTreeMap::new());
    LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry((group.into(), bot.into()))
        .or_default()
        .clone()
}

/// The newest session of a bot for a group that takes messages.
fn session_of(bot: &Space, group: &str) -> Option<SessionRecord> {
    bot.records()
        .into_iter()
        .filter(|r| r.group.as_deref() == Some(group) && !messages::refuses(&r.state))
        .max_by(|a, b| a.created.cmp(&b.created))
}

/// The session of a bot for a group that failed, when none came after it.
fn failed(bot: &Space, group: &str) -> Option<SessionRecord> {
    bot.records()
        .into_iter()
        .filter(|r| r.group.as_deref() == Some(group))
        .max_by(|a, b| a.created.cmp(&b.created))
        .filter(|r| r.state == "error")
}

/// Whom the turn is for that a member has to wake for; None when it does not have to.
fn due(cfg: &UserConfig, name: &str, bot: &str) -> Option<Option<String>> {
    let _files = files();
    let group = Group::load(cfg, name).ok()?;
    let entries = group.entries();
    group
        .wakes(&group.state(), &entries, bot)
        .map(|e| e.whom.clone())
}

async fn wake(host: &Arc<Host>, name: &str, bot: &str) -> Result<()> {
    let lock = member_lock(name, bot);
    let _one = lock.lock().await;
    let mut again = true;
    loop {
        let cfg = config::load_user()?;
        let Some(whom) = due(&cfg, name, bot) else {
            return Ok(());
        };
        let space = space::find_bot_space(&cfg, bot)?;
        let id = match session_of(&space, name) {
            Some(r) => r.id,
            None => {
                let who = Asker::new(space.label(), whom);
                let id = host.start_in_group(&space, &who, name).await?;
                // Closed, or the bot dropped, while it started.
                if due(&config::load_user()?, name, bot).is_none() {
                    return host.stop(&space, &id).await;
                }
                id
            }
        };
        let m = Message {
            id: names::new_id(),
            seq: messages::next_seq(),
            to: id.clone(),
            from: format!("group:{name}"),
            whom: None,
            reply_to: Some(format!("group:{name}")),
            follow: None,
            group: Some(name.into()),
            header: true,
            text: String::new(),
        };
        let ran = async {
            host.accept_wake(&space, &id, &m).await?;
            host.run_accepted(&space, &id).await
        }
        .await;
        match ran {
            // It could not be resumed, or ended just now: another one takes over, once.
            Err(_) if again && session_of(&space, name).is_none_or(|r| r.id != id) => again = false,
            r => return r,
        }
    }
}

async fn wake_or_log(host: Arc<Host>, name: String, bot: String) {
    if let Err(e) = wake(&host, &name, &bot).await {
        paths::log(&format!("bot:{bot} was not woken in group {name}: {e:#}"));
    }
}

/// When `dk serve` starts, before anything is delivered: what sessions were shown before a crash counts as seen.
/// Returns the members that still have to wake.
pub fn recover() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(cfg) = config::load_user() else {
        return out;
    };
    for name in all_names(&cfg).unwrap_or_default() {
        let _files = files();
        let Ok(group) = Group::load(&cfg, &name) else {
            continue;
        };
        let mut state = group.state();
        let entries = group.entries();
        for bot in &group.toml.members {
            let session =
                space::find_bot_space(&cfg, bot).map(|s| (session_of(&s, &name).map(|r| r.id), s));
            if let Ok((Some(id), space)) = session {
                let shown = host::read_log(&space.log_path(&id))
                    .iter()
                    .filter(|e| e["from"] == group.label())
                    .filter_map(|e| e["group_seen"].as_u64())
                    .max();
                if let Some(n) = shown {
                    let _ = set_seen(&group, &mut state, bot, &id, n);
                }
            }
            if group.wakes(&state, &entries, bot).is_some() {
                out.push((name.clone(), bot.clone()));
            }
        }
    }
    out
}

/// Wake those members.
pub async fn wake_all(host: Arc<Host>, list: Vec<(String, String)>) {
    let mut tasks = tokio::task::JoinSet::new();
    for (name, bot) in list {
        while tasks.len() >= 4 {
            tasks.join_next().await;
        }
        tasks.spawn(wake_or_log(host.clone(), name, bot));
    }
    while tasks.join_next().await.is_some() {}
}

// ---------- `dk group` ----------

/// Bots named for a group: they exist, and each is there once.
fn bots(cfg: &UserConfig, asked: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for b in asked {
        let b = b.strip_prefix("bot:").unwrap_or(&b).to_string();
        if b.contains('@') {
            bail!("{b}: members are bots on this machine");
        }
        if b == "all" {
            bail!("a bot called all cannot be in a group: @all is everyone");
        }
        space::find_bot_space(cfg, &b)?;
        if !out.contains(&b) {
            out.push(b);
        }
    }
    Ok(out)
}

pub async fn new(host: &Arc<Host>, ctx: &Ctx, name: &str, members: Vec<String>) -> Result<String> {
    names::check_name("group name", name)?;
    let cfg = config::load_user()?;
    let mut members = bots(&cfg, members)?;
    // A bot that makes one is in it.
    if let Some(id) = ctx.session.as_deref().filter(|s| !s.is_empty()) {
        if let Ok((space, _)) = host.find_session(&cfg, id).await {
            if space.kind == Kind::Bot && !members.contains(&space.name) {
                members.insert(0, space.name);
            }
        }
    }
    if members.is_empty() {
        bail!("name at least one bot for the group");
    }
    let _files = files();
    let dir = cfg.new_in(config::NewIn::Groups)?.join(name);
    if std::fs::symlink_metadata(&dir).is_ok() {
        bail!("{} exists already", dir.display());
    }
    std::fs::create_dir_all(dir.join(".docket"))?;
    let mut group = Group {
        name: name.into(),
        dir,
        toml: GroupToml::default(),
    };
    group.save(&State {
        created: paths::now_rfc3339(),
        created_by: Some(ctx.caller.clone()),
        whom: ctx.whom.clone(),
        members: BTreeMap::new(),
    })?;
    // Last, since it makes the folder a group.
    group.edit(GroupToml {
        members,
        closed: false,
    })?;
    events::changed();
    Ok(group.label())
}

fn summary(cfg: &UserConfig, name: &str) -> Result<Value> {
    let _files = files();
    let group = Group::load(cfg, name)?;
    let state = group.state();
    let last = group
        .entries()
        .pop()
        .map(|e| json!({"n": e.n, "time": e.time, "from": e.from}));
    Ok(
        json!({"name": name, "path": group.dir, "members": group.toml.members, "closed": group.toml.closed,
        "created": state.created, "created_by": state.created_by, "for": state.whom, "last": last}),
    )
}

pub fn ls(all: bool) -> Result<Value> {
    let cfg = config::load_user()?;
    Ok(all_names(&cfg)?
        .iter()
        .map(|n| {
            summary(&cfg, n)
                .unwrap_or_else(|e| json!({"name": n, "closed": false, "error": format!("{e:#}")}))
        })
        .filter(|g| all || g["closed"] == false)
        .collect())
}

/// Every group as `show` has it, closed ones too, for `watch`.
pub fn snapshot(host: &Host, cfg: &UserConfig) -> Vec<Value> {
    all_names(cfg)
        .unwrap_or_default()
        .iter()
        .map(|n| {
            described(host, cfg, n).unwrap_or_else(
                |e| json!({"name": n, "closed": false, "members": [], "error": format!("{e:#}")}),
            )
        })
        .collect()
}

pub fn show(host: &Host, name: &str) -> Result<Value> {
    described(host, &config::load_user()?, name)
}

fn described(host: &Host, cfg: &UserConfig, name: &str) -> Result<Value> {
    let mut v = summary(cfg, name)?;
    let members: Vec<Value> = v["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|b| match space::find_bot_space(cfg, b) {
            Ok(space) => match session_of(&space, name).or_else(|| failed(&space, name)) {
                Some(r) => json!({"name": b, "session": r.id, "state": r.state,
                    "activity": host.activity(&r.id)}),
                None => json!({"name": b, "session": null}),
            },
            Err(e) => json!({"name": b, "session": null, "unavailable": format!("{e:#}")}),
        })
        .collect();
    v["members"] = json!(members);
    Ok(v)
}

pub fn read(name: &str, since: u64) -> Result<Value> {
    let cfg = config::load_user()?;
    let _files = files();
    let mut list = Group::load(&cfg, name)?.entries();
    list.retain(|e| e.n > since);
    Ok(serde_json::to_value(list)?)
}

/// Whom a group was made for, for those who close or delete it.
pub fn whom(name: &str) -> Result<Option<String>> {
    let cfg = config::load_user()?;
    let _files = files();
    Ok(Group::load(&cfg, name)?.state().whom)
}

pub fn add(name: &str, asked: Vec<String>) -> Result<Value> {
    let cfg = config::load_user()?;
    let asked = bots(&cfg, asked)?;
    let _files = files();
    let mut group = Group::load(&cfg, name)?;
    let mut toml = group.toml.clone();
    toml.members.extend(
        asked
            .into_iter()
            .filter(|b| !group.has(b))
            .collect::<Vec<_>>(),
    );
    group.edit(toml)?;
    events::changed();
    Ok(json!(group.toml.members))
}

/// End the sessions of bots for a group. One that asks for it itself ends with them, so that is not waited for.
async fn end_sessions(host: &Arc<Host>, ctx: &Ctx, name: &str, bots: Vec<String>) -> Result<()> {
    let cfg = config::load_user()?;
    let mut tasks = tokio::task::JoinSet::new();
    let mut own = false;
    for bot in bots {
        let Ok(space) = space::find_bot_space(&cfg, &bot) else {
            continue;
        };
        own |= ctx.session.is_some()
            && session_of(&space, name).is_some_and(|r| Some(&r.id) == ctx.session.as_ref());
        let (host, name) = (host.clone(), name.to_string());
        tasks.spawn(async move {
            // After a wake that is starting a session now.
            let lock = member_lock(&name, &bot);
            let _one = lock.lock().await;
            while let Some(r) = session_of(&space, &name) {
                host.stop(&space, &r.id).await?;
            }
            anyhow::Ok(())
        });
    }
    let all = async move {
        let mut failed = None;
        while let Some(r) = tasks.join_next().await {
            if let Ok(Err(e)) = r {
                paths::log(&format!("ending a group session: {e:#}"));
                failed = Some(e);
            }
        }
        failed.map_or(Ok(()), Err)
    };
    if own {
        tokio::spawn(all);
        return Ok(());
    }
    all.await
}

pub async fn drop(host: &Arc<Host>, ctx: &Ctx, name: &str, asked: Vec<String>) -> Result<Value> {
    let cfg = config::load_user()?;
    let asked: Vec<String> = asked
        .iter()
        .map(|b| b.strip_prefix("bot:").unwrap_or(b).to_string())
        .collect();
    let left = {
        let _files = files();
        let mut group = Group::load(&cfg, name)?;
        if let Some(b) = asked.iter().find(|b| !group.has(b)) {
            bail!("bot:{b} is not in group {name}");
        }
        let mut toml = group.toml.clone();
        toml.members.retain(|m| !asked.contains(m));
        group.edit(toml)?;
        group.settle(&asked)?;
        group.toml.members
    };
    end_sessions(host, ctx, name, asked).await?;
    events::changed();
    Ok(json!(left))
}

pub async fn close(host: &Arc<Host>, ctx: &Ctx, name: &str) -> Result<()> {
    let cfg = config::load_user()?;
    let members = {
        let _files = files();
        let mut group = Group::load(&cfg, name)?;
        group.edit(GroupToml {
            closed: true,
            ..group.toml.clone()
        })?;
        group.settle(&group.toml.members)?;
        group.toml.members
    };
    end_sessions(host, ctx, name, members).await?;
    events::changed();
    Ok(())
}

pub fn reopen(name: &str) -> Result<()> {
    let cfg = config::load_user()?;
    let _files = files();
    let mut group = Group::load(&cfg, name)?;
    group.edit(GroupToml {
        closed: false,
        ..group.toml.clone()
    })?;
    events::changed();
    Ok(())
}

pub async fn rm(host: &Arc<Host>, ctx: &Ctx, name: &str) -> Result<()> {
    let cfg = config::load_user()?;
    let members = {
        let _files = files();
        let group = Group::load(&cfg, name)?;
        std::fs::remove_dir_all(&group.dir)
            .with_context(|| format!("deleting {}", group.dir.display()))?;
        group.toml.members
    };
    end_sessions(host, ctx, name, members)
        .await
        .map_err(|e| anyhow!("group {name} is deleted, but a session of it did not end: {e:#}"))?;
    events::changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_mention_is_a_whole_name_outside_code() {
        for (text, want) in [
            ("@backend look", vec!["backend"]),
            ("Look, @backend.", vec!["backend"]),
            ("(@backend), @frontend: go", vec!["backend", "frontend"]),
            ("@backend @backend", vec!["backend"]),
            ("@Backend's turn", vec!["backend"]),
            (
                "@bot:backend and @user:felix",
                vec!["bot:backend", "user:felix"],
            ),
            ("@backend-two", vec!["backend-two"]),
            ("mail me@backend.io", vec![]),
            ("npm i @backend/cli", vec![]),
            ("`@backend` and ``a ` @backend``", vec![]),
            ("a ` alone, @backend", vec!["backend"]),
            ("```\n@backend\n```\n@frontend", vec!["frontend"]),
            ("~~~py\n@backend\n", vec![]),
            ("@ nobody", vec![]),
            ("\u{e9}@backend", vec![]),
        ] {
            assert_eq!(tags(text), want, "{text}");
        }
    }

    #[test]
    fn who_is_mentioned_depends_on_who_writes() {
        let (members, known) = (strings(&["backend", "felix"]), strings(&["felix", "anna"]));
        let m = |text, from| mentions(text, from, &members, &known);
        assert_eq!(m("@all go", "user:felix").bots, ["backend", "felix"]);
        let all = m("@all go", "bot:backend");
        assert_eq!((all.bots.len(), all.notes.len()), (0, 1));
        // A member before a person of the same name.
        let same = m("@felix", "user:anna");
        assert_eq!((same.bots, same.people), (strings(&["felix"]), vec![]));
        assert_eq!(m("@user:felix", "bot:backend").people, ["felix"]);
        assert_eq!(
            m("@backend @anna", "bot:backend").bots,
            Vec::<String>::new()
        );
        assert_eq!(
            m("@who", "user:anna").notes,
            ["@who is nobody in this group"]
        );
    }

    #[test]
    fn too_much_is_cut_to_the_newest() {
        let group = Group {
            name: "g".into(),
            dir: "/g".into(),
            toml: GroupToml::default(),
        };
        let entry = |n: u64, text: &str| Entry {
            n,
            time: String::new(),
            from: "user:felix".into(),
            whom: None,
            session: None,
            wakes: vec![],
            text: text.into(),
        };
        let many: Vec<Entry> = (1..=60).map(|n| entry(n, "x")).collect();
        let text = render(&group, &many.iter().collect::<Vec<_>>(), "b");
        assert!(text.starts_with("[docket: 10 earlier entries are left out; dk group read g --since 0 has them]\n\n#11 "), "{text}");
        let long = [entry(1, "a"), entry(2, &"y".repeat(MOST_CHARS + 1))];
        let text = render(&group, &long.iter().collect::<Vec<_>>(), "b");
        assert!(
            text.contains("1 earlier") && text.contains("#2 "),
            "{}",
            &text[..200]
        );
    }
}
