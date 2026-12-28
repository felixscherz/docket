//! Spike: PRs of a workspace's branches, polled through `gh` and `glab` (docs/spikes/prs.md).
//!
//! `dk serve` polls every active workspace on an interval. For each repository it runs the forge's CLI in the
//! worktree, for the branch checked out there, and writes what it found to `.docket/prs.json` in the workspace.
//! A PR that is new, or whose state changed since the last poll, emits a `workspace.pr` event.
//! Not a design: see the questions in docs/spikes/prs.md.

use crate::config;
use crate::events;
use crate::git::git;
use crate::inventory;
use crate::paths;
use crate::space::{self, Space};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_INTERVAL: u64 = 60;
const CLI_TIMEOUT: u64 = 30;

/// The poller `dk serve` runs: every active workspace, then sleep for `[forge] interval` seconds.
pub async fn poller() {
    // Let dk serve finish starting before the first round.
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        let interval = interval();
        if interval > 0 {
            poll_all(active_workspaces()).await;
        }
        let wait = if interval == 0 { 60 } else { interval };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

/// Seconds between rounds, 0 when polling is off.
fn interval() -> u64 {
    config::load_user()
        .ok()
        .and_then(|c| c.forge.interval)
        .unwrap_or(DEFAULT_INTERVAL)
}

async fn poll_all(spaces: Vec<Space>) {
    for sp in spaces {
        if let Err(e) = poll(&sp).await {
            paths::log(&format!("polling PRs of {}: {e:#}", sp.label()));
        }
    }
}

/// Poll a project that was just added, without waiting for the next round: its workspaces may hold a `prs.json` from
/// when a docket last polled them, days ago, which shows until then.
pub fn poll_added(project: &Path) {
    if interval() == 0 {
        return;
    }
    let spaces = space::project_workspaces(project)
        .into_iter()
        .filter(|s| polled(&s.state()))
        .collect();
    tokio::spawn(poll_all(spaces));
}

fn active_workspaces() -> Vec<Space> {
    let Ok(cfg) = config::load_user() else {
        return Vec::new();
    };
    inventory::projects(&cfg)
        .into_iter()
        .filter(|p| p.available)
        .flat_map(|p| space::project_workspaces(&p.path))
        .filter(|s| polled(&s.state()))
        .collect()
}

/// The states in which a workspace's PRs are polled (docs/specs/projects.md, "States").
fn polled(state: &str) -> bool {
    matches!(state, "active" | "setup_failed")
}

fn prs_path(sp: &Space) -> std::path::PathBuf {
    sp.docket_dir().join("prs.json")
}

/// What the last poll found for a workspace, `{"checked": …, "repos": {repo: {…}}}`, or null.
pub fn read(sp: &Space) -> Value {
    std::fs::read_to_string(prs_path(sp))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

/// Polls write `prs.json` one at a time, so two polls of one workspace never both report the same change.
fn writing() -> &'static tokio::sync::Mutex<()> {
    static M: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    M.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Poll one workspace now, write `prs.json`, and emit `workspace.pr` for each PR that is new or changed state.
pub async fn poll(sp: &Space) -> Result<Value> {
    let ws = sp.workspace_toml()?;
    let project = sp
        .project
        .clone()
        .ok_or_else(|| anyhow!("{} is not a workspace", sp.label()))?;
    let pc = config::load_project(&project)?;
    // Ask the forge first: it can take a while, and nothing is held meanwhile.
    let mut repos = BTreeMap::new();
    for (repo, rs) in &ws.repos {
        let setting = pc
            .repos
            .get(repo)
            .and_then(|r| r.forge.clone())
            .or_else(|| pc.forge.clone());
        let checkout = space::checkout_path(&sp.dir, &rs.checkout);
        let entry = match repo_prs(&checkout, &rs.branch, setting.as_deref()).await {
            Ok(v) => v,
            Err(e) => json!({"error": format!("{e:#}"), "prs": []}),
        };
        repos.insert(repo.clone(), entry);
    }
    let now = json!({"checked": paths::now_rfc3339(), "repos": repos});
    let _w = writing().lock().await;
    // The workspace may have been deleted, or started deleting, while the forge answered: then write nothing,
    // and never make its folder again.
    if !polled(&sp.state()) || !sp.docket_dir().is_dir() {
        bail!("{} is no longer active", sp.label());
    }
    let before = read(sp);
    for (repo, entry) in &repos {
        for pr in entry["prs"].as_array().into_iter().flatten() {
            let old = before["repos"][repo]["prs"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["number"] == pr["number"]));
            if old.is_none_or(|o| o["state"] != pr["state"]) {
                let mut data = pr.clone();
                data["repo"] = json!(repo);
                data["previous"] = old.map(|o| o["state"].clone()).unwrap_or(Value::Null);
                events::emit("workspace.pr", Some(sp), None, data);
            }
        }
    }
    let tmp = prs_path(sp).with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&now)?)?;
    std::fs::rename(&tmp, prs_path(sp))?;
    if before["repos"] != now["repos"] {
        events::changed();
    }
    Ok(now)
}

/// The PRs of one worktree's branch: `{"forge": "gh", "branch": …, "prs": [PR, …]}`.
async fn repo_prs(wt: &Path, recorded: &str, setting: Option<&str>) -> Result<Value> {
    if !wt.is_dir() {
        bail!("no worktree at {}", wt.display());
    }
    let branch = match git(wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
        Ok(b) if b != "HEAD" && !b.is_empty() => b,
        _ => recorded.to_string(),
    };
    let forge = match setting {
        Some("gh" | "github") => "gh",
        Some("glab" | "gitlab") => "glab",
        Some("none") => return Ok(json!({"forge": null, "branch": branch, "prs": []})),
        Some(other) => bail!("unknown forge {other}: use gh, glab or none"),
        None => {
            let url = git(wt, &["remote", "get-url", "origin"])
                .await
                .context("reading the origin remote")?;
            match detect(&url) {
                Some(f) => f,
                // Not an error: many remotes have no forge. Said once, quietly.
                None => {
                    return Ok(json!({"forge": null, "branch": branch, "prs": [],
                        "note": format!("cannot tell the forge of {url}; set forge = \"gh\" or \"glab\" in docket.toml")}))
                }
            }
        }
    };
    let prs = match forge {
        "gh" => gh(wt, &branch).await?,
        _ => glab(wt, &branch).await?,
    };
    Ok(json!({"forge": forge, "branch": branch, "prs": prs}))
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

fn host_of(url: &str) -> Option<String> {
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

/// `gh pr list` for a head branch, every state.
async fn gh(wt: &Path, branch: &str) -> Result<Vec<Value>> {
    let out = run(
        wt,
        "gh",
        &[
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "all",
            "--limit",
            "20",
            "--json",
            "number,title,state,url,isDraft,updatedAt,reviewDecision,statusCheckRollup",
        ],
    )
    .await?;
    let list: Vec<Value> = serde_json::from_str(&out).context("reading gh's output")?;
    Ok(list
        .iter()
        .map(|p| {
            json!({
                "number": p["number"],
                "title": p["title"],
                "url": p["url"],
                "state": p["state"].as_str().unwrap_or("").to_ascii_lowercase(),
                "draft": p["isDraft"].as_bool().unwrap_or(false),
                "updated": p["updatedAt"],
                "review": p["reviewDecision"].as_str().filter(|s| !s.is_empty()).map(str::to_ascii_lowercase),
                "checks": checks(&p["statusCheckRollup"]),
            })
        })
        .collect())
}

/// `pass`, `fail`, `pending`, or null when there are no checks.
fn checks(rollup: &Value) -> Value {
    let Some(items) = rollup.as_array().filter(|a| !a.is_empty()) else {
        return Value::Null;
    };
    let mut pending = false;
    for c in items {
        let conclusion = c["conclusion"].as_str().unwrap_or("");
        let state = c["state"].as_str().unwrap_or("");
        let status = c["status"].as_str().unwrap_or("");
        if matches!(
            conclusion,
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(state, "FAILURE" | "ERROR")
        {
            return json!("fail");
        }
        if (!status.is_empty() && status != "COMPLETED") || matches!(state, "PENDING" | "EXPECTED")
        {
            pending = true;
        }
    }
    json!(if pending { "pending" } else { "pass" })
}

/// `glab mr list` for a source branch, every state.
async fn glab(wt: &Path, branch: &str) -> Result<Vec<Value>> {
    let out = run(
        wt,
        "glab",
        &[
            "mr",
            "list",
            "--source-branch",
            branch,
            "--all",
            "--per-page",
            "20",
            "--output",
            "json",
        ],
    )
    .await?;
    let list: Vec<Value> = if out.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&out).context("reading glab's output")?
    };
    Ok(list
        .iter()
        .map(|m| {
            let state = match m["state"].as_str().unwrap_or("") {
                "opened" => "open",
                "locked" => "closed",
                s => s,
            };
            json!({
                "number": m["iid"],
                "title": m["title"],
                "url": m["web_url"],
                "state": state,
                "draft": m["draft"].as_bool().or(m["work_in_progress"].as_bool()).unwrap_or(false),
                "updated": m["updated_at"],
                "review": Value::Null,
                "checks": Value::Null,
            })
        })
        .collect())
}

/// `pr_ls`: the PRs of one workspace, or of every workspace; polled first with `refresh`.
pub async fn pr_ls(spaces: Vec<Space>, refresh: bool) -> Result<Value> {
    let mut out = Vec::new();
    for sp in spaces {
        let prs = if refresh {
            match poll(&sp).await {
                Ok(v) => v,
                Err(e) => json!({"error": format!("{e:#}")}),
            }
        } else {
            read(&sp)
        };
        out.push(json!({
            "project": sp.project,
            "workspace": sp.name,
            "checked": prs["checked"],
            "repos": prs["repos"],
            "error": prs["error"],
        }));
    }
    Ok(json!(out))
}

/// Every active workspace, for `dk pr ls` without a workspace.
pub fn all_workspaces() -> Vec<Space> {
    active_workspaces()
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
    /// `<host>/<path>`, reduced as repositories' origins are.
    pub fn repo(&self) -> String {
        reduce_path(&format!("{}/{}", self.host, self.path))
    }
}

/// Read a PR URL by its shape: `/pull/<number>` is GitHub, `/-/merge_requests/<number>` is GitLab.
pub fn pr_url(url: &str) -> Option<PrUrl> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.trim_end_matches('/');
    let (host, rest) = rest.split_once('/')?;
    let (forge, path, number) = if let Some((p, n)) = rest.rsplit_once("/-/merge_requests/") {
        ("glab", p, n)
    } else if let Some((p, n)) = rest.rsplit_once("/pull/") {
        ("gh", p, n)
    } else {
        return None;
    };
    if host.is_empty() || path.is_empty() || n_invalid(number) {
        return None;
    }
    Some(PrUrl {
        forge,
        host: host.to_string(),
        path: path.to_string(),
        number: number.parse().ok()?,
    })
}

fn n_invalid(n: &str) -> bool {
    n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit())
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

    #[test]
    fn pr_urls_and_remotes() {
        let u = pr_url("https://github.com/Acme/API/pull/12").unwrap();
        assert_eq!((u.forge, u.number), ("gh", 12));
        assert_eq!(u.repo(), "github.com/acme/api");
        let u = pr_url("https://gitlab.example.com/g/sub/app/-/merge_requests/3/").unwrap();
        assert_eq!((u.forge, u.number), ("glab", 3));
        assert_eq!(u.repo(), "gitlab.example.com/g/sub/app");
        assert!(pr_url("https://github.com/acme/api/issues/12").is_none());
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
        assert_eq!(checks(&json!([])), Value::Null);
        assert_eq!(
            checks(&json!([{"status": "COMPLETED", "conclusion": "SUCCESS"}])),
            json!("pass")
        );
        assert_eq!(
            checks(&json!([{"status": "IN_PROGRESS"}, {"state": "SUCCESS"}])),
            json!("pending")
        );
        assert_eq!(
            checks(&json!([{"status": "IN_PROGRESS"}, {"conclusion": "FAILURE"}])),
            json!("fail")
        );
    }
}
