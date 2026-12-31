//! Workspaces: creating, extending, listing and deleting them (docs/specs/projects.md). All of it runs in
//! `dk serve`.

use crate::config::{self, ProjectConfig};
use crate::events;
use crate::forge;
use crate::git::{self, fetch_origin, git, git_ok};
use crate::host::Host;
use crate::messages::Draft;
use crate::paths;
use crate::people::Asker;
use crate::protocol::RepoArg;
use crate::setup::{self, say, Out};
use crate::space::{self, lock, LockError, RepoState, Space, Wait, WorkspaceToml};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The smallest multiple of 100, from 100, that none of the project's workspaces holds.
fn port_offset(project: &Path) -> u32 {
    let held: Vec<u32> = space::project_folders(project)
        .iter()
        .filter_map(|f| f.record.as_ref().map(|w| w.port_offset))
        .collect();
    let mut o = 100;
    while held.contains(&o) {
        o += 100;
    }
    o
}

/// Does the clone have a remote `origin`?
async fn has_origin(clone: &Path) -> bool {
    git_ok(clone, &["remote", "get-url", "origin"]).await
}

/// A repository of a workspace being made.
#[derive(Clone, Debug)]
struct Plan {
    repo: String,
    clone: PathBuf,
    checkout: String,
    include: Vec<String>,
}

/// Step 5 for one repository: copy the ignored, untracked files its patterns select from the clone into the checkout.
async fn copy_included(
    project: &Path,
    pc: &config::ProjectConfig,
    dir: &Path,
    plan: &Plan,
) -> Result<()> {
    let clone = &plan.clone;
    let mut patterns = std::fs::read_to_string(clone.join(".worktreeinclude")).unwrap_or_default();
    if !patterns.is_empty() && !patterns.ends_with('\n') {
        patterns.push('\n');
    }
    for p in &plan.include {
        patterns.push_str(p);
        patterns.push('\n');
    }
    if patterns.trim().is_empty() {
        return Ok(());
    }
    let file = dir.join(format!(".docket/include-{}", plan.repo));
    std::fs::write(&file, &patterns)?;
    let from = format!("--exclude-from={}", file.display());
    let listed = async {
        let standard = git_z(
            clone,
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
            ],
        )
        .await?;
        let selected = git_z(clone, &["ls-files", "-z", "--others", "--ignored", &from]).await?;
        anyhow::Ok((standard, selected))
    }
    .await;
    let _ = std::fs::remove_file(&file);
    let (standard, selected) =
        listed.with_context(|| format!("listing the included files of {}", plan.repo))?;
    let standard: std::collections::HashSet<String> = standard.into_iter().collect();
    // Never copied: the project's .docket/ and workspace folders inside the clone.
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut skip = vec![
        canon(&project.join(".docket")),
        canon(&pc.workspaces_dir(project)),
    ];
    skip.extend(space::workspace_folders(project));
    let clone_c = canon(clone);
    let target = space::checkout_path(dir, &plan.checkout);
    for entry in selected {
        if entry.ends_with('/') || !standard.contains(&entry) {
            continue;
        }
        let src = clone_c.join(&entry);
        if skip.iter().any(|s| src.starts_with(s)) {
            continue;
        }
        let dst = target.join(&entry);
        if dst.symlink_metadata().is_ok() {
            bail!(
                "cannot copy {entry} into the checkout of {}: it exists there",
                plan.repo
            );
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let meta = src.symlink_metadata()?;
        if meta.file_type().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)
                .with_context(|| format!("copying {entry} of {}", plan.repo))?;
        } else {
            // std::fs::copy keeps the mode, and clones the file where the file system can.
            std::fs::copy(&src, &dst)
                .with_context(|| format!("copying {entry} of {}", plan.repo))?;
        }
    }
    Ok(())
}

/// `git` with `-z` output, split into entries.
async fn git_z(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = git::command(dir, args).output().await?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect())
}

/// Step 2: create the workspace folder and its record, holding the project's lock; the workspace's lock is held
/// when it returns.
async fn make_folder(
    project: &Path,
    pc: &ProjectConfig,
    slug: &str,
    plans: &[Plan],
    title: Option<String>,
    ref_: Option<String>,
    who: &Asker,
) -> Result<(Space, WorkspaceToml, space::Lock)> {
    let _plock = lock(&project.join(".docket/lock"), "the project").await?;
    let wdir = pc.workspaces_dir(project);
    std::fs::create_dir_all(&wdir).with_context(|| format!("creating {}", wdir.display()))?;
    let wdir = std::fs::canonicalize(&wdir)?;
    let listed = space::workspace_folders(project);
    if !listed.iter().any(|p| p == &wdir) {
        let mut text: String = listed
            .iter()
            .map(|p| format!("{}\n", p.display()))
            .collect();
        text.push_str(&format!("{}\n", wdir.display()));
        paths::write_atomic(&space::workspace_folders_file(project), &text)?;
    }
    if let Some(s) = space::project_workspaces(project)
        .into_iter()
        .find(|s| s.name == slug)
    {
        let folder = s.dir.parent().map(Path::to_path_buf).unwrap_or_default();
        bail!("workspace {slug} exists in {}", folder.display());
    }
    let dir = wdir.join(slug);
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("workspace {slug} exists in {}", wdir.display())
        }
        Err(e) => return Err(e.into()),
    }
    // A checkout at ".": git makes a worktree only in an empty folder, and .docket/ comes next.
    for p in plans.iter().filter(|p| p.checkout == ".") {
        let d = dir.display().to_string();
        if let Err(e) = git(
            &p.clone,
            &["worktree", "add", "-q", "--no-checkout", "--detach", &d],
        )
        .await
        {
            let _ = std::fs::remove_dir_all(&dir);
            let _ = git(&p.clone, &["worktree", "prune"]).await;
            return Err(e.context(format!("creating the checkout of {}", p.repo)));
        }
    }
    let space = space::workspace_at(&dir, project);
    let ws = WorkspaceToml {
        slug: slug.into(),
        title: title.unwrap_or_else(|| slug.to_string()),
        created_by: who.by.clone(),
        whom: who.whom.clone(),
        ref_,
        state: "creating".into(),
        id: crate::names::new_id(),
        ready: false,
        created: paths::now_rfc3339(),
        port_offset: port_offset(project),
        project: project.to_path_buf(),
        repos: plans
            .iter()
            .map(|p| {
                (
                    p.repo.clone(),
                    RepoState {
                        clone: p.clone.clone(),
                        checkout: p.checkout.clone(),
                        ..Default::default()
                    },
                )
            })
            .collect(),
    };
    let made = (|| -> Result<()> {
        space::write_workspace(&dir, &ws)?;
        Ok(())
    })();
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    let wl = lock(&space.lock_path(), "the workspace").await?;
    // As after every lock: the record must still be this workspace's.
    if space.workspace_toml().map(|w| w.id).ok().as_deref() != Some(ws.id.as_str()) {
        bail!("workspace {slug} was deleted while it was being created");
    }
    Ok((space, ws, wl))
}

/// The base branch of a repository: asked, else the repository's `base`, else the remote's default branch (or,
/// without `origin`, the branch the clone has checked out).
async fn find_base(
    clone: &Path,
    repo: &str,
    asked: Option<&str>,
    configured: Option<&str>,
    origin: bool,
) -> Result<Option<String>> {
    if let Some(b) = asked.or(configured) {
        return Ok(Some(b.to_string()));
    }
    if !origin {
        return match git(clone, &["symbolic-ref", "--short", "-q", "HEAD"]).await {
            Ok(b) if !b.is_empty() => Ok(Some(b)),
            _ => bail!("{repo}'s clone has no branch checked out; name one with --base"),
        };
    }
    if let Ok(out) = git::origin_head(clone).await {
        for l in out.lines() {
            if let Some(rest) = l.strip_prefix("ref: refs/heads/") {
                if let Some(b) = rest.split_whitespace().next() {
                    return Ok(Some(b.to_string()));
                }
            }
        }
    }
    match git(clone, &["symbolic-ref", "refs/remotes/origin/HEAD"]).await {
        Ok(h) => Ok(Some(
            h.trim_start_matches("refs/remotes/origin/").to_string(),
        )),
        Err(_) => Ok(None),
    }
}

/// Does `name` pass `git check-ref-format --branch`?
pub async fn valid_branch(name: &str) -> bool {
    !name.is_empty() && git_ok(Path::new("/"), &["check-ref-format", "--branch", name]).await
}

/// The worktree of `clone` (the clone itself included) that has `branch` checked out.
async fn worktree_with(clone: &Path, branch: &str) -> Option<String> {
    let list = git(clone, &["worktree", "list", "--porcelain"])
        .await
        .ok()?;
    let want = format!("branch refs/heads/{branch}");
    let mut path = None;
    for l in list.lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            path = Some(p.to_string());
        } else if l == want {
            return path;
        }
    }
    None
}

async fn ref_exists(clone: &Path, r: &str) -> bool {
    git_ok(clone, &["show-ref", "--verify", "-q", r]).await
}

async fn commit_of(clone: &Path, r: &str) -> Option<String> {
    git(
        clone,
        &["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")],
    )
    .await
    .ok()
}

/// Make the checkout of `branch` at `path`: a new worktree, or for a checkout at "." the one step 2 made, filled
/// around `.docket/`, which the clone's `info/exclude` keeps out of `git status`.
async fn add_worktree(clone: &Path, path: &Path, checkout: &str, branch: &str) -> Result<()> {
    if checkout == "." {
        let exclude = crate::project::info_exclude(clone).await?;
        crate::project::add_line(&exclude, "/.docket/")?;
        git(path, &["checkout", "-q", branch]).await?;
        git(path, &["reset", "-q", "--hard"]).await?;
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let path_s = path.display().to_string();
    git(clone, &["worktree", "add", "-q", &path_s, branch]).await?;
    Ok(())
}

/// How a repository's branch is chosen in step 4.
pub struct BranchPlan<'a> {
    /// An existing branch, or `None` for a new one.
    pub existing: Option<&'a str>,
    /// The new branch's name (`--new-branch`, else the slug).
    pub new_name: &'a str,
    /// `--base`.
    pub base: Option<&'a str>,
    /// For `--pr`: a diverged local branch is refused.
    pub pr: bool,
}

/// Step 4 for one repository: base, branch, record, checkout.
async fn make_checkout(
    dir: &Path,
    ws: &mut WorkspaceToml,
    plan: &Plan,
    how: &BranchPlan<'_>,
    out: &Out,
) -> Result<()> {
    let repo = &plan.repo;
    let clone = &plan.clone;
    let origin = has_origin(clone).await;
    let pc_base = config::load_project(&ws.project)
        .ok()
        .and_then(|pc| pc.repos.get(repo).and_then(|r| r.base.clone()));
    let path = space::checkout_path(dir, &plan.checkout);
    let record = |ws: &mut WorkspaceToml, branch: &str, created: bool, base: &str| {
        let r = ws.repos.entry(repo.clone()).or_default();
        r.branch = branch.to_string();
        r.branch_created = created;
        r.base = base.to_string();
    };
    let base_commit;
    if let Some(branch) = how.existing {
        if !valid_branch(branch).await {
            bail!("no branch {branch} in {repo}");
        }
        if let Some(wt) = worktree_with(clone, branch).await {
            bail!("branch {branch} is checked out in {wt}");
        }
        let local_ref = format!("refs/heads/{branch}");
        let remote_ref = format!("refs/remotes/origin/{branch}");
        let local = ref_exists(clone, &local_ref).await;
        let remote = origin && ref_exists(clone, &remote_ref).await;
        // The base only records; not finding it does not fail creation.
        let base = find_base(clone, repo, how.base, pc_base.as_deref(), origin)
            .await
            .ok()
            .flatten();
        let start = base.as_ref().map(|b| {
            if origin {
                format!("origin/{b}")
            } else {
                b.clone()
            }
        });
        let base_found = match &start {
            Some(s) => commit_of(clone, s).await.is_some(),
            None => false,
        };
        let base = if base_found {
            base.unwrap_or_default()
        } else {
            String::new()
        };
        if local {
            if remote {
                let l = commit_of(clone, &local_ref).await.unwrap_or_default();
                let r = commit_of(clone, &remote_ref).await.unwrap_or_default();
                if l != r {
                    if git_ok(clone, &["merge-base", "--is-ancestor", &l, &r]).await {
                        git(clone, &["update-ref", &local_ref, &r, &l])
                            .await
                            .with_context(|| format!("fast-forwarding {branch} in {repo}"))?;
                    } else if !git_ok(clone, &["merge-base", "--is-ancestor", &r, &l]).await {
                        if how.pr {
                            bail!("branch {branch} in {repo} has diverged from origin/{branch}");
                        }
                        say(
                            out,
                            format!(
                                "warning: {branch} in {repo} has diverged from origin/{branch}; using the local branch"
                            ),
                        );
                    }
                }
            }
            record(ws, branch, false, &base);
            space::write_workspace(dir, ws)?;
        } else if remote {
            record(ws, branch, true, &base);
            space::write_workspace(dir, ws)?;
            git(
                clone,
                &["branch", "--track", branch, &format!("origin/{branch}")],
            )
            .await
            .with_context(|| format!("creating branch {branch} in {repo}"))?;
        } else {
            bail!("no branch {branch} in {repo}");
        }
        add_worktree(clone, &path, &plan.checkout, branch)
            .await
            .with_context(|| format!("creating the checkout of {repo}"))?;
        base_commit = match (base_found, &start) {
            (true, Some(s)) => git(clone, &["merge-base", branch, s])
                .await
                .unwrap_or_default(),
            _ => String::new(),
        };
    } else {
        let branch = how.new_name;
        let base = find_base(clone, repo, how.base, pc_base.as_deref(), origin).await?;
        let exists = ref_exists(clone, &format!("refs/heads/{branch}")).await
            || (origin && ref_exists(clone, &format!("refs/remotes/origin/{branch}")).await);
        if exists {
            bail!("branch {branch} exists in {repo}; use --repo {repo}={branch} or another slug");
        }
        let Some(base) = base else {
            bail!(
                "no base branch of {repo}: the remote has no default branch; name one with --base"
            );
        };
        let start = if origin {
            format!("origin/{base}")
        } else {
            base.clone()
        };
        let Some(commit) = commit_of(clone, &start).await else {
            bail!("no base branch {base} in {repo}");
        };
        record(ws, branch, true, &base);
        space::write_workspace(dir, ws)?;
        git(clone, &["branch", "--no-track", branch, &commit])
            .await
            .with_context(|| format!("creating branch {branch} in {repo}"))?;
        add_worktree(clone, &path, &plan.checkout, branch)
            .await
            .with_context(|| format!("creating the checkout of {repo}"))?;
        base_commit = commit;
    }
    ws.repos.entry(repo.clone()).or_default().base_commit = base_commit;
    space::write_workspace(dir, ws)?;
    Ok(())
}

/// What `dk ws new` asks for.
#[derive(Clone, Debug, Default)]
pub struct NewArgs {
    pub slug: Option<String>,
    pub repos: Vec<RepoArg>,
    pub branch: Option<String>,
    pub pr: Option<String>,
    pub new_branch: Option<String>,
    pub base: Option<String>,
    pub title: Option<String>,
    pub ref_: Option<String>,
    pub no_wait: bool,
}

/// Take a workspace's lock again and check it is still the same workspace (its `id`); `None` when it was deleted.
async fn relock(
    space: &Space,
    id: &str,
    wait: Wait,
) -> Result<Option<(space::Lock, WorkspaceToml)>> {
    let l = match space::lock_with(&space.lock_path(), false, wait).await {
        Ok(l) => l,
        Err(LockError::Missing) => return Ok(None),
        Err(LockError::Held) => bail!("workspace {} is being changed", space.name),
        Err(LockError::Other(e)) => return Err(e),
    };
    match space.workspace_toml() {
        Ok(w) if w.id == id => Ok(Some((l, w))),
        _ => Ok(None),
    }
}

/// Emit a workspace event with the caller as `data.by` (or `null`).
fn emit(event: &str, space: &Space, by: Option<&str>, extra: Value) {
    let mut data = json!({"by": by});
    if let (Some(d), Some(x)) = (data.as_object_mut(), extra.as_object()) {
        for (k, v) in x {
            d.insert(k.clone(), v.clone());
        }
    }
    events::emit(event, Some(space), None, data);
}

/// Make a workspace `active`: `workspace.setup_done` when setup ran, `workspace.created` the first time.
fn activate(space: &Space, ws: &mut WorkspaceToml, setup_ran: bool, caller: &str) -> Result<()> {
    let first = !ws.ready;
    ws.state = "active".into();
    ws.ready = true;
    space::write_workspace(&space.dir, ws)?;
    if setup_ran {
        emit("workspace.setup_done", space, Some(caller), json!({}));
    }
    if first {
        emit("workspace.created", space, Some(caller), json!({}));
        crate::prs::stirred(space);
    }
    Ok(())
}

/// Steps 6 and 7 of creation, also for `dk ws add` and `dk ws setup`: the caller holds the workspace's lock.
/// Returns `done` on success, or `no_wait_msg` once setup started when `no_wait`.
#[allow(clippy::too_many_arguments)]
async fn setup_then_activate(
    space: Space,
    mut ws: WorkspaceToml,
    lock: space::Lock,
    command: Option<String>,
    caller: String,
    out: Out,
    no_wait: bool,
    done: Value,
    no_wait_msg: String,
) -> Result<Value> {
    let Some(command) = command else {
        activate(&space, &mut ws, false, &caller)?;
        drop(lock);
        return Ok(if no_wait { json!(no_wait_msg) } else { done });
    };
    ws.state = "setting_up".into();
    space::write_workspace(&space.dir, &ws)?;
    emit("workspace.setup_started", &space, Some(&caller), json!({}));
    let running = match setup::start(&space, &ws, &command) {
        Ok(r) => r,
        Err(e) => {
            ws.state = "setup_failed".into();
            space::write_workspace(&space.dir, &ws)?;
            emit(
                "workspace.setup_failed",
                &space,
                Some(&caller),
                json!({"reason": format!("{e:#}")}),
            );
            return Err(e);
        }
    };
    drop(lock);
    let id = ws.id.clone();
    let finish = async move {
        let result = running.wait(out).await;
        let slug = space.name.clone();
        // A dk serve stopping on request ended this setup: the state is left for its next start's sweep.
        if setup::stopping() {
            return Err(anyhow!("dk serve stopped during setup of {slug}"));
        }
        // For tests only: hold here while the file exists, so a deletion and a new creation can come between.
        if let Some(gate) = std::env::var_os("DOCKET_TEST_SETUP_END_GATE") {
            while Path::new(&gate).exists() {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        let deleted = || anyhow!("workspace {slug} was deleted during setup");
        let Some((lock, mut ws)) = relock(&space, &id, Wait::Forever).await? else {
            return Err(deleted());
        };
        if ws.state != "setting_up" {
            return Err(deleted());
        }
        match result {
            Ok(()) => {
                activate(&space, &mut ws, true, &caller)?;
                drop(lock);
                Ok(done)
            }
            Err(e) => {
                ws.state = "setup_failed".into();
                space::write_workspace(&space.dir, &ws)?;
                emit(
                    "workspace.setup_failed",
                    &space,
                    Some(&caller),
                    json!({"reason": format!("{e:#}")}),
                );
                drop(lock);
                let tail = setup::tail(&space.dir, 20).join("\n");
                Err(anyhow!(
                    "{e:#}\n{tail}\nsetup failed; fix it and run dk ws setup {slug}, or dk ws rm {slug}"
                ))
            }
        }
    };
    if no_wait {
        let label = format!("setup of {}", ws.slug);
        tokio::spawn(async move {
            if let Err(e) = finish.await {
                paths::log(&format!("{label}: {e:#}"));
            }
        });
        Ok(json!(no_wait_msg))
    } else {
        finish.await
    }
}

/// `dk ws new`.
/// A project's repositories whose origin is `<host>/<path>`.
pub async fn repos_at(project: &Path, pc: &config::ProjectConfig, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for name in pc.repos.keys() {
        // A clone's own origin, else the url docket.toml gives.
        let origin = match raw_origin(&pc.repo_path(project, name)).await {
            Some(o) => Some(o),
            None => pc.repos[name].url.clone(),
        };
        if origin.and_then(|o| forge::reduce_remote(&o)).as_deref() == Some(key) {
            out.push(name.clone());
        }
    }
    out
}

pub async fn ws_new(project: &Path, args: NewArgs, who: &Asker, out: Out) -> Result<Value> {
    let caller = who.by.as_str();
    // Step 1: refuse, making nothing.
    for r in &args.repos {
        if r.repo.is_empty() || r.branch.as_deref() == Some("") {
            bail!("--repo takes <repo> or <repo>=<branch>");
        }
    }
    if let Some(slug) = &args.slug {
        if crate::names::check_name("workspace slug", slug).is_err() {
            bail!("{slug} is not a valid slug");
        }
    } else if args.pr.is_none() {
        bail!("a slug is needed");
    }
    let pc = config::load_project(project)?;
    if pc.repos.is_empty() {
        bail!(
            "{} names no repositories; add one with dk repo add",
            project.display()
        );
    }
    if args.branch.is_some() && (pc.repos.len() > 1 || !args.repos.is_empty() || args.pr.is_some())
    {
        bail!("--branch is for a project with one repository; use --repo <repo>=<branch>");
    }
    // (repository, existing branch)
    let mut wanted: Vec<(String, Option<String>)> = Vec::new();
    let mut from_pr = None;
    let mut repo_args = args.repos.clone();
    if let Some(url) = &args.pr {
        let u = forge::pr_url(url).ok_or_else(|| anyhow!("cannot read {url}: not a PR URL"))?;
        let key = u.repo();
        let mut matches = repos_at(project, &pc, &key).await;
        let repo = match matches.len() {
            0 => bail!("no repository of {} is {key}", project.display()),
            1 => matches.remove(0),
            _ => {
                // Several repositories share the remote: the one named with a bare --repo is the PR's.
                let named: Vec<usize> = repo_args
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.branch.is_none() && matches.contains(&r.repo))
                    .map(|(i, _)| i)
                    .collect();
                if named.len() != 1 {
                    bail!("{key} is {}; name one with --repo", matches.join(" and "));
                }
                repo_args.remove(named[0]).repo
            }
        };
        let set = pc.repos[&repo].forge.clone().or(pc.forge.clone());
        if let Some(f) = set.filter(|f| f != u.forge) {
            bail!("cannot read {url}: {repo}'s forge is {f}");
        }
        let pr = forge::read_pr(project, &u.url(), &u)
            .await
            .map_err(|e| anyhow!("cannot read {url}: {e:#}"))?;
        if pr.fork {
            bail!("PRs from forks are not supported");
        }
        from_pr = Some((u.url(), repo.clone(), pr.number, pr.head.clone()));
        wanted.push((repo, Some(pr.head)));
    }
    for r in &repo_args {
        wanted.push((r.repo.clone(), r.branch.clone()));
    }
    if let Some(b) = &args.branch {
        let only = pc.repos.keys().next().cloned().unwrap_or_default();
        wanted.push((only, Some(b.clone())));
    }
    for (i, (r, _)) in wanted.iter().enumerate() {
        if wanted[..i].iter().any(|(o, _)| o == r) {
            bail!("{r} named more than once");
        }
    }
    for (r, _) in &wanted {
        if !pc.repos.contains_key(r) {
            bail!("no repository {r} in {}", project.display());
        }
    }
    if wanted.is_empty() {
        if pc.repos.len() == 1 {
            wanted.push((pc.repos.keys().next().cloned().unwrap_or_default(), None));
        } else {
            bail!("name the repositories with --repo");
        }
    }
    if let Some(n) = &args.new_branch {
        if wanted.iter().all(|(_, b)| b.is_some()) {
            bail!("--new-branch needs a repository with a new branch");
        }
        if !valid_branch(n).await {
            bail!("{n} is not a valid branch name");
        }
    }
    let mut plans = Vec::new();
    for (r, _) in &wanted {
        if !pc.is_cloned(project, r) {
            bail!("{r} is not cloned; run dk repo clone {r}");
        }
        plans.push(Plan {
            repo: r.clone(),
            clone: pc.repo_path(project, r),
            checkout: pc.checkout(r),
            include: pc.repos[r].include.clone(),
        });
    }
    let slug = match (&args.slug, &from_pr) {
        (Some(s), _) => s.clone(),
        (None, Some((_, _, n, _))) => format!("pr-{n}"),
        (None, None) => bail!("a slug is needed"),
    };
    let new_name = args.new_branch.clone().unwrap_or_else(|| slug.clone());
    // Step 2.
    let (space, mut ws, ws_lock) = make_folder(
        project,
        &pc,
        &slug,
        &plans,
        args.title.clone(),
        args.ref_.clone(),
        who,
    )
    .await?;
    let dir = space.dir.clone();
    let result: Result<()> = async {
        if let Some((url, repo, number, head)) = &from_pr {
            crate::prs::created_from(&space, url, repo, *number, head)?;
        }
        // Step 3.
        for p in &plans {
            if has_origin(&p.clone).await {
                fetch_origin(&p.clone, &p.repo).await?;
            }
        }
        // Step 4.
        for p in &plans {
            let _ = git(&p.clone, &["worktree", "prune"]).await;
        }
        for (p, (_, existing)) in plans.iter().zip(&wanted) {
            let how = BranchPlan {
                existing: existing.as_deref(),
                new_name: &new_name,
                base: args.base.as_deref(),
                pr: args.pr.is_some() && p.repo == wanted[0].0,
            };
            make_checkout(&dir, &mut ws, p, &how, &out).await?;
        }
        // Step 5.
        for p in &plans {
            copy_included(project, &pc, &dir, p).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        events::emit(
            "workspace.error",
            Some(&space),
            None,
            json!({"by": caller, "reason": format!("{e:#}")}),
        );
        let (mut left, kept) = remove_checkouts(&dir, &ws, Removal::Rollback).await;
        // The folder is docket's, made in this run; it goes once nothing in it is left behind.
        let removed = left.is_empty()
            && (!dir.exists() || std::fs::remove_dir_all(&dir).is_ok() || !dir.exists());
        if !removed {
            left.push(dir.display().to_string());
        }
        drop(ws_lock);
        return Err(rollback_error(e, left, kept));
    }
    // Steps 6 and 7.
    let no_wait_msg = if pc.setup.is_some() {
        format!("created {slug}; setup runs in dk serve, dk ws ls shows its state")
    } else {
        format!("created {slug}")
    };
    let done = json!({"slug": slug, "dir": dir, "port_offset": ws.port_offset});
    setup_then_activate(
        space,
        ws,
        ws_lock,
        pc.setup.clone(),
        caller.to_string(),
        out,
        args.no_wait,
        done,
        no_wait_msg,
    )
    .await
}

/// `dk ws add`.
pub async fn ws_add(
    project: &Path,
    slug: &str,
    repos: &[RepoArg],
    no_wait: bool,
    caller: &str,
    out: Out,
) -> Result<Value> {
    for r in repos {
        if r.repo.is_empty() || r.branch.as_deref() == Some("") {
            bail!("--repo takes <repo> or <repo>=<branch>");
        }
    }
    let branches: Vec<Option<String>> = repos.iter().map(|r| r.branch.clone()).collect();
    let repos: Vec<String> = repos.iter().map(|r| r.repo.clone()).collect();
    let pc = config::load_project(project)?;
    let space = space::find_workspace(project, slug)?;
    let id = space.workspace_toml()?.id;
    let Some((lock, before)) = relock(&space, &id, Wait::Never).await? else {
        bail!("no workspace {slug} in {}", project.display());
    };
    if before.state == "setting_up" {
        bail!("setup is running in {slug}");
    }
    if before.state != "active" && before.state != "setup_failed" {
        bail!("workspace {slug} is {}", before.state);
    }
    let mut plans = Vec::new();
    for (i, r) in repos.iter().enumerate() {
        if before.repos.contains_key(r) {
            bail!("{r} is already in {slug}");
        }
        if repos[..i].contains(r) {
            bail!("{r} named more than once");
        }
        if !pc.repos.contains_key(r) {
            bail!("no repository {r} in {}", project.display());
        }
        if !pc.is_cloned(project, r) {
            bail!("{r} is not cloned; run dk repo clone {r}");
        }
        plans.push(Plan {
            repo: r.clone(),
            clone: pc.repo_path(project, r),
            checkout: pc.checkout(r),
            include: pc.repos[r].include.clone(),
        });
    }
    // A checkout path must be allowed beside those the workspace has, as docket.toml's rules say.
    let mut taken: Vec<(String, String)> = before
        .repos
        .iter()
        .map(|(r, st)| (r.clone(), st.checkout.clone()))
        .collect();
    for p in &plans {
        if let Some((other, _)) = taken.iter().find(|(_, c)| checkouts_clash(c, &p.checkout)) {
            bail!(
                "checkout path {} of {} is not allowed beside {other}",
                p.checkout,
                p.repo
            );
        }
        taken.push((p.repo.clone(), p.checkout.clone()));
        // A path that exists is taken: what is there is not docket's to make into a checkout, or to remove.
        let path = space::checkout_path(&space.dir, &p.checkout);
        if path.symlink_metadata().is_ok() {
            bail!(
                "checkout path {} of {} is taken: {} exists",
                p.checkout,
                p.repo,
                path.display()
            );
        }
    }
    let mut ws = before.clone();
    for p in &plans {
        ws.repos.insert(
            p.repo.clone(),
            RepoState {
                clone: p.clone.clone(),
                checkout: p.checkout.clone(),
                ..Default::default()
            },
        );
    }
    space::write_workspace(&space.dir, &ws)?;
    let result: Result<()> = async {
        for p in &plans {
            if has_origin(&p.clone).await {
                fetch_origin(&p.clone, &p.repo).await?;
            }
        }
        for p in &plans {
            let _ = git(&p.clone, &["worktree", "prune"]).await;
        }
        for (p, existing) in plans.iter().zip(&branches) {
            let how = BranchPlan {
                existing: existing.as_deref(),
                new_name: slug,
                base: None,
                pr: false,
            };
            make_checkout(&space.dir, &mut ws, p, &how, &out).await?;
        }
        for p in &plans {
            copy_included(project, &pc, &space.dir, p).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let mut added = ws.clone();
        added
            .repos
            .retain(|k, _| plans.iter().any(|p| &p.repo == k));
        let (left, kept) = remove_checkouts(&space.dir, &added, Removal::Rollback).await;
        space::write_workspace(&space.dir, &before)?;
        return Err(rollback_error(e, left, kept));
    }
    let list = repos.join(", ");
    let no_wait_msg = if pc.setup.is_some() {
        format!("added {list} to {slug}; setup runs in dk serve, dk ws ls shows its state")
    } else {
        format!("added {list} to {slug}")
    };
    let done = json!(format!("added {list} to {slug}"));
    if pc.setup.is_none() {
        // Step 7 without setup: active, and workspace.created when it never was.
        activate(&space, &mut ws, false, caller)?;
        drop(lock);
        return Ok(if no_wait { json!(no_wait_msg) } else { done });
    }
    setup_then_activate(
        space,
        ws,
        lock,
        pc.setup.clone(),
        caller.to_string(),
        out,
        no_wait,
        done,
        no_wait_msg,
    )
    .await
}

/// `dk ws setup`.
pub async fn ws_setup(
    project: &Path,
    slug: &str,
    no_wait: bool,
    caller: &str,
    out: Out,
) -> Result<Value> {
    let space = space::find_workspace(project, slug)?;
    let id = space.workspace_toml()?.id;
    let Some((lock, ws)) = relock(&space, &id, Wait::Never).await? else {
        bail!("no workspace {slug} in {}", project.display());
    };
    if ws.state == "setting_up" {
        bail!("setup is running in {slug}");
    }
    if ws.state != "active" && ws.state != "setup_failed" {
        bail!("workspace {slug} is {}", ws.state);
    }
    let pc = config::load_project(project)?;
    let Some(command) = pc.setup.clone() else {
        bail!("{} has no setup command", project.display());
    };
    setup_then_activate(
        space,
        ws,
        lock,
        Some(command),
        caller.to_string(),
        out,
        no_wait,
        json!(format!("set up {slug}")),
        "setup runs in dk serve, dk ws ls shows its state".into(),
    )
    .await
}

/// `dk ws show`: the folder, the record and the end of `setup.log`.
pub fn ws_show(space: &Space) -> Result<Value> {
    let ws = space.workspace_toml()?;
    Ok(json!({
        "slug": ws.slug,
        "dir": space.dir,
        "record": ws,
        "setup_log": setup::tail(&space.dir, 20),
    }))
}

/// When `dk serve` starts: end the setups an earlier `dk serve` left running, and fail the workspaces that were
/// `setting_up`.
pub async fn sweep_setups() {
    let Ok(cfg) = config::load_user() else {
        return;
    };
    for p in crate::inventory::projects(&cfg) {
        for f in space::project_folders(&p.path) {
            if f.space.dir.join(".docket/setup.pid").exists() {
                setup::end_recorded(&f.space.dir).await;
            }
            if let Some(mut ws) = f.record {
                if ws.state == "setting_up" {
                    ws.state = "setup_failed".into();
                    if space::write_workspace(&f.space.dir, &ws).is_ok() {
                        emit(
                            "workspace.setup_failed",
                            &f.space,
                            None,
                            json!({"reason": "dk serve stopped during setup"}),
                        );
                    }
                }
            }
        }
    }
}

/// `dk ws ls`: one project, or every project grouped.
pub fn ws_ls(projects: &[PathBuf], whom: Option<&str>) -> Value {
    let mut out = Vec::new();
    for p in projects {
        let mut list = Vec::new();
        for f in space::project_folders(p) {
            match f.record {
                Some(w) if whom.is_some() && w.whom.as_deref() != whom => {}
                None if whom.is_some() => {}
                Some(w) => {
                    let sessions = f
                        .space
                        .records()
                        .iter()
                        .filter(|r| r.state != "ended")
                        .count();
                    list.push(json!({
                        "slug": w.slug, "title": w.title, "state": w.state, "dir": f.space.dir,
                        "created_by": w.created_by, "for": w.whom, "repos": w.repos.keys().collect::<Vec<_>>(),
                        "port_offset": w.port_offset, "sessions": sessions,
                    }));
                }
                None => list
                    .push(json!({"slug": f.space.name, "dir": f.space.dir, "state": "unreadable"})),
            }
        }
        let mut entry = json!({"project": p, "workspaces": list});
        if let Err(e) = config::load_project(p) {
            entry["unreadable"] = json!(format!("{e:#}"));
        }
        out.push(entry);
    }
    json!(out)
}

/// Remove a workspace's checkouts as "Removing checkouts" says, the one at `.` last: the paths and branches left
/// behind, and warnings.
pub async fn remove_checkouts(
    dir: &Path,
    ws: &WorkspaceToml,
    mode: Removal,
) -> (Vec<String>, Vec<String>) {
    let mut left = Vec::new();
    let mut warnings = Vec::new();
    // `.` last, so the record it holds is the last thing to go.
    let mut repos: Vec<(&String, &RepoState)> = ws.repos.iter().collect();
    repos.sort_by_key(|(_, r)| config::normalize_checkout(&r.checkout) == ".");
    let missing = |r: &RepoState| r.clone.as_os_str().is_empty() || !r.clone.is_dir();
    // A record's checkout path is held to docket.toml's rules: one that is absolute or has a `..` component
    // (a corrupt record) is never a checkout, and nothing is removed through it.
    let mut found = Vec::new();
    for (repo, r) in &repos {
        let c = config::normalize_checkout(&r.checkout);
        found.push(
            if let Err(why) = config::check_checkouts(&[(repo.to_string(), c.clone())]) {
                AtPath::Bad(why)
            } else if missing(r) {
                AtPath::Absent
            } else {
                at_path(dir, &space::checkout_path(dir, &c), &r.clone).await
            },
        );
    }
    // 1. End a rebase, remove bisect state, detach HEAD: in registered checkouts only.
    for ((_, r), at) in repos.iter().zip(&found) {
        let path = space::checkout_path(dir, &r.checkout);
        if !matches!(at, AtPath::Checkout) {
            continue;
        }
        if let Ok(gd) = git(&path, &["rev-parse", "--absolute-git-dir"]).await {
            let gd = PathBuf::from(gd);
            if gd.join("rebase-merge").exists() || gd.join("rebase-apply").exists() {
                let _ = git(&path, &["rebase", "--quit"]).await;
            }
            if let Ok(rd) = std::fs::read_dir(&gd) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().starts_with("BISECT_") {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        if let Ok(commit) = git(&path, &["rev-parse", "--verify", "-q", "HEAD"]).await {
            let _ = git(&path, &["update-ref", "--no-deref", "HEAD", &commit]).await;
        }
    }
    // 2. Delete the branches docket created.
    for (repo, r) in &repos {
        if missing(r) || !r.branch_created || r.branch.is_empty() {
            continue;
        }
        let refname = format!("refs/heads/{}", r.branch);
        if !git_ok(&r.clone, &["show-ref", "--verify", "-q", &refname]).await {
            continue;
        }
        if let Some(wt) = checked_out_in(&r.clone, &r.branch).await {
            warnings.push(format!(
                "kept branch {} of {repo}: it is checked out in {}",
                r.branch,
                wt.display()
            ));
            continue;
        }
        if let Err(e) = git(&r.clone, &["branch", "-D", &r.branch]).await {
            left.push(format!("branch {} in {repo}: {e:#}", r.branch));
        }
    }
    // 3. Remove the checkouts, then prune.
    for ((repo, r), at) in repos.iter().zip(&found) {
        let path = space::checkout_path(dir, &r.checkout);
        let path_s = path.display().to_string();
        if let AtPath::Bad(why) = at {
            if mode == Removal::Rollback {
                left.push(format!(
                    "checkout {:?} of {repo}: {why}; left as it is",
                    r.checkout
                ));
            } else {
                warnings.push(format!(
                    "checkout {:?} of {repo} in the record: {why}; not removed as a checkout",
                    r.checkout
                ));
            }
            continue;
        }
        if missing(r) {
            // Nothing is removed on its own here: a deletion's step 7 removes the workspace folder, which never
            // follows a symlink; a rollback leaves it.
            if mode == Removal::Rollback {
                left.push(format!(
                    "{path_s}: clone {} of {repo} is missing; left as it is",
                    r.clone.display()
                ));
            } else if !r.clone.as_os_str().is_empty() {
                warnings.push(format!(
                    "clone {} of {repo} is missing; removed its checkout",
                    r.clone.display()
                ));
            }
            continue;
        }
        match at {
            AtPath::Absent | AtPath::Bad(_) => continue,
            AtPath::Checkout => {}
            AtPath::Link(link) => {
                let link_s = link.display().to_string();
                if mode == Removal::Rollback {
                    left.push(format!(
                        "{link_s}: a symlink, not a checkout of {repo}; left as it is"
                    ));
                } else if let Err(e) = std::fs::remove_file(link) {
                    left.push(format!("{link_s}: {e}"));
                } else {
                    warnings.push(format!(
                        "{link_s} was a symlink, not a checkout of {repo}; removed the link"
                    ));
                }
                continue;
            }
            AtPath::Other | AtPath::Unknown(_) => {
                let why = match at {
                    AtPath::Unknown(e) => {
                        format!("cannot list the worktrees of {repo}'s clone: {e}")
                    }
                    _ => format!("not a checkout of {repo}'s clone"),
                };
                if mode == Removal::Rollback {
                    left.push(format!("{path_s}: {why}; left as it is"));
                } else if path != dir {
                    warnings.push(format!(
                        "{path_s}: {why}; removed with the workspace folder"
                    ));
                }
                continue;
            }
        }
        {
            // git removes a worktree in no particular order, and one that fails halfway may no longer be
            // registered, so a rerun would not know it as a checkout. Its files go first while it is registered,
            // .git last with the worktree; for the "." checkout .docket/ too, since it holds the record.
            let mut stuck = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name == ".git" || (path == dir && name == ".docket") {
                        continue;
                    }
                    let p = entry.path();
                    let res = match entry.file_type() {
                        Ok(t) if t.is_dir() => std::fs::remove_dir_all(&p),
                        _ => std::fs::remove_file(&p),
                    };
                    if let Err(e) = res {
                        stuck.push(format!("{}: {e}", p.display()));
                    }
                }
            }
            if !stuck.is_empty() {
                left.extend(stuck);
                continue;
            }
        }
        if let Err(e) = git(
            &r.clone,
            &["worktree", "remove", "--force", "--force", &path_s],
        )
        .await
        {
            left.push(format!("{path_s}: {e:#}"));
        }
    }
    let mut pruned: Vec<&PathBuf> = Vec::new();
    for (_, r) in &repos {
        if !missing(r) && !pruned.contains(&&r.clone) {
            let _ = git(&r.clone, &["worktree", "prune"]).await;
            pruned.push(&r.clone);
        }
    }
    (left, warnings)
}

/// A failed step's error, with every path and branch its rollback left behind.
fn rollback_error(e: anyhow::Error, left: Vec<String>, kept: Vec<String>) -> anyhow::Error {
    let mut msg = format!("{e:#}");
    if !left.is_empty() {
        msg.push_str(&format!("\nleft behind:\n  {}", left.join("\n  ")));
    }
    for k in kept {
        msg.push_str(&format!("\n{k}"));
    }
    anyhow!(msg)
}

/// The linked worktrees a clone has registered: its own main worktree is never one of them.
async fn worktrees_of(clone: &Path) -> Result<Vec<PathBuf>> {
    let list = git(clone, &["worktree", "list", "--porcelain"]).await?;
    Ok(list
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .skip(1)
        .map(PathBuf::from)
        .collect())
}

/// What is at a checkout path when checkouts are removed.
enum AtPath {
    Absent,
    /// A symlink, at the path or on the way to it from the workspace folder: never followed.
    Link(PathBuf),
    /// A linked worktree the clone has registered: the only thing git or docket empties.
    Checkout,
    /// Something the clone does not register, or its main worktree.
    Other,
    /// The clone's worktrees could not be listed: why.
    Unknown(String),
    /// The record's checkout path breaks docket.toml's rules (absolute, `..`): why.
    Bad(String),
}

async fn at_path(dir: &Path, path: &Path, clone: &Path) -> AtPath {
    let Ok(meta) = path.symlink_metadata() else {
        return AtPath::Absent;
    };
    // The path itself, and every folder between the workspace folder and it.
    let mut p = path.to_path_buf();
    let mut first = Some(meta);
    while p != dir && p.starts_with(dir) {
        let m = match first.take() {
            Some(m) => m,
            None => match p.symlink_metadata() {
                Ok(m) => m,
                Err(_) => break,
            },
        };
        if m.file_type().is_symlink() {
            return AtPath::Link(p);
        }
        if !p.pop() {
            break;
        }
    }
    let registered = match worktrees_of(clone).await {
        Ok(list) => list,
        Err(e) => return AtPath::Unknown(format!("{e:#}")),
    };
    let same_as_clone = space::same_path(path, clone);
    if !same_as_clone && registered.iter().any(|w| space::same_path(w, path)) {
        AtPath::Checkout
    } else {
        AtPath::Other
    }
}

/// Whether checkouts are removed to delete a workspace, or to undo what a failed step made.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// `dk ws rm`: everything in the workspace folder goes; what is not a checkout goes with the folder in step 7,
    /// with a warning.
    Delete,
    /// Rolling back creation or `dk ws add`: only checkouts made in that run; anything else is left and reported.
    Rollback,
}

/// Whether two checkout paths cannot be in one workspace: the same, either ".", or one inside the other.
fn checkouts_clash(a: &str, b: &str) -> bool {
    let under = |x: &str, y: &str| y.starts_with(&format!("{x}/"));
    a == b || a == "." || b == "." || under(a, b) || under(b, a)
}

/// The `origin` URL as configured, before `insteadOf` rewrites it.
async fn raw_origin(clone: &Path) -> Option<String> {
    git(clone, &["config", "--get", "remote.origin.url"])
        .await
        .ok()
}

pub async fn checked_out_in(clone: &Path, branch: &str) -> Option<PathBuf> {
    let out = git(clone, &["worktree", "list", "--porcelain"])
        .await
        .ok()?;
    let mut path = None;
    for l in out.lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if l == format!("branch refs/heads/{branch}") {
            return path;
        }
    }
    None
}

/// `dk ws rm`, run in `dk serve`.
pub async fn ws_rm(
    host: Arc<Host>,
    space: Space,
    expected_id: Option<String>,
    force: bool,
    caller: String,
) -> Result<String> {
    let slug = space.name.clone();
    let project = space.project.clone().unwrap_or_default();
    let gone = || anyhow!("no workspace {slug} in {}", project.display());
    // Wait without a time limit: a creation or a dk ws add holds the lock while it fetches.
    let _l = match space::lock_with(&space.lock_path(), false, Wait::Forever).await {
        Ok(l) => l,
        Err(LockError::Missing) => return Err(gone()),
        Err(LockError::Held) => unreachable!("waits forever"),
        Err(LockError::Other(e)) => return Err(e),
    };
    let mut ws = space.workspace_toml().map_err(|_| gone())?;
    if expected_id.as_deref().is_some_and(|id| id != ws.id) {
        return Err(gone());
    }
    if ws.state == "setting_up" {
        setup::end_recorded(&space.dir).await;
    }
    let (created_by, whom) = (ws.created_by.clone(), ws.whom.clone());
    let mut warnings = Vec::new();
    // Set before removing checkouts, so a rerun after a failed removal goes on from there.
    let removing = space.docket_dir().join("removing");
    if ws.state != "creating" && !removing.exists() {
        ws.state = "deleting".into();
        space::write_workspace(&space.dir, &ws)?;
        // 2. Stop every session, and (spike, docs/spikes/terminal.md) every terminal.
        crate::terminal::kill_space(&space.dir);
        let records = space.records();
        let mut stops = Vec::new();
        for r in &records {
            let host = host.clone();
            let space = space.clone();
            let id = r.id.clone();
            stops.push(tokio::spawn(async move {
                host.stop_for(&space, &id, true).await
            }));
        }
        for s in stops {
            let _ = s.await;
        }
        // 3. Exports.
        let mut failed = Vec::new();
        for r in space.records() {
            if let Err(e) = host.write_export(&space, &r.id).await {
                failed.push(format!("export of {}: {e:#}", r.id));
            }
        }
        // 4. Hooks.
        let (hooks, unreadable) = events::hooks_or_unreadable(&space);
        if let Some(why) = unreadable {
            failed.push(why);
        }
        if failed.is_empty() || force {
            for h in hooks {
                if let Err(e) = events::run_hook(&space, &h).await {
                    failed.push(format!("{e:#}"));
                    if !force {
                        break;
                    }
                }
            }
        }
        if !failed.is_empty() {
            if !force {
                bail!(
                    "deleting {slug} stopped; it stays in deleting with its files:\n  {}\nrun again with --force to skip",
                    failed.join("\n  ")
                );
            }
            warnings.extend(failed);
        }
        // 5. Tell the bots that started sessions here.
        let mut bots: Vec<String> = Vec::new();
        for r in &records {
            if let Some(b) = r.started_by.strip_prefix("bot:") {
                if r.started_by != caller && !bots.contains(&b.to_string()) {
                    bots.push(b.to_string());
                }
            }
        }
        let pname = project
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        for b in bots {
            let text = format!("workspace {slug} of {pname} was deleted by {caller}");
            let told = async {
                let bot = space::find_bot_space(&config::load_user()?, &b)?;
                let draft = Draft::from_docket(text, None);
                host.message_bot(&bot, &Asker::new(bot.label(), None), &draft)
                    .await
            };
            match told.await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    paths::log(&format!("bot {b} hears later about deleting {slug}: {e:#}"))
                }
                Err(e) => paths::log(&format!("not told bot {b} about deleting {slug}: {e:#}")),
            }
        }
    }
    if space.docket_dir().is_dir() {
        std::fs::write(&removing, "")?;
    }
    // 6. Removing checkouts.
    let (mut left, w) = remove_checkouts(&space.dir, &ws, Removal::Delete).await;
    warnings.extend(w);
    // 7. The folder, with anything at a checkout path that was not a checkout (remove_dir_all never follows a
    // symlink); then git forgets worktrees that were in it.
    if left.is_empty() && space.dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(&space.dir) {
            left.push(format!("{}: {e}", space.dir.display()));
        }
        let mut pruned: Vec<&PathBuf> = Vec::new();
        for r in ws.repos.values() {
            if r.clone.is_dir() && !pruned.contains(&&r.clone) {
                let _ = git(&r.clone, &["worktree", "prune"]).await;
                pruned.push(&r.clone);
            }
        }
    }
    if !left.is_empty() {
        bail!(
            "workspace {slug} stays in deleting; left:\n  {}\nrun dk ws rm again to continue",
            left.join("\n  ")
        );
    }
    events::emit_as(
        "workspace.deleted",
        Some(&space),
        Some(created_by),
        whom,
        None,
        json!({"by": caller}),
    );
    let mut msg = format!("deleted workspace {slug}");
    for w in warnings {
        msg.push_str(&format!("\nskipped: {w}"));
    }
    Ok(msg)
}

/// Remove a folder without a readable `workspace.toml` (a creation stopped in step 2): only when it is directly in
/// one of the project's workspace folders and holds at most `.docket/` and a `.git` file naming a worktree entry
/// that points back to it. Removes that worktree from its clone, and deletes no branch.
pub async fn rm_leftover(project: &Path, dir: &Path) -> Result<String> {
    let not = || anyhow!("{} is not a workspace", dir.display());
    let parent = dir.parent().ok_or_else(not)?;
    if !space::workspace_folders(project)
        .iter()
        .any(|f| space::same_path(f, parent))
    {
        return Err(not());
    }
    let _plock = lock(&project.join(".docket/lock"), "the project").await?;
    let mut clone = None;
    for entry in std::fs::read_dir(dir).map_err(|_| not())? {
        let entry = entry?;
        let name = entry.file_name();
        let ft = entry.file_type()?;
        if name == ".docket" && ft.is_dir() {
            continue;
        }
        if name == ".git" && ft.is_file() {
            let text = std::fs::read_to_string(entry.path())?;
            let gitdir = text
                .trim()
                .strip_prefix("gitdir:")
                .map(|g| PathBuf::from(g.trim()))
                .ok_or_else(not)?;
            let gitdir = paths::absolute(dir, &gitdir);
            // <clone>/.git/worktrees/<name>, whose gitdir file points back here.
            let worktrees = gitdir.parent().ok_or_else(not)?;
            let dotgit = worktrees.parent().ok_or_else(not)?;
            if worktrees.file_name().is_none_or(|n| n != "worktrees")
                || dotgit.file_name().is_none_or(|n| n != ".git")
            {
                return Err(not());
            }
            let back = std::fs::read_to_string(gitdir.join("gitdir")).map_err(|_| not())?;
            if !space::same_path(Path::new(back.trim()), &dir.join(".git")) {
                return Err(not());
            }
            clone = Some(dotgit.parent().ok_or_else(not)?.to_path_buf());
            continue;
        }
        return Err(not());
    }
    if let Some(c) = &clone {
        let d = dir.display().to_string();
        let _ = git(c, &["worktree", "remove", "--force", "--force", &d]).await;
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    if let Some(c) = &clone {
        let _ = git(c, &["worktree", "prune"]).await;
    }
    Ok(format!("removed leftover folder {}", dir.display()))
}

/// The workspaces' repositories as the `watch` snapshot gives them: `{"<repo>": {"checkout", "branch"}}`.
pub fn repos_json(ws: &WorkspaceToml) -> Value {
    let m: BTreeMap<&String, Value> = ws
        .repos
        .iter()
        .map(|(k, r)| (k, json!({"checkout": r.checkout, "branch": r.branch})))
        .collect();
    json!(m)
}
