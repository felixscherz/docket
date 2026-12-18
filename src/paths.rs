//! Where docket keeps its own files, and small helpers for time and timeouts.

use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `$DOCKET_STATE_DIR`, else `$XDG_STATE_HOME/docket`, else `~/.local/state/docket`.
pub fn state_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOCKET_STATE_DIR") {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("XDG_STATE_HOME") {
        return PathBuf::from(d).join("docket");
    }
    home().join(".local/state/docket")
}

/// `$DOCKET_CONFIG_DIR`, else `$XDG_CONFIG_HOME/docket`, else `~/.config/docket`.
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOCKET_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(d).join("docket");
    }
    home().join(".config/docket")
}

pub fn user_config() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn socket_path() -> PathBuf {
    state_dir().join("dk.sock")
}

pub fn server_log() -> PathBuf {
    state_dir().join("serve.log")
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `DOCKET_TIMEOUT_SCALE` (default 1), read once.
pub fn timeout_scale() -> f64 {
    static SCALE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *SCALE.get_or_init(|| {
        std::env::var("DOCKET_TIMEOUT_SCALE")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0)
    })
}

/// A timeout from this spec, scaled by `DOCKET_TIMEOUT_SCALE`.
pub fn timeout(secs: u64) -> Duration {
    Duration::from_secs_f64(secs as f64 * timeout_scale())
}

/// `~` and `~/…` become the home folder.
pub fn expand_tilde(s: &str) -> PathBuf {
    if s == "~" {
        home()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(s)
    }
}

/// An absolute, normalized path, without requiring it to exist.
pub fn absolute(base: &Path, p: &Path) -> PathBuf {
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    if let Ok(c) = joined.canonicalize() {
        return c;
    }
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Append a line to `serve.log`.
pub fn log(msg: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(state_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(server_log())
    {
        let _ = writeln!(f, "{} {msg}", now_rfc3339());
    }
}

/// Write a file atomically: to a temporary file next to it, then rename.
pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)
}
