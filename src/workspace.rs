//! Creating a goal's workspace (`dk new`) and the git side of closing it (`dk done`).

use crate::git::{self, git};
use crate::project::{valid_slug, write_toml, Goal, GoalFile, GoalState, Project};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

pub struct NewGoal<'a> {
    pub slug: &'a str,
    pub text: &'a str,
    pub repos: &'a [String],
    pub source: Option<&'a str>,
}

/// What `dk new` made, so a failure can take it back.
#[derive(Default)]
struct Created {
    worktrees: Vec<(PathBuf, PathBuf, String)>, // (repo, worktree, branch)
}

/// Create the goal folder, a worktree per repository, and `GOAL.md`.
/// All or nothing: on failure everything created is removed again.
pub fn create_goal(project: &Project, req: &NewGoal) -> Result<Goal> {
    valid_slug(req.slug)?;
    let dir = project.goal_dir(req.slug);
    if dir.exists() {
        bail!("goal folder {} already exists", dir.display());
    }
    if project.archive_dir().join(req.slug).exists() {
        bail!(
            "a closed goal {:?} is in {}; choose another slug",
            req.slug,
            project.archive_dir().display()
        );
    }
    for repo in req.repos {
        let rd = project.repo_dir(repo);
        if !rd.join(".git").exists() {
            bail!("no repository {repo:?} at {}", rd.display());
        }
    }

    let title = req.text.lines().next().unwrap_or("").trim();
    let title: String = title.chars().take(72).collect();
    let mut goal = Goal {
        dir: dir.clone(),
        file: GoalFile {
            slug: req.slug.to_string(),
            title,
            source: req.source.map(str::to_string),
            repos: req.repos.to_vec(),
            state: GoalState::Creating,
            created: crate::paths::now_rfc3339(),
        },
    };
    std::fs::create_dir_all(dir.join(".goal/sessions"))?;
    goal.save()?;

    let mut created = Created::default();
    let result = (|| -> Result<()> {
        for repo in req.repos {
            add_worktree(project, repo, req.slug, &dir, &mut created)?;
        }
        std::fs::write(dir.join("GOAL.md"), format!("{}\n", req.text.trim_end()))?;
        goal.set_state(GoalState::Active)?;
        Ok(())
    })();

    if let Err(e) = result {
        let leftovers = rollback(&dir, &created);
        let mut msg = format!("{e:#}\nNothing was created.");
        if !leftovers.is_empty() {
            msg = format!(
                "{e:#}\nRolling back failed; left behind:\n  {}",
                leftovers.join("\n  ")
            );
        }
        bail!(msg);
    }
    Ok(goal)
}

fn add_worktree(
    project: &Project,
    repo: &str,
    slug: &str,
    goal_dir: &Path,
    created: &mut Created,
) -> Result<()> {
    let rd = project.repo_dir(repo);
    git(&rd, &["fetch", "origin"]).with_context(|| {
        format!("{repo}: fetching origin failed; not using a possibly stale local branch")
    })?;
    let base = match project.config.repos.get(repo).and_then(|o| o.base.clone()) {
        Some(b) => format!("origin/{b}"),
        None => {
            git(&rd, &["remote", "set-head", "origin", "--auto"]).with_context(|| {
                format!("{repo}: asking the forge for its default branch failed")
            })?;
            git::origin_head(&rd).with_context(|| format!("{repo}: no refs/remotes/origin/HEAD"))?
        }
    };
    if git::branch_exists_local(&rd, slug) {
        bail!("{repo}: branch {slug:?} already exists locally");
    }
    if git::branch_exists_remote(&rd, slug) {
        bail!("{repo}: branch {slug:?} already exists on origin");
    }
    let wt = goal_dir.join(repo);
    let wt_s = wt.to_string_lossy().to_string();
    git(
        &rd,
        &["worktree", "add", "--no-track", "-b", slug, &wt_s, &base],
    )?;
    created
        .worktrees
        .push((rd.clone(), wt.clone(), slug.to_string()));
    copy_worktreeinclude(&rd, &wt)?;
    Ok(())
}

/// Copy the files `.worktreeinclude` names that git ignores, from the repository into the worktree.
pub fn copy_worktreeinclude(repo: &Path, worktree: &Path) -> Result<Vec<String>> {
    let include = repo.join(".worktreeinclude");
    if !include.is_file() {
        return Ok(Vec::new());
    }
    let inc = include.to_string_lossy().to_string();
    let matches = git::git_stdin(
        repo,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            &format!("--exclude-from={inc}"),
        ],
        b"",
    )?;
    if matches.is_empty() {
        return Ok(Vec::new());
    }
    let ignored = git::git_stdin(repo, &["check-ignore", "-z", "--stdin"], &matches)?;
    let mut copied = Vec::new();
    for rel in ignored.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let rel = String::from_utf8_lossy(rel).to_string();
        let src = repo.join(&rel);
        let dst = worktree.join(&rel);
        if !src.is_file() || dst.exists() {
            continue;
        }
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(&src, &dst).with_context(|| format!("copying {rel}"))?;
        copied.push(rel);
    }
    Ok(copied)
}

/// Remove what `create_goal` made; return what could not be removed.
fn rollback(goal_dir: &Path, created: &Created) -> Vec<String> {
    let mut left = Vec::new();
    for (repo, wt, branch) in created.worktrees.iter().rev() {
        let wt_s = wt.to_string_lossy().to_string();
        if git(repo, &["worktree", "remove", "--force", &wt_s]).is_err() && wt.exists() {
            left.push(format!("worktree {}", wt.display()));
        }
        if git(repo, &["branch", "-D", branch]).is_err() && git::branch_exists_local(repo, branch) {
            left.push(format!("branch {branch} in {}", repo.display()));
        }
    }
    if std::fs::remove_dir_all(goal_dir).is_err() && goal_dir.exists() {
        left.push(format!("folder {}", goal_dir.display()));
    }
    left
}

/// One repository of a goal, as `dk done` sees it.
#[derive(Debug, Clone)]
pub struct RepoCheck {
    pub repo: String,
    pub repo_dir: PathBuf,
    pub worktree: PathBuf,
    pub branch: Option<String>,
    pub uncommitted: bool,
    pub unpushed: bool,
}

/// Check one worktree for work that closing would lose.
/// `merged_pr_head` is the head commit of the branch's merged PR, if the forge knows one.
pub fn check_repo(
    project: &Project,
    goal: &Goal,
    repo: &str,
    merged_pr_head: Option<&str>,
) -> RepoCheck {
    let repo_dir = project.repo_dir(repo);
    let worktree = goal.dir.join(repo);
    let branch = git::current_branch(&worktree);
    if !worktree.exists() {
        return RepoCheck {
            repo: repo.into(),
            repo_dir,
            worktree,
            branch,
            uncommitted: false,
            unpushed: false,
        };
    }
    let uncommitted = git(&worktree, &["status", "--porcelain"])
        .map(|s| !s.is_empty())
        .unwrap_or(true);
    let _ = git(&worktree, &["fetch", "origin", "--prune"]);
    let unpushed = match git::head(&worktree) {
        None => false,
        Some(head) => {
            let on_remote_branch = branch
                .as_ref()
                .map(|b| {
                    git::branch_exists_remote(&repo_dir, b)
                        && git::is_ancestor(&worktree, &head, &format!("origin/{b}"))
                })
                .unwrap_or(false);
            let is_merged_pr_head = merged_pr_head.map(|h| h == head).unwrap_or(false);
            let nothing_new = git::origin_head(&repo_dir)
                .map(|base| git::is_ancestor(&worktree, &head, &base))
                .unwrap_or(false);
            !(on_remote_branch || is_merged_pr_head || nothing_new)
        }
    };
    RepoCheck {
        repo: repo.into(),
        repo_dir,
        worktree,
        branch,
        uncommitted,
        unpushed,
    }
}

/// Remove a goal's worktrees and branches, archive its record, and remove its folder.
/// Each step can be repeated, so an interrupted close can be finished by running it again.
/// `delete_remote` lists branches whose PR is merged and may be deleted on the forge.
pub fn remove_goal(
    project: &Project,
    goal: &Goal,
    checks: &[RepoCheck],
    delete_remote: &[String],
    force: bool,
) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    for c in checks {
        if c.worktree.exists() {
            let wt = c.worktree.to_string_lossy().to_string();
            let mut args = vec!["worktree", "remove"];
            if force {
                args.push("--force");
            }
            args.push(&wt);
            git(&c.repo_dir, &args)?;
        }
        let _ = git(&c.repo_dir, &["worktree", "prune"]);
        let branch = c.branch.clone().unwrap_or_else(|| goal.file.slug.clone());
        if git::branch_exists_local(&c.repo_dir, &branch) {
            git(&c.repo_dir, &["branch", "-D", &branch])?;
            notes.push(format!("{}: deleted branch {branch}", c.repo));
        }
        if delete_remote.contains(&branch) && git::branch_exists_remote(&c.repo_dir, &branch) {
            let default = git::origin_head(&c.repo_dir).unwrap_or_default();
            if default != format!("origin/{branch}") {
                match git(&c.repo_dir, &["push", "origin", "--delete", &branch]) {
                    Ok(_) => notes.push(format!("{}: deleted origin/{branch}", c.repo)),
                    Err(e) => {
                        notes.push(format!("{}: could not delete origin/{branch}: {e}", c.repo))
                    }
                }
            }
        }
    }
    archive(project, goal)?;
    Ok(notes)
}

fn archive(project: &Project, goal: &Goal) -> Result<()> {
    let dest = project.archive_dir().join(&goal.file.slug);
    std::fs::create_dir_all(&dest)?;
    for name in ["GOAL.md", ".goal"] {
        let src = goal.dir.join(name);
        if src.exists() {
            let to = dest.join(name);
            if to.exists() {
                if to.is_dir() {
                    std::fs::remove_dir_all(&to)?;
                } else {
                    std::fs::remove_file(&to)?;
                }
            }
            std::fs::rename(&src, &to)?;
        }
    }
    let mut file = goal.file.clone();
    file.state = GoalState::Closing;
    let mut v = toml::Value::try_from(&file)?;
    if let Some(t) = v.as_table_mut() {
        t.insert("state".into(), toml::Value::String("done".into()));
        t.insert(
            "closed".into(),
            toml::Value::String(crate::paths::now_rfc3339()),
        );
    }
    write_toml(&dest.join(".goal/goal.toml"), &v)?;
    if goal.dir.exists() {
        std::fs::remove_dir_all(&goal.dir)?;
    }
    Ok(())
}

/// What `dk done` found: why it would refuse, and what it needs to remove the goal.
pub struct DonePlan {
    pub reasons: Vec<String>,
    pub checks: Vec<RepoCheck>,
    pub delete_remote: Vec<String>,
}

/// Check a goal before closing it: work that would be lost, open PRs, sessions still running.
pub fn done_plan(project: &Project, goal: &Goal, check: &crate::view::GoalView) -> DonePlan {
    let mut reasons = Vec::new();
    let mut checks = Vec::new();
    let mut delete_remote = Vec::new();
    for r in &goal.file.repos {
        let rv = check.repos.iter().find(|x| &x.repo == r);
        let pr = rv.and_then(|x| x.pr.clone());
        let merged_head = pr
            .as_ref()
            .filter(|p| p.state == "merged")
            .map(|p| p.head_sha.clone());
        let c = check_repo(project, goal, r, merged_head.as_deref());
        if c.uncommitted {
            reasons.push(format!(
                "{r}: uncommitted changes in {}",
                c.worktree.display()
            ));
        }
        if c.unpushed {
            reasons.push(format!(
                "{r}: commits on {} that are not pushed",
                c.branch.clone().unwrap_or_else(|| "HEAD".into())
            ));
        }
        if let Some(p) = &pr {
            if p.state == "open" {
                reasons.push(format!("{r}: PR #{} is open ({})", p.number, p.url));
            }
            if p.state == "merged" {
                if let Some(b) = &c.branch {
                    delete_remote.push(b.clone());
                }
            }
        }
        if let Some(e) = rv.and_then(|x| x.forge_error.clone()) {
            if pr.is_none() {
                reasons.push(format!(
                    "{r}: the forge did not answer, so open PRs could not be checked ({e})"
                ));
            }
        }
        checks.push(c);
    }
    for s in &check.sessions {
        if s.activity == "working" || s.activity == "waiting" {
            reasons.push(format!(
                "session {} ({}) is {}",
                s.handle, s.harness, s.activity
            ));
        } else if matches!(s.place.as_str(), "pane" | "terminal" | "background") {
            let at = s
                .pane
                .clone()
                .map(|p| format!("tmux pane {p}"))
                .unwrap_or_else(|| s.place.clone());
            reasons.push(format!(
                "session {} ({}) still runs in {at}",
                s.handle, s.harness
            ));
        }
    }
    DonePlan {
        reasons,
        checks,
        delete_remote,
    }
}
