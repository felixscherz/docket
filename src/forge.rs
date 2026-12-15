//! PR and CI state from the forge, through `gh` (GitHub) or `glab` (GitLab).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pr {
    pub number: u64,
    /// `open`, `merged`, or `closed`.
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub head_sha: String,
    /// `passing`, `failing`, `pending`, or `none`.
    #[serde(default = "none")]
    pub ci: String,
}

fn none() -> String {
    "none".into()
}

const TIMEOUT: Duration = Duration::from_secs(10);

/// The PR for `branch`, looked up from the worktree `dir`; `Ok(None)` when there is none.
pub async fn lookup(dir: &Path, branch: &str) -> Result<Option<Pr>> {
    if let Some(file) = std::env::var_os("DOCKET_FAKE_FORGE") {
        return fake(Path::new(&file), branch);
    }
    let url = run(dir, "git", &["remote", "get-url", "origin"])
        .await
        .unwrap_or_default();
    if url.contains("gitlab") {
        gitlab(dir, branch).await
    } else {
        github(dir, branch).await
    }
}

async fn run(dir: &Path, cmd: &str, args: &[&str]) -> Result<String> {
    let fut = Command::new(cmd)
        .args(args)
        .current_dir(dir)
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(TIMEOUT, fut)
        .await
        .with_context(|| format!("{cmd} timed out"))?
        .with_context(|| format!("running {cmd}"))?;
    if !out.status.success() {
        bail!(
            "{cmd} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn fake(file: &Path, branch: &str) -> Result<Option<Pr>> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|_| "{}".into());
    let map: std::collections::HashMap<String, serde_json::Value> = serde_json::from_str(&text)?;
    match map.get(branch) {
        None => Ok(None),
        Some(v) if v.get("error").is_some() => {
            bail!("{}", v["error"].as_str().unwrap_or("forge error"))
        }
        Some(v) => Ok(Some(serde_json::from_value(v.clone())?)),
    }
}

async fn github(dir: &Path, branch: &str) -> Result<Option<Pr>> {
    let out = match run(
        dir,
        "gh",
        &[
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "all",
            "--limit",
            "1",
            "--json",
            "number,state,url,headRefOid,statusCheckRollup",
        ],
    )
    .await
    {
        Ok(out) => out,
        // The remote is not on a forge docket knows: there is no PR to show.
        Err(e) if format!("{e:#}").contains("none of the git remotes") => return Ok(None),
        Err(e) => return Err(e),
    };
    let list: Vec<serde_json::Value> = serde_json::from_str(&out)?;
    let Some(pr) = list.into_iter().next() else {
        return Ok(None);
    };
    let checks = pr["statusCheckRollup"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut failing = false;
    let mut pending = false;
    for c in &checks {
        let concl = c["conclusion"]
            .as_str()
            .or(c["state"].as_str())
            .unwrap_or("")
            .to_uppercase();
        let status = c["status"].as_str().unwrap_or("COMPLETED").to_uppercase();
        if matches!(
            concl.as_str(),
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) {
            failing = true;
        } else if status != "COMPLETED" || matches!(concl.as_str(), "PENDING" | "EXPECTED" | "") {
            pending = true;
        }
    }
    let ci = if checks.is_empty() {
        "none"
    } else if failing {
        "failing"
    } else if pending {
        "pending"
    } else {
        "passing"
    };
    Ok(Some(Pr {
        number: pr["number"].as_u64().unwrap_or(0),
        state: pr["state"].as_str().unwrap_or("").to_lowercase(),
        url: pr["url"].as_str().unwrap_or("").into(),
        head_sha: pr["headRefOid"].as_str().unwrap_or("").into(),
        ci: ci.into(),
    }))
}

async fn gitlab(dir: &Path, branch: &str) -> Result<Option<Pr>> {
    let out = run(
        dir,
        "glab",
        &[
            "mr",
            "list",
            "--source-branch",
            branch,
            "--all",
            "--output",
            "json",
        ],
    )
    .await?;
    let list: Vec<serde_json::Value> = serde_json::from_str(&out)?;
    let Some(mr) = list.into_iter().next() else {
        return Ok(None);
    };
    let iid = mr["iid"].as_u64().unwrap_or(0);
    let view = run(
        dir,
        "glab",
        &["mr", "view", &iid.to_string(), "--output", "json"],
    )
    .await
    .ok();
    let view: serde_json::Value = view
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or(mr.clone());
    let pipeline = view["head_pipeline"]["status"]
        .as_str()
        .or(view["pipeline"]["status"].as_str())
        .unwrap_or("");
    let ci = match pipeline {
        "" => "none",
        "success" => "passing",
        "failed" | "canceled" => "failing",
        _ => "pending",
    };
    let state = match mr["state"].as_str().unwrap_or("") {
        "opened" => "open",
        s => s,
    };
    Ok(Some(Pr {
        number: iid,
        state: state.into(),
        url: mr["web_url"].as_str().unwrap_or("").into(),
        head_sha: view["sha"]
            .as_str()
            .or(mr["sha"].as_str())
            .unwrap_or("")
            .into(),
        ci: ci.into(),
    }))
}
