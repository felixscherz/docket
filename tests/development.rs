//! Development builds and their instances (docs/specs/instances.md): a `dk` in a target folder beside an installed one.

mod common;
use common::{copy_program, dk_bin, git, Env, Out};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// A worktree with a build in `target/`, and a home folder short enough for a socket below it.
struct Tree {
    home: PathBuf,
    dir: PathBuf,
    env: Vec<(String, String)>,
}

fn short_tmp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("dk")
        .tempdir_in("/tmp")
        .unwrap()
}

impl Tree {
    fn new(tmp: &Path, name: &str) -> Tree {
        let tmp = tmp.canonicalize().unwrap();
        let t = Tree {
            home: tmp.join("h"),
            dir: tmp.join(name),
            env: Vec::new(),
        };
        std::fs::create_dir_all(&t.home).unwrap();
        let target = t.dir.join("target");
        std::fs::create_dir_all(target.join("debug")).unwrap();
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
        std::fs::write(target.join("CACHEDIR.TAG"), tag).unwrap();
        copy_program(&dk_bin(), &t.bin());
        t
    }

    fn bin(&self) -> PathBuf {
        self.dir.join("target/debug/dk")
    }

    fn with(mut self, env: &[(&str, &str)]) -> Tree {
        self.env
            .extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        self
    }

    fn cmd(&self, bin: &Path, cwd: &Path) -> Command {
        let mut c = Command::new(bin);
        c.current_dir(cwd);
        for (k, _) in
            std::env::vars().filter(|(k, _)| k.starts_with("DOCKET_") || k.starts_with("XDG_"))
        {
            c.env_remove(k);
        }
        c.env("HOME", &self.home)
            .env("DOCKET_TIMEOUT_SCALE", common::SCALE)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    fn dk_in(&self, cwd: &Path, args: &[&str]) -> Out {
        self.cmd(&self.bin(), cwd)
            .args(args)
            .output()
            .unwrap()
            .into()
    }

    fn dk(&self, args: &[&str]) -> Out {
        self.dk_in(&self.dir, args)
    }

    /// The only instance folder of this worktree.
    fn folder(&self) -> PathBuf {
        let name = self.dir.file_name().unwrap().to_str().unwrap().to_string();
        let found: Vec<PathBuf> = std::fs::read_dir(self.home.join(".docket/dev"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(&format!("{name}-"))
            })
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].clone()
    }

    fn serve(&self) -> Serve<'_> {
        let child = self
            .cmd(&self.bin(), &self.dir)
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        until("the development daemon", || {
            self.dk(&["serve", "status"]).code == 0
        });
        Serve(child, std::marker::PhantomData)
    }

    fn serve_in_background(&self) -> Stop<'_> {
        self.dk(&["serve", "restart"]).ok();
        Stop(self)
    }
}

struct Serve<'a>(Child, std::marker::PhantomData<&'a ()>);
impl Drop for Serve<'_> {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Stop<'a>(&'a Tree);
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.dk(&["serve", "stop"]);
    }
}

/// Long, since macOS checks each new copy of a program when it first runs.
fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..600 {
        if f() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

fn clone_of(url: &str, to: &Path) {
    git(Path::new("/"), &["clone", "-q", url, to.to_str().unwrap()]);
}

#[test]
fn an_agent_runs_the_docket_it_built_beside_the_one_that_hosts_it() {
    let mut mine = Env::serving_installed();
    let p = mine.project("proj", &["api"]);
    mine.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = p.join("workspaces/w");
    let id = Env::id(mine.dk_in(&p, &["session", "new", "w"]).ok());
    mine.bot("po");
    let before = (
        read(mine.config_path()),
        mine.serve.as_ref().unwrap().id(),
        mine.dk(&["bot", "ls"]).stdout,
    );

    // What a session of mine has in its environment.
    let sock = mine.root().join("state/dk.sock").display().to_string();
    let tmp = short_tmp();
    let agent = |name: &str| {
        Tree::new(tmp.path(), name).with(&[
            ("DOCKET_SOCKET", &sock),
            ("DOCKET_SESSION", &id),
            ("DOCKET_DIR", w.to_str().unwrap()),
            ("DOCKET_STARTED_BY", "bot:po"),
            ("XDG_STATE_HOME", "/nowhere"),
            ("XDG_CONFIG_HOME", "/nowhere"),
        ])
    };
    let (a, b) = (agent("one"), agent("two"));
    let _stop = (a.serve_in_background(), b.serve_in_background());
    let made = a.dk_in(&w, &["bot", "new", "x", "--role", "y"]);
    assert_eq!(made.ok().stderr, "dk: development docket one\n");
    // Its bot runs, on the fake agent.
    a.dk(&["bot", "start", "x"]).ok();
    let bots = a.dk(&["bot", "ls"]).ok().stdout.clone();
    assert!(
        bots.contains(a.folder().join("bots/x").to_str().unwrap()),
        "{bots}"
    );
    assert!(!b.dk(&["bot", "ls"]).ok().stdout.contains("bots/x"));
    // It is me there, in no session, and it does not find my workspace.
    let show = a.dk_in(&w, &["session", "show"]);
    show.fails();
    assert!(
        show.stderr.contains("not in a docket session"),
        "{}",
        show.stderr
    );
    let ws = a.dk_in(&w, &["ws", "new", "z"]);
    ws.fails();
    assert!(ws.stderr.contains("no project"), "{}", ws.stderr);
    let v = a.dk(&["serve", "status", "--json"]).ok().json();
    assert_eq!(
        (v["instance"].as_str(), v["chosen_by"].as_str()),
        (Some("one"), Some("development build"))
    );
    assert_eq!(v["binary"], a.bin().display().to_string());

    // The installed dk in that session still reaches my docket, which did not change.
    let out: Out = a
        .cmd(&mine.bin, &w)
        .args(["session", "show", "--json"])
        .output()
        .unwrap()
        .into();
    assert_eq!(out.ok().json()["session"]["id"], id);
    let after = (
        read(mine.config_path()),
        mine.serve.as_ref().unwrap().id(),
        mine.dk(&["bot", "ls"]).stdout,
    );
    assert_eq!(before, after);
    assert!(mine.serve.as_mut().unwrap().try_wait().unwrap().is_none());
}

#[test]
fn the_instance_has_its_own_folder_and_starter_configuration() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "a-worktree-with-a-very-long-name");
    // Asking makes nothing.
    assert_eq!(t.dk(&["serve", "status"]).code, 1);
    assert!(!t.home.join(".docket").exists());
    let _serve = t.serve();
    let dev = std::fs::read_dir(t.home.join(".docket/dev"))
        .unwrap()
        .flatten()
        .next()
        .unwrap();
    let name = dev.file_name().into_string().unwrap();
    let (name, hash) = name.rsplit_once('-').unwrap();
    assert_eq!(name, "a-worktree-with-a-very-l");
    assert!(
        hash.len() == 8 && hash.chars().all(|c| c.is_ascii_hexdigit()),
        "{hash}"
    );
    let f = dev.path();
    assert_eq!(read(f.join("source")).trim(), t.dir.display().to_string());
    let cfg: toml::Value = read(f.join("config/config.toml")).parse().unwrap();
    assert_eq!(cfg["bots_dir"].as_str(), f.join("bots").to_str());
    assert_eq!(cfg["projects_dir"].as_str(), f.join("projects").to_str());
    assert_eq!(cfg["harness"].as_str(), Some("fake"));
    assert!(cfg.get("on").is_none());
}

#[test]
fn folders_given_to_a_development_build_get_the_same_configuration() {
    let tmp = short_tmp();
    let f = tmp.path().canonicalize().unwrap().join("own");
    let t = Tree::new(tmp.path(), "wt").with(&[
        ("DOCKET_STATE_DIR", f.join("state").to_str().unwrap()),
        ("DOCKET_CONFIG_DIR", f.join("config").to_str().unwrap()),
    ]);
    let _serve = t.serve();
    // No development line: it does not use its default instance.
    assert_eq!(t.dk(&["bot", "new", "x"]).ok().stderr, "");
    assert!(f.join("bots/x/bot.toml").is_file());
    let cfg = read(f.join("config/config.toml"));
    assert!(
        cfg.contains("harness = \"fake\"") && !cfg.contains("[[on]]"),
        "{cfg}"
    );
    // Settings that are not there have the instance's defaults.
    std::fs::write(f.join("config/config.toml"), "harness = \"fake\"\n").unwrap();
    t.dk(&["project", "new", "p"]).ok();
    assert!(f.join("projects/p/docket.toml").is_file());
    assert!(!t.home.join(".docket").exists());
}

#[test]
fn a_development_build_refuses_the_installed_dockets_folders() {
    let mine = Env::serving_installed();
    let tmp = short_tmp();
    let (state, config) = (mine.root().join("state"), mine.root().join("config"));
    let other = Tree::new(tmp.path(), "other");
    let run = |env: &[(&str, &Path)], args: &[&str]| -> Out {
        let mut c = other.cmd(&other.bin(), &other.dir);
        for (k, v) in env {
            c.env(k, v);
        }
        c.args(args).output().unwrap().into()
    };
    let both = [
        ("DOCKET_STATE_DIR", state.as_path()),
        ("DOCKET_CONFIG_DIR", config.as_path()),
    ];
    for args in [
        &["serve", "restart"][..],
        &["serve"],
        &["bot", "new", "x"],
        &["serve", "stop"],
    ] {
        let out = run(&both, args);
        assert_eq!(out.code, 1, "{args:?}");
        let want = format!(
            "this dk is a development build ({}); {} belongs to the installed docket. \
             Unset DOCKET_STATE_DIR and DOCKET_CONFIG_DIR to use its own instance",
            other.bin().display(),
            state.display()
        );
        assert!(out.stderr.contains(&want), "{}", out.stderr);
    }
    mine.dk(&["bot", "ls"]).ok();
    // The folders an installed dk uses by default, before one ran there.
    let home = &other.home;
    let out = run(
        &[
            ("DOCKET_STATE_DIR", &home.join("x/docket")),
            ("DOCKET_CONFIG_DIR", &home.join("x/config")),
            ("XDG_STATE_HOME", &home.join("x")),
        ],
        &["serve"],
    );
    assert!(
        out.fails()
            .stderr
            .contains("belongs to the installed docket"),
        "{}",
        out.stderr
    );
    // One of them, or folders apart.
    for one in both {
        let out = run(&[one], &["bot", "ls"]);
        let want = "set both DOCKET_STATE_DIR and DOCKET_CONFIG_DIR, or neither";
        assert!(out.fails().stderr.contains(want), "{}", out.stderr);
    }
    let out = run(
        &[
            ("DOCKET_STATE_DIR", &home.join("a/state")),
            ("DOCKET_CONFIG_DIR", &home.join("b/config")),
        ],
        &["bot", "ls"],
    );
    let want = "DOCKET_STATE_DIR and DOCKET_CONFIG_DIR must be next to each other";
    assert!(out.fails().stderr.contains(want), "{}", out.stderr);
    assert!(!home.join("a").exists() && !home.join("x").exists());
}

#[test]
fn a_development_build_follows_a_socket_only_to_its_own_build() {
    let tmp = short_tmp();
    let (a, b) = (Tree::new(tmp.path(), "a"), Tree::new(tmp.path(), "b"));
    let _serve = (a.serve(), b.serve());
    a.dk(&["bot", "new", "in-a"]).ok();
    let sock = a.folder().join("state/dk.sock");
    let ls = |t: &Tree, bin: &Path| -> Out {
        t.cmd(bin, &t.dir)
            .env("DOCKET_SOCKET", &sock)
            .args(["bot", "ls"])
            .output()
            .unwrap()
            .into()
    };
    assert!(ls(&a, &a.bin()).ok().stdout.contains("in-a"));
    assert!(!ls(&b, &b.bin()).ok().stdout.contains("in-a"));
    // An installed dk may look into any.
    let e = Env::new_installed();
    let out = ls(&b, &e.bin);
    assert!(out.ok().stdout.contains("in-a"));
    assert_eq!(out.stderr, "");
    let out: Out = b
        .cmd(&e.bin, &b.dir)
        .env("DOCKET_SOCKET", &sock)
        .args(["serve", "status", "--json"])
        .output()
        .unwrap()
        .into();
    assert_eq!(out.ok().json()["instance"], "a");
}

#[test]
fn an_installed_dk_restarts_a_development_docket_with_its_own_build() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let _stop = t.serve_in_background();
    let e = Env::new_installed();
    let f = t.folder();
    let restart = || -> Out {
        t.cmd(&e.bin, &t.dir)
            .env("DOCKET_STATE_DIR", f.join("state"))
            .args(["serve", "restart"])
            .output()
            .unwrap()
            .into()
    };
    let status = || t.dk(&["serve", "status", "--json"]).ok().json();
    let old = status();
    restart().ok();
    let new = status();
    assert_ne!(old["pid"], new["pid"]);
    assert_eq!(
        (&new["binary"], &new["config"]),
        (&old["binary"], &old["config"])
    );
    // Without the build it stops nothing.
    let away = t.dir.join("target/debug/away");
    std::fs::rename(t.bin(), &away).unwrap();
    let out = restart();
    std::fs::rename(&away, t.bin()).unwrap();
    let want = format!(
        "the development build {} of this docket is gone",
        t.bin().display()
    );
    assert!(out.fails().stderr.contains(&want), "{}", out.stderr);
    assert_eq!(status()["pid"], new["pid"]);
}

#[test]
fn nothing_outside_the_instance_is_added() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let _serve = t.serve();
    let f = t.folder();
    let e = Env::new();
    let url = format!("file://{}", e.remote("api"));
    let out = tmp.path().canonicalize().unwrap().join("outside");
    std::fs::create_dir_all(out.join("bot")).unwrap();
    std::fs::write(out.join("bot/bot.toml"), "name = \"b\"\n").unwrap();
    clone_of(&url, &out.join("clone"));
    // A repository can be cloned from anywhere.
    t.dk(&["project", "new", "p", &url]).ok();
    std::os::unix::fs::symlink(&out, f.join("link")).unwrap();
    let config = read(f.join("config/config.toml"));
    let o = |p: &str| out.join(p).display().to_string();
    let link = f.join("link/clone").display().to_string();
    let refused: &[(&[&str], String)] = &[
        (&["bot", "add", &o("bot")], o("bot")),
        (&["bot", "new", "x", "--in", &o("")], o("x")),
        (&["project", "add", &o("clone")], o("clone")),
        (&["project", "new", "q", "--in", &o("")], o("q")),
        (&["project", "new", "q", &o("clone")], o("clone")),
        (&["repo", "add", &o("clone"), "--project", "p"], o("clone")),
        // Not through a link either.
        (&["repo", "add", &link, "--project", "p"], o("clone")),
    ];
    for (args, path) in refused {
        let r = t.dk(args);
        r.fails();
        let want = format!(
            "{path} is outside this development instance ({})",
            f.display()
        );
        let said = format!("{}{}", r.stdout, r.stderr);
        assert!(said.contains(&want), "{args:?}: {said}");
    }
    assert_eq!(read(f.join("config/config.toml")), config);
    assert!(
        !out.join("clone/docket.toml").exists()
            && !out.join("x").exists()
            && !out.join("q").exists()
    );
}

#[test]
fn a_daemon_leaves_everything_outside_its_instance_alone() {
    // A docket of mine with a setup that runs, a session, and a bot.
    let mine = Env::serving_installed();
    let p = mine.project("proj", &["api"]);
    mine.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let id = Env::id(mine.dk_in(&p, &["session", "new", "w"]).ok());
    let bot = mine.bot("po");
    let w = p.join("workspaces/w");

    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let f = {
        let _serve = t.serve();
        t.dk(&[
            "project",
            "new",
            "partly",
            &format!("file://{}", mine.remote("web")),
        ])
        .ok();
        t.dk(&[
            "project",
            "new",
            "folders",
            &format!("file://{}", mine.remote("db")),
        ])
        .ok();
        t.folder()
    };
    // By hand: my project and bot in the inventory, my clone in one project, my workspaces in another.
    let config = f.join("config/config.toml");
    let text = read(&config).replace(
        "projects = [",
        &format!("projects = [{:?}, ", p.display().to_string()),
    );
    let text = text.replace(
        "bots = []",
        &format!("bots = [{:?}]", bot.display().to_string()),
    );
    std::fs::write(&config, text).unwrap();
    let partly = f.join("projects/partly/docket.toml");
    let clone = p.join("repositories/api");
    std::fs::write(
        &partly,
        format!(
            "{}\n[repos.api]\npath = {:?}\n",
            read(&partly).replace("checkout = \".\"\n", ""),
            clone.display().to_string()
        ),
    )
    .unwrap();
    let docket = f.join("projects/folders/.docket");
    std::fs::create_dir_all(&docket).unwrap();
    std::fs::write(
        docket.join("workspace-folders"),
        format!("{}\n", p.join("workspaces").display()),
    )
    .unwrap();

    // A folder there whose record cannot be read would be a leftover of the project that names the folder.
    std::fs::create_dir_all(p.join("workspaces/broken/.docket")).unwrap();

    let _serve = t.serve();
    let ws = t
        .dk(&["ws", "ls", "--project", "folders"])
        .ok()
        .stdout
        .clone();
    assert!(!ws.contains("broken"), "{ws}");
    let why = |path: &Path| {
        format!(
            "{} is outside this development instance ({})",
            path.display(),
            f.display()
        )
    };
    let ls = t.dk(&["project", "ls"]).ok().stdout.clone();
    let of = |name: &str| ls.lines().find(|l| l.starts_with(name)).unwrap();
    assert!(
        of("proj ").ends_with(&format!("unreadable: {}", why(&p))),
        "{ls}"
    );
    let api = format!("unreadable: repos.api: {}", why(&clone));
    assert!(of("partly ").ends_with(&api), "{ls}");
    assert!(of("folders ").contains("workspaces 0"), "{ls}");
    let bots = t.dk(&["bot", "ls"]).ok().stdout.clone();
    assert!(bots.contains(&why(&bot)), "{bots}");
    // Named by path or by session, and most of all not deleted.
    let (wp, pp) = (w.display().to_string(), p.display().to_string());
    for args in [
        &["ws", "rm", &wp, "--force"][..],
        &["ws", "ls", "--project", &pp],
        &["session", "new", &format!("project:{pp}")],
        &["session", "show", &id],
        &["session", "stop", &id],
        &["bot", "rm", "po", "--delete", "--force"],
    ] {
        t.dk(args).fails();
    }
    t.dk_in(&w, &["ws", "show", "w"]).fails();
    assert_eq!(mine.state_of(&w, &id), "active");
    assert!(mine.launcher_alive(&id) && bot.join("bot.toml").is_file());
}

#[test]
fn a_development_daemon_ends_with_its_worktree() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let mut serve = t.serve();
    let f = t.folder();
    // Not when only the build is cleaned.
    let away = tmp.path().join("target");
    std::fs::rename(t.dir.join("target"), &away).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert!(serve.0.try_wait().unwrap().is_none());
    std::fs::remove_dir_all(&t.dir).unwrap();
    until("the daemon to end", || {
        serve.0.try_wait().unwrap().is_some()
    });
    assert!(!f.join("state/dk.sock").exists());
}

#[test]
fn starting_a_daemon_removes_the_instances_of_deleted_worktrees() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let dev = t.home.join(".docket/dev");
    let make = |name: &str, source: Option<&Path>| {
        let d = dev.join(name);
        std::fs::create_dir_all(d.join("state")).unwrap();
        if let Some(s) = source {
            std::fs::write(d.join("source"), format!("{}\n", s.display())).unwrap();
        }
        d
    };
    let gone = tmp.path().join("gone");
    let abandoned = make("gone-1", Some(&gone));
    let kept = make("kept-1", Some(&t.dir));
    let unmarked = make("unmarked", None);
    // One whose daemon still answers.
    let running = make("running-1", Some(&gone));
    let l = std::os::unix::net::UnixListener::bind(running.join("state/dk.sock")).unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut line = String::new();
            let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(&s), &mut line);
            let _ = std::io::Write::write_all(&mut &s, b"{\"ok\": false}\n");
        }
    });
    let _serve = t.serve();
    assert!(!abandoned.exists());
    assert!(kept.exists() && unmarked.exists() && running.exists());
}

#[test]
fn internal_commands_do_not_print_the_development_line() {
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let mut c = t.cmd(&t.bin(), &t.dir);
    let out: Out = c
        .arg("__fake-agent")
        .stdin(Stdio::null())
        .output()
        .unwrap()
        .into();
    assert_eq!(out.ok().stderr, "");
    assert_eq!(
        t.dk(&["debug", "paths"]).ok().stderr,
        "dk: development docket wt\n"
    );
}

#[test]
fn cargos_own_build_knows_itself_without_the_tag() {
    // Its target folder is recorded in it, whether or not Cargo tagged the folder.
    let tmp = short_tmp();
    let t = Tree::new(tmp.path(), "wt");
    let out: Out = t
        .cmd(&dk_bin(), &t.dir)
        .args(["serve", "status", "--json"])
        .output()
        .unwrap()
        .into();
    assert_eq!(out.code, 1);
    assert_eq!(out.json()["chosen_by"], "development build");
    // One instance per target folder, whatever the profile.
    let target = dk_bin().canonicalize().unwrap();
    let target = target
        .ancestors()
        .find(|d| d.join("debug").is_dir())
        .unwrap();
    let holds = target
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let name: String = holds.chars().take(24).collect();
    assert_eq!(out.json()["instance"], name);
}

#[test]
fn dockets_own_project_file_is_what_dk_init_writes() {
    let e = Env::serving();
    let own = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("docket.toml"));
    let url = format!("file://{}", e.remote("docket"));
    let clone = e.root().join("docket");
    clone_of(&url, &clone);
    e.dk_in(&clone, &["init"]).ok();
    assert_eq!(read(clone.join("docket.toml")), own);
    // A workspace is a worktree of its own, named by its slug, with a target folder of its own.
    e.dk_in(&clone, &["ws", "new", "feature"]).ok();
    let ws = e.root().join("docket-workspaces/feature");
    assert_eq!(
        git(&ws, &["rev-parse", "--show-toplevel"]).trim(),
        ws.display().to_string()
    );
}
