//! Starting `dk serve` detached, and telling which build a running one is. `dk serve restart` and the app use this;
//! no command starts a daemon by itself (docs/specs/spaces.md, docs/specs/app.md).

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// What the daemon at the socket says it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// No daemon answers on the socket.
    None,
    /// A daemon of this build.
    Same,
    /// A daemon of another build: its id, or none for one older than build ids.
    Other(Option<String>),
}

/// Ask the daemon at this process's socket for its build, waiting at most `limit` for the answer.
pub fn ping(limit: Duration) -> Answer {
    let Ok(mut s) = crate::client::connect() else {
        return Answer::None;
    };
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));
    let line = json!({"op": "ping", "ctx": crate::client::ctx()}).to_string() + "\n";
    if s.write_all(line.as_bytes()).is_err() {
        return Answer::None;
    }
    let mut resp = String::new();
    if BufReader::new(s).read_line(&mut resp).is_err() || resp.is_empty() {
        return Answer::None;
    }
    let v: Value = serde_json::from_str(&resp).unwrap_or_default();
    match v["build"].as_str() {
        Some(b) if b == crate::BUILD => Answer::Same,
        b => Answer::Other(b.map(String::from)),
    }
}

/// Wait for the daemon, told to stop, to stop answering. It gives running setups ten seconds to end, and then
/// running git commands ten, so it fails after 25.
pub fn wait_gone() -> Result<()> {
    let limit = crate::paths::timeout(25);
    let deadline = Instant::now() + limit;
    while crate::client::connect().is_ok() {
        if Instant::now() >= deadline {
            bail!(
                "dk serve was told to stop, but still runs after {} s; see {}",
                limit.as_secs_f64(),
                crate::paths::server_log().display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Start `binary serve` on this process's instance, with its configuration folder, in a session of its own so that
/// it outlives its starter, logging to `serve.log`. `env` is added to this process's environment first (the app's
/// login environment); docket's identity and socket variables are removed after it. Fails when no daemon answers
/// within five seconds, or when the process ends before one does.
pub fn start(binary: &Path, config: &Path, env: &[(String, String)]) -> Result<()> {
    crate::instance::make_folder()?;
    use std::os::unix::process::CommandExt;
    std::fs::create_dir_all(crate::paths::state_dir())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(crate::paths::server_log())?;
    let mut cmd = std::process::Command::new(binary);
    cmd.arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("DOCKET_STATE_DIR", crate::paths::state_dir())
        .env("DOCKET_CONFIG_DIR", config)
        .env_remove(crate::instance::SOCKET_VAR);
    for v in crate::names::IDENTITY_VARS {
        cmd.env_remove(v);
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("cannot run {}: {e}", binary.display()))?;
    for _ in 0..100 {
        if crate::client::connect().is_ok() {
            // It stays this process's child while this process runs: reap it when it ends.
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            bail!(
                "dk serve ended ({status}); see {}",
                crate::paths::server_log().display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::spawn(move || child.wait());
    bail!(
        "dk serve did not start; see {}",
        crate::paths::server_log().display()
    )
}

/// The last `n` lines of `serve.log`.
pub fn log_tail(n: usize) -> String {
    let text = std::fs::read_to_string(crate::paths::server_log()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}
