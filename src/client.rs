//! Talking to `dk serve`. Nothing here starts it.

use crate::protocol::{Ctx, Request};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;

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
        r#for: std::env::var(crate::names::FOR_VAR).ok(),
        ..Ctx::default()
    }
}

/// The machine this process's requests are for (docs/specs/machines.md, "Naming what is on another machine").
struct Target {
    /// Another machine than this one.
    on: Option<String>,
    /// The machine that was asked for, this one too: what names are printed with.
    shown: Option<String>,
    /// The names the last request had, without their machine.
    names: Vec<String>,
}

static TARGET: Mutex<Target> = Mutex::new(Target {
    on: None,
    shown: None,
    names: Vec::new(),
});

fn target() -> std::sync::MutexGuard<'static, Target> {
    TARGET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Send what follows to `machine`, as `--on` says.
pub fn set_machine(machine: &str) {
    let mut t = target();
    t.on = (machine != crate::machines::my_name()).then(|| machine.to_string());
    t.shown = Some(machine.to_string());
}

/// The machine asked for, when it is another one or every name is to be printed with its own.
pub fn machine() -> Option<String> {
    target().shown.clone()
}

/// A name, ID or address as I can use it here: with its machine when that was named.
pub fn named(s: &str) -> String {
    let Some(m) = machine() else {
        return s.into();
    };
    if s.is_empty() || s == "-" || s.starts_with('/') {
        return s.into();
    }
    match s.rsplit_once('@') {
        Some((a, own)) if own == crate::machines::my_name() => a.into(),
        Some(_) => s.into(),
        None => format!("{s}@{m}"),
    }
}

/// `named` for the names and IDs in a sentence from another machine: those the request had, bots and session IDs.
pub fn named_in(text: &str, more: &[&str]) -> String {
    if machine().is_none() {
        return text.into();
    }
    let names = target().names.clone();
    let hex = |w: &str| w.chars().all(|c| c.is_ascii_hexdigit());
    text.split(' ')
        .map(|w| {
            let word = w.trim_end_matches([',', ';', ':', '.', ')']);
            // A handle is the start of the ID that was given, or the other way around.
            let handle = |n: &String| word.len() >= 4 && hex(n) && hex(word) && n.starts_with(word);
            let known = names.iter().any(|n| n == word || handle(n)) || more.contains(&word);
            if !word.contains('/')
                && (known || (word.len() >= 7 && hex(word)) || word.starts_with("bot:"))
            {
                format!("{}{}", named(word), &w[word.len()..])
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A request as it goes to `dk serve`: `@<machine>` on its names becomes `on`.
pub fn line(mut req: Request) -> Result<Value> {
    let mut found: Option<String> = machine();
    let mut names = Vec::new();
    for n in req.names_mut() {
        // A path can have an @ of its own.
        if n.contains('/') {
            continue;
        }
        if let Some((name, m)) = n
            .rsplit_once('@')
            .filter(|(a, m)| !a.is_empty() && !m.is_empty())
        {
            if let Some(f) = found.as_ref().filter(|f| *f != m) {
                bail!("the arguments name different machines: {f} and {m}");
            }
            found = Some(m.to_string());
            *n = name.to_string();
        }
        names.push(n.clone());
    }
    if let Some(m) = found.filter(|m| machine().as_ref() != Some(m)) {
        // This machine's own name says nothing new.
        if m != crate::machines::my_name() {
            set_machine(&m);
        }
    }
    let mut ctx = ctx();
    let mut t = target();
    t.names = names;
    if t.shown.is_some() && t.on.is_none() {
        // Asked for by name, this machine takes nothing from the current folder either.
        ctx.cwd = "/".into();
    }
    let mut v = req.to_line(&ctx);
    if let Some(m) = &t.on {
        v["on"] = Value::String(m.clone());
    }
    Ok(v)
}

/// An error, saying which machine has no such thing when there are several.
fn error(v: &Value) -> anyhow::Error {
    let e = v["error"].as_str().unwrap_or("dk serve failed");
    let lacks = [
        "no workspace ",
        "no project named ",
        "no bot named ",
        "no session ",
    ];
    let several = || {
        machine().or_else(|| {
            let cfg = crate::config::load_user().ok()?;
            (!cfg.machines.0.is_empty()).then(crate::machines::my_name)
        })
    };
    match lacks
        .iter()
        .any(|l| e.starts_with(l))
        .then(several)
        .flatten()
    {
        Some(m) => anyhow!("{e} on {m}"),
        None => anyhow!("{e}"),
    }
}

/// Send one request and wait for its answer: `(data, exit code)`.
pub fn request_exit(req: Request) -> Result<(Value, Option<i32>)> {
    let req = line(req)?;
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
        Err(error(&v))
    }
}

pub fn request(req: Request) -> Result<Value> {
    Ok(request_exit(req)?.0)
}

/// Send a streaming request (`ws_new`, `ws_add`, `ws_setup`, `project_new`): print each `out` line's text on stdout, then return
/// the `result` line's data, or its error.
pub fn request_stream(req: Request) -> Result<Value> {
    let req = line(req)?;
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
                return Err(error(&v));
            }
            _ => {}
        }
    }
    bail!(
        "dk serve closed the connection; see {}",
        crate::paths::server_log().display()
    )
}
