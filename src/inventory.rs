//! The inventory: where docket finds bots and projects, from paths and shell-style globs.

use crate::config::{self, BotConfig, UserConfig};
use crate::instance;
use crate::paths::{absolute, expand_tilde};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};

/// Does `name` match a glob segment with `*`, `?` and `[…]`?
pub fn glob_match(pat: &str, name: &str) -> bool {
    fn m(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| m(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && m(&p[1..], &n[1..]),
            Some('[') => {
                let Some(end) = p.iter().position(|c| *c == ']') else {
                    return !n.is_empty() && n[0] == '[' && m(&p[1..], &n[1..]);
                };
                if n.is_empty() {
                    return false;
                }
                let set = &p[1..end];
                let (neg, set) = match set.first() {
                    Some('!') | Some('^') => (true, &set[1..]),
                    _ => (false, set),
                };
                let mut hit = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        if set[i] <= n[0] && n[0] <= set[i + 2] {
                            hit = true;
                        }
                        i += 3;
                    } else {
                        if set[i] == n[0] {
                            hit = true;
                        }
                        i += 1;
                    }
                }
                hit != neg && m(&p[end + 1..], &n[1..])
            }
            Some(c) => !n.is_empty() && n[0] == *c && m(&p[1..], &n[1..]),
        }
    }
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    // A leading dot is matched only explicitly, as in the shell.
    if name.starts_with('.') && !pat.starts_with('.') {
        return false;
    }
    m(&p, &n)
}

fn is_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// The folders an entry names: itself for a plain path, its matches for a glob (no `**`).
fn expand(entry: &str) -> Vec<PathBuf> {
    let path = expand_tilde(entry);
    if !is_glob(entry) {
        return vec![path];
    }
    let mut found = vec![PathBuf::from("/")];
    for comp in path.components().skip(1) {
        let seg = comp.as_os_str().to_string_lossy().to_string();
        let mut next = Vec::new();
        for base in &found {
            if is_glob(&seg) {
                if let Ok(rd) = std::fs::read_dir(base) {
                    let mut names: Vec<_> = rd
                        .flatten()
                        .filter(|e| e.path().is_dir())
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .filter(|n| glob_match(&seg, n))
                        .collect();
                    names.sort();
                    next.extend(names.into_iter().map(|n| base.join(n)));
                }
            } else {
                next.push(base.join(&seg));
            }
        }
        found = next;
    }
    found
}

/// Does an entry of the list match this folder?
pub fn matches_any(entries: &[String], dir: &Path) -> bool {
    let dir = absolute(Path::new("/"), dir);
    entries
        .iter()
        .any(|e| expand(e).iter().any(|p| absolute(Path::new("/"), p) == dir))
}

/// Is this folder matched by a plain path (not only by a glob)?
pub fn matched_by_path(entries: &[String], dir: &Path) -> bool {
    let dir = absolute(Path::new("/"), dir);
    entries
        .iter()
        .filter(|e| !is_glob(e))
        .any(|e| absolute(Path::new("/"), &expand_tilde(e)) == dir)
}

#[derive(Clone, Debug)]
pub enum BotStatus {
    Ok(BotConfig),
    Unavailable(String),
    Conflict(Vec<PathBuf>),
}

#[derive(Clone, Debug)]
pub struct BotEntry {
    pub path: PathBuf,
    pub status: BotStatus,
}

/// Every bot in the inventory, with unavailable and conflicting ones marked.
pub fn bots(cfg: &UserConfig) -> Vec<BotEntry> {
    let mut out: Vec<BotEntry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in &cfg.bots {
        let glob = is_glob(entry);
        for dir in expand(entry) {
            let dir = absolute(Path::new("/"), &dir);
            if !seen.insert(dir.clone()) {
                continue;
            }
            if let Some(why) = instance::outside(&dir) {
                out.push(BotEntry {
                    path: dir,
                    status: BotStatus::Unavailable(why),
                });
                continue;
            }
            let has = dir.join("bot.toml").is_file();
            if !has {
                if !glob {
                    out.push(BotEntry {
                        path: dir,
                        status: BotStatus::Unavailable("no bot.toml".into()),
                    });
                }
                continue;
            }
            let status = match config::load_bot(&dir) {
                Ok(b) => match crate::names::check_name("bot name", &b.name) {
                    Ok(()) => BotStatus::Ok(b),
                    Err(e) => BotStatus::Unavailable(e.to_string()),
                },
                Err(e) => BotStatus::Unavailable(format!("{e:#}")),
            };
            out.push(BotEntry { path: dir, status });
        }
    }
    // Two bots with the same name are both in conflict.
    let names: Vec<Option<String>> = out
        .iter()
        .map(|b| match &b.status {
            BotStatus::Ok(c) => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    for i in 0..out.len() {
        let Some(n) = &names[i] else { continue };
        let paths: Vec<PathBuf> = (0..out.len())
            .filter(|j| names[*j].as_ref() == Some(n))
            .map(|j| out[j].path.clone())
            .collect();
        if paths.len() > 1 {
            out[i].status = BotStatus::Conflict(paths);
        }
    }
    out
}

/// Bots in `bots_dir` that no entry matches, by name and folder: ones I can add (docs/specs/onboarding.md). A folder
/// whose `bot.toml` cannot be used is left out, and so is a bot whose name the inventory, `listed`, has already.
pub fn found_bots(cfg: &UserConfig, listed: &[BotEntry]) -> Vec<(String, PathBuf)> {
    let Ok(parent) = cfg.new_in(config::NewIn::Bots) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let taken = |name: &str| {
        listed.iter().any(|b| match &b.status {
            BotStatus::Ok(c) => c.name == name,
            BotStatus::Conflict(_) => config::load_bot(&b.path).is_ok_and(|c| c.name == name),
            BotStatus::Unavailable(_) => false,
        })
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .map(|e| absolute(Path::new("/"), &e.path()))
        .filter(|dir| !listed.iter().any(|b| b.path == *dir))
        .filter(|dir| dir.join("bot.toml").is_file() && instance::outside(dir).is_none())
        .filter_map(|dir| Some((config::load_bot(&dir).ok()?.name, dir)))
        .filter(|(name, _)| crate::names::check_name("bot name", name).is_ok() && !taken(name))
        .collect();
    out.sort();
    out
}

/// The available bot with this name.
pub fn find_bot(cfg: &UserConfig, name: &str) -> Result<(PathBuf, BotConfig)> {
    let all = bots(cfg);
    for b in &all {
        match &b.status {
            BotStatus::Ok(c) if c.name == name => return Ok((b.path.clone(), c.clone())),
            BotStatus::Conflict(paths)
                if config::load_bot(&b.path)
                    .map(|c| c.name == name)
                    .unwrap_or(false) =>
            {
                let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                bail!("bot {name} is in conflict: {}", list.join(", "));
            }
            _ => {}
        }
    }
    // A bot folder named like this but unavailable says why.
    for b in &all {
        if let BotStatus::Unavailable(why) = &b.status {
            if b.path.file_name().map(|f| f == name).unwrap_or(false) {
                bail!("bot {name} is unavailable ({}): {why}", b.path.display());
            }
        }
    }
    Err(anyhow!("no bot named {name} in the inventory"))
}

#[derive(Clone, Debug)]
pub struct ProjectEntry {
    pub path: PathBuf,
    pub available: bool,
    /// Why a development build leaves it alone: it, or something its `docket.toml` names, is outside the instance.
    pub outside: Option<String>,
}

/// Every project in the inventory.
pub fn projects(cfg: &UserConfig) -> Vec<ProjectEntry> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in &cfg.projects {
        let glob = is_glob(entry);
        for dir in expand(entry) {
            let dir = absolute(Path::new("/"), &dir);
            if !seen.insert(dir.clone()) {
                continue;
            }
            let found = dir.join("docket.toml").is_file();
            let outside = instance::outside(&dir)
                .or_else(|| found.then(|| config::outside_in_project(&dir)).flatten());
            let available = found && outside.is_none();
            if available || outside.is_some() || !glob {
                out.push(ProjectEntry {
                    path: dir,
                    available,
                    outside,
                });
            }
        }
    }
    out
}

/// The project a workspace command works on: `--project` (a name or a path), else the nearest folder
/// upward from `cwd` with `docket.toml`. It must be in the inventory.
/// The project around `cwd` (docs/specs/projects.md, "Finding the project"): the nearest folder on the way up with
/// `.docket/workspace.toml` gives its `project`, even past a nearer `docket.toml` (a checkout's); otherwise the
/// nearest folder with `docket.toml`. A `workspace.toml` that cannot be read fails, naming the file.
pub fn find_project_from(cwd: &Path) -> Result<Option<PathBuf>> {
    let mut nearest_toml = None;
    for x in instance::upward(cwd) {
        if x.join(".docket/workspace.toml").exists() {
            let w = crate::space::read_workspace(x)?;
            if w.project.as_os_str().is_empty() {
                bail!(
                    "invalid {}: it names no project",
                    x.join(".docket/workspace.toml").display()
                );
            }
            return Ok(Some(w.project));
        }
        if nearest_toml.is_none() && x.join("docket.toml").is_file() {
            nearest_toml = Some(x.to_path_buf());
        }
    }
    Ok(nearest_toml)
}

pub fn resolve_project(cfg: &UserConfig, arg: Option<&str>, cwd: &Path) -> Result<PathBuf> {
    let dir = match arg {
        Some(a) if a.contains('/') || a.starts_with('.') || a.starts_with('~') => {
            absolute(cwd, &expand_tilde(a))
        }
        Some(name) => {
            let hits: Vec<PathBuf> = projects(cfg)
                .into_iter()
                .filter(|p| p.available && p.path.file_name().map(|f| f == name).unwrap_or(false))
                .map(|p| p.path)
                .collect();
            match hits.len() {
                0 => bail!("no project named {name} in the inventory"),
                1 => hits[0].clone(),
                _ => {
                    let list: Vec<String> = hits.iter().map(|p| p.display().to_string()).collect();
                    bail!("project name {name} is ambiguous: {}", list.join(", "));
                }
            }
        }
        None => find_project_from(cwd)?
            .ok_or_else(|| anyhow!("no project; run it in a project or pass --project"))?,
    };
    let dir = absolute(Path::new("/"), &dir);
    instance::check_inside(&dir)?;
    if !dir.join("docket.toml").is_file() {
        bail!("{} has no docket.toml", dir.display());
    }
    if !matches_any(&cfg.projects, &dir) {
        bail!(
            "{} is not in the inventory; run dk init there",
            dir.display()
        );
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn globs() {
        assert!(glob_match("*", "po"));
        assert!(glob_match("b?t", "bot"));
        assert!(glob_match("[a-c]x", "bx"));
        assert!(!glob_match("[!a-c]x", "bx"));
        assert!(!glob_match("*", ".hidden"));
        assert!(glob_match("acme-*", "acme-po"));
        assert!(!glob_match("acme-*", "po"));
    }
}
