//! Projects and their repositories: `dk project new` and `add` (docs/specs/onboarding.md), `dk repo add`, `dk repo clone` (docs/specs/projects.md,
//! "Repositories"). All of it runs in `dk serve`.

use crate::config::{self, NewIn, ProjectConfig, UserConfig};
use crate::git::{self, git, git_ok};
use crate::inventory;
use crate::paths;
use crate::setup::{say, Out};
use crate::space::lock;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Add a line to a file unless it is there; whether it changed. The file is read as bytes and only appended to, so
/// what it holds is kept whatever its encoding. A file that cannot be read (other than a missing one) is left alone,
/// and that is noted in `serve.log`.
pub fn add_line(path: &Path, line: &str) -> Result<bool> {
    use std::io::Write;
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            paths::log(&format!(
                "warning: did not add {line} to {}: {e}",
                path.display()
            ));
            return Ok(false);
        }
    };
    if bytes
        .split(|b| *b == b'\n')
        .any(|l| l.trim_ascii() == line.as_bytes())
    {
        return Ok(false);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut add = String::new();
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        add.push('\n');
    }
    add.push_str(line);
    add.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(add.as_bytes())?;
    Ok(true)
}

/// The clone's `info/exclude`, shared by its worktrees.
pub async fn info_exclude(clone: &Path) -> Result<PathBuf> {
    let p = git(clone, &["rev-parse", "--git-path", "info/exclude"]).await?;
    Ok(paths::absolute(clone, Path::new(&p)))
}

/// The clones directly inside a folder: not hidden, no symlink, and with a `.git` folder of their own, so neither
/// linked worktrees nor submodules.
fn clones_in(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            e.path()
                .join(".git")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_key(|n| (n.to_lowercase(), n.clone()));
    out
}

const HEAD: &str = "# docket project. See docs/specs/projects.md.\n";

/// `dk project add <folder> [--no-repo]`, and `dk init` for the current folder.
pub async fn add(dir: &Path, no_repo: bool) -> Result<Value> {
    if !dir.is_dir() {
        bail!("{} is not a folder", dir.display());
    }
    crate::instance::check_inside(dir)?;
    let mut said = Vec::new();
    let mut notes = Vec::new();
    let toml = dir.join("docket.toml");
    let is_git = dir.join(".git").exists();
    let as_repo = is_git && !no_repo;
    let folder = dir
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    if toml.exists() {
        said.push("kept docket.toml".to_string());
        match config::load_project(dir) {
            Ok(pc) => {
                let missing: Vec<&str> = pc
                    .repos
                    .keys()
                    .filter(|n| !pc.is_cloned(dir, n))
                    .map(String::as_str)
                    .collect();
                if !missing.is_empty() {
                    notes.push(format!(
                        "not cloned: {}; dk repo clone --project {} clones them",
                        missing.join(", "),
                        dir.display()
                    ));
                }
            }
            Err(e) => notes.push(format!("{e:#}")),
        }
    } else if as_repo {
        let name = source_name(&folder)
            .map_err(|e| anyhow!("{e}; the clone's folder name names its repository"))?;
        let ws = toml_edit::value(format!("../{folder}-workspaces"));
        let head = format!("{HEAD}workspaces = {ws}\n");
        let text = with_table(&head, &name, &[("path", "."), ("checkout", ".")])?;
        config::check_project_text(dir, &text)?;
        std::fs::write(&toml, text)?;
        said.push(format!("wrote docket.toml naming the clone as {name}"));
    } else {
        let mut text = format!("{HEAD}# harness = {:?}\n", config::DEFAULT_HARNESS);
        let mut names: Vec<String> = Vec::new();
        for f in if no_repo { Vec::new() } else { clones_in(dir) } {
            match source_name(&f) {
                Ok(n) if names.contains(&n) => {
                    notes.push(format!("left out {f}: another clone is named {n}"))
                }
                Ok(n) => {
                    text = with_table(&text, &n, &[("path", &f)])?;
                    names.push(n);
                }
                Err(e) => notes.push(format!("left out {f}: {e}")),
            }
        }
        config::check_project_text(dir, &text)?;
        std::fs::write(&toml, text)?;
        said.push(if names.is_empty() {
            "wrote docket.toml, naming no repository".to_string()
        } else {
            format!("wrote docket.toml naming {}", names.join(", "))
        });
    }
    if as_repo {
        if add_line(&info_exclude(dir).await?, "/.docket/")? {
            said.push("excluded /.docket/ in .git/info/exclude".into());
        }
    } else if is_git {
        let mut changed = false;
        for line in IGNORED {
            changed |= add_line(&dir.join(".gitignore"), line)?;
        }
        if changed {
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
    crate::events::changed();
    let mut message = format!("{}: {}", dir.display(), said.join(", "));
    for n in notes {
        message.push('\n');
        message.push_str(&n);
    }
    Ok(json!({"name": folder, "path": dir, "message": message}))
}

const IGNORED: [&str; 3] = ["/workspaces/", "/repositories/", "/.docket/"];

/// The folder of a new bot or project, and what was made for it, so that a failure leaves nothing.
pub struct NewFolder {
    pub dir: PathBuf,
    existed: bool,
    parents: Vec<PathBuf>,
}

impl NewFolder {
    /// Make a folder that is missing or empty, and its missing parents.
    pub fn make(dir: &Path) -> Result<NewFolder> {
        let existed = dir.is_dir();
        let parents: Vec<PathBuf> = dir
            .ancestors()
            .skip(1)
            .take_while(|p| !p.exists())
            .map(Path::to_path_buf)
            .collect();
        let mut made = NewFolder {
            dir: dir.to_path_buf(),
            existed,
            parents,
        };
        let r = std::fs::create_dir_all(dir)
            .and_then(|_| dir.canonicalize())
            .with_context(|| format!("making {}", dir.display()));
        match r {
            Ok(d) => made.dir = d,
            Err(e) => {
                made.undo();
                return Err(e);
            }
        }
        Ok(made)
    }

    /// Remove what is in the folder, and the folder and its parents when `make` made them.
    pub fn undo(&self) {
        if self.existed {
            for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                let p = e.path();
                let _ = if p.is_dir() && !p.is_symlink() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        } else {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
        // Only empty ones go.
        for p in &self.parents {
            let _ = std::fs::remove_dir(p);
        }
    }
}

/// Where a new bot or project named `name` goes: in `parent` when given, else in `bots_dir` or `projects_dir`.
pub fn new_dir(
    cfg: &UserConfig,
    what: NewIn,
    parent: Option<&str>,
    name: &str,
    cwd: &Path,
) -> Result<PathBuf> {
    let parent = match parent {
        Some(p) => paths::absolute(cwd, &paths::expand_tilde(p)),
        None => cfg.new_in(what)?,
    };
    let dir = parent.join(name);
    crate::instance::check_inside(&dir)?;
    Ok(dir)
}

/// Held while a new bot or project is checked and written, so that two of one name cannot both be made.
pub fn making() -> std::sync::MutexGuard<'static, ()> {
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    MAKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Refuse a new project whose name or folder is taken.
fn refuse_taken(cfg: &UserConfig, name: &str, dir: &Path) -> Result<()> {
    if let Some(p) = inventory::projects(cfg)
        .iter()
        .find(|p| p.path.file_name().is_some_and(|f| f == name))
    {
        bail!(
            "a project named {name} is already in the inventory ({})",
            p.path.display()
        );
    }
    if !config::is_missing_or_empty(dir) {
        bail!(
            "{} exists and is not empty; dk project add {} makes an existing folder a project",
            dir.display(),
            dir.display()
        );
    }
    Ok(())
}

/// `dk project new`: check access to every URL, make the project, then clone. `problem` in the result is what went
/// wrong while cloning; the project is kept then.
pub async fn new(
    typed: &str,
    sources: &[String],
    parent: Option<&str>,
    harness: Option<&str>,
    cwd: &Path,
    out: Out,
) -> Result<Value> {
    // 1. Refuse, making nothing.
    let name = crate::names::make_name("project name", typed)?;
    let cfg = config::load_user()?;
    let dir = new_dir(&cfg, NewIn::Projects, parent, &name, cwd)?;
    refuse_taken(&cfg, &name, &dir)?;
    let mut repos: Vec<(String, String)> = Vec::new();
    for src in sources {
        let shown = git::without_password(src);
        let n = source_name(&name_of(src, cwd)).with_context(|| shown.clone())?;
        if repos.iter().any(|(m, _)| *m == n) {
            bail!("two repositories would be named {n}; add one of them later with dk repo add --name");
        }
        if is_url(src) {
            refuse_password(src).with_context(|| shown)?;
        } else {
            clone_at(src, cwd).await.with_context(|| shown)?;
        }
        repos.push((n, src.clone()));
    }
    // 2. Check access, all at once.
    let checks: Vec<_> = repos
        .iter()
        .filter(|(_, s)| is_url(s))
        .cloned()
        .map(|(n, url)| {
            let task = {
                let url = url.clone();
                tokio::spawn(async move { git::check_url(Path::new("/"), &url).await })
            };
            (n, url, task)
        })
        .collect();
    let mut urls = Vec::new();
    let mut empty = Vec::new();
    let mut failed = Vec::new();
    let mut check = None;
    for (n, url, task) in checks {
        match task.await? {
            Ok(has_branches) => {
                if !has_branches {
                    say(
                        &out,
                        format!("{n} is empty; push a first commit before making a workspace"),
                    );
                    empty.push(n.clone());
                }
                urls.push((n, url));
            }
            Err(e) => {
                check = check.or(git::check_of(&e));
                failed.push(format!("{url}: {e:#}"));
            }
        }
    }
    if !failed.is_empty() {
        failed.extend(check.map(|c| git::help(&c)));
        bail!("nothing was made\n{}", failed.join("\n"));
    }
    // 3. Make the project.
    let dir = {
        let _one = making();
        refuse_taken(&config::load_user()?, &name, &dir)?;
        let made = NewFolder::make(&dir)?;
        if let Err(e) = write_new(&made.dir, &repos, harness, cwd) {
            made.undo();
            return Err(e);
        }
        made.dir
    };
    crate::events::changed();
    // 4. Clone, all at once.
    let mut tasks = Vec::new();
    for (n, url) in urls {
        let dest = dir.join("repositories").join(&n);
        let out = out.clone();
        let task = {
            let n = n.clone();
            tokio::spawn(async move {
                let r = git::clone(&url, &dest).await;
                match &r {
                    Ok(()) => say(&out, format!("cloned {n}")),
                    Err(_) => say(&out, format!("could not clone {n}")),
                }
                r
            })
        };
        tasks.push((n, task));
    }
    let mut check = None;
    let mut lost = Vec::new();
    for (n, task) in tasks {
        if let Err(e) = task.await? {
            check = check.or(git::check_of(&e));
            failed.push(format!("{n}: {e:#}"));
            lost.push(n);
        }
    }
    let mut message = format!("created project {name} in {}", dir.display());
    if repos.is_empty() {
        message.push_str(&format!(
            "\nadd its repositories with dk repo add <url|path> --project {name}"
        ));
    } else if let Some((n, _)) = repos
        .iter()
        .find(|(n, _)| !lost.contains(n) && !empty.contains(n))
    {
        message.push_str(&format!(
            "\nmake a workspace with dk ws new first-change --project {name} --repo {n}"
        ));
    }
    let problem = (!failed.is_empty()).then(|| {
        failed.push(format!(
            "the project is made; run dk repo clone --project {name} to clone what is missing"
        ));
        failed.extend(check.map(|c| git::help(&c)));
        failed.join("\n")
    });
    Ok(json!({"name": name, "path": dir, "message": message, "problem": problem}))
}

/// The files of a new project and its inventory entry.
fn write_new(
    dir: &Path,
    repos: &[(String, String)],
    harness: Option<&str>,
    cwd: &Path,
) -> Result<()> {
    let mut text = HEAD.to_string();
    if let Some(h) = harness {
        text.push_str(&format!("harness = {}\n", toml_edit::value(h)));
    }
    for (n, src) in repos {
        let at;
        let mut keys = if is_url(src) {
            vec![("url", src.as_str())]
        } else {
            at = written_path(src, dir, cwd);
            vec![("path", at.as_str())]
        };
        // Sessions start in the only repository.
        if repos.len() == 1 {
            keys.push(("checkout", "."));
        }
        text = with_table(&text, n, &keys)?;
    }
    config::check_project_text(dir, &text)?;
    std::fs::write(dir.join("docket.toml"), text)?;
    for line in IGNORED {
        add_line(&dir.join(".gitignore"), line)?;
    }
    if !inventory::matches_any(&config::load_user()?.projects, dir) {
        config::add_inventory_entry("projects", dir)?;
    }
    Ok(())
}

/// Is a `dk repo add` source a URL (`://`, or `user@host:path`)?
pub fn is_url(s: &str) -> bool {
    if s.contains("://") {
        return true;
    }
    match s.split_once(':') {
        Some((before, _)) => before.contains('@') && !before.contains('/'),
        None => false,
    }
}

/// The name a source gives a repository: its last path segment without `.git`.
fn name_of(source: &str, cwd: &Path) -> String {
    let seg = if is_url(source) {
        source
            .trim_end_matches('/')
            .rsplit(['/', ':'])
            .next()
            .unwrap_or(source)
            .to_string()
    } else {
        let abs = paths::absolute(cwd, &paths::expand_tilde(source));
        abs.file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    seg.trim_end_matches(".git").to_string()
}

/// `path` relative to `base`, both absolute and normalised.
pub fn relative_to(path: &Path, base: &Path) -> PathBuf {
    let p: Vec<_> = path.components().collect();
    let b: Vec<_> = base.components().collect();
    let common = p.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// A repository name taken from a URL or a folder, made valid.
fn source_name(s: &str) -> Result<String> {
    let n = crate::names::slug(s);
    if n.is_empty() {
        bail!("no repository name can be made from {s:?}");
    }
    crate::names::check_name("repository name", &n)?;
    Ok(n)
}

/// The text of `docket.toml` with the table `[repos.<name>]` added, keeping comments and formatting.
fn with_table(text: &str, name: &str, keys: &[(&str, &str)]) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    let repos = doc
        .entry("repos")
        .or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            toml_edit::Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| anyhow!("repos in docket.toml is not a table"))?;
    let mut t = toml_edit::Table::new();
    for (k, v) in keys {
        t.insert(k, toml_edit::value(*v));
    }
    repos.insert(name, toml_edit::Item::Table(t));
    Ok(doc.to_string())
}

/// The text with a repository added. One that had the workspace to itself (`checkout = "."`) then gets a folder of its
/// own, and is returned; a project whose folder is that clone keeps it, and stays unreadable with a second one.
fn with_repo(
    project: &Path,
    text: &str,
    name: &str,
    key: &str,
    value: &str,
) -> Result<(String, Option<String>)> {
    let pc = config::check_project_text(project, text)?;
    let alone = pc
        .repos
        .keys()
        .find(|n| {
            pc.checkout(n) == "." && !crate::space::same_path(&pc.repo_path(project, n), project)
        })
        .cloned();
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    if let Some(t) = alone
        .as_ref()
        .and_then(|n| doc.get_mut("repos")?.get_mut(n)?.as_table_like_mut())
    {
        t.remove("checkout");
    }
    Ok((with_table(&doc.to_string(), name, &[(key, value)])?, alone))
}

/// A path given as a repository: the root of a clone, or why it is not.
async fn clone_at(src: &str, cwd: &Path) -> Result<PathBuf> {
    let abs = paths::absolute(cwd, &paths::expand_tilde(src));
    crate::instance::check_inside(&abs)?;
    if !abs.is_dir() {
        bail!("{} is not a folder", abs.display());
    }
    if !config::is_clone(&abs) {
        if git(&abs, &["rev-parse", "--is-bare-repository"])
            .await
            .is_ok_and(|o| o == "true")
        {
            bail!(
                "{} is a bare repository; add it as a URL, file://{}",
                abs.display(),
                abs.display()
            );
        }
        bail!("{} is not the root of a git working tree", abs.display());
    }
    Ok(abs)
}

/// A clone's path as `docket.toml` gets it: `~` and absolute paths as given, others relative to the project.
fn written_path(src: &str, project: &Path, cwd: &Path) -> String {
    if src.starts_with('~') || Path::new(src).is_absolute() {
        src.to_string()
    } else {
        relative_to(&paths::absolute(cwd, Path::new(src)), project)
            .display()
            .to_string()
    }
}

/// `dk repo add`: each source on its own; the text to print and whether any failed.
pub async fn repo_add(
    project: &Path,
    sources: &[String],
    name: Option<&str>,
    cwd: &Path,
) -> Result<(String, bool)> {
    if name.is_some() && sources.len() != 1 {
        bail!("--name goes with one repository");
    }
    if sources.is_empty() {
        bail!("name a URL or a path to add");
    }
    let mut lines = Vec::new();
    let mut failed = false;
    let mut check = None;
    for src in sources {
        let n = match name {
            Some(n) => Ok(n.to_string()),
            None => source_name(&name_of(src, cwd)).context("pass --name"),
        };
        let added = match n {
            Ok(n) => add_one(project, src, &n, cwd).await,
            Err(e) => Err(e),
        };
        match added {
            Ok(msg) => lines.push(msg),
            Err(e) => {
                failed = true;
                check = check.or(git::check_of(&e));
                lines.push(format!("{}: {e:#}", git::without_password(src)));
            }
        }
    }
    lines.extend(check.map(|c| git::help(&c)));
    Ok((lines.join("\n"), failed))
}

/// `docket.toml` would hold a password in a URL.
fn refuse_password(url: &str) -> Result<()> {
    if git::has_password(url) {
        bail!("the URL has a password in it, and docket.toml would hold it; leave it out and let git's credential helper give it");
    }
    Ok(())
}

async fn add_one(project: &Path, src: &str, name: &str, cwd: &Path) -> Result<String> {
    let toml = project.join("docket.toml");
    let text = std::fs::read_to_string(&toml)?;
    let pc = config::load_project(project)?;
    if pc.repos.contains_key(name) {
        bail!("{} already has a repository {name}", toml.display());
    }
    let (key, value, dest) = if is_url(src) {
        refuse_password(src)?;
        let dest = project.join("repositories").join(name);
        if dest.exists() {
            bail!("{} exists", dest.display());
        }
        ("url", src.to_string(), Some(dest))
    } else {
        clone_at(src, cwd).await?;
        ("path", written_path(src, project, cwd), None)
    };
    let (new, _) = with_repo(project, &text, name, key, &value)?;
    config::check_project_text(project, &new)
        .with_context(|| format!("adding {name} would make the project unreadable"))?;
    if let Some(dest) = &dest {
        git::check_url(project, src).await?;
        git::clone(src, dest).await?;
    }
    let alone = match edit_toml(project, name, key, &value).await {
        Ok(a) => a,
        Err(e) => {
            if let Some(dest) = &dest {
                let _ = std::fs::remove_dir_all(dest);
            }
            return Err(e);
        }
    };
    let mut said = match dest {
        Some(dest) => format!("added {name} ({}), cloned from {src}", dest.display()),
        None => format!(
            "added {name} ({})",
            paths::absolute(cwd, &paths::expand_tilde(src)).display()
        ),
    };
    if let Some(a) = alone {
        said.push_str(&format!(
            "\nnew workspaces have {a} in a folder of its own, {a}/; existing ones keep their layout and cannot take {name}"
        ));
    }
    Ok(said)
}

/// Add `[repos.<name>]` to `docket.toml` holding the project's lock, checking it again first. As [`with_repo`], it
/// returns the repository that no longer has workspaces to itself.
async fn edit_toml(project: &Path, name: &str, key: &str, value: &str) -> Result<Option<String>> {
    let _l = lock(&project.join(".docket/lock"), "the project").await?;
    let toml = project.join("docket.toml");
    let text = std::fs::read_to_string(&toml)?;
    if config::check_project_text(project, &text)?
        .repos
        .contains_key(name)
    {
        bail!("{} already has a repository {name}", toml.display());
    }
    let (new, alone) = with_repo(project, &text, name, key, value)?;
    config::check_project_text(project, &new)
        .with_context(|| format!("adding {name} would make the project unreadable"))?;
    paths::write_atomic(&toml, &new)?;
    Ok(alone)
}

/// `dk repo clone`: the text to print and whether any failed.
pub async fn repo_clone(project: &Path, repos: &[String]) -> Result<(String, bool)> {
    let pc = config::load_project(project)?;
    let names: Vec<String> = if repos.is_empty() {
        pc.repos.keys().cloned().collect()
    } else {
        repos.to_vec()
    };
    let mut lines = Vec::new();
    let mut failed = false;
    let mut check = None;
    for n in names {
        match clone_one(project, &pc, &n).await {
            Ok(Some(msg)) => lines.push(msg),
            Ok(None) => {}
            Err(e) => {
                failed = true;
                check = check.or(git::check_of(&e));
                lines.push(format!("{n}: {e:#}"));
            }
        }
    }
    lines.extend(check.map(|c| git::help(&c)));
    Ok((lines.join("\n"), failed))
}

async fn clone_one(project: &Path, pc: &ProjectConfig, name: &str) -> Result<Option<String>> {
    let Some(rc) = pc.repos.get(name) else {
        bail!("no repository {name} in {}", project.display());
    };
    let path = pc.repo_path(project, name);
    if config::is_clone(&path) {
        return Ok(Some(format!(
            "{name} is cloned already ({})",
            path.display()
        )));
    }
    let Some(url) = &rc.url else {
        bail!("{name} has no url and is not cloned");
    };
    git::check_url(project, url).await?;
    git::clone(url, &path).await?;
    Ok(Some(format!("cloned {name} into {}", path.display())))
}

/// The `origin` URL of a clone, if it has one.
pub async fn origin_url(clone: &Path) -> Option<String> {
    if !git_ok(clone, &["remote", "get-url", "origin"]).await {
        return None;
    }
    git(clone, &["remote", "get-url", "origin"]).await.ok()
}
