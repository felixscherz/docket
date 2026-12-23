//! Spaces (workspaces and bots), their records, session records, and locks.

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
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Workspace => "workspace",
            Kind::Bot => "bot",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Space {
    pub kind: Kind,
    pub name: String,
    pub dir: PathBuf,
    /// The workspace's project, or the bot's project when it is found.
    pub project: Option<PathBuf>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct RepoState {
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub base_commit: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct WorkspaceToml {
    pub slug: String,
    pub title: String,
    pub created_by: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
    pub state: String,
    pub created: String,
    pub port_offset: u32,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoState>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct SessionRecord {
    pub id: String,
    pub harness: String,
    pub launcher: Launcher,
    #[serde(default)]
    pub acp_session_id: String,
    pub started_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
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

    /// The workspace's state, or `active` for a bot.
    pub fn state(&self) -> String {
        match self.kind {
            Kind::Bot => "active".into(),
            Kind::Workspace => self
                .workspace_toml()
                .map(|w| w.state)
                .unwrap_or_else(|_| "unknown".into()),
        }
    }

    pub fn created_by(&self) -> Option<String> {
        match self.kind {
            Kind::Workspace => self.workspace_toml().ok().map(|w| w.created_by),
            Kind::Bot => None,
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
        let text = toml::to_string(r)?;
        crate::paths::write_atomic(&self.record_path(&r.id), &text)?;
        Ok(())
    }
}

pub fn read_workspace(dir: &Path) -> Result<WorkspaceToml> {
    let p = dir.join(".docket/workspace.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))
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

pub fn workspace_space(project: &Path, slug: &str) -> Space {
    Space {
        kind: Kind::Workspace,
        name: slug.to_string(),
        dir: project.join("workspaces").join(slug),
        project: Some(project.to_path_buf()),
    }
}

/// The workspaces of a project, by folder.
pub fn project_workspaces(project: &Path) -> Vec<Space> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(project.join("workspaces")) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        for n in names {
            out.push(workspace_space(project, &n));
        }
    }
    out
}

/// Every available space: every available bot, every workspace of every available project.
pub fn all_spaces(cfg: &UserConfig) -> Vec<Space> {
    let mut out = Vec::new();
    for b in inventory::bots(cfg) {
        if let BotStatus::Ok(c) = &b.status {
            out.push(bot_space(cfg, &b.path, c));
        }
    }
    for p in inventory::projects(cfg) {
        if p.available {
            out.extend(project_workspaces(&p.path));
        }
    }
    out
}

/// A `<space>` argument: `bot:<name>` or a workspace slug (with `--project` or the current project).
pub fn parse_space(
    cfg: &UserConfig,
    arg: &str,
    project: Option<&str>,
    cwd: &Path,
) -> Result<Space> {
    if let Some(name) = arg.strip_prefix("bot:") {
        return find_bot_space(cfg, name);
    }
    let p = inventory::resolve_project(cfg, project, cwd)?;
    let s = workspace_space(&p, arg);
    if !s.dir.join(".docket/workspace.toml").is_file() {
        bail!("no workspace {arg} in {}", p.display());
    }
    Ok(s)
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
    let mut hits = Vec::new();
    for s in all_spaces(cfg) {
        for r in s.records() {
            if r.id.starts_with(id) {
                hits.push((s.clone(), r));
            }
        }
    }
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

/// The space whose folder contains `dir`: the nearest folder upward with `.docket/workspace.toml` or `bot.toml`.
pub fn space_at(cfg: &UserConfig, dir: &Path) -> Result<Space> {
    let mut d = Some(dir);
    while let Some(x) = d {
        if x.join(".docket/workspace.toml").is_file() {
            let slug = x
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            let project = x.parent().and_then(|p| p.parent()).map(Path::to_path_buf);
            return Ok(Space {
                kind: Kind::Workspace,
                name: slug,
                dir: x.to_path_buf(),
                project,
            });
        }
        if x.join("bot.toml").is_file() {
            let bot = config::load_bot(x)?;
            return Ok(bot_space(cfg, x, &bot));
        }
        d = x.parent();
    }
    bail!("{} is not inside a workspace or bot", dir.display())
}

/// An exclusive `flock` on a lock file, held until dropped.
pub struct Lock(#[allow(dead_code)] std::fs::File);

/// Take the lock, waiting up to 10 seconds (scaled).
pub async fn lock(path: &Path, what: &str) -> Result<Lock> {
    use std::os::unix::io::AsRawFd;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let deadline = std::time::Instant::now() + crate::paths::timeout(10);
    loop {
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if r == 0 {
            return Ok(Lock(f));
        }
        if std::time::Instant::now() >= deadline {
            bail!("another command is changing {what}; try again");
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
