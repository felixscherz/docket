//! A throwaway docket environment: its own state and config folders, a project with
//! repositories cloned from bare remotes, a fake forge, and the fake ACP agent as adapter.

#![allow(dead_code)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

pub struct Env {
    pub tmp: tempfile::TempDir,
    pub root: PathBuf,
}

pub fn dk_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_dk"))
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

impl Env {
    pub fn new() -> Self {
        // Short paths: the socket path must stay under the OS limit.
        let tmp = tempfile::Builder::new()
            .prefix("dk")
            .tempdir_in("/tmp")
            .unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("proj");
        std::fs::create_dir_all(root.join("repositories")).unwrap();
        std::fs::create_dir_all(base.join("cfg")).unwrap();
        std::fs::write(
            base.join("cfg/config.toml"),
            format!("[adapters]\nclaude = [\"{}\", \"__fake-agent\"]\nopencode = [\"{}\", \"__fake-agent\"]\n", dk_bin().display(), dk_bin().display()),
        )
        .unwrap();
        std::fs::write(base.join("forge.json"), "{}").unwrap();
        std::fs::write(base.join("agents.json"), "[]").unwrap();
        let fake_claude = base.join("fake-claude");
        std::fs::write(
            &fake_claude,
            format!("#!/bin/sh\ncat {}\n", base.join("agents.json").display()),
        )
        .unwrap();
        Command::new("chmod")
            .arg("+x")
            .arg(&fake_claude)
            .status()
            .unwrap();
        let env = Env { tmp, root };
        let out = env.dk(&["init"]);
        assert!(out.status.success(), "{}", stderr(&out));
        env
    }

    pub fn base(&self) -> PathBuf {
        self.tmp.path().canonicalize().unwrap()
    }

    pub fn cmd(&self, dir: &Path, args: &[&str]) -> Command {
        let base = self.base();
        let mut c = Command::new(dk_bin());
        c.args(args)
            .current_dir(dir)
            .env("DOCKET_STATE_DIR", base.join("st"))
            .env("DOCKET_CONFIG_DIR", base.join("cfg"))
            .env("DOCKET_NO_NOTIFY", "1")
            .env("DOCKET_WEB_PORT", "0")
            .env("DOCKET_FAKE_FORGE", base.join("forge.json"))
            .env("DOCKET_CLAUDE", base.join("fake-claude"))
            .env("DOCKET_OPENCODE", "/nonexistent/opencode")
            .env("DOCKET_CLAUDE_PROJECTS", base.join("claude-projects"))
            .env_remove("TMUX");
        c
    }

    pub fn dk(&self, args: &[&str]) -> Output {
        self.cmd(&self.root, args).output().unwrap()
    }

    pub fn dk_ok(&self, args: &[&str]) -> String {
        let out = self.dk(args);
        assert!(
            out.status.success(),
            "dk {args:?} failed:\nstdout: {}\nstderr: {}",
            stdout(&out),
            stderr(&out)
        );
        stdout(&out)
    }

    /// A repository in `repositories/<name>`, cloned from a bare remote whose default branch is `default`.
    pub fn repo(&self, name: &str, default: &str) -> PathBuf {
        let remote = self.make_remote(name, default);
        let dir = self.root.join("repositories").join(name);
        git(
            &self.root.join("repositories"),
            &["clone", "-q", remote.to_str().unwrap(), name],
        );
        dir
    }

    /// A bare remote `remotes/<name>.git` whose default branch is `default`, with one commit
    /// (`README.md` and a `.gitignore` ignoring `.env` and `*.log`). Its seed checkout is `seed-<name>`.
    pub fn make_remote(&self, name: &str, default: &str) -> PathBuf {
        let remote = self.base().join(format!("remotes/{name}.git"));
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare", "-b", default]);
        let seed = self.base().join(format!("seed-{name}"));
        std::fs::create_dir_all(&seed).unwrap();
        git(&seed, &["init", "-q", "-b", default]);
        std::fs::write(seed.join("README.md"), "hello\n").unwrap();
        std::fs::write(seed.join(".gitignore"), ".env\n*.log\n").unwrap();
        git(&seed, &["add", "."]);
        git(&seed, &["commit", "-qm", "init"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "-q", "origin", default]);
        remote
    }

    pub fn remote(&self, name: &str) -> PathBuf {
        self.base().join(format!("remotes/{name}.git"))
    }

    /// Commit the project to `harness`, as `harness = "..."` in its docket.toml.
    pub fn set_harness(&self, harness: &str) {
        let toml = self.root.join("docket.toml");
        let text = std::fs::read_to_string(&toml).unwrap();
        let mut found = false;
        let text: Vec<String> = text
            .lines()
            .map(|l| {
                if l.starts_with("harness = ") {
                    found = true;
                    format!("harness = \"{harness}\"")
                } else {
                    l.to_string()
                }
            })
            .collect();
        assert!(found, "no harness line in docket.toml");
        std::fs::write(&toml, text.join("\n") + "\n").unwrap();
    }

    pub fn set_forge(&self, json: &str) {
        std::fs::write(self.base().join("forge.json"), json).unwrap();
    }

    pub fn set_claude_agents(&self, json: &str) {
        std::fs::write(self.base().join("agents.json"), json).unwrap();
    }

    pub fn ls_json(&self) -> Vec<Value> {
        serde_json::from_str(&self.dk_ok(&["ls", "--json"])).unwrap()
    }

    pub fn show_json(&self, target: &str) -> Value {
        serde_json::from_str(&self.dk_ok(&["show", target, "--json"])).unwrap()
    }

    /// The goal's sessions as `ls` reports them (does not mark anything seen).
    pub fn sessions(&self, slug: &str) -> Vec<Value> {
        self.ls_json()
            .into_iter()
            .find(|g| g["slug"] == slug)
            .map(|g| g["sessions"].as_array().cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn session(&self, slug: &str, handle: &str) -> Value {
        self.sessions(slug)
            .into_iter()
            .find(|s| s["id"].as_str().unwrap().starts_with(handle))
            .unwrap_or(Value::Null)
    }

    pub fn wait_activity(&self, slug: &str, handle: &str, want: &[&str], secs: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let s = self.session(slug, handle);
            if want.iter().any(|w| s["activity"] == *w) {
                return s;
            }
            if Instant::now() > deadline {
                let log =
                    std::fs::read_to_string(self.base().join("st/serve.log")).unwrap_or_default();
                panic!("session {handle} never became {want:?}; last: {s:#}\nserve.log:\n{log}");
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    pub fn events(&self) -> String {
        std::fs::read_to_string(self.base().join("st/events.log")).unwrap_or_default()
    }

    pub fn server_pid(&self) -> Option<i32> {
        let out = self.dk(&["serve", "status"]);
        let s = stdout(&out);
        s.split("pid ")
            .nth(1)?
            .split(')')
            .next()?
            .trim()
            .parse()
            .ok()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = self.cmd(&self.root.clone(), &["serve", "stop"]).output();
    }
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

pub fn wait_for(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

impl Env {
    /// A stand-in for the harness TUIs that records how it was started.
    pub fn fake_tui(&self) -> PathBuf {
        let script = self.base().join("fake-tui");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$(pwd) $@\" >> {}\necho \"DOCKET_PORT_OFFSET=${{DOCKET_PORT_OFFSET:-unset}}\" >> {}\n",
                self.base().join("tui.log").display(),
                self.base().join("tui-env.log").display()
            ),
        )
        .unwrap();
        Command::new("chmod")
            .arg("+x")
            .arg(&script)
            .status()
            .unwrap();
        script
    }

    /// `DOCKET_PORT_OFFSET` as each fake TUI saw it, one line per start.
    pub fn tui_env_log(&self) -> String {
        std::fs::read_to_string(self.base().join("tui-env.log")).unwrap_or_default()
    }

    pub fn tui_log(&self) -> String {
        std::fs::read_to_string(self.base().join("tui.log")).unwrap_or_default()
    }
}
