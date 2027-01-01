//! Links to the dockets on other machines (docs/specs/machines.md): dialling them, passing requests to them, and
//! watching them.
//!
//! A link is a command that speaks on stdio, mostly `ssh <host> dk __link`, whose far end joins its `dk serve`. Each
//! side first writes a hello line; from then on the link carries streams, each one connection as on the socket.

use crate::config::{self, MachineConfig, Machines};
use crate::host::Host;
use crate::paths;
use crate::people;
use crate::protocol::{self, Ctx, RemoteSender, Request};
use anyhow::{anyhow, bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::Poll;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc, oneshot, Notify};
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};

/// Changes with every change to requests, replies or snapshots that an older docket would misread.
pub const LINK_VERSION: u32 = 5;
const HELLO: &str = "docket-link ";
/// What a shell may print before the hello.
const NOISE: usize = 64 * 1024;

/// The first line each side of a link writes.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Hello {
    pub name: String,
    /// Chosen once per instance.
    pub id: String,
    pub version: u32,
    pub build: String,
    pub development: bool,
    /// The person the machine that was dialled takes the other for (docs/specs/identities.md).
    #[serde(default)]
    pub you: Option<String>,
    /// Whether it has people besides its owner.
    #[serde(default)]
    pub shared: bool,
}

impl Hello {
    fn ours() -> Result<Hello> {
        Ok(Hello {
            name: my_name(),
            id: my_id()?,
            version: LINK_VERSION,
            build: crate::BUILD.into(),
            development: crate::instance::current().dev.is_some(),
            you: None,
            shared: people::shared(),
        })
    }

    fn line(&self) -> Result<String> {
        Ok(format!("{HELLO}{}\n", serde_json::to_string(self)?))
    }

    /// Why this machine does not link to the one that sent this, whichever of the two dialled.
    fn refused(&self) -> Option<String> {
        let name = &self.name;
        if my_id().is_ok_and(|id| id == self.id) {
            return Some("that is this machine".into());
        }
        if self.version != LINK_VERSION {
            let old = if self.version < LINK_VERSION {
                name.clone()
            } else {
                my_name()
            };
            return Some(format!(
                "{name} has link version {}, this docket {LINK_VERSION}; update docket on {old}",
                self.version
            ));
        }
        if self.development != crate::instance::current().dev.is_some() {
            return Some("a development docket and an installed one do not link".into());
        }
        if *name == my_name() {
            return Some(format!(
                "this machine is called {name} too; give one of them another name with dk machine name"
            ));
        }
        None
    }
}

/// This machine's name: `[machine] name`, else made from the host name.
pub fn my_name() -> String {
    let set = config::load_user().ok().and_then(|c| c.machine.name);
    if let Some(n) = set.filter(|n| check_name(n).is_ok()) {
        return n;
    }
    let mut buf = [0u8; 256];
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } == 0;
    let host = if ok {
        let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
        String::from_utf8_lossy(&buf[..end]).to_string()
    } else {
        String::new()
    };
    let name = crate::names::slug(host.split('.').next().unwrap_or(""));
    if check_name(&name).is_ok() {
        name
    } else {
        "docket".into()
    }
}

/// A machine's name follows the rule for bots' names; `all` means every machine.
pub fn check_name(name: &str) -> Result<()> {
    crate::names::check_name("machine name", name)?;
    if name == "all" {
        bail!("a machine cannot be called all");
    }
    Ok(())
}

fn folder() -> PathBuf {
    paths::state_dir().join("machines")
}

fn my_id() -> Result<String> {
    static ID: OnceLock<String> = OnceLock::new();
    if let Some(id) = ID.get() {
        return Ok(id.clone());
    }
    let path = paths::state_dir().join("machine-id");
    let id = match std::fs::read_to_string(&path) {
        Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            let id = crate::names::new_id();
            paths::write_atomic(&path, &format!("{id}\n"))
                .with_context(|| format!("writing {}", path.display()))?;
            id
        }
    };
    Ok(ID.get_or_init(|| id).clone())
}

// ---------- what is known of the others ----------

type Stream = yamux::Stream;
type Opener = mpsc::Sender<oneshot::Sender<Stream>>;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Connecting,
    Connected,
    Away,
}

/// A machine in `[machines]`.
struct Machine {
    entry: MachineConfig,
    state: State,
    since: String,
    reason: Option<String>,
    build: Option<String>,
    opener: Option<Opener>,
    snapshot: Option<Value>,
    /// Who I am there, and whether others are too; kept while it is away.
    you: Option<String>,
    shared: bool,
    /// When the snapshot was taken, once the machine is away.
    as_of: Option<String>,
    task: Option<tokio::task::AbortHandle>,
}

struct Known {
    dialled: BTreeMap<String, Machine>,
    /// Their names in the order of the configuration.
    order: Vec<String>,
    /// The machines that dialled this one, by their ID.
    dialled_by: BTreeMap<String, Incoming>,
}

struct Incoming {
    name: String,
    /// The person it belongs to.
    person: String,
    build: String,
    since: String,
    /// Ends the link, saying why.
    end: mpsc::UnboundedSender<&'static str>,
}

/// The link a request came over.
#[derive(Clone)]
pub struct From {
    pub machine: String,
    pub person: String,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    dialled: BTreeMap::new(),
    order: Vec::new(),
    dialled_by: BTreeMap::new(),
});

impl Known {
    fn machines(&self) -> impl Iterator<Item = (&String, &Machine)> {
        self.order
            .iter()
            .filter_map(|n| self.dialled.get_key_value(n))
    }
}

fn known() -> std::sync::MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The lines about other machines that `watch` with `machines` sends.
fn bus() -> &'static broadcast::Sender<Value> {
    static BUS: OnceLock<broadcast::Sender<Value>> = OnceLock::new();
    BUS.get_or_init(|| broadcast::channel(1024).0)
}

fn describe(name: &str, m: &Machine) -> Value {
    json!({
        "name": name,
        "state": match m.state {
            State::Connecting => "connecting",
            State::Connected => "connected",
            State::Away => "away",
        },
        "since": m.since,
        "reason": m.reason,
        "build": m.build,
        "you": m.you,
        "shared": m.shared,
        "as_of": m.as_of,
    })
}

/// This machine first, then those in `[machines]`.
fn list(k: &Known) -> Vec<Value> {
    let mut out = vec![
        json!({"name": my_name(), "this": true, "state": "connected", "build": crate::BUILD,
            "you": people::owner(), "shared": people::shared()}),
    ];
    out.extend(k.machines().map(|(n, m)| describe(n, m)));
    out
}

fn machines_line(k: &Known) -> Value {
    json!({"type": "machines", "machines": list(k)})
}

fn snapshot_line(name: &str, m: &Machine) -> Option<Value> {
    let mut v = json!({"type": "snapshot", "machine": name, "snapshot": m.snapshot.as_ref()?});
    if let Some(t) = &m.as_of {
        v["as_of"] = json!(t);
    }
    Some(v)
}

/// `machine_ls`: also the machines that dialled this one.
pub fn ls() -> Value {
    let k = known();
    let mut out = list(&k);
    out.extend(k.dialled_by.values().map(|i| {
        json!({"name": i.name, "state": "connected", "since": i.since, "build": i.build, "person": i.person, "dialled_this": true})
    }));
    json!(out)
}

/// What a `watch` with `machines` starts with, and the lines that follow it.
pub fn subscribe() -> (Vec<Value>, broadcast::Receiver<Value>) {
    let k = known();
    let rx = bus().subscribe();
    let mut first = vec![machines_line(&k)];
    first.extend(k.machines().filter_map(|(n, m)| snapshot_line(n, m)));
    (first, rx)
}

/// Change what is known of a machine and tell the watchers.
fn change(name: &str, f: impl FnOnce(&mut Machine)) {
    let mut k = known();
    let Some(m) = k.dialled.get_mut(name) else {
        return;
    };
    let before = m.as_of.is_some();
    f(m);
    // A snapshot's age is in its line.
    let again = (before != m.as_of.is_some())
        .then(|| snapshot_line(name, m))
        .flatten();
    let _ = bus().send(machines_line(&k));
    if let Some(l) = again {
        let _ = bus().send(l);
    }
}

fn saved(name: &str) -> PathBuf {
    folder().join(format!("{name}.json"))
}

fn save_snapshot(name: &str) {
    let v = {
        let k = known();
        let Some(s) = k.dialled.get(name).and_then(|m| m.snapshot.as_ref()) else {
            return;
        };
        json!({"as_of": paths::now_rfc3339(), "snapshot": s})
    };
    if let Err(e) = paths::write_atomic(&saved(name), &v.to_string()) {
        paths::log(&format!("machine {name}: cannot keep its snapshot: {e}"));
    }
}

// ---------- dialling ----------

pub fn kick() -> &'static Notify {
    static KICK: OnceLock<Notify> = OnceLock::new();
    KICK.get_or_init(Notify::new)
}

/// Dial every machine in the user configuration, and follow its changes: those `dk machine` makes at once, those made
/// by hand within two seconds.
pub async fn run(host: Arc<Host>) {
    let mut name = String::new();
    let mut before = None;
    loop {
        // A configuration that cannot be read changes nothing.
        if let Ok(cfg) = config::load_user() {
            check_people(people::state(&cfg), &mut before);
            sync(&host, cfg.machines);
        }
        let now = my_name();
        if name != now {
            name = now;
            let _ = bus().send(machines_line(&known()));
        }
        tokio::select! {
            _ = kick().notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}

/// End the links of people who were removed. When the owner's name changes, or whether this docket is shared, end every
/// one: the machines at the other end learn it as they dial again.
fn check_people(now: (String, Vec<String>), before: &mut Option<(String, bool)>) {
    let (owner, names) = now;
    let state = (owner, names.len() > 1);
    let changed = before.as_ref().is_some_and(|b| *b != state);
    *before = Some(state);
    for i in known().dialled_by.values() {
        if !names.contains(&i.person) {
            let _ = i.end.send("its person was removed");
        } else if changed {
            let _ = i.end.send("the people here changed");
        }
    }
}

fn sync(host: &Arc<Host>, wanted: Machines) {
    let mut k = known();
    let order: Vec<String> = wanted.0.iter().map(|(n, _)| n.clone()).collect();
    let mut changed = k.order != order;
    k.order = order;
    let gone: Vec<String> = k
        .dialled
        .iter()
        .filter(|(n, m)| wanted.get(n) != Some(&m.entry))
        .map(|(n, _)| n.clone())
        .collect();
    for n in gone {
        if let Some(t) = k.dialled.remove(&n).and_then(|m| m.task) {
            t.abort();
        }
        if wanted.get(&n).is_none() && check_name(&n).is_ok() {
            let _ = std::fs::remove_file(saved(&n));
            crate::follows::forget_machine(&n);
        }
        changed = true;
    }
    for (name, entry) in wanted.0 {
        if k.dialled.contains_key(&name) {
            continue;
        }
        let old: Option<Value> = check_name(&name)
            .ok()
            .and_then(|_| std::fs::read_to_string(saved(&name)).ok())
            .and_then(|s| serde_json::from_str(&s).ok());
        let task = tokio::spawn(dial(host.clone(), name.clone(), entry.clone())).abort_handle();
        k.dialled.insert(
            name,
            Machine {
                entry,
                state: State::Connecting,
                since: paths::now_rfc3339(),
                reason: None,
                build: None,
                opener: None,
                you: None,
                shared: false,
                as_of: old
                    .as_ref()
                    .and_then(|v| v["as_of"].as_str().map(str::to_string)),
                snapshot: old.map(|mut v| v["snapshot"].take()),
                task: Some(task),
            },
        );
        changed = true;
    }
    if changed {
        let _ = bus().send(machines_line(&k));
        for l in k.machines().filter_map(|(n, m)| snapshot_line(n, m)) {
            let _ = bus().send(l);
        }
    }
}

/// Keep one machine linked.
async fn dial(host: Arc<Host>, name: String, entry: MachineConfig) {
    let mut wait = 1;
    loop {
        let (connected, why) = match link(&host, &name, &entry).await {
            Ok(why) => (true, why),
            Err(e) => (false, format!("{e:#}")),
        };
        if connected {
            wait = 1;
            save_snapshot(&name);
        }
        paths::log(&format!("machine {name}: away: {why}"));
        change(&name, |m| {
            let now = paths::now_rfc3339();
            if m.state != State::Away {
                m.since = now.clone();
            }
            if m.snapshot.is_some() && m.as_of.is_none() {
                m.as_of = Some(now);
            }
            m.state = State::Away;
            m.reason = Some(why);
            m.opener = None;
        });
        tokio::time::sleep(paths::timeout(wait)).await;
        wait = (wait * 2).min(60);
    }
}

/// The command of a link.
pub fn command(entry: &MachineConfig) -> Result<Vec<String>> {
    match (&entry.ssh, &entry.link) {
        (Some(to), None) => ssh_command(to, entry.dk.as_deref().unwrap_or("dk"), true),
        (None, Some(l)) if !l.is_empty() => Ok(l.clone()),
        _ => bail!("set either ssh or link for it in config.toml"),
    }
}

/// `batch`: never ask anything, since nobody is there to answer.
fn ssh_command(to: &str, dk: &str, batch: bool) -> Result<Vec<String>> {
    // ssh would take it for an option, and some of those run commands here.
    if to.starts_with('-') || to.trim().is_empty() {
        bail!("not an ssh destination: {to:?}");
    }
    let mut c = vec!["ssh", "-T"];
    if batch {
        c.extend(["-o", "BatchMode=yes"]);
    }
    c.extend([
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        to,
        dk,
        "__link",
    ]);
    Ok(c.into_iter().map(String::from).collect())
}

/// Read up to the other side's hello, skipping what a shell printed before it.
async fn read_hello(r: &mut (impl AsyncBufRead + Unpin)) -> Result<Hello> {
    let mut left = NOISE;
    let mut last = String::new();
    loop {
        let mut line = Vec::new();
        let n = (&mut *r)
            .take(left as u64)
            .read_until(b'\n', &mut line)
            .await?;
        if n == 0 {
            if left == 0 {
                bail!("it is not docket that answers: no greeting in the first 64 KB");
            }
            // A docket from before links refuses the request.
            let old = serde_json::from_str::<Value>(&last).ok();
            if let Some(why) = old.as_ref().and_then(|v| v["refused"].as_str()) {
                bail!("{why}");
            }
            match old.as_ref().and_then(|v| v["error"].as_str()) {
                Some(e) => bail!("its docket is too old or refused: {e}"),
                None => bail!("it closed the connection"),
            }
        }
        left -= n;
        let text = String::from_utf8_lossy(&line);
        if let Some(h) = text.strip_prefix(HELLO) {
            return serde_json::from_str(h.trim()).context("its greeting cannot be read");
        }
        last = text.trim().to_string();
    }
}

/// Collect the end of what a command says on stderr.
fn listen(
    err: impl AsyncRead + Unpin + Send + 'static,
) -> (Arc<Mutex<String>>, tokio::task::JoinHandle<()>) {
    let said = Arc::new(Mutex::new(String::new()));
    let to = said.clone();
    let task = tokio::spawn(async move {
        let mut r = BufReader::new(err);
        let mut line = Vec::new();
        while r.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
            let l = String::from_utf8_lossy(&line).trim().to_string();
            if !l.is_empty() {
                *to.lock().unwrap() = l.chars().take(300).collect();
            }
            line.clear();
        }
    });
    (said, task)
}

/// Dial once. An error when no link came about; else why it ended.
async fn link(host: &Arc<Host>, name: &str, entry: &MachineConfig) -> Result<String> {
    check_name(name)?;
    let argv = command(entry)?;
    let mut child = tokio::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow!("cannot run {}: {e}", argv[0]))?;
    let mut stdin = child.stdin.take().expect("piped");
    let mut stdout = BufReader::new(child.stdout.take().expect("piped"));
    let (said, heard) = listen(child.stderr.take().expect("piped"));
    let hello = async {
        // A command that has ended already says why on stderr.
        let _ = stdin.write_all(Hello::ours()?.line()?.as_bytes()).await;
        let _ = stdin.flush().await;
        let theirs = read_hello(&mut stdout).await?;
        // What it finds wrong with this machine's hello too, both find.
        if theirs.refused().is_none() {
            let mut verdict = String::new();
            stdout.read_line(&mut verdict).await?;
            let v: Value = serde_json::from_str(&verdict).unwrap_or_default();
            if v["ok"] != true {
                bail!(
                    "{}",
                    v["refused"].as_str().unwrap_or("it closed the connection")
                );
            }
        }
        anyhow::Ok(theirs)
    };
    let theirs = match tokio::time::timeout(paths::timeout(30), hello).await {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            let _ = tokio::time::timeout(Duration::from_secs(1), heard).await;
            let said = said.lock().unwrap().clone();
            let said = said.strip_prefix("dk: ").unwrap_or(&said);
            if said.is_empty() {
                return Err(e);
            }
            bail!("{said}");
        }
        Err(_) => bail!("no answer in {} seconds", paths::timeout(30).as_secs_f64()),
    };
    if let Some(why) = theirs.refused() {
        bail!("{why}");
    }
    if theirs.name != name {
        bail!("{name} calls itself {}", theirs.name);
    }
    let conn = yamux::Connection::new(
        tokio::io::join(stdout, stdin).compat(),
        yamux::Config::default(),
        yamux::Mode::Client,
    );
    let (opener, open) = mpsc::channel(16);
    paths::log(&format!("machine {name}: linked"));
    change(name, |m| {
        m.state = State::Connected;
        m.since = paths::now_rfc3339();
        m.reason = None;
        m.build = Some(theirs.build.clone());
        m.you = theirs.you.clone();
        m.shared = theirs.shared;
        m.opener = Some(opener.clone());
    });
    // What the other machine asks for: this one is not on its list, or it would have dialled.
    let no = not_listed(&my_name(), name);
    let notices = async {
        if let Err(e) = take_notices(host, name, opener.clone()).await {
            paths::log(&format!("machine {name}: cannot take its notices: {e:#}"));
        }
        std::future::pending::<()>().await
    };
    tokio::select! {
        why = drive(conn, open, |s| { tokio::spawn(refuse(s, no.clone())); }) => {
            let _ = tokio::time::timeout(Duration::from_millis(200), heard).await;
            let said = said.lock().unwrap().clone();
            Ok(if said.is_empty() { format!("lost the connection ({why})") } else { said })
        }
        _ = notices => unreachable!("waits for the end of the link"),
        r = follow(name, opener.clone()) => Ok(match r {
            Ok(()) => "its dk serve stopped".into(),
            Err(e) => format!("{e:#}"),
        }),
    }
}

/// Run a link's streams until the link ends, and say why it did.
async fn drive<T>(
    mut conn: yamux::Connection<T>,
    mut open: mpsc::Receiver<oneshot::Sender<Stream>>,
    inbound: impl Fn(Stream),
) -> String
where
    T: futures_util::AsyncRead + futures_util::AsyncWrite + Unpin,
{
    let mut waiting: Option<oneshot::Sender<Stream>> = None;
    std::future::poll_fn(move |cx| loop {
        if waiting.is_none() {
            if let Poll::Ready(Some(tx)) = open.poll_recv(cx) {
                waiting = Some(tx);
            }
        }
        if waiting.is_some() {
            match conn.poll_new_outbound(cx) {
                Poll::Ready(Ok(s)) => {
                    if let Some(tx) = waiting.take() {
                        let _ = tx.send(s);
                    }
                    continue;
                }
                Poll::Ready(Err(e)) => return Poll::Ready(e.to_string()),
                Poll::Pending => {}
            }
        }
        match conn.poll_next_inbound(cx) {
            Poll::Ready(Some(Ok(s))) => inbound(s),
            Poll::Ready(Some(Err(e))) => return Poll::Ready(e.to_string()),
            Poll::Ready(None) => return Poll::Ready("closed".into()),
            Poll::Pending => return Poll::Pending,
        }
    })
    .await
}

async fn open_with(opener: &Opener) -> Option<Stream> {
    let (tx, rx) = oneshot::channel();
    opener.send(tx).await.ok()?;
    rx.await.ok()
}

/// Take what a linked machine tells followers here, for as long as the link lasts.
async fn take_notices(host: &Arc<Host>, name: &str, opener: Opener) -> Result<()> {
    let Some(s) = open_with(&opener).await else {
        return Ok(());
    };
    let request = Request::Notices.to_line(&Ctx::default()).to_string();
    crate::follows::collect(host, name, s.compat(), &request).await
}

/// Watch a linked machine for as long as the link lasts.
async fn follow(name: &str, opener: Opener) -> Result<()> {
    let lost = || anyhow!("lost the connection");
    let mut s = open_with(&opener).await.ok_or_else(lost)?.compat();
    let line = Request::Watch { machines: false }.to_line(&Ctx::default());
    s.write_all(format!("{line}\n").as_bytes()).await?;
    s.flush().await?;
    let mut lines = BufReader::new(s).lines();
    let mut kept = tokio::time::Instant::now();
    let mut first = true;
    while let Some(l) = lines.next_line().await? {
        let Ok(mut v) = serde_json::from_str::<Value>(&l) else {
            continue;
        };
        match v["type"].as_str() {
            Some("snapshot") => {
                {
                    let mut k = known();
                    let Some(m) = k.dialled.get_mut(name) else {
                        return Ok(());
                    };
                    m.snapshot = Some(v["snapshot"].take());
                    m.as_of = None;
                    if let Some(l) = snapshot_line(name, m) {
                        let _ = bus().send(l);
                    }
                }
                // Kept now and then for a daemon that is killed; always when the link ends.
                if first || kept.elapsed() > Duration::from_secs(10) {
                    first = false;
                    kept = tokio::time::Instant::now();
                    save_snapshot(name);
                }
            }
            Some("event") => {
                v["machine"] = json!(name);
                let mut ev = v["event"].clone();
                ev["machine"] = json!(name);
                let you = known().dialled.get(name).and_then(|m| m.you.clone());
                let by = ev["session"]["started_by"].as_str().map(|a| {
                    // A person's name is the one on that machine (docs/specs/identities.md).
                    match a.starts_with("user:") {
                        true => a.to_string(),
                        false => here(a, name),
                    }
                });
                crate::events::linked(ev, you.as_deref(), by.as_deref());
                let _ = bus().send(v);
            }
            _ => bail!("cannot watch it: {}", v["error"].as_str().unwrap_or(&l)),
        }
    }
    Ok(())
}

// ---------- being dialled ----------

/// The connection of a `dk __link`: this machine's end of a link another one dialled.
///
/// Boxed, because its streams are connections themselves.
pub fn accept(
    host: Arc<Host>,
    person: Option<String>,
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
    Box::pin(accepted(host, person, r, w))
}

async fn accepted(
    host: Arc<Host>,
    person: Option<String>,
    mut r: BufReader<OwnedReadHalf>,
    mut w: OwnedWriteHalf,
) -> Result<()> {
    let person = person.unwrap_or_else(people::owner);
    if !people::known(&person) {
        let why = json!({"ok": false, "refused": format!("no person {person} on {}", my_name())});
        return Ok(w.write_all(format!("{why}\n").as_bytes()).await?);
    }
    let ours = Hello {
        you: Some(person.clone()),
        ..Hello::ours()?
    };
    w.write_all(ours.line()?.as_bytes()).await?;
    let theirs = tokio::time::timeout(paths::timeout(30), read_hello(&mut r))
        .await
        .map_err(|_| anyhow!("no greeting from the machine that dialled"))??;
    // The one that dialled finds the same and says it.
    if theirs.refused().is_some() {
        return Ok(());
    }
    if let Err(e) = claim(&theirs) {
        let why = json!({"ok": false, "refused": format!("{e:#}")});
        return Ok(w.write_all(format!("{why}\n").as_bytes()).await?);
    }
    w.write_all(b"{\"ok\":true}\n").await?;
    let (end, mut ended) = mpsc::unbounded_channel();
    let old = known().dialled_by.insert(
        theirs.id.clone(),
        Incoming {
            name: theirs.name.clone(),
            person: person.clone(),
            build: theirs.build.clone(),
            since: paths::now_rfc3339(),
            end: end.clone(),
        },
    );
    // A laptop that slept dials again before this side notices that the old link is dead.
    if let Some(o) = old {
        let _ = o.end.send("a newer link took its place");
    }
    paths::log(&format!(
        "machine {}: linked to this one, as {person}",
        theirs.name
    ));
    let conn = yamux::Connection::new(
        tokio::io::join(r, w).compat(),
        yamux::Config::default(),
        yamux::Mode::Server,
    );
    let (_none, open) = mpsc::channel(1);
    let why = tokio::select! {
        why = drive(conn, open, |s| {
            let from = From { machine: theirs.name.clone(), person: person.clone() };
            tokio::spawn(serve(host.clone(), s, from));
        }) => why,
        why = ended.recv() => why.unwrap_or_default().into(),
    };
    paths::log(&format!("machine {}: its link ended: {why}", theirs.name));
    let mut k = known();
    if k.dialled_by
        .get(&theirs.id)
        .is_some_and(|i| i.end.same_channel(&end))
    {
        k.dialled_by.remove(&theirs.id);
    }
    Ok(())
}

/// One request from a linked machine, answered as one on the socket.
async fn serve(host: Arc<Host>, s: Stream, from: From) {
    let Ok((ours, mut theirs)) = UnixStream::pair() else {
        return;
    };
    let name = from.machine.clone();
    tokio::spawn(async move {
        // `stop` is refused before it gets here.
        let (stop, _) = mpsc::channel(1);
        if let Err(e) = crate::server::connection(host, ours, stop, Some(from)).await {
            paths::log(&format!("connection from {name}: {e:#}"));
        }
    });
    let _ = tokio::io::copy_bidirectional(&mut theirs, &mut s.compat()).await;
}

/// A machine can use those on its own list. Being on somebody else's gives it nothing back.
fn not_listed(name: &str, on: &str) -> String {
    format!("{name} is not among the machines of {on}; dk machine add on {on} adds it")
}

/// Whether this machine can use that one.
pub fn is_listed(name: &str) -> bool {
    known().dialled.contains_key(name)
}

/// The file with the machine names that are taken, each by the ID of the instance that linked with it.
fn taken_file() -> PathBuf {
    paths::state_dir().join("machine-names.json")
}

fn taken() -> BTreeMap<String, String> {
    std::fs::read_to_string(taken_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Give a machine that dialled its name. On a shared docket a name stays with the first that has it, so that nobody
/// takes the place of another one's laptop.
fn claim(theirs: &Hello) -> Result<()> {
    let _one = known();
    let mut names = taken();
    let before = names.clone();
    if people::shared() && names.get(&theirs.name).is_some_and(|id| *id != theirs.id) {
        bail!(
            "{} is the name of another machine here; rename this one with dk machine name",
            theirs.name
        );
    }
    names.retain(|_, id| *id != theirs.id);
    names.insert(theirs.name.clone(), theirs.id.clone());
    if names != before {
        paths::write_atomic(&taken_file(), &serde_json::to_string_pretty(&names)?)?;
    }
    Ok(())
}

/// The machines a person is linked from now.
pub fn of_person(person: &str) -> Vec<String> {
    let k = known();
    let of = k.dialled_by.values().filter(|i| i.person == person);
    of.map(|i| i.name.clone()).collect()
}

/// A request from a machine this one dialled: a link is for the one that dials.
async fn refuse(s: Stream, why: String) {
    let e = json!({"ok": false, "error": why});
    let mut s = s.compat();
    let _ = s.write_all(format!("{e}\n").as_bytes()).await;
    let _ = s.shutdown().await;
}

// ---------- requests for another machine ----------

/// A stream to a machine, or why there is none.
async fn open(name: &str) -> Result<Stream> {
    let opener = {
        let k = known();
        match k.dialled.get(name) {
            Some(m) => match (&m.opener, &m.reason) {
                (Some(o), _) => o.clone(),
                (None, Some(why)) => bail!("{name} is away: {why}"),
                (None, None) => bail!("{name} is away: still connecting"),
            },
            None if k.dialled_by.values().any(|i| i.name == name) => {
                bail!("{}", not_listed(name, &my_name()))
            }
            None => bail!("no machine {name}"),
        }
    };
    open_with(&opener)
        .await
        .ok_or_else(|| anyhow!("{name} is away: lost the connection"))
}

/// The line that ends a request with an error, in the form its client expects. `retry` says that the trouble is the
/// link's, so that a client which stays attached tries again.
fn failure(op: &str, error: &str) -> Value {
    if protocol::RESULT_STREAMING.contains(&op) {
        json!({"type": "result", "ok": false, "error": error})
    } else if protocol::is_streaming(op) {
        json!({"type": "fatal", "message": error, "retry": true})
    } else {
        json!({"ok": false, "error": error})
    }
}

/// Who asks, as the other machine gets it: nothing of this machine's folders, and the session described.
async fn ctx_for(host: &Arc<Host>, ctx: &Ctx) -> Result<Ctx> {
    let sender = match ctx.session.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(id) => match host.find_session(&config::load_user()?, id).await {
            Ok((space, r)) if r.id == id => Some(RemoteSender {
                address: if space.main_session().as_deref() == Some(id) {
                    space.label()
                } else {
                    id.to_string()
                },
                who: crate::messages::describe(&space, id),
                follow: None,
            }),
            _ => bail!("DOCKET_SESSION names no session: {id}"),
        },
    };
    Ok(Ctx {
        caller: ctx.caller.clone(),
        session: ctx.session.clone(),
        sender,
        ..Ctx::default()
    })
}

/// The session that asks for notices, when it can take them (docs/specs/follow.md, "Asking").
async fn follower<'a>(
    host: &Arc<Host>,
    ctx: &Ctx,
    sender: Option<&'a mut RemoteSender>,
) -> Result<&'a mut RemoteSender> {
    let (Some(s), Some(id)) = (sender, ctx.session.as_deref()) else {
        bail!("--follow needs a session to tell; run it in one");
    };
    let (_, r) = host.find_session(&config::load_user()?, id).await?;
    if !s.address.starts_with("bot:") && crate::messages::refuses(&r.state) {
        bail!(
            "session {} is {} and cannot take notices",
            crate::host::handle_of(&r.id),
            r.state
        );
    }
    Ok(s)
}

/// Pass a request on to the machine it names, and what it answers back.
pub async fn route(
    host: Arc<Host>,
    name: &str,
    ctx: Ctx,
    req: Request,
    mut lines: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    mut w: OwnedWriteHalf,
) -> Result<()> {
    let v = req.to_line(&ctx);
    let op = v["op"].as_str().unwrap_or("").to_string();
    let stream = async {
        if let Some(p) = req
            .paths()
            .into_iter()
            .find(|p| !crate::project::is_url(p) && !p.starts_with(['/', '~']))
        {
            bail!("{p} is relative; name the path on {name}");
        }
        let mut to = ctx_for(&host, &ctx).await?;
        let stream = open(name).await?;
        if req.follows() {
            let asks = follower(&host, &ctx, to.sender.as_mut()).await?;
            asks.follow = Some(crate::follows::ask(name, &asks.address, ctx.whom.clone())?);
        }
        let follow = to.sender.as_ref().and_then(|s| s.follow.clone());
        Ok((stream, req.to_line(&to), follow))
    };
    let (stream, line, follow) = match stream.await {
        Ok(x) => x,
        Err(e) => {
            let l = failure(&op, &format!("{e:#}"));
            return Ok(w.write_all(format!("{l}\n").as_bytes()).await?);
        }
    };
    // `pr_wait` ends with its client too, though it gives one answer.
    let open_ended = op == "pr_wait"
        || protocol::is_streaming(&op) && !protocol::RESULT_STREAMING.contains(&op.as_str());
    let (r, mut to) = tokio::io::split(stream.compat());
    let mut from = BufReader::new(r);
    let up = async {
        to.write_all(format!("{line}\n").as_bytes()).await?;
        to.flush().await?;
        while let Some(l) = lines.next_line().await? {
            to.write_all(l.as_bytes()).await?;
            to.write_all(b"\n").await?;
            to.flush().await?;
        }
        anyhow::Ok(())
    };
    let down = async {
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = from.read_until(b'\n', &mut line).await.unwrap_or(0);
            if n == 0 || !line.ends_with(b"\n") {
                return Ok(false);
            }
            // Nothing runs there, so there is nothing to hear of.
            if let Some(f) = &follow {
                if !serde_json::from_slice::<Value>(&line).is_ok_and(|v| v["ok"] == true) {
                    crate::follows::forget(name, f);
                }
            }
            w.write_all(&line).await?;
            let last = if protocol::RESULT_STREAMING.contains(&op.as_str()) {
                serde_json::from_slice::<Value>(&line)
                    .is_ok_and(|v| v["type"] == "result" || v["ok"] == false)
            } else {
                !protocol::is_streaming(&op)
            };
            if last {
                return anyhow::Ok(true);
            }
        }
    };
    let answered = {
        let mut down = std::pin::pin!(down);
        tokio::select! {
            r = &mut down => r?,
            r = up => match r {
                // The client went away, or only has no more to say.
                Ok(()) if open_ended => return Ok(()),
                Ok(()) => down.await?,
                // The link did: what it still brought comes first.
                Err(_) => down.await?,
            },
        }
    };
    // A stream that ends by itself, as `attach` does with its session, is no failure while the link is up.
    if !answered && !(open_ended && answers(name).await) {
        let l = failure(
            &op,
            &format!("lost the connection to {name}; the request may have run"),
        );
        w.write_all(format!("{l}\n").as_bytes()).await?;
    }
    Ok(())
}

/// Whether a machine still answers. A stream can end before this daemon has noted that its link did, so this asks.
async fn answers(name: &str) -> bool {
    let ask = async {
        let mut s = open(name).await.ok()?.compat();
        let ping = Request::Ping.to_line(&Ctx::default());
        s.write_all(format!("{ping}\n").as_bytes()).await.ok()?;
        s.flush().await.ok()?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).await.ok()?;
        (!line.is_empty()).then_some(())
    };
    let ask = tokio::time::timeout(paths::timeout(10), ask);
    ask.await.is_ok_and(|a| a.is_some())
}

/// An address without this machine's name; one on another machine is refused for `what`.
pub fn local_address(address: &str, what: &str) -> Result<String> {
    match address.rsplit_once('@') {
        None => Ok(address.into()),
        Some((a, m)) if m == my_name() => Ok(a.into()),
        Some(_) => bail!("{what} does not work across machines"),
    }
}

/// Take on what a request from a linked machine says about who asks.
pub fn received(ctx: &mut Ctx, from: &From) {
    // The link says which person it is, whatever the request does.
    ctx.caller = if ctx.caller.is_empty() || ctx.caller.starts_with("user:") {
        format!("user:{}", from.person)
    } else {
        here(&ctx.caller, &from.machine)
    };
    ctx.machine = Some(from.machine.clone());
    ctx.person = Some(from.person.clone());
    ctx.r#for = None;
    ctx.session = None;
    ctx.dir = None;
    ctx.cwd = PathBuf::from("/");
}

/// An address on another machine as this one writes it: without a machine it is on the other one, and with this
/// machine's name it is here.
fn here(address: &str, from: &str) -> String {
    match address.rsplit_once('@') {
        Some((a, m)) if m == my_name() => a.into(),
        Some(_) => address.into(),
        None => format!("{address}@{from}"),
    }
}

// ---------- `dk machine` ----------

/// `machine_add`: write the entry `dk machine add` found.
pub fn add(name: &str, ssh: &str, dk: Option<&str>) -> Result<Value> {
    check_name(name)?;
    if name == my_name() {
        bail!(
            "this machine is called {name} too; give one of them another name with dk machine name"
        );
    }
    if config::load_user()?.machines.get(name).is_some() {
        bail!("there is a machine {name} already; dk machine rm {name} removes it");
    }
    ssh_command(ssh, dk.unwrap_or("dk"), true)?;
    config::set_machine(name, Some((ssh, dk)))?;
    kick().notify_one();
    Ok(json!(format!("added {name}")))
}

pub fn rm(name: &str) -> Result<Value> {
    if config::load_user()?.machines.get(name).is_none() {
        // One that dialled this machine: only its name is this machine's to forget.
        let k = known();
        let mut names = taken();
        let Some(id) = names.remove(name) else {
            bail!("no machine {name}");
        };
        paths::write_atomic(&taken_file(), &serde_json::to_string_pretty(&names)?)?;
        crate::follows::drop_left(name);
        if let Some(i) = k.dialled_by.get(&id) {
            let _ = i.end.send("its name was freed");
        }
        return Ok(json!(format!("another machine can be called {name} now")));
    }
    config::set_machine(name, None)?;
    kick().notify_one();
    Ok(json!(format!("removed {name}; what runs there goes on")))
}

pub fn name(new: Option<&str>) -> Result<Value> {
    if let Some(n) = new {
        check_name(n)?;
        if config::load_user()?.machines.get(n).is_some() {
            bail!("another machine is called {n}");
        }
        config::set_this_machine("name", n)?;
        kick().notify_one();
    }
    Ok(json!(my_name()))
}

/// `dk machine add`'s first step, in my terminal so that ssh can ask: which machine answers, and the `dk` that did.
pub fn probe(to: &str, dk: Option<&str>) -> Result<(Hello, String)> {
    let candidates = match dk {
        Some(d) => vec![d],
        None => vec!["dk", "~/.cargo/bin/dk", "~/.local/bin/dk"],
    };
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        for d in &candidates {
            let argv = ssh_command(to, d, false)?;
            let mut child = tokio::process::Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| anyhow!("cannot run ssh: {e}"))?;
            let stdin = child.stdin.take();
            let mut out = BufReader::new(child.stdout.take().expect("piped"));
            let hello = read_hello(&mut out).await;
            drop(stdin);
            match hello {
                Ok(h) => return Ok((h, d.to_string())),
                // 127: that shell has no such command.
                Err(_) if child.wait().await.ok().and_then(|s| s.code()) == Some(127) => {}
                Err(e) => bail!("{to}: {e:#}"),
            }
        }
        bail!(
            "no dk on {to} (tried {}); name it with --dk <path>",
            candidates.join(", ")
        )
    })
}

/// `dk __link`: join this machine's `dk serve` to stdin and stdout, as a link of a person.
pub fn far_end(person: Option<String>) -> Result<i32> {
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    let mut s = crate::client::connect()?;
    s.write_all(
        format!(
            "{}\n",
            Request::Link { r#as: person }.to_line(&Ctx::default())
        )
        .as_bytes(),
    )?;
    // Unbuffered: what is held back would hold the link up.
    let mut stdin = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let mut stdout = std::fs::File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    let mut to = s.try_clone()?;
    std::thread::spawn(move || {
        let mut buf = vec![0; 64 * 1024];
        while let Ok(n @ 1..) = stdin.read(&mut buf) {
            if to.write_all(&buf[..n]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(std::net::Shutdown::Both);
    });
    let mut buf = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = s.read(&mut buf) {
        if stdout.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_never_gets_an_option_for_a_destination() {
        assert!(ssh_command("-oProxyCommand=x", "dk", true).is_err());
        assert!(ssh_command("", "dk", true).is_err());
        assert_eq!(
            ssh_command("me@server", "/x/dk", true).unwrap().join(" "),
            "ssh -T -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 me@server /x/dk __link"
        );
    }

    #[tokio::test]
    async fn the_greeting_is_found_behind_what_a_shell_prints() {
        let h = Hello {
            name: "server".into(),
            id: "x".into(),
            version: 1,
            build: "b".into(),
            development: false,
            you: None,
            shared: false,
        };
        let text = format!("Welcome!\nLast login: today\n{}rest", h.line().unwrap());
        let mut r = BufReader::new(text.as_bytes());
        assert_eq!(read_hello(&mut r).await.unwrap().name, "server");
        let mut rest = String::new();
        r.read_to_string(&mut rest).await.unwrap();
        assert_eq!(rest, "rest");
        let noise = "x\n".repeat(NOISE);
        let e = read_hello(&mut BufReader::new(noise.as_bytes()))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("64 KB"), "{e}");
    }
}
