//! Harnesses: the agent tools docket runs sessions in.
//!
//! A project commits to one harness (`harness` in `docket.toml`); sessions of any other harness
//! are foreign to it and ignored. Everything outside this module reaches a harness only through
//! the [`Harness`] trait. Hosted sessions need none of it beyond the adapter command:
//! they speak ACP, which is the same for every harness.
//!
//! Adding a harness means one more implementation here, an entry in [`KNOWN`] and [`get`],
//! and its default commands in `config.rs`.

mod claude;
mod opencode;

use crate::config::{Commands, GlobalConfig};
use crate::observe::Source;
use crate::project::Project;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

pub use claude::ClaudeCode;
pub use opencode::Opencode;

/// The harnesses docket knows, by the name `docket.toml` uses.
pub const KNOWN: &[&str] = &["claude", "opencode"];

/// How a harness is named to a person.
pub fn label(name: &str) -> &str {
    match name {
        "claude" => "Claude Code",
        "opencode" => "opencode",
        other => other,
    }
}

/// Where a session docket does not host runs, as its harness reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A TUI process; docket finds its tmux pane from the pid.
    Tui,
    /// The harness's own background process (`claude --bg`).
    Background,
    /// The harness's shared service, which several clients may attach to (opencode's).
    /// Its place is the harness's name, as the events contract has it (`opencode`).
    Service,
}

/// A session docket does not host, as one read of its harness saw it.
#[derive(Debug, Clone)]
pub struct Observed {
    /// The harness's name.
    pub harness: &'static str,
    pub id: String,
    pub cwd: PathBuf,
    /// The process running it, when it has one of its own.
    pub pid: Option<i64>,
    pub kind: Kind,
    pub busy: bool,
    /// When its last turn ended (ms), when the harness keeps that itself.
    /// Otherwise docket records it from busy turning idle, and from hooks.
    pub turn_ended_at: Option<i64>,
    /// When the harness last showed it to the user (ms), if it tracks that.
    pub viewed_at: Option<i64>,
    /// Where it was read from.
    pub source: Source,
    /// Kept from an earlier read because the last one failed.
    pub stale: bool,
}

/// A session that ran in a goal folder, found on disk rather than in a read.
pub struct Ended {
    pub id: String,
    pub cwd: Option<PathBuf>,
}

/// What a harness's hook reports about a session.
#[derive(Debug, PartialEq)]
pub enum HookReport {
    /// It waits on the user, with this message.
    Waiting(String),
    /// It no longer waits.
    Cleared,
    /// The user sent a prompt: they have seen it.
    Prompted,
    /// A turn ended.
    TurnEnded,
}

/// What docket needs from a harness, for one project.
pub trait Harness: Send + Sync {
    /// The name `docket.toml` uses, such as `claude`.
    fn name(&self) -> &'static str;

    /// The commands docket runs for it in this project.
    fn commands(&self) -> &Commands;

    /// Where its sessions are read from: its api command, in the project root.
    fn source(&self) -> &Source;

    /// The sessions it runs now, docket's hosted ones included. One call, bounded by the api timeout.
    /// An error starting with `observe::NOT_FOUND` means its api command does not exist.
    fn read(&self) -> Result<Vec<Observed>, String>;

    /// Whether `read` lists every session that runs: then a session missing from it has ended.
    /// Otherwise it is unknown, unless docket hosted it.
    fn lists_all(&self) -> bool;

    /// Sessions that ran in `goal_dir`, found on disk, so ended ones are listed too.
    fn ended_in(&self, _goal_dir: &Path) -> Vec<Ended> {
        Vec::new()
    }

    /// An open permission request or question of a session, when `read` does not carry it.
    /// May cost a call to the harness, so docket asks only when the session is busy or shown in detail.
    fn waiting(&self, _s: &Observed) -> Option<String> {
        None
    }

    /// The text of a session's last agent message.
    fn last_message(&self, id: &str, goal_dir: &Path) -> Option<String>;

    /// Whether `last_message` is cheap enough to read on every poll.
    fn last_message_is_cheap(&self) -> bool {
        false
    }

    /// Read a report from the harness's hook (`dk hook <name>`).
    fn hook_report(&self, _req: &Value) -> Option<HookReport> {
        None
    }

    /// Its TUI, starting a new session on `prompt`.
    fn tui_new(&self, prompt: &str) -> Command;

    /// Its TUI, resuming session `id`; for a session in its service, attaching to it there.
    fn tui_resume(&self, id: &str) -> Command;

    /// Its TUI, attaching to a session that runs in its background process.
    fn tui_attach(&self, _id: &str) -> Option<Command> {
        None
    }

    /// Stop a session that runs outside docket, for `dk done --force`; what was done, if anything.
    fn stop(&self, _s: &Observed) -> Option<String> {
        None
    }
}

/// The command `cmd`, without a shell.
pub(crate) fn command(cmd: &[String]) -> Command {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]);
    c
}

/// The project's harness.
pub fn for_project(project: &Project) -> Result<Arc<dyn Harness>> {
    let name = project.config.harness.as_str();
    if !KNOWN.contains(&name) {
        bail!(
            "unknown harness {name:?} in docket.toml; docket knows {}",
            KNOWN.join(", ")
        );
    }
    let commands = GlobalConfig::load()?.commands(name, Some(&project.config))?;
    get(name, commands, project.root.clone())
}

/// The harness `name` with `commands`, for the project at `root`.
pub fn get(name: &str, commands: Commands, root: PathBuf) -> Result<Arc<dyn Harness>> {
    let source = Source {
        api: commands.api.clone(),
        root,
    };
    Ok(match name {
        "claude" => Arc::new(ClaudeCode { commands, source }),
        "opencode" => Arc::new(Opencode { commands, source }),
        other => bail!(
            "unknown harness {other:?} in docket.toml; docket knows {}",
            KNOWN.join(", ")
        ),
    })
}

/// Whether the project's harness's api command is the default one: a default that does not
/// exist is a harness not installed, which is not worth a message.
pub fn configured(h: &dyn Harness) -> bool {
    h.commands().api != GlobalConfig::default_commands(h.name()).api
}
