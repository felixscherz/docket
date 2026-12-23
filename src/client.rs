//! Talking to `dk serve`. Nothing here starts it.

use crate::protocol::{Ctx, Request};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

pub const NOT_RUNNING: &str = "dk serve is not running; start it with dk serve";

/// `NOT_RUNNING` with the socket that was tried.
pub fn not_running() -> String {
    format!(
        "{NOT_RUNNING} (tried {})",
        crate::paths::socket_path().display()
    )
}

pub fn connect() -> Result<UnixStream> {
    UnixStream::connect(crate::paths::socket_path()).map_err(|_| anyhow!(not_running()))
}

/// Who asks and from where, sent with every request.
pub fn ctx() -> Ctx {
    Ctx {
        cwd: std::env::current_dir().unwrap_or_default(),
        caller: crate::names::caller(),
        session: std::env::var("DOCKET_SESSION").ok(),
        dir: std::env::var("DOCKET_DIR").ok().map(Into::into),
    }
}

/// Send one request and wait for its answer: `(data, exit code)`.
pub fn request_exit(req: Request) -> Result<(Value, Option<i32>)> {
    let req = req.to_line(&ctx());
    let mut stream = connect()?;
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
        Ok((v["data"].clone(), v["exit"].as_i64().map(|c| c as i32)))
    } else {
        Err(anyhow!(
            "{}",
            v["error"].as_str().unwrap_or("dk serve failed")
        ))
    }
}

pub fn request(req: Request) -> Result<Value> {
    Ok(request_exit(req)?.0)
}

/// Send a streaming request (`ws_new`, `ws_add`, `ws_setup`, `project_new`): print each `out` line's text on stdout, then return
/// the `result` line's data, or its error.
pub fn request_stream(req: Request) -> Result<Value> {
    let req = req.to_line(&ctx());
    let mut stream = connect()?;
    let mut line = serde_json::to_vec(&req)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    let out = std::io::stdout();
    for l in BufReader::new(stream).lines() {
        let l = l?;
        let v: Value = serde_json::from_str(&l)?;
        match v["type"].as_str() {
            Some("out") => {
                let mut o = out.lock();
                writeln!(o, "{}", v["text"].as_str().unwrap_or(""))?;
                o.flush()?;
            }
            Some("result") | None => {
                if v["ok"].as_bool() == Some(true) {
                    return Ok(v["data"].clone());
                }
                return Err(anyhow!(
                    "{}",
                    v["error"].as_str().unwrap_or("dk serve failed")
                ));
            }
            _ => {}
        }
    }
    bail!(
        "dk serve closed the connection; see {}",
        crate::paths::server_log().display()
    )
}
