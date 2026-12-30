//! Spike: terminals in spaces, hosted by `dk serve` (docs/spikes/terminal.md).
//!
//! A terminal is a login shell on a pseudo-terminal whose folder is a space. It lives in `dk serve`'s memory,
//! outlives the clients attached to it, and ends when its shell exits, when it is killed, when its workspace
//! is deleted, or when `dk serve` stops. Clients attach with the streaming `term_attach` request: they get the
//! recent output, then live output, and send input and resizes back.
//! Not a design: see the questions in docs/spikes/terminal.md.

use crate::events;
use crate::people::Asker;
use crate::space::Space;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::broadcast;

/// How much recent output a terminal keeps for clients that attach later.
const BACKLOG: usize = 512 * 1024;

#[derive(Clone)]
pub enum Chunk {
    Data(Arc<Vec<u8>>),
    Exit(Option<i32>),
}

struct Out {
    backlog: VecDeque<u8>,
    exited: Option<Option<i32>>,
}

pub struct Term {
    pub id: String,
    pub space: Space,
    pub created: String,
    pub by: String,
    /// The person it is for, or everyone.
    pub whom: Option<String>,
    pid: i32,
    master: Mutex<File>,
    out: Mutex<Out>,
    tx: broadcast::Sender<Chunk>,
}

fn registry() -> &'static Mutex<HashMap<String, Arc<Term>>> {
    static R: OnceLock<Mutex<HashMap<String, Arc<Term>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn new_id() -> String {
    let mut b = [0u8; 4];
    if let Ok(mut f) = File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows.max(1),
        ws_col: cols.max(1),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// Start a login shell in a space.
pub fn start(space: &Space, who: &Asker, cols: u16, rows: u16) -> Result<Arc<Term>> {
    if !space.dir.is_dir() {
        bail!("{} has no folder", space.label());
    }
    let (mut m, mut s): (RawFd, RawFd) = (-1, -1);
    let mut ws = winsize(cols, rows);
    // SAFETY: openpty fills the two descriptors; the name and termios arguments may be null.
    // macOS takes the size as a mutable pointer, Linux as a const one.
    #[allow(clippy::unnecessary_mut_passed)]
    let rc = unsafe {
        libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut ws,
        )
    };
    if rc != 0 {
        bail!("openpty: {}", std::io::Error::last_os_error());
    }
    // SAFETY: both descriptors are ours from here; the files close them.
    let (master, slave) = unsafe { (File::from_raw_fd(m), File::from_raw_fd(s)) };
    unsafe {
        libc::fcntl(m, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut cmd = std::process::Command::new(&shell);
    cmd.arg("-l")
        .current_dir(&space.dir)
        .envs(space.env())
        .env("DOCKET_STARTED_BY", &who.by)
        .env(crate::names::FOR_VAR, who.whom.as_deref().unwrap_or(""))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave.try_clone()?);
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("cannot start {shell}: {e}"))?;
    drop(slave);
    drop(cmd);
    let reader = master.try_clone()?;
    let (tx, _) = broadcast::channel(1024);
    let term = Arc::new(Term {
        id: new_id(),
        space: space.clone(),
        created: crate::paths::now_rfc3339(),
        by: who.by.clone(),
        whom: who.whom.clone(),
        pid: child.id() as i32,
        master: Mutex::new(master),
        out: Mutex::new(Out {
            backlog: VecDeque::new(),
            exited: None,
        }),
        tx,
    });
    registry()
        .lock()
        .unwrap()
        .insert(term.id.clone(), term.clone());
    let t = term.clone();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = buf[..n].to_vec();
                    let mut out = t.out.lock().unwrap();
                    out.backlog.extend(&data);
                    let extra = out.backlog.len().saturating_sub(BACKLOG);
                    out.backlog.drain(..extra);
                    let _ = t.tx.send(Chunk::Data(Arc::new(data)));
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                // EIO once the shell and everything on the terminal has gone.
                Err(_) => break,
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        {
            let mut out = t.out.lock().unwrap();
            out.exited = Some(code);
            let _ = t.tx.send(Chunk::Exit(code));
        }
        registry().lock().unwrap().remove(&t.id);
        events::emit_for(
            t.whom.clone(),
            "terminal.exited",
            Some(&t.space),
            None,
            json!({"id": t.id, "code": code}),
        );
    });
    events::emit_for(
        who.whom.clone(),
        "terminal.started",
        Some(space),
        None,
        json!({"id": term.id, "by": who.by}),
    );
    Ok(term)
}

pub fn get(id: &str) -> Option<Arc<Term>> {
    registry().lock().unwrap().get(id).cloned()
}

impl Term {
    /// The recent output, a receiver for what follows, and whether the shell has exited.
    pub fn subscribe(&self) -> (Vec<u8>, broadcast::Receiver<Chunk>, Option<Option<i32>>) {
        let out = self.out.lock().unwrap();
        let rx = self.tx.subscribe();
        (out.backlog.iter().copied().collect(), rx, out.exited)
    }

    pub fn write(&self, data: &[u8]) -> Result<()> {
        self.master.lock().unwrap().write_all(data)?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = winsize(cols, rows);
        let fd = {
            use std::os::fd::AsRawFd;
            self.master.lock().unwrap().as_raw_fd()
        };
        // SAFETY: fd is the open master; TIOCSWINSZ reads the winsize.
        unsafe {
            libc::ioctl(fd, libc::TIOCSWINSZ as _, &ws);
        }
    }

    /// Hang up the terminal's process group; kill it if the terminal is still running after three seconds.
    /// Once the shell has exited its process group ID may belong to someone else, so that is checked first.
    pub fn kill(self: &Arc<Self>) {
        let pid = self.pid;
        unsafe {
            libc::kill(-pid, libc::SIGHUP);
        }
        let t = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            if t.out.lock().unwrap().exited.is_none() {
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
        });
    }

    pub fn json(&self) -> Value {
        json!({"id": self.id, "space": self.space.label(), "kind": self.space.kind.as_str(),
            "name": self.space.name, "dir": self.space.dir, "created": self.created, "by": self.by})
    }
}

/// Every terminal, oldest first, or those of one space.
pub fn list(dir: Option<&Path>) -> Vec<Arc<Term>> {
    let mut v: Vec<Arc<Term>> = registry()
        .lock()
        .unwrap()
        .values()
        .filter(|t| dir.is_none_or(|d| t.space.dir == d))
        .cloned()
        .collect();
    v.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
    v
}

/// Kill every terminal of a space (its workspace is being deleted).
pub fn kill_space(dir: &Path) {
    for t in list(Some(dir)) {
        t.kill();
    }
}

/// Kill every terminal (`dk serve` is stopping).
pub fn kill_all() {
    for t in list(None) {
        t.kill();
    }
}
