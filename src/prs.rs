//! The pull requests of a workspace (docs/specs/prs.md): which ones it has, what became of them, and when to look.
//!
//! `<workspace>/.docket/prs.json` is the record. A look asks the forge (`forge`), compares the answer with the record,
//! writes it, and then emits an event for each thing that happened.

use crate::config::{self, UserConfig};
use crate::forge::{self, Answer, Checks, Review, State};
use crate::git::git;
use crate::space::{self, Kind, Space, WorkspaceToml};
use crate::{events, inventory, paths};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const DEFAULT_INTERVAL: u64 = 60;
/// A quiet workspace is looked at once in so many intervals.
const QUIET: u32 = 5;

/// The two looks that settle an outcome are at least this far apart.
fn settle() -> Duration {
    paths::timeout(30)
}

/// How long a workspace is looked at often after a turn ended in it or a head changed.
fn busy_after() -> Duration {
    paths::timeout(600)
}

// ---------- the record ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Found,
    CreatedFrom,
    Added,
}

/// The outcome of the checks seen last.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Outcome {
    head: String,
    checks: Checks,
    since: String,
    /// The outcome an event was last emitted for, on this head and since the checks last ran.
    told: Option<Checks>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pr {
    pub url: String,
    pub repo: Option<String>,
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub head: String,
    pub state: State,
    pub draft: bool,
    pub checks: Option<Checks>,
    pub review: Option<Review>,
    pub source: Source,
    /// When it was opened, as the forge writes it; empty until it has answered.
    #[serde(default)]
    pub created: String,
    /// When the forge last answered for it; never, for one a workspace was just made from.
    pub seen: Option<String>,
    /// Why the forge did not answer for it the last time.
    pub error: Option<String>,
    outcome: Option<Outcome>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Repo {
    /// `gh` or `glab`; `null` when nothing is asked, and `note` says why.
    forge: Option<String>,
    branch: String,
    looked: String,
    error: Option<String>,
    note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Record {
    prs: Vec<Pr>,
    #[serde(default)]
    repos: BTreeMap<String, Repo>,
}

fn file(sp: &Space) -> PathBuf {
    sp.docket_dir().join("prs.json")
}

fn load(sp: &Space) -> Result<Record> {
    match std::fs::read_to_string(file(sp)) {
        Ok(s) => serde_json::from_str(&s).context("it is not a record of PRs"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(e.into()),
    }
}

fn save(sp: &Space, r: &Record) -> Result<()> {
    paths::write_atomic(&file(sp), &serde_json::to_string_pretty(r)?)
        .with_context(|| format!("writing {}", file(sp).display()))
}

/// The record as the `watch` snapshot has it, or null.
pub fn snapshot(sp: &Space) -> Value {
    load(sp)
        .ok()
        .filter(|r| *r != Record::default())
        .map(|r| json!(r))
        .unwrap_or(Value::Null)
}

/// Record the PR that a workspace is being made from. The first look takes it as it is.
pub fn created_from(sp: &Space, url: &str, repo: &str, number: u64, branch: &str) -> Result<()> {
    let pr = Pr {
        url: url.into(),
        repo: Some(repo.into()),
        number,
        title: String::new(),
        branch: branch.into(),
        head: String::new(),
        state: State::Open,
        draft: false,
        checks: None,
        review: None,
        source: Source::CreatedFrom,
        created: String::new(),
        seen: None,
        error: None,
        outcome: None,
    };
    save(
        sp,
        &Record {
            prs: vec![pr],
            ..Default::default()
        },
    )
}

fn key(url: &str) -> Option<String> {
    forge::pr_url(url).map(|u| u.key())
}

// ---------- what happened ----------

/// Bring a known PR up to date with the forge's answer: the events this gives, each with the value before.
fn update(pr: &mut Pr, a: &Answer, now: DateTime<Utc>) -> Vec<(&'static str, Value)> {
    let first = pr.seen.is_none();
    let before = pr.clone();
    let time = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    pr.url = a.url.clone();
    pr.number = a.number;
    pr.title = a.title.clone();
    pr.branch = a.branch.clone();
    pr.head = a.head.clone();
    pr.state = a.state;
    pr.draft = a.draft;
    pr.checks = a.checks;
    pr.review = a.review;
    pr.created = a.created.clone();
    pr.seen = Some(time.clone());
    pr.error = None;
    let mut out = Vec::new();
    // One a workspace has by its branch is news as a whole; one it was given starts where it is.
    let given = first && pr.source != Source::Found;
    if !given && (first || before.state != pr.state) {
        let event = match pr.state {
            State::Open if first => "pr.opened",
            State::Open => "pr.reopened",
            State::Merged => "pr.merged",
            State::Closed => "pr.closed",
        };
        let previous = if first {
            Value::Null
        } else {
            json!(before.state)
        };
        out.push((event, previous));
    }
    if pr.state != State::Open {
        return out;
    }
    if !given && (first || before.review != pr.review) {
        let previous = json!(before.review);
        match pr.review {
            Some(Review::Approved) => out.push(("pr.approved", previous)),
            Some(Review::ChangesRequested) => out.push(("pr.changes_requested", previous)),
            _ => {}
        }
    }
    let last = pr.outcome.take().filter(|o| o.head == pr.head);
    pr.outcome = match pr.checks {
        // Running again: the same outcome is news once more.
        Some(Checks::Pending) => None,
        None => last,
        Some(checks) => {
            let mut o = match last {
                Some(o) if o.checks == checks => o,
                last => Outcome {
                    head: pr.head.clone(),
                    checks,
                    since: time,
                    told: last.and_then(|o| o.told),
                },
            };
            if given {
                o.told = Some(checks);
            } else if o.told != Some(checks) && is_settled(&o.since, now) {
                let event = match checks {
                    Checks::Fail => "pr.checks_failed",
                    _ => "pr.checks_passed",
                };
                out.push((event, json!(o.told)));
                o.told = Some(checks);
            }
            Some(o)
        }
    };
    out
}

fn is_settled(since: &str, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(since)
        .is_ok_and(|t| (now - t.to_utc()).to_std().is_ok_and(|d| d >= settle()))
}

impl Pr {
    fn new(repo: Option<String>, source: Source) -> Pr {
        Pr {
            url: String::new(),
            repo,
            number: 0,
            title: String::new(),
            branch: String::new(),
            head: String::new(),
            state: State::Open,
            draft: false,
            checks: None,
            review: None,
            source,
            created: String::new(),
            seen: None,
            error: None,
            outcome: None,
        }
    }

    fn event_data(&self, previous: Value) -> Value {
        json!({"url": self.url, "repo": self.repo, "number": self.number, "title": self.title,
            "branch": self.branch, "head": self.head, "state": self.state, "draft": self.draft,
            "checks": self.checks, "review": self.review, "source": self.source,
            "created": self.created, "seen": self.seen, "previous": previous})
    }

    /// Something about its checks is about to be known.
    fn is_moving(&self) -> bool {
        self.state == State::Open
            && self.error.is_none()
            && (self.checks == Some(Checks::Pending)
                || self
                    .outcome
                    .as_ref()
                    .is_some_and(|o| o.told != Some(o.checks)))
    }
}

// ---------- looking ----------

/// What is kept in memory of a workspace, by its folder.
#[derive(Default)]
struct Watched {
    /// Held for a whole look; when the last one started.
    looking: tokio::sync::Mutex<Option<Instant>>,
    pace: Mutex<Pace>,
}

#[derive(Default)]
struct Pace {
    /// When the last look was started.
    last: Option<Instant>,
    /// When a turn last ended or a head last changed.
    stirred: Option<Instant>,
    moving: bool,
    failed: bool,
}

fn watched(sp: &Space) -> Arc<Watched> {
    static ALL: OnceLock<Mutex<HashMap<PathBuf, Arc<Watched>>>> = OnceLock::new();
    let mut all = ALL.get_or_init(Default::default).lock().unwrap();
    all.retain(|dir, w| dir.is_dir() || Arc::strong_count(w) > 1);
    all.entry(sp.dir.clone()).or_default().clone()
}

/// Seconds between looks at a workspace where something is about to happen; 0 when looking is off.
fn interval() -> u64 {
    config::load_user()
        .ok()
        .and_then(|c| c.forge.interval)
        .unwrap_or(DEFAULT_INTERVAL)
}

/// The seconds after which even a quiet workspace is looked at again; none when looking is off.
pub fn at_the_latest() -> Option<u64> {
    Some(interval() * u64::from(QUIET)).filter(|s| *s > 0)
}

/// The states in which a workspace is looked at (docs/specs/projects.md, "States").
fn is_looked_at(state: &str) -> bool {
    matches!(state, "active" | "setup_failed")
}

pub fn active_workspaces(cfg: &UserConfig) -> Vec<Space> {
    inventory::projects(cfg)
        .into_iter()
        .filter(|p| p.available)
        .flat_map(|p| space::project_workspaces(&p.path))
        .filter(|s| is_looked_at(&s.state()))
        .collect()
}

/// Looks at every active workspace at the start, and then at each when it is due.
pub async fn run() {
    // Let dk serve finish starting before the first round.
    tokio::time::sleep(paths::timeout(2)).await;
    loop {
        let secs = interval();
        if secs > 0 {
            for sp in config::load_user()
                .map(|c| active_workspaces(&c))
                .unwrap_or_default()
            {
                if is_due(&sp, Duration::from_secs(secs)) {
                    tokio::spawn(look_or_log(sp));
                }
            }
        }
        // Not longer than a minute, so that a changed interval is noticed.
        tokio::time::sleep(Duration::from_secs(secs.clamp(1, 60))).await;
    }
}

fn is_due(sp: &Space, interval: Duration) -> bool {
    let w = watched(sp);
    // One that is being looked at has its next look later.
    if w.looking.try_lock().is_err() {
        return false;
    }
    let p = w.pace.lock().unwrap();
    let Some(last) = p.last else { return true };
    let stirred = p.stirred.is_some_and(|t| t.elapsed() < busy_after());
    let wait = if !p.failed && (p.moving || stirred) {
        interval
    } else {
        interval * QUIET
    };
    // The rounds do not come exactly an interval apart.
    last.elapsed() + interval / 10 >= wait
}

async fn look_or_log(sp: Space) {
    if let Err(e) = look(&sp).await {
        if is_looked_at(&sp.state()) {
            paths::log(&format!("looking for PRs of {}: {e:#}", sp.label()));
        }
    }
}

/// Look at once, because something happened in a workspace: it was made, or a turn ended there.
pub fn stirred(sp: &Space) {
    if sp.kind != Kind::Workspace || interval() == 0 {
        return;
    }
    watched(sp).pace.lock().unwrap().stirred = Some(Instant::now());
    if is_looked_at(&sp.state()) {
        tokio::spawn(look_or_log(sp.clone()));
    }
}

/// Look at the workspaces of a project that was just added: their records can be from days ago.
pub fn project_added(project: &Path) {
    if interval() == 0 {
        return;
    }
    for sp in space::project_workspaces(project) {
        if is_looked_at(&sp.state()) {
            tokio::spawn(look_or_log(sp));
        }
    }
}

/// Ask the forge about a workspace now. A look that started after this was called serves too.
pub async fn look(sp: &Space) -> Result<Record> {
    let asked = Instant::now();
    let w = watched(sp);
    let mut looking = w.looking.lock().await;
    if looking.is_some_and(|t| t > asked) {
        return load(sp);
    }
    let started = Instant::now();
    w.pace.lock().unwrap().last = Some(started);
    let res = look_now(sp, &w).await;
    if res.is_ok() {
        *looking = Some(started);
    } else {
        w.pace.lock().unwrap().failed = true;
    }
    res
}

/// What the forge answered for one look.
struct Answers {
    repos: BTreeMap<String, Repo>,
    /// The PRs of the checkouts' branches, with their repository.
    of_branches: Vec<(String, Answer)>,
    /// Recorded PRs that these did not have, by key.
    others: HashMap<String, Result<Answer>>,
    /// Open PRs for which the rest of the answer is missing, by key.
    incomplete: HashMap<String, String>,
}

async fn ask(sp: &Space, ws: &WorkspaceToml, known: &[Pr]) -> Result<Answers> {
    let project = sp
        .project
        .clone()
        .ok_or_else(|| anyhow!("{} is not a workspace", sp.label()))?;
    let pc = config::load_project(&project)?;
    let mut out = Answers {
        repos: BTreeMap::new(),
        of_branches: Vec::new(),
        others: HashMap::new(),
        incomplete: HashMap::new(),
    };
    for (name, rs) in &ws.repos {
        let checkout = space::checkout_path(&sp.dir, &rs.checkout);
        let mut repo = Repo {
            forge: None,
            branch: rs.branch.clone(),
            looked: paths::now_rfc3339(),
            error: None,
            note: None,
        };
        if !checkout.is_dir() {
            repo.error = Some(format!("no checkout at {}", checkout.display()));
            out.repos.insert(name.clone(), repo);
            continue;
        }
        if let Ok(b) = git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
            if b != "HEAD" && !b.is_empty() {
                repo.branch = b;
            }
        }
        let origin = git(&checkout, &["remote", "get-url", "origin"]).await.ok();
        let setting = pc.repos.get(name).and_then(|r| r.forge.as_deref());
        match forge::forge_of(setting.or(pc.forge.as_deref()), origin.as_deref()) {
            Err(e) => repo.note = Some(e.to_string()),
            Ok(f) => {
                repo.forge = Some(f.into());
                let host = origin
                    .as_deref()
                    .and_then(forge::host_of)
                    .unwrap_or_default();
                match forge::of_branch(f, &host, &checkout, &repo.branch).await {
                    Ok(list) => {
                        let mine = list
                            .into_iter()
                            .filter(|a| is_from(a, origin.as_deref()))
                            .map(|a| (name.clone(), a));
                        out.of_branches.extend(mine);
                    }
                    Err(e) => repo.error = Some(format!("{e:#}")),
                }
            }
        }
        out.repos.insert(name.clone(), repo);
    }
    let known_keys: Vec<_> = known.iter().filter_map(|p| key(&p.url)).collect();
    // What stays out of the record needs no more questions.
    out.of_branches
        .retain(|(_, a)| belongs(a, ws) || key(&a.url).is_some_and(|k| known_keys.contains(&k)));
    let answered: Vec<_> = out
        .of_branches
        .iter()
        .filter_map(|(_, a)| key(&a.url))
        .collect();
    for pr in known.iter().filter(|p| p.state != State::Merged) {
        let Some(u) = forge::pr_url(&pr.url) else {
            continue;
        };
        let off = pr.repo.as_ref().is_some_and(|r| {
            pc.repos
                .get(r)
                .and_then(|r| r.forge.as_deref())
                .or(pc.forge.as_deref())
                == Some("none")
        });
        if !off && !answered.contains(&u.key()) {
            let a = forge::one(&project, &pr.url, &u).await;
            out.others.insert(u.key(), a);
        }
    }
    let merged: Vec<_> = known
        .iter()
        .filter(|p| p.state == State::Merged)
        .filter_map(|p| key(&p.url))
        .collect();
    let all = out.of_branches.iter_mut().map(|(_, a)| a);
    for a in all.chain(out.others.values_mut().filter_map(|a| a.as_mut().ok())) {
        let Some(k) = key(&a.url).filter(|k| !merged.contains(k)) else {
            continue;
        };
        if a.state == State::Open {
            if let Err(e) = forge::complete(&project, a).await {
                out.incomplete.insert(k, format!("{e:#}"));
            }
        }
    }
    Ok(out)
}

/// Is a PR's branch in the repository a checkout has as its origin? A fork can have a branch of the same name.
fn is_from(a: &Answer, origin: Option<&str>) -> bool {
    let repo = origin.and_then(forge::reduce_remote);
    match (&a.from, repo.as_deref().and_then(|r| r.split_once('/'))) {
        // Without the host: ssh can have another name for it.
        (Some(from), Some((_, path))) => from == path,
        _ => !a.cross,
    }
}

/// Does a PR found by its branch belong to the workspace? Not one that was over before it was made.
fn belongs(a: &Answer, ws: &WorkspaceToml) -> bool {
    let time = |s: &str| DateTime::parse_from_rfc3339(s).ok();
    a.state == State::Open
        || matches!((time(&a.created), time(&ws.created)), (Some(pr), Some(ws)) if pr >= ws)
}

async fn look_now(sp: &Space, w: &Watched) -> Result<Record> {
    let ws = sp.workspace_toml()?;
    if !is_looked_at(&ws.state) {
        bail!("workspace {} is {}", sp.name, ws.state);
    }
    let old = load(sp).unwrap_or_else(|e| {
        paths::log(&format!("starting {} anew: {e:#}", file(sp).display()));
        Record::default()
    });
    // The forge can take a while; nothing but the look itself is held meanwhile.
    let Answers {
        repos,
        of_branches,
        mut others,
        incomplete,
    } = ask(sp, &ws, &old.prs).await?;
    let now = Utc::now();
    let mut new = Record {
        prs: old.prs.clone(),
        repos,
    };
    let mut happened = Vec::new();
    let mut take = |pr: &mut Pr, a: &Answer| {
        if let Some(e) = key(&a.url).and_then(|k| incomplete.get(&k)) {
            pr.error = Some(e.clone());
            return;
        }
        for (event, previous) in update(pr, a, now) {
            happened.push((event, pr.event_data(previous)));
        }
    };
    for (repo, a) in &of_branches {
        let k = key(&a.url);
        match new.prs.iter_mut().find(|p| key(&p.url) == k) {
            Some(pr) if pr.state == State::Merged => {}
            Some(pr) => {
                // One that was added belongs here by its branch as well by now, so it stays whatever is taken back.
                if pr.source == Source::Added && belongs(a, &ws) {
                    pr.source = Source::Found;
                }
                take(pr, a)
            }
            None => {
                let mut pr = Pr::new(Some(repo.clone()), Source::Found);
                take(&mut pr, a);
                match &pr.error {
                    // It is found again when the forge answers in full.
                    Some(e) => {
                        if let Some(r) = new.repos.get_mut(repo) {
                            r.error.get_or_insert_with(|| e.clone());
                        }
                    }
                    None => new.prs.push(pr),
                }
            }
        }
    }
    for pr in &mut new.prs {
        match key(&pr.url).and_then(|k| others.remove(&k)) {
            Some(Ok(a)) => take(pr, &a),
            Some(Err(e)) => pr.error = Some(format!("{e:#}")),
            None => {}
        }
    }
    save_if_same(sp, &ws, &new)?;
    {
        let mut p = w.pace.lock().unwrap();
        let head = |r: &Record, url: &str| {
            let pr = r.prs.iter().find(|p| p.url == url);
            pr.map(|p| p.head.clone())
        };
        if new
            .prs
            .iter()
            .any(|p| p.state == State::Open && head(&old, &p.url).as_ref() != Some(&p.head))
        {
            p.stirred = Some(Instant::now());
        }
        p.moving = new.prs.iter().any(Pr::is_moving);
        p.failed = new.failure().is_some();
    }
    for (event, data) in happened {
        events::emit(event, Some(sp), None, data);
    }
    if shown(&old) != shown(&new) {
        events::changed();
    }
    Ok(new)
}

/// Save what was asked for a workspace. By now it may be gone, going, or another one with its name: then nothing is
/// written, and its folder is never made again.
fn save_if_same(sp: &Space, ws: &WorkspaceToml, r: &Record) -> Result<()> {
    let is_same = sp
        .workspace_toml()
        .is_ok_and(|x| x.id == ws.id && is_looked_at(&x.state));
    if !is_same || !sp.docket_dir().is_dir() {
        bail!("{} is no longer active", sp.label());
    }
    save(sp, r)
}

/// A record without what only docket needs, to tell whether there is anything new to show. When a PR was seen is shown.
fn shown(r: &Record) -> Record {
    let mut r = r.clone();
    for p in &mut r.prs {
        p.outcome = None;
    }
    for x in r.repos.values_mut() {
        x.looked.clear();
    }
    r
}

impl Record {
    fn find(&self, key: &str) -> Option<&Pr> {
        self.prs
            .iter()
            .find(|p| self::key(&p.url).as_deref() == Some(key))
    }

    /// Why something in the last look was not answered.
    fn failure(&self) -> Option<&str> {
        self.prs
            .iter()
            .filter(|p| p.state != State::Merged)
            .find_map(|p| p.error.as_deref())
            .or_else(|| self.repos.values().find_map(|r| r.error.as_deref()))
    }
}

// ---------- requests ----------

/// `pr_ls`: the PRs of these workspaces, looked for first with `refresh`.
pub async fn ls(spaces: Vec<Space>, refresh: bool) -> Result<Value> {
    let mut looks = Vec::new();
    for sp in spaces {
        looks.push(tokio::spawn(async move {
            let (record, error) = match refresh {
                true => match look(&sp).await {
                    Ok(r) => (r, None),
                    Err(e) => (load(&sp).unwrap_or_default(), Some(format!("{e:#}"))),
                },
                false => (load(&sp).unwrap_or_default(), None),
            };
            json!({"project": sp.project, "workspace": sp.name, "prs": record.prs, "repos": record.repos,
                "error": error})
        }));
    }
    let mut out = Vec::new();
    for l in looks {
        out.push(l.await?);
    }
    Ok(json!(out))
}

/// `pr_show`: a PR as last known, and the workspaces that have it.
pub fn show(cfg: &UserConfig, url: &str) -> Result<Value> {
    let u = parse(url)?;
    let mut newest: Option<Pr> = None;
    let mut workspaces = Vec::new();
    let projects = inventory::projects(cfg);
    for sp in projects
        .into_iter()
        .filter(|p| p.available)
        .flat_map(|p| space::project_workspaces(&p.path))
    {
        let Some(pr) = load(&sp).ok().and_then(|r| r.find(&u.key()).cloned()) else {
            continue;
        };
        workspaces.push(
            json!({"project": sp.project, "workspace": sp.name, "state": sp.state(), "source": pr.source}),
        );
        // Times are written alike, so they compare as text.
        if newest.as_ref().is_none_or(|n| pr.seen > n.seen) {
            newest = Some(pr);
        }
    }
    let Some(pr) = newest else {
        bail!("{}", nobody_has(url));
    };
    let mut pr = json!(pr);
    // These are each workspace's own.
    if let Some(o) = pr.as_object_mut() {
        o.remove("source");
        o.remove("outcome");
    }
    Ok(json!({"pr": pr, "workspaces": workspaces}))
}

fn nobody_has(url: &str) -> String {
    format!("no workspace on {} has {url}", crate::machines::my_name())
}

fn parse(url: &str) -> Result<forge::PrUrl> {
    forge::pr_url(url).ok_or_else(|| anyhow!("{url} is not a PR URL"))
}

/// `pr_add`: record a PR that the workspace's branch does not tell. The PR as it is now.
pub async fn add(sp: &Space, url: &str) -> Result<Pr> {
    let u = parse(url)?;
    let k = u.key();
    // It may be there already, or be about to be found, which is news where an added one is not.
    if let Some(pr) = look(sp).await?.find(&k) {
        return Ok(pr.clone());
    }
    let w = watched(sp);
    let _looking = w.looking.lock().await;
    let ws = sp.workspace_toml()?;
    let project = sp
        .project
        .clone()
        .ok_or_else(|| anyhow!("{} is not a workspace", sp.label()))?;
    let (pc, repo) = repo_of(&project, &ws, &u).await?;
    let setting = repo
        .as_ref()
        .and_then(|r| pc.repos.get(r))
        .and_then(|r| r.forge.as_deref())
        .or(pc.forge.as_deref().filter(|_| repo.is_some()));
    if let (Some(r), Some(f)) = (&repo, setting.filter(|f| *f != u.forge)) {
        bail!("cannot read {url}: {r}'s forge is {f}");
    }
    let read = async {
        let mut a = forge::one(&project, &u.url(), &u).await?;
        if a.state == State::Open {
            forge::complete(&project, &mut a).await?;
        }
        anyhow::Ok(a)
    };
    let a = read.await.with_context(|| format!("cannot read {url}"))?;
    // Others may have been recorded or taken back since.
    let mut r = load(sp).unwrap_or_default();
    if let Some(pr) = r.find(&k).or_else(|| r.find(&key(&a.url)?)) {
        return Ok(pr.clone());
    }
    let mut pr = Pr::new(repo, Source::Added);
    update(&mut pr, &a, Utc::now());
    r.prs.push(pr.clone());
    save_if_same(sp, &ws, &r)?;
    {
        let mut p = w.pace.lock().unwrap();
        p.stirred = Some(Instant::now());
        p.moving |= pr.is_moving();
    }
    events::changed();
    Ok(pr)
}

/// The project's repository a PR is in: one that the workspace has first.
async fn repo_of(
    project: &Path,
    ws: &WorkspaceToml,
    u: &forge::PrUrl,
) -> Result<(config::ProjectConfig, Option<String>)> {
    let pc = config::load_project(project)?;
    let of = crate::workspaces::repos_at(project, &pc, &u.repo()).await;
    let here = of.iter().find(|r| ws.repos.contains_key(*r));
    let repo = here.or(of.first()).cloned();
    Ok((pc, repo))
}

/// `pr_rm`: take back an `add`.
pub async fn rm(sp: &Space, url: &str) -> Result<()> {
    let k = parse(url)?.key();
    let w = watched(sp);
    // A look that is under way would write it again.
    let _looking = w.looking.lock().await;
    let mut r = load(sp).unwrap_or_default();
    match r.find(&k).map(|p| p.source) {
        None => bail!("{} does not have {url}", sp.label()),
        Some(Source::Added) => {}
        Some(_) => bail!("{url} belongs to {} by its branch", sp.name),
    }
    r.prs.retain(|p| key(&p.url).as_ref() != Some(&k));
    save(sp, &r)?;
    events::changed();
    Ok(())
}

/// The workspace on this machine that has a PR: an active one first.
fn workspace_of(cfg: &UserConfig, key: &str) -> Option<Space> {
    active_workspaces(cfg)
        .into_iter()
        .find(|sp| load(sp).is_ok_and(|r| r.find(key).is_some()))
}

/// How a wait ended: the exit status, and what became of each PR.
type Ended = (i32, Vec<Value>);

/// `pr_wait`: until the checks of every open PR of a workspace, or of one PR, have an outcome.
pub async fn wait(cfg: &UserConfig, target: Option<&str>, at: Option<Space>) -> Result<Ended> {
    let url = target.and_then(forge::pr_url);
    let (sp, only) = match (&url, at) {
        (None, Some(sp)) => (sp, None),
        (None, None) => bail!("name a workspace or a PR's URL"),
        (Some(u), at) => {
            let mut sp = workspace_of(cfg, &u.key());
            // One opened a moment ago in this workspace is not in the record yet.
            if let (None, Some(here)) = (&sp, at) {
                look(&here).await?;
                sp = workspace_of(cfg, &u.key());
            }
            let none = || anyhow!(nobody_has(target.unwrap_or_default()));
            (sp.ok_or_else(none)?, Some(u.key()))
        }
    };
    let began = Instant::now();
    let mut answered = Instant::now();
    // The head and outcome of each PR, and since when this wait has seen it.
    let mut seen: HashMap<String, (String, Checks, Instant)> = HashMap::new();
    loop {
        let r = look(&sp).await?;
        let now = Instant::now();
        let prs: Vec<&Pr> = r
            .prs
            .iter()
            .filter(|p| only.is_none() || key(&p.url) == only)
            .collect();
        // An error elsewhere in the workspace does not matter to a wait for one PR that was answered.
        let failure = match &only {
            Some(_) => prs.iter().find_map(|p| p.error.as_deref()),
            None => r.failure(),
        };
        match failure {
            None => answered = now,
            Some(e) if answered.elapsed() >= paths::timeout(600) => {
                bail!("the forge has not answered for 10 minutes: {e}")
            }
            Some(_) => {}
        }
        let open: Vec<&Pr> = prs
            .iter()
            .copied()
            .filter(|p| p.state == State::Open)
            .collect();
        let ended = |code| {
            let shown = if open.is_empty() { &prs } else { &open };
            let line = |p: &&Pr| {
                let what = match (p.state, p.checks) {
                    (State::Merged, _) => "merged",
                    (State::Closed, _) => "closed",
                    (_, Some(Checks::Pass)) => "passed",
                    (_, Some(Checks::Fail)) => "failed",
                    (_, Some(Checks::Pending)) => "running",
                    (_, None) => "no checks",
                };
                json!({"url": p.url, "number": p.number, "repo": p.repo, "outcome": what})
            };
            Ok((code, shown.iter().map(line).collect()))
        };
        if open.is_empty() && failure.is_none() {
            return ended(3);
        }
        let mut settled = Vec::new();
        for p in open.iter().filter(|p| p.error.is_none()) {
            let Some(checks) = p.checks.filter(|c| *c != Checks::Pending) else {
                seen.remove(&p.url);
                continue;
            };
            let (head, was, since) = seen
                .entry(p.url.clone())
                .or_insert_with(|| (p.head.clone(), checks, now));
            if *head != p.head || *was != checks {
                (*head, *was, *since) = (p.head.clone(), checks, now);
            }
            if now.duration_since(*since) >= settle() {
                settled.push(checks);
            }
        }
        if settled.contains(&Checks::Fail) {
            return ended(2);
        }
        if failure.is_none() {
            let none = open.iter().filter(|p| p.checks.is_none()).count();
            // Checks can take a while to be listed after a push.
            let late = began.elapsed() >= paths::timeout(120);
            if settled.len() + none == open.len() && (none == 0 || late) {
                return ended(if settled.is_empty() { 3 } else { 0 });
            }
        }
        let every = match interval() {
            0 => paths::timeout(DEFAULT_INTERVAL),
            s => Duration::from_secs(s),
        };
        tokio::time::sleep(if seen.is_empty() {
            every
        } else {
            every.min(settle())
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Answer {
        Answer {
            url: "https://github.com/o/a/pull/7".into(),
            number: 7,
            title: "T".into(),
            branch: "b".into(),
            head: "h1".into(),
            state: State::Open,
            draft: false,
            checks: None,
            review: None,
            created: "2026-12-30T10:00:00Z".into(),
            from: Some("o/a".into()),
            cross: false,
        }
    }

    /// The events of a PR as looks a minute apart see it.
    fn story(pr: &mut Pr, looks: &[Answer]) -> Vec<Vec<&'static str>> {
        let start = Utc::now();
        looks
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let now = start + chrono::Duration::minutes(i as i64);
                update(pr, a, now).into_iter().map(|(e, _)| e).collect()
            })
            .collect()
    }

    fn with(checks: Option<Checks>, head: &str) -> Answer {
        Answer {
            checks,
            head: head.into(),
            ..answer()
        }
    }

    #[test]
    fn checks_are_told_once_per_head_and_outcome() {
        use Checks::*;
        let looks = [
            with(Some(Pass), "h1"),
            with(Some(Pass), "h1"),
            with(Some(Pass), "h1"),
            // No answer about checks is not a run.
            with(None, "h1"),
            with(Some(Pass), "h1"),
            // Run again.
            with(Some(Pending), "h1"),
            with(Some(Pass), "h1"),
            with(Some(Pass), "h1"),
            // A run that nobody saw running, which failed; then one that passed.
            with(Some(Fail), "h1"),
            with(Some(Fail), "h1"),
            with(Some(Pass), "h1"),
            with(Some(Pass), "h1"),
            // Two heads that fail.
            with(Some(Fail), "h2"),
            with(Some(Fail), "h2"),
            with(Some(Fail), "h3"),
            with(Some(Fail), "h3"),
        ];
        let got = story(&mut Pr::new(Some("a".into()), Source::Found), &looks);
        let (p, f) = ("pr.checks_passed", "pr.checks_failed");
        let want: Vec<Vec<&str>> = vec![
            vec!["pr.opened"],
            vec![p],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![p],
            vec![],
            vec![f],
            vec![],
            vec![p],
            vec![],
            vec![f],
            vec![],
            vec![f],
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn an_outcome_seen_once_is_not_told() {
        use Checks::*;
        let looks = [
            with(Some(Pass), "h1"),
            with(Some(Pending), "h1"),
            with(Some(Pass), "h1"),
            with(Some(Pass), "h2"),
        ];
        let got = story(&mut Pr::new(Some("a".into()), Source::Found), &looks);
        assert_eq!(got, [vec!["pr.opened"], vec![], vec![], vec![]]);
        // Nor when the two looks are too close.
        let mut pr = Pr::new(Some("a".into()), Source::Found);
        let now = Utc::now();
        update(&mut pr, &looks[0], now);
        let soon = now + chrono::Duration::from_std(settle() / 2).unwrap();
        assert!(update(&mut pr, &looks[0], soon).is_empty());
    }

    #[test]
    fn states_and_reviews() {
        let state = |state| Answer { state, ..answer() };
        let review = |r| Answer {
            review: Some(r),
            ..answer()
        };
        let got = story(
            &mut Pr::new(Some("a".into()), Source::Found),
            &[
                review(Review::ReviewRequired),
                review(Review::ChangesRequested),
                review(Review::ChangesRequested),
                review(Review::Approved),
                state(State::Closed),
                state(State::Open),
                state(State::Merged),
            ],
        );
        assert_eq!(
            got,
            [
                vec!["pr.opened"],
                vec!["pr.changes_requested"],
                vec![],
                vec!["pr.approved"],
                vec!["pr.closed"],
                vec!["pr.reopened"],
                vec!["pr.merged"],
            ]
        );
        // One that was over when it was found is only that.
        assert_eq!(
            story(
                &mut Pr::new(Some("a".into()), Source::Found),
                &[state(State::Merged)]
            ),
            [["pr.merged"]]
        );
    }

    #[test]
    fn one_that_was_given_starts_where_it_is() {
        let mut pr = Pr {
            source: Source::CreatedFrom,
            ..Pr::new(Some("a".into()), Source::Found)
        };
        let approved = |checks| Answer {
            review: Some(Review::Approved),
            ..with(Some(checks), "h1")
        };
        let got = story(
            &mut pr,
            &[
                approved(Checks::Fail),
                approved(Checks::Fail),
                approved(Checks::Pending),
                approved(Checks::Fail),
                approved(Checks::Fail),
            ],
        );
        let none: Vec<&str> = vec![];
        assert_eq!(
            got,
            [
                none.clone(),
                none.clone(),
                none.clone(),
                none,
                vec!["pr.checks_failed"]
            ]
        );
    }

    #[test]
    fn a_fork_with_the_same_branch_name_is_not_ours() {
        let from = |from: Option<&str>, cross| Answer {
            from: from.map(str::to_string),
            cross,
            ..answer()
        };
        let origin = Some("git@github.com:O/a.git");
        assert!(is_from(&from(Some("o/a"), false), origin));
        assert!(!is_from(&from(Some("x/a"), true), origin));
        // My fork is the origin, and the PR goes to the repository it was forked from.
        assert!(is_from(
            &from(Some("me/a"), true),
            Some("https://github.com/me/a")
        ));
        assert!(is_from(&from(None, false), None));
        assert!(!is_from(&from(None, true), origin));
    }
}
