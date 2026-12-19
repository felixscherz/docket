//! The configuration files: the user's `config.toml`, a project's `docket.toml`, a bot's `bot.toml`.
//! They are read on every use, never cached.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The pinned release of the Claude Code ACP adapter.
pub const CLAUDE_ACP_VERSION: &str = "0.117.1";

/// A launcher as written: a list (the ACP command) or a table with `acp` and optionally `tui`.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(untagged)]
pub enum LauncherSpec {
    List(Vec<String>),
    Table {
        acp: Vec<String>,
        #[serde(default)]
        tui: Option<Vec<String>>,
    },
}

/// A resolved launcher, as a session record stores it.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Launcher {
    pub acp: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tui: Option<Vec<String>>,
}

impl From<LauncherSpec> for Launcher {
    fn from(s: LauncherSpec) -> Self {
        match s {
            LauncherSpec::List(acp) => Launcher { acp, tui: None },
            LauncherSpec::Table { acp, tui } => Launcher { acp, tui },
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Handler {
    pub event: String,
    pub run: String,
    #[serde(default)]
    pub started_by: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Hook {
    pub run: String,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct UserConfig {
    #[serde(default)]
    pub bots: Vec<String>,
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub launchers: BTreeMap<String, LauncherSpec>,
    #[serde(default)]
    pub on: Vec<Handler>,
    #[serde(default)]
    pub before_delete: Vec<Hook>,
    /// Spike: how often `dk serve` polls the forge for workspaces' PRs (docs/spikes/prs.md).
    #[serde(default)]
    pub forge: ForgeSettings,
}

/// Spike (docs/spikes/prs.md): `[forge]` in the user configuration.
#[derive(Deserialize, Default, Clone, Debug)]
pub struct ForgeSettings {
    /// Seconds between polls; 0 turns polling off. Default 60.
    #[serde(default)]
    pub interval: Option<u64>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct RepoConfig {
    #[serde(default)]
    pub base: Option<String>,
    /// Spike: the forge CLI for this repository (`gh`, `glab` or `none`); found from the remote when unset.
    #[serde(default)]
    pub forge: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct ProjectConfig {
    #[serde(default)]
    pub repositories: Option<String>,
    #[serde(default)]
    pub harness: Option<String>,
    /// Spike: the forge CLI for every repository of the project (`gh`, `glab` or `none`).
    #[serde(default)]
    pub forge: Option<String>,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoConfig>,
    #[serde(default)]
    pub launchers: BTreeMap<String, LauncherSpec>,
    #[serde(default)]
    pub on: Vec<Handler>,
    #[serde(default)]
    pub before_delete: Vec<Hook>,
}

impl ProjectConfig {
    pub fn repositories_dir(&self, project: &Path) -> PathBuf {
        project.join(self.repositories.as_deref().unwrap_or("repositories"))
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct BotConfig {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing)]
    pub launchers: BTreeMap<String, LauncherSpec>,
    #[serde(default, skip_serializing)]
    pub on: Vec<Handler>,
    #[serde(default, skip_serializing)]
    pub before_delete: Vec<Hook>,
}

fn read_toml<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(s) => toml::from_str(&s).with_context(|| format!("invalid {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(anyhow!("reading {}: {e}", path.display())),
    }
}

pub fn load_user() -> Result<UserConfig> {
    read_toml(&crate::paths::user_config())
}

pub fn load_project(dir: &Path) -> Result<ProjectConfig> {
    let p = dir.join("docket.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))
}

pub fn load_bot(dir: &Path) -> Result<BotConfig> {
    let p = dir.join("bot.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))
}

/// The built-in launchers.
pub fn builtin_launcher(harness: &str) -> Option<Launcher> {
    let sh = |cmd: &str| vec!["sh".to_string(), "-c".to_string(), cmd.to_string()];
    match harness {
        "claude" => Some(Launcher {
            acp: vec![
                "npx".into(),
                "--yes".into(),
                format!("@agentclientprotocol/claude-agent-acp@{CLAUDE_ACP_VERSION}"),
            ],
            tui: Some(sh("exec claude --resume \"$DOCKET_ACP_SESSION_ID\"")),
        }),
        "opencode" => Some(Launcher {
            acp: vec!["opencode".into(), "acp".into()],
            tui: Some(sh(
                "exec opencode --standalone -s \"$DOCKET_ACP_SESSION_ID\"",
            )),
        }),
        _ => None,
    }
}

/// The text of a new user configuration. On macOS it holds the default notification handlers.
pub fn default_user_config() -> String {
    let mut s = String::from(
        "# docket's user configuration. See docs/specs/spaces.md.\n\
         bots = []\nprojects = []\n",
    );
    if cfg!(target_os = "macos") {
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "dk".into());
        let run = format!("'{exe}' __notify");
        s.push_str(&format!(
            "\n# Notifications are handlers; change or remove them like any other.\n\
             [[on]]\nevent = \"session.waiting\"\nstarted_by = \"me\"\nrun = \"{run}\"\n\n\
             [[on]]\nevent = \"session.done\"\nstarted_by = \"me\"\nrun = \"{run}\"\n\n\
             [[on]]\nevent = \"notify\"\nrun = \"{run}\"\n"
        ));
    }
    s
}

/// Add an absolute path to `bots` or `projects`, keeping comments and formatting.
/// Writes a new configuration (with the default handlers) when there is none.
pub fn add_inventory_entry(key: &str, path: &Path) -> Result<()> {
    edit_user_config(|doc| {
        let arr = doc
            .entry(key)
            .or_insert(toml_edit::value(toml_edit::Array::new()))
            .as_array_mut()
            .ok_or_else(|| anyhow!("`{key}` in config.toml is not a list"))?;
        arr.push(path.display().to_string());
        Ok(())
    })
}

/// Remove the entry equal to `path` from `bots`; returns whether one was removed.
pub fn remove_inventory_entry(key: &str, path: &Path) -> Result<bool> {
    let mut removed = false;
    edit_user_config(|doc| {
        if let Some(arr) = doc.get_mut(key).and_then(|v| v.as_array_mut()) {
            let before = arr.len();
            arr.retain(|v| {
                v.as_str()
                    .map(|s| crate::paths::expand_tilde(s) != path)
                    .unwrap_or(true)
            });
            removed = arr.len() != before;
        }
        Ok(())
    })?;
    Ok(removed)
}

fn edit_user_config(f: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>) -> Result<()> {
    let path = crate::paths::user_config();
    let text = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => default_user_config(),
        Err(e) => return Err(anyhow!("reading {}: {e}", path.display())),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .with_context(|| format!("invalid {}", path.display()))?;
    f(&mut doc)?;
    crate::paths::write_atomic(&path, &doc.to_string())
        .with_context(|| format!("writing {}", path.display()))
}
