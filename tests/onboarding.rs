//! docs/specs/onboarding.md: bots and projects in one step. Git and credentials are in `git_access.rs`.

mod common;
use common::{git, Env};
use std::path::{Path, PathBuf};

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

fn toml_of(p: &Path) -> toml::Value {
    toml::from_str(&read(p.join("docket.toml"))).unwrap()
}

fn url(e: &Env, name: &str) -> String {
    format!("file://{}", e.remote(name))
}

fn clone(e: &Env, name: &str, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    git(
        &e.root(),
        &["clone", "-q", &url(e, name), at.to_str().unwrap()],
    );
}

fn home(e: &Env) -> PathBuf {
    e.root().join("home")
}

// ---------- bots ----------

#[test]
fn a_name_and_a_role_make_a_bot_in_the_default_folder() {
    let e = Env::serving_installed();
    let out = e.dk(&[
        "bot",
        "new",
        "Product Owner",
        "--role",
        "\n\n  - You look after the backlog.\n\nAsk me first.\n\n",
    ]);
    out.ok();
    let dir = home(&e).join(".docket/bots/product-owner");
    assert!(
        out.stdout
            .contains(&format!("created bot product-owner in {}", dir.display())),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("dk bot start product-owner"));
    assert!(!out.stdout.contains("no role"));
    let agents = read(dir.join("AGENTS.md"));
    assert!(
        agents
            .contains("## Role\n\n  - You look after the backlog.\n\nAsk me first.\n\n## Memory\n"),
        "{agents}"
    );
    assert!(!agents.contains("Describe what this bot does"));
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [".gitignore", "AGENTS.md", "CLAUDE.md", "bot.toml", "memory"]
    );
    let cfg: toml::Value = toml::from_str(&read(e.config_path())).unwrap();
    assert_eq!(
        cfg["bots"].as_array().unwrap(),
        &[toml::Value::from(dir.to_str().unwrap())]
    );
    // Not started, and it can be.
    assert!(e.dk(&["bot", "ls"]).ok().stdout.contains("main - none"));
    e.dk(&["bot", "start", "product-owner"]).ok();
}

#[test]
fn a_role_can_come_from_standard_input_or_later() {
    let e = Env::serving_installed();
    let mut c = e.spawn_dk(&e.root(), &["bot", "new", "a", "--role", "-"]);
    use std::io::Write;
    c.stdin
        .take()
        .unwrap()
        .write_all(b"From a pipe.\n")
        .unwrap();
    assert!(c.wait().unwrap().success());
    let bots = home(&e).join(".docket/bots");
    assert!(read(bots.join("a/AGENTS.md")).contains("## Role\n\nFrom a pipe.\n\n## Memory"));
    for (name, args) in [("b", &[][..]), ("c", &["--role", " \n "])] {
        let out = e.dk(&[&["bot", "new", name], args].concat());
        out.ok();
        let agents = bots.join(name).join("AGENTS.md");
        assert!(
            out.stdout.contains(&format!(
                "{name} has no role yet; write it in {}",
                agents.display()
            )),
            "{}",
            out.stdout
        );
        assert!(read(agents).contains("Describe what this bot does"));
    }
}

#[test]
fn a_bot_that_cannot_be_made_leaves_nothing() {
    let e = Env::serving_installed();
    e.dk(&["bot", "new", "po"]).ok();
    let cfg = read(e.config_path());
    let bots = home(&e).join(".docket/bots");
    // The name, as typed or converted, is taken.
    let out = e.dk(&["bot", "new", "PO", "--in", "elsewhere"]);
    assert!(out.fails().stderr.contains("already in the inventory"));
    assert!(!e.root().join("elsewhere").exists());
    // A folder with a bot that is not in the inventory.
    std::fs::create_dir_all(bots.join("old")).unwrap();
    std::fs::write(bots.join("old/bot.toml"), "name = \"old\"\n").unwrap();
    let out = e.dk(&["bot", "new", "old"]);
    assert!(
        out.fails()
            .stderr
            .contains(&format!("dk bot add {}", bots.join("old").display())),
        "{}",
        out.stderr
    );
    // No name, and an argument in the wrong place, as the command was before.
    for bad in ["!!", "~/bots/x", "git@example.com:acme/api.git"] {
        e.dk(&["bot", "new", bad]).fails();
    }
    e.dk(&["bot", "new", "~/bots/x", "--name", "x"]).fails();
    assert_eq!(read(e.config_path()), cfg);
    // A failure after the folder was made: it and its parents go.
    e.write_config("bots = \"not a list\"\n");
    e.dk(&["bot", "new", "q", "--in", "deep/er"]).fails();
    e.write_config(&cfg.replace("bots = [", "bots = [ 1, "));
    e.dk(&["bot", "new", "q", "--in", "deep/er"]).fails();
    assert!(!e.root().join("deep").exists());
}

#[test]
fn the_folders_for_new_ones_are_settings_beside_the_inventory() {
    let e = Env::serving_installed();
    e.dk(&["bot", "new", "first"]).ok();
    let cfg = read(e.config_path());
    e.write_config(&format!(
        "bots_dir = \"~/my bots\"\nprojects_dir = \"{}/code\"\n{cfg}",
        e.root().display()
    ));
    e.dk(&["bot", "new", "second"]).ok();
    e.dk(&["project", "new", "acme"]).ok();
    assert!(home(&e).join("my bots/second/bot.toml").exists());
    assert!(e.root().join("code/acme/docket.toml").exists());
    // Nothing is lost, and the folder itself is not searched.
    std::fs::create_dir_all(home(&e).join("my bots/byhand")).unwrap();
    std::fs::write(
        home(&e).join("my bots/byhand/bot.toml"),
        "name = \"byhand\"\n",
    )
    .unwrap();
    let ls = e.dk(&["bot", "ls"]).ok().stdout.clone();
    assert!(ls.contains("first") && ls.contains("second") && !ls.contains("byhand"));
    // An entry that matches already is not repeated.
    let cfg = read(e.config_path());
    e.write_config(&cfg.replace("bots = [", "bots = [\"~/globbed/*\", "));
    let cfg = read(e.config_path());
    e.dk(&["bot", "new", "third", "--in", "~/globbed"]).ok();
    assert_eq!(read(e.config_path()), cfg);
    // Not absolute: refused where it is needed, naming the setting.
    e.write_config(&cfg.replace("~/my bots", "my bots"));
    let out = e.dk(&["bot", "new", "fourth"]);
    assert!(out.fails().stderr.contains("bots_dir"), "{}", out.stderr);
    e.dk(&["bot", "new", "fourth", "--in", "~/x"]).ok();
}

#[test]
fn a_new_user_configuration_names_the_settings() {
    let mut e = Env::new_installed();
    std::fs::remove_file(e.config_path()).unwrap();
    e.start_serve();
    e.dk(&["bot", "new", "po"]).ok();
    let cfg = read(e.config_path());
    assert!(cfg.contains("# bots_dir = \"~/.docket/bots\"\n"), "{cfg}");
    assert!(
        cfg.contains("# projects_dir = \"~/.docket/projects\"\n"),
        "{cfg}"
    );
    assert!(e.dk(&["bot", "ls"]).ok().stdout.contains("po"));
}

#[test]
fn bots_made_at_once_all_get_their_entry_and_one_of_a_name() {
    let e = Env::serving_installed();
    let all: Vec<_> = (0..6)
        .map(|i| e.spawn_dk_out(&e.root(), &["bot", "new", &format!("b{}", i / 2)]))
        .collect();
    let ok = all
        .into_iter()
        .filter_map(|c| c.wait_with_output().ok())
        .filter(|o| o.status.success())
        .count();
    assert_eq!(ok, 3);
    let ls = e.dk(&["bot", "ls"]).ok().stdout.clone();
    assert_eq!(ls.lines().count(), 3, "{ls}");
    assert!(!ls.contains("unavailable") && !ls.contains("conflict"));
}

// ---------- projects from URLs ----------

#[test]
fn a_name_and_urls_make_a_project_that_workspaces_can_be_made_from() {
    let e = Env::serving_installed();
    let (a, b) = (url(&e, "api"), url(&e, "MyWeb"));
    clone(&e, "lib", &e.root().join("mine/lib"));
    let out = e.dk(&[
        "project",
        "new",
        "Acme",
        &a,
        &b,
        "mine/lib",
        "--harness",
        "fake",
    ]);
    out.ok();
    let p = home(&e).join(".docket/projects/acme");
    let t = toml_of(&p);
    assert_eq!(t["harness"].as_str(), Some("fake"));
    assert_eq!(t["repos"]["api"]["url"].as_str(), Some(a.as_str()));
    assert_eq!(t["repos"]["myweb"]["url"].as_str(), Some(b.as_str()));
    assert_eq!(
        t["repos"]["lib"]["path"].as_str(),
        Some("../../../../mine/lib"),
        "a relative path is relative to the project"
    );
    assert!(t["repos"]["api"].get("checkout").is_none());
    assert!(p.join("repositories/api/README.md").exists());
    assert!(p.join("repositories/myweb/README.md").exists());
    let ignored = read(p.join(".gitignore"));
    for l in ["/workspaces/", "/repositories/", "/.docket/"] {
        assert!(ignored.lines().any(|x| x == l), "{ignored}");
    }
    assert!(out.stdout.contains("cloned api") && out.stdout.contains("cloned myweb"));
    // The command it prints works.
    let hint = out
        .stdout
        .split("make a workspace with dk ")
        .nth(1)
        .unwrap();
    e.dk(&hint.split_whitespace().collect::<Vec<_>>()).ok();
    assert!(p.join("workspaces/first-change/api/README.md").exists());
}

#[test]
fn one_url_makes_workspaces_that_are_the_repository_until_there_is_a_second() {
    let e = Env::serving_installed();
    let out = e.dk(&["project", "new", "api", &url(&e, "api"), "--in", "code"]);
    out.ok();
    let p = e.root().join("code/api");
    assert_eq!(toml_of(&p)["repos"]["api"]["checkout"].as_str(), Some("."));
    let hint = out
        .stdout
        .split("make a workspace with dk ")
        .nth(1)
        .unwrap();
    e.dk(&hint.split_whitespace().collect::<Vec<_>>()).ok();
    assert!(p.join("workspaces/first-change/README.md").exists());
    let out = e.dk_in(&p, &["repo", "add", &url(&e, "web")]);
    out.ok();
    assert!(
        out.stdout
            .contains("new workspaces have api in a folder of its own"),
        "{}",
        out.stdout
    );
    assert!(toml_of(&p)["repos"]["api"].get("checkout").is_none());
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api", "--repo", "web"])
        .ok();
    assert!(p.join("workspaces/w/api/README.md").exists());
    assert!(p.join("workspaces/w/web/README.md").exists());
    // The first workspace keeps its layout, works on, and cannot take the second repository.
    e.dk_in(&p, &["ws", "add", "first-change", "web"]).fails();
    assert!(p.join("workspaces/first-change/README.md").exists());
    e.dk_in(&p, &["ws", "rm", "first-change"]).ok();
    // A third changes nothing about the others.
    let out = e.dk_in(&p, &["repo", "add", &url(&e, "docs")]);
    assert!(!out.ok().stdout.contains("folder of its own"));
}

#[test]
fn a_url_git_cannot_read_leaves_nothing_and_every_one_is_named() {
    let e = Env::serving_installed();
    let cfg = read(e.config_path());
    let out = e.dk(&[
        "project",
        "new",
        "acme",
        &url(&e, "api"),
        "file:///nowhere/one.git",
        "file:///nowhere/two.git",
    ]);
    out.fails();
    for u in ["file:///nowhere/one.git: ", "file:///nowhere/two.git: "] {
        assert!(out.stderr.contains(u), "{}", out.stderr);
    }
    assert!(out
        .stderr
        .contains("does not appear to be a git repository"));
    assert_eq!(out.stderr.matches("docket uses your git setup").count(), 1);
    assert!(out
        .stderr
        .contains("\n  git ls-remote file:///nowhere/one.git\n"));
    assert!(!home(&e).join(".docket").exists());
    assert_eq!(read(e.config_path()), cfg);
}

#[test]
fn a_project_that_is_refused_leaves_nothing() {
    let e = Env::serving_installed();
    let api = url(&e, "api");
    e.dk(&["project", "new", "acme"]).ok();
    let full = home(&e).join(".docket/projects/full");
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("x"), "").unwrap();
    let cfg = read(e.config_path());
    let bare = e.root().join("remotes/api.git");
    let bare = bare.to_str().unwrap();
    for (args, why) in [
        (&["Acme", &api][..], "already in the inventory"),
        (&["full", &api], "dk project add"),
        (&["!", &api], "no project name"),
        (&[&api], "the name comes first"),
        (&["x", &api, &api], "two repositories would be named api"),
        (&["x", bare], "is a bare repository"),
        (&["x", "nowhere"], "is not a folder"),
        (&["x", "https://me:s3cret@example.com/a.git"], "password"),
    ] {
        let out = e.dk(&[&["project", "new"], args].concat());
        out.fails();
        assert!(out.stderr.contains(why), "{args:?}: {}", out.stderr);
        assert!(!out.stderr.contains("s3cret"), "{}", out.stderr);
    }
    assert!(!home(&e).join(".docket/projects/x").exists());
    assert_eq!(read(e.config_path()), cfg);
}

#[test]
fn a_clone_that_fails_after_the_check_keeps_the_project() {
    let mut e = Env::serving_installed();
    let (a, b) = (url(&e, "api"), url(&e, "web"));
    // A git whose clone of web fails while <root>/fail-web exists.
    let real = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let bin = e.root().join("failgit");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("git"),
        format!(
            "#!/bin/sh\ncase \"$*\" in clone*web.git*) if [ -e '{}/fail-web' ]; then echo 'fatal: disk full' >&2; exit 128; fi;; esac\n\
             exec '{}' \"$@\"\n",
            e.root().display(),
            String::from_utf8(real.stdout).unwrap().trim()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(e.root().join("fail-web"), "").unwrap();
    common::first_run(&bin.join("git"));
    e.dk(&["serve", "stop"]).ok();
    e.serve.take().unwrap().wait().unwrap();
    let path = e.path_with(&bin);
    e.start_serve_with(&[("PATH", &path)]);
    let out = e.dk(&["project", "new", "acme", &a, &b]);
    assert_eq!(out.code, 1);
    assert!(
        out.stderr.contains("web: fatal: disk full")
            && out.stderr.contains(
                "the project is made; run dk repo clone --project acme to clone what is missing"
            ),
        "{}",
        out.stderr
    );
    let ls = e.dk(&["project", "ls"]).ok().stdout.clone();
    assert!(ls.contains("api,web (not cloned)"), "{ls}");
    std::fs::remove_file(e.root().join("fail-web")).unwrap();
    e.dk(&["repo", "clone", "--project", "acme"]).ok();
    e.dk(&["ws", "new", "w", "--project", "acme", "--repo", "web"])
        .ok();
}

#[test]
fn an_empty_repository_and_a_project_without_any() {
    let e = Env::serving_installed();
    let bare = e.root().join("empty.git");
    git(&e.root(), &["init", "-q", "--bare", bare.to_str().unwrap()]);
    let out = e.dk(&["project", "new", "a", &format!("file://{}", bare.display())]);
    out.ok();
    assert!(
        out.stdout
            .contains("empty is empty; push a first commit before making a workspace"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("dk ws new"));
    let out = e.dk(&["project", "new", "b"]);
    assert!(out.ok().stdout.contains("dk repo add"), "{}", out.stdout);
}

// ---------- projects from folders ----------

#[test]
fn a_folder_of_clones_becomes_a_project_that_names_them() {
    let e = Env::serving_installed();
    let p = e.root().join("acme");
    clone(&e, "api", &p.join("api"));
    clone(&e, "web", &p.join("My Web"));
    clone(&e, "dup", &p.join("my-web"));
    clone(&e, "hid", &p.join(".hidden"));
    clone(&e, "deep", &p.join("sub/deep"));
    clone(&e, "far", &e.root().join("far"));
    std::os::unix::fs::symlink(e.root().join("far"), p.join("link")).unwrap();
    git(
        &p.join("api"),
        &["worktree", "add", "-q", "../api-tree", "-b", "tree"],
    );
    let out = e.dk(&["project", "add", "acme"]);
    out.ok();
    let t = toml_of(&p);
    let repos = t["repos"].as_table().unwrap();
    assert_eq!(repos.keys().collect::<Vec<_>>(), ["api", "my-web"]);
    assert_eq!(repos["api"]["path"].as_str(), Some("api"));
    assert_eq!(repos["my-web"]["path"].as_str(), Some("My Web"));
    assert!(
        out.stdout.contains("naming api, my-web")
            && out
                .stdout
                .contains("left out my-web: another clone is named my-web"),
        "{}",
        out.stdout
    );
    e.dk(&["ws", "new", "w", "--project", "acme", "--repo", "my-web"])
        .ok();
    assert!(p.join("workspaces/w/my-web/README.md").exists());
}

#[test]
fn what_a_folder_becomes_depends_on_what_it_is() {
    let e = Env::serving_installed();
    // The root of a clone, whose name is made valid; dk init is the same.
    for (name, cmd) in [
        ("Tool One", &["project", "add", "."][..]),
        ("Tool Two", &["init"]),
    ] {
        let c = e.root().join(name);
        clone(&e, &name.replace(' ', ""), &c);
        e.dk_in(&c, cmd).ok();
        let t = toml_of(&c);
        let repo = name.to_lowercase().replace(' ', "-");
        assert_eq!(t["repos"][&repo]["path"].as_str(), Some("."));
        assert_eq!(t["repos"][&repo]["checkout"].as_str(), Some("."));
        assert_eq!(
            t["workspaces"].as_str(),
            Some(format!("../{name}-workspaces").as_str())
        );
        e.dk_in(&c, &["ws", "new", "w"]).ok();
    }
    // Anything else, and --no-repo.
    let plain = e.root().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    e.dk(&["project", "add", "plain"]).ok();
    assert!(toml_of(&plain).get("repos").is_none());
    let some = e.root().join("some");
    clone(&e, "in", &some.join("in"));
    e.dk(&["project", "add", "some", "--no-repo"]).ok();
    assert!(toml_of(&some).get("repos").is_none());
    // A docket.toml is kept, and says what is not cloned.
    let kept = e.root().join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    let text = format!("# mine\n[repos.api]\nurl = \"{}\"\n", url(&e, "api"));
    std::fs::write(kept.join("docket.toml"), &text).unwrap();
    let out = e.dk(&["project", "add", "kept"]);
    assert!(
        out.ok().stdout.contains("not cloned: api; dk repo clone"),
        "{}",
        out.stdout
    );
    assert_eq!(read(kept.join("docket.toml")), text);
    // A missing folder.
    let cfg = read(e.config_path());
    e.dk(&["project", "add", "gone"]).fails();
    assert!(!e.root().join("gone").exists());
    assert_eq!(read(e.config_path()), cfg);
}

#[test]
fn a_repository_name_is_made_valid_but_a_given_one_is_checked() {
    let e = Env::serving_installed();
    let p = e.project("proj", &[]);
    let u = url(&e, "MyApp");
    e.dk_in(&p, &["repo", "add", &u]).ok();
    assert!(p.join("repositories/myapp/README.md").exists());
    let out = e.dk_in(&p, &["repo", "add", &u, "--name", "MyApp"]);
    assert_eq!(out.code, 1);
    assert!(toml_of(&p)["repos"].get("MyApp").is_none());
}

/// A key of the first snapshot `dk watch` prints.
fn snapshot(e: &Env, key: &str) -> serde_json::Value {
    let mut c = e.spawn_dk(&e.root(), &["watch"]);
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(c.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    c.kill().unwrap();
    c.wait().unwrap();
    serde_json::from_str::<serde_json::Value>(&line).unwrap()["snapshot"][key].clone()
}

#[test]
fn the_snapshot_names_bots_that_are_not_in_the_inventory() {
    let e = Env::serving_installed();
    let bots = home(&e).join(".docket/bots");
    assert_eq!(snapshot(&e, "found_bots"), serde_json::json!([]));
    e.dk(&["bot", "new", "listed"]).ok();
    let make = |folder: &str, toml: &str| {
        std::fs::create_dir_all(bots.join(folder)).unwrap();
        std::fs::write(bots.join(folder).join("bot.toml"), toml).unwrap();
    };
    make("po", "name = \"po\"\n");
    make("ada", "name = \"ada\"\n");
    // Not offered: a broken bot.toml, a name that is not valid or already taken, and a folder without bot.toml.
    make("broken", "name = ");
    make("odd", "name = \"Not Valid\"\n");
    make("twin", "name = \"listed\"\n");
    std::fs::create_dir_all(bots.join("empty")).unwrap();
    let cfg = read(e.config_path());
    let found = |name: &str| serde_json::json!({"name": name, "path": bots.join(name)});
    assert_eq!(
        snapshot(&e, "found_bots"),
        serde_json::json!([found("ada"), found("po")])
    );
    // Looking adds nothing.
    assert_eq!(read(e.config_path()), cfg);
    e.dk(&["bot", "add", bots.join("po").to_str().unwrap()])
        .ok();
    assert_eq!(
        snapshot(&e, "found_bots"),
        serde_json::json!([found("ada")])
    );
    // A bot taken out of the inventory is found again, not loaded.
    e.dk(&["bot", "rm", "po"]).ok();
    assert_eq!(
        snapshot(&e, "found_bots"),
        serde_json::json!([found("ada"), found("po")])
    );
    e.write_config(&format!("bots_dir = \"rel\"\n{cfg}"));
    assert_eq!(snapshot(&e, "found_bots"), serde_json::json!([]));
}

#[test]
fn the_snapshot_says_where_new_ones_go() {
    let e = Env::serving_installed();
    let first = |e: &Env| snapshot(e, "new_in");
    let h = home(&e);
    assert_eq!(
        first(&e),
        serde_json::json!({"bots": h.join(".docket/bots"), "projects": h.join(".docket/projects")})
    );
    let cfg = read(e.config_path());
    e.write_config(&format!("bots_dir = \"rel\"\n{cfg}"));
    assert_eq!(first(&e)["bots"], serde_json::Value::Null);
}
