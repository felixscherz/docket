//! Projects and their repositories: `dk init`, `dk repo add`, `dk repo clone` (docs/specs/projects.md,
//! "Repositories"). All of it runs in `dk serve`.

use crate::config::{self, ProjectConfig};
use crate::git::{git, git_ok};
use crate::inventory;
use crate::paths;
use crate::space::lock;
use anyhow::{anyhow, bail, Context, Result};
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

/// `dk init [--no-repo]`.
pub async fn init(dir: &Path, no_repo: bool) -> Result<String> {
    let mut said = Vec::new();
    let toml = dir.join("docket.toml");
    let is_git = dir.join(".git").exists();
    let as_repo = is_git && !no_repo;
    if toml.exists() {
        said.push("kept docket.toml".to_string());
    } else if as_repo {
        let name = dir
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        crate::names::check_name("repository name", &name)
            .map_err(|e| anyhow!("{e}; the clone's folder name names its repository"))?;
        std::fs::write(
            &toml,
            format!(
                "# docket project. See docs/specs/projects.md.\n\
                 workspaces = \"../{name}-workspaces\"\n\n\
                 [repos.{name}]\npath = \".\"\ncheckout = \".\"\n"
            ),
        )?;
        said.push(format!("wrote docket.toml naming the clone as {name}"));
    } else {
        std::fs::write(
            &toml,
            "# docket project. See docs/specs/projects.md.\n# harness = \"claude\"\n",
        )?;
        said.push("wrote docket.toml".to_string());
    }
    if as_repo {
        if add_line(&info_exclude(dir).await?, "/.docket/")? {
            said.push("excluded /.docket/ in .git/info/exclude".into());
        }
    } else if is_git {
        let mut changed = false;
        for line in ["/workspaces/", "/repositories/", "/.docket/"] {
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
    Ok(format!("{}: {}", dir.display(), said.join(", ")))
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

/// The text of `docket.toml` with `[repos.<name>]` added, keeping comments and formatting.
fn with_repo(text: &str, name: &str, key: &str, value: &str) -> Result<String> {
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
    t.insert(key, toml_edit::value(value));
    repos.insert(name, toml_edit::Item::Table(t));
    Ok(doc.to_string())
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
    for src in sources {
        let n = name
            .map(str::to_string)
            .unwrap_or_else(|| name_of(src, cwd));
        match add_one(project, src, &n, cwd).await {
            Ok(msg) => lines.push(msg),
            Err(e) => {
                failed = true;
                lines.push(format!("{src}: {e:#}"));
            }
        }
    }
    Ok((lines.join("\n"), failed))
}

async fn add_one(project: &Path, src: &str, name: &str, cwd: &Path) -> Result<String> {
    let toml = project.join("docket.toml");
    if name.is_empty() {
        bail!("cannot name a repository from {src}; pass --name");
    }
    let text = std::fs::read_to_string(&toml)?;
    let pc = config::load_project(project)?;
    if pc.repos.contains_key(name) {
        bail!("{} already has a repository {name}", toml.display());
    }
    if is_url(src) {
        let dest = project.join("repositories").join(name);
        if dest.exists() {
            bail!("{} exists", dest.display());
        }
        let new = with_repo(&text, name, "url", src)?;
        config::check_project_text(project, &new)
            .with_context(|| format!("adding {name} would make the project unreadable"))?;
        std::fs::create_dir_all(project.join("repositories"))?;
        let dest_s = dest.display().to_string();
        if let Err(e) = git(project, &["clone", "-q", src, &dest_s]).await {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(e);
        }
        if let Err(e) = edit_toml(project, name, "url", src).await {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(e);
        }
        Ok(format!(
            "added {name} ({}), cloned from {src}",
            dest.display()
        ))
    } else {
        let abs = paths::absolute(cwd, &paths::expand_tilde(src));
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
        let written = if src.starts_with('~') || Path::new(src).is_absolute() {
            src.to_string()
        } else {
            relative_to(&abs, project).display().to_string()
        };
        let new = with_repo(&text, name, "path", &written)?;
        config::check_project_text(project, &new)
            .with_context(|| format!("adding {name} would make the project unreadable"))?;
        edit_toml(project, name, "path", &written).await?;
        Ok(format!("added {name} ({})", abs.display()))
    }
}

/// Add `[repos.<name>]` to `docket.toml` holding the project's lock, checking it again first.
async fn edit_toml(project: &Path, name: &str, key: &str, value: &str) -> Result<()> {
    let _l = lock(&project.join(".docket/lock"), "the project").await?;
    let toml = project.join("docket.toml");
    let text = std::fs::read_to_string(&toml)?;
    let new = with_repo(&text, name, key, value)?;
    let pc = config::check_project_text(project, &new)
        .with_context(|| format!("adding {name} would make the project unreadable"))?;
    if config::check_project_text(project, &text)?
        .repos
        .contains_key(name)
        || !pc.repos.contains_key(name)
    {
        bail!("{} already has a repository {name}", toml.display());
    }
    paths::write_atomic(&toml, &new)?;
    Ok(())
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
    for n in names {
        match clone_one(project, &pc, &n).await {
            Ok(Some(msg)) => lines.push(msg),
            Ok(None) => {}
            Err(e) => {
                failed = true;
                lines.push(format!("{n}: {e:#}"));
            }
        }
    }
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
    let created = !path.exists();
    if created {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let path_s = path.display().to_string();
    if let Err(e) = git(project, &["clone", "-q", url, &path_s]).await {
        if created {
            let _ = std::fs::remove_dir_all(&path);
        } else if let Ok(rd) = std::fs::read_dir(&path) {
            for e in rd.flatten() {
                let p = e.path();
                let _ = if p.is_dir() && !p.is_symlink() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
        return Err(e);
    }
    Ok(Some(format!("cloned {name} into {}", path.display())))
}

/// The `origin` URL of a clone, if it has one.
pub async fn origin_url(clone: &Path) -> Option<String> {
    if !git_ok(clone, &["remote", "get-url", "origin"]).await {
        return None;
    }
    git(clone, &["remote", "get-url", "origin"]).await.ok()
}
