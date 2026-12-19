//! The spikes on the `ade` branch: PR polling (docs/spikes/prs.md).
//! Not NORMATIVE; these check the spikes do what their notes say.

mod common;
use common::Env;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

fn exe(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A serving environment whose `dk serve` finds a fake `gh` and `glab` first on PATH.
fn env_with_fakes() -> Env {
    let mut e = Env::new();
    let root = e.root();
    // The fakes print the file the test writes, and record their arguments and folder.
    exe(
        &root.join("bin/gh"),
        &format!(
            "#!/bin/sh\necho \"$@\" > '{r}/gh-args'\npwd > '{r}/gh-cwd'\n\
             if [ -f '{r}/gh-fail' ]; then echo 'gh: not logged in' >&2; exit 4; fi\ncat '{r}/gh-out.json'\n",
            r = root.display()
        ),
    );
    exe(
        &root.join("bin/glab"),
        &format!(
            "#!/bin/sh\necho \"$@\" > '{r}/glab-args'\ncat '{r}/glab-out.json'\n",
            r = root.display()
        ),
    );
    e.write_config("bots = []\nprojects = []\n[forge]\ninterval = 0\n");
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    e.start_serve_with(&[("PATH", &path)]);
    e
}

fn workspace(e: &Env, forge: &str) -> std::path::PathBuf {
    let p = e.project("proj", &["app"]);
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("forge = \"{forge}\"\n{toml}"),
    )
    .unwrap();
    e.dk_in(&p, &["ws", "new", "feat", "--repo", "app"]).ok();
    p.join("workspaces/feat")
}

fn gh_pr(state: &str) -> Value {
    json!([{"number": 7, "title": "Add feat", "state": state, "url": "https://github.com/o/app/pull/7",
        "isDraft": false, "updatedAt": "2026-12-19T10:00:00Z", "reviewDecision": "REVIEW_REQUIRED",
        "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}]}])
}

#[test]
fn pr_ls_polls_gh_for_the_worktree_branch_and_emits_changes() {
    let e = env_with_fakes();
    e.capture_events();
    let ws = workspace(&e, "gh");
    std::fs::write(e.root().join("gh-out.json"), gh_pr("OPEN").to_string()).unwrap();

    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let app = &v[0]["repos"]["app"];
    assert_eq!(app["forge"], "gh");
    assert_eq!(app["branch"], "feat");
    assert_eq!(app["prs"][0]["number"], 7);
    assert_eq!(app["prs"][0]["state"], "open");
    assert_eq!(app["prs"][0]["checks"], "pass");
    assert_eq!(app["prs"][0]["review"], "review_required");
    let args = std::fs::read_to_string(e.root().join("gh-args")).unwrap();
    assert!(args.contains("pr list --head feat --state all"), "{args}");
    let cwd = std::fs::read_to_string(e.root().join("gh-cwd")).unwrap();
    assert_eq!(Path::new(cwd.trim()), ws.join("app"));
    // The last poll is a file in the workspace, and is what dk pr ls shows without --refresh.
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(ws.join(".docket/prs.json")).unwrap())
            .unwrap();
    assert_eq!(saved["repos"]["app"]["prs"][0]["number"], 7);
    let text = e.dk_in(&ws, &["pr", "ls", "feat"]).ok().stdout.clone();
    assert!(text.contains("#7") && text.contains("open"), "{text}");

    // An unchanged poll emits nothing; a state change emits workspace.pr with the previous state.
    e.dk_in(&ws, &["pr", "ls", "feat", "--refresh"]).ok();
    std::fs::write(e.root().join("gh-out.json"), gh_pr("MERGED").to_string()).unwrap();
    e.dk_in(&ws, &["pr", "ls", "feat", "--refresh"]).ok();
    e.until("two workspace.pr events", || {
        e.events()
            .iter()
            .filter(|v| v["event"] == "workspace.pr")
            .count()
            >= 2
    });
    std::thread::sleep(Duration::from_millis(300));
    let prs: Vec<Value> = e
        .events()
        .into_iter()
        .filter(|v| v["event"] == "workspace.pr")
        .collect();
    assert_eq!(prs.len(), 2, "{prs:#?}");
    assert_eq!(prs[0]["data"]["state"], "open");
    assert_eq!(prs[0]["data"]["previous"], Value::Null);
    assert_eq!(prs[1]["data"]["state"], "merged");
    assert_eq!(prs[1]["data"]["previous"], "open");
    assert_eq!(prs[1]["data"]["repo"], "app");
    assert_eq!(prs[1]["space"]["name"], "feat");
}

#[test]
fn pr_ls_reports_a_failing_cli_per_repository() {
    let e = env_with_fakes();
    let ws = workspace(&e, "gh");
    std::fs::write(e.root().join("gh-fail"), "").unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let err = v[0]["repos"]["app"]["error"].as_str().unwrap();
    assert!(err.contains("not logged in"), "{err}");
}

#[test]
fn pr_ls_uses_glab_and_reports_an_unknown_remote() {
    let e = env_with_fakes();
    let ws = workspace(&e, "glab");
    std::fs::write(
        e.root().join("glab-out.json"),
        json!([{"iid": 3, "title": "MR", "state": "opened", "web_url": "https://gitlab.com/g/app/-/merge_requests/3", "draft": true}]).to_string(),
    )
    .unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let pr = &v[0]["repos"]["app"]["prs"][0];
    assert_eq!(pr["number"], 3);
    assert_eq!(pr["state"], "open");
    assert_eq!(pr["draft"], true);
    let args = std::fs::read_to_string(e.root().join("glab-args")).unwrap();
    assert!(
        args.contains("mr list --source-branch feat --all"),
        "{args}"
    );

    // Without a forge setting, a local remote cannot be told apart.
    let p = e.root().join("proj");
    let toml = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        toml.replace("forge = \"glab\"\n", ""),
    )
    .unwrap();
    let v = e
        .dk_in(&ws, &["pr", "ls", "feat", "--refresh", "--json"])
        .ok()
        .json();
    let app = &v[0]["repos"]["app"];
    assert_eq!(app["error"], Value::Null);
    assert!(
        app["note"]
            .as_str()
            .unwrap()
            .contains("cannot tell the forge"),
        "{app}"
    );
}
