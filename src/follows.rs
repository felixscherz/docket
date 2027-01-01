//! Following a turn on another machine (docs/specs/machines.md, "Following across machines").
//!
//! The machine that asks notes the follow and sends its ID along. The other one leaves each notice in a file until the
//! machine that asked, which dialled the link, has taken it. So no link is needed the other way, and nothing but the
//! notices that were asked for is delivered.

use crate::host::Host;
use crate::messages::{self, Draft, Message};
use crate::people::Asker;
use crate::{config, paths, space, wakes};
use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::watch;

/// How many of each are kept for a machine; the oldest go first.
const MOST: usize = 1000;
/// What a notice may say, in characters.
const LONGEST: usize = 1000;

/// A turn on another machine that somebody here follows.
#[derive(Serialize, Deserialize, Clone)]
struct Follow {
    id: String,
    /// The session's ID, or `bot:<name>`.
    to: String,
    #[serde(rename = "for", default)]
    whom: Option<String>,
}

/// A notice for a follower on another machine, until that machine has taken it.
#[derive(Serialize, Deserialize, Clone)]
struct Left {
    /// The ID of the message it becomes there, so that it arrives once.
    id: String,
    follow: String,
    text: String,
    /// Whether no other comes after it.
    last: bool,
}

/// Held while one of the files is read or written.
static FILES: Mutex<()> = Mutex::new(());

fn asked(machine: &str) -> PathBuf {
    paths::state_dir()
        .join("follows")
        .join(format!("{machine}.json"))
}

fn left(machine: &str) -> PathBuf {
    paths::state_dir()
        .join("notices")
        .join(format!("{machine}.json"))
}

fn load<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn edit<T: Serialize + DeserializeOwned>(path: &Path, f: impl FnOnce(&mut Vec<T>)) -> Result<()> {
    let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load(path);
    f(&mut all);
    let over = all.len().saturating_sub(MOST);
    all.drain(..over);
    if all.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    paths::write_atomic(path, &serde_json::to_string(&all)?)
        .with_context(|| format!("writing {}", path.display()))
}

fn or_log(r: Result<()>) {
    if let Err(e) = r {
        paths::log(&format!("{e:#}"));
    }
}

// ---------- the machine that asks ----------

/// Note a follow before the request that asks for it is sent; returns its ID.
pub fn ask(machine: &str, to: &str, whom: Option<String>) -> Result<String> {
    let id = crate::names::new_id();
    let f = Follow {
        id: id.clone(),
        to: to.to_string(),
        whom,
    };
    edit(&asked(machine), |all| all.push(f))?;
    Ok(id)
}

/// The request did not run, or the last notice came.
pub fn forget(machine: &str, id: &str) {
    or_log(edit(&asked(machine), |all: &mut Vec<Follow>| {
        all.retain(|f| f.id != id)
    }));
}

/// A machine is not linked from here any more.
pub fn forget_machine(machine: &str) {
    let _ = std::fs::remove_file(asked(machine));
}

/// Take the notices a linked machine has, now and as they come, for as long as `s` lasts.
pub async fn collect(
    host: &Arc<Host>,
    machine: &str,
    s: impl AsyncRead + AsyncWrite,
    request: &str,
) -> Result<()> {
    let (r, mut w) = tokio::io::split(s);
    let (mut lines, mut w) = (BufReader::new(Box::pin(r)).lines(), Box::pin(&mut w));
    w.write_all(format!("{request}\n").as_bytes()).await?;
    w.flush().await?;
    while let Some(l) = lines.next_line().await? {
        let n: Left = serde_json::from_str(&l).with_context(|| l.clone())?;
        if let Err(e) = deliver(host, machine, &n).await {
            paths::log(&format!(
                "a notice from {machine} was dropped: {e:#}\n  {}",
                n.text
            ));
        }
        if n.last {
            forget(machine, &n.follow);
        }
        w.write_all(format!("{}\n", json!({"got": n.id})).as_bytes())
            .await?;
        w.flush().await?;
    }
    Ok(())
}

async fn deliver(host: &Arc<Host>, machine: &str, n: &Left) -> Result<()> {
    let found = {
        let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
        load::<Follow>(&asked(machine))
            .into_iter()
            .find(|f| f.id == n.follow)
    };
    let f = found.context("nobody here follows that")?;
    let text = messages::one_line(&n.text).chars().take(LONGEST).collect();
    let m = Message {
        id: n.id.clone(),
        ..Draft::from_docket(text, f.whom.clone()).to(&f.to, false)
    };
    let cfg = config::load_user()?;
    let bot = f.to.strip_prefix("bot:");
    let space = match bot {
        Some(name) => space::find_bot_space(&cfg, name)?,
        None => host.find_session(&cfg, &f.to).await?.0,
    };
    // Taken before, when the link or `dk serve` ended just before the other machine heard so.
    if wakes::is_accepted(&space, &f.to, &n.id) {
        return Ok(());
    }
    match bot {
        Some(_) => host.accept_for_bot(&space, &m).await?,
        None => host.accept_for_session(&space, &f.to, &m).await?,
    }
    // Starting a session can take long, and the next notice may be for another one.
    let host = host.clone();
    tokio::spawn(async move {
        let ran = if f.to.starts_with("bot:") {
            let who = Asker::new(space.label(), f.whom);
            host.ensure_main(&space, &who).await.map(|_| ())
        } else {
            host.run_accepted(&space, &f.to).await
        };
        if let Err(e) = ran {
            paths::log(&format!("messages wait for {}: {e:#}", f.to));
        }
    });
    Ok(())
}

// ---------- the machine where the turn runs ----------

/// A follower on another machine, as a message keeps it: `<address>@<machine>/<follow>`.
pub fn follower(address: &str, follow: &str) -> String {
    format!("{address}/{follow}")
}

/// A follower without the ID of its follow.
pub fn shown(follower: &str) -> &str {
    follower.split_once('/').map_or(follower, |(a, _)| a)
}

pub fn is_remote(follower: &str) -> bool {
    follower.contains('/')
}

fn news() -> &'static watch::Sender<()> {
    static NEWS: OnceLock<watch::Sender<()>> = OnceLock::new();
    NEWS.get_or_init(|| watch::channel(()).0)
}

/// Leave a notice for a follower on another machine.
pub fn leave(follower: &str, text: &str, last: bool) -> Result<()> {
    let (address, follow) = follower
        .split_once('/')
        .context("not a follower elsewhere")?;
    let (_, machine) = address.rsplit_once('@').context("it names no machine")?;
    let n = Left {
        id: crate::names::new_id(),
        follow: follow.to_string(),
        text: text.to_string(),
        last,
    };
    edit(&left(machine), |all| all.push(n))?;
    news().send_replace(());
    Ok(())
}

/// A machine's name was freed: what was left for it is nobody's.
pub fn drop_left(machine: &str) {
    let _ = std::fs::remove_file(left(machine));
}

/// Answer `notices`: each notice left for that machine, until it says that it has it.
pub async fn hand_over(
    machine: &str,
    mut lines: tokio::io::Lines<impl AsyncBufReadExt + Unpin>,
    mut w: impl AsyncWrite + Unpin,
) -> Result<()> {
    let mut rx = news().subscribe();
    let mut sent = HashSet::new();
    loop {
        rx.borrow_and_update();
        let waiting: Vec<Left> = {
            let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
            load(&left(machine))
        };
        for n in waiting {
            if sent.insert(n.id.clone()) {
                let l = serde_json::to_string(&n)?;
                w.write_all(format!("{l}\n").as_bytes()).await?;
                w.flush().await?;
            }
        }
        tokio::select! {
            l = lines.next_line() => {
                let Some(l) = l? else { return Ok(()) };
                let v: Value = serde_json::from_str(&l)?;
                let got = v["got"].as_str().unwrap_or("");
                edit(&left(machine), |all: &mut Vec<Left>| all.retain(|n| n.id != got))?;
            }
            r = rx.changed() => r?,
        }
    }
}
