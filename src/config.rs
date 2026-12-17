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

/// `[harnesses.<name>]`: how docket runs a harness in a project.
/// `command` is the harness itself; the other keys override one use of it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HarnessCommands {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Starts the ACP adapter over stdio, in the goal folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter: Option<Vec<String>>,
    /// Reads sessions docket does not host, in the project root:
    /// opencode gets `GET <path>` appended, Claude Code `--json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<Vec<String>>,
    /// Starts or resumes a TUI, in the goal folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tui: Option<Vec<String>>,
}

/// The commands docket runs for one harness in one project.
#[derive(Debug, Clone, PartialEq)]
pub struct Commands {
    pub adapter: Vec<String>,
    pub api: Vec<String>,
    pub tui: Vec<String>,
}

#[derive(Clone, Copy)]
enum Use {
    Adapter,
    Api,
    Tui,
}

impl Use {
    fn name(self) -> &'static str {
        match self {
            Use::Adapter => "adapter",
            Use::Api => "api",
            Use::Tui => "tui",
        }
    }

    /// The command for this use when a layer sets only the harness's `command`.
    fn derive(self, harness: &str, command: &[String]) -> Option<Vec<String>> {
        let extra: &[&str] = match (self, harness) {
            (Use::Adapter, "opencode") => &["acp"],
            // Claude Code's adapter is a separate package, not a subcommand.
            (Use::Adapter, _) => return None,
            (Use::Api, "opencode") => &["api"],
            (Use::Api, _) => &["agents"],
            (Use::Tui, _) => &[],
        };
        let mut c = command.to_vec();
        c.extend(extra.iter().map(|s| s.to_string()));
        Some(c)
    }

    /// Without configuration. `DOCKET_OPENCODE`, `DOCKET_CLAUDE`, and `DOCKET_<HARNESS>_TUI`
    /// replace the harness binary, for tests.
    fn default(self, harness: &str) -> Vec<String> {
        let env = |var: &str| std::env::var(var).unwrap_or_else(|_| harness.to_string());
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match (self, harness) {
            (Use::Adapter, "claude") => v(CLAUDE_ADAPTER),
            (Use::Adapter, _) => v(OPENCODE_ADAPTER),
            (Use::Api, "claude") => vec![env("DOCKET_CLAUDE"), "agents".into()],
            (Use::Api, _) => vec![env("DOCKET_OPENCODE"), "api".into()],
            (Use::Tui, "claude") => vec![env("DOCKET_CLAUDE_TUI")],
            (Use::Tui, _) => vec![env("DOCKET_OPENCODE_TUI")],
        }
    }
}

/// One configuration file's say on a harness's command for one use:
/// the use's own key, else `[adapters]` for the adapter, else derived from `command`.
fn layer_command(
    harnesses: &BTreeMap<String, HarnessCommands>,
    adapters: &BTreeMap<String, Vec<String>>,
    harness: &str,
    use_: Use,
) -> Option<Vec<String>> {
    let h = harnesses.get(harness);
    let own = h.and_then(|h| match use_ {
        Use::Adapter => h.adapter.clone(),
        Use::Api => h.api.clone(),
        Use::Tui => h.tui.clone(),
    });
    let alias = match use_ {
        Use::Adapter => adapters.get(harness).cloned(),
        _ => None,
    };
    own.or(alias).or_else(|| {
        h.and_then(|h| h.command.as_ref())
            .and_then(|c| use_.derive(harness, c))
    })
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
    /// Override the command that starts a harness's ACP adapter, e.g. `claude = ["npx", ...]`;
    /// the same as `[harnesses.<name>] adapter`.
    pub adapters: BTreeMap<String, Vec<String>>,
    /// How docket runs each harness, unless a project says otherwise.
    pub harnesses: BTreeMap<String, HarnessCommands>,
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

    /// The commands for `harness` in `project`. For each use, the project's `docket.toml` wins over
    /// this file, and a file's own key for the use wins over its `command`; else the default.
    pub fn commands(&self, harness: &str, project: Option<&ProjectConfig>) -> Result<Commands> {
        anyhow::ensure!(
            crate::harness::KNOWN.contains(&harness),
            "no harness {harness:?} known"
        );
        let pick = |use_: Use| -> Result<Vec<String>> {
            let chosen = project
                .and_then(|p| layer_command(&p.harnesses, &p.adapters, harness, use_))
                .or_else(|| layer_command(&self.harnesses, &self.adapters, harness, use_))
                .unwrap_or_else(|| use_.default(harness));
            anyhow::ensure!(
                !chosen.is_empty(),
                "the {harness} {} command is empty",
                use_.name()
            );
            Ok(chosen)
        };
        Ok(Commands {
            adapter: pick(Use::Adapter)?,
            api: pick(Use::Api)?,
            tui: pick(Use::Tui)?,
        })
    }

    /// The commands for `harness` without any configuration.
    pub fn default_commands(harness: &str) -> Commands {
        Commands {
            adapter: Use::Adapter.default(harness),
            api: Use::Api.default(harness),
            tui: Use::Tui.default(harness),
        }
    }

    /// The command that starts `harness`'s ACP adapter for `project`.
    pub fn adapter(&self, harness: &str, project: Option<&ProjectConfig>) -> Result<Vec<String>> {
        Ok(self.commands(harness, project)?.adapter)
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
    /// Folder holding the repositories (bare clones `<name>.git` or checkouts), relative to the project root.
    pub repositories: String,
    /// Folder holding the goals, relative to the project root.
    pub goals: String,
    /// Harness `dk run` uses without `--claude` or `--opencode`.
    pub harness: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub repos: BTreeMap<String, RepoOverride>,
    /// The command that starts a harness's ACP adapter in this project; wins over `config.toml`.
    /// The same as `[harnesses.<name>] adapter`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub adapters: BTreeMap<String, Vec<String>>,
    /// How docket runs each harness in this project; wins over `config.toml`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub harnesses: BTreeMap<String, HarnessCommands>,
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
            harnesses: BTreeMap::new(),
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
        let c = GlobalConfig::default().commands("opencode", None).unwrap();
        let bin = std::env::var("DOCKET_OPENCODE").unwrap_or_else(|_| "opencode".into());
        assert_eq!(c.api, vec![bin, "api".to_string()]);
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

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_harness_command_sets_every_use_and_a_use_key_overrides_it() {
        let project: ProjectConfig =
            toml::from_str("[harnesses.opencode]\ncommand = [\"ocenv\"]\n").unwrap();
        let c = GlobalConfig::default()
            .commands("opencode", Some(&project))
            .unwrap();
        assert_eq!(c.adapter, v(&["ocenv", "acp"]));
        assert_eq!(c.api, v(&["ocenv", "api"]));
        assert_eq!(c.tui, v(&["ocenv"]));

        let project: ProjectConfig = toml::from_str(
            "[harnesses.opencode]\ncommand = [\"ocenv\"]\nadapter = [\"env\", \"X=1\", \"opencode\", \"acp\"]\n",
        )
        .unwrap();
        let c = GlobalConfig::default()
            .commands("opencode", Some(&project))
            .unwrap();
        assert_eq!(c.adapter, v(&["env", "X=1", "opencode", "acp"]));
        assert_eq!(c.api, v(&["ocenv", "api"]));

        // `[adapters]` is the adapter key under another name.
        let project: ProjectConfig = toml::from_str(
            "[adapters]\nopencode = [\"a\"]\n[harnesses.opencode]\ncommand = [\"ocenv\"]\n",
        )
        .unwrap();
        let c = GlobalConfig::default()
            .commands("opencode", Some(&project))
            .unwrap();
        assert_eq!(c.adapter, v(&["a"]));
        assert_eq!(c.tui, v(&["ocenv"]));

        // Claude Code's adapter is not derived from its command.
        let project: ProjectConfig =
            toml::from_str("[harnesses.claude]\ncommand = [\"cw\"]\n").unwrap();
        let c = GlobalConfig::default()
            .commands("claude", Some(&project))
            .unwrap();
        assert_eq!(c.adapter, v(CLAUDE_ADAPTER));
        assert_eq!(c.api, v(&["cw", "agents"]));
        assert_eq!(c.tui, v(&["cw"]));
    }

    #[test]
    fn the_project_wins_over_the_user_for_each_use() {
        let global: GlobalConfig =
            toml::from_str("[harnesses.opencode]\ncommand = [\"g\"]\ntui = [\"gt\"]\n").unwrap();
        let project: ProjectConfig =
            toml::from_str("[harnesses.opencode]\napi = [\"p\", \"api\"]\n").unwrap();
        let c = global.commands("opencode", Some(&project)).unwrap();
        assert_eq!(c.api, v(&["p", "api"]));
        assert_eq!(c.adapter, v(&["g", "acp"]));
        assert_eq!(c.tui, v(&["gt"]));
        let empty: ProjectConfig = toml::from_str("[harnesses.opencode]\ntui = []\n").unwrap();
        assert!(global.commands("opencode", Some(&empty)).is_err());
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
