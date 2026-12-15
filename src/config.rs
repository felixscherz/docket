//! Configuration: the user's `config.toml` and a project's `docket.toml`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The pinned ACP adapters docket was tested with.
pub const CLAUDE_ADAPTER: &[&str] = &["npx", "-y", "@agentclientprotocol/claude-agent-acp@0.117.1"];
pub const OPENCODE_ADAPTER: &[&str] = &["opencode", "acp"];

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Handler {
    /// An event name, or a prefix ending in `*`, such as `session.*`.
    pub event: String,
    /// Run through `sh -c`, with the event as JSON on stdin.
    pub run: String,
}

impl Handler {
    pub fn matches(&self, event: &str) -> bool {
        match self.event.strip_suffix('*') {
            Some(prefix) => event.starts_with(prefix),
            None => self.event == event,
        }
    }
}

/// `~/.config/docket/config.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GlobalConfig {
    /// The built-in macOS notification; on unless set to false.
    pub notify: Option<bool>,
    /// The command `dk edit` runs; else `$VISUAL`, `$EDITOR`.
    pub editor: Option<String>,
    /// The port of the web UI on 127.0.0.1; 7766 unless set.
    pub web_port: Option<u16>,
    /// Override the command that starts a harness's ACP adapter, e.g. `claude = ["npx", ...]`.
    pub adapters: BTreeMap<String, Vec<String>>,
    pub on: Vec<Handler>,
}

impl GlobalConfig {
    pub fn load() -> Result<Self> {
        let path = crate::paths::config_dir().join("config.toml");
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)?;
        toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
    }

    /// The command that starts `harness`'s adapter for `project`:
    /// the project's `[adapters]` entry, else this file's, else the pinned default.
    pub fn adapter(&self, harness: &str, project: Option<&ProjectConfig>) -> Result<Vec<String>> {
        let chosen = project
            .and_then(|p| p.adapters.get(harness))
            .or_else(|| self.adapters.get(harness));
        if let Some(cmd) = chosen {
            anyhow::ensure!(!cmd.is_empty(), "the {harness} adapter command is empty");
            return Ok(cmd.clone());
        }
        let default = match harness {
            "claude" => CLAUDE_ADAPTER,
            "opencode" => OPENCODE_ADAPTER,
            other => anyhow::bail!("no ACP adapter known for harness {other:?}"),
        };
        Ok(default.iter().map(|s| s.to_string()).collect())
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct RepoOverride {
    /// The branch to start goal branches from, instead of the forge's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// A project's `docket.toml`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ProjectConfig {
    /// Folder holding the source checkouts, relative to the project root.
    pub repositories: String,
    /// Folder holding the goals, relative to the project root.
    pub goals: String,
    /// Harness `dk run` uses without `--claude` or `--opencode`.
    pub harness: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub repos: BTreeMap<String, RepoOverride>,
    /// The command that starts a harness's ACP adapter in this project; wins over `config.toml`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub adapters: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<Handler>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            repositories: "repositories".into(),
            goals: "goals".into(),
            harness: "claude".into(),
            repos: BTreeMap::new(),
            adapters: BTreeMap::new(),
            on: Vec::new(),
        }
    }
}

impl ProjectConfig {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("docket.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_are_pinned_by_default_and_can_be_overridden() {
        let cfg = GlobalConfig::default();
        assert_eq!(
            cfg.adapter("claude", None).unwrap().join(" "),
            "npx -y @agentclientprotocol/claude-agent-acp@0.117.1"
        );
        assert_eq!(
            cfg.adapter("opencode", None).unwrap().join(" "),
            "opencode acp"
        );
        let cfg: GlobalConfig = toml::from_str("[adapters]\nclaude = [\"x\", \"y\"]").unwrap();
        assert_eq!(cfg.adapter("claude", None).unwrap(), vec!["x", "y"]);
        assert!(cfg.adapter("pi", None).is_err());
    }

    #[test]
    fn a_project_adapter_wins_over_the_users() {
        let global: GlobalConfig =
            toml::from_str("[adapters]\nclaude = [\"g\"]\nopencode = [\"g\"]").unwrap();
        let project: ProjectConfig =
            toml::from_str("[adapters]\nopencode = [\"p\", \"acp\"]").unwrap();
        assert_eq!(
            global.adapter("opencode", Some(&project)).unwrap(),
            vec!["p", "acp"]
        );
        assert_eq!(global.adapter("claude", Some(&project)).unwrap(), vec!["g"]);
        let empty: ProjectConfig = toml::from_str("[adapters]\nopencode = []").unwrap();
        assert!(global.adapter("opencode", Some(&empty)).is_err());
    }

    #[test]
    fn handlers_match_names_and_prefixes() {
        let h = Handler {
            event: "session.*".into(),
            run: String::new(),
        };
        assert!(h.matches("session.waiting") && !h.matches("goal.done"));
        let h = Handler {
            event: "ci.failed".into(),
            run: String::new(),
        };
        assert!(h.matches("ci.failed") && !h.matches("ci.passed"));
    }
}
