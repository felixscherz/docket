//! Spaces (workspaces, bots and projects), their records, session records, and locks.

use crate::config::{self, Launcher, UserConfig};
use crate::inventory::{self, BotStatus};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Workspace,
    Bot,
    /// A project folder (docs/specs/project-sessions.md).
    Project,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Workspace => "workspace",
            Kind::Bot => "bot",
            Kind::Project => "project",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Space {
    pub kind: Kind,
    pub name: String,
    pub dir: PathBuf,
    /// The workspace's project, the bot's project when it is found, or a project's own folder.
    pub project: Option<PathBuf>,
}

/// A repository of a workspace, as `workspace.toml` records it (docs/specs/projects.md, "On disk").
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct RepoState {
    /// The clone, absolute.
    pub clone: PathBuf,
    /// The checkout path in the workspace; `.` for the folder itself.
    pub checkout: String,
    pub branch: String,
    /// Whether docket created the local branch.
    pub branch_created: bool,
    pub base: String,
    pub base_commit: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct WorkspaceToml {
    pub slug: String,
    pub title: String,
    pub created_by: String,
    /// The person it is for, or everyone (docs/specs/identities.md).
    #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
    pub whom: Option<String>,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
    pub state: String,
    /// Chosen when the workspace is created; a step that takes the lock checks it is still the same workspace.
    pub id: String,
    /// `true` once the workspace has been `active`.
    #[serde(default)]
    pub ready: bool,
    pub created: String,
    pub port_offset: u32,
    /// The project folder, absolute.
    pub project: PathBuf,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoState>,
}

impl WorkspaceToml {
    /// The checkout of a repository, absolute.
    pub fn checkout_dir(&self, dir: &Path, repo: &str) -> Option<PathBuf> {
        self.repos
            .get(repo)
            .map(|r| checkout_path(dir, &r.checkout))
    }
}

/// A checkout path in a workspace folder; `.` is the folder itself.
pub fn checkout_path(dir: &Path, checkout: &str) -> PathBuf {
    let c = checkout.trim_matches('/');
    if c.is_empty() || c == "." {
        dir.to_path_buf()
    } else {
        dir.join(c)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct SessionRecord {
    pub id: String,
    pub harness: String,
    pub launcher: Launcher,
    #[serde(default)]
    pub acp_session_id: String,
    pub started_by: String,
    /// The person it was started for, or everyone (docs/specs/identities.md).
    #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
    pub whom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// The group chat it is its bot's session for (docs/specs/groups.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    pub state: String,
}

impl Space {
    pub fn docket_dir(&self) -> PathBuf {
        self.dir.join(".docket")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.docket_dir().join("sessions")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.docket_dir().join("lock")
    }
    pub fn record_path(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{id}.toml"))
    }
    pub fn log_path(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{id}.jsonl"))
    }
    pub fn export_path(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(id).join("export.json")
    }
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Bot => format!("bot:{}", self.name),
            Kind::Project => format!("project:{}", self.name),
            Kind::Workspace => match &self.project {
                Some(p) => format!(
                    "{}/{}",
                    p.file_name()
                        .map(|f| f.to_string_lossy())
                        .unwrap_or_default(),
                    self.name
                ),
                None => self.name.clone(),
            },
        }
    }

    pub fn workspace_toml(&self) -> Result<WorkspaceToml> {
        read_workspace(&self.dir)
    }

    /// The workspace's state, or `active` for a bot or a project.
    pub fn state(&self) -> String {
        match self.kind {
            Kind::Bot | Kind::Project => "active".into(),
            Kind::Workspace => self
                .workspace_toml()
                .map(|w| w.state)
                .unwrap_or_else(|_| "unknown".into()),
        }
    }

    pub fn created_by(&self) -> Option<String> {
        match self.kind {
            Kind::Workspace => self.workspace_toml().ok().map(|w| w.created_by),
            Kind::Bot | Kind::Project => None,
        }
    }

    /// Whom a workspace is for; a bot or a project is for everyone.
    pub fn whom(&self) -> Option<String> {
        match self.kind {
            Kind::Workspace => self.workspace_toml().ok().and_then(|w| w.whom),
            Kind::Bot | Kind::Project => None,
        }
    }

    pub fn main_session(&self) -> Option<String> {
        if self.kind != Kind::Bot {
            return None;
        }
        std::fs::read_to_string(self.docket_dir().join("main"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_main(&self, id: &str) -> Result<()> {
        crate::paths::write_atomic(&self.docket_dir().join("main"), &format!("{id}\n"))?;
        Ok(())
    }

    /// The space as JSON, for events (`dir`, `project`, `created_by`) and exports and hooks (its record).
    pub fn event_json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "name": self.name,
            "dir": self.dir,
            "project": self.project,
            "created_by": self.created_by(),
        })
    }

    pub fn record_json(&self) -> Value {
        let record = match self.kind {
            Kind::Workspace => self
                .workspace_toml()
                .ok()
                .and_then(|w| serde_json::to_value(w).ok())
                .unwrap_or(Value::Null),
            Kind::Bot => std::fs::read_to_string(self.dir.join("bot.toml"))
                .ok()
                .and_then(|s| toml::from_str::<toml::Value>(&s).ok())
                .and_then(|v| serde_json::to_value(v).ok())
                .unwrap_or(Value::Null),
            // `docket.toml` as it is written, or null when it is missing or the project is unreadable.
            Kind::Project => match config::load_project(&self.dir) {
                Ok(_) => std::fs::read_to_string(self.dir.join("docket.toml"))
                    .ok()
                    .and_then(|s| toml::from_str::<toml::Value>(&s).ok())
                    .and_then(|v| serde_json::to_value(v).ok())
                    .unwrap_or(Value::Null),
                Err(_) => Value::Null,
            },
        };
        let mut v = json!({
            "kind": self.kind.as_str(),
            "name": self.name,
            "dir": self.dir,
            "record": record,
        });
        if self.kind == Kind::Bot {
            v["main_session"] = json!(self.main_session());
        }
        v
    }

    /// The launcher variables of the space; per-session ones are added by the caller.
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("DOCKET_DIR".into(), self.dir.display().to_string()),
            ("DOCKET_KIND".into(), self.kind.as_str().into()),
            ("DOCKET_NAME".into(), self.name.clone()),
        ];
        if let Some(p) = &self.project {
            env.push(("DOCKET_PROJECT_DIR".into(), p.display().to_string()));
        }
        if self.kind == Kind::Workspace {
            if let Ok(w) = self.workspace_toml() {
                env.push(("DOCKET_PORT_OFFSET".into(), w.port_offset.to_string()));
            }
        }
        env
    }

    /// Every session record in the space.
    pub fn records(&self) -> Vec<SessionRecord> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.sessions_dir()) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "toml").unwrap_or(false) {
                    if let Ok(r) = read_record(&p) {
                        out.push(r);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        out
    }

    pub fn record(&self, id: &str) -> Result<SessionRecord> {
        read_record(&self.record_path(id))
    }

    pub fn write_record(&self, r: &SessionRecord) -> Result<()> {
        if gone(&self.dir) {
            return Ok(());
        }
        let text = toml::to_string(r)?;
        crate::paths::write_atomic(&self.record_path(&r.id), &text)?;
        Ok(())
    }
}

/// Is a space's folder gone? Then docket writes no session record or log into it, so it never makes it again; the
/// first time is noted in `serve.log` (docs/specs/project-sessions.md, "When the project becomes unavailable",
/// applied to every kind of space).
pub fn gone(dir: &Path) -> bool {
    use std::sync::{Mutex, OnceLock};
    static NOTED: OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    if dir.is_dir() {
        return false;
    }
    if NOTED
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(dir.to_path_buf())
    {
        crate::paths::log(&format!(
            "{} no longer exists; its sessions' records and logs are not written",
            dir.display()
        ));
    }
    true
}

pub fn read_workspace(dir: &Path) -> Result<WorkspaceToml> {
    let w = read_any_workspace(dir)?;
    match outside_record(dir, &w) {
        Some(why) => bail!(why),
        None => Ok(w),
    }
}

fn read_any_workspace(dir: &Path) -> Result<WorkspaceToml> {
    let p = dir.join(".docket/workspace.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))
}

/// Why a development build leaves a workspace alone: the folder, its project or a clone is outside the instance.
pub fn outside_workspace(dir: &Path) -> Option<String> {
    crate::instance::outside(dir).or_else(|| outside_record(dir, &read_any_workspace(dir).ok()?))
}

fn outside_record(dir: &Path, w: &WorkspaceToml) -> Option<String> {
    std::iter::once(dir)
        .chain(std::iter::once(w.project.as_path()))
        .chain(w.repos.values().map(|r| r.clone.as_path()))
        .filter(|p| !p.as_os_str().is_empty())
        .find_map(crate::instance::outside)
}

pub fn write_workspace(dir: &Path, w: &WorkspaceToml) -> Result<()> {
    crate::paths::write_atomic(&dir.join(".docket/workspace.toml"), &toml::to_string(w)?)?;
    Ok(())
}

fn read_record(p: &Path) -> Result<SessionRecord> {
    let s = std::fs::read_to_string(p)?;
    Ok(toml::from_str(&s)?)
}

/// A bot as a space; its project is resolved when it names one.
pub fn bot_space(cfg: &UserConfig, dir: &Path, bot: &config::BotConfig) -> Space {
    let project =
        bot.project
            .as_ref()
            .and_then(|p| match inventory::resolve_project(cfg, Some(p), dir) {
                Ok(d) => Some(d),
                Err(e) => {
                    crate::paths::log(&format!("warning: bot {}: project {p}: {e}", bot.name));
                    None
                }
            });
    Space {
        kind: Kind::Bot,
        name: bot.name.clone(),
        dir: dir.to_path_buf(),
        project,
    }
}

pub fn find_bot_space(cfg: &UserConfig, name: &str) -> Result<Space> {
    let (dir, bot) = inventory::find_bot(cfg, name)?;
    Ok(bot_space(cfg, &dir, &bot))
}

/// A workspace folder as a space of its project.
pub fn workspace_at(dir: &Path, project: &Path) -> Space {
    Space {
        kind: Kind::Workspace,
        name: dir
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default(),
        dir: dir.to_path_buf(),
        project: Some(project.to_path_buf()),
    }
}

/// Do two paths name the same folder? Compared canonically when they exist.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || c(a) == c(b)
}

/// `<project>/.docket/workspace-folders`.
pub fn workspace_folders_file(project: &Path) -> PathBuf {
    project.join(".docket").join("workspace-folders")
}

/// The workspace folders of a project: every folder its `workspaces` setting named when a workspace was created.
pub fn workspace_folders(project: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(workspace_folders_file(project))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// A folder in one of the project's workspace folders, with its record when it is readable and names the project.
pub struct Found {
    pub space: Space,
    /// `None` when the folder has no readable `workspace.toml`.
    pub record: Option<WorkspaceToml>,
}

/// Every folder directly inside the project's workspace folders that is one of its workspaces, or that has no
/// readable `workspace.toml` (a leftover, which may be the project's). Sorted by slug.
pub fn project_folders(project: &Path) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for wf in workspace_folders(project) {
        if crate::instance::outside(&wf).is_some() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&wf) else {
            continue;
        };
        for e in rd.flatten() {
            let dir = e.path();
            if !dir.is_dir() || outside_workspace(&dir).is_some() {
                continue;
            }
            match read_workspace(&dir) {
                Ok(w) if same_path(&w.project, project) => out.push(Found {
                    space: workspace_at(&dir, project),
                    record: Some(w),
                }),
                Ok(_) => {}
                Err(_) => out.push(Found {
                    space: workspace_at(&dir, project),
                    record: None,
                }),
            }
        }
    }
    out.sort_by(|a, b| {
        a.space
            .name
            .cmp(&b.space.name)
            .then(a.space.dir.cmp(&b.space.dir))
    });
    out
}

/// The workspaces of a project: the folders in its workspace folders whose `workspace.toml` names it.
pub fn project_workspaces(project: &Path) -> Vec<Space> {
    project_folders(project)
        .into_iter()
        .filter(|f| f.record.is_some())
        .map(|f| f.space)
        .collect()
}

/// A workspace of the project by slug.
pub fn find_workspace(project: &Path, slug: &str) -> Result<Space> {
    project_workspaces(project)
        .into_iter()
        .find(|s| s.name == slug)
        .ok_or_else(|| anyhow!("no workspace {slug} in {}", project.display()))
}

/// The workspace of `dk ws show`: in the project named or around `cwd`; with neither, the one with that slug in any
/// available project.
pub fn find_workspace_to_show(
    cfg: &UserConfig,
    slug: &str,
    project: Option<&str>,
    cwd: &Path,
) -> Result<Space> {
    if project.is_some() || inventory::find_project_from(cwd)?.is_some() {
        return find_workspace(&inventory::resolve_project(cfg, project, cwd)?, slug);
    }
    let mut hits: Vec<Space> = inventory::projects(cfg)
        .into_iter()
        .filter(|p| p.available)
        .filter_map(|p| find_workspace(&p.path, slug).ok())
        .collect();
    match hits.len() {
        0 => bail!("no workspace {slug} in any project"),
        1 => Ok(hits.remove(0)),
        _ => {
            let list: Vec<String> = hits
                .iter()
                .filter_map(|s| s.project.as_ref())
                .map(|p| p.display().to_string())
                .collect();
            bail!(
                "workspace {slug} is in several projects, name one with --project: {}",
                list.join(", ")
            )
        }
    }
}

/// Every available space: every available bot, every available project and every workspace of it.
pub fn all_spaces(cfg: &UserConfig) -> Vec<Space> {
    let mut out = Vec::new();
    for b in inventory::bots(cfg) {
        if let BotStatus::Ok(c) = &b.status {
            out.push(bot_space(cfg, &b.path, c));
        }
    }
    for p in inventory::projects(cfg) {
        if p.available {
            out.push(project_space(&p.path));
            out.extend(project_workspaces(&p.path));
        }
    }
    out
}

/// A project folder as a space (docs/specs/project-sessions.md).
pub fn project_space(dir: &Path) -> Space {
    Space {
        kind: Kind::Project,
        name: dir
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default(),
        dir: dir.to_path_buf(),
        project: Some(dir.to_path_buf()),
    }
}

/// Why a project is unavailable, or `None` when it is available: matched by the inventory, its folder present,
/// with `docket.toml`.
pub fn project_unavailable(cfg: &UserConfig, dir: &Path) -> Option<String> {
    if let Some(why) = crate::instance::outside(dir).or_else(|| config::outside_in_project(dir)) {
        Some(why)
    } else if !inventory::matches_any(&cfg.projects, dir) {
        Some("not in the inventory".into())
    } else if !dir.is_dir() {
        Some(format!("{} does not exist", dir.display()))
    } else if !dir.join("docket.toml").is_file() {
        Some("no docket.toml".into())
    } else {
        None
    }
}

/// Fail unless the project is available: `project <name> is unavailable: <reason>`.
pub fn check_project_available(cfg: &UserConfig, dir: &Path) -> Result<()> {
    match project_unavailable(cfg, dir) {
        None => Ok(()),
        Some(why) => bail!(
            "project {} is unavailable: {why}",
            dir.file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_else(|| dir.display().to_string())
        ),
    }
}

/// `project:<name|path>`: the project as a space; it must be available.
pub fn find_project_space(cfg: &UserConfig, arg: &str, cwd: &Path) -> Result<Space> {
    let dir = if arg.contains('/') || arg.starts_with('.') || arg.starts_with('~') {
        crate::paths::absolute(cwd, &crate::paths::expand_tilde(arg))
    } else {
        let named: Vec<inventory::ProjectEntry> = inventory::projects(cfg)
            .into_iter()
            .filter(|p| p.path.file_name().map(|f| f == arg).unwrap_or(false))
            .collect();
        let available: Vec<&inventory::ProjectEntry> =
            named.iter().filter(|p| p.available).collect();
        match (available.len(), named.first()) {
            (1, _) => available[0].path.clone(),
            (0, Some(p)) => p.path.clone(),
            (0, None) => bail!("no project named {arg} in the inventory"),
            _ => {
                let list: Vec<String> = available
                    .iter()
                    .map(|p| p.path.display().to_string())
                    .collect();
                bail!("project name {arg} is ambiguous: {}", list.join(", "));
            }
        }
    };
    check_project_available(cfg, &dir)?;
    Ok(project_space(&dir))
}

/// A `<space>` argument: `bot:<name>`, `project:<name|path>`, or a workspace slug (with `--project` or the current
/// project).
pub fn parse_space(
    cfg: &UserConfig,
    arg: &str,
    project: Option<&str>,
    cwd: &Path,
) -> Result<Space> {
    if let Some(name) = arg.strip_prefix("bot:") {
        return find_bot_space(cfg, name);
    }
    if let Some(p) = arg.strip_prefix("project:") {
        return find_project_space(cfg, p, cwd);
    }
    let p = inventory::resolve_project(cfg, project, cwd)?;
    find_workspace(&p, arg)
}

/// Every session ID across every available space.
pub fn all_session_ids(cfg: &UserConfig) -> Vec<String> {
    all_spaces(cfg)
        .iter()
        .flat_map(|s| s.records().into_iter().map(|r| r.id))
        .collect()
}

/// A session by ID or handle, across every available space.
pub fn find_session(cfg: &UserConfig, id: &str) -> Result<(Space, SessionRecord)> {
    pick_session(session_hits(cfg, id), id)
}

/// The sessions of every available space whose ID starts with `id`.
pub fn session_hits(cfg: &UserConfig, id: &str) -> Vec<(Space, SessionRecord)> {
    let mut hits = Vec::new();
    for s in all_spaces(cfg) {
        for r in s.records() {
            if r.id.starts_with(id) {
                hits.push((s.clone(), r));
            }
        }
    }
    hits
}

/// The session `id` names among the hits: the exact ID, else the one prefix match; an ambiguous prefix fails.
pub fn pick_session(
    mut hits: Vec<(Space, SessionRecord)>,
    id: &str,
) -> Result<(Space, SessionRecord)> {
    if let Some(exact) = hits.iter().position(|(_, r)| r.id == id) {
        return Ok(hits.swap_remove(exact));
    }
    match hits.len() {
        0 => Err(anyhow!("no session {id}")),
        1 => Ok(hits.pop().unwrap()),
        _ => {
            let list: Vec<String> = hits
                .iter()
                .map(|(s, r)| format!("{} ({})", r.id, s.label()))
                .collect();
            bail!("session {id} is ambiguous: {}", list.join(", "))
        }
    }
}

/// The space whose folder contains `dir` (docs/specs/project-sessions.md, "Naming a project space"): a folder with
/// `.docket/workspace.toml` on the way up gives that workspace, wherever it is; otherwise the nearest folder with
/// `bot.toml` or `docket.toml` gives that bot or project (the bot when a folder has both). A `docket.toml` folder the
/// inventory does not match is no space, and so is a folder with `.docket/` but no `workspace.toml`, `bot.toml` or
/// `docket.toml` directly inside one of a project's workspace folders: it fails closed.
pub fn space_at(cfg: &UserConfig, dir: &Path) -> Result<Space> {
    let mut nearest: Option<&Path> = None;
    for x in crate::instance::upward(dir) {
        if x.join(".docket/workspace.toml").is_file() {
            let w = read_workspace(x)?;
            return Ok(workspace_at(x, &w.project));
        }
        let marked = x.join("bot.toml").is_file() || x.join("docket.toml").is_file();
        if x.join(".docket").is_dir() && !marked && in_workspace_folder(cfg, x) {
            bail!("{} is not a workspace", x.display());
        }
        if nearest.is_none() && marked {
            nearest = Some(x);
        }
    }
    let Some(x) = nearest else {
        bail!(
            "{} is not inside a workspace, bot or project",
            dir.display()
        )
    };
    if x.join("bot.toml").is_file() {
        let bot = config::load_bot(x)?;
        return Ok(bot_space(cfg, x, &bot));
    }
    if !inventory::matches_any(&cfg.projects, x) {
        bail!("{} is not in the inventory; run dk init there", x.display());
    }
    Ok(project_space(x))
}

/// Is a folder directly inside one of the workspace folders of a project in the inventory?
fn in_workspace_folder(cfg: &UserConfig, dir: &Path) -> bool {
    let Some(parent) = dir.parent() else {
        return false;
    };
    inventory::projects(cfg).iter().any(|p| {
        workspace_folders(&p.path)
            .iter()
            .any(|f| same_path(f, parent))
    })
}

/// An exclusive `flock` on a lock file, held until dropped.
pub struct Lock(#[allow(dead_code)] std::fs::File);

/// How long to wait for a lock that is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Up to 10 seconds (scaled), then fail.
    Ten,
    /// Without a time limit.
    Forever,
    /// Not at all.
    Never,
}

/// Why a lock was not taken.
#[derive(Debug)]
pub enum LockError {
    /// The lock file does not exist (and was not to be created).
    Missing,
    /// Another process holds it.
    Held,
    Other(anyhow::Error),
}

/// Take the lock, waiting up to 10 seconds (scaled); creates the lock file and its folder.
pub async fn lock(path: &Path, what: &str) -> Result<Lock> {
    match lock_with(path, true, Wait::Ten).await {
        Ok(l) => Ok(l),
        Err(LockError::Held) => bail!("another command is changing {what}; try again"),
        Err(LockError::Missing) => bail!("{} is missing", path.display()),
        Err(LockError::Other(e)) => Err(e),
    }
}

/// Take a lock; `create` makes the lock file (and its folder) when it is missing.
pub async fn lock_with(path: &Path, create: bool, wait: Wait) -> Result<Lock, LockError> {
    use std::os::unix::io::AsRawFd;
    if create {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| LockError::Other(e.into()))?;
        }
    }
    let f = match std::fs::OpenOptions::new()
        .create(create)
        .truncate(false)
        .write(true)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(LockError::Missing),
        Err(e) => {
            return Err(LockError::Other(
                anyhow::Error::new(e).context(format!("opening {}", path.display())),
            ))
        }
    };
    let deadline = std::time::Instant::now() + crate::paths::timeout(10);
    loop {
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if r == 0 {
            return Ok(Lock(f));
        }
        match wait {
            Wait::Never => return Err(LockError::Held),
            Wait::Ten if std::time::Instant::now() >= deadline => return Err(LockError::Held),
            _ => {}
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
