//! docs/specs/projects.md: checkout paths, single-repository projects, and finding the project.

mod common;
use common::{git, Env};
use std::path::{Path, PathBuf};

fn record(dir: &Path) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(dir.join(".docket/workspace.toml")).unwrap()).unwrap()
}

/// A single-repository project as `dk init` makes it in a clone, with `docket.toml` committed and pushed.
fn single(e: &Env, name: &str) -> PathBuf {
    let bare = e.remote(name);
    let clone = e.root().join(name);
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            clone.to_str().unwrap(),
        ],
    );
    e.dk_in(&clone, &["init"]).ok();
    git(&clone, &["add", "docket.toml"]);
    git(&clone, &["commit", "-q", "-m", "docket"]);
    git(&clone, &["push", "-q", "origin", "main"]);
    clone
}

#[test]
fn a_single_repository_workspace_is_the_worktree() {
    let mut e = Env::serving();
    let p = single(&e, "app");
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    assert!(
        toml.contains("workspaces = \"../app-workspaces\""),
        "{toml}"
    );
    // The project folder's docket.toml, uncommitted, names a launcher the committed copy does not.
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "harness = \"mine\"\n{toml}\n[launchers]\nmine = {{ acp = [\"{}\"] }}\n",
            e.launcher().display()
        ),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    let w = e.root().join("app-workspaces/w");
    assert_eq!(git(&w, &["rev-parse", "--abbrev-ref", "HEAD"]), "w");
    assert!(w.join("README.md").exists());
    assert!(w.join(".docket/workspace.toml").exists());
    assert_eq!(
        git(&w, &["status", "--porcelain"]),
        "",
        ".docket/ is excluded"
    );
    let r = record(&w);
    assert_eq!(r["repos"]["app"]["checkout"].as_str(), Some("."));
    // Inside the workspace, whose worktree holds a committed docket.toml, commands act on the project.
    let show = e.dk_in(&w, &["ws", "show", "w"]);
    show.ok();
    assert!(
        show.stdout.starts_with(&w.display().to_string()),
        "{}",
        show.stdout
    );
    e.dk_in(&w, &["ws", "new", "v"]).ok();
    assert!(e.root().join("app-workspaces/v/README.md").exists());
    // A session in it starts there, with the launcher from the project folder.
    let id = Env::id(&e.dk_in(&w, &["session", "new", "w"]));
    assert_eq!(
        std::fs::read_to_string(e.root().join(format!("launcher-cwd-{id}")))
            .unwrap()
            .trim(),
        w.display().to_string()
    );
    assert_eq!(e.record(&w, &id)["harness"].as_str(), Some("mine"));
    // PR polling uses the folder and the recorded branch.
    std::fs::write(
        e.root().join("bin/gh"),
        format!(
            "#!/bin/sh\necho \"$@\" > '{r}/gh-args'\npwd > '{r}/gh-cwd'\necho '[]'\n",
            r = e.root().display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        e.root().join("bin/gh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    e.append_config("\n[forge]\ninterval = 0\n");
    e.kill_serve();
    let path = e.path_with(&e.root().join("bin"));
    e.start_serve_with(&[("PATH", &path)]);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(p.join("docket.toml"), format!("forge = \"gh\"\n{t}")).unwrap();
    e.dk_in(&p, &["pr", "ls", "w", "--refresh", "--json"]).ok();
    let args = std::fs::read_to_string(e.root().join("gh-args")).unwrap();
    assert!(args.contains("--head w "), "{args}");
    assert_eq!(
        std::fs::read_to_string(e.root().join("gh-cwd"))
            .unwrap()
            .trim(),
        w.display().to_string()
    );
    // Deleting removes the folder, the branch and the worktree entry.
    e.dk(&["session", "stop", &id]).ok();
    e.dk_in(&p, &["ws", "rm", "w", "--force"]).ok();
    assert!(!w.exists());
    assert!(git(&p, &["branch", "--list", "w"]).is_empty());
    assert!(!git(&p, &["worktree", "list"]).contains("app-workspaces/w"));
}

#[test]
fn a_dot_checkout_of_a_clone_dk_init_did_not_set_up_excludes_docket() {
    let e = Env::serving();
    let bare = e.remote("lib");
    let clone = e.root().join("lib");
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            clone.to_str().unwrap(),
        ],
    );
    let p = e.root().join("proj");
    std::fs::create_dir_all(&p).unwrap();
    e.dk_in(&p, &["init", "--no-repo"]).ok();
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!(
            "{t}\n[repos.lib]\npath = \"{}\"\ncheckout = \".\"\n",
            clone.display()
        ),
    )
    .unwrap();
    let exclude = clone.join(".git/info/exclude");
    assert!(!std::fs::read_to_string(&exclude)
        .unwrap_or_default()
        .contains("/.docket/"));
    e.dk_in(&p, &["ws", "new", "w"]).ok();
    assert!(std::fs::read_to_string(&exclude)
        .unwrap()
        .lines()
        .any(|l| l == "/.docket/"));
    assert_eq!(git(&p.join("workspaces/w"), &["status", "--porcelain"]), "");
}

#[test]
fn nested_checkout_paths_and_a_first_workspace_folder_that_does_not_exist() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    let t = t
        .replacen("[repos.api]\n", "[repos.api]\ncheckout = \"src/api\"\n", 1)
        .replacen(
            "[repos.web]\n",
            "[repos.web]\ncheckout = \"./src//web/app/\"\n",
            1,
        );
    std::fs::write(
        p.join("docket.toml"),
        format!("workspaces = \"../far/away\"\n{t}"),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "n", "--repo", "api", "--repo", "web"])
        .ok();
    let w = e.root().join("far/away/n");
    assert!(w.join("src/api/README.md").exists());
    assert!(w.join("src/web/app/README.md").exists());
    let r = record(&w);
    assert_eq!(r["repos"]["web"]["checkout"].as_str(), Some("src/web/app"));
    e.dk_in(&p, &["ws", "rm", "n"]).ok();
    assert!(!w.exists());
}

#[test]
fn inside_a_checkout_with_a_committed_docket_toml_commands_act_on_the_workspaces_project() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    // api's repository commits a docket.toml of its own.
    let src = e.root().join("src-api");
    std::fs::write(
        src.join("docket.toml"),
        "[repos.api]\npath = \".\"\ncheckout = \".\"\n",
    )
    .unwrap();
    git(&src, &["add", "."]);
    git(&src, &["commit", "-q", "-m", "docket"]);
    git(
        &src,
        &[
            "push",
            "-q",
            &format!("{}/remotes/api.git", e.root().display()),
            "main",
        ],
    );
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let c = p.join("workspaces/w/api");
    assert!(c.join("docket.toml").exists());
    let show = e.dk_in(&c, &["ws", "show", "w"]);
    show.ok();
    assert!(
        show.stdout
            .starts_with(&p.join("workspaces/w").display().to_string()),
        "{}",
        show.stdout
    );
    // dk repo add there writes the project's docket.toml, not the checkout's.
    let extra = e.remote("extra");
    e.dk_in(&c, &["repo", "add", &format!("file://{extra}")])
        .ok();
    assert!(std::fs::read_to_string(p.join("docket.toml"))
        .unwrap()
        .contains("[repos.extra]"));
    assert!(!std::fs::read_to_string(c.join("docket.toml"))
        .unwrap()
        .contains("extra"));
    assert!(p.join("repositories/extra/README.md").exists());
    // --project wins.
    let other = e.project("other", &["o"]);
    let out = e.dk_in(
        &c,
        &["ws", "show", "w", "--project", other.to_str().unwrap()],
    );
    assert!(
        out.stderr
            .contains(&format!("no workspace w in {}", other.display())),
        "{}",
        out.stderr
    );
    // A workspace.toml on the way that cannot be read fails, naming it.
    std::fs::write(p.join("workspaces/w/.docket/workspace.toml"), "not = [toml").unwrap();
    let out = e.dk_in(&c, &["ws", "show", "w"]);
    out.fails();
    assert!(
        out.stderr.contains(
            &p.join("workspaces/w/.docket/workspace.toml")
                .display()
                .to_string()
        ),
        "{}",
        out.stderr
    );
}

#[test]
fn dk_ws_add_refuses_a_checkout_path_beside_the_others() {
    let e = Env::serving();
    let p = e.project("proj", &["api", "web"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    // docket.toml changes after: web's checkout path is now where api's is in w.
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    let t = t
        .replacen("[repos.api]\n", "[repos.api]\ncheckout = \"x\"\n", 1)
        .replacen("[repos.web]\n", "[repos.web]\ncheckout = \"api/web\"\n", 1);
    std::fs::write(p.join("docket.toml"), t).unwrap();
    let out = e.dk_in(&p, &["ws", "add", "w", "web"]);
    out.fails();
    assert_eq!(
        out.stderr.trim(),
        "dk: checkout path api/web of web is not allowed beside api"
    );
    assert!(record(&p.join("workspaces/w"))["repos"]
        .get("web")
        .is_none());
}

/// "Code that reads checkouts": an export, the watch snapshot, project_show and dk ws ls, in a workspace whose
/// checkout is "." on an existing branch.
#[test]
fn readers_of_checkouts_use_the_record() {
    use std::io::BufRead;
    let e = Env::serving();
    let p = single(&e, "app");
    let src = e.root().join("src-app");
    git(&src, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(src.join("t.txt"), "t").unwrap();
    git(&src, &["add", "."]);
    git(&src, &["commit", "-q", "-m", "t"]);
    git(
        &src,
        &[
            "push",
            "-q",
            &format!("{}/remotes/app.git", e.root().display()),
            "topic",
        ],
    );
    e.dk_in(&p, &["ws", "new", "t", "--branch", "topic"]).ok();
    let w = e.root().join("app-workspaces/t");
    let head = git(&w, &["rev-parse", "HEAD"]);
    let r = record(&w);
    let id = Env::id(&e.dk_in(&p, &["session", "new", "t"]));
    let ex = e.dk(&["session", "export", &id]);
    ex.ok();
    let v = ex.json();
    assert_eq!(v["repos"]["app"]["head"].as_str(), Some(head.as_str()));
    assert_eq!(v["repos"]["app"]["base"], "main");
    assert_eq!(
        v["repos"]["app"]["base_commit"].as_str(),
        r["repos"]["app"]["base_commit"].as_str()
    );
    // The snapshot.
    let mut child = e.spawn_dk(&e.root(), &["watch"]);
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let _ = child.kill();
    let _ = child.wait();
    let snap: serde_json::Value = serde_json::from_str(&line).unwrap();
    let ws = &snap["snapshot"]["projects"][0]["workspaces"][0];
    assert_eq!(ws["slug"], "t");
    assert_eq!(
        ws["repos"],
        serde_json::json!({"app": {"checkout": ".", "branch": "topic"}})
    );
    // project_show.
    let show = e.dk_in(&p, &["project", "show"]);
    show.ok();
    let v = show.json();
    assert_eq!(v["repos"][0]["checkout"], ".");
    assert_eq!(v["repos"][0]["cloned"], true);
    // dk ws ls.
    let ls = e.dk_in(&p, &["ws", "ls"]);
    assert!(
        ls.stdout.contains("  t ") && ls.stdout.contains("active"),
        "{}",
        ls.stdout
    );
}

#[test]
fn a_workspace_of_a_referenced_clone_and_a_cloned_one() {
    let e = Env::serving();
    let p = e.project("proj", &["api"]);
    let bare = e.remote("lib");
    let lib = e.root().join("elsewhere/lib");
    git(
        &e.root(),
        &[
            "clone",
            "-q",
            &format!("file://{bare}"),
            lib.to_str().unwrap(),
        ],
    );
    e.dk_in(&p, &["repo", "add", lib.to_str().unwrap()]).ok();
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api", "--repo", "lib"])
        .ok();
    let w = p.join("workspaces/w");
    let r = record(&w);
    assert_eq!(
        r["repos"]["lib"]["clone"].as_str(),
        Some(lib.to_str().unwrap())
    );
    assert_eq!(
        r["repos"]["api"]["clone"].as_str(),
        Some(p.join("repositories/api").to_str().unwrap())
    );
    assert_eq!(
        git(&w.join("lib"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "w"
    );
    e.dk_in(&p, &["ws", "rm", "w"]).ok();
    assert!(git(&lib, &["branch", "--list", "w"]).is_empty());
}
