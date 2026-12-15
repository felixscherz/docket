//! Talking to `dk serve`, starting it when it is not running.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn connect() -> Option<UnixStream> {
    UnixStream::connect(crate::paths::socket_path()).ok()
}

/// Start `dk serve` in the background, detached from this terminal.
pub fn spawn_server() -> Result<()> {
    std::fs::create_dir_all(crate::paths::state_dir())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(crate::paths::server_log())?;
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.args(["serve", "--foreground"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().context("starting dk serve")?;
    Ok(())
}

fn connect_or_start() -> Result<UnixStream> {
    if let Some(s) = connect() {
        return Ok(s);
    }
    spawn_server()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(s) = connect() {
            return Ok(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!(
        "dk serve did not start; see {}",
        crate::paths::server_log().display()
    )
}

/// Send one request and wait for its answer, however long it takes.
pub fn request(req: Value) -> Result<Value> {
    let mut stream = connect_or_start()?;
    let mut line = serde_json::to_vec(&req)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp)?;
    if resp.is_empty() {
        bail!(
            "dk serve closed the connection; see {}",
            crate::paths::server_log().display()
        );
    }
    let v: Value = serde_json::from_str(&resp)?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v["data"].clone())
    } else {
        Err(anyhow!(
            "{}",
            v["error"].as_str().unwrap_or("dk serve failed")
        ))
    }
}

/// Send a request only if `dk serve` runs; never start it. For hooks.
pub fn request_if_running(req: Value, timeout: Duration) -> Option<Value> {
    let mut stream = connect()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let mut line = serde_json::to_vec(&req).ok()?;
    line.push(b'\n');
    stream.write_all(&line).ok()?;
    let mut resp = String::new();
    BufReader::new(stream).read_line(&mut resp).ok()?;
    serde_json::from_str(&resp).ok()
}

pub fn running() -> bool {
    connect().is_some()
}
