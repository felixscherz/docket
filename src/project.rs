//! A project, its goals, and the session records in each goal's `.goal/` folder.

use crate::config::ProjectConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub config: ProjectConfig,
}

impl Project {
    /// The project whose `docket.toml` is in `start` or the nearest folder above it.
    pub fn find(start: &Path) -> Result<Self> {
        let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
        let mut dir = Some(start.as_path());
        while let Some(d) = dir {
            if d.join("docket.toml").is_file() {
                return Self::open(d);
            }
            dir = d.parent();
        }
        bail!("not in a docket project: no docket.toml here or above (run `dk init` in the project root)")
    }

    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let config = ProjectConfig::load(&root)?;
        Ok(Self { root, config })
    }

    pub fn find_cwd() -> Result<Self> {
        Self::find(&std::env::current_dir()?)
    }

    pub fn goals_dir(&self) -> PathBuf {
        self.root.join(&self.config.goals)
    }

    pub fn archive_dir(&self) -> PathBuf {
        self.goals_dir().join(".archive")
    }

    pub fn repos_dir(&self) -> PathBuf {
        self.root.join(&self.config.repositories)
    }

    /// Where repository `repo` is: its bare clone `<repo>.git` if there is one, else its checkout `<repo>`.
    /// Use `repo` to check that it exists and is not both.
    pub fn repo_dir(&self, repo: &str) -> PathBuf {
        let bare = self.repos_dir().join(format!("{repo}.git"));
        if bare.is_dir() {
            bare
        } else {
            self.repos_dir().join(repo)
        }
    }

    /// Repository `repo`: a bare clone in `<repo>.git` or a checkout in `<repo>`, never both.
    pub fn repo(&self, repo: &str) -> Result<RepoDir> {
        let bare = self.repos_dir().join(format!("{repo}.git"));
        let checkout = self.repos_dir().join(repo);
        let (is_bare, is_checkout) = (bare.is_dir(), checkout.join(".git").exists());
        match (is_bare, is_checkout) {
            (true, true) => bail!(
                "repository {repo:?} is both {} and {}; remove one",
                bare.display(),
                checkout.display()
            ),
            (true, false) => Ok(RepoDir {
                dir: bare,
                bare: true,
            }),
            (false, true) => Ok(RepoDir {
                dir: checkout,
                bare: false,
            }),
            (false, false) => bail!(
                "no repository {repo:?}: neither {} nor {} (add one with `dk repo add <url>`)",
                bare.display(),
                checkout.display()
            ),
        }
    }

    /// Names of the project's repositories, bare clones and checkouts, sorted and without `.git`.
    pub fn repo_names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.repos_dir())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        let path = e.path();
                        if let Some(stem) = name.strip_suffix(".git") {
                            (path.join("HEAD").is_file() && !stem.is_empty())
                                .then(|| stem.to_string())
                        } else {
                            path.join(".git").exists().then_some(name)
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names.dedup();
        names
    }

    /// `overlays/<repo>/`: what every new worktree of `repo` gets.
    pub fn overlay_dir(&self, repo: &str) -> PathBuf {
        self.root.join("overlays").join(repo)
    }

    pub fn goal_dir(&self, slug: &str) -> PathBuf {
        self.goals_dir().join(slug)
    }

    /// Every goal folder with a `.goal/goal.toml`, sorted by slug.
    pub fn goals(&self) -> Vec<Goal> {
        let mut goals = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.goals_dir()) else {
            return goals;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !e.path().is_dir() {
                continue;
            }
            if let Ok(g) = Goal::load(&e.path()) {
                goals.push(g);
            }
        }
        goals.sort_by(|a, b| a.file.slug.cmp(&b.file.slug));
        goals
    }

    /// The goal with exactly this slug.
    pub fn goal(&self, slug: &str) -> Result<Goal> {
        let dir = self.goal_dir(slug);
        if !dir.join(".goal/goal.toml").is_file() {
            bail!("no goal {slug:?} in {}", self.goals_dir().display());
        }
        Goal::load(&dir)
    }

    /// The goal `text` names: its slug, or else a prefix of its ID (see `goal_by_id`).
    pub fn goal_ref(&self, text: &str) -> Result<Goal> {
        if let Ok(g) = self.goal(text) {
            return Ok(g);
        }
        if let Some(g) = self.goal_by_id(text)? {
            return Ok(g);
        }
        if text.len() < GOAL_HANDLE_MIN && is_hex(text) {
            bail!(
                "no goal {text:?} in {}; type at least {GOAL_HANDLE_MIN} characters of a goal's ID",
                self.goals_dir().display()
            );
        }
        bail!("no goal {text:?} in {}", self.goals_dir().display())
    }

    /// The open goal whose ID starts with `prefix`, of at least `GOAL_HANDLE_MIN` characters.
    /// None when no goal matches; an error when several do.
    pub fn goal_by_id(&self, prefix: &str) -> Result<Option<Goal>> {
        let prefix = prefix.to_ascii_lowercase();
        if prefix.len() < GOAL_HANDLE_MIN || !is_hex(&prefix) {
            return Ok(None);
        }
        let goals = self.goals();
        let mut found: Vec<Goal> = goals
            .iter()
            .filter(|g| goal_id(&g.file.slug).starts_with(&prefix))
            .cloned()
            .collect();
        match found.len() {
            0 => Ok(None),
            1 => Ok(found.pop()),
            _ => {
                let names: Vec<String> = found
                    .iter()
                    .map(|g| format!("{} ({})", goal_handle(&g.file.slug, &goals), g.file.slug))
                    .collect();
                bail!(
                    "{prefix:?} matches goals {}; type more of its ID",
                    names.join(", ")
                )
            }
        }
    }

    /// The slug `text` names: `text` when a goal folder has that name or no goal's ID starts with it,
    /// else the slug of the goal whose ID does. For commands that also handle a half-removed goal.
    pub fn goal_slug(&self, text: &str) -> Result<String> {
        if self.goal_dir(text).exists() {
            return Ok(text.to_string());
        }
        Ok(self
            .goal_by_id(text)?
            .map(|g| g.file.slug)
            .unwrap_or_else(|| text.to_string()))
    }

    /// The goal's handle among the project's open goals.
    pub fn goal_handle(&self, slug: &str) -> String {
        goal_handle(slug, &self.goals())
    }

    /// The goal whose folder contains `path`, if any.
    pub fn goal_containing(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.goals_dir()).ok()?;
        let first = rel
            .components()
            .next()?
            .as_os_str()
            .to_string_lossy()
            .to_string();
        if first.starts_with('.') {
            return None;
        }
        Some(first)
    }
}

/// Where a repository's git data is, and whether it is a bare clone.
#[derive(Debug, Clone)]
pub struct RepoDir {
    pub dir: PathBuf,
    pub bare: bool,
}

/// The fewest characters of a goal's ID that name it.
pub const GOAL_HANDLE_MIN: usize = 4;

/// A goal's ID: the first 12 hex characters of the SHA-256 of its slug.
pub fn goal_id(slug: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(slug.as_bytes())
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The shortest prefix of the goal's ID, at least `GOAL_HANDLE_MIN` characters,
/// that no other goal in `goals` shares.
pub fn goal_handle(slug: &str, goals: &[Goal]) -> String {
    let id = goal_id(slug);
    let others: Vec<String> = goals
        .iter()
        .filter(|g| g.file.slug != slug)
        .map(|g| goal_id(&g.file.slug))
        .collect();
    let mut len = GOAL_HANDLE_MIN;
    while len < id.len() && others.iter().any(|o| o.starts_with(&id[..len])) {
        len += 1;
    }
    id[..len].to_string()
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn valid_slug(slug: &str) -> Result<()> {
    if slug.is_empty()
        || slug.starts_with('.')
        || slug.starts_with('-')
        || !slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!("invalid goal slug {slug:?}: use letters, digits, '-', '_' and '.', not starting with '.' or '-'");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum GoalState {
    Creating,
    Active,
    Closing,
}

/// `.goal/goal.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalFile {
    pub slug: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub repos: Vec<String>,
    pub state: GoalState,
    pub created: String,
    /// Added to the ports the goal's dev servers use; unique among the project's open goals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_offset: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct Goal {
    pub dir: PathBuf,
    pub file: GoalFile,
}

impl Goal {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(".goal/goal.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let file = toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            file,
        })
    }

    pub fn save(&self) -> Result<()> {
        write_toml(&self.dir.join(".goal/goal.toml"), &self.file)
    }

    pub fn set_state(&mut self, state: GoalState) -> Result<()> {
        self.file.state = state;
        self.save()
    }

    /// The environment every process docket starts for the goal's sessions gets.
    pub fn session_env(&self) -> Vec<(&'static str, String)> {
        self.file
            .port_offset
            .map(|o| vec![("DOCKET_PORT_OFFSET", o.to_string())])
            .unwrap_or_default()
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.dir.join(".goal/sessions")
    }

    pub fn records(&self) -> Vec<SessionRecord> {
        records_in(&self.dir)
    }
}

pub fn records_in(goal_dir: &Path) -> Vec<SessionRecord> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(goal_dir.join(".goal/sessions")) else {
        return out;
    };
    for e in entries.flatten() {
        if e.path().extension().and_then(|x| x.to_str()) != Some("toml") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(e.path()) {
            if let Ok(r) = toml::from_str::<SessionRecord>(&text) {
                out.push(r);
            }
        }
    }
    out
}

/// An open permission request or question, as docket shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    /// `permission` or `question`.
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub options: Vec<RequestOption>,
    /// Whether free text is accepted (a question's "Other" field).
    #[serde(default)]
    pub free_text: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RequestOption {
    pub id: String,
    pub label: String,
}

/// `.goal/sessions/<id>.toml`: one per session docket has seen.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionRecord {
    pub id: String,
    pub harness: String,
    /// Started or taken over by docket over ACP.
    pub hosted: bool,
    pub created: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_ended_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<i64>,
    /// For hosted sessions: the activity when last written, so a restart can tell what was cut off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When `dk close` closed it (ms); cleared when the session is used again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<i64>,
}

impl SessionRecord {
    pub fn path(goal_dir: &Path, id: &str) -> PathBuf {
        goal_dir.join(".goal/sessions").join(format!("{id}.toml"))
    }

    pub fn load(goal_dir: &Path, id: &str) -> Option<Self> {
        let text = std::fs::read_to_string(Self::path(goal_dir, id)).ok()?;
        toml::from_str(&text).ok()
    }

    pub fn save(&self, goal_dir: &Path) -> Result<()> {
        write_toml(&Self::path(goal_dir, &self.id), self)
    }

    pub fn unread(&self) -> bool {
        match self.turn_ended_at {
            Some(t) => t > self.last_seen.unwrap_or(0),
            None => false,
        }
    }
}

/// Write atomically: to a temporary file, then rename.
pub fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = toml::to_string_pretty(value)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A temporary file of its own per write: writers of the same file run concurrently
    // (a hosted session and a request in `dk serve`), and a shared one would be renamed away
    // under the other writer.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("toml.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IDs are typed and remembered, so the derivation must not change between releases.
    #[test]
    fn goal_id_is_the_start_of_the_slugs_sha256() {
        assert_eq!(goal_id("fix-login"), "490c7514d943");
    }

    #[test]
    fn goal_handle_grows_until_unique() {
        let goal = |slug: &str| Goal {
            dir: PathBuf::new(),
            file: GoalFile {
                slug: slug.into(),
                title: String::new(),
                source: None,
                repos: vec![],
                state: GoalState::Active,
                created: String::new(),
                port_offset: None,
            },
        };
        let goals = vec![goal("fix-login")];
        assert_eq!(goal_handle("fix-login", &goals), "490c");
        // Find a slug whose ID shares the first four characters with fix-login's.
        let twin = (0..)
            .map(|i| format!("g{i}"))
            .find(|s| goal_id(s).starts_with("490c"))
            .unwrap();
        let goals = vec![goal("fix-login"), goal(&twin)];
        let h = goal_handle("fix-login", &goals);
        assert!(h.len() > 4 && !goal_id(&twin).starts_with(&h));
    }

    #[test]
    fn concurrent_saves_of_one_record_all_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.toml");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let mut errors = Vec::new();
                    for n in 0..200 {
                        let rec = SessionRecord {
                            id: format!("s{i}-{n}"),
                            ..Default::default()
                        };
                        if let Err(e) = write_toml(&path, &rec) {
                            errors.push(format!("{e:#}"));
                        }
                    }
                    errors
                })
            })
            .collect();
        let errors: Vec<String> = threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect();
        assert!(
            errors.is_empty(),
            "{} failed saves, e.g. {:?}",
            errors.len(),
            errors.first()
        );
        let back: SessionRecord = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(back.id.starts_with('s'));
    }
}
