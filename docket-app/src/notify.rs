//! Notifications (docs/specs/app.md, "Notifications"): `dk __notify` offers an event at `app.sock`, and the app shows
//! it, or leaves it out by the spec's rules, and withdraws what no longer holds. The rules are here; what macOS and
//! the window do is behind [`Mac`], with a stub in its place for the tests ([`stub`]).

use docket::protocol::Request;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What a notification is about, which decides when it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `session.waiting`: holds while that request is open.
    Waiting,
    /// `session.done`: holds until the session's next turn.
    Done,
    /// Any other event: a notification of its own.
    Own,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Waiting => "waiting",
            Kind::Done => "done",
            Kind::Own => "own",
        }
    }

    pub fn parse(s: &str) -> Kind {
        match s {
            "waiting" => Kind::Waiting,
            "done" => Kind::Done,
            _ => Kind::Own,
        }
    }
}

/// A notification. A new one with the same `id` replaces the old one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub body: String,
}

/// What docket's page says when the app asks it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The session whose chat I look at: in the active tab of the focused window.
    pub looking: Option<String>,
    /// The number on "Needs you".
    pub needs: u64,
    /// The events dismissed in "Needs you", by [`event_key`].
    pub dismissed: Vec<String>,
}

/// macOS's notifications, the Dock and the window.
pub trait Mac: Send + Sync {
    /// Whether macOS lets the app show notifications; none when it cannot ask, as outside a bundle.
    fn permission(&self) -> Option<bool>;
    /// Show a notification; false when macOS refused it.
    fn show(&self, note: &Note) -> bool;
    fn withdraw(&self, ids: &[String]);
    /// The notifications still shown, also those from before the app quit.
    fn delivered(&self) -> Vec<Note>;
    /// Ask docket's page, telling it whether the app has the permission; none when the window shows no such page.
    fn page(&self, permission: Option<bool>) -> Option<Page>;
    /// Have the page open a session's chat, or "Needs you"; false when there is no page to take it yet.
    fn open(&self, session: Option<&str>) -> bool;
    /// The number on the icon in the Dock.
    fn badge(&self, n: u64);
    /// Bring the window to the front, also when it was closed.
    fn front(&self);
}

/// A hash that no version of docket changes: an identifier outlives the app that made it.
fn hash(s: &str) -> String {
    let h = s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{h:016x}")
}

/// The start of this docket's identifiers. Apps of several instances share a bundle identifier, and so
/// notifications: each leaves the others' alone.
fn prefix() -> String {
    format!(
        "docket/{}/",
        hash(&docket::paths::state_dir().to_string_lossy())
    )
}

/// What tells an event from others, made the same way by the page (`eventKey` in app.js).
pub fn event_key(ev: &Value) -> String {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    [
        s(&ev["event"]),
        s(&ev["time"]),
        s(&ev["session"]["id"]),
        s(&ev["data"]["from"]),
        s(&ev["data"]["text"]),
    ]
    .join("|")
}

fn own_id(session: Option<&str>, key: &str) -> String {
    format!("{}n/{}/{}", prefix(), session.unwrap_or("-"), hash(key))
}

fn session_id(session: &str) -> String {
    format!("{}s/{session}", prefix())
}

/// The session a notification leads to; none for "Needs you".
fn target(id: &str) -> Option<String> {
    let rest = id.strip_prefix(&prefix())?;
    let session = rest.split('/').nth(1)?;
    (!session.is_empty() && session != "-").then(|| session.to_string())
}

/// One line, cut to what a notification can show.
fn line(s: &str) -> String {
    const MAX: usize = 240;
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= MAX {
        return s;
    }
    s.chars().take(MAX - 1).chain(['…']).collect()
}

/// What a request asks, in the words of the page's "Needs you".
fn asked(method: &str, params: &Value) -> String {
    line(&if method == "session/request_permission" {
        format!(
            "Permission: {}",
            params["toolCall"]["title"]
                .as_str()
                .filter(|t| !t.is_empty())
                .unwrap_or("a tool call")
        )
    } else {
        format!("Question: {}", params["message"].as_str().unwrap_or(""))
    })
}

/// A session as the page names it: with its machine in front when that is another one.
fn on_machine(session: &str, machine: Option<&str>) -> String {
    match machine {
        Some(m) => format!("{m}|{session}"),
        None => session.to_string(),
    }
}

/// The machine in such a name; none for this one.
fn machine_of(session: &str) -> Option<&str> {
    session.split_once('|').map(|(m, _)| m)
}

/// The session of an event.
fn session_of(ev: &Value) -> Option<String> {
    let id = ev["session"]["id"].as_str()?;
    Some(on_machine(id, ev["machine"].as_str()))
}

/// The notification for an event: the space, and what happened.
pub fn describe(ev: &Value) -> Note {
    let event = ev["event"].as_str().unwrap_or("event");
    let session = session_of(ev);
    let session = session.as_deref();
    let mut space = ev["space"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("docket")
        .to_string();
    if let Some(m) = ev["machine"].as_str() {
        space = format!("{space} on {m}");
    }
    let data = &ev["data"];
    let (kind, what, body) = match event {
        "session.waiting" => (
            Kind::Waiting,
            "waits for you".to_string(),
            asked(data["method"].as_str().unwrap_or(""), &data["request"]),
        ),
        "session.done" => match data["error"].as_str() {
            Some(e) => (Kind::Done, "turn failed".into(), line(e)),
            None => (Kind::Done, "turn done".into(), String::new()),
        },
        "notify" => (
            Kind::Own,
            data["from"]
                .as_str()
                .filter(|f| !f.starts_with("user:"))
                .unwrap_or("notify")
                .into(),
            line(data["text"].as_str().unwrap_or("")),
        ),
        other => (
            Kind::Own,
            other.into(),
            line(data["reason"].as_str().unwrap_or("")),
        ),
    };
    let (kind, id) = match (kind, session) {
        (Kind::Waiting | Kind::Done, Some(s)) => (kind, session_id(s)),
        _ => (Kind::Own, own_id(session, &event_key(ev))),
    };
    Note {
        id,
        kind,
        title: format!("{space} · {what}"),
        body,
    }
}

/// The sessions of a machine's snapshot by the page's names; none for one that could not read the configuration.
fn sessions(snap: &Value, machine: Option<&str>) -> Option<HashMap<String, Value>> {
    if !snap.is_object() || snap["error"].is_string() {
        return None;
    }
    let mut out = HashMap::new();
    let mut add = |space: &Value| {
        for s in space["sessions"].as_array().into_iter().flatten() {
            if let Some(id) = s["id"].as_str() {
                out.insert(on_machine(id, machine), s.clone());
            }
        }
    };
    for b in snap["bots"].as_array().into_iter().flatten() {
        add(b);
    }
    for p in snap["projects"].as_array().into_iter().flatten() {
        add(p);
        for w in p["workspaces"].as_array().into_iter().flatten() {
            add(w);
        }
    }
    Some(out)
}

/// Send `watch` to `dk serve`, or to another machine through it. Its first line is a snapshot made after the request.
fn watch(
    limit: Option<Duration>,
    machine: Option<&str>,
    machines: bool,
) -> Option<BufReader<UnixStream>> {
    let mut s = docket::client::connect().ok()?;
    s.set_read_timeout(limit).ok()?;
    let mut req = Request::Watch { machines }.to_line(&docket::client::ctx());
    if let Some(m) = machine {
        req["on"] = json!(m);
    }
    s.write_all(format!("{req}\n").as_bytes()).ok()?;
    Some(BufReader::new(s))
}

/// A machine's sessions as they are now, or none when its `dk serve` does not say within `limit`.
fn sessions_now(limit: Duration, machine: Option<&str>) -> Option<HashMap<String, Value>> {
    let mut line = String::new();
    watch(Some(limit), machine, false)?
        .read_line(&mut line)
        .ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    sessions(&v["snapshot"], machine)
}

/// A notification that is shown, and what it holds on.
struct Shown {
    note: Note,
    /// The request of a `session.waiting`; none for one from before the app quit, whose text is compared instead.
    request: Option<Value>,
    /// The turns the session had started when this was shown.
    turns: u64,
}

impl Shown {
    /// Whether it still holds for its session as `dk serve` has it.
    fn holds(&self, session: Option<&Value>, turns: u64) -> bool {
        let Some(s) = session else {
            return self.note.kind == Kind::Own;
        };
        let over = ["ended", "error", "handed_over"].contains(&s["state"].as_str().unwrap_or(""));
        match self.note.kind {
            Kind::Own => true,
            _ if over => false,
            Kind::Done => s["activity"] == "idle" && turns == self.turns,
            Kind::Waiting => {
                let r = &s["request"];
                s["activity"] == "waiting"
                    && match &self.request {
                        Some(mine) => r["params"] == *mine,
                        None => {
                            asked(r["method"].as_str().unwrap_or(""), &r["params"])
                                == self.note.body
                        }
                    }
            }
        }
    }
}

#[derive(Default)]
struct State {
    shown: HashMap<String, Shown>,
    /// How many turns each session started since the app opened.
    turns: HashMap<String, u64>,
    /// Where a click leads, until the page has taken it: a session, or none for "Needs you".
    click: Option<Option<String>>,
    badge: Option<u64>,
}

/// Why the keeper wakes before its second is over.
enum Wake {
    /// Something shown may no longer hold.
    Check,
    Click,
}

pub struct Notifier {
    mac: Arc<dyn Mac>,
    /// Held only for a moment, so that the stream of events never waits.
    state: Mutex<State>,
    /// Held while something is shown or withdrawn: one at a time.
    one: Mutex<()>,
    wake: Mutex<Sender<Wake>>,
}

/// How often the app asks its page what I look at, and for the number on "Needs you".
fn every() -> Duration {
    docket::paths::timeout(1)
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take offers at `app.sock` and keep what is shown true, for as long as the app runs.
pub fn run(mac: Arc<dyn Mac>) -> Arc<Notifier> {
    let (tx, rx) = std::sync::mpsc::channel();
    let n = Arc::new(Notifier {
        mac,
        state: Mutex::default(),
        one: Mutex::new(()),
        wake: Mutex::new(tx),
    });
    let me = n.clone();
    std::thread::spawn(move || {
        me.adopt();
        for f in [Notifier::follow, Notifier::listen] {
            let me = me.clone();
            std::thread::spawn(move || f(me));
        }
        me.keep(rx);
    });
    n
}

impl Notifier {
    fn wake(&self, w: Wake) {
        let _ = locked(&self.wake).send(w);
    }

    /// Know the notifications left from before the app quit; `follow` checks them once `dk serve` answers.
    fn adopt(&self) {
        let mine = prefix();
        let mut st = locked(&self.state);
        for note in self.mac.delivered() {
            if note.id.starts_with(&mine) {
                let id = note.id.clone();
                let shown = Shown {
                    note,
                    request: None,
                    turns: 0,
                };
                st.shown.insert(id, shown);
            }
        }
    }

    /// Follow `dk serve`: count turns, and wake the keeper when something shown may no longer hold.
    fn follow(self: Arc<Self>) {
        loop {
            for l in watch(None, None, true).into_iter().flat_map(|r| r.lines()) {
                let Ok(v) = l.map(|l| serde_json::from_str::<Value>(&l).unwrap_or_default()) else {
                    break;
                };
                let mut st = locked(&self.state);
                let mut check = false;
                if v["type"] == "event" && v["event"]["event"] == "session.working" {
                    if let Some(id) = v["event"]["session"]["id"].as_str() {
                        let id = on_machine(id, v["machine"].as_str());
                        check = st.shown.contains_key(&session_id(&id));
                        *st.turns.entry(id).or_default() += 1;
                    }
                } else if v["type"] == "snapshot" {
                    let m = v["machine"].as_str();
                    check = !gone(&st, m, &sessions(&v["snapshot"], m)).is_empty();
                }
                drop(st);
                if check {
                    self.wake(Wake::Check);
                }
            }
            std::thread::sleep(every());
        }
    }

    /// Withdraw what no longer holds. A snapshot in the stream can be older than what was shown since, so this asks
    /// for a new one.
    fn check(&self) {
        let _one = locked(&self.one);
        let machines: HashSet<Option<String>> = locked(&self.state)
            .shown
            .values()
            .map(|s| target(&s.note.id).and_then(|t| machine_of(&t).map(String::from)))
            .collect();
        for m in machines {
            // A machine that is away says nothing, and what is shown about it stays.
            let now = sessions_now(docket::paths::timeout(5), m.as_deref());
            let ids = gone(&locked(&self.state), m.as_deref(), &now);
            self.withdraw(ids);
        }
    }

    fn withdraw(&self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let mut st = locked(&self.state);
        for id in &ids {
            st.shown.remove(id);
        }
        drop(st);
        self.mac.withdraw(&ids);
    }

    /// Every second, and when woken: hand a click to the page, and ask it what I look at.
    fn keep(&self, rx: Receiver<Wake>) {
        loop {
            match rx.recv_timeout(every()) {
                Ok(Wake::Check) => self.check(),
                Ok(Wake::Click) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.look();
        }
    }

    fn look(&self) {
        let click = locked(&self.state).click.clone();
        if let Some(to) = click {
            if self.mac.open(to.as_deref()) {
                let mut st = locked(&self.state);
                // Another click may have come meanwhile.
                if st.click.as_ref() == Some(&to) {
                    st.click = None;
                }
            }
        }
        let Some(page) = self.mac.page(self.mac.permission()) else {
            return;
        };
        let mut st = locked(&self.state);
        let seen = page.looking.as_deref().map(session_id);
        let dismissed: Vec<String> = page.dismissed.iter().map(|k| hash(k)).collect();
        let ids = st
            .shown
            .values()
            .filter(|s| match s.note.kind {
                Kind::Own => dismissed
                    .iter()
                    .any(|h| s.note.id.rsplit('/').next() == Some(h)),
                _ => Some(&s.note.id) == seen.as_ref(),
            })
            .map(|s| s.note.id.clone())
            .collect();
        let badge = (st.badge != Some(page.needs)).then_some(page.needs);
        st.badge = Some(page.needs);
        drop(st);
        if let Some(n) = badge {
            self.mac.badge(n);
        }
        self.withdraw(ids);
    }

    /// I clicked a notification, perhaps one from before the app quit.
    pub fn clicked(&self, id: &str) {
        let mut st = locked(&self.state);
        st.shown.remove(id);
        st.click = Some(target(id));
        drop(st);
        self.mac.front();
        self.wake(Wake::Click);
    }

    fn listen(self: Arc<Self>) {
        let Some(l) = bind() else { return };
        for s in l.incoming().flatten() {
            let me = self.clone();
            std::thread::spawn(move || me.answer(s));
        }
    }

    /// One offer: a line with the event, answered with a line.
    fn answer(&self, mut s: UnixStream) {
        let since = Instant::now();
        let limit = docket::events::offer_limit();
        let _ = s.set_read_timeout(Some(limit));
        let mut text = String::new();
        let mut from = BufReader::new((&s).take(16 << 20));
        if from.read_line(&mut text).is_err() {
            return;
        }
        let Ok(ev) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        // The sender says nothing more, so its end can only close. An offer about to run out counts as gone, so that
        // the event is not shown here just as the sender gives it to osascript.
        let _ = s.set_nonblocking(true);
        let there = || {
            since.elapsed() < limit.mul_f64(0.8)
                && matches!((&s).read(&mut [0u8; 1]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
        };
        let answer = self.offer(&ev, there);
        let _ = s.set_nonblocking(false);
        let _ = s.write_all(format!("{}\n", json!({ "answer": answer })).as_bytes());
    }

    /// Show an event, or leave it out by a rule: both are `handled`. Anything else leaves it to `osascript`.
    fn offer(&self, ev: &Value, there: impl Fn() -> bool) -> &'static str {
        if self.mac.permission() != Some(true) {
            return "no_permission";
        }
        let limit = docket::events::offer_limit();
        let session = session_of(ev);
        let session = session.as_deref();
        let _one = locked(&self.one);
        let turns = session.map_or(0, |s| {
            locked(&self.state).turns.get(s).copied().unwrap_or(0)
        });
        let new = Shown {
            note: describe(ev),
            request: Some(ev["data"]["request"].clone()),
            turns,
        };
        if let (Some(id), true) = (session, new.note.kind != Kind::Own) {
            // When dk serve does not say, the event is all there is to go by.
            if let Some(now) = sessions_now(limit.mul_f64(0.4), ev["machine"].as_str()) {
                if !new.holds(now.get(id), turns) {
                    return "handled";
                }
            }
        }
        if session.is_some() {
            let page = self.mac.page(Some(true));
            if page.is_some_and(|p| p.looking.as_deref() == session) {
                return "handled";
            }
        }
        if !there() {
            return "too_late";
        }
        if !self.mac.show(&new.note) {
            return "not_shown";
        }
        let kind = new.note.kind;
        locked(&self.state).shown.insert(new.note.id.clone(), new);
        if kind != Kind::Own {
            // What changed while it was being shown found nothing to withdraw.
            self.wake(Wake::Check);
        }
        "handled"
    }
}

/// The shown notifications about a machine that do not hold for its sessions; none when those are not known.
fn gone(st: &State, machine: Option<&str>, now: &Option<HashMap<String, Value>>) -> Vec<String> {
    let Some(now) = now else { return Vec::new() };
    st.shown
        .values()
        .filter(|s| {
            let id = target(&s.note.id).unwrap_or_default();
            machine_of(&id) == machine
                && !s.holds(now.get(&id), st.turns.get(&id).copied().unwrap_or(0))
        })
        .map(|s| s.note.id.clone())
        .collect()
}

/// Listen at `app.sock`, which only I can use. Another app that answers there keeps it.
fn bind() -> Option<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    let path = docket::paths::app_socket();
    if UnixStream::connect(&path).is_ok() {
        eprintln!(
            "docket: another docket app takes the notifications at {}",
            path.display()
        );
        return None;
    }
    let _ = std::fs::remove_file(&path);
    let l = UnixListener::bind(&path)
        .and_then(|l| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map(|()| l)
        })
        .map_err(|e| eprintln!("docket: cannot listen at {}: {e}", path.display()));
    l.ok()
}

/// `docket-app __notifications`: the notifier with a stub for macOS and the window, for the tests. It prints what it
/// is told to do, one JSON object per line, and takes on stdin what macOS and the page say:
/// `{"permission": bool|null}`, `{"page": {"looking", "needs", "dismissed"}|null}`, `{"refuse": bool}` for `show`,
/// `{"slow": ms}` for the page's answer, and `{"click": id}`. `delivered`, a JSON list, is what is still shown from
/// before. It ends with its stdin.
pub fn stub(delivered: &str) {
    struct Stub {
        says: Mutex<Value>,
        delivered: Vec<Note>,
    }
    impl Mac for Stub {
        fn permission(&self) -> Option<bool> {
            locked(&self.says)["permission"].as_bool()
        }
        fn show(&self, n: &Note) -> bool {
            if locked(&self.says)["refuse"] == true {
                return false;
            }
            say(
                json!({"show": {"id": n.id, "kind": n.kind.as_str(), "title": n.title, "body": n.body}}),
            );
            true
        }
        fn withdraw(&self, ids: &[String]) {
            say(json!({ "withdraw": ids }));
        }
        fn delivered(&self) -> Vec<Note> {
            self.delivered.clone()
        }
        fn page(&self, _: Option<bool>) -> Option<Page> {
            let says = locked(&self.says).clone();
            std::thread::sleep(Duration::from_millis(says["slow"].as_u64().unwrap_or(0)));
            page_of(&says["page"], true)
        }
        fn open(&self, session: Option<&str>) -> bool {
            let there = locked(&self.says)["page"].is_object();
            if there {
                say(json!({ "open": session }));
            }
            there
        }
        fn badge(&self, n: u64) {
            say(json!({ "badge": n }));
        }
        fn front(&self) {
            say(json!({"front": true}));
        }
    }
    fn say(v: Value) {
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }
    let given: Value = serde_json::from_str(delivered).unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let stub = Arc::new(Stub {
        says: Mutex::new(json!({"permission": true})),
        delivered: given
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| Note {
                id: text(&n["id"]),
                kind: Kind::parse(n["kind"].as_str().unwrap_or("")),
                title: text(&n["title"]),
                body: text(&n["body"]),
            })
            .collect(),
    });
    let n = run(stub.clone());
    for l in std::io::stdin().lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&l).unwrap_or_default();
        if let Some(id) = v["click"].as_str() {
            n.clicked(id);
        }
        for (k, x) in v.as_object().into_iter().flatten() {
            locked(&stub.says)[k] = x.clone();
        }
    }
}

/// The page's answer: `{looking, needs, dismissed}`, where `looking` counts only while the window is `focused`.
pub fn page_of(v: &Value, focused: bool) -> Option<Page> {
    v.is_object().then(|| Page {
        looking: v["looking"].as_str().filter(|_| focused).map(String::from),
        needs: v["needs"].as_u64().unwrap_or(0),
        dismissed: v["dismissed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(String::from))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_names_the_space_and_what_happened() {
        let ev = |event: &str, data: Value| json!({"event": event, "time": "t", "space": {"name": "w"}, "session": {"id": "abc"}, "data": data});
        let n = describe(&ev(
            "session.waiting",
            json!({"method": "session/request_permission", "request": {"toolCall": {"title": "touch\n x"}}}),
        ));
        assert_eq!(
            (n.title.as_str(), n.body.as_str()),
            ("w · waits for you", "Permission: touch x")
        );
        let n = describe(&ev(
            "session.waiting",
            json!({"method": "elicitation/create", "request": {"message": "Which one?"}}),
        ));
        assert_eq!(n.body, "Question: Which one?");
        let done = describe(&ev("session.done", json!({"stopReason": "end_turn"})));
        assert_eq!(
            (done.title.as_str(), done.kind),
            ("w · turn done", Kind::Done)
        );
        // At most one for both.
        assert_eq!(done.id, n.id);
        let failed = describe(&ev("session.done", json!({"error": "no credit"})));
        assert_eq!(
            (failed.title.as_str(), failed.body.as_str()),
            ("w · turn failed", "no credit")
        );
        let own = describe(&ev("notify", json!({"text": "look", "from": "bot:po"})));
        assert_eq!(
            (own.title.as_str(), own.body.as_str(), own.kind),
            ("w · bot:po", "look", Kind::Own)
        );
        assert_ne!(own.id, done.id);
        assert_eq!(line(&"x".repeat(500)).chars().count(), 240);
    }

    #[test]
    fn a_notification_leads_to_its_session_or_to_needs_you() {
        assert_eq!(target(&session_id("abc")).as_deref(), Some("abc"));
        assert_eq!(target(&own_id(Some("abc"), "k")).as_deref(), Some("abc"));
        assert_eq!(target(&own_id(None, "k")), None);
        // Another docket's, or nothing docket made.
        assert_eq!(target("docket/0/s/abc"), None);
        assert_eq!(target("x"), None);
    }
}
