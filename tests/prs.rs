//! The pull requests of a workspace (docs/specs/prs.md), with a fake `gh` and `glab`.

mod common;
use common::{git, Env};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn exe(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A forge in files, and a workspace `feat` of `proj` with the repository `app`, whose origin is `github.com/o/app`.
/// Timeouts are short: two looks 1.5 s apart settle an outcome.
struct Forge {
    e: Env,
    project: PathBuf,
    ws: PathBuf,
}

/// The fakes answer from `forge/`: `list-<branch>.json`, `view-<number>.json` and `runs-<commit>.json`. They log each
/// question to `forge/asked`, and fail while `forge/down` is there.
const GH: &str = r#"#!/bin/sh
cd "$FORGE" || exit 9
echo "gh $*" >> asked
if [ -f down ]; then echo 'gh: not logged in' >&2; exit 4; fi
case "$1 $2" in
  "pr list") cat "list-$4.json" 2>/dev/null || echo '[]';;
  "pr view") n=${3##*/}; cat "view-$n.json" || exit 1;;
  "run list") while [ "$1" != --commit ]; do shift; done; cat "runs-$2.json" 2>/dev/null || echo '[]';;
esac
if [ -f slow ]; then sleep 1; fi
"#;
const GLAB: &str = r#"#!/bin/sh
cd "$FORGE" || exit 9
echo "glab $*" >> asked
case "$1 $2" in
  "mr list") cat "list-$4.json" 2>/dev/null || echo '[]';;
  "mr view") cat "view-$3.json" || exit 1;;
esac
"#;

impl Forge {
    fn new(interval: u64) -> Forge {
        let mut f = Forge::without_workspace(interval);
        f.e.dk_in(&f.project, &["ws", "new", "feat", "--repo", "app"])
            .ok();
        f.ws = f.project.join("workspaces/feat");
        f
    }

    fn without_workspace(interval: u64) -> Forge {
        let mut e = Env::serving_with_short_timeouts();
        std::fs::create_dir_all(e.root().join("forge")).unwrap();
        exe(&e.root().join("bin/gh"), GH);
        exe(&e.root().join("bin/glab"), GLAB);
        e.capture_events();
        e.append_config(&format!("\n[forge]\ninterval = {interval}\n"));
        serve(&mut e);
        let project = e.project("proj", &["app"]);
        let clone = project.join("repositories/app");
        // Git goes to the local remote for what docket and gh take for GitHub.
        let remotes = format!("url.file://{}/remotes/.insteadOf", e.root().display());
        git(&clone, &["config", &remotes, "https://github.com/o/"]);
        let origin = "https://github.com/o/app.git";
        git(&clone, &["config", "remote.origin.url", origin]);
        let toml = std::fs::read_to_string(project.join("docket.toml")).unwrap();
        std::fs::write(
            project.join("docket.toml"),
            format!("forge = \"gh\"\n{toml}"),
        )
        .unwrap();
        Forge {
            ws: PathBuf::new(),
            e,
            project,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.e.root().join("forge").join(name)
    }

    fn write(&self, name: &str, v: &Value) {
        let tmp = self.file(&format!("{name}.new"));
        std::fs::write(&tmp, v.to_string()).unwrap();
        std::fs::rename(tmp, self.file(name)).unwrap();
    }

    /// What the forge has for a branch from now on.
    fn has(&self, branch: &str, prs: &[&Value]) {
        for pr in prs {
            self.write(&format!("view-{}.json", pr["number"]), pr);
        }
        self.write(&format!("list-{branch}.json"), &json!(prs));
    }

    fn down(&self, down: bool) {
        if down {
            std::fs::write(self.file("down"), "").unwrap();
        } else {
            std::fs::remove_file(self.file("down")).unwrap();
        }
    }

    fn asked(&self) -> usize {
        std::fs::read_to_string(self.file("asked"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// Look now; the workspace as `dk pr ls --json` has it.
    fn look(&self) -> Value {
        let args = ["pr", "ls", "feat", "--refresh", "--json"];
        self.e.dk_in(&self.project, &args).ok().json()[0].clone()
    }

    fn record(&self) -> Value {
        let text = std::fs::read_to_string(self.ws.join(".docket/prs.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// The names of the PR events so far.
    fn told(&self) -> Vec<String> {
        let events = self.e.events();
        let names = events.iter().map(|v| v["event"].as_str().unwrap());
        names
            .filter(|n| n.starts_with("pr."))
            .map(str::to_string)
            .collect()
    }

    /// Wait until these events were emitted, in any order, and no others.
    fn tells(&self, want: &[&str]) {
        let mut want: Vec<_> = want.iter().map(|s| s.to_string()).collect();
        want.sort();
        let sorted = || {
            let mut told = self.told();
            told.sort();
            told
        };
        self.e
            .until(&format!("{want:?}"), || sorted().len() >= want.len());
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(sorted(), want);
    }

    fn wait(&self, args: &[&str]) -> (i32, String) {
        let out = self.e.dk_in(&self.ws, &[&["pr", "wait"], args].concat());
        (out.code, out.stdout.clone() + &out.stderr)
    }
}

fn serve(e: &mut Env) {
    e.kill_serve();
    let path = e.path_with(&e.root().join("bin"));
    let forge = e.root().join("forge").display().to_string();
    e.start_serve_with(&[("PATH", &path), ("FORGE", &forge)]);
}

fn pr(number: u64, branch: &str, state: &str) -> Value {
    json!({"number": number, "title": format!("PR {number}"), "state": state,
        "url": format!("https://github.com/o/app/pull/{number}"), "isDraft": false,
        "createdAt": "2999-01-01T00:00:00Z", "headRefName": branch, "headRefOid": format!("head{number}"),
        "headRepository": {"name": "app"}, "headRepositoryOwner": {"login": "O"}, "isCrossRepository": false,
        "reviewDecision": "", "statusCheckRollup": []})
}

fn with(mut pr: Value, set: &[(&str, Value)]) -> Value {
    for (k, v) in set {
        pr[k] = v.clone();
    }
    pr
}

fn check(conclusion: &str) -> Value {
    match conclusion {
        "" => json!([{"name": "test", "status": "IN_PROGRESS", "conclusion": ""}]),
        c => json!([{"name": "test", "status": "COMPLETED", "conclusion": c}]),
    }
}

fn checked(pr: Value, conclusion: &str) -> Value {
    with(pr, &[("statusCheckRollup", check(conclusion))])
}

#[test]
fn a_pr_is_found_by_its_branch_and_each_change_is_one_event() {
    let f = Forge::new(0);
    let open = with(
        pr(7, "feat", "OPEN"),
        &[("reviewDecision", json!("REVIEW_REQUIRED"))],
    );
    f.has("feat", &[&open]);
    let ws = f.look();
    let p = &ws["prs"][0];
    assert_eq!(p["url"], "https://github.com/o/app/pull/7");
    assert_eq!(p["repo"], "app");
    assert_eq!((&p["number"], &p["title"]), (&json!(7), &json!("PR 7")));
    assert_eq!(
        (&p["branch"], &p["head"]),
        (&json!("feat"), &json!("head7"))
    );
    assert_eq!((&p["state"], &p["draft"]), (&json!("open"), &json!(false)));
    assert_eq!(p["checks"], Value::Null);
    assert_eq!(p["review"], "review_required");
    assert_eq!(p["source"], "found");
    assert_eq!(ws["repos"]["app"]["forge"], "gh");
    assert_eq!(f.record()["prs"], ws["prs"]);
    f.tells(&["pr.opened"]);
    f.look();
    f.tells(&["pr.opened"]);

    f.has(
        "feat",
        &[&with(
            open.clone(),
            &[("reviewDecision", json!("CHANGES_REQUESTED"))],
        )],
    );
    f.look();
    f.tells(&["pr.opened", "pr.changes_requested"]);
    f.has("feat", &[&pr(7, "feat", "MERGED")]);
    f.look();
    f.tells(&["pr.opened", "pr.changes_requested", "pr.merged"]);
    let events = f.e.events();
    let merged = events.iter().find(|v| v["event"] == "pr.merged").unwrap();
    assert_eq!(merged["space"]["name"], "feat");
    assert_eq!(merged["space"]["created_by"], common::me());
    assert_eq!(merged["session"], Value::Null);
    assert_eq!(merged["for"], common::owner());
    assert_eq!(merged["data"]["previous"], "open");
    assert_eq!(merged["data"]["state"], "merged");
    assert_eq!(merged["data"]["repo"], "app");
    assert_eq!(merged["data"]["head"], "head7");

    // A merged one is not asked about again, and stays.
    let before = f.asked();
    std::fs::remove_file(f.file("list-feat.json")).unwrap();
    assert_eq!(f.look()["prs"][0]["state"], "merged");
    assert_eq!(f.asked(), before + 1, "only the branch is asked about");
    let text = f.e.dk_in(&f.project, &["pr", "ls"]).ok().stdout.clone();
    assert!(text.contains("#7") && text.contains("merged"), "{text}");
}

#[test]
fn an_error_keeps_what_is_known_and_tells_nothing() {
    let f = Forge::new(0);
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    f.look();
    let seen = f.record()["prs"][0]["seen"].clone();
    f.down(true);
    std::thread::sleep(Duration::from_millis(5));
    let ws = f.look();
    let error = ws["repos"]["app"]["error"].as_str().unwrap();
    assert!(error.contains("not logged in"), "{error}");
    assert_eq!(ws["prs"][0]["state"], "open");
    assert_eq!(ws["prs"][0]["seen"], seen);
    let text = f.e.dk_in(&f.project, &["pr", "ls"]).ok().stdout.clone();
    assert!(text.contains("not logged in"), "{text}");
    f.has("feat", &[&pr(7, "feat", "MERGED")]);
    f.look();
    f.tells(&["pr.opened"]);
    f.down(false);
    let ws = f.look();
    assert_eq!(ws["repos"]["app"]["error"], Value::Null);
    assert_eq!(ws["prs"][0]["error"], Value::Null);
    f.tells(&["pr.opened", "pr.merged"]);
}

#[test]
fn prs_from_before_the_workspace_and_from_forks_are_not_its_own() {
    let f = Forge::new(0);
    let old = json!("2020-01-01T00:00:00Z");
    let fork = json!({"login": "somebody"});
    f.has(
        "feat",
        &[
            &with(pr(1, "feat", "MERGED"), &[("createdAt", old.clone())]),
            &with(pr(2, "feat", "CLOSED"), &[("createdAt", old.clone())]),
            // Open is open, however old.
            &with(pr(3, "feat", "OPEN"), &[("createdAt", old)]),
            &with(
                pr(4, "feat", "OPEN"),
                &[
                    ("headRepositoryOwner", fork),
                    ("isCrossRepository", json!(true)),
                ],
            ),
            // Opened and merged between two looks.
            &pr(5, "feat", "MERGED"),
        ],
    );
    let ws = f.look();
    let numbers: Vec<_> = ws["prs"].as_array().unwrap().iter().collect();
    let numbers: Vec<_> = numbers.iter().map(|p| p["number"].clone()).collect();
    assert_eq!(numbers, [3, 5]);
    f.tells(&["pr.opened", "pr.merged"]);
}

#[test]
fn stacked_prs_stay_when_another_branch_is_checked_out() {
    let f = Forge::new(0);
    let app = f.ws.join("app");
    for (n, branch) in [(1, "one"), (2, "two"), (3, "three")] {
        git(&app, &["checkout", "-q", "-b", branch]);
        f.has(branch, &[&pr(n, branch, "OPEN")]);
        f.look();
    }
    f.has("one", &[&pr(1, "one", "MERGED")]);
    git(&app, &["branch", "-q", "-D", "one"]);
    let ws = f.look();
    let states: Vec<_> = ws["prs"].as_array().unwrap().iter().collect();
    let states: Vec<_> = states
        .iter()
        .map(|p| (p["number"].as_u64().unwrap(), p["state"].as_str().unwrap()))
        .collect();
    assert_eq!(states, [(1, "merged"), (2, "open"), (3, "open")]);
    f.tells(&["pr.opened", "pr.opened", "pr.opened", "pr.merged"]);
}

/// Without anybody asking: looks come by themselves while checks run.
#[test]
fn checks_are_told_when_two_looks_agree_with_runs_started_by_hand() {
    let f = Forge::new(1);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "")]);
    f.look();
    f.tells(&["pr.opened"]);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "SUCCESS")]);
    f.tells(&["pr.opened", "pr.checks_passed"]);

    // The PR's own checks still pass. Of one workflow only the newest run counts.
    let run = |id: u64, workflow: u64, conclusion: &str| json!({"databaseId": id, "workflowDatabaseId": workflow, "status": "completed", "conclusion": conclusion});
    f.write("runs-head7.json", &json!([run(1, 1, "failure")]));
    f.tells(&["pr.opened", "pr.checks_passed", "pr.checks_failed"]);
    let events = f.e.events();
    let failed = events
        .iter()
        .find(|v| v["event"] == "pr.checks_failed")
        .unwrap();
    assert_eq!(failed["data"]["checks"], "fail");
    assert_eq!(failed["data"]["previous"], "pass");
    f.write(
        "runs-head7.json",
        &json!([run(2, 1, "success"), run(1, 1, "failure")]),
    );
    let mut all = vec![
        "pr.opened",
        "pr.checks_passed",
        "pr.checks_failed",
        "pr.checks_passed",
    ];
    f.tells(&all);
    // The same outcome for another head.
    let next = with(
        checked(pr(7, "feat", "OPEN"), "SUCCESS"),
        &[("headRefOid", json!("next"))],
    );
    f.has("feat", &[&next]);
    all.push("pr.checks_passed");
    f.tells(&all);
}

#[test]
fn what_happened_while_docket_was_off_is_told_later() {
    let mut f = Forge::new(3600);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "")]);
    f.look();
    f.tells(&["pr.opened"]);
    f.e.kill_serve();
    f.has("feat", &[&pr(7, "feat", "MERGED")]);
    // dk serve looks once when it starts.
    serve(&mut f.e);
    f.tells(&["pr.opened", "pr.merged"]);
}

#[test]
fn a_turn_that_ends_and_a_project_that_is_added_are_looked_at_at_once() {
    let f = Forge::new(3600);
    f.e.until("the first look", || f.ws.join(".docket/prs.json").exists());
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    f.e.dk_in(&f.project, &["session", "new", "feat", "--prompt", "hi"])
        .ok();
    f.tells(&["pr.opened"]);
    f.has("feat", &[&pr(7, "feat", "CLOSED")]);
    f.e.dk(&["project", "add", f.project.to_str().unwrap()])
        .ok();
    f.tells(&["pr.opened", "pr.closed"]);
}

#[test]
fn with_interval_0_only_commands_look() {
    let f = Forge::new(0);
    f.e.dk_in(&f.project, &["session", "new", "feat", "--prompt", "hi"])
        .ok();
    f.e.dk(&["project", "add", f.project.to_str().unwrap()])
        .ok();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(f.asked(), 0);
    f.look();
    assert_eq!(f.asked(), 1);
}

#[test]
fn a_quiet_workspace_is_looked_at_less_often() {
    let f = Forge::new(1);
    f.has("feat", &[&pr(7, "feat", "MERGED")]);
    f.look();
    // The time after it was made, in which it is looked at every second, is 30 s here; an error ends it too.
    f.down(true);
    f.look();
    let before = f.asked();
    std::thread::sleep(Duration::from_secs(11));
    let looks = f.asked() - before;
    assert!((1..=3).contains(&looks), "{looks} looks in 11 seconds");
}

#[test]
fn a_workspace_made_from_a_pr_has_it_from_the_start() {
    let mut f = Forge::without_workspace(0);
    let src = f.e.root().join("src-app");
    git(&src, &["checkout", "-q", "-b", "topic"]);
    let bare = f.e.root().join("remotes/app.git").display().to_string();
    git(&src, &["push", "-q", &bare, "topic"]);
    let old = ("createdAt", json!("2020-01-01T00:00:00Z"));
    let at = |state: &str, checks: &str| {
        checked(
            with(pr(7, "topic", state), std::slice::from_ref(&old)),
            checks,
        )
    };
    f.has("topic", &[&at("OPEN", "FAILURE")]);
    let url = "https://github.com/o/app/pull/7/files#diff";
    f.e.dk_in(&f.project, &["ws", "new", "feat", "--pr", url])
        .ok();
    f.ws = f.project.join("workspaces/feat");
    assert_eq!(f.record()["prs"][0]["source"], "created_from");
    f.look();
    std::thread::sleep(Duration::from_secs(2));
    f.look();
    assert_eq!(f.record()["prs"].as_array().unwrap().len(), 1);
    assert_eq!(f.record()["prs"][0]["title"], "PR 7");
    f.has("topic", &[&at("MERGED", "FAILURE")]);
    f.look();
    // Neither that it is open nor its failed checks were news.
    f.tells(&["pr.merged"]);
}

#[test]
fn wait_ends_with_the_outcome_of_the_checks() {
    let f = Forge::new(0);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "SUCCESS")]);
    let url = "https://github.com/o/app/pull/7";
    let (code, out) = f.wait(&[]);
    assert_eq!((code, out.trim()), (0, &*format!("passed     {url}")));
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "FAILURE")]);
    assert_eq!(f.wait(&[url]).0, 2);
    // From another folder, by the link alone.
    assert_eq!(f.e.dk(&["pr", "wait", &format!("{url}/files")]).code, 2);
    // One that fails is enough, whatever the others do.
    f.has(
        "feat",
        &[
            &checked(pr(7, "feat", "OPEN"), "FAILURE"),
            &checked(pr(8, "feat", "OPEN"), ""),
        ],
    );
    assert_eq!(f.wait(&["feat"]).0, 2);
    let (code, out) = f.wait(&["https://github.com/o/app/pull/99"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("has https://github.com/o/app/pull/99"),
        "{out}"
    );
    let (code, out) = f.wait(&["https://github.com/o/app/issues/7"]);
    assert_eq!(code, 1);
    assert!(out.contains("is not a PR URL"), "{out}");
}

#[test]
fn wait_does_not_end_on_what_was_before_a_push() {
    let f = Forge::new(1);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "SUCCESS")]);
    f.look();
    let wait = f.e.spawn_dk_out(&f.ws, &["pr", "wait"]);
    // The forge has the new commit a moment later, and its checks later still.
    std::thread::sleep(Duration::from_millis(500));
    let next = with(pr(7, "feat", "OPEN"), &[("headRefOid", json!("next"))]);
    f.has("feat", &[&next]);
    std::thread::sleep(Duration::from_secs(2));
    f.has("feat", &[&checked(next.clone(), "")]);
    std::thread::sleep(Duration::from_secs(2));
    f.has("feat", &[&checked(next, "FAILURE")]);
    assert_eq!(wait.wait_with_output().unwrap().status.code(), Some(2));
}

#[test]
fn wait_says_when_there_is_nothing_to_wait_for() {
    let f = Forge::new(1);
    assert_eq!(f.wait(&[]).0, 3);
    // No checks 2 minutes after it began, here 6 seconds.
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    let began = Instant::now();
    let (code, out) = f.wait(&[]);
    assert_eq!(code, 3);
    assert!(out.starts_with("no checks"), "{out}");
    assert!(began.elapsed() >= Duration::from_secs(6));
    // Beside one that passed they do not matter.
    f.has(
        "feat",
        &[
            &pr(7, "feat", "OPEN"),
            &checked(pr(8, "feat", "OPEN"), "SUCCESS"),
        ],
    );
    assert_eq!(f.wait(&[]).0, 0);
    // Merged while it waits.
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "")]);
    f.write("view-8.json", &pr(8, "feat", "CLOSED"));
    let wait = f.e.spawn_dk_out(&f.ws, &["pr", "wait"]);
    std::thread::sleep(Duration::from_secs(1));
    f.has("feat", &[&pr(7, "feat", "MERGED")]);
    assert_eq!(wait.wait_with_output().unwrap().status.code(), Some(3));
}

#[test]
fn a_wait_that_is_killed_looks_no_more_and_one_without_a_forge_fails() {
    let f = Forge::new(0);
    f.has("feat", &[&checked(pr(7, "feat", "OPEN"), "")]);
    let mut wait = f.e.spawn_dk_out(&f.ws, &["pr", "wait"]);
    f.e.until("a look", || f.asked() > 0);
    wait.kill().unwrap();
    wait.wait().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let before = f.asked();
    // Without an interval a wait looks every 60 seconds, here 3.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(f.asked(), before);

    f.down(true);
    let (code, out) = f.wait(&[]);
    assert_eq!(code, 1);
    assert!(
        out.contains("10 minutes: gh failed: gh: not logged in"),
        "{out}"
    );
}

const LINK: &str = "https://github.com/o/app/pull";

#[test]
fn add_records_a_pr_the_branch_does_not_tell_and_rm_takes_it_back() {
    let f = Forge::new(0);
    let link = |n: u64| format!("{LINK}/{n}");
    let add = |url: &str| f.e.dk_in(&f.ws, &["pr", "add", url]);
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    f.look();
    f.tells(&["pr.opened"]);

    // Nothing is recorded when the forge does not know it, or cannot be asked.
    let o = add(&link(9));
    assert_eq!(o.code, 1);
    assert!(
        o.stderr
            .contains(&format!("cannot read {}: gh failed", link(9))),
        "{}",
        o.stderr
    );
    assert_eq!(f.record()["prs"].as_array().unwrap().len(), 1);
    assert!(add("https://github.com/o/app/issues/9")
        .stderr
        .contains("is not a PR URL"));

    // From another branch, and with failed checks: where it starts is no news.
    let nine = checked(pr(9, "other", "OPEN"), "FAILURE");
    f.write("view-9.json", &nine);
    let o = add(&format!("{}/files#diff", link(9)));
    o.ok();
    assert!(o.stdout.contains("checks fail"), "{}", o.stdout);
    let p = f.record()["prs"][1].clone();
    assert_eq!(
        (&p["source"], &p["repo"], &p["url"]),
        (&json!("added"), &json!("app"), &json!(link(9)))
    );
    assert_eq!(p["created"], "2999-01-01T00:00:00Z");
    let before = f.record()["prs"].as_array().unwrap().len();
    add(&link(9)).ok();
    assert_eq!(f.record()["prs"].as_array().unwrap().len(), before);
    std::thread::sleep(Duration::from_secs(2));
    f.look();
    f.tells(&["pr.opened"]);
    // What happens to it then is.
    f.write("view-9.json", &with(nine, &[("state", json!("MERGED"))]));
    f.look();
    f.tells(&["pr.opened", "pr.merged"]);

    let rm = |url: &str| {
        let args = ["pr", "rm", url, "feat"];
        f.e.dk_in(&f.project, &args)
    };
    let o = rm(&link(7));
    assert_eq!(o.code, 1);
    let refused = format!("{} belongs to feat by its branch", link(7));
    assert!(o.stderr.contains(&refused), "{}", o.stderr);
    rm(&link(9)).ok();
    assert_eq!(f.record()["prs"].as_array().unwrap().len(), 1);
    assert!(rm(&link(9)).stderr.contains("does not have"));
    f.look();
    assert_eq!(f.record()["prs"].as_array().unwrap().len(), 1);
}

#[test]
fn an_added_pr_whose_branch_is_checked_out_belongs_by_it_and_one_not_seen_yet_is_found_first() {
    let f = Forge::new(0);
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    // The branch tells of it, so it is news although it was added before docket looked.
    f.e.dk_in(&f.ws, &["pr", "add", &format!("{LINK}/7")]).ok();
    assert_eq!(f.record()["prs"][0]["source"], "found");
    f.tells(&["pr.opened"]);
    f.has("next", &[&pr(8, "next", "OPEN")]);
    f.e.dk_in(&f.ws, &["pr", "add", &format!("{LINK}/8")]).ok();
    assert_eq!(f.record()["prs"][1]["source"], "added");
    git(&f.ws.join("app"), &["checkout", "-q", "-b", "next"]);
    f.look();
    assert_eq!(f.record()["prs"][1]["source"], "found");
    f.tells(&["pr.opened"]);
}

#[test]
fn a_pr_is_added_only_through_the_forge_its_repository_has() {
    let f = Forge::new(0);
    let toml = f.project.join("docket.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replace("forge = \"gh\"", "forge = \"none\"")).unwrap();
    f.write("view-9.json", &pr(9, "other", "OPEN"));
    let o = f.e.dk_in(&f.ws, &["pr", "add", &format!("{LINK}/9")]);
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("app's forge is none"), "{}", o.stderr);
    assert_eq!(f.asked(), 0);
    let show = f.e.dk_in(&f.project, &["project", "show"]);
    show.ok();
    let note = show.json()["repos"][0]["forge_note"].clone();
    assert!(note.as_str().unwrap().contains("none"), "{note}");
}

#[test]
fn show_finds_every_workspace_that_has_a_pr() {
    let f = Forge::new(0);
    let new = ["ws", "new", "two", "--repo", "app"];
    f.e.dk_in(&f.project, &new).ok();
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    let url = format!("{LINK}/7");
    let missing = f.e.dk(&["pr", "show", &url]);
    assert_eq!(missing.code, 1);
    assert!(
        missing.stderr.contains("no workspace on ") && missing.stderr.contains(&url),
        "{}",
        missing.stderr
    );
    f.look();
    let args = ["pr", "add", &url, "two"];
    f.e.dk_in(&f.project, &args).ok();
    // Adding to one says nothing in the other.
    f.tells(&["pr.opened"]);
    let asked = f.asked();
    let from_elsewhere = f.e.dk(&["pr", "show", &format!("{url}/files"), "--json"]);
    let v = from_elsewhere.ok().json();
    assert_eq!(f.asked(), asked, "it shows what is known");
    assert_eq!(v["pr"]["title"], "PR 7");
    let mut had: Vec<_> = v["workspaces"].as_array().unwrap().clone();
    had.sort_by_key(|w| w["workspace"].to_string());
    assert_eq!(had.len(), 2);
    assert_eq!(
        (&had[0]["workspace"], &had[0]["source"]),
        (&json!("feat"), &json!("found"))
    );
    assert_eq!(
        (&had[1]["workspace"], &had[1]["source"]),
        (&json!("two"), &json!("added"))
    );
    let text = f.e.dk(&["pr", "show", &url]).ok().stdout.clone();
    assert!(
        text.contains("PR 7") && text.contains("feat") && text.contains("two"),
        "{text}"
    );
    // On every machine; there is only this one.
    f.e.dk(&["--on", "all", "pr", "show", &url]).ok();
    let o =
        f.e.dk(&["--on", "all", "pr", "show", &format!("{LINK}/99")]);
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("no workspace on "), "{}", o.stderr);
}

#[test]
fn a_look_that_ends_after_its_workspace_is_deleted_writes_nothing() {
    let f = Forge::new(0);
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    std::fs::write(f.file("slow"), "").unwrap();
    let args = ["pr", "ls", "feat", "--refresh"];
    let look = f.e.spawn_dk(&f.project, &args);
    f.e.until("gh to be asked", || f.asked() > 0);
    f.e.dk_in(&f.project, &["ws", "rm", "feat"]).ok();
    assert!(look.wait_with_output().unwrap().status.success());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!f.ws.exists(), "the look made the deleted folder again");
    assert!(f.told().is_empty());
}

/// A file that is no record, as the spike's are, counts as none.
#[test]
fn a_file_that_is_no_record_is_replaced() {
    let f = Forge::new(0);
    let spike =
        r#"{"checked": "2026-12-19T10:00:00Z", "repos": {"app": {"forge": "gh", "prs": []}}}"#;
    std::fs::write(f.ws.join(".docket/prs.json"), spike).unwrap();
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    assert_eq!(f.look()["prs"][0]["number"], 7);
    let log = std::fs::read_to_string(f.e.root().join("state/serve.log")).unwrap();
    assert!(log.contains("prs.json anew"), "{log}");
}

#[test]
fn the_bot_that_made_the_workspace_hears_of_its_prs() {
    let f = Forge::without_workspace(0);
    let root = f.e.root();
    for name in ["po", "other"] {
        let bot = f.e.bot(name);
        std::fs::write(
            bot.join("bot.toml"),
            format!("name = \"{name}\"\n[[on]]\nevent = \"pr.*\"\nrun = \"echo $DOCKET_EVENT >> '{}/{name}-heard'\"\n", root.display()),
        )
        .unwrap();
    }
    let new = ["ws", "new", "feat", "--repo", "app"];
    f.e.dk_env(&f.project, &[("DOCKET_STARTED_BY", "bot:po")], &new)
        .ok();
    f.has("feat", &[&pr(7, "feat", "OPEN")]);
    f.look();
    f.e.until("po to hear", || root.join("po-heard").exists());
    f.tells(&["pr.opened"]);
    assert!(!root.join("other-heard").exists());
}

#[test]
fn merge_requests_through_glab_and_a_remote_without_a_forge() {
    let f = Forge::new(0);
    let toml = std::fs::read_to_string(f.project.join("docket.toml")).unwrap();
    let forge = |line: &str| {
        let t = toml.replace("forge = \"gh\"\n", line);
        std::fs::write(f.project.join("docket.toml"), t).unwrap();
    };
    forge("forge = \"glab\"\n");
    let mr = json!({"iid": 3, "title": "MR", "state": "opened", "sha": "abc", "draft": true, "source_branch": "feat",
        "web_url": "https://gitlab.com/g/app/-/merge_requests/3", "created_at": "2999-01-01T00:00:00Z"});
    f.write("list-feat.json", &json!([mr]));
    let full = with(
        mr,
        &[
            ("head_pipeline", json!({"status": "failed"})),
            ("detailed_merge_status", json!("not_approved")),
        ],
    );
    f.write("view-3.json", &full);
    let p = f.look()["prs"][0].clone();
    assert_eq!((&p["number"], &p["head"]), (&json!(3), &json!("abc")));
    assert_eq!((&p["state"], &p["draft"]), (&json!("open"), &json!(true)));
    assert_eq!(p["checks"], "fail");
    assert_eq!(p["review"], "review_required");

    std::fs::remove_file(f.ws.join(".docket/prs.json")).unwrap();
    forge("");
    let clone = f.project.join("repositories/app");
    let elsewhere = "https://git.example.com/o/app";
    git(&clone, &["config", "remote.origin.url", elsewhere]);
    let app = f.look()["repos"]["app"].clone();
    assert_eq!(app["error"], Value::Null);
    let note = app["note"].as_str().unwrap();
    assert!(note.contains("cannot tell the forge"), "{note}");
    forge("forge = \"none\"\n");
    let before = f.asked();
    f.look();
    assert_eq!(f.asked(), before);
}
