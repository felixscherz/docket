//! docs/specs/projects.md: docket.toml, repositories, workspace folders.

mod common;
use common::{git, Env};
use std::path::{Path, PathBuf};

fn toml_of(p: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(p.join("docket.toml")).unwrap()).unwrap()
}

/// A project folder in the inventory with no repositories.
fn empty_project(e: &Env, name: &str) -> PathBuf {
    let p = e.root().join(name);
    std::fs::create_dir_all(&p).unwrap();
    e.dk_in(&p, &["init"]).ok();
    p
}

/// A normal clone of a fresh remote, outside the project.
fn clone_of(e: &Env, name: &str, at: &Path) -> PathBuf {
    let url = e.remote(name);
    git(&e.root(), &["clone", "-q", &url, at.to_str().unwrap()]);
    at.to_path_buf()
}

#[test]
fn repo_add_clones_urls_and_names_paths_keeping_comments() {
    let e = Env::serving();
    let p = empty_project(&e, "proj");
    std::fs::write(
        p.join("docket.toml"),
        "# my project\nharness = \"fake\" # trailing\n",
    )
    .unwrap();
    let a = format!("file://{}", e.remote("api"));
    let b = format!("file://{}", e.remote("web"));
    e.dk_in(&p, &["repo", "add", &a, &b]).ok();
    let text = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    assert!(
        text.contains("# my project") && text.contains("# trailing"),
        "{text}"
    );
    let t = toml_of(&p);
    assert_eq!(t["repos"]["api"]["url"].as_str(), Some(a.as_str()));
    assert_eq!(t["repos"]["web"]["url"].as_str(), Some(b.as_str()));
    for r in ["api", "web"] {
        let c = p.join("repositories").join(r);
        assert!(c.join(".git").is_dir(), "a normal clone of {r}");
        assert!(c.join("README.md").exists());
    }
    // A path: relative to another folder, written relative to the project; ~ kept; --name.
    let other = e.root().join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    clone_of(&e, "lib", &other.join("lib"));
    e.dk_in(
        &other,
        &["repo", "add", "lib", "--project", p.to_str().unwrap()],
    )
    .ok();
    assert_eq!(
        toml_of(&p)["repos"]["lib"]["path"].as_str(),
        Some("../elsewhere/lib")
    );
    let home = e.root().join("home");
    clone_of(&e, "tool", &home.join("code/tool"));
    e.dk_in(&p, &["repo", "add", "~/code/tool", "--name", "t"])
        .ok();
    assert_eq!(
        toml_of(&p)["repos"]["t"]["path"].as_str(),
        Some("~/code/tool")
    );
    // An absolute path is written as given.
    let abs = clone_of(&e, "abs", &e.root().join("abs"));
    e.dk_in(&p, &["repo", "add", abs.to_str().unwrap()]).ok();
    assert_eq!(
        toml_of(&p)["repos"]["abs"]["path"].as_str(),
        Some(abs.to_str().unwrap())
    );
    // A workspace can use a referenced clone.
    e.dk_in(&p, &["ws", "new", "w", "--repo", "lib", "--repo", "t"])
        .ok();
    assert!(p.join("workspaces/w/lib/README.md").exists());
    assert!(p.join("workspaces/w/t/README.md").exists());
}

#[test]
fn repo_add_refuses_making_nothing() {
    let e = Env::serving();
    let p = empty_project(&e, "proj");
    let url = format!("file://{}", e.remote("api"));
    e.dk_in(&p, &["repo", "add", &url]).ok();
    let before = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    // A duplicate name.
    let out = e.dk_in(&p, &["repo", "add", &url]);
    out.fails();
    assert!(
        out.stdout.contains("already has a repository api"),
        "{}",
        out.stdout
    );
    // An existing folder at repositories/<name>.
    std::fs::create_dir_all(p.join("repositories/web")).unwrap();
    let w = format!("file://{}", e.remote("web"));
    let out = e.dk_in(&p, &["repo", "add", &w]);
    out.fails();
    assert!(out.stdout.contains("exists"), "{}", out.stdout);
    std::fs::remove_dir(p.join("repositories/web")).unwrap();
    // A bare repository given as a path.
    let bare = e.root().join("remotes/web.git");
    let out = e.dk_in(&p, &["repo", "add", bare.to_str().unwrap()]);
    out.fails();
    assert!(
        out.stdout.contains("is a bare repository") && out.stdout.contains("file://"),
        "{}",
        out.stdout
    );
    // A folder that is not the root of a working tree.
    let sub = p.join("repositories/api/sub");
    std::fs::create_dir_all(&sub).unwrap();
    let out = e.dk_in(&p, &["repo", "add", sub.to_str().unwrap()]);
    out.fails();
    assert!(
        out.stdout.contains("not the root of a git working tree"),
        "{}",
        out.stdout
    );
    // A failed clone leaves nothing; the other argument still succeeds, and the exit code is 1.
    let out = e.dk_in(&p, &["repo", "add", "file:///nowhere/gone.git", &w]);
    assert_eq!(out.code, 1, "{}", out.stdout);
    assert!(!p.join("repositories/gone").exists());
    let t = toml_of(&p);
    assert!(t["repos"].get("gone").is_none());
    assert!(t["repos"].get("web").is_some());
    assert_ne!(
        std::fs::read_to_string(p.join("docket.toml")).unwrap(),
        before
    );
    // --name only with one argument.
    e.dk_in(&p, &["repo", "add", &url, &w, "--name", "x"])
        .fails();
}

#[test]
fn repo_add_refuses_a_second_repository_beside_checkout_dot() {
    let e = Env::serving();
    let c = e.root().join("solo");
    clone_of(&e, "solo", &c);
    e.dk_in(&c, &["init"]).ok();
    let before = std::fs::read_to_string(c.join("docket.toml")).unwrap();
    let url = format!("file://{}", e.remote("api"));
    let out = e.dk_in(&c, &["repo", "add", &url]);
    out.fails();
    assert!(out.stdout.contains("unreadable"), "{}", out.stdout);
    assert!(!c.join("repositories/api").exists());
    assert_eq!(
        std::fs::read_to_string(c.join("docket.toml")).unwrap(),
        before
    );
}

#[test]
fn repo_clone_clones_what_is_missing() {
    let e = Env::serving();
    let p = empty_project(&e, "proj");
    let a = format!("file://{}", e.remote("api"));
    let b = format!("file://{}", e.remote("web"));
    std::fs::create_dir_all(p.join("repositories/web")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "[repos.api]\nurl = \"{a}\"\n[repos.web]\nurl = \"{b}\"\n\
             [repos.broken]\nurl = \"file:///nowhere/x.git\"\npath = \"deep/broken\"\n\
             [repos.nourl]\n"
        ),
    )
    .unwrap();
    // An empty folder at a path is a repository that is not cloned.
    let ls = e.dk(&["project", "ls"]);
    assert!(
        ls.stdout.contains("api (not cloned)") && ls.stdout.contains("web (not cloned)"),
        "{}",
        ls.stdout
    );
    let out = e.dk_in(&p, &["repo", "clone", "api", "web"]);
    out.ok();
    assert!(
        p.join("repositories/api/README.md").exists(),
        "into a missing folder"
    );
    assert!(
        p.join("repositories/web/README.md").exists(),
        "into an empty folder"
    );
    // One failed among several: the others go on, exit 1; a failed clone removes the folder it made.
    let out = e.dk_in(&p, &["repo", "clone"]);
    assert_eq!(out.code, 1, "{}", out.stdout);
    assert!(
        out.stdout.contains("nourl has no url and is not cloned"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("broken"), "{}", out.stdout);
    assert!(!p.join("deep/broken").exists());
    assert!(
        !p.join("deep").exists(),
        "access is checked before anything is made"
    );
    // A failed clone into an existing empty folder leaves it empty.
    std::fs::create_dir_all(p.join("deep/broken")).unwrap();
    let out = e.dk_in(&p, &["repo", "clone", "broken"]);
    assert_eq!(out.code, 1);
    assert!(p.join("deep/broken").is_dir());
    assert_eq!(std::fs::read_dir(p.join("deep/broken")).unwrap().count(), 0);
    // An unknown repository.
    let out = e.dk_in(&p, &["repo", "clone", "nope"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.contains("no repository nope"), "{}", out.stdout);
}

/// `docket.toml` text that makes a project unreadable, and the words its reason must hold.
const UNREADABLE: &[(&str, &str)] = &[
    ("harness = [\n", "invalid"),
    (
        "repositories = \"repos\"\n",
        "repositories is no longer supported; name each repository under [repos]",
    ),
    ("colour = \"red\"\n", "unknown setting colour"),
    ("[repos.a]\nshade = 1\n", "unknown setting repos.a.shade"),
    (
        "[[on]]\nevent = \"x\"\nrun = \"y\"\nwhen = 1\n",
        "unknown setting when in [[on]]",
    ),
    (
        "[[before_delete]]\nrun = \"y\"\nwhen = 1\n",
        "unknown setting when in [[before_delete]]",
    ),
    (
        "[repos.a]\ncheckout = \"/abs\"\n",
        "repos.a.checkout \"/abs\" is not relative",
    ),
    ("[repos.a]\ncheckout = \"x/../y\"\n", "has a .. component"),
    ("[repos.a]\ncheckout = \".git/x\"\n", "is inside .git"),
    ("[repos.a]\ncheckout = \".docket\"\n", "is inside .docket"),
    (
        "[repos.a]\ncheckout = \"src\"\n[repos.b]\ncheckout = \"src/b\"\n",
        "one is inside the other",
    ),
    (
        "[repos.a]\ncheckout = \"./src//\"\n[repos.b]\ncheckout = \"src\"\n",
        "are both \"src\"",
    ),
    (
        "[repos.a]\ncheckout = \".\"\n[repos.b]\n",
        "exactly one repository",
    ),
    (
        "[repos.a]\npath = \"plain\"\n",
        "is not the root of a git working tree",
    ),
    ("[repos.Bad]\n", "repos.Bad"),
];

#[test]
fn an_unreadable_project_for_each_rule() {
    let e = Env::serving();
    let p = empty_project(&e, "proj");
    std::fs::create_dir_all(p.join("plain")).unwrap();
    std::fs::write(p.join("plain/file"), "x").unwrap();
    for (text, want) in UNREADABLE {
        std::fs::write(p.join("docket.toml"), text).unwrap();
        let out = e.dk_in(&p, &["ws", "new", "x"]);
        out.fails();
        assert!(out.stderr.contains(want), "{text:?}: {}", out.stderr);
        let ls = e.dk(&["project", "ls"]);
        ls.ok();
        let line = ls.stdout.lines().find(|l| l.starts_with("proj ")).unwrap();
        assert!(
            line.contains("unreadable: ") && line.contains(want),
            "{text:?}: {line}"
        );
    }
    // The top-level forge of the PR spike is a setting, and an empty folder at path is fine.
    std::fs::create_dir_all(p.join("empty")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        "forge = \"gh\"\n[repos.a]\npath = \"empty\"\nforge = \"none\"\ninclude = [\"x\"]\n",
    )
    .unwrap();
    let ls = e.dk(&["project", "ls"]);
    let line = ls.stdout.lines().find(|l| l.starts_with("proj ")).unwrap();
    assert!(line.contains("repos a (not cloned)"), "{line}");
    let out = e.dk_in(&p, &["ws", "new", "x"]);
    out.fails();
    assert!(
        out.stderr.contains("a is not cloned; run dk repo clone a"),
        "{}",
        out.stderr
    );
}

#[test]
fn workspace_folders_are_remembered_and_shared_folders_hold_only_their_own() {
    let e = Env::serving();
    let a = e.project("pa", &["api"]);
    let b = e.project("pb", &["web"]);
    // Both projects put workspaces in one folder outside them.
    for p in [&a, &b] {
        let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
        std::fs::write(
            p.join("docket.toml"),
            format!("workspaces = \"../shared/ws\"\n{t}"),
        )
        .unwrap();
    }
    e.dk_in(&a, &["ws", "new", "one"]).ok();
    e.dk_in(&b, &["ws", "new", "two"]).ok();
    let shared = e.root().join("shared/ws");
    assert!(
        shared.join("one/api/README.md").exists(),
        "the folder and its parents made"
    );
    assert!(shared.join("two/web/README.md").exists());
    let la = e.dk_in(&a, &["ws", "ls"]);
    assert!(
        la.stdout.contains("one") && !la.stdout.contains("two"),
        "{}",
        la.stdout
    );
    let lb = e.dk_in(&b, &["ws", "ls"]);
    assert!(
        lb.stdout.contains("two") && !lb.stdout.contains("one"),
        "{}",
        lb.stdout
    );
    // Port offsets are per project.
    let t: toml::Value = toml::from_str(
        &std::fs::read_to_string(shared.join("two/.docket/workspace.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(t["port_offset"].as_integer(), Some(100));
    // `workspaces` changed: the earlier workspace is still listed and keeps its offset.
    let t = std::fs::read_to_string(a.join("docket.toml")).unwrap();
    std::fs::write(
        a.join("docket.toml"),
        t.replace("../shared/ws", "elsewhere"),
    )
    .unwrap();
    e.dk_in(&a, &["ws", "new", "three"]).ok();
    let la = e.dk_in(&a, &["ws", "ls"]);
    assert!(
        la.stdout.contains("one") && la.stdout.contains("three"),
        "{}",
        la.stdout
    );
    let t: toml::Value = toml::from_str(
        &std::fs::read_to_string(a.join("elsewhere/three/.docket/workspace.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(t["port_offset"].as_integer(), Some(200));
    let folders = std::fs::read_to_string(a.join(".docket/workspace-folders")).unwrap();
    assert_eq!(
        folders,
        format!("{}\n{}\n", shared.display(), a.join("elsewhere").display())
    );
    // A slug used in the earlier folder is refused, naming that folder.
    let out = e.dk_in(&a, &["ws", "new", "one"]);
    out.fails();
    assert!(
        out.stderr
            .contains(&format!("workspace one exists in {}", shared.display())),
        "{}",
        out.stderr
    );
    // Sessions and removal find the workspace in its folder.
    e.dk_in(&a, &["session", "new", "one"]).ok();
    e.dk_in(&a, &["ws", "rm", "one"]).ok();
    assert!(!shared.join("one").exists());
    assert!(shared.join("two").exists());
}

#[test]
fn init_with_an_existing_docket_toml_still_adds_the_ignore_lines() {
    let e = Env::serving();
    // A clone that already has docket.toml, without /.docket/ in info/exclude.
    let bare = e.remote("app");
    let clone = e.root().join("app");
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            clone.to_str().unwrap(),
        ],
    );
    let mine = "# mine\nharness = \"fake\"\n[repos.app]\npath = \".\"\ncheckout = \".\"\n";
    std::fs::write(clone.join("docket.toml"), mine).unwrap();
    e.dk_in(&clone, &["init"]).ok();
    assert_eq!(
        std::fs::read_to_string(clone.join("docket.toml")).unwrap(),
        mine
    );
    let exclude = std::fs::read_to_string(clone.join(".git/info/exclude")).unwrap();
    assert!(exclude.lines().any(|l| l == "/.docket/"), "{exclude}");
    // A git repository that is not named as a clone (--no-repo): .gitignore gets its lines.
    let folder = e.root().join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    git(&folder, &["init", "-q"]);
    std::fs::write(folder.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(folder.join("docket.toml"), "# kept\n").unwrap();
    e.dk_in(&folder, &["init", "--no-repo"]).ok();
    assert_eq!(
        std::fs::read_to_string(folder.join("docket.toml")).unwrap(),
        "# kept\n"
    );
    let gi = std::fs::read_to_string(folder.join(".gitignore")).unwrap();
    for l in ["target/", "/workspaces/", "/repositories/", "/.docket/"] {
        assert!(gi.lines().any(|x| x == l), "{l} missing:\n{gi}");
    }
}
