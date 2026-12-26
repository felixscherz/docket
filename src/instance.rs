//! Which docket this process belongs to (docs/specs/instances.md): the folders of its daemon and the socket it is
//! reached at, settled once at start.

use crate::paths;
use anyhow::{anyhow, bail, Context, Result};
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
    Development,
    Default,
}

impl Chosen {
    pub fn as_str(self) -> &'static str {
        match self {
            Chosen::Socket => SOCKET_VAR,
            Chosen::StateDir => "DOCKET_STATE_DIR",
            Chosen::Development => "development build",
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
    /// Set when this process is a development build.
    pub dev: Option<Dev>,
}

/// What a development build knows about itself and the instance it uses.
#[derive(Clone, Debug)]
pub struct Dev {
    /// Its target folder, canonical.
    pub target: PathBuf,
    /// The instance folder: what is outside it is not this build's.
    pub folder: PathBuf,
}

/// `instance.toml` in the state folder: what the daemon that last ran there was.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Recorded {
    /// The canonical path of its `dk`.
    pub binary: PathBuf,
    pub config: PathBuf,
    /// The target folder when it is a development build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<PathBuf>,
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
            target: i.dev.as_ref().map(|d| d.target.clone()),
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
        dev: None,
    }
}

/// The target folder this binary is in, if it is a development build: the one it was built in, or one Cargo tagged.
fn target_folder(binary: &Path) -> Option<PathBuf> {
    // Empty when the build could not tell, which would match every path.
    let built_in = Path::new(env!("DK_BUILT_IN"));
    if built_in.is_absolute() {
        if let Ok(t) = built_in.canonicalize() {
            if binary.starts_with(&t) {
                return Some(t);
            }
        }
    }
    binary
        .ancestors()
        .skip(1)
        .find(|d| {
            std::fs::read_to_string(d.join("CACHEDIR.TAG"))
                .is_ok_and(|s| s.contains("created by cargo"))
        })
        .map(Path::to_path_buf)
}

/// Whether the `dk` at a path is a development build, which uses an instance of its own.
pub fn is_development(binary: &Path) -> bool {
    target_folder(&real(binary)).is_some()
}

/// `~/.docket/dev`, with a folder per development instance.
fn dev_root() -> PathBuf {
    paths::home().join(".docket/dev")
}

/// A name for a target folder: the folder that holds it, and a hash of its path that no version of docket changes.
fn dev_folder(target: &Path) -> PathBuf {
    let hash = target
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0x811c_9dc5u32, |h, b| {
            (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
        });
    let name: String = target
        .parent()
        .map(folder_name)
        .unwrap_or_default()
        .chars()
        .take(24)
        .collect();
    absolute(&dev_root().join(format!("{name}-{hash:08x}")))
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The instance a development build starts a daemon on.
fn dev_on_folders(target: PathBuf, binary: &Path) -> Result<Instance> {
    let (state, config, chosen) = match (var("DOCKET_STATE_DIR"), var("DOCKET_CONFIG_DIR")) {
        (None, None) => {
            let f = dev_folder(&target);
            (f.join("state"), f.join("config"), Chosen::Development)
        }
        (Some(s), Some(c)) => (absolute(&s), absolute(&c), Chosen::StateDir),
        _ => bail!("set both DOCKET_STATE_DIR and DOCKET_CONFIG_DIR, or neither"),
    };
    let folder = match (state.parent(), config.parent()) {
        (Some(a), Some(b)) if real(a) == real(b) => real(a),
        _ => bail!("DOCKET_STATE_DIR and DOCKET_CONFIG_DIR must be next to each other"),
    };
    if chosen == Chosen::StateDir {
        let (s, c) = default_folders();
        let foreign = Recorded::read(&state).is_some_and(|r| !r.binary.starts_with(&target));
        let taken = [
            (&state, foreign || real(&state) == real(&s)),
            (&config, real(&config) == real(&c)),
        ];
        if let Some((folder, _)) = taken.iter().find(|(_, t)| *t) {
            bail!(
                "this dk is a development build ({}); {} belongs to the installed docket. \
                 Unset DOCKET_STATE_DIR and DOCKET_CONFIG_DIR to use its own instance",
                binary.display(),
                folder.display()
            );
        }
    }
    Ok(Instance {
        socket: state.join("dk.sock"),
        state,
        config,
        chosen,
        dev: Some(Dev { target, folder }),
    })
}

fn resolve(role: Role) -> Result<Instance> {
    let binary = this_binary()?;
    let target = target_folder(&binary);
    if role == Role::Client {
        if let Some(i) = at_socket(target.as_deref()) {
            return Ok(i);
        }
    }
    match target {
        Some(t) => dev_on_folders(t, &binary),
        None => Ok(on_folders()),
    }
}

/// The instance at `DOCKET_SOCKET`. A development build follows it only to a daemon of its own build.
fn at_socket(target: Option<&Path>) -> Option<Instance> {
    let socket = absolute(&var(SOCKET_VAR)?);
    let state = socket.parent()?.to_path_buf();
    let recorded = Recorded::read(&state);
    let dev = match target {
        None => None,
        Some(t) => {
            if !recorded.as_ref()?.binary.starts_with(t) {
                return None;
            }
            Some(Dev {
                target: t.to_path_buf(),
                folder: real(state.parent()?),
            })
        }
    };
    Some(Instance {
        config: recorded.map_or_else(|| on_folders().config, |r| r.config),
        state,
        socket,
        chosen: Chosen::Socket,
        dev,
    })
}

static CURRENT: OnceLock<Instance> = OnceLock::new();

/// The instance this process uses.
pub fn current() -> &'static Instance {
    CURRENT.get_or_init(on_folders)
}

/// Settle the instance before anything else, while the process has one thread. The identity of a session of another
/// docket is dropped: to this one it is noise.
pub fn init(role: Role) -> Result<&'static Instance> {
    let i = match CURRENT.get() {
        Some(i) => i,
        None => {
            let i = resolve(role)?;
            CURRENT.get_or_init(|| i)
        }
    };
    if var(SOCKET_VAR).is_some() && !inside() {
        for v in crate::names::IDENTITY_VARS {
            std::env::remove_var(v);
        }
    }
    Ok(i)
}

/// Does this process run in something this instance's daemon started?
pub fn inside() -> bool {
    var(SOCKET_VAR).is_some_and(|s| same_socket(&s, &current().socket))
}

/// The same socket, which need not exist: only its folder is resolved.
fn same_socket(a: &Path, b: &Path) -> bool {
    real(a) == real(b)
}

/// A path with the links in the part of it that exists resolved.
fn real(p: &Path) -> PathBuf {
    let p = absolute(p);
    for a in p.ancestors() {
        if let Ok(c) = a.canonicalize() {
            return match p.strip_prefix(a) {
                Ok(rest) if !rest.as_os_str().is_empty() => c.join(rest),
                _ => c,
            };
        }
    }
    p
}

/// Why a development build does nothing with a path, or `None` when it is inside the instance folder. An installed
/// `dk` is not restricted.
pub fn outside(p: &Path) -> Option<String> {
    let dev = current().dev.as_ref()?;
    (!real(p).starts_with(&dev.folder)).then(|| {
        format!(
            "{} is outside this development instance ({})",
            p.display(),
            dev.folder.display()
        )
    })
}

/// Fail for a path outside a development instance.
pub fn check_inside(p: &Path) -> Result<()> {
    outside(p).map_or(Ok(()), |why| Err(anyhow!(why)))
}

/// A folder and those above it, up to the edge of a development instance.
pub fn upward(dir: &Path) -> impl Iterator<Item = &Path> {
    dir.ancestors().take_while(|d| outside(d).is_none())
}

/// The name of the development instance with this state folder; `None` for an installed docket.
pub fn development_name(i: &Instance) -> Option<String> {
    let recorded = || Recorded::read(&i.state).and_then(|r| r.target);
    let target = i.dev.as_ref().map(|d| d.target.clone()).or_else(recorded)?;
    let folder = real(i.state.parent()?);
    let name = folder_name(&folder);
    Some(if folder == real(&dev_folder(&target)) {
        name.rsplit_once('-')
            .map_or(name.clone(), |(n, _)| n.to_string())
    } else {
        name
    })
}

/// Does this development build use the instance it has by default?
pub fn uses_development_instance() -> bool {
    current()
        .dev
        .as_ref()
        .is_some_and(|d| d.folder == real(&dev_folder(&d.target)))
}

/// Make the folder of the default development instance, with the file `source` naming what it belongs to, before
/// anything is written there.
pub fn make_folder() -> Result<()> {
    if !uses_development_instance() {
        return Ok(());
    }
    let Some(dev) = &current().dev else {
        return Ok(());
    };
    let source = dev.folder.join("source");
    if source.exists() {
        return Ok(());
    }
    let of = dev.target.parent().unwrap_or(&dev.target);
    paths::write_atomic(&source, &format!("{}\n", of.display()))
        .with_context(|| format!("writing {}", source.display()))
}

/// The folder an instance in `~/.docket/dev` belongs to.
fn source_of(folder: &Path) -> Option<PathBuf> {
    if folder.parent().map(real) != Some(real(&dev_root())) {
        return None;
    }
    let s = std::fs::read_to_string(folder.join("source")).ok()?;
    Some(PathBuf::from(s.trim_end_matches('\n'))).filter(|p| p.is_absolute())
}

/// Is it certain that nothing is at this path?
fn is_gone(p: &Path) -> bool {
    matches!(p.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Wait until the folder this development instance belongs to is deleted; for any other instance, for ever.
pub async fn source_gone() {
    if let Some(source) = current().state.parent().and_then(source_of) {
        while !is_gone(&source) {
            tokio::time::sleep(paths::timeout(20)).await;
        }
    } else {
        std::future::pending::<()>().await;
    }
}

/// Development instances whose worktree is deleted. The caller removes those whose daemon does not run.
pub fn abandoned() -> Vec<PathBuf> {
    std::fs::read_dir(dev_root())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|d| source_of(d).is_some_and(|s| is_gone(&s)))
        .collect()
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
