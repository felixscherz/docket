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
}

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

pub fn dk_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_dk"))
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
            "#!/bin/sh\nenv | grep '^DOCKET_' | sort > \"{root}/launcher-env-$DOCKET_SESSION\"\npwd > \"{root}/launcher-cwd-$DOCKET_SESSION\"\n\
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
        Env { tmp, serve: None }
    }

    /// A fresh environment with `dk serve` running and the fake launcher as the default harness `fake`.
    pub fn serving() -> Env {
        let mut e = Env::new();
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
        let mut c = Command::new(dk_bin());
        let root = self.root();
        c.current_dir(cwd)
            .env("HOME", root.join("home"))
            .env("DOCKET_CONFIG_DIR", root.join("config"))
            .env("DOCKET_STATE_DIR", root.join("state"))
            .env("DOCKET_TIMEOUT_SCALE", "0.05")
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
            "DOCKET_BOT_ID",
            "DOCKET_PORT_OFFSET",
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
        let sock = self.root().join("state/dk.sock");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if std::os::unix::net::UnixStream::connect(&sock).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("dk serve did not start");
    }

    /// Kill `dk serve` hard (SIGKILL), as a crash.
    pub fn kill_serve(&mut self) {
        if let Some(mut c) = self.serve.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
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
            let url = self.remote(r);
            self.dk_in(&p, &["repo", "add", &url]).ok();
        }
        p
    }

    /// A bot in the inventory.
    pub fn bot(&self, name: &str) -> PathBuf {
        let p = self.root().join("bots").join(name);
        self.dk(&["bot", "new", p.to_str().unwrap(), "--name", name])
            .ok();
        p
    }

    /// Wait until a condition holds, or panic.
    pub fn until(&self, what: &str, mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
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

    pub fn state_of(&self, space_dir: &Path, id: &str) -> String {
        self.record(space_dir, id)["state"]
            .as_str()
            .unwrap()
            .to_string()
    }

    pub fn log(&self, space_dir: &Path, id: &str) -> Vec<Value> {
        std::fs::read_to_string(space_dir.join(format!(".docket/sessions/{id}.jsonl")))
            .unwrap_or_default()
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
