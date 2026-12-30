//! Wake-ups (docs/specs/triggers.md, "Wake-ups"): a message a session asks docket to send to itself once, at a time or
//! when a command has ended.
//!
//! `.docket/wakes.json` of a space holds its wake-ups until their messages are accepted. `dk serve` keeps the same list
//! in memory, with the commands it runs for them; only it touches the file.

use crate::host::{self, Host};
use crate::messages::{self, Draft, Message, Sender};
use crate::people::Asker;
use crate::protocol::Ctx;
use crate::space::{self, SessionRecord, Space};
use crate::{config, paths, setup};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::time::Instant;

/// How long a command may run.
const COMMAND_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);
/// What a message has of a command's output.
const TAIL_LINES: usize = 20;
const TAIL_CHARS: usize = 4000;
const LOST: &str = "The command was lost when docket restarted; run it again if you still need it.";

/// A wake-up, as `wakes.json` has it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Wake {
    /// Its message has the same ID, so that one accepted just before a crash is not sent again.
    id: String,
    /// The session's ID, or `bot:<name>` for a bot's main session.
    to: String,
    /// When it was asked for, as the message says it.
    asked: String,
    /// Whom the turn was for that asked for it: a person's name.
    #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
    whom: Option<String>,
    text: String,
    /// The time it is for (RFC 3339), or the command it waits for.
    #[serde(default, with = "rfc3339", skip_serializing_if = "Option::is_none")]
    at: Option<DateTime<Local>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
    /// The command's process group and its start time, so that a later `dk serve` can end it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process: Option<(u32, String)>,
    /// What became of the command, as the message says it, once it has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
}

mod rfc3339 {
    use super::*;

    pub fn serialize<S: serde::Serializer>(
        t: &Option<DateTime<Local>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        t.map(|t| t.to_rfc3339()).serialize(s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Option<DateTime<Local>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|t| DateTime::parse_from_rfc3339(&t).map(|t| t.with_timezone(&Local)))
            .transpose()
            .map_err(serde::de::Error::custom)
    }
}

impl Wake {
    fn is_due(&self) -> bool {
        self.ended.is_some() || self.at.is_some_and(|t| t <= Local::now())
    }

    fn message(&self) -> Message {
        let mut text = self.text.clone();
        if let Some(e) = &self.ended {
            text = format!("{text}\n{e}");
        }
        let draft = Draft {
            sender: Sender::Wake {
                asked: self.asked.clone(),
            },
            text,
            reply_to: None,
            follow: false,
            whom: self.whom.clone(),
        };
        Message {
            id: self.id.clone(),
            ..draft.to(&self.to, false)
        }
    }
}

struct Entry {
    space: Space,
    wake: Wake,
    /// Read from the file: an earlier `dk serve` may have sent its message already.
    from_disk: bool,
    /// Its message is being sent.
    sending: bool,
    /// Not before then, after it could not be sent.
    retry: Option<Instant>,
}

static WAKES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// `dk serve` is stopping: a command that ends now was ended by it.
static STOPPING: AtomicBool = AtomicBool::new(false);

fn list() -> MutexGuard<'static, Vec<Entry>> {
    WAKES.lock().unwrap_or_else(|e| e.into_inner())
}

fn file(space: &Space) -> PathBuf {
    space.docket_dir().join("wakes.json")
}

/// Write a space's wake-ups. A folder that is gone is not made again: they are then only in memory.
fn save(all: &[Entry], space: &Space) -> Result<()> {
    if space::gone(&space.dir) {
        return Ok(());
    }
    let path = file(space);
    let own: Vec<&Wake> = all
        .iter()
        .filter(|e| e.space.dir == space.dir)
        .map(|e| &e.wake)
        .collect();
    if own.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    paths::write_atomic(&path, &serde_json::to_string_pretty(&own)?)
        .with_context(|| format!("writing {}", path.display()))
}

fn save_or_log(all: &[Entry], space: &Space) {
    if let Err(e) = save(all, space) {
        paths::log(&format!("{e:#}"));
    }
}

/// Take in the wake-ups in a space's file that are not in memory: those an earlier `dk serve` left. Their commands are
/// lost, and ended when they still run.
fn adopt(all: &mut Vec<Entry>, space: &Space) {
    let path = file(space);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let found: Vec<Wake> = match serde_json::from_str(&text) {
        Ok(l) => l,
        Err(e) => return paths::log(&format!("cannot read {}: {e}", path.display())),
    };
    let mut lost = false;
    for mut wake in found {
        if all.iter().any(|e| e.wake.id == wake.id) {
            continue;
        }
        if let Some((pgid, start)) = wake.process.take() {
            if setup::start_time(pgid).is_some_and(|s| s == start) {
                tokio::spawn(setup::end_group(pgid));
            }
        }
        if wake.after.is_some() && wake.ended.is_none() {
            wake.ended = Some(LOST.into());
            lost = true;
        }
        all.push(Entry {
            space: space.clone(),
            wake,
            from_disk: true,
            sending: false,
            retry: None,
        });
    }
    if lost {
        save_or_log(all, space);
    }
}

/// The session a request comes from, and the address it is woken at.
async fn caller(host: &Arc<Host>, ctx: &Ctx) -> Result<Option<(Space, SessionRecord, String)>> {
    let Some(id) = ctx.session.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match host.find_session(&config::load_user()?, id).await {
        Ok((space, record)) if record.id == id => {
            let to = match space.main_session().as_deref() == Some(id) {
                true => space.label(),
                false => id.to_string(),
            };
            Ok(Some((space, record, to)))
        }
        _ => bail!("DOCKET_SESSION names no session: {id}"),
    }
}

/// `dk wake`: returns the wake-up's ID and, unless it waits for a command, its time.
pub async fn add(
    host: &Arc<Host>,
    ctx: &Ctx,
    r#in: Option<String>,
    at: Option<String>,
    after: Option<String>,
    text: String,
) -> Result<Value> {
    if text.trim().is_empty() {
        bail!("nothing to say when it wakes; add a text");
    }
    let now = Local::now();
    let at = match (r#in, at, &after) {
        (Some(d), None, None) => Some(time_in(&d, now)?),
        (None, Some(t), None) => Some(time_at(&t, now)?),
        (None, None, Some(c)) if c.trim().is_empty() => bail!("--after needs a command"),
        (None, None, Some(_)) => None,
        _ => bail!("say when, with one of --in, --at and --after"),
    };
    let Some((space, record, to)) = caller(host, ctx).await? else {
        bail!("dk wake wakes the session it is run in; run it in one");
    };
    if messages::refuses(&record.state) {
        return Err(cannot_wake(&record));
    }
    let id = crate::names::new_id();
    let mut wake = Wake {
        id: id.clone(),
        to: to.clone(),
        asked: now.format("%Y-%m-%dT%H:%M%:z").to_string(),
        whom: ctx.whom.clone(),
        text,
        at,
        after,
        process: None,
        ended: None,
    };
    let running = match &wake.after {
        Some(command) => {
            let r = Running::start(command, &ctx.cwd, &host::session_env(&space, &record))?;
            wake.process = Some((r.pgid, setup::start_time(r.pgid).unwrap_or_default()));
            Some(r)
        }
        None => None,
    };
    {
        let mut all = list();
        adopt(&mut all, &space);
        all.push(Entry {
            space: space.clone(),
            wake,
            from_disk: false,
            sending: false,
            retry: None,
        });
        if let Err(e) = save(&all, &space) {
            all.retain(|e| e.wake.id != id);
            if let Some(r) = running {
                tokio::spawn(setup::end_group(r.pgid));
            }
            return Err(e);
        }
    }
    if let Some(r) = running {
        let id = id.clone();
        tokio::spawn(async move {
            let said = r.wait(COMMAND_LIMIT).await;
            if !STOPPING.load(Ordering::SeqCst) {
                command_ended(&id, said);
            }
        });
    }
    // The session may have ended meanwhile, before it had this one to drop.
    if to == record.id {
        let (_, now) = host.find_session(&config::load_user()?, &record.id).await?;
        if messages::refuses(&now.state) {
            drop_session(&space, &record.id);
            return Err(cannot_wake(&now));
        }
    }
    CHANGED.notify_one();
    Ok(json!({"id": id, "at": at.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())}))
}

fn cannot_wake(r: &SessionRecord) -> anyhow::Error {
    anyhow!(
        "session {} is {} and cannot be woken",
        host::handle_of(&r.id),
        r.state
    )
}

fn command_ended(id: &str, said: String) {
    let mut all = list();
    // Not there any more when it was removed, which also ended the command.
    if let Some(e) = all.iter_mut().find(|e| e.wake.id == id) {
        e.wake.process = None;
        e.wake.ended = Some(said);
        let space = e.space.clone();
        save_or_log(&all, &space);
        CHANGED.notify_one();
    }
}

/// `dk wake ls`: the calling session's own, or every one outside a session.
pub async fn ls(host: &Arc<Host>, ctx: &Ctx) -> Result<Value> {
    let own = caller(host, ctx).await?.map(|(_, _, to)| to);
    let all = list();
    let mut found: Vec<&Wake> = all
        .iter()
        .map(|e| &e.wake)
        .filter(|w| own.as_ref().is_none_or(|o| *o == w.to))
        .collect();
    // By time, and those that wait for a command last.
    found.sort_by_key(|w| (w.at.is_none(), w.at));
    Ok(json!(found
        .iter()
        .map(|w| {
            let at = w.at.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string());
            json!({"id": w.id, "to": w.to, "asked": w.asked, "for": w.whom, "at": at, "after": w.after, "text": w.text})
        })
        .collect::<Vec<_>>()))
}

/// `dk wake rm`: one of the calling session's own, or any outside a session.
pub async fn rm(host: &Arc<Host>, ctx: &Ctx, id: &str) -> Result<()> {
    let own = caller(host, ctx).await?.map(|(_, _, to)| to);
    let n = drop_where(|e| {
        e.wake.id == id && !e.sending && own.as_ref().is_none_or(|o| *o == e.wake.to)
    });
    if n == 0 {
        bail!("no wake-up {id}");
    }
    Ok(())
}

/// A session takes no messages any more: its wake-ups are dropped. Those of a bot's main session are the bot's.
pub fn drop_session(space: &Space, id: &str) {
    drop_where(|e| e.space.dir == space.dir && e.wake.to == id);
}

/// A bot was removed.
pub fn drop_space(space: &Space) {
    drop_where(|e| e.space.dir == space.dir);
}

/// Remove wake-ups and end their commands; returns how many there were.
fn drop_where(f: impl Fn(&Entry) -> bool) -> usize {
    let mut all = list();
    let (gone, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut *all).into_iter().partition(f);
    *all = kept;
    for e in &gone {
        save_or_log(&all, &e.space);
        if let Some((pgid, _)) = e.wake.process {
            tokio::spawn(setup::end_group(pgid));
        }
    }
    gone.len()
}

/// Send each wake-up when it is due, for as long as `dk serve` runs. The clock is read again and again, since a long
/// timer does not count the time a laptop slept.
pub async fn run(host: Arc<Host>) {
    let mut look: Option<Instant> = None;
    loop {
        // Spaces that were not there when `dk serve` started bring theirs along.
        if look.is_none_or(|t| t <= Instant::now()) {
            if let Ok(cfg) = config::load_user() {
                for s in space::all_spaces(&cfg) {
                    adopt(&mut list(), &s);
                }
            }
            look = Some(Instant::now() + paths::timeout(60));
        }
        let mut next = Duration::from_secs(20);
        let mut due = Vec::new();
        for e in list().iter_mut().filter(|e| !e.sending) {
            if e.retry.is_some_and(|t| t > Instant::now()) {
                continue;
            }
            if e.wake.is_due() {
                e.sending = true;
                due.push((e.space.clone(), e.wake.clone(), e.from_disk));
            } else if let Some(t) = e.wake.at {
                next = next.min((t - Local::now()).to_std().unwrap_or_default());
            }
        }
        for (space, wake, from_disk) in due {
            tokio::spawn(send(host.clone(), space, wake, from_disk));
        }
        tokio::select! {
            _ = tokio::time::sleep(next) => {}
            _ = CHANGED.notified() => {}
        }
    }
}

async fn send(host: Arc<Host>, space: Space, wake: Wake, from_disk: bool) {
    let accepted = async {
        if from_disk && is_accepted(&space, &wake) {
            return Ok(());
        }
        match wake.to.strip_prefix("bot:") {
            // Only while the bot is available.
            Some(name) => {
                let bot = space::find_bot_space(&config::load_user()?, name)?;
                host.accept_for_bot(&bot, &wake.message()).await
            }
            None => {
                host.accept_for_session(&space, &wake.to, &wake.message())
                    .await
            }
        }
    }
    .await;
    if let Err(e) = accepted {
        let mut all = list();
        if let Some(entry) = all.iter_mut().find(|x| x.wake.id == wake.id) {
            if entry.retry.is_none() {
                paths::log(&format!("a wake-up waits for {}: {e:#}", wake.to));
            }
            entry.sending = false;
            entry.retry = Some(Instant::now() + paths::timeout(60));
        }
        return;
    }
    // Accepted, so the message waits in its queue whatever happens now.
    {
        let mut all = list();
        all.retain(|e| e.wake.id != wake.id);
        save_or_log(&all, &space);
    }
    let ran = match wake.to.starts_with("bot:") {
        true => {
            let who = Asker::new(space.label(), wake.whom.clone());
            host.ensure_main(&space, &who).await.map(|_| ())
        }
        false => host.run_accepted(&space, &wake.to).await,
    };
    if let Err(e) = ran {
        paths::log(&format!("messages wait for {}: {e:#}", wake.to));
    }
}

/// Whether an earlier `dk serve` had the message accepted before it died: it waits in its queue, or is in a log.
fn is_accepted(space: &Space, wake: &Wake) -> bool {
    let queue = match wake.to.starts_with("bot:") {
        true => messages::bot_queue(space),
        false => messages::session_queue(space, &wake.to),
    };
    messages::waiting(&queue).iter().any(|m| m.id == wake.id)
        || space.records().iter().any(|r| {
            host::read_log(&space.log_path(&r.id))
                .iter()
                .any(|e| e["message_id"] == wake.id.as_str())
        })
}

/// When `dk serve` stops: end every command. The next one says that they were lost.
pub async fn end_all() {
    STOPPING.store(true, Ordering::SeqCst);
    let groups: Vec<u32> = list()
        .iter()
        .filter_map(|e| e.wake.process.as_ref().map(|p| p.0))
        .collect();
    let ends: Vec<_> = groups
        .into_iter()
        .map(|g| tokio::spawn(setup::end_group(g)))
        .collect();
    for e in ends {
        let _ = e.await;
    }
}

// ---------- commands ----------

/// A command that runs, and the end of what it prints.
struct Running {
    child: tokio::process::Child,
    pgid: u32,
    output: tokio::task::JoinHandle<()>,
    tail: Arc<Mutex<VecDeque<u8>>>,
}

impl Running {
    fn start(command: &str, cwd: &Path, env: &[(String, String)]) -> Result<Running> {
        let (out, w) = std::io::pipe()?;
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(command)
            .current_dir(cwd)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(w.try_clone()?)
            .stderr(w)
            .process_group(0);
        let child = cmd
            .spawn()
            .with_context(|| format!("starting the command in {}", cwd.display()))?;
        // It holds the writing end, which would keep the output from ending.
        drop(cmd);
        let mut out = tokio::net::unix::pipe::Receiver::from_owned_fd(out.into())?;
        let tail: Arc<Mutex<VecDeque<u8>>> = Arc::default();
        let kept = tail.clone();
        let output = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            // More than any 4,000 characters take, and room for what is left out of them.
            const KEEP: usize = 64 * 1024;
            let mut buf = vec![0u8; 16 * 1024];
            while let Ok(n @ 1..) = out.read(&mut buf).await {
                let mut t = kept.lock().unwrap();
                t.extend(&buf[..n]);
                let extra = t.len().saturating_sub(KEEP);
                t.drain(..extra);
            }
        });
        Ok(Running {
            pgid: child.id().unwrap_or(0),
            child,
            output,
            tail,
        })
    }

    /// Wait for the command to end, and end it after `limit`. Returns what the message says of it.
    async fn wait(mut self, limit: Duration) -> String {
        use std::os::unix::process::ExitStatusExt;
        let what = match tokio::time::timeout(limit, self.child.wait()).await {
            Err(_) => "was ended after 24 hours".to_string(),
            Ok(Err(e)) => format!("failed: {e}"),
            Ok(Ok(s)) => match (s.code(), s.signal()) {
                (Some(c), _) => format!("exited with {c}"),
                (None, s) => format!("was ended by signal {}", s.unwrap_or(0)),
            },
        };
        // The command itself, or what it left behind.
        let end = setup::end_group(self.pgid);
        // The child is waited for beside it: until then its group still counts as there.
        let _ = tokio::join!(end, self.child.wait());
        let _ = tokio::time::timeout(Duration::from_secs(1), self.output).await;
        let bytes: Vec<u8> = self.tail.lock().unwrap().iter().copied().collect();
        match end_of(&String::from_utf8_lossy(&bytes)) {
            t if t.is_empty() => format!("The command {what}. It printed nothing."),
            t => format!("The command {what}. The end of its output:\n{t}"),
        }
    }
}

/// The end of a command's output as a message has it: without colours and other control characters.
fn end_of(output: &str) -> String {
    let mut plain = String::new();
    let mut chars = output.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // `ESC [ … <letter>` sets colours or moves the cursor.
            if chars.next_if_eq(&'[').is_some() {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else if matches!(c, '\n' | '\t') || !c.is_control() {
            plain.push(c);
        }
    }
    let lines: Vec<&str> = plain.trim_end().lines().collect();
    let text = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    let extra = text.chars().count().saturating_sub(TAIL_CHARS);
    text.chars().skip(extra).collect()
}

// ---------- times ----------

/// `90s`, `30m`, `2h` or `3d` from now.
fn time_in(s: &str, now: DateTime<Local>) -> Result<DateTime<Local>> {
    let bad = || anyhow!("{s:?} is no duration; write it as 90s, 30m, 2h or 3d");
    let unit = match s.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 60 * 60,
        Some('d') => 24 * 60 * 60,
        _ => return Err(bad()),
    };
    let digits = &s[..s.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let n: i64 = digits.parse().map_err(|_| bad())?;
    if n == 0 {
        return Err(bad());
    }
    n.checked_mul(unit)
        .and_then(chrono::Duration::try_seconds)
        .and_then(|d| now.checked_add_signed(d))
        .ok_or_else(bad)
}

/// `17:30`, the next one, or `2026-12-31 08:00`, on this machine's clock.
fn time_at<Tz: TimeZone>(s: &str, now: DateTime<Tz>) -> Result<DateTime<Tz>> {
    let tz = now.timezone();
    // A time that comes twice as the clocks change is its first one; one that does not exist is right after the gap.
    let on_clock = |t: NaiveDateTime| {
        (0..=180).find_map(|m| {
            tz.from_local_datetime(&(t + chrono::Duration::minutes(m)))
                .earliest()
        })
    };
    let s = s.trim();
    if let Ok(t) = NaiveTime::parse_from_str(s, "%H:%M") {
        let today = now.date_naive();
        return [Some(today), today.succ_opt()]
            .into_iter()
            .flatten()
            .filter_map(|d| on_clock(d.and_time(t)))
            .find(|t| *t > now)
            .ok_or_else(|| anyhow!("there is no {s} soon"));
    }
    let t = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M"))
        .map_err(|_| anyhow!("{s:?} is no time; write it as 17:30 or \"2026-12-31 08:00\""))?;
    match on_clock(t) {
        Some(t) if t > now => Ok(t),
        _ => bail!("{s} has passed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Timelike};

    #[test]
    fn durations() {
        let now = Local::now();
        let secs = |s: &str| (time_in(s, now).unwrap() - now).num_seconds();
        assert_eq!(secs("90s"), 90);
        assert_eq!(secs("30m"), 1800);
        assert_eq!(secs("2h"), 7200);
        assert_eq!(secs("3d"), 259_200);
        for bad in [
            "",
            "s",
            "30",
            "0m",
            "-5m",
            "+5m",
            "1h30m",
            "5 m",
            "5é",
            "99999999999999999999d",
            "9223372036854775807s",
        ] {
            assert!(time_in(bad, now).is_err(), "{bad}");
        }
    }

    #[test]
    fn times() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        let now = tz.with_ymd_and_hms(2026, 12, 30, 14, 2, 30).unwrap();
        let at = |s: &str| time_at(s, now).map(|t| t.to_rfc3339());
        assert_eq!(at("17:30").unwrap(), "2026-12-30T17:30:00+01:00");
        assert_eq!(at("14:02").unwrap(), "2026-12-31T14:02:00+01:00");
        assert_eq!(at("2026-12-31 08:00").unwrap(), "2026-12-31T08:00:00+01:00");
        assert_eq!(at("2027-01-02T08:00").unwrap(), "2027-01-02T08:00:00+01:00");
        let e = at("2026-12-30 14:02").unwrap_err().to_string();
        assert_eq!(e, "2026-12-30 14:02 has passed");
        for bad in ["", "25:00", "tomorrow", "2026-02-30 08:00"] {
            assert!(at(bad).unwrap_err().to_string().contains("is no time"));
        }
        assert_eq!(now.second(), 30);
    }

    #[test]
    fn the_end_of_an_output() {
        assert_eq!(end_of("\n  \n"), "");
        assert_eq!(end_of("\u{1b}[1;32mok\u{1b}[0m\r\n\u{7}done\n"), "ok\ndone");
        let many: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let got = end_of(&many);
        assert!(got.starts_with("11\n") && got.ends_with("\n30"), "{got}");
        assert_eq!(end_of(&"é".repeat(5000)), "é".repeat(4000));
    }

    #[tokio::test]
    async fn a_command_past_its_limit_is_ended_with_what_it_started() {
        let tmp = tempfile::tempdir().unwrap();
        let r = Running::start("echo begun; sleep 60 & sleep 60", tmp.path(), &[]).unwrap();
        let pgid = r.pgid;
        let said = r.wait(Duration::from_millis(500)).await;
        assert_eq!(
            said,
            "The command was ended after 24 hours. The end of its output:\nbegun"
        );
        assert_ne!(unsafe { libc::kill(-(pgid as i32), 0) }, 0);
    }

    #[tokio::test]
    async fn what_a_command_leaves_behind_does_not_hold_the_message_up() {
        let tmp = tempfile::tempdir().unwrap();
        let r = Running::start("sleep 60 & exit 3", tmp.path(), &[]).unwrap();
        let said = tokio::time::timeout(Duration::from_secs(20), r.wait(COMMAND_LIMIT)).await;
        assert_eq!(
            said.unwrap(),
            "The command exited with 3. It printed nothing."
        );
    }
}
