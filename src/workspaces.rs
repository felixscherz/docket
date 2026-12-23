//! Projects and workspaces: `dk init`, `dk repo add`, creating, extending, listing and deleting workspaces.
//! All of it runs in `dk serve`.

use crate::config::{self, ProjectConfig};
use crate::events;
use crate::git::{git, git_ok};
use crate::host::Host;
use crate::inventory;
use crate::names::check_name;
use crate::paths;
use crate::space::{self, lock, workspace_space, RepoState, Space, WorkspaceToml};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `dk init`: `docket.toml`, `repositories/`, `.gitignore`, and the inventory.
pub async fn init(dir: &Path) -> Result<String> {
    let mut said = Vec::new();
    let toml = dir.join("docket.toml");
    if toml.exists() {
        said.push("kept docket.toml".to_string());
    } else {
        std::fs::write(
            &toml,
            "# docket project. See docs/specs/spaces.md.\n# harness = \"claude\"\n",
        )?;
        said.push("wrote docket.toml".to_string());
    }
    let pc = config::load_project(dir)?;
    std::fs::create_dir_all(pc.repositories_dir(dir))?;
    if dir.join(".git").exists() {
        let gi = dir.join(".gitignore");
        let mut text = std::fs::read_to_string(&gi).unwrap_or_default();
        let mut changed = false;
        for line in ["/workspaces/", "/.docket/"] {
            if !text.lines().any(|l| l.trim() == line) {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(line);
                text.push('\n');
                changed = true;
            }
        }
        if changed {
            std::fs::write(&gi, text)?;
            said.push("updated .gitignore".into());
        }
    }
    let cfg = config::load_user()?;
    if inventory::matches_any(&cfg.projects, dir) {
        said.push("already in the inventory".into());
    } else {
        config::add_inventory_entry("projects", dir)?;
        said.push("added to the inventory".into());
    }
    Ok(format!("{}: {}", dir.display(), said.join(", ")))
}

/// `dk repo add`: a bare clone with `origin/*` refs.
pub async fn repo_add(project: &Path, url: &str) -> Result<String> {
    let pc = config::load_project(project)?;
    let name = url
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or(url)
        .trim_end_matches(".git")
        .to_string();
    if name.is_empty() {
        bail!("cannot name a repository from {url}");
    }
    let repos = pc.repositories_dir(project);
    std::fs::create_dir_all(&repos)?;
    let dest = repos.join(format!("{name}.git"));
    if dest.exists() {
        bail!("{} exists", dest.display());
    }
    let dest_s = dest.display().to_string();
    git(&repos, &["clone", "--bare", url, &dest_s]).await?;
    git(
        &dest,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    )
    .await?;
    git(&dest, &["fetch", "origin"]).await?;
    Ok(format!("added {name} ({})", dest.display()))
}

fn bare(pc: &ProjectConfig, project: &Path, repo: &str) -> PathBuf {
    pc.repositories_dir(project).join(format!("{repo}.git"))
}

/// The smallest multiple of 100, from 100, no other workspace folder of the project holds.
fn port_offset(project: &Path, except: &Path) -> u32 {
    let held: Vec<u32> = space::project_workspaces(project)
        .iter()
        .filter(|s| s.dir != except)
        .filter_map(|s| s.workspace_toml().ok().map(|w| w.port_offset))
        .collect();
    let mut o = 100;
    while held.contains(&o) {
        o += 100;
    }
    o
}

/// What creating a worktree made, so a failure can remove it.
#[derive(Default)]
struct Made {
    worktrees: Vec<(PathBuf, PathBuf)>, // (bare repo, worktree)
    branches: Vec<(PathBuf, String)>,   // (bare repo, branch)
}

impl Made {
    /// Remove what was made; the paths and branches left behind.
    async fn undo(&self) -> Vec<String> {
        let mut left = Vec::new();
        for (bare, wt) in self.worktrees.iter().rev() {
            let wts = wt.display().to_string();
            if git(bare, &["worktree", "remove", "--force", &wts])
                .await
                .is_err()
                && wt.exists()
            {
                let _ = std::fs::remove_dir_all(wt);
                if wt.exists() {
                    left.push(wts.clone());
                }
            }
            let _ = git(bare, &["worktree", "prune"]).await;
        }
        for (bare, b) in &self.branches {
            if git(bare, &["branch", "-D", b]).await.is_err()
                && git_ok(bare, &["show-ref", "--verify", &format!("refs/heads/{b}")]).await
            {
                left.push(format!("branch {b} in {}", bare.display()));
            }
        }
        left
    }
}

/// Steps 3 to 5 for one repository: fetch, worktree on a new branch, overlays.
async fn make_worktree(
    project: &Path,
    pc: &ProjectConfig,
    ws: &mut WorkspaceToml,
    dir: &Path,
    repo: &str,
    made: &mut Made,
) -> Result<()> {
    let bare = bare(pc, project, repo);
    git(&bare, &["fetch", "origin"])
        .await
        .with_context(|| format!("fetching {repo}"))?;
    let base = match pc.repos.get(repo).and_then(|r| r.base.clone()) {
        Some(b) => b,
        None => {
            let _ = git(&bare, &["remote", "set-head", "origin", "--auto"]).await;
            let head = git(&bare, &["symbolic-ref", "refs/remotes/origin/HEAD"])
                .await
                .with_context(|| format!("finding the default branch of {repo}"))?;
            head.trim_start_matches("refs/remotes/origin/").to_string()
        }
    };
    let slug = &ws.slug;
    if git_ok(
        &bare,
        &["show-ref", "--verify", &format!("refs/heads/{slug}")],
    )
    .await
        || git_ok(
            &bare,
            &[
                "show-ref",
                "--verify",
                &format!("refs/remotes/origin/{slug}"),
            ],
        )
        .await
    {
        bail!("branch {slug} exists in {repo}");
    }
    let wt = dir.join(repo);
    let wts = wt.display().to_string();
    let start = format!("origin/{base}");
    git(&bare, &["worktree", "add", "-b", slug, &wts, &start])
        .await
        .with_context(|| format!("creating the worktree of {repo}"))?;
    made.worktrees.push((bare.clone(), wt.clone()));
    made.branches.push((bare.clone(), slug.clone()));
    let commit = git(&bare, &["rev-parse", &start]).await?;
    ws.repos.insert(
        repo.to_string(),
        RepoState {
            base,
            base_commit: commit,
        },
    );
    space::write_workspace(dir, ws)?;
    apply_overlay(project, &bare, repo, &wt)
}

/// Overlay files: `.copy` files are copied without the suffix, others become symlinks; never replace a file.
fn apply_overlay(project: &Path, bare: &Path, repo: &str, wt: &Path) -> Result<()> {
    let root = project.join("overlays").join(repo);
    if !root.is_dir() {
        return Ok(());
    }
    let mut files = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            if p.is_dir() {
                walk(&p, out)?;
            } else {
                out.push(p);
            }
        }
        Ok(())
    }
    walk(&root, &mut files)?;
    files.sort();
    let exclude = bare.join("info").join("exclude");
    let mut excl = std::fs::read_to_string(&exclude).unwrap_or_default();
    for f in files {
        let rel = f.strip_prefix(&root)?.to_path_buf();
        if rel == Path::new("setup.sh") {
            continue;
        }
        let rel_s = rel.to_string_lossy().to_string();
        let (dest_rel, copy) = match rel_s.strip_suffix(".copy") {
            Some(r) => (PathBuf::from(r), true),
            None => (rel.clone(), false),
        };
        let dest = wt.join(&dest_rel);
        if dest.symlink_metadata().is_ok() {
            bail!("overlay {} would replace {}", f.display(), dest.display());
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if copy {
            std::fs::copy(&f, &dest)?;
        } else {
            std::os::unix::fs::symlink(&f, &dest)?;
        }
        let line = format!("/{}", dest_rel.to_string_lossy());
        if !excl.lines().any(|l| l == line) {
            if !excl.is_empty() && !excl.ends_with('\n') {
                excl.push('\n');
            }
            excl.push_str(&line);
            excl.push('\n');
        }
    }
    if let Some(d) = exclude.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&exclude, excl)?;
    Ok(())
}

/// Step 6: run `overlays/<repo>/setup.sh` in the worktree.
async fn run_setup(project: &Path, space: &Space, repo: &str) -> Result<()> {
    let script = project.join("overlays").join(repo).join("setup.sh");
    if !script.exists() {
        return Ok(());
    }
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&script)?.permissions().mode();
    if mode & 0o111 == 0 {
        bail!("{} is not executable", script.display());
    }
    let mut cmd = tokio::process::Command::new(&script);
    cmd.current_dir(space.dir.join(repo));
    for v in crate::names::IDENTITY_VARS {
        cmd.env_remove(v);
    }
    cmd.envs(space.env()).env("DOCKET_REPO", repo);
    let out = cmd
        .output()
        .await
        .with_context(|| format!("running {}", script.display()))?;
    if !out.status.success() {
        let mut all = String::from_utf8_lossy(&out.stdout).to_string();
        all.push_str(&String::from_utf8_lossy(&out.stderr));
        let lines: Vec<&str> = all.lines().collect();
        let tail = lines[lines.len().saturating_sub(20)..].join("\n");
        bail!(
            "{} failed (exit {}):\n{tail}",
            script.display(),
            out.status.code().unwrap_or(-1)
        );
    }
    Ok(())
}

/// `dk ws new`.
pub async fn ws_new(
    project: &Path,
    slug: &str,
    repos: &[String],
    title: Option<String>,
    ref_: Option<String>,
    caller: &str,
) -> Result<Value> {
    check_name("workspace slug", slug)?;
    let pc = config::load_project(project)?;
    if repos.is_empty() {
        bail!("name at least one repository with --repo");
    }
    for (i, r) in repos.iter().enumerate() {
        if repos[..i].contains(r) {
            bail!("repository {r} is named twice");
        }
        if !bare(&pc, project, r).is_dir() {
            bail!(
                "no repository {r} in {}",
                pc.repositories_dir(project).display()
            );
        }
    }
    let space = workspace_space(project, slug);
    let dir = space.dir.clone();
    // Step 2, under the project's lock.
    let ws_lock;
    let mut ws = {
        let _plock = lock(&project.join(".docket/lock"), "the project").await?;
        std::fs::create_dir_all(project.join("workspaces"))?;
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                bail!("workspace {slug} exists")
            }
            Err(e) => return Err(e.into()),
        }
        ws_lock = lock(&space.lock_path(), "the workspace").await?;
        let ws = WorkspaceToml {
            slug: slug.into(),
            title: title.unwrap_or_else(|| slug.to_string()),
            created_by: caller.into(),
            ref_,
            state: "creating".into(),
            created: paths::now_rfc3339(),
            port_offset: port_offset(project, &dir),
            repos: repos
                .iter()
                .map(|r| (r.clone(), RepoState::default()))
                .collect(),
        };
        space::write_workspace(&dir, &ws)?;
        ws
    };
    let mut made = Made::default();
    let result: Result<()> = async {
        for r in repos {
            make_worktree(project, &pc, &mut ws, &dir, r, &mut made).await?;
        }
        for r in repos {
            run_setup(project, &space, r).await?;
        }
        ws.state = "active".into();
        space::write_workspace(&dir, &ws)?;
        Ok(())
    }
    .await;
    drop(ws_lock);
    match result {
        Ok(()) => {
            events::emit(
                "workspace.created",
                Some(&space),
                None,
                json!({"by": caller}),
            );
            Ok(json!({"slug": slug, "dir": dir, "port_offset": ws.port_offset}))
        }
        Err(e) => {
            events::emit(
                "workspace.error",
                Some(&space),
                None,
                json!({"by": caller, "reason": format!("{e:#}")}),
            );
            let mut left = made.undo().await;
            if std::fs::remove_dir_all(&dir).is_err() && dir.exists() {
                left.push(dir.display().to_string());
            }
            if left.is_empty() {
                Err(e)
            } else {
                Err(anyhow!("{e:#}\nleft behind:\n  {}", left.join("\n  ")))
            }
        }
    }
}

/// `dk ws add`.
pub async fn ws_add(project: &Path, slug: &str, repos: &[String]) -> Result<Value> {
    let pc = config::load_project(project)?;
    let space = workspace_space(project, slug);
    let _l = lock(&space.lock_path(), "the workspace").await?;
    let before = space.workspace_toml()?;
    if before.state != "active" {
        bail!("workspace {slug} is {}", before.state);
    }
    for (i, r) in repos.iter().enumerate() {
        if repos[..i].contains(r) || before.repos.contains_key(r) {
            bail!("repository {r} is named twice");
        }
        if !bare(&pc, project, r).is_dir() {
            bail!(
                "no repository {r} in {}",
                pc.repositories_dir(project).display()
            );
        }
    }
    let mut ws = before.clone();
    for r in repos {
        ws.repos.insert(r.clone(), RepoState::default());
    }
    space::write_workspace(&space.dir, &ws)?;
    let mut made = Made::default();
    let result: Result<()> = async {
        for r in repos {
            make_worktree(project, &pc, &mut ws, &space.dir, r, &mut made).await?;
        }
        for r in repos {
            run_setup(project, &space, r).await?;
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => Ok(json!({"slug": slug, "added": repos})),
        Err(e) => {
            let left = made.undo().await;
            space::write_workspace(&space.dir, &before)?;
            if left.is_empty() {
                Err(e)
            } else {
                Err(anyhow!("{e:#}\nleft behind:\n  {}", left.join("\n  ")))
            }
        }
    }
}

/// `dk ws ls`: one project, or every project grouped.
pub fn ws_ls(projects: &[PathBuf]) -> Value {
    let mut out = Vec::new();
    for p in projects {
        let mut list = Vec::new();
        for s in space::project_workspaces(p) {
            match s.workspace_toml() {
                Ok(w) => {
                    let sessions = s.records().iter().filter(|r| r.state != "ended").count();
                    list.push(json!({
                        "slug": w.slug, "title": w.title, "state": w.state,
                        "created_by": w.created_by, "repos": w.repos.keys().collect::<Vec<_>>(),
                        "port_offset": w.port_offset, "sessions": sessions,
                    }));
                }
                Err(_) => list.push(json!({"slug": s.name, "state": "unreadable"})),
            }
        }
        out.push(json!({"project": p, "workspaces": list}));
    }
    json!(out)
}

/// `dk ws rm`, run in `dk serve`.
pub async fn ws_rm(
    host: Arc<Host>,
    project: PathBuf,
    slug: String,
    force: bool,
    caller: String,
) -> Result<String> {
    let space = workspace_space(&project, &slug);
    if !space.dir.exists() {
        bail!("no workspace {slug} in {}", project.display());
    }
    let pc = config::load_project(&project)?;
    let _l = lock(&space.lock_path(), "the workspace").await?;
    let mut ws = match space.workspace_toml() {
        Ok(ws) => ws,
        // An earlier run removed part of the folder: finish removing it.
        Err(_)
            if space.docket_dir().join("removing").exists()
                || !space.docket_dir().join("workspace.toml").exists() =>
        {
            std::fs::remove_dir_all(&space.dir)
                .with_context(|| format!("removing {}", space.dir.display()))?;
            events::emit_as(
                "workspace.deleted",
                Some(&space),
                None,
                None,
                json!({"by": caller}),
            );
            return Ok(format!("deleted workspace {slug}"));
        }
        Err(e) => return Err(e),
    };
    let created_by = ws.created_by.clone();
    let mut warnings = Vec::new();
    // Set before step 6, so a rerun after a failed removal goes on from there.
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
            stops.push(tokio::spawn(async move { host.stop(&space, &id).await }));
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
        if failed.is_empty() || force {
            for h in events::hooks_for(&space) {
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
            if let Err(e) = host.message_bot(&b, &text).await {
                paths::log(&format!("not told bot {b} about deleting {slug}: {e:#}"));
            }
        }
    }
    std::fs::write(&removing, "")?;
    // 6. Worktrees and local branches.
    let mut left = Vec::new();
    for repo in ws.repos.keys() {
        let bare = bare(&pc, &project, repo);
        let wt = space.dir.join(repo);
        if wt.exists() {
            let wts = wt.display().to_string();
            if let Err(e) = git(&bare, &["worktree", "remove", "--force", &wts]).await {
                let _ = std::fs::remove_dir_all(&wt);
                if wt.exists() {
                    left.push(format!("{wts}: {e:#}"));
                }
            }
        }
        let _ = git(&bare, &["worktree", "prune"]).await;
        if git_ok(
            &bare,
            &["show-ref", "--verify", &format!("refs/heads/{slug}")],
        )
        .await
        {
            if let Err(e) = git(&bare, &["branch", "-D", &slug]).await {
                left.push(format!("branch {slug} in {repo}: {e:#}"));
            }
        }
    }
    if left.is_empty() {
        if let Err(e) = std::fs::remove_dir_all(&space.dir) {
            left.push(format!("{}: {e}", space.dir.display()));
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
        None,
        json!({"by": caller}),
    );
    let mut msg = format!("deleted workspace {slug}");
    for w in warnings {
        msg.push_str(&format!("\nskipped: {w}"));
    }
    Ok(msg)
}
