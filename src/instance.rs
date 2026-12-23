//! Which docket this process belongs to (docs/specs/instances.md): the folders of its daemon and the socket it is
//! reached at, settled once at start.

use crate::paths;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const SOCKET_VAR: &str = "DOCKET_SOCKET";
/// The folders of a daemon; what it starts gets `DOCKET_SOCKET` instead.
pub const FOLDER_VARS: &[&str] = &["DOCKET_STATE_DIR", "DOCKET_CONFIG_DIR"];

/// `dk serve` starts a daemon on folders; everything else reaches one at its socket.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Daemon,
    Client,
}

/// What said which instance to use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chosen {
    Socket,
    StateDir,
    Default,
}

impl Chosen {
    pub fn as_str(self) -> &'static str {
        match self {
            Chosen::Socket => SOCKET_VAR,
            Chosen::StateDir => "DOCKET_STATE_DIR",
            Chosen::Default => "default",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Instance {
    pub state: PathBuf,
    pub config: PathBuf,
    pub socket: PathBuf,
    pub chosen: Chosen,
}

/// `instance.toml` in the state folder: what the daemon that last ran there was.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Recorded {
    /// The canonical path of its `dk`.
    pub binary: PathBuf,
    pub config: PathBuf,
}

impl Recorded {
    pub fn read(state: &Path) -> Option<Recorded> {
        let s = std::fs::read_to_string(state.join("instance.toml")).ok()?;
        toml::from_str(&s).ok()
    }

    /// Record this process as the daemon of the instance.
    pub fn write(i: &Instance) -> Result<()> {
        let r = Recorded {
            binary: this_binary()?,
            config: i.config.clone(),
        };
        let path = i.state.join("instance.toml");
        paths::write_atomic(&path, &toml::to_string(&r)?)
            .with_context(|| format!("writing {}", path.display()))
    }
}

pub fn this_binary() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding this dk")?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn absolute(p: &Path) -> PathBuf {
    paths::absolute(&std::env::current_dir().unwrap_or_default(), p)
}

/// The folders an installed `dk` uses without docket's variables (docs/specs/spaces.md, "The daemon").
fn default_folders() -> (PathBuf, PathBuf) {
    let xdg = |name: &str, home: &str| {
        var(name)
            .unwrap_or_else(|| paths::home().join(home))
            .join("docket")
    };
    (
        absolute(&xdg("XDG_STATE_HOME", ".local/state")),
        absolute(&xdg("XDG_CONFIG_HOME", ".config")),
    )
}

/// The instance on folders: the variables', else the defaults.
fn on_folders() -> Instance {
    let (state, config) = default_folders();
    let chosen = match var("DOCKET_STATE_DIR") {
        Some(_) => Chosen::StateDir,
        None => Chosen::Default,
    };
    let state = var("DOCKET_STATE_DIR").map_or(state, |d| absolute(&d));
    let config = var("DOCKET_CONFIG_DIR").map_or(config, |d| absolute(&d));
    Instance {
        socket: state.join("dk.sock"),
        state,
        config,
        chosen,
    }
}

fn resolve(role: Role) -> Instance {
    let own = on_folders();
    let socket = match (role, var(SOCKET_VAR)) {
        (Role::Client, Some(s)) => absolute(&s),
        _ => return own,
    };
    let state = socket.parent().map(Path::to_path_buf).unwrap_or_default();
    Instance {
        config: Recorded::read(&state).map_or(own.config, |r| r.config),
        state,
        socket,
        chosen: Chosen::Socket,
    }
}

static CURRENT: OnceLock<Instance> = OnceLock::new();

/// The instance this process uses.
pub fn current() -> &'static Instance {
    CURRENT.get_or_init(on_folders)
}

/// Settle the instance before anything else, while the process has one thread. The identity of a session of another
/// docket is dropped: to this one it is noise.
pub fn init(role: Role) -> &'static Instance {
    let i = CURRENT.get_or_init(|| resolve(role));
    if var(SOCKET_VAR).is_some() && !inside() {
        for v in crate::names::IDENTITY_VARS {
            std::env::remove_var(v);
        }
    }
    i
}

/// Does this process run in something this instance's daemon started?
pub fn inside() -> bool {
    var(SOCKET_VAR).is_some_and(|s| same_socket(&s, &current().socket))
}

/// The same socket, which need not exist: only its folder is resolved.
fn same_socket(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| {
        let p = absolute(p);
        match (
            p.parent().and_then(|d| d.canonicalize().ok()),
            p.file_name(),
        ) {
            (Some(d), Some(f)) => d.join(f),
            _ => p,
        }
    };
    c(a) == c(b)
}

/// The environment of everything `dk serve` starts: its socket instead of its folders, no identity of its own, and
/// its `dk` first on `PATH`. Set while the process has one thread.
pub fn prepare_daemon() {
    for v in crate::names::IDENTITY_VARS.iter().chain(FOLDER_VARS) {
        std::env::remove_var(v);
    }
    std::env::set_var(SOCKET_VAR, &current().socket);
    let mut path = crate::host::bin_dir().into_os_string();
    if let Some(p) = std::env::var_os("PATH") {
        path.push(":");
        path.push(p);
    }
    std::env::set_var("PATH", path);
}
