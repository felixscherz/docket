//! A throwaway environment for running the real `dk` binary: its own HOME, config and state folders,
//! a running `dk serve`, git remotes, and a fake launcher.
#![allow(dead_code)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

pub struct Env {
    pub tmp: tempfile::TempDir,
    pub serve: Option<Child>,
    /// The `dk` to run: Cargo's, which is a development build, or an installed one.
    pub bin: PathBuf,
    /// `DOCKET_TIMEOUT_SCALE` for `dk` and `dk serve`: `SCALE`, or `SHORT_SCALE` in a test that waits for a timeout.
    pub scale: &'static str,
}

/// Long enough that a machine busy with other builds does not reach a timeout: a session gets 60 seconds to start.
pub const SCALE: &str = "0.5";
/// For tests that wait for a timeout to pass: 120 seconds become 6, and 10 become half a second.
pub const SHORT_SCALE: &str = "0.05";

pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn ok(&self) -> &Self {
        assert_eq!(
            self.code, 0,
            "expected success\nstdout: {}\nstderr: {}",
            self.stdout, self.stderr
        );
        self
    }
    pub fn fails(&self) -> &Self {
        assert_ne!(self.code, 0, "expected failure\nstdout: {}", self.stdout);
        self
    }
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.stdout))
    }
}

impl From<Output> for Out {
    fn from(o: Output) -> Self {
        Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).to_string(),
            stderr: String::from_utf8_lossy(&o.stderr).to_string(),
        }
    }
}

/// The `dk` binary: Cargo's for the core's tests; for docket-web's, the one built next to `dk-web`.
pub fn dk_bin() -> PathBuf {
    if let Some(p) = option_env!("CARGO_BIN_EXE_dk") {
        return PathBuf::from(p);
    }
    match option_env!("CARGO_BIN_EXE_dk-web") {
        Some(p) => PathBuf::from(p).with_file_name("dk"),
        None => panic!("neither dk nor dk-web is built for these tests"),
    }
}

/// The owner of a docket that does not name one: the account's name, here one that needs no change.
pub fn owner() -> String {
    let o = Command::new("id").arg("-un").output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_lowercase()
}

/// The owner as docket writes it.
pub fn me() -> String {
    format!("user:{}", owner())
}

/// Whether a `dk serve` answers on the socket; one that was killed can leave it open for a moment.
fn answers(sock: &Path) -> bool {
    use std::io::{BufRead, BufReader, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(sock) else {
        return false;
    };
    let mut line = String::new();
    s.write_all(b"\n").is_ok()
        && s.set_read_timeout(Some(Duration::from_secs(5))).is_ok()
        && BufReader::new(s).read_line(&mut line).is_ok_and(|n| n > 0)
}

/// A program at another path, run once.
pub fn copy_program(from: &Path, to: &Path) {
    // Never copied over a link to itself, which would empty the program.
    if !to.exists() && std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).unwrap();
    }
    first_run(to);
}

/// Run a new program once with `--version`, which it must accept: macOS checks it then, which can take longer than the
/// tests' short timeouts. On Linux it cannot run while another test's new process still has it open for writing, which
/// lasts a moment.
pub fn first_run(program: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Command::new(program).arg("--version").output() {
            Ok(o) => return assert!(o.status.success(), "{}", program.display()),
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("{}: {e}", program.display()),
        }
    }
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl Env {
    /// A fresh environment with an empty user configuration (so no default handlers), not yet serving.
    pub fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["home", "config", "state", "bin"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(
            root.join("config/config.toml"),
            "bots = []\nprojects = []\n",
        )
        .unwrap();
        // The fake launcher: records its environment and folder, then runs the fake agent
        // (or fails, when FAKE_LAUNCHER_FAIL is set).
        let script = format!(
            "#!/bin/sh\nenv | grep '^DOCKET_' | sort > \"{root}/launcher-env-$DOCKET_SESSION\"\npwd > \"{root}/launcher-cwd-$DOCKET_SESSION\"\necho $$ > \"{root}/launcher-pid-$DOCKET_SESSION\"\n\
             if [ -n \"$FAKE_LAUNCHER_FAIL\" ]; then echo \"launcher broke: $FAKE_LAUNCHER_FAIL\" >&2; exit 7; fi\n\
             if [ -n \"$FAKE_LAUNCHER_HANG\" ]; then sleep 30; fi\n\
             exec \"{dk}\" __fake-agent\n",
            root = root.display(),
            dk = dk_bin().display()
        );
        let p = root.join("bin/fake-launcher");
        std::fs::write(&p, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            tmp,
            serve: None,
            bin: dk_bin(),
            scale: SCALE,
        }
    }

    /// Run a `dk` outside Cargo's target folder, as an installed one.
    pub fn use_installed(&mut self) {
        self.bin = self.installed("dk", &dk_bin());
    }

    pub fn installed(&self, name: &str, from: &Path) -> PathBuf {
        let dir = self.root().join("installed");
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join(name);
        copy_program(from, &to);
        to
    }

    /// A fresh environment with `dk serve` running and the fake launcher as the default harness `fake`.
    pub fn serving() -> Env {
        Env::new().serve_fake()
    }

    /// `serving` with timeouts short enough to wait for.
    pub fn serving_with_short_timeouts() -> Env {
        let mut e = Env::new();
        e.scale = SHORT_SCALE;
        e.serve_fake()
    }

    /// `new` with an installed `dk`.
    pub fn new_installed() -> Env {
        let mut e = Env::new();
        e.use_installed();
        e
    }

    /// `serving` with an installed `dk`, whose defaults are not a development instance's.
    pub fn serving_installed() -> Env {
        Env::new_installed().serve_fake()
    }

    fn serve_fake(self) -> Env {
        let mut e = self;
        e.write_config(&format!(
            "bots = []\nprojects = []\nharness = \"fake\"\n[launchers]\nfake = {{ acp = [\"{l}\"], tui = [\"{l}-tui\"] }}\n",
            l = e.launcher().display()
        ));
        let tui = format!(
            "#!/bin/sh\nenv | grep '^DOCKET_' | sort > \"{root}/tui-env\"\npwd > \"{root}/tui-cwd\"\nexit 5\n",
            root = e.root().display()
        );
        let p = e.root().join("bin/fake-launcher-tui");
        std::fs::write(&p, tui).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        e.start_serve();
        e
    }

    pub fn root(&self) -> PathBuf {
        self.tmp.path().canonicalize().unwrap()
    }

    pub fn launcher(&self) -> PathBuf {
        self.root().join("bin/fake-launcher")
    }

    pub fn config_path(&self) -> PathBuf {
        self.root().join("config/config.toml")
    }

    pub fn write_config(&self, text: &str) {
        std::fs::write(self.config_path(), text).unwrap();
    }

    pub fn append_config(&self, text: &str) {
        let mut s = std::fs::read_to_string(self.config_path()).unwrap();
        s.push_str(text);
        self.write_config(&s);
    }

    fn base_cmd(&self, cwd: &Path) -> Command {
        let mut c = Command::new(&self.bin);
        let root = self.root();
        c.current_dir(cwd)
            .env("HOME", root.join("home"))
            .env("DOCKET_CONFIG_DIR", root.join("config"))
            .env("DOCKET_STATE_DIR", root.join("state"))
            .env("DOCKET_TIMEOUT_SCALE", self.scale)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com");
        for v in [
            "DOCKET_DIR",
            "DOCKET_KIND",
            "DOCKET_NAME",
            "DOCKET_PROJECT_DIR",
            "DOCKET_HARNESS",
            "DOCKET_SESSION",
            "DOCKET_STARTED_BY",
            "DOCKET_FOR",
            "DOCKET_BOT_ID",
            "DOCKET_PORT_OFFSET",
            "DOCKET_ACP_SESSION_ID",
            "DOCKET_SOCKET",
            "XDG_STATE_HOME",
            "XDG_CONFIG_HOME",
        ] {
            c.env_remove(v);
        }
        c
    }

    pub fn start_serve(&mut self) {
        self.start_serve_with(&[]);
    }

    pub fn start_serve_with(&mut self, env: &[(&str, &str)]) {
        let mut c = self.base_cmd(&self.root());
        c.arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in env {
            c.env(k, v);
        }
        self.serve = Some(c.spawn().unwrap());
        self.wait_for_serve();
    }

    /// `dk serve` with a controlling terminal, as when it is started by hand; `tty` is the terminal's side of a pty.
    pub fn start_serve_in_terminal(&mut self, tty: std::os::fd::OwnedFd, env: &[(&str, &str)]) {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let mut c = self.base_cmd(&self.root());
        let fd = tty.as_raw_fd();
        c.arg("serve")
            .stdin(Stdio::from(tty.try_clone().unwrap()))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in env {
            c.env(k, v);
        }
        unsafe {
            c.pre_exec(move || {
                if libc::setsid() == -1 || libc::ioctl(fd, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        self.serve = Some(c.spawn().unwrap());
        self.wait_for_serve();
    }

    // Long, since macOS checks each new copy of a program when it first runs.
    fn wait_for_serve(&self) {
        let sock = self.root().join("state/dk.sock");
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if answers(&sock) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("dk serve did not start");
    }

    /// A folder with a `git` that runs the real one, except that `git fetch` waits while `<root>/hang-fetch`
    /// exists (touching `<root>/fetch-hanging` first). Put it first on `dk serve`'s `PATH`.
    pub fn fake_git_dir(&self) -> PathBuf {
        let dir = self.root().join("fakegit");
        std::fs::create_dir_all(&dir).unwrap();
        let real = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let script = format!(
            "#!/bin/sh
if [ \"$1\" = fetch ] && [ -e \"{root}/hang-fetch\" ]; then touch \"{root}/fetch-hanging\"; \
             while [ -e \"{root}/hang-fetch\" ]; do sleep 0.1; done; fi\n\
             if [ \"$1\" = fetch ] && [ -e \"{root}/fail-fetch\" ]; then echo 'fetch failed' >&2; exit 1; fi\n\
             exec \"{real}\" \"$@\"\n",
            root = self.root().display(),
            real = real.trim()
        );
        let p = dir.join("git");
        std::fs::write(&p, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    /// A `PATH` for `dk serve` without `npx`, so that no built-in launcher downloads anything. It has the git the tests
    /// use: `/usr/bin/git` on a Mac only looks for the real one, which can take longer than the short timeouts.
    pub fn path_without_npx(&self) -> String {
        let dir = self.root().join("only-git");
        std::fs::create_dir_all(&dir).unwrap();
        let real = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real = String::from_utf8(real.stdout).unwrap();
        std::os::unix::fs::symlink(real.trim(), dir.join("git")).unwrap();
        format!("{}:/usr/bin:/bin", dir.display())
    }

    /// `PATH` with a folder first.
    pub fn path_with(&self, dir: &Path) -> String {
        format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    /// Kill `dk serve` hard (SIGKILL), as a crash.
    pub fn kill_serve(&mut self) {
        if let Some(mut c) = self.serve.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// A `dk` command, not run yet.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = self.base_cmd(&self.root());
        c.args(args);
        c
    }

    pub fn dk_in(&self, cwd: &Path, args: &[&str]) -> Out {
        self.base_cmd(cwd).args(args).output().unwrap().into()
    }

    pub fn dk_env(&self, cwd: &Path, env: &[(&str, &str)], args: &[&str]) -> Out {
        let mut c = self.base_cmd(cwd);
        for (k, v) in env {
            c.env(k, v);
        }
        c.args(args).output().unwrap().into()
    }

    pub fn dk(&self, args: &[&str]) -> Out {
        self.dk_in(&self.root(), args)
    }

    /// A `dk` command running in the background, its output kept for `wait_with_output`.
    pub fn spawn_dk_out(&self, cwd: &Path, args: &[&str]) -> Child {
        self.base_cmd(cwd)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// A `dk` command whose stdin and stdout are ours to drive (for `dk acp`).
    pub fn spawn_dk(&self, cwd: &Path, args: &[&str]) -> Child {
        self.base_cmd(cwd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// A git remote with one commit on `main`, and its URL.
    pub fn remote(&self, name: &str) -> String {
        let src = self.root().join(format!("src-{name}"));
        std::fs::create_dir_all(&src).unwrap();
        git(&src, &["init", "-q", "-b", "main"]);
        std::fs::write(src.join("README.md"), format!("# {name}\n")).unwrap();
        git(&src, &["add", "."]);
        git(&src, &["commit", "-q", "-m", "init"]);
        std::fs::create_dir_all(self.root().join("remotes")).unwrap();
        let bare = self.root().join(format!("remotes/{name}.git"));
        git(
            &self.root(),
            &[
                "clone",
                "-q",
                "--bare",
                src.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        bare.display().to_string()
    }

    /// A project in the inventory with the given repositories cloned.
    pub fn project(&self, name: &str, repos: &[&str]) -> PathBuf {
        let p = self.root().join(name);
        std::fs::create_dir_all(&p).unwrap();
        self.dk_in(&p, &["init"]).ok();
        for r in repos {
            let url = format!("file://{}", self.remote(r));
            self.dk_in(&p, &["repo", "add", &url]).ok();
        }
        p
    }

    /// A bot in the inventory.
    pub fn bot(&self, name: &str) -> PathBuf {
        let p = self.root().join("bots").join(name);
        let parent = self.root().join("bots");
        self.dk(&["bot", "new", name, "--in", parent.to_str().unwrap()])
            .ok();
        p
    }

    /// Wait until a condition holds, or panic. Long, for a machine under load; it returns as soon as it can.
    pub fn until(&self, what: &str, mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    }

    /// The session ID a `dk session new` / `dk bot start` printed.
    pub fn id(out: &Out) -> String {
        out.stdout.trim().to_string()
    }

    pub fn record(&self, space_dir: &Path, id: &str) -> toml::Value {
        let s =
            std::fs::read_to_string(space_dir.join(format!(".docket/sessions/{id}.toml"))).unwrap();
        toml::from_str(&s).unwrap()
    }

    /// Whether the launcher process of a session (the fake agent, after exec) is still alive.
    pub fn launcher_alive(&self, id: &str) -> bool {
        let pid = std::fs::read_to_string(self.root().join(format!("launcher-pid-{id}"))).unwrap();
        Command::new("kill")
            .args(["-0", pid.trim()])
            .status()
            .unwrap()
            .success()
    }

    /// Event handlers that append each event (one JSON line) to `events.jsonl`.
    pub fn capture_events(&self) {
        self.append_config(&format!(
            "\n[[on]]\nevent = \"*\"\nrun = \"x=$(cat); printf '%s\\\\n' \\\"$x\\\" >> '{root}/events.jsonl'\"\n",
            root = self.root().display()
        ));
    }

    pub fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root().join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect()
    }

    pub fn wait_event(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let mut found = None;
        self.until(what, || {
            found = self.events().into_iter().find(|v| f(v));
            found.is_some()
        });
        found.unwrap()
    }

    pub fn state_of(&self, space_dir: &Path, id: &str) -> String {
        self.record(space_dir, id)["state"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The session log's complete lines; a line still being written is left out.
    pub fn log(&self, space_dir: &Path, id: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(space_dir.join(format!(".docket/sessions/{id}.jsonl")))
            .unwrap_or_default();
        let done = text.rfind('\n').map_or(0, |i| i + 1);
        text[..done]
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if self.serve.is_some() {
            let _ = self.dk(&["serve", "stop"]);
            if let Some(mut c) = self.serve.take() {
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline {
                    if let Ok(Some(_)) = c.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = c.kill();
            }
        }
    }
}

/// A scripted ACP client driving `dk acp`.
pub struct AcpClient {
    pub child: Child,
    rx: std::sync::mpsc::Receiver<Value>,
    pub seen: Vec<Value>,
    next: u64,
}

impl AcpClient {
    pub fn start(env: &Env, cwd: &Path, args: &[&str]) -> AcpClient {
        let mut all = vec!["acp"];
        all.extend_from_slice(args);
        let mut child = env.spawn_dk(cwd, &all);
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
        });
        AcpClient {
            child,
            rx,
            seen: Vec::new(),
            next: 1,
        }
    }

    pub fn send(&mut self, v: Value) {
        use std::io::Write;
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    /// Send a request; returns its ID.
    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        self.send(
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        id
    }

    /// Wait for a message matching `f`, keeping everything seen.
    pub fn wait_for(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        if let Some(v) = self.seen.iter().find(|v| f(v)) {
            return v.clone();
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) => {
                    self.seen.push(v.clone());
                    if f(&v) {
                        return v;
                    }
                }
                Err(_) => panic!("timed out waiting for {what}; seen:\n{}", self.dump()),
            }
        }
    }

    pub fn response(&mut self, id: u64) -> Value {
        self.wait_for(&format!("response {id}"), |v| {
            v["id"] == id && v.get("method").is_none()
        })
    }

    /// Call and wait for the result (panics on an error response).
    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.request(method, params);
        let r = self.response(id);
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    pub fn init(&mut self, elicitation: bool) -> Value {
        let mut caps = serde_json::json!({});
        if elicitation {
            caps["elicitation"] = serde_json::json!({"form": {}});
        }
        self.call(
            "initialize",
            serde_json::json!({"protocolVersion": 1, "clientCapabilities": caps}),
        )
    }

    /// The text of every agent_message_chunk seen so far.
    pub fn agent_text(&self) -> String {
        self.updates("agent_message_chunk")
    }

    pub fn updates(&self, kind: &str) -> String {
        self.seen
            .iter()
            .filter(|v| {
                v["method"] == "session/update" && v["params"]["update"]["sessionUpdate"] == kind
            })
            .map(|v| {
                v["params"]["update"]["content"]["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            })
            .collect()
    }

    /// Drain what has arrived so far, without waiting long.
    pub fn settle(&mut self) {
        while let Ok(v) = self.rx.recv_timeout(Duration::from_millis(300)) {
            self.seen.push(v);
        }
    }

    pub fn dump(&self) -> String {
        self.seen
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether `dk acp` exited within the time given.
    pub fn exits_within(&mut self, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for AcpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
