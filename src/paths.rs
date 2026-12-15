//! Where docket keeps its own files: state (socket, logs, project registry) and configuration.

use std::path::PathBuf;

fn home() -> PathBuf {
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

pub fn socket_path() -> PathBuf {
    state_dir().join("dk.sock")
}

pub fn server_log() -> PathBuf {
    state_dir().join("serve.log")
}

pub fn web_token_file() -> PathBuf {
    state_dir().join("web-token")
}

/// Where `dk serve` writes the web UI's address once it listens.
pub fn web_file() -> PathBuf {
    state_dir().join("web.json")
}

pub fn events_log() -> PathBuf {
    state_dir().join("events.log")
}

pub fn projects_file() -> PathBuf {
    state_dir().join("projects")
}

/// Claude Code's transcripts: `$CLAUDE_CONFIG_DIR/projects`, else `~/.claude/projects`.
pub fn claude_projects_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DOCKET_CLAUDE_PROJECTS") {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return PathBuf::from(d).join("projects");
    }
    home().join(".claude/projects")
}

pub fn claude_settings() -> PathBuf {
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return PathBuf::from(d).join("settings.json");
    }
    home().join(".claude/settings.json")
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
