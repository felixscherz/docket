//! The forge, asked through `gh` and `glab` with the logins they have (docs/specs/prs.md, "Looking"): the PRs of a
//! branch, one PR, and what its checks say. What docket makes of the answers is in `prs`.

use crate::paths;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Semaphore;

const CLI_TIMEOUT: u64 = 30;

/// How many questions one forge gets at a time, so that many workspaces do not start as many processes at once.
const AT_ONCE: usize = 6;

const GH_FIELDS: &str =
    "number,title,state,url,isDraft,createdAt,headRefName,headRefOid,headRepository,\
headRepositoryOwner,isCrossRepository,reviewDecision,statusCheckRollup";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Merged,
    Closed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Checks {
    Pass,
    Fail,
    Pending,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// A PR as the forge gives it now.
#[derive(Clone, Debug)]
pub struct Answer {
    pub url: String,
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub head: String,
    pub state: State,
    pub draft: bool,
    pub checks: Option<Checks>,
    pub review: Option<Review>,
    /// When it was opened, as the forge writes it.
    pub created: String,
    /// `<owner>/<name>` of the repository its branch is in, in lower case, where the forge gives it.
    pub from: Option<String>,
    /// Whether that is another repository than the one it is for.
    pub cross: bool,
}

/// The forge a repository uses, `gh` or `glab`; `Err` says why it has none.
pub fn forge_of(setting: Option<&str>, origin: Option<&str>) -> Result<&'static str> {
    match setting {
        Some("gh") => Ok("gh"),
        Some("glab") => Ok("glab"),
        Some("none") => bail!("forge = \"none\" in docket.toml"),
        Some(other) => bail!("unknown forge {other}; use gh, glab or none"),
        None => {
            let url = origin.ok_or_else(|| anyhow!("no origin remote"))?;
            detect(url).ok_or_else(|| {
                anyhow!(
                    "cannot tell the forge of {url}; set forge = \"gh\" or \"glab\" in docket.toml"
                )
            })
        }
    }
}

/// The forge CLI for a remote URL, from its host.
pub fn detect(url: &str) -> Option<&'static str> {
    let host = host_of(url)?.to_ascii_lowercase();
    if host.contains("github") {
        Some("gh")
    } else if host.contains("gitlab") {
        Some("glab")
    } else {
        None
    }
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = match url.split_once("://") {
        Some((_, r)) => r,
        // scp-like: git@host:path
        None => url.split_once(':')?.0,
    };
    let auth = rest.split('/').next()?;
    let host = auth.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

/// The places left at a forge, by its CLI and host.
fn places(prog: &str, host: &str) -> Arc<Semaphore> {
    static ALL: OnceLock<Mutex<HashMap<String, Arc<Semaphore>>>> = OnceLock::new();
    ALL.get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(format!("{prog} {host}"))
        .or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE)))
        .clone()
}

async fn ask(host: &str, dir: &Path, prog: &str, args: &[&str]) -> Result<Value> {
    let places = places(prog, host);
    let _place = places.acquire().await?;
    let out = run(dir, prog, args).await?;
    if out.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&out).with_context(|| format!("reading what {prog} printed"))
}

async fn run(dir: &Path, prog: &str, args: &[&str]) -> Result<String> {
    let mut cmd = tokio::process::Command::new(prog);
    cmd.args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        // Never prompt, never page, never colour.
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_NO_PROMPT", "1")
        .env("NO_COLOR", "1")
        .env("PAGER", "cat")
        .env("GH_PAGER", "cat")
        .env("GLAB_PAGER", "cat");
    let out = tokio::time::timeout(paths::timeout(CLI_TIMEOUT), cmd.output())
        .await
        .map_err(|_| anyhow!("{prog} took longer than {CLI_TIMEOUT}s"))?
        .map_err(|e| anyhow!("cannot run {prog}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{prog} failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The PRs whose head branch has this name, in every state, asked in a checkout.
pub async fn of_branch(
    forge: &str,
    host: &str,
    checkout: &Path,
    branch: &str,
) -> Result<Vec<Answer>> {
    let (list, read): (Value, fn(&Value) -> Result<Answer>) = if forge == "gh" {
        let args = [
            "pr", "list", "--head", branch, "--state", "all", "--limit", "20", "--json", GH_FIELDS,
        ];
        (ask(host, checkout, "gh", &args).await?, from_gh)
    } else {
        let args = [
            "mr",
            "list",
            "--source-branch",
            branch,
            "--all",
            "--per-page",
            "20",
            "--output",
            "json",
        ];
        (ask(host, checkout, "glab", &args).await?, from_glab)
    };
    list.as_array().into_iter().flatten().map(read).collect()
}

/// One PR by its URL, asked in `dir`.
pub async fn one(dir: &Path, url: &str, u: &PrUrl) -> Result<Answer> {
    if u.forge == "gh" {
        from_gh(
            &ask(
                &u.host,
                dir,
                "gh",
                &["pr", "view", url, "--json", GH_FIELDS],
            )
            .await?,
        )
    } else {
        from_glab(&view_mr(dir, u).await?)
    }
}

async fn view_mr(dir: &Path, u: &PrUrl) -> Result<Value> {
    let (number, repo) = (u.number.to_string(), format!("{}/{}", u.host, u.path));
    let args = ["mr", "view", &number, "-R", &repo, "--output", "json"];
    ask(&u.host, dir, "glab", &args).await
}

/// What the answer for an open PR leaves out: on GitHub the runs started by hand on its head, which are not among the
/// PR's own checks; on GitLab the pipeline and the review, which only the answer for a single one has.
pub async fn complete(dir: &Path, a: &mut Answer) -> Result<()> {
    let u = pr_url(&a.url).ok_or_else(|| anyhow!("{} is not a PR URL", a.url))?;
    if u.forge == "gh" {
        let repo = format!("{}/{}", u.host, u.path);
        let args = [
            "run",
            "list",
            "-R",
            &repo,
            "--commit",
            &a.head,
            "--event",
            "workflow_dispatch",
            "--limit",
            "50",
            "--json",
            "workflowDatabaseId,databaseId,status,conclusion",
        ];
        let runs = ask(&u.host, dir, "gh", &args).await?;
        a.checks = together([a.checks, by_hand(&runs)]);
    } else {
        *a = from_glab(&view_mr(dir, &u).await?)?;
    }
    Ok(())
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn from_gh(p: &Value) -> Result<Answer> {
    let state = match p["state"].as_str() {
        Some("OPEN") => State::Open,
        Some("MERGED") => State::Merged,
        Some("CLOSED") => State::Closed,
        _ => bail!("gh gave a PR without a state"),
    };
    let from = match (
        p["headRepositoryOwner"]["login"].as_str(),
        p["headRepository"]["name"].as_str(),
    ) {
        (Some(o), Some(n)) => Some(format!("{o}/{n}").to_ascii_lowercase()),
        _ => None,
    };
    Ok(Answer {
        url: p["url"]
            .as_str()
            .ok_or_else(|| anyhow!("gh gave a PR without a URL"))?
            .into(),
        number: p["number"].as_u64().unwrap_or_default(),
        title: text(&p["title"]),
        branch: text(&p["headRefName"]),
        head: text(&p["headRefOid"]),
        state,
        draft: p["isDraft"].as_bool().unwrap_or(false),
        checks: checks(&p["statusCheckRollup"]),
        review: match p["reviewDecision"].as_str() {
            Some("APPROVED") => Some(Review::Approved),
            Some("CHANGES_REQUESTED") => Some(Review::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Review::ReviewRequired),
            _ => None,
        },
        created: text(&p["createdAt"]),
        from,
        cross: p["isCrossRepository"].as_bool().unwrap_or(false),
    })
}

fn from_glab(m: &Value) -> Result<Answer> {
    let state = match m["state"].as_str() {
        Some("opened") => State::Open,
        Some("merged") => State::Merged,
        // `locked` is a merge under way.
        Some("locked") => State::Open,
        Some("closed") => State::Closed,
        _ => bail!("glab gave a merge request without a state"),
    };
    Ok(Answer {
        url: m["web_url"]
            .as_str()
            .ok_or_else(|| anyhow!("glab gave a merge request without a URL"))?
            .into(),
        number: m["iid"].as_u64().unwrap_or_default(),
        title: text(&m["title"]),
        branch: text(&m["source_branch"]),
        head: text(&m["sha"]),
        state,
        draft: m["draft"]
            .as_bool()
            .or(m["work_in_progress"].as_bool())
            .unwrap_or(false),
        // `manual`: everything that runs by itself is done.
        checks: m["head_pipeline"]["status"].as_str().map(|s| match s {
            "success" | "skipped" | "manual" => Checks::Pass,
            "failed" | "canceled" => Checks::Fail,
            _ => Checks::Pending,
        }),
        review: match m["detailed_merge_status"].as_str() {
            Some("requested_changes") => Some(Review::ChangesRequested),
            Some("not_approved") => Some(Review::ReviewRequired),
            _ => None,
        },
        created: text(&m["created_at"]),
        from: None,
        cross: m["source_project_id"] != m["target_project_id"],
    })
}

/// `fail` when one failed, else `pending` when one is not done, else `pass`; nothing when there are none.
fn together(all: impl IntoIterator<Item = Option<Checks>>) -> Option<Checks> {
    all.into_iter().flatten().reduce(|a, b| match (a, b) {
        (Checks::Fail, _) | (_, Checks::Fail) => Checks::Fail,
        (Checks::Pending, _) | (_, Checks::Pending) => Checks::Pending,
        _ => Checks::Pass,
    })
}

/// One check run, commit status or workflow run. `gh` writes them in capitals or in small letters.
fn check(c: &Value) -> Checks {
    let word = |k: &str| c[k].as_str().unwrap_or_default().to_ascii_lowercase();
    let (status, state) = (word("status"), word("state"));
    if matches!(
        word("conclusion").as_str(),
        "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure"
    ) || matches!(state.as_str(), "failure" | "error")
    {
        Checks::Fail
    } else if (!status.is_empty() && status != "completed")
        || matches!(state.as_str(), "pending" | "expected")
    {
        Checks::Pending
    } else {
        Checks::Pass
    }
}

fn checks(rollup: &Value) -> Option<Checks> {
    together(rollup.as_array()?.iter().map(|c| Some(check(c))))
}

/// The newest run of each workflow.
fn by_hand(runs: &Value) -> Option<Checks> {
    let mut newest: HashMap<u64, &Value> = HashMap::new();
    let id = |r: &Value| r["databaseId"].as_u64().unwrap_or_default();
    for r in runs.as_array()? {
        let kept = newest
            .entry(r["workflowDatabaseId"].as_u64().unwrap_or_default())
            .or_insert(r);
        if id(r) > id(kept) {
            *kept = r;
        }
    }
    together(newest.values().map(|r| Some(check(r))))
}

/// A PR or MR URL: its forge, `<host>/<path>` and number.
#[derive(Debug, PartialEq)]
pub struct PrUrl {
    pub forge: &'static str,
    pub host: String,
    pub path: String,
    pub number: u64,
}

impl PrUrl {
    /// The URL of the PR itself, without what followed the number.
    pub fn url(&self) -> String {
        let kind = match self.forge {
            "gh" => "pull",
            _ => "-/merge_requests",
        };
        format!("https://{}/{}/{kind}/{}", self.host, self.path, self.number)
    }

    /// What two URLs of the same PR have in common.
    pub fn key(&self) -> String {
        format!("{}#{}", self.repo(), self.number)
    }

    /// `<host>/<path>`, reduced as repositories' origins are.
    pub fn repo(&self) -> String {
        reduce_path(&format!("{}/{}", self.host, self.path))
    }
}

/// Read a PR URL by its shape: `/pull/<number>` is GitHub, `/-/merge_requests/<number>` is GitLab. What follows the
/// number, such as `/files` or `#issuecomment-1`, is ignored.
pub fn pr_url(url: &str) -> Option<PrUrl> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, rest) = rest.split_once('/')?;
    let (forge, (path, number)) = if let Some(x) = rest.split_once("/-/merge_requests/") {
        ("glab", x)
    } else {
        ("gh", rest.split_once("/pull/")?)
    };
    let number = number.split('/').next()?;
    if host.is_empty() || path.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(PrUrl {
        forge,
        host: host.to_string(),
        path: path.to_string(),
        number: number.parse().ok()?,
    })
}

fn reduce_path(s: &str) -> String {
    let s = s.to_ascii_lowercase();
    let s = s.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

/// A remote URL reduced to `<host>/<path>`, whether written `user@host:path`, `ssh://user@host/path` or
/// `https://host/path`; `None` for one without a host (a local path, `file://`).
pub fn reduce_remote(url: &str) -> Option<String> {
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            if scheme == "file" {
                return None;
            }
            let (auth, path) = rest.split_once('/')?;
            let host = auth.rsplit('@').next()?;
            let host = host.split(':').next()?;
            (host.to_string(), path.to_string())
        }
        None => {
            let (auth, path) = url.split_once(':')?;
            if auth.contains('/') {
                return None;
            }
            (auth.rsplit('@').next()?.to_string(), path.to_string())
        }
    };
    if host.is_empty() {
        return None;
    }
    Some(reduce_path(&format!(
        "{host}/{}",
        path.trim_start_matches('/')
    )))
}

/// What creation needs of a PR.
#[derive(Debug)]
pub struct Pr {
    pub number: u64,
    pub head: String,
    pub fork: bool,
}

/// Read a PR with its forge's CLI, in `dir`.
pub async fn read_pr(dir: &Path, url: &str, u: &PrUrl) -> Result<Pr> {
    if u.forge == "gh" {
        let out = run(
            dir,
            "gh",
            &[
                "pr",
                "view",
                url,
                "--json",
                "number,headRefName,isCrossRepository",
            ],
        )
        .await?;
        let v: Value =
            serde_json::from_str(&out).map_err(|e| anyhow!("gh printed no JSON: {e}"))?;
        Ok(Pr {
            number: v["number"].as_u64().unwrap_or(u.number),
            head: v["headRefName"]
                .as_str()
                .ok_or_else(|| anyhow!("gh gave no headRefName"))?
                .to_string(),
            fork: v["isCrossRepository"].as_bool().unwrap_or(false),
        })
    } else {
        let number = u.number.to_string();
        let repo = format!("{}/{}", u.host, u.path);
        let out = run(
            dir,
            "glab",
            &["mr", "view", &number, "-R", &repo, "--output", "json"],
        )
        .await?;
        let v: Value =
            serde_json::from_str(&out).map_err(|e| anyhow!("glab printed no JSON: {e}"))?;
        Ok(Pr {
            number: v["iid"].as_u64().unwrap_or(u.number),
            head: v["source_branch"]
                .as_str()
                .ok_or_else(|| anyhow!("glab gave no source_branch"))?
                .to_string(),
            fork: v["source_project_id"] != v["target_project_id"],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pr_urls_and_remotes() {
        let u = pr_url("https://github.com/Acme/API/pull/12").unwrap();
        assert_eq!((u.forge, u.number), ("gh", 12));
        assert_eq!(u.repo(), "github.com/acme/api");
        let u = pr_url("https://gitlab.example.com/g/sub/app/-/merge_requests/3/").unwrap();
        assert_eq!((u.forge, u.number), ("glab", 3));
        assert_eq!(u.repo(), "gitlab.example.com/g/sub/app");
        for same in [
            "https://github.com/acme/api/pull/12",
            "https://GitHub.com/acme/api/pull/12/files",
            "https://github.com/acme/api/pull/12#issuecomment-1",
            "https://github.com/Acme/api/pull/12/files?w=1#diff",
        ] {
            assert_eq!(
                pr_url(same).unwrap().key(),
                "github.com/acme/api#12",
                "{same}"
            );
        }
        assert!(pr_url("https://github.com/acme/api/issues/12").is_none());
        assert!(pr_url("https://github.com/acme/api/pull/").is_none());
        assert!(pr_url("https://github.com/acme/api/pull/x").is_none());
        assert!(pr_url("github.com/acme/api/pull/1").is_none());
        for r in [
            "git@github.com:Acme/api.git",
            "ssh://git@github.com/acme/api.git",
            "ssh://git@github.com:22/acme/api",
            "https://github.com/acme/api/",
            "https://user@github.com/acme/api.git",
        ] {
            assert_eq!(
                reduce_remote(r).as_deref(),
                Some("github.com/acme/api"),
                "{r}"
            );
        }
        assert_eq!(reduce_remote("file:///tmp/x.git"), None);
        assert_eq!(reduce_remote("/tmp/x.git"), None);
    }

    #[test]
    fn hosts() {
        assert_eq!(detect("git@github.com:a/b.git"), Some("gh"));
        assert_eq!(detect("https://github.example.com/a/b"), Some("gh"));
        assert_eq!(
            detect("ssh://git@gitlab.example.com:2222/g/r.git"),
            Some("glab")
        );
        assert_eq!(detect("https://user@gitlab.com/g/r"), Some("glab"));
        assert_eq!(detect("/srv/git/r.git"), None);
        assert_eq!(detect("https://git.example.com/r"), None);
    }

    #[test]
    fn check_rollup() {
        assert_eq!(checks(&json!([])), None);
        for (rollup, want) in [
            (
                json!([{"status": "COMPLETED", "conclusion": "SUCCESS"}, {"status": "COMPLETED", "conclusion": "SKIPPED"},
                    {"status": "COMPLETED", "conclusion": "NEUTRAL"}, {"status": "COMPLETED", "conclusion": "STALE"}]),
                Checks::Pass,
            ),
            (
                json!([{"status": "IN_PROGRESS"}, {"state": "SUCCESS"}]),
                Checks::Pending,
            ),
            (json!([{"state": "EXPECTED"}]), Checks::Pending),
            (
                json!([{"status": "IN_PROGRESS"}, {"status": "COMPLETED", "conclusion": "FAILURE"}]),
                Checks::Fail,
            ),
            (json!([{"state": "ERROR"}]), Checks::Fail),
        ] {
            assert_eq!(checks(&rollup), Some(want), "{rollup}");
        }
        for c in [
            "TIMED_OUT",
            "CANCELLED",
            "ACTION_REQUIRED",
            "STARTUP_FAILURE",
        ] {
            let r = json!([{"status": "COMPLETED", "conclusion": c}]);
            assert_eq!(checks(&r), Some(Checks::Fail), "{c}");
        }
    }

    #[test]
    fn runs_started_by_hand_count_with_the_newest_of_each_workflow() {
        let run = |workflow, id, conclusion| json!({"workflowDatabaseId": workflow, "databaseId": id, "status": "completed", "conclusion": conclusion});
        assert_eq!(by_hand(&json!([])), None);
        let again = json!([run(1, 11, "success"), run(1, 10, "failure")]);
        assert_eq!(by_hand(&again), Some(Checks::Pass));
        let two = json!([run(1, 11, "success"), run(2, 10, "failure")]);
        assert_eq!(by_hand(&two), Some(Checks::Fail));
    }

    #[test]
    fn a_merge_request() {
        let mr = |state: &str, pipeline: Value, merge: &str| {
            from_glab(&json!({"iid": 3, "web_url": "https://gitlab.com/g/a/-/merge_requests/3", "state": state,
                "head_pipeline": pipeline, "detailed_merge_status": merge}))
            .unwrap()
        };
        let a = mr("opened", Value::Null, "mergeable");
        assert_eq!((a.state, a.checks, a.review), (State::Open, None, None));
        for (status, want) in [
            ("success", Checks::Pass),
            ("skipped", Checks::Pass),
            ("manual", Checks::Pass),
            ("failed", Checks::Fail),
            ("canceled", Checks::Fail),
            ("running", Checks::Pending),
            ("created", Checks::Pending),
        ] {
            let a = mr("opened", json!({"status": status}), "not_approved");
            assert_eq!(a.checks, Some(want), "{status}");
            assert_eq!(a.review, Some(Review::ReviewRequired));
        }
        let a = mr("opened", Value::Null, "requested_changes");
        assert_eq!(a.review, Some(Review::ChangesRequested));
    }
}
