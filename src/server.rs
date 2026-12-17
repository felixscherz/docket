//! `dk serve`: hosts sessions over ACP, keeps every session's state current, polls the forge,
//! and emits events. One per user, on a Unix socket; the CLI talks to it in JSON lines.

use crate::events::{emit, Event, SessionRef};
use crate::forge::{self, Pr};
use crate::harness::{self, Harness, HookReport, Kind, Observed};
use crate::hosted::{Hosted, Start};
use crate::observe::{self, Pane, Source};
use crate::project::{Goal, GoalState, Project, SessionRecord};
use crate::view::{GoalView, RepoView, SessionView};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

const POLL: Duration = Duration::from_secs(3);
const FORGE_POLL: Duration = Duration::from_secs(60);

/// What the harnesses report, gathered once per poll or request.
#[derive(Default, Clone)]
struct Ext {
    observed: Vec<Observed>,
    panes: Vec<Pane>,
    parents: HashMap<i64, i64>,
    sources: Vec<SourceState>,
}

/// The last read of one harness's api command in one project.
#[derive(Clone)]
struct SourceState {
    harness: String,
    source: Source,
    /// Why the last read failed; its sessions are then those of the last good read.
    error: Option<String>,
    ok_at: Option<std::time::Instant>,
}

/// Why a harness's sessions in the project at `root` could not be read, one line each.
fn harness_errors(root: &Path, ext: &Ext) -> Vec<String> {
    ext.sources
        .iter()
        .filter(|s| s.source.root == root)
        .filter_map(|s| {
            let e = s.error.as_ref()?;
            let shown = match s.ok_at {
                Some(at) => format!("its sessions as of {}s ago", at.elapsed().as_secs()),
                None => "none of its sessions".into(),
            };
            Some(format!("{}: {e}; showing {shown}", s.harness))
        })
        .collect()
}

/// The harness of every registered project, each source once, and whether its api command was
/// configured (a default command that does not exist is a harness not installed).
/// Projects whose harness docket does not know are left out.
fn sources() -> Vec<(Arc<dyn Harness>, bool)> {
    let mut out: Vec<(Arc<dyn Harness>, bool)> = Vec::new();
    for root in projects() {
        let Ok(project) = Project::open(&root) else {
            continue;
        };
        let Ok(h) = harness::for_project(&project) else {
            continue;
        };
        if !out
            .iter()
            .any(|(o, _)| o.name() == h.name() && o.source() == h.source())
        {
            let configured = harness::configured(&*h);
            out.push((h, configured));
        }
    }
    out
}

/// Read every source. A source that fails keeps the sessions of its last good read, marked stale.
fn gather(prev: Option<Ext>) -> Ext {
    let prev = prev.unwrap_or_default();
    let mut ext = Ext {
        panes: observe::tmux_panes(),
        parents: observe::parents(),
        ..Default::default()
    };
    let mut ids = HashSet::new();
    // Not installed and not asked for: no sessions, and nothing to report.
    let quiet = |configured: bool, e: String| -> Option<String> {
        match e.strip_prefix(observe::NOT_FOUND) {
            Some(_) if !configured => None,
            Some(rest) => Some(rest.to_string()),
            None => Some(e),
        }
    };
    for (h, configured) in sources() {
        let name = h.name();
        let source = h.source().clone();
        let before = prev
            .sources
            .iter()
            .find(|s| s.harness == name && s.source == source);
        let now = Some(std::time::Instant::now());
        let (error, list) = match h.read() {
            Ok(list) => (None, list),
            Err(e) => {
                let kept = prev
                    .observed
                    .iter()
                    .filter(|o| o.harness == name && o.source == source)
                    .filter(|o| o.pid.is_none_or(observe::pid_alive))
                    .cloned()
                    .map(|o| Observed { stale: true, ..o })
                    .collect();
                (quiet(configured, e), kept)
            }
        };
        ext.observed.extend(
            list.into_iter()
                .filter(|o| ids.insert((o.harness, o.id.clone()))),
        );
        ext.sources.push(SourceState {
            harness: name.to_string(),
            source,
            ok_at: if error.is_none() {
                now
            } else {
                before.and_then(|b| b.ok_at)
            },
            error,
        });
    }
    ext
}

async fn gather_async(prev: Option<Ext>) -> Ext {
    tokio::task::spawn_blocking(move || gather(prev))
        .await
        .unwrap_or_default()
}

#[derive(Clone, Default)]
struct ForgeEntry {
    fetched: i64,
    last_ok: Option<Option<Pr>>,
    ok_at: i64,
    error: Option<String>,
}

#[derive(Default)]
struct Hook {
    waiting: Option<String>,
}

#[derive(Default)]
pub struct Server {
    hosted: Mutex<HashMap<String, Arc<Hosted>>>,
    /// Last activity seen per session, to detect changes for events.
    seen: Mutex<HashMap<String, String>>,
    /// Whether each session docket does not host was busy when last read, to detect turns ending.
    busy: Mutex<HashMap<String, bool>>,
    hooks: Mutex<HashMap<String, Hook>>,
    forge: Mutex<HashMap<(PathBuf, String), ForgeEntry>>,
    /// Change summaries per worktree; None when its base cannot be resolved.
    changes: Mutex<HashMap<PathBuf, Option<crate::workspace::Changes>>>,
    baseline: AtomicBool,
    /// The last gathered harness state, reused by requests for a moment.
    ext_cache: Mutex<Option<(std::time::Instant, Ext)>>,
    /// One lock per goal folder, held by `dk done` and `dk add`, so neither runs while the other changes the goal.
    goal_locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

fn projects() -> Vec<PathBuf> {
    let text = std::fs::read_to_string(crate::paths::projects_file()).unwrap_or_default();
    let mut seen = HashSet::new();
    text.lines()
        .map(PathBuf::from)
        .filter(|p| p.join("docket.toml").is_file() && seen.insert(p.clone()))
        .collect()
}

fn register(root: &Path) -> Result<()> {
    let mut list = projects();
    if !list.iter().any(|p| p == root) {
        list.push(root.to_path_buf());
        std::fs::create_dir_all(crate::paths::state_dir())?;
        let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
        std::fs::write(crate::paths::projects_file(), text)?;
    }
    Ok(())
}

fn handle_of(id: &str, all: &[String]) -> String {
    let skip = if id.starts_with("ses_") { 4 } else { 0 };
    let mut len = skip + 6;
    while len < id.len()
        && all
            .iter()
            .filter(|o| o.as_str() != id && o.starts_with(&id[..len]))
            .count()
            > 0
    {
        len += 1;
    }
    id[..len.min(id.len())].to_string()
}

impl Server {
    // ---------- sessions ----------

    fn session_views(
        &self,
        project: &Project,
        goal: &Goal,
        ext: &Ext,
        detail: bool,
    ) -> Vec<SessionView> {
        // A project whose harness docket does not know shows nothing; its requests fail.
        let Ok(h) = harness::for_project(project) else {
            return Vec::new();
        };
        let name = h.name();
        let dir = &goal.dir;
        let mut ids: BTreeMap<String, String> = BTreeMap::new(); // id -> harness
        let records: HashMap<String, SessionRecord> = goal
            .records()
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
        // Sessions of other harnesses are foreign and ignored,
        // except one docket hosts, which stays listed until it is closed.
        for r in records.values().filter(|r| r.harness == name) {
            ids.insert(r.id.clone(), r.harness.clone());
        }
        for (id, hs) in self.hosted.lock().unwrap().iter() {
            if &hs.goal_dir == dir && (hs.harness == name || hs.alive()) {
                ids.insert(id.clone(), hs.harness.clone());
            }
        }
        let observed: HashMap<&str, &Observed> = ext
            .observed
            .iter()
            .filter(|o| o.harness == name && o.cwd.starts_with(dir))
            .map(|o| (o.id.as_str(), o))
            .collect();
        for id in observed.keys() {
            ids.insert(id.to_string(), name.into());
        }
        let ended: HashMap<String, Option<PathBuf>> =
            h.ended_in(dir).into_iter().map(|e| (e.id, e.cwd)).collect();
        for id in ended.keys() {
            ids.entry(id.clone()).or_insert_with(|| name.into());
        }

        let mut out = Vec::new();
        for (id, harness) in ids {
            let rec = records.get(&id).cloned().unwrap_or_else(|| SessionRecord {
                id: id.clone(),
                harness: harness.clone(),
                created: crate::paths::now_ms(),
                ..Default::default()
            });
            if !records.contains_key(&id) {
                let _ = rec.save(dir);
            }
            let hosted = self.hosted.lock().unwrap().get(&id).cloned();
            let mut v = SessionView {
                id: id.clone(),
                handle: id.clone(),
                harness: harness.clone(),
                goal: goal.file.slug.clone(),
                place: "ended".into(),
                pane: None,
                pid: None,
                cwd: None,
                activity: "idle".into(),
                hosted: rec.hosted,
                last_message: None,
                waiting_message: None,
                request: None,
                queued: Vec::new(),
                error: None,
                closed: false,
                progress: Vec::new(),
                commands: Vec::new(),
                stale: false,
                replyable: false,
            };
            if let Some(hs) = hosted.filter(|hs| hs.alive()) {
                let r = hs.record();
                v.place = "hosted".into();
                v.hosted = true;
                v.cwd = Some(hs.goal_dir.to_string_lossy().into());
                v.activity = match r.activity.as_deref().unwrap_or("idle") {
                    "idle" if r.unread() => "unread".into(),
                    a => a.into(),
                };
                v.request = r.request.clone();
                v.queued = r.queued.clone();
                v.error = r.error.clone();
                v.last_message = r.last_message.clone();
                v.progress = hs.progress();
                v.commands = hs.commands();
            } else if harness != name {
                // A foreign hosted session that ended: no longer listed.
                continue;
            } else {
                if let Some(o) = observed.get(id.as_str()) {
                    v.stale = o.stale;
                    v.pid = o.pid;
                    v.cwd = Some(o.cwd.to_string_lossy().into());
                    v.place = match o.kind {
                        Kind::Tui => {
                            let pane = o
                                .pid
                                .and_then(|p| observe::pane_of(p, &ext.panes, &ext.parents));
                            let place = if pane.is_some() { "pane" } else { "terminal" };
                            v.pane = pane.map(|p| p.target);
                            place.into()
                        }
                        Kind::Background => "background".into(),
                        Kind::Service => name.into(),
                    };
                    let hooked = self
                        .hooks
                        .lock()
                        .unwrap()
                        .get(&id)
                        .and_then(|hk| hk.waiting.clone());
                    let waiting =
                        hooked.or_else(|| if detail || o.busy { h.waiting(o) } else { None });
                    let seen = rec.last_seen.unwrap_or(0).max(o.viewed_at.unwrap_or(0));
                    let turn_ended = o.turn_ended_at.or(rec.turn_ended_at);
                    v.activity = if let Some(w) = waiting {
                        v.waiting_message = Some(w);
                        "waiting".into()
                    } else if o.busy {
                        "working".into()
                    } else if turn_ended.is_some_and(|t| t > seen) {
                        "unread".into()
                    } else {
                        "idle".into()
                    };
                } else if h.lists_all() || rec.hosted {
                    v.cwd = ended
                        .get(&id)
                        .cloned()
                        .flatten()
                        .map(|c| c.to_string_lossy().into());
                    v.activity = ended_activity(&rec);
                    v.error = rec.error.clone();
                } else {
                    v.place = "unknown".into();
                    v.activity = "unknown".into();
                }
                if detail || (v.activity == "unread" && h.last_message_is_cheap()) {
                    v.last_message = h.last_message(&id, dir).or(rec.last_message.clone());
                }
            }
            if v.last_message.is_none() && detail {
                v.last_message = rec.last_message.clone();
            }
            if rec.closed.is_some() {
                // A closed session that works, waits, or ends a turn again is back in use.
                if matches!(v.activity.as_str(), "working" | "waiting" | "unread") {
                    self.reopen(goal, &id);
                } else {
                    v.closed = true;
                }
            }
            // The same rule as the `reply` request's. opencode's service lists every stored session,
            // so one docket hosted shows there when it ended; idle, it runs nowhere that blocks a reply.
            v.replyable =
                v.place == "hosted" || (v.hosted && self.live_elsewhere(ext, &v).is_none());
            out.push(v);
        }
        out
    }

    /// Every session ID handles must tell apart in the project, foreign records included,
    /// so a handle does not change when the harness does.
    fn all_ids(&self, project: &Project, ext: &Ext) -> Vec<String> {
        let name = harness::for_project(project).map(|h| h.name()).ok();
        let mut all = Vec::new();
        for g in project.goals() {
            for r in g.records() {
                all.push(r.id);
            }
            for o in &ext.observed {
                if Some(o.harness) == name && o.cwd.starts_with(&g.dir) {
                    all.push(o.id.clone());
                }
            }
        }
        all.extend(self.hosted.lock().unwrap().keys().cloned());
        all.sort();
        all.dedup();
        all
    }

    fn goal_view(
        &self,
        project: &Project,
        goal: &Goal,
        ext: &Ext,
        detail: bool,
        all_ids: &[String],
    ) -> GoalView {
        let mut sessions = self.session_views(project, goal, ext, detail);
        for s in &mut sessions {
            s.handle = handle_of(&s.id, all_ids);
        }
        sessions.sort_by_key(|s| {
            let rank = match s.activity.as_str() {
                "waiting" => 0,
                "interrupted" | "error" => 1,
                "unread" => 2,
                "working" => 3,
                _ => 4,
            };
            (rank, s.place == "ended")
        });
        let repos = goal
            .file
            .repos
            .iter()
            .map(|r| {
                let wt = goal.dir.join(r);
                let branch = crate::git::current_branch(&wt);
                let entry = self
                    .forge
                    .lock()
                    .unwrap()
                    .get(&(wt.clone(), branch.clone().unwrap_or_default()))
                    .cloned();
                let (pr, forge_error) = match entry {
                    Some(e) => {
                        let err = e.error.map(|msg| {
                            let age = if e.ok_at > 0 {
                                format!(
                                    " (showing state from {}s ago)",
                                    (crate::paths::now_ms() - e.ok_at) / 1000
                                )
                            } else {
                                String::new()
                            };
                            format!("{msg}{age}")
                        });
                        (e.last_ok.flatten(), err)
                    }
                    None => (None, None),
                };
                let changes = self.changes_of(project, &wt, r);
                RepoView {
                    repo: r.clone(),
                    branch,
                    pr,
                    forge_error,
                    changes,
                }
            })
            .collect();
        let mut v = GoalView {
            slug: goal.file.slug.clone(),
            id: crate::project::goal_id(&goal.file.slug),
            handle: project.goal_handle(&goal.file.slug),
            title: goal.file.title.clone(),
            dir: goal.dir.to_string_lossy().into(),
            state: match goal.file.state {
                GoalState::Creating => "creating",
                GoalState::Active => "active",
                GoalState::Closing => "closing",
            }
            .into(),
            status: String::new(),
            sessions,
            repos,
            harness_errors: harness_errors(&project.root, ext),
            port_offset: goal.file.port_offset,
        };
        v.derive_status();
        v
    }

    /// A worktree's change summary, from the cache `refresh_changes` keeps, computed on a miss.
    fn changes_of(
        &self,
        project: &Project,
        wt: &Path,
        repo: &str,
    ) -> Option<crate::workspace::Changes> {
        if let Some(c) = self.changes.lock().unwrap().get(wt) {
            return c.clone();
        }
        let c = crate::workspace::changes(project, wt, repo);
        self.changes
            .lock()
            .unwrap()
            .insert(wt.to_path_buf(), c.clone());
        c
    }

    /// Recompute every active goal's change summaries; true when any differs from the cache.
    fn refresh_changes(&self, project: &Project, goal: &Goal) -> bool {
        let mut changed = false;
        for r in &goal.file.repos {
            let wt = goal.dir.join(r);
            let c = crate::workspace::changes(project, &wt, r);
            let prev = self.changes.lock().unwrap().insert(wt, c.clone());
            changed |= prev.map(|p| p != c).unwrap_or(true);
        }
        changed
    }

    // ---------- forge ----------

    async fn refresh_forge(
        self: &Arc<Self>,
        goal: &Goal,
        max_age: Duration,
        emit_changes: bool,
        project: &Path,
    ) {
        let mut jobs = Vec::new();
        for r in &goal.file.repos {
            let wt = goal.dir.join(r);
            let Some(branch) = crate::git::current_branch(&wt) else {
                continue;
            };
            let key = (wt.clone(), branch.clone());
            let fresh = self
                .forge
                .lock()
                .unwrap()
                .get(&key)
                .map(|e| crate::paths::now_ms() - e.fetched < max_age.as_millis() as i64)
                .unwrap_or(false);
            if fresh {
                continue;
            }
            let me = self.clone();
            let slug = goal.file.slug.clone();
            let repo = r.clone();
            let project = project.to_path_buf();
            jobs.push(tokio::spawn(async move {
                let res = forge::lookup(&wt, &branch).await;
                let mut map = me.forge.lock().unwrap();
                let e = map.entry(key).or_default();
                let before = e.last_ok.clone();
                e.fetched = crate::paths::now_ms();
                match res {
                    Ok(pr) => {
                        e.last_ok = Some(pr.clone());
                        e.ok_at = e.fetched;
                        e.error = None;
                        drop(map);
                        if emit_changes {
                            forge_events(&project, &slug, &repo, before.flatten(), pr);
                        }
                    }
                    Err(err) => e.error = Some(format!("{err:#}")),
                }
            }));
        }
        for j in jobs {
            let _ = j.await;
        }
    }

    // ---------- the poll loop ----------

    /// The harnesses' state, gathered at most about once a second.
    async fn ext(&self) -> Ext {
        if let Some((at, e)) = self.ext_cache.lock().unwrap().as_ref() {
            if at.elapsed() < Duration::from_millis(1000) {
                return e.clone();
            }
        }
        let prev = self
            .ext_cache
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, e)| e.clone());
        let e = gather_async(prev).await;
        *self.ext_cache.lock().unwrap() = Some((std::time::Instant::now(), e.clone()));
        e
    }

    async fn poll_once(self: &Arc<Self>) {
        let prev = self
            .ext_cache
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, e)| e.clone());
        let ext = gather_async(prev).await;
        *self.ext_cache.lock().unwrap() = Some((std::time::Instant::now(), ext.clone()));
        let first = !self.baseline.swap(true, Ordering::SeqCst);
        let mut changed = false;
        self.note_turns(&ext);
        self.follow_outside_turns().await;
        for root in projects() {
            let Ok(project) = Project::open(&root) else {
                continue;
            };
            for goal in project.goals() {
                if goal.file.state == GoalState::Active {
                    changed |= self.refresh_changes(&project, &goal);
                }
                let views = self.session_views(&project, &goal, &ext, false);
                for v in views {
                    let prev = self
                        .seen
                        .lock()
                        .unwrap()
                        .insert(v.id.clone(), v.activity.clone());
                    changed |= prev.as_deref() != Some(v.activity.as_str());
                    if first || v.place == "hosted" {
                        continue; // Hosted sessions report their own events.
                    }
                    let sref = SessionRef {
                        id: v.id.clone(),
                        harness: v.harness.clone(),
                        place: v.place.clone(),
                        activity: v.activity.clone(),
                    };
                    let ev = |name: &str, data: Value| {
                        emit(Event::new(
                            name,
                            &project.root,
                            Some(&goal.file.slug),
                            Some(sref.clone()),
                            data,
                        ))
                    };
                    match prev {
                        None if v.place != "ended" && v.place != "unknown" => {
                            ev("session.started", json!({}))
                        }
                        Some(before) if before != v.activity => match v.activity.as_str() {
                            "working" => ev("session.working", json!({})),
                            "waiting" => {
                                ev("session.waiting", json!({"message": v.waiting_message}))
                            }
                            "unread" => {
                                let msg = self
                                    .session_views(&project, &goal, &ext, true)
                                    .into_iter()
                                    .find(|x| x.id == v.id)
                                    .and_then(|x| x.last_message);
                                ev("session.done", json!({"message": msg}))
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
        }
        if changed {
            crate::changes::notify();
        }
    }

    /// A hosted turn the agent started itself, once quiet: its message comes from the store.
    async fn follow_outside_turns(&self) {
        let quiet: Vec<Arc<Hosted>> = self
            .hosted
            .lock()
            .unwrap()
            .values()
            .filter(|h| h.alive() && h.outside_turn_quiet(Duration::from_secs(2)))
            .cloned()
            .collect();
        for hs in quiet {
            let Ok(project) = Project::open(&hs.project) else {
                continue;
            };
            let Ok(h) = harness::for_project(&project) else {
                continue;
            };
            let (id, dir) = (hs.id(), hs.goal_dir.clone());
            let msg = tokio::task::spawn_blocking(move || h.last_message(&id, &dir))
                .await
                .ok()
                .flatten();
            if let Some(m) = msg {
                hs.outside_turn_ended(m);
            }
        }
    }

    /// A session docket does not host that went from busy to idle ended a turn:
    /// record when, unless its harness keeps that itself.
    fn note_turns(&self, ext: &Ext) {
        for o in &ext.observed {
            let prev = self.busy.lock().unwrap().insert(o.id.clone(), o.busy);
            if prev != Some(true) || o.busy || self.hosted.lock().unwrap().contains_key(&o.id) {
                continue;
            }
            if o.turn_ended_at.is_none() {
                if let Some((dir, mut rec)) = record_for(&o.cwd, &o.id, o.harness) {
                    rec.turn_ended_at = Some(crate::paths::now_ms());
                    let _ = rec.save(&dir);
                }
            }
            if let Some(hk) = self.hooks.lock().unwrap().get_mut(&o.id) {
                hk.waiting = None;
            }
        }
    }

    async fn forge_once(self: &Arc<Self>) {
        for root in projects() {
            let Ok(project) = Project::open(&root) else {
                continue;
            };
            for goal in project.goals() {
                if goal.file.state == GoalState::Active {
                    self.refresh_forge(
                        &goal,
                        FORGE_POLL - Duration::from_secs(5),
                        true,
                        &project.root,
                    )
                    .await;
                }
            }
        }
        crate::changes::notify();
    }

    /// Hosted sessions that were running a turn when `dk serve` last stopped lost that turn.
    fn mark_interrupted(&self) {
        for root in projects() {
            let Ok(project) = Project::open(&root) else {
                continue;
            };
            for goal in project.goals() {
                for mut r in goal.records() {
                    if r.hosted
                        && matches!(r.activity.as_deref(), Some("working") | Some("waiting"))
                    {
                        r.activity = Some("interrupted".into());
                        r.request = None;
                        let _ = r.save(&goal.dir);
                        let sref = SessionRef {
                            id: r.id.clone(),
                            harness: r.harness.clone(),
                            place: "ended".into(),
                            activity: "interrupted".into(),
                        };
                        emit(Event::new(
                            "session.interrupted",
                            &project.root,
                            Some(&goal.file.slug),
                            Some(sref),
                            json!({"message": "dk serve stopped during a turn"}),
                        ));
                    }
                }
            }
        }
    }

    // ---------- requests ----------

    fn resolve(&self, project: &Project, ext: &Ext, handle: &str) -> Result<(Goal, SessionView)> {
        let all = self.all_ids(project, ext);
        let mut found = Vec::new();
        for goal in project.goals() {
            for mut v in self.session_views(project, &goal, ext, true) {
                let bare = v.id.strip_prefix("ses_").unwrap_or(&v.id).to_string();
                if v.id.starts_with(handle) || bare.starts_with(handle) {
                    v.handle = handle_of(&v.id, &all);
                    found.push((goal.clone(), v));
                }
            }
        }
        if found.is_empty() {
            let own = &project.config.harness;
            for goal in project.goals() {
                for r in goal.records() {
                    let bare = r.id.strip_prefix("ses_").unwrap_or(&r.id);
                    if &r.harness != own && (r.id.starts_with(handle) || bare.starts_with(handle)) {
                        bail!(
                            "session {handle} belongs to {}; this project uses {own}",
                            r.harness
                        );
                    }
                }
            }
        }
        match found.len() {
            0 => bail!("no session {handle:?} in this project"),
            1 => Ok(found.pop().unwrap()),
            n => bail!("{handle:?} matches {n} sessions; type more of its ID"),
        }
    }

    /// Clear a session's `closed` mark: it is in use again.
    fn reopen(&self, goal: &Goal, id: &str) {
        if let Some(mut r) = SessionRecord::load(&goal.dir, id) {
            if r.closed.take().is_some() {
                let _ = r.save(&goal.dir);
            }
        }
    }

    fn mark_seen(&self, goal: &Goal, id: &str) {
        if let Some(h) = self.hosted.lock().unwrap().get(id) {
            h.mark_seen();
            return;
        }
        if let Some(mut r) = SessionRecord::load(&goal.dir, id) {
            r.last_seen = Some(crate::paths::now_ms());
            let _ = r.save(&goal.dir);
        }
    }

    async fn start_hosted(
        self: &Arc<Self>,
        project: &Project,
        goal: &Goal,
        harness: &str,
        start: Start,
    ) -> Result<Arc<Hosted>> {
        let h = harness::for_project(project)?;
        if harness != h.name() {
            bail!(
                "this session belongs to {harness}; this project uses {}",
                h.name()
            );
        }
        let adapter = h.commands().adapter.clone();
        let h = Hosted::start(
            adapter,
            harness,
            project.root.clone(),
            goal.file.slug.clone(),
            goal.dir.clone(),
            start,
        )
        .await?;
        self.hosted.lock().unwrap().insert(h.id(), h.clone());
        Ok(h)
    }

    /// Where a session runs besides docket, if anywhere.
    fn live_elsewhere(&self, ext: &Ext, v: &SessionView) -> Option<String> {
        match v.place.as_str() {
            "pane" => Some(format!(
                "a TUI in tmux pane {}",
                v.pane.clone().unwrap_or_default()
            )),
            "terminal" => Some(format!("a TUI outside tmux (pid {})", v.pid.unwrap_or(0))),
            "background" => Some(format!(
                "{}'s background process",
                harness::label(&v.harness)
            )),
            // A session in its harness's shared service has the harness's name as its place.
            p if p == v.harness && (v.activity == "working" || v.activity == "waiting") => Some(
                format!("{}'s service, running a turn", harness::label(&v.harness)),
            ),
            _ => {
                let _ = ext;
                None
            }
        }
    }

    pub async fn request(self: &Arc<Self>, req: Value) -> Result<Value> {
        let cmd = req["cmd"].as_str().unwrap_or("");
        if cmd == "ping" {
            return Ok(json!({"pid": std::process::id()}));
        }
        if cmd == "hook" {
            self.hook(&req);
            return Ok(json!({}));
        }
        if cmd == "projects" {
            let list: Vec<Value> = projects()
                .into_iter()
                .filter(|r| r.join("docket.toml").is_file())
                .map(|r| {
                    let name = r
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    json!({"root": r, "name": name})
                })
                .collect();
            return Ok(json!({"projects": list}));
        }
        if cmd == "stop" {
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                std::process::exit(0);
            });
            return Ok(json!({}));
        }
        let root = PathBuf::from(
            req["project"]
                .as_str()
                .ok_or_else(|| anyhow!("missing project"))?,
        );
        let project = Project::open(&root)?;
        harness::for_project(&project)?;
        register(&project.root)?;
        if cmd == "emit" {
            let ev: Event = serde_json::from_value(req["event"].clone())?;
            emit(ev);
            return Ok(json!({}));
        }
        let ext = self.ext().await;
        self.note_turns(&ext);
        match cmd {
            "register" => Ok(json!({})),
            "ls" => {
                let goals = project.goals();
                for g in &goals {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(12),
                        self.refresh_forge(g, FORGE_POLL, true, &project.root),
                    )
                    .await;
                }
                let all = self.all_ids(&project, &ext);
                let mut views: Vec<GoalView> = goals
                    .iter()
                    .map(|g| self.goal_view(&project, g, &ext, false, &all))
                    .collect();
                views.sort_by_key(|g| match g.status.as_str() {
                    "needs-you" => 0,
                    "incomplete" | "closing" => 1,
                    "working" => 2,
                    "merged" => 3,
                    _ => 4,
                });
                Ok(serde_json::to_value(views)?)
            }
            "show" => {
                let target = req["target"].as_str().unwrap_or("");
                let mark = req["mark_seen"].as_bool().unwrap_or(true);
                let all = self.all_ids(&project, &ext);
                // An exact slug wins; a prefix that names both a goal's ID and a session is refused.
                let goal = match project.goal(target) {
                    Ok(g) => Some(g),
                    Err(_) => match project.goal_by_id(target)? {
                        Some(g) => {
                            if let Ok((_, s)) = self.resolve(&project, &ext, target) {
                                bail!(
                                    "{target:?} names goal {} ({}) and session {}; type more of the one you mean",
                                    project.goal_handle(&g.file.slug),
                                    g.file.slug,
                                    s.handle
                                );
                            }
                            Some(g)
                        }
                        None => None,
                    },
                };
                if let Some(goal) = goal {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(12),
                        self.refresh_forge(&goal, FORGE_POLL, true, &project.root),
                    )
                    .await;
                    let v = self.goal_view(&project, &goal, &ext, true, &all);
                    if mark {
                        for s in &v.sessions {
                            self.mark_seen(&goal, &s.id);
                        }
                    }
                    return Ok(json!({"goal": v}));
                }
                let (goal, v) = self.resolve(&project, &ext, target)?;
                if mark {
                    self.mark_seen(&goal, &v.id);
                }
                Ok(json!({"session": v}))
            }
            // `start` connects a session without a prompt; `run` also sends one.
            "run" | "start" => {
                let prompting = cmd == "run";
                let goal = project.goal_ref(req["slug"].as_str().unwrap_or(""))?;
                let slug = goal.file.slug.as_str();
                if goal.file.state != GoalState::Active {
                    bail!("goal {slug} is not active");
                }
                let harness = project.config.harness.clone();
                if let Some(asked) = req["harness"].as_str().filter(|h| !h.is_empty()) {
                    if asked != harness {
                        bail!(
                            "the harness is set per project: harness = {harness:?} in docket.toml"
                        );
                    }
                }
                let prompt = match req["prompt"].as_str().map(str::trim) {
                    Some(p) if !p.is_empty() => p.to_string(),
                    _ => crate::cli::DEFAULT_PROMPT.to_string(),
                };
                let h = self
                    .start_hosted(&project, &goal, &harness, Start::New)
                    .await?;
                let sref = SessionRef {
                    id: h.id(),
                    harness: harness.clone(),
                    place: "hosted".into(),
                    activity: if prompting { "working" } else { "idle" }.into(),
                };
                emit(Event::new(
                    "session.started",
                    &project.root,
                    Some(slug),
                    Some(sref),
                    json!({}),
                ));
                if prompting {
                    h.prompt(prompt);
                }
                let all = self.all_ids(&project, &ext);
                Ok(json!({
                    "id": h.id(),
                    "handle": handle_of(&h.id(), &all),
                    // What to send when the first prompt is left empty.
                    "default_prompt": crate::cli::DEFAULT_PROMPT,
                }))
            }
            "reply" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                let text = req["text"].as_str().unwrap_or("");
                if let Some(expect) = req.get("expect").filter(|e| !e.is_null()) {
                    let now = request_key(v.request.as_ref());
                    if expect.as_str() != Some(now.as_str()) {
                        bail!(
                            "STALE: {}; nothing was sent",
                            match &v.request {
                                Some(r) => format!("the session now asks: {}", r.message),
                                None => "the request you were answering is gone".to_string(),
                            }
                        );
                    }
                }
                let live = self
                    .hosted
                    .lock()
                    .unwrap()
                    .get(&v.id)
                    .cloned()
                    .filter(|h| h.alive());
                let h = match live {
                    Some(h) => h,
                    None if v.hosted => {
                        if let Some(w) = self.live_elsewhere(&ext, &v) {
                            bail!("session {} runs in {w}; answer it there (`dk open {}`)", v.handle, v.handle);
                        }
                        self.start_hosted(&project, &goal, &v.harness, Start::Load(v.id.clone())).await?
                    }
                    None => bail!(
                        "session {} is not hosted by docket, so dk reply cannot reach it; use `dk open {}`, or `dk host {}` once it runs nowhere",
                        v.handle,
                        v.handle,
                        v.handle
                    ),
                };
                h.mark_seen();
                let what = h.reply(text).await?;
                Ok(json!({"result": what}))
            }
            "cancel" => {
                let (_, v) = self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                let h = self
                    .hosted
                    .lock()
                    .unwrap()
                    .get(&v.id)
                    .cloned()
                    .filter(|h| h.alive())
                    .ok_or_else(|| anyhow!("session {} is not hosted by docket", v.handle))?;
                h.cancel().await?;
                Ok(json!({}))
            }
            "history" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                let h = harness::for_project(&project)?;
                let before = req["before"].as_str().map(str::to_string);
                let limit = req["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
                let (id, dir) = (v.id.clone(), goal.dir.clone());
                let first_page = before.is_none();
                let read = tokio::task::spawn_blocking(move || {
                    h.history(&id, &dir, before.as_deref(), limit)
                })
                .await
                .map_err(|e| anyhow!("reading the conversation: {e}"))?;
                // A session that said something but whose store has nothing: the store is not where docket looks.
                let read = read.and_then(|page| {
                    if page.messages.is_empty() && page.before.is_none() && v.last_message.is_some()
                    {
                        Err(format!(
                            "{} has no conversation stored for this session",
                            harness::label(&v.harness)
                        ))
                    } else {
                        Ok(page)
                    }
                });
                match read {
                    Ok(mut page) => {
                        // A running hosted turn shows as live progress, after its prompt.
                        let running = v.place == "hosted"
                            && matches!(v.activity.as_str(), "working" | "waiting");
                        if running && first_page {
                            if let Some(i) = page
                                .messages
                                .iter()
                                .rposition(|m| m.role == harness::Role::You)
                            {
                                page.messages.truncate(i + 1);
                            }
                        }
                        Ok(json!({"messages": page.messages, "before": page.before}))
                    }
                    Err(e) => Ok(json!({"messages": [], "before": null, "error": e})),
                }
            }
            "seen" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                self.mark_seen(&goal, &v.id);
                crate::changes::notify();
                Ok(json!({}))
            }
            "repos" => {
                Ok(json!({"repos": project.repo_names(), "harness": project.config.harness}))
            }
            "new" => {
                let slug = req["slug"].as_str().unwrap_or("").to_string();
                let text = req["text"].as_str().unwrap_or("").to_string();
                let repos: Vec<String> = req["repos"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let source = req["source"].as_str().map(String::from);
                let p2 = project.clone();
                let (s2, t2, r2) = (slug.clone(), text.clone(), repos.clone());
                let goal = tokio::task::spawn_blocking(move || {
                    crate::workspace::create_goal(
                        &p2,
                        &crate::workspace::NewGoal {
                            slug: &s2,
                            text: &t2,
                            repos: &r2,
                            source: source.as_deref(),
                        },
                    )
                })
                .await??;
                for r in &repos {
                    emit(Event::new(
                        "worktree.created",
                        &project.root,
                        Some(&slug),
                        None,
                        json!({"repo": r, "path": goal.dir.join(r), "branch": slug}),
                    ));
                }
                emit(Event::new(
                    "goal.created",
                    &project.root,
                    Some(&slug),
                    None,
                    json!({"title": goal.file.title, "repos": repos}),
                ));
                Ok(json!({"dir": goal.dir, "repos": repos, "handle": project.goal_handle(&slug)}))
            }
            "add" => {
                let repos: Vec<String> = req["repos"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let slug = project
                    .goal_ref(req["slug"].as_str().unwrap_or(""))?
                    .file
                    .slug;
                let lock = self.goal_lock(&project.goal_dir(&slug));
                let _held = lock.lock().await;
                // Read again under the lock: a `dk done` or `dk add` may have changed it meanwhile.
                let mut goal = project.goal(&slug)?;
                let (p2, r2) = (project.clone(), repos.clone());
                let goal = tokio::task::spawn_blocking(move || {
                    crate::workspace::add_repos(&p2, &mut goal, &r2).map(|_| goal)
                })
                .await??;
                crate::changes::notify();
                for r in &repos {
                    emit(Event::new(
                        "worktree.created",
                        &project.root,
                        Some(&slug),
                        None,
                        json!({"repo": r, "path": goal.dir.join(r), "branch": slug}),
                    ));
                }
                Ok(json!({"slug": slug, "dir": goal.dir, "repos": repos}))
            }
            "done" => {
                let slug = req["slug"].as_str().unwrap_or("").to_string();
                let force = req["force"].as_bool().unwrap_or(false);
                let lock = self.goal_lock(&project.goal_dir(&project.goal_slug(&slug)?));
                let _held = lock.lock().await;
                self.done(&project, &ext, &slug, force).await
            }
            "close" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                let cancel = req["cancel"].as_bool().unwrap_or(false);
                let hosted = self
                    .hosted
                    .lock()
                    .unwrap()
                    .get(&v.id)
                    .cloned()
                    .filter(|h| h.alive());
                let busy = matches!(v.activity.as_str(), "working" | "waiting");
                let mut stopped = false;
                if let Some(h) = hosted {
                    if busy && !cancel {
                        bail!(
                            "session {} is running a turn; wait for it to end, or `dk close {} --cancel` to cut it off",
                            v.handle,
                            v.handle
                        );
                    }
                    if busy {
                        h.cancel().await?;
                        h.wait_idle().await;
                    }
                    h.close(true).await;
                    self.hosted.lock().unwrap().remove(&v.id);
                    stopped = true;
                } else if busy {
                    let place = self
                        .live_elsewhere(&ext, &v)
                        .unwrap_or_else(|| "its harness".into());
                    bail!(
                        "session {} is {} in {place}; close it once its turn ends",
                        v.handle,
                        if v.activity == "working" {
                            "working"
                        } else {
                            "waiting on you"
                        }
                    );
                }
                let mut r =
                    SessionRecord::load(&goal.dir, &v.id).unwrap_or_else(|| SessionRecord {
                        id: v.id.clone(),
                        harness: v.harness.clone(),
                        created: crate::paths::now_ms(),
                        ..Default::default()
                    });
                let now = crate::paths::now_ms();
                r.closed = Some(now);
                r.last_seen = Some(now);
                r.save(&goal.dir)?;
                Ok(json!({"handle": v.handle, "stopped": stopped}))
            }
            "locate" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                self.mark_seen(&goal, &v.id);
                self.reopen(&goal, &v.id);
                Ok(json!({"session": v, "goal_dir": goal.dir}))
            }
            "release" => {
                let (_, v) = self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                let h = self
                    .hosted
                    .lock()
                    .unwrap()
                    .get(&v.id)
                    .cloned()
                    .filter(|h| h.alive());
                if let Some(h) = h {
                    if req["cancel"].as_bool().unwrap_or(false) {
                        h.cancel().await?;
                    }
                    h.wait_idle().await;
                    h.close(false).await;
                    self.hosted.lock().unwrap().remove(&v.id);
                }
                Ok(json!({}))
            }
            "host" => {
                let (goal, v) =
                    self.resolve(&project, &ext, req["session"].as_str().unwrap_or(""))?;
                if self
                    .hosted
                    .lock()
                    .unwrap()
                    .get(&v.id)
                    .map(|h| h.alive())
                    .unwrap_or(false)
                {
                    bail!("session {} is already hosted by docket", v.handle);
                }
                if let Some(w) = self.live_elsewhere(&ext, &v) {
                    bail!(
                        "session {} still runs in {w}; exit it there first",
                        v.handle
                    );
                }
                let h = self
                    .start_hosted(&project, &goal, &v.harness, Start::Load(v.id.clone()))
                    .await?;
                Ok(json!({"id": h.id(), "handle": v.handle}))
            }
            "goal_check" => {
                let goal = project.goal_ref(req["slug"].as_str().unwrap_or(""))?;
                let _ = tokio::time::timeout(
                    Duration::from_secs(15),
                    self.refresh_forge(&goal, Duration::ZERO, false, &project.root),
                )
                .await;
                let all = self.all_ids(&project, &ext);
                Ok(serde_json::to_value(
                    self.goal_view(&project, &goal, &ext, false, &all),
                )?)
            }
            other => bail!("unknown request {other:?}"),
        }
    }

    /// The lock of the goal in `dir`, made on first use.
    fn goal_lock(&self, dir: &Path) -> Arc<tokio::sync::Mutex<()>> {
        self.goal_locks
            .lock()
            .unwrap()
            .entry(dir.to_path_buf())
            .or_default()
            .clone()
    }

    /// `dk done`: check, stop the goal's sessions, remove its worktrees, archive it.
    async fn done(
        self: &Arc<Self>,
        project: &Project,
        ext: &Ext,
        slug: &str,
        force: bool,
    ) -> Result<Value> {
        let slug = &project.goal_slug(slug)?;
        let mut goal = match project.goal(slug) {
            Ok(g) => g,
            Err(e) => {
                // A close that stopped after archiving: only the folder is left.
                let dir = project.goal_dir(slug);
                if dir.exists() && project.archive_dir().join(slug).join(".goal").exists() {
                    std::fs::remove_dir_all(&dir)?;
                    return Ok(
                        json!({"closed": true, "notes": [format!("Finished closing {slug}.")]}),
                    );
                }
                return Err(e);
            }
        };
        let _ = tokio::time::timeout(
            Duration::from_secs(15),
            self.refresh_forge(&goal, Duration::ZERO, false, &project.root),
        )
        .await;
        let all = self.all_ids(project, ext);
        let check = self.goal_view(project, &goal, ext, false, &all);
        let (p2, g2) = (project.clone(), goal.clone());
        let plan =
            tokio::task::spawn_blocking(move || crate::workspace::done_plan(&p2, &g2, &check))
                .await?;
        if !plan.reasons.is_empty() && !force {
            return Ok(json!({"closed": false, "reasons": plan.reasons}));
        }
        goal.set_state(GoalState::Closing)?;
        crate::changes::notify();
        let mut notes = self.close_goal_sessions(project, &goal, ext, force).await?;
        let (p2, g2) = (project.clone(), goal.clone());
        let removed = tokio::task::spawn_blocking(move || {
            crate::workspace::remove_goal(&p2, &g2, &plan.checks, &plan.delete_remote, force)
        })
        .await?
        .context("removing the goal's worktrees")?;
        notes.extend(removed);
        emit(Event::new(
            "goal.done",
            &project.root,
            Some(slug),
            None,
            json!({"forced": force}),
        ));
        Ok(json!({
            "closed": true,
            "reasons": plan.reasons,
            "notes": notes,
            "archive": project.archive_dir().join(slug),
        }))
    }

    /// Close a goal's hosted sessions; with `force`, cancel running turns and stop its TUIs.
    async fn close_goal_sessions(
        self: &Arc<Self>,
        project: &Project,
        goal: &Goal,
        ext: &Ext,
        force: bool,
    ) -> Result<Vec<String>> {
        {
            let mut notes = Vec::new();
            let hosted: Vec<Arc<Hosted>> = self
                .hosted
                .lock()
                .unwrap()
                .values()
                .filter(|h| h.goal_dir == goal.dir)
                .cloned()
                .collect();
            for h in hosted {
                let busy = matches!(h.activity().as_str(), "working" | "waiting");
                if busy && !force {
                    bail!("session {} is running a turn", h.id());
                }
                if busy {
                    let _ = h.cancel().await;
                }
                h.close(false).await;
                self.hosted.lock().unwrap().remove(&h.id());
                notes.push(format!("closed hosted session {}", h.id()));
            }
            if force {
                let h = harness::for_project(project)?;
                let running: Vec<Observed> = ext
                    .observed
                    .iter()
                    .filter(|o| o.harness == h.name() && o.cwd.starts_with(&goal.dir))
                    .cloned()
                    .collect();
                for o in running {
                    let h = h.clone();
                    if let Ok(Some(note)) = tokio::task::spawn_blocking(move || h.stop(&o)).await {
                        notes.push(note);
                    }
                }
            }
            Ok(notes)
        }
    }

    /// A report from a harness's hook. Reports from a harness other than the project's are ignored.
    fn hook(&self, req: &Value) {
        let id = req["session_id"].as_str().unwrap_or("").to_string();
        if id.is_empty() || self.hosted.lock().unwrap().contains_key(&id) {
            return;
        }
        let cwd = PathBuf::from(req["cwd"].as_str().unwrap_or(""));
        let Ok(project) = Project::find(&cwd) else {
            return;
        };
        let Ok(h) = harness::for_project(&project) else {
            return;
        };
        if req["harness"].as_str() != Some(h.name()) {
            return;
        }
        let Some(report) = h.hook_report(req) else {
            return;
        };
        let mut hooks = self.hooks.lock().unwrap();
        let hk = hooks.entry(id.clone()).or_default();
        match report {
            HookReport::Waiting(msg) => hk.waiting = Some(msg),
            HookReport::Cleared => hk.waiting = None,
            HookReport::Prompted | HookReport::TurnEnded => {
                hk.waiting = None;
                drop(hooks);
                if let Some((goal_dir, mut rec)) = record_for(&cwd, &id, h.name()) {
                    let now = crate::paths::now_ms();
                    if report == HookReport::TurnEnded {
                        rec.turn_ended_at = Some(now);
                    } else {
                        rec.last_seen = Some(now);
                    }
                    let _ = rec.save(&goal_dir);
                }
            }
        }
    }
}

fn ended_activity(rec: &SessionRecord) -> String {
    match rec.activity.as_deref() {
        Some("interrupted") => "interrupted".into(),
        Some("error") => "error".into(),
        _ if rec.unread() => "unread".into(),
        _ => "idle".into(),
    }
}

/// The goal folder containing `cwd` and the session's record there,
/// when `harness` is the project's harness: docket keeps no records of foreign sessions.
fn record_for(cwd: &Path, id: &str, harness: &str) -> Option<(PathBuf, SessionRecord)> {
    let project = Project::find(cwd).ok()?;
    if project.config.harness != harness {
        return None;
    }
    let slug = project.goal_containing(cwd)?;
    let dir = project.goal_dir(&slug);
    let rec = SessionRecord::load(&dir, id).unwrap_or_else(|| SessionRecord {
        id: id.into(),
        harness: harness.into(),
        created: crate::paths::now_ms(),
        ..Default::default()
    });
    Some((dir, rec))
}

fn forge_events(project: &Path, slug: &str, repo: &str, before: Option<Pr>, after: Option<Pr>) {
    let Some(a) = after else { return };
    let data =
        json!({"repo": repo, "number": a.number, "url": a.url, "state": a.state, "ci": a.ci});
    let ev = |name: &str| emit(Event::new(name, project, Some(slug), None, data.clone()));
    match &before {
        None => {
            if a.state == "open" {
                ev("pr.opened")
            }
        }
        Some(b) => {
            if b.state != "merged" && a.state == "merged" {
                ev("pr.merged");
            }
            if b.ci != a.ci {
                match a.ci.as_str() {
                    "failing" => ev("ci.failed"),
                    "passing" => ev("ci.passed"),
                    _ => {}
                }
            }
        }
    }
}

async fn serve_conn(server: Arc<Server>, stream: UnixStream) {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(req) => match server.request(req).await {
                Ok(data) => json!({"ok": true, "data": data}),
                Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
            },
            Err(e) => json!({"ok": false, "error": format!("bad request: {e}")}),
        };
        let mut out = serde_json::to_vec(&resp).unwrap_or_default();
        out.push(b'\n');
        if w.write_all(&out).await.is_err() {
            break;
        }
    }
}

/// Run the server in this process until stopped.
pub async fn run() -> Result<()> {
    let sock = crate::paths::socket_path();
    std::fs::create_dir_all(crate::paths::state_dir())?;
    if sock.exists() {
        if UnixStream::connect(&sock).await.is_ok() {
            bail!("dk serve is already running ({})", sock.display());
        }
        std::fs::remove_file(&sock)?;
    }
    let listener = UnixListener::bind(&sock)?;
    let server = Arc::new(Server::default());
    server.mark_interrupted();
    eprintln!(
        "{} dk serve listening on {}",
        crate::paths::now_rfc3339(),
        sock.display()
    );

    let s = server.clone();
    tokio::spawn(async move {
        loop {
            s.poll_once().await;
            tokio::time::sleep(POLL).await;
        }
    });
    let _ = std::fs::remove_file(crate::paths::web_file());
    tokio::spawn(crate::web::serve(server.clone()));
    let s = server.clone();
    tokio::spawn(async move {
        loop {
            s.forge_once().await;
            tokio::time::sleep(FORGE_POLL).await;
        }
    });
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(serve_conn(server.clone(), stream));
    }
}

/// What a reply from the web UI was answering: an open request, or none.
pub fn request_key(r: Option<&crate::project::Request>) -> String {
    match r {
        Some(r) => format!("{}:{}", r.kind, r.message),
        None => "none".into(),
    }
}
