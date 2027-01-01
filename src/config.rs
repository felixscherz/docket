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
    /// Only for sessions that one of these started. One name can be written without a list.
    #[serde(default, deserialize_with = "one_or_more")]
    pub started_by: Option<Vec<String>>,
}

fn one_or_more<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a name or a list of names")]
    enum Names {
        One(String),
        More(Vec<String>),
    }
    Ok(Some(match Names::deserialize(d)? {
        Names::One(n) => vec![n],
        Names::More(n) => n,
    }))
}

impl Handler {
    /// `me` is no longer anybody (docs/specs/identities.md).
    fn mistake(&self) -> Option<String> {
        let by = self.started_by.as_ref()?;
        by.iter().any(|n| n == "me").then(|| {
            format!(
                "the [[on]] handler for {} has started_by = \"me\", which is gone; write \"user:{}\"",
                self.event,
                crate::people::owner()
            )
        })
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Hook {
    pub run: String,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct UserConfig {
    /// Where new bots and projects go; [`UserConfig::new_in`] gives the folder.
    #[serde(default)]
    pub bots_dir: Option<String>,
    #[serde(default)]
    pub projects_dir: Option<String>,
    /// Where group chats are (docs/specs/groups.md).
    #[serde(default)]
    pub groups_dir: Option<String>,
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
    /// This machine, to others (docs/specs/machines.md).
    #[serde(default)]
    pub machine: ThisMachine,
    /// The machines to link to, by their names.
    #[serde(default)]
    pub machines: Machines,
    /// The people of this docket besides its owner, and settings of the owner's (docs/specs/identities.md).
    #[serde(default)]
    pub people: BTreeMap<String, PersonConfig>,
    /// How often `dk serve` looks for workspaces' PRs (docs/specs/prs.md).
    #[serde(default)]
    pub forge: ForgeSettings,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct ThisMachine {
    #[serde(default)]
    pub name: Option<String>,
    /// The person whose docket it is.
    #[serde(default)]
    pub owner: Option<String>,
}

/// `[people.<name>]`.
#[derive(Deserialize, Default, Clone, Debug)]
pub struct PersonConfig {
    /// The name the page shows.
    #[serde(default)]
    pub name: Option<String>,
}

/// What a machine this one dials may do here.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Allow {
    Full,
    See,
    None,
}

/// `[machines]` in the order of the file.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Machines(pub Vec<(String, MachineConfig)>);

impl Machines {
    pub fn get(&self, name: &str) -> Option<&MachineConfig> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, m)| m)
    }
}

impl<'de> Deserialize<'de> for Machines {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Machines;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a table of machines")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> Result<Machines, A::Error> {
                let mut out = Vec::new();
                while let Some(e) = m.next_entry()? {
                    out.push(e);
                }
                Ok(Machines(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// `[machines.<name>]`: how to reach a machine, with `ssh` or with a command of my own.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
pub struct MachineConfig {
    #[serde(default)]
    pub ssh: Option<String>,
    /// The `dk` there, for `ssh`.
    #[serde(default)]
    pub dk: Option<String>,
    #[serde(default)]
    pub link: Option<Vec<String>>,
    /// When not set, nothing for a shared machine and everything for any other.
    #[serde(default)]
    pub allow: Option<Allow>,
}

/// `[forge]` in the user configuration (docs/specs/prs.md, "Looking").
#[derive(Deserialize, Default, Clone, Debug)]
pub struct ForgeSettings {
    /// Seconds between looks at a workspace where something is about to happen, a fifth as often elsewhere; 0 turns
    /// looking off. Default 60.
    #[serde(default)]
    pub interval: Option<u64>,
}

/// A repository of a project: `[repos.<name>]` in `docket.toml` (docs/specs/projects.md).
#[derive(Deserialize, Default, Clone, Debug)]
pub struct RepoConfig {
    /// The clone, default `repositories/<name>`; relative to the project folder, `~` the home folder.
    #[serde(default)]
    pub path: Option<String>,
    /// The remote to clone from.
    #[serde(default)]
    pub url: Option<String>,
    /// The base branch for new branches.
    #[serde(default)]
    pub base: Option<String>,
    /// The checkout path in a workspace, default `<name>`.
    #[serde(default)]
    pub checkout: Option<String>,
    /// Gitignore patterns of ignored files to copy, read after `.worktreeinclude`.
    #[serde(default)]
    pub include: Vec<String>,
    /// The forge CLI for this repository (`gh`, `glab` or `none`); found from the remote when unset.
    #[serde(default)]
    pub forge: Option<String>,
}

/// A project's `docket.toml`, checked by [`load_project`].
#[derive(Deserialize, Default, Clone, Debug)]
pub struct ProjectConfig {
    #[serde(default)]
    pub harness: Option<String>,
    /// The folder new workspaces go in, default `workspaces`.
    #[serde(default)]
    pub workspaces: Option<String>,
    /// The setup command, run through `sh -c` in each new workspace.
    #[serde(default)]
    pub setup: Option<String>,
    /// The forge CLI for every repository of the project (`gh`, `glab` or `none`).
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
    /// `[icon]` as written; `crate::icon` checks it (docs/specs/icons.md).
    #[serde(default)]
    pub icon: Option<toml::Value>,
}

/// A path setting: `~` is the home folder, a relative path is relative to the project folder.
pub fn project_relative(project: &Path, s: &str) -> PathBuf {
    let p = crate::paths::expand_tilde(s);
    crate::paths::absolute(project, &p)
}

/// A checkout path without `.` components, repeated `/` or a trailing `/`; `.` for the folder itself.
pub fn normalize_checkout(s: &str) -> String {
    let parts: Vec<&str> = s
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    let lead = if s.starts_with('/') { "/" } else { "" };
    if parts.is_empty() && lead.is_empty() {
        ".".into()
    } else {
        format!("{lead}{}", parts.join("/"))
    }
}

/// Check checkout paths against each other: `(repo, checkout)` pairs, normalised. An error names the setting.
pub fn check_checkouts(pairs: &[(String, String)]) -> std::result::Result<(), String> {
    for (repo, c) in pairs {
        if c.starts_with('/') {
            return Err(format!("repos.{repo}.checkout {c:?} is not relative"));
        }
        let comps: Vec<&str> = c.split('/').collect();
        if comps.contains(&"..") {
            return Err(format!("repos.{repo}.checkout {c:?} has a .. component"));
        }
        if matches!(comps[0], ".git" | ".docket") {
            return Err(format!(
                "repos.{repo}.checkout {c:?} is inside {}",
                comps[0]
            ));
        }
        if c == "." && pairs.len() > 1 {
            return Err(format!(
                "repos.{repo}.checkout is \".\", which needs a project with exactly one repository"
            ));
        }
    }
    for (i, (a, ca)) in pairs.iter().enumerate() {
        for (b, cb) in pairs.iter().skip(i + 1) {
            if ca == cb {
                return Err(format!(
                    "repos.{a}.checkout and repos.{b}.checkout are both {ca:?}"
                ));
            }
            let under = |x: &str, y: &str| y.starts_with(&format!("{x}/"));
            if under(ca, cb) || under(cb, ca) {
                return Err(format!(
                    "repos.{a}.checkout {ca:?} and repos.{b}.checkout {cb:?}: one is inside the other"
                ));
            }
        }
    }
    Ok(())
}

impl ProjectConfig {
    /// The folder new workspaces go in, absolute.
    pub fn workspaces_dir(&self, project: &Path) -> PathBuf {
        project_relative(project, self.workspaces.as_deref().unwrap_or("workspaces"))
    }

    /// A repository's clone, absolute.
    pub fn repo_path(&self, project: &Path, name: &str) -> PathBuf {
        match self.repos.get(name).and_then(|r| r.path.as_deref()) {
            Some(p) => project_relative(project, p),
            None => project.join("repositories").join(name),
        }
    }

    /// A repository's checkout path, normalised.
    pub fn checkout(&self, name: &str) -> String {
        normalize_checkout(
            self.repos
                .get(name)
                .and_then(|r| r.checkout.as_deref())
                .unwrap_or(name),
        )
    }

    /// Does the repository have a clone at its path? A missing path or an empty folder is not cloned.
    pub fn is_cloned(&self, project: &Path, name: &str) -> bool {
        is_clone(&self.repo_path(project, name))
    }
}

/// Is this folder a clone (the root of a non-bare git working tree)? Checked as `<path>/.git` existing.
pub fn is_clone(p: &Path) -> bool {
    p.join(".git").symlink_metadata().is_ok()
}

/// Is this path missing or an empty folder?
pub fn is_missing_or_empty(p: &Path) -> bool {
    match std::fs::read_dir(p) {
        Ok(mut rd) => rd.next().is_none(),
        Err(_) => !p.exists(),
    }
}

const PROJECT_KEYS: &[&str] = &[
    "harness",
    "workspaces",
    "setup",
    "forge",
    "repos",
    "launchers",
    "on",
    "before_delete",
    "icon",
];
const REPO_KEYS: &[&str] = &["path", "url", "base", "checkout", "include", "forge"];
const HANDLER_KEYS: &[&str] = &["event", "run", "started_by"];
const HOOK_KEYS: &[&str] = &["run"];

/// Check a parsed `docket.toml` against the rules of docs/specs/projects.md; the reason names the setting.
fn check_project(
    dir: &Path,
    table: &toml::Table,
    pc: &ProjectConfig,
) -> std::result::Result<(), String> {
    for k in table.keys() {
        if k == "repositories" {
            return Err(
                "repositories is no longer supported; name each repository under [repos]".into(),
            );
        }
        if !PROJECT_KEYS.contains(&k.as_str()) {
            return Err(format!("unknown setting {k}"));
        }
    }
    if let Some(repos) = table.get("repos").and_then(|v| v.as_table()) {
        for (name, v) in repos {
            let Some(t) = v.as_table() else {
                return Err(format!("repos.{name} is not a table"));
            };
            for k in t.keys() {
                if !REPO_KEYS.contains(&k.as_str()) {
                    return Err(format!("unknown setting repos.{name}.{k}"));
                }
            }
        }
    }
    if let Some(icon) = table.get("icon").and_then(|v| v.as_table()) {
        for k in icon.keys() {
            if !crate::icon::KEYS.contains(&k.as_str()) {
                return Err(format!("unknown setting icon.{k}"));
            }
        }
    }
    for (key, allowed) in [("on", HANDLER_KEYS), ("before_delete", HOOK_KEYS)] {
        if let Some(list) = table.get(key).and_then(|v| v.as_array()) {
            for (i, v) in list.iter().enumerate() {
                if let Some(t) = v.as_table() {
                    for k in t.keys() {
                        if !allowed.contains(&k.as_str()) {
                            return Err(format!("unknown setting {k} in [[{key}]] {}", i + 1));
                        }
                    }
                }
            }
        }
    }
    if let Some(why) = pc.on.iter().find_map(Handler::mistake) {
        return Err(why);
    }
    for name in pc.repos.keys() {
        crate::names::check_name("repository name", name)
            .map_err(|e| format!("repos.{name}: {e}"))?;
    }
    let pairs: Vec<(String, String)> = pc
        .repos
        .keys()
        .map(|n| (n.clone(), pc.checkout(n)))
        .collect();
    check_checkouts(&pairs)?;
    if let Some(why) = outside_in(dir, pc) {
        return Err(why);
    }
    for name in pc.repos.keys() {
        let p = pc.repo_path(dir, name);
        if p.exists() && !is_missing_or_empty(&p) && !(p.is_dir() && is_clone(&p)) {
            return Err(format!(
                "repos.{name}: {} is not the root of a git working tree",
                p.display()
            ));
        }
    }
    Ok(())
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
    /// `[icon]` as written; `crate::icon` checks it (docs/specs/icons.md).
    #[serde(default, skip_serializing)]
    pub icon: Option<toml::Value>,
}

/// Where new bots and projects go (docs/specs/onboarding.md), and where groups are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewIn {
    Bots,
    Projects,
    Groups,
}

impl UserConfig {
    /// `bots_dir`, `projects_dir` or `groups_dir`, absolute.
    pub fn new_in(&self, what: NewIn) -> Result<PathBuf> {
        let (key, set, default) = match what {
            NewIn::Bots => ("bots_dir", &self.bots_dir, BOTS_DIR),
            NewIn::Projects => ("projects_dir", &self.projects_dir, PROJECTS_DIR),
            NewIn::Groups => ("groups_dir", &self.groups_dir, GROUPS_DIR),
        };
        let instance = crate::instance::current();
        if let (None, Some(dev)) = (set, &instance.dev) {
            return Ok(dev.folder.join(key.trim_end_matches("_dir")));
        }
        let s = set.as_deref().unwrap_or(default);
        let p = crate::paths::expand_tilde(s);
        if !p.is_absolute() {
            return Err(anyhow!(
                "{key} in {} is {s:?}; it must be absolute or start with ~/",
                crate::paths::user_config().display()
            ));
        }
        Ok(p)
    }
}

const BOTS_DIR: &str = "~/.docket/bots";
const PROJECTS_DIR: &str = "~/.docket/projects";
const GROUPS_DIR: &str = "~/.docket/groups";

fn read_toml<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(s) => toml::from_str(&s).with_context(|| format!("invalid {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(anyhow!("reading {}: {e}", path.display())),
    }
}

pub fn load_user() -> Result<UserConfig> {
    // A development build never runs on the defaults of an installed docket.
    if crate::instance::current().dev.is_some() && !crate::paths::user_config().exists() {
        edit_user_config(|_| Ok(()))?;
    }
    read_toml(&crate::paths::user_config())
}

impl UserConfig {
    /// What is wrong in it that docket goes on without, each with what to write instead.
    pub fn mistakes(&self) -> Vec<String> {
        let file = crate::paths::user_config();
        self.on
            .iter()
            .filter_map(Handler::mistake)
            .map(|m| format!("{}: {m}", file.display()))
            .collect()
    }
}

/// Read and check a project's `docket.toml`. An error says why the project is unreadable, naming the setting.
pub fn load_project(dir: &Path) -> Result<ProjectConfig> {
    let p = dir.join("docket.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    check_project_text(dir, &s).map_err(|e| anyhow!("invalid {}: {e:#}", p.display()))
}

/// Check the text of a project's `docket.toml` as [`load_project`] does.
pub fn check_project_text(dir: &Path, text: &str) -> Result<ProjectConfig> {
    let table: toml::Table = toml::from_str(text)?;
    let pc: ProjectConfig = toml::Value::Table(table.clone()).try_into()?;
    check_project(dir, &table, &pc).map_err(|e| anyhow!(e))?;
    Ok(pc)
}

pub fn load_bot(dir: &Path) -> Result<BotConfig> {
    let p = dir.join("bot.toml");
    let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    let bot: BotConfig = toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))?;
    if let Some(why) = bot.on.iter().find_map(Handler::mistake) {
        return Err(anyhow!("invalid {}: {why}", p.display()));
    }
    Ok(bot)
}

/// The harness of a session when nothing chooses one.
pub const DEFAULT_HARNESS: &str = "claude";

/// The harnesses with a built-in launcher. This file is the only one that names any (AGENTS.md, guardrail 5).
pub const BUILTIN_HARNESSES: &[&str] = &["claude", "opencode"];

/// The built-in launchers.
/// opencode takes no system prompt over ACP, so its launcher adds the note for bots to its instructions
/// (docs/specs/awareness.md). A path that would need escaping in JSON is left out.
const OPENCODE_ACP: &str = r#"case "$DOCKET_NOTE" in ""|*[\\\"]*) ;; *) [ -n "${OPENCODE_CONFIG_CONTENT+set}" ] || export OPENCODE_CONFIG_CONTENT="{\"instructions\":[\"$DOCKET_NOTE\"]}" ;; esac; exec opencode acp"#;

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
            acp: sh(OPENCODE_ACP),
            tui: Some(sh(
                "exec opencode --standalone -s \"$DOCKET_ACP_SESSION_ID\"",
            )),
        }),
        _ => None,
    }
}

/// Why a development build leaves a project alone: a clone or workspace folder its `docket.toml` names is outside the
/// instance.
pub fn outside_in_project(dir: &Path) -> Option<String> {
    crate::instance::current().dev.as_ref()?;
    let s = std::fs::read_to_string(dir.join("docket.toml")).ok()?;
    outside_in(dir, &toml::from_str(&s).ok()?)
}

fn outside_in(dir: &Path, pc: &ProjectConfig) -> Option<String> {
    pc.repos
        .keys()
        .map(|n| (format!("repos.{n}"), pc.repo_path(dir, n)))
        .chain(std::iter::once((
            "workspaces".into(),
            pc.workspaces_dir(dir),
        )))
        .find_map(|(key, p)| Some(format!("{key}: {}", crate::instance::outside(&p)?)))
}

/// The user configuration of a development instance (docs/specs/instances.md): the fake agent, no notifications, and
/// everything in the instance.
fn development_config(dev: &crate::instance::Dev) -> String {
    let folder = |n: &str| toml_edit::value(dev.folder.join(n).display().to_string());
    format!(
        "# The configuration of a development docket. See docs/specs/instances.md.\n\
         bots = []\nprojects = []\n\n\
         bots_dir = {}\nprojects_dir = {}\n\n\
         # The fake agent of docket's tests; claude and opencode are there too.\n\
         harness = \"fake\"\n\n[launchers]\nfake = [\"dk\", \"__fake-agent\"]\n",
        folder("bots"),
        folder("projects")
    )
}

/// The text of a new user configuration. On macOS it holds the default notification handlers.
pub fn default_user_config() -> String {
    if let Some(dev) = &crate::instance::current().dev {
        return development_config(dev);
    }
    let mut s = String::from(
        "# docket's user configuration. See docs/specs/spaces.md.\n\
         bots = []\nprojects = []\n\n",
    );
    s.push_str(&format!(
        "# Where dk bot new and dk project new make them.\n\
         # bots_dir = {BOTS_DIR:?}\n# projects_dir = {PROJECTS_DIR:?}\n"
    ));
    if cfg!(target_os = "macos") {
        // By name, not by the path of this binary, which can grow old: `dk serve` puts its own `dk` first on the PATH
        // of handlers.
        let run = "dk __notify";
        let owner = crate::people::owner();
        s.push_str(&format!(
            "\n# Notifications are handlers; change or remove them like any other.\n\
             [[on]]\nevent = \"session.waiting\"\nstarted_by = \"user:{owner}\"\nrun = \"{run}\"\n\n\
             [[on]]\nevent = \"session.done\"\nstarted_by = \"user:{owner}\"\nrun = \"{run}\"\n\n\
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

/// Add `[machines.<name>]` with its ssh destination and `dk`, or remove it.
pub fn set_machine(name: &str, to: Option<(&str, Option<&str>)>) -> Result<()> {
    edit_user_config(|doc| {
        let machines = doc
            .entry("machines")
            .or_insert_with(|| {
                let mut t = toml_edit::Table::new();
                t.set_implicit(true);
                toml_edit::Item::Table(t)
            })
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("`machines` in config.toml is not a table"))?;
        machines.remove(name);
        if let Some((ssh, dk)) = to {
            let mut t = toml_edit::Table::new();
            t["ssh"] = toml_edit::value(ssh);
            if let Some(d) = dk {
                t["dk"] = toml_edit::value(d);
            }
            machines.insert(name, toml_edit::Item::Table(t));
        }
        Ok(())
    })
}

/// Set `name` or `owner` in `[machine]`.
pub fn set_this_machine(key: &str, value: &str) -> Result<()> {
    edit_user_config(|doc| {
        let t = doc
            .entry("machine")
            .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("`machine` in config.toml is not a table"))?;
        t.insert(key, toml_edit::value(value));
        Ok(())
    })
}

/// Set the owner's name, in the handlers that name the owner too.
pub fn set_owner(old: &str, new: &str) -> Result<()> {
    set_this_machine("owner", new)?;
    let (old, new) = (format!("user:{old}"), format!("user:{new}"));
    edit_user_config(|doc| {
        let handlers = doc.get_mut("on").and_then(|on| on.as_array_of_tables_mut());
        for h in handlers.into_iter().flat_map(|on| on.iter_mut()) {
            let Some(by) = h.get_mut("started_by").and_then(|b| b.as_value_mut()) else {
                continue;
            };
            let names = match by {
                toml_edit::Value::Array(names) => names.iter_mut().collect(),
                one => vec![one],
            };
            for n in names.into_iter().filter(|n| n.as_str() == Some(&old)) {
                let decor = n.decor().clone();
                *n = new.as_str().into();
                *n.decor_mut() = decor;
            }
        }
        Ok(())
    })
}

/// Add an empty `[people.<name>]`, or remove it.
pub fn set_person(name: &str, there: bool) -> Result<()> {
    edit_user_config(|doc| {
        let people = doc
            .entry("people")
            .or_insert_with(|| {
                let mut t = toml_edit::Table::new();
                t.set_implicit(true);
                toml_edit::Item::Table(t)
            })
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("`people` in config.toml is not a table"))?;
        people.remove(name);
        if there {
            people.insert(name, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        Ok(())
    })
}

fn edit_user_config(f: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>) -> Result<()> {
    // Two bots or projects made at once each keep their entry.
    static EDITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = EDITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::paths::user_config();
    crate::instance::make_folder()?;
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
