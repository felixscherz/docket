//! Creating a goal's workspace (`dk new`), adding repositories to it (`dk add`),
//! and the git side of closing it (`dk done`).

use crate::git::{self, git};
use crate::project::{valid_slug, write_toml, Goal, GoalFile, GoalState, Project, RepoDir};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub struct NewGoal<'a> {
    pub slug: &'a str,
    pub text: &'a str,
    pub repos: &'a [String],
    pub source: Option<&'a str>,
}

/// What `dk new` or `dk add` made, so a failure can take it back.
#[derive(Default)]
struct Created {
    worktrees: Vec<(PathBuf, PathBuf, String)>, // (repo, worktree, branch)
}

/// Port offsets step by this much, so each goal has this many ports of its own.
pub const PORT_STEP: u32 = 100;

/// Held while a goal's offset is picked and its `goal.toml` written, so two goals never share one.
static CLAIM: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The smallest multiple of `PORT_STEP` that no goal folder holds.
pub fn next_port_offset(project: &Project) -> u32 {
    let held: Vec<u32> = project
        .goals()
        .iter()
        .filter_map(|g| g.file.port_offset)
        .collect();
    let mut o = PORT_STEP;
    while held.contains(&o) {
        o += PORT_STEP;
    }
    o
}

/// Create the goal folder, a worktree per repository, and `GOAL.md`.
/// All or nothing: on failure everything created is removed again.
pub fn create_goal(project: &Project, req: &NewGoal) -> Result<Goal> {
    valid_slug(req.slug)?;
    let dir = project.goal_dir(req.slug);
    let mut repos = Vec::new();
    for repo in req.repos {
        repos.push((repo.clone(), project.repo(repo)?));
    }

    let title = req.text.lines().next().unwrap_or("").trim();
    let title: String = title.chars().take(72).collect();
    let mut goal = {
        let _claim = CLAIM.lock().unwrap_or_else(|e| e.into_inner());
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
        let goal = Goal {
            dir: dir.clone(),
            file: GoalFile {
                slug: req.slug.to_string(),
                title,
                source: req.source.map(str::to_string),
                repos: req.repos.to_vec(),
                state: GoalState::Creating,
                created: crate::paths::now_rfc3339(),
                port_offset: Some(next_port_offset(project)),
            },
        };
        std::fs::create_dir_all(dir.join(".goal/sessions"))?;
        goal.save()?;
        goal
    };

    let mut created = Created::default();
    let result = (|| -> Result<()> {
        for (repo, rd) in &repos {
            add_worktree(project, repo, rd, req.slug, &dir, &mut created)?;
        }
        for (repo, _) in &repos {
            run_setup(project, &goal, repo)?;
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

/// Add worktrees of `repos` to an active goal, as `dk new` makes them, and list them in `goal.toml`.
/// All or nothing for these repositories: on failure their worktrees and branches are removed
/// and `goal.toml` is restored; the goal's other worktrees are never touched.
/// The caller holds the goal's lock, so nothing closes the goal or adds to it meanwhile.
pub fn add_repos(project: &Project, goal: &mut Goal, repos: &[String]) -> Result<()> {
    let slug = goal.file.slug.clone();
    if repos.is_empty() {
        bail!("name at least one repository to add");
    }
    if goal.file.state != GoalState::Active {
        bail!(
            "goal {slug} is {}, not active; repositories can only be added to an active goal",
            match goal.file.state {
                GoalState::Creating => "still being created (or its creation stopped partway)",
                GoalState::Closing => "being closed",
                GoalState::Active => "active",
            }
        );
    }
    let mut dirs = Vec::new();
    for (i, repo) in repos.iter().enumerate() {
        if repos[..i].contains(repo) {
            bail!("{repo}: named twice");
        }
        if goal.file.repos.contains(repo) {
            bail!("{repo}: already in goal {slug}");
        }
        let wt = goal.dir.join(repo);
        if wt.symlink_metadata().is_ok() {
            bail!("{repo}: {} already exists", wt.display());
        }
        dirs.push((repo.clone(), project.repo(repo)?));
    }

    // Listed before the worktrees exist, so `dk done` still finds them if this is killed partway.
    let before = goal.file.repos.clone();
    goal.file.repos.extend(repos.iter().cloned());
    goal.save()?;

    let mut created = Created::default();
    let result = (|| -> Result<()> {
        for (repo, rd) in &dirs {
            add_worktree(project, repo, rd, &slug, &goal.dir, &mut created)?;
        }
        for (repo, _) in &dirs {
            run_setup(project, goal, repo)?;
        }
        Ok(())
    })();

    if let Err(e) = result {
        let mut leftovers = remove_worktrees(&created);
        goal.file.repos = before;
        if let Err(se) = goal.save() {
            leftovers.push(format!(
                "{} still lists {} ({se:#})",
                goal.dir.join(".goal/goal.toml").display(),
                repos.join(", ")
            ));
        }
        let msg = if leftovers.is_empty() {
            format!("{e:#}\nNothing was added; the goal's other worktrees are unchanged.")
        } else {
            format!(
                "{e:#}\nRolling back failed; left behind:\n  {}",
                leftovers.join("\n  ")
            )
        };
        bail!(msg);
    }
    Ok(())
}

fn add_worktree(
    project: &Project,
    repo: &str,
    rd: &RepoDir,
    slug: &str,
    goal_dir: &Path,
    created: &mut Created,
) -> Result<()> {
    let rd_path = &rd.dir;
    git(rd_path, &["fetch", "origin"]).with_context(|| {
        format!("{repo}: fetching origin failed; not using a possibly stale local branch")
    })?;
    let base = match project.config.repos.get(repo).and_then(|o| o.base.clone()) {
        Some(b) => format!("origin/{b}"),
        None => {
            git(rd_path, &["remote", "set-head", "origin", "--auto"]).with_context(|| {
                format!("{repo}: asking the forge for its default branch failed")
            })?;
            git::origin_head(rd_path)
                .with_context(|| format!("{repo}: no refs/remotes/origin/HEAD"))?
        }
    };
    if git::branch_exists_local(rd_path, slug) {
        bail!("{repo}: branch {slug:?} already exists locally");
    }
    if git::branch_exists_remote(rd_path, slug) {
        bail!("{repo}: branch {slug:?} already exists on origin");
    }
    let wt = goal_dir.join(repo);
    let wt_s = wt.to_string_lossy().to_string();
    git(
        rd_path,
        &["worktree", "add", "--no-track", "-b", slug, &wt_s, &base],
    )?;
    created
        .worktrees
        .push((rd_path.clone(), wt.clone(), slug.to_string()));
    if !rd.bare {
        copy_worktreeinclude(rd_path, &wt)?;
    }
    apply_overlay(project, repo, &wt)?;
    Ok(())
}

/// Every file of `overlays/<repo>/` except its top-level `setup.sh`, as paths relative to the folder.
fn overlay_files(overlay: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(overlay.join(&rel))
            .with_context(|| format!("reading {}", overlay.join(&rel).display()))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let r = rel.join(e.file_name());
            let path = e.path();
            if path.is_dir() {
                stack.push(r);
            } else if path.is_file() && r != Path::new("setup.sh") {
                out.push(r);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Link or copy the repository's overlay files into a new worktree, and exclude them from git.
/// An overlay never replaces a file that is there.
pub fn apply_overlay(project: &Project, repo: &str, wt: &Path) -> Result<()> {
    let overlay = project.overlay_dir(repo);
    if !overlay.is_dir() {
        return Ok(());
    }
    let overlay = overlay.canonicalize()?;
    let mut excluded = Vec::new();
    for rel in overlay_files(&overlay)? {
        let src = overlay.join(&rel);
        let name = rel.to_string_lossy().to_string();
        let (dst_rel, copy) = match name.strip_suffix(".copy") {
            Some(stem) if !stem.is_empty() && !stem.ends_with('/') => (PathBuf::from(stem), true),
            _ => (rel.clone(), false),
        };
        let dst = wt.join(&dst_rel);
        if dst.symlink_metadata().is_ok() {
            bail!(
                "{repo}: overlay file {} would replace {}, which is already in the worktree; an overlay never replaces a file",
                src.display(),
                dst_rel.display()
            );
        }
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        if copy {
            std::fs::copy(&src, &dst)
                .with_context(|| format!("{repo}: copying {}", src.display()))?;
        } else {
            std::os::unix::fs::symlink(&src, &dst)
                .with_context(|| format!("{repo}: linking {}", src.display()))?;
        }
        excluded.push(format!("/{}", dst_rel.to_string_lossy()));
    }
    exclude(wt, &excluded).with_context(|| format!("{repo}: adding overlay files to info/exclude"))
}

/// Add each pattern to the repository's `info/exclude` unless it is there already.
fn exclude(wt: &Path, patterns: &[String]) -> Result<()> {
    if patterns.is_empty() {
        return Ok(());
    }
    let common = git(
        wt,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let path = Path::new(&common).join("info/exclude");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let have: Vec<&str> = text.lines().map(str::trim).collect();
    let new: Vec<&String> = patterns
        .iter()
        .filter(|p| !have.contains(&p.as_str()))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let mut out = text.clone();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !text.contains("# docket overlays") {
        out.push_str("# docket overlays\n");
    }
    for p in new {
        out.push_str(p);
        out.push('\n');
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(&path, out)?;
    Ok(())
}

/// Run `overlays/<repo>/setup.sh` in the goal's worktree of `repo`, if there is one.
fn run_setup(project: &Project, goal: &Goal, repo: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let script = project.overlay_dir(repo).join("setup.sh");
    if !script.is_file() {
        return Ok(());
    }
    let mode = std::fs::metadata(&script)?.permissions().mode();
    if mode & 0o111 == 0 {
        bail!(
            "{repo}: {} is not executable (chmod +x it)",
            script.display()
        );
    }
    let wt = goal.dir.join(repo);
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg("exec \"$0\" 2>&1")
        .arg(&script)
        .current_dir(&wt)
        .env("DOCKET_PROJECT_DIR", &project.root)
        .env("DOCKET_GOAL", &goal.file.slug)
        .env("DOCKET_GOAL_DIR", &goal.dir)
        .env("DOCKET_REPO", repo)
        .env(
            "DOCKET_PORT_OFFSET",
            goal.file.port_offset.unwrap_or(0).to_string(),
        )
        .stdin(std::process::Stdio::null())
        .output()
        .with_context(|| format!("{repo}: running {}", script.display()))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(20)..].join("\n    ");
        let code = out
            .status
            .code()
            .map(|c| format!("exit code {c}"))
            .unwrap_or_else(|| "a signal".into());
        bail!(
            "{repo}: {} failed with {code}{}",
            script.display(),
            if tail.is_empty() {
                String::new()
            } else {
                format!(":\n    {tail}")
            }
        );
    }
    Ok(())
}

/// How much a worktree changed since its base: tracked files, committed and not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

/// The change summary of the goal's worktree of `repo`, or None when its base cannot be resolved.
/// Never fetches.
pub fn changes(project: &Project, wt: &Path, repo: &str) -> Option<Changes> {
    let rd = project.repo_dir(repo);
    let base = match project.config.repos.get(repo).and_then(|o| o.base.clone()) {
        Some(b) => format!("origin/{b}"),
        None => git::origin_head(&rd).ok()?,
    };
    let mb = git(wt, &["merge-base", "HEAD", &base]).ok()?;
    let stat = git(wt, &["diff", "--shortstat", &mb]).ok()?;
    Some(parse_shortstat(&stat))
}

fn parse_shortstat(s: &str) -> Changes {
    let mut c = Changes {
        files: 0,
        added: 0,
        removed: 0,
    };
    for part in s.split(',') {
        let mut words = part.split_whitespace();
        let (Some(n), Some(what)) = (words.next(), words.next()) else {
            continue;
        };
        let n: u32 = n.parse().unwrap_or(0);
        if what.starts_with("file") {
            c.files = n;
        } else if what.starts_with("insertion") {
            c.added = n;
        } else if what.starts_with("deletion") {
            c.removed = n;
        }
    }
    c
}

/// The name `dk repo add` gives a repository cloned from `url`: its last path segment without `.git`.
pub fn repo_name_from_url(url: &str) -> Option<String> {
    let last = url
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()?
        .trim_end_matches(".git");
    (!last.is_empty()).then(|| last.to_string())
}

/// `dk repo add`: clone `url` bare into `repositories/<name>.git`, ready for goal worktrees.
/// On failure the clone is removed again.
pub fn add_repo(project: &Project, url: &str, name: Option<&str>) -> Result<PathBuf> {
    let name = match name {
        Some(n) => n.trim_end_matches(".git").to_string(),
        None => repo_name_from_url(url)
            .with_context(|| format!("cannot tell a repository name from {url:?}; give one"))?,
    };
    valid_slug(&name).map_err(|_| {
        anyhow::anyhow!("invalid repository name {name:?}: use letters, digits, '-', '_' and '.'")
    })?;
    let dirs = project.repos_dir();
    let bare = dirs.join(format!("{name}.git"));
    let checkout = dirs.join(&name);
    for p in [&bare, &checkout] {
        if p.symlink_metadata().is_ok() {
            bail!("repository {name:?} exists: {}", p.display());
        }
    }
    std::fs::create_dir_all(&dirs)?;
    let result = (|| -> Result<()> {
        let bare_s = bare.to_string_lossy().to_string();
        git(&dirs, &["clone", "--bare", "--quiet", url, &bare_s])?;
        git(
            &bare,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        )?;
        git(&bare, &["fetch", "--quiet", "origin", "--prune"])?;
        git(&bare, &["remote", "set-head", "origin", "--auto"])?;
        let heads = git(
            &bare,
            &["for-each-ref", "--format=%(refname)", "refs/heads/"],
        )?;
        for r in heads.lines().filter(|l| !l.is_empty()) {
            git(&bare, &["update-ref", "-d", r])?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&bare);
        if bare.exists() {
            bail!(
                "{e:#}\nRemoving {} failed; remove it by hand.",
                bare.display()
            );
        }
        bail!("{e:#}\nNothing was added.");
    }
    Ok(bare)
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
    let mut left = remove_worktrees(created);
    if std::fs::remove_dir_all(goal_dir).is_err() && goal_dir.exists() {
        left.push(format!("folder {}", goal_dir.display()));
    }
    left
}

/// Remove the worktrees and branches in `created`; return what could not be removed.
fn remove_worktrees(created: &Created) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_is_named_after_its_url() {
        for (url, name) in [
            ("git@github.com:acme/api.git", "api"),
            ("https://github.com/acme/web", "web"),
            ("https://gitlab.com/acme/tools/cli.git/", "cli"),
            ("/srv/git/lib.git", "lib"),
            ("git@host:solo.git", "solo"),
        ] {
            assert_eq!(repo_name_from_url(url).as_deref(), Some(name), "{url}");
        }
        assert_eq!(repo_name_from_url(".git"), None);
    }

    #[test]
    fn shortstat_is_parsed() {
        let c = parse_shortstat(" 3 files changed, 84 insertions(+), 12 deletions(-)");
        assert_eq!((c.files, c.added, c.removed), (3, 84, 12));
        let c = parse_shortstat(" 1 file changed, 1 deletion(-)");
        assert_eq!((c.files, c.added, c.removed), (1, 0, 1));
        assert_eq!(parse_shortstat("").files, 0);
    }
}
