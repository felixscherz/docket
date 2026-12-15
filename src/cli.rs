//! The `dk` command line.

use crate::client::request;
use crate::events::Event;
use crate::project::{GoalState, Project};
use crate::view::{self, GoalView, SessionView};
use crate::workspace;
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_PROMPT: &str =
    "Read GOAL.md in this folder and work toward the goal it describes. Ask me when a decision is mine to make.";

#[derive(Parser)]
#[command(
    name = "dk",
    version,
    about = "Track goals, not sessions: a project's goals, their worktrees, and the agent sessions working on them"
)]
pub struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Make this directory a docket project (writes docket.toml)
    Init,
    /// Install docket's Claude Code hook into ~/.claude/settings.json, after confirming
    Setup {
        #[arg(long)]
        yes: bool,
    },
    /// Create a goal: its folder, GOAL.md with <text>, and a worktree per repository on branch <slug>
    New {
        slug: String,
        text: String,
        #[arg(long = "repo")]
        repos: Vec<String>,
        /// Where the goal comes from, such as a ticket link
        #[arg(long)]
        source: Option<String>,
    },
    /// Print a goal's folder (use `dk cd` through the shell function from `dk shell-init`)
    Path { slug: String },
    /// Without the shell function: print the folder to cd into
    Cd { slug: String },
    /// Print the shell function that makes `dk cd <slug>` change directory
    ShellInit {
        #[arg(default_value = "zsh")]
        shell: String,
    },
    /// Open a goal's folder in your editor
    Edit { slug: String },
    /// Start a session for a goal: hosted by docket over ACP, or the harness's TUI here with --tui
    Run {
        slug: String,
        /// What to tell the agent; by default, to read GOAL.md and work toward it
        prompt: Option<String>,
        #[arg(long, conflicts_with = "opencode")]
        claude: bool,
        #[arg(long)]
        opencode: bool,
        /// Start the harness's TUI in this pane instead of hosting the session
        #[arg(long)]
        tui: bool,
    },
    /// The project's goals, those needing you first
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// A goal (its sessions, last messages, open requests, PRs and CI) or one session
    Show {
        target: String,
        #[arg(long)]
        json: bool,
        /// Also list the goal's closed sessions
        #[arg(long)]
        all: bool,
    },
    /// Prompt a hosted session, or answer its permission request or question
    Reply {
        session: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Cancel a hosted session's running turn
    Cancel { session: String },
    /// Close a session you are finished with: docket stops hosting it and hides it from `dk show`
    Close {
        session: String,
        /// Cancel a hosted session's running turn instead of refusing
        #[arg(long)]
        cancel: bool,
    },
    /// Go to where a session runs, or bring it into this pane
    Open {
        session: String,
        /// Cancel a hosted session's running turn instead of waiting for it to end
        #[arg(long)]
        cancel: bool,
    },
    /// Move a session that runs nowhere into dk serve
    Host { session: String },
    /// Close a goal: check for work that would be lost, stop sessions, remove worktrees, archive
    Done {
        slug: String,
        /// Go on despite uncommitted or unpushed work, open PRs, or running sessions
        #[arg(long)]
        force: bool,
    },
    /// The background process that hosts sessions; normally started by dk
    Serve {
        #[command(subcommand)]
        action: Option<ServeAction>,
        /// Run in this process instead of in the background
        #[arg(long)]
        foreground: bool,
    },
    #[command(hide = true)]
    Hook { harness: String },
    #[command(name = "__fake-agent", hide = true)]
    FakeAgent,
}

#[derive(Subcommand)]
enum ServeAction {
    Status,
    Stop,
}

fn project_req(project: &Project, cmd: &str, extra: Value) -> Result<Value> {
    let mut req = json!({"cmd": cmd, "project": project.root});
    if let (Some(o), Some(e)) = (req.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            o.insert(k.clone(), v.clone());
        }
    }
    request(req)
}

fn emit(project: &Project, name: &str, goal: &str, data: Value) {
    let ev = Event::new(name, &project.root, Some(goal), None, data);
    if let Err(e) = project_req(project, "emit", json!({"event": ev})) {
        eprintln!("warning: could not emit {name}: {e:#}");
    }
}

pub fn run(cli: Cli) -> Result<i32> {
    match cli.cmd {
        Cmd::Init => init(),
        Cmd::Setup { yes } => crate::hook::setup(yes).map(|_| 0),
        Cmd::New {
            slug,
            text,
            repos,
            source,
        } => new(&slug, &text, &repos, source.as_deref()),
        Cmd::Path { slug } => {
            let p = Project::find_cwd()?;
            p.goal(&slug)?;
            println!("{}", p.goal_dir(&slug).display());
            Ok(0)
        }
        Cmd::Cd { slug } => {
            let p = Project::find_cwd()?;
            p.goal(&slug)?;
            eprintln!("dk cd needs the shell function: add `eval \"$(dk shell-init zsh)\"` to your shell's rc file.");
            println!("{}", p.goal_dir(&slug).display());
            Ok(0)
        }
        Cmd::ShellInit { shell } => {
            if !matches!(shell.as_str(), "zsh" | "bash" | "sh") {
                bail!("supported shells: zsh, bash");
            }
            println!(
                "dk() {{\n  if [ \"$1\" = cd ] && [ -n \"$2\" ]; then\n    local d\n    d=\"$(command dk path \"$2\")\" && cd \"$d\"\n  else\n    command dk \"$@\"\n  fi\n}}"
            );
            Ok(0)
        }
        Cmd::Edit { slug } => edit(&slug),
        Cmd::Run {
            slug,
            prompt,
            claude,
            opencode,
            tui,
        } => {
            let harness = if claude {
                Some("claude")
            } else if opencode {
                Some("opencode")
            } else {
                None
            };
            run_session(&slug, prompt.as_deref(), harness, tui)
        }
        Cmd::Ls { json } => ls(json),
        Cmd::Show { target, json, all } => show(&target, json, all),
        Cmd::Reply { session, text } => {
            let p = Project::find_cwd()?;
            let r = project_req(
                &p,
                "reply",
                json!({"session": session, "text": text.join(" ")}),
            )?;
            println!("{}", r["result"].as_str().unwrap_or("sent"));
            Ok(0)
        }
        Cmd::Cancel { session } => {
            let p = Project::find_cwd()?;
            project_req(&p, "cancel", json!({"session": session}))?;
            println!("cancelled the running turn");
            Ok(0)
        }
        Cmd::Close { session, cancel } => {
            let p = Project::find_cwd()?;
            let r = project_req(&p, "close", json!({"session": session, "cancel": cancel}))?;
            let h = r["handle"].as_str().unwrap_or(&session);
            if r["stopped"].as_bool().unwrap_or(false) {
                println!("Closed session {h} and stopped its adapter.");
            } else {
                println!("Closed session {h}.");
            }
            println!("Its conversation stays in the harness; `dk reply {h}` or `dk open {h}` brings it back.");
            Ok(0)
        }
        Cmd::Open { session, cancel } => open(&session, cancel),
        Cmd::Host { session } => {
            let p = Project::find_cwd()?;
            let r = project_req(&p, "host", json!({"session": session}))?;
            println!(
                "session {} is now hosted by docket",
                r["handle"].as_str().unwrap_or(&session)
            );
            Ok(0)
        }
        Cmd::Done { slug, force } => done(&slug, force),
        Cmd::Serve { action, foreground } => serve(action, foreground),
        Cmd::Hook { harness } => Ok(if harness == "claude" {
            crate::hook::run_hook()
        } else {
            0
        }),
        Cmd::FakeAgent => Ok(crate::fake_agent::run()),
    }
}

fn init() -> Result<i32> {
    let root = std::env::current_dir()?;
    let path = root.join("docket.toml");
    if path.exists() {
        println!("{} already exists.", path.display());
    } else {
        let cfg = crate::config::ProjectConfig::default();
        let text = format!(
            "# docket project configuration\n\
             # repositories: folder with the source checkouts; goals: folder for goal workspaces\n\
             # harness: what `dk run` starts without --claude or --opencode\n\
             # [repos.<name>] base = \"develop\"   to override a repository's base branch\n\
             # [adapters] opencode = [\"opencode\", \"acp\"]   to start a harness's ACP adapter differently here\n\
             # [[on]] event = \"session.waiting\" run = \"...\"   to handle events\n{}",
            toml::to_string_pretty(&cfg)?
        );
        std::fs::write(&path, text)?;
        println!("Wrote {}.", path.display());
    }
    let project = Project::open(&root)?;
    if !project.root.join(&project.config.repositories).is_dir() {
        println!(
            "Note: no {}/ folder yet. Put the repositories goals use there, or set `repositories` in docket.toml.",
            project.config.repositories
        );
    }
    if crate::git::git_ok(&project.root, &["rev-parse", "--show-toplevel"])
        && crate::git::git(&project.root, &["rev-parse", "--show-toplevel"])
            .map(|t| Path::new(&t) == project.root)
            .unwrap_or(false)
    {
        let gi = project.root.join(".gitignore");
        let line = format!("/{}/", project.config.goals);
        let text = std::fs::read_to_string(&gi).unwrap_or_default();
        if !text.lines().any(|l| l.trim() == line) {
            let sep = if text.is_empty() || text.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            std::fs::write(&gi, format!("{text}{sep}{line}\n"))?;
            println!("Added {line} to .gitignore.");
        }
    }
    project_req(&project, "register", json!({}))?;
    println!("Claude Code skips a project's CLAUDE.md in folders it has not been told to trust.");
    println!(
        "If you have not yet, open Claude Code once in {} and trust it.",
        project.root.display()
    );
    println!("Next: `dk setup` to install the Claude Code hook, then `dk new <slug> <text> --repo <repo>`.");
    Ok(0)
}

fn new(slug: &str, text: &str, repos: &[String], source: Option<&str>) -> Result<i32> {
    let project = Project::find_cwd()?;
    let goal = workspace::create_goal(
        &project,
        &workspace::NewGoal {
            slug,
            text,
            repos,
            source,
        },
    )?;
    for r in repos {
        emit(
            &project,
            "worktree.created",
            slug,
            json!({"repo": r, "path": goal.dir.join(r), "branch": slug}),
        );
    }
    emit(
        &project,
        "goal.created",
        slug,
        json!({"title": goal.file.title, "repos": repos}),
    );
    println!("Created goal {slug} in {}", goal.dir.display());
    for r in repos {
        println!("  {r}/  worktree on branch {slug}");
    }
    println!("Next: `dk run {slug}` to start an agent on it, or `dk cd {slug}`.");
    Ok(0)
}

fn edit(slug: &str) -> Result<i32> {
    let p = Project::find_cwd()?;
    p.goal(slug)?;
    let dir = p.goal_dir(slug);
    let editor = crate::config::GlobalConfig::load()?
        .editor
        .or_else(|| std::env::var("VISUAL").ok())
        .or_else(|| std::env::var("EDITOR").ok())
        .unwrap_or_else(|| "vi".into());
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(&dir)
        .current_dir(&dir)
        .status()?;
    Ok(status.code().unwrap_or(1))
}

fn run_session(
    slug: &str,
    prompt: Option<&str>,
    harness: Option<&str>,
    in_tui: bool,
) -> Result<i32> {
    let project = Project::find_cwd()?;
    let goal = project.goal(slug)?;
    if goal.file.state != GoalState::Active {
        bail!("goal {slug} is not active ({:?})", goal.file.state);
    }
    let harness = harness.unwrap_or(&project.config.harness).to_string();
    let prompt = prompt.unwrap_or(DEFAULT_PROMPT);
    if in_tui {
        project_req(&project, "register", json!({}))?;
        let mut cmd = tui(&harness)?;
        match harness.as_str() {
            "claude" => cmd.arg(prompt),
            _ => cmd.args(["--prompt", prompt]),
        };
        let err = cmd.current_dir(&goal.dir).exec();
        bail!("starting {harness}: {err}");
    }
    eprintln!("starting a hosted {harness} session…");
    let r = project_req(
        &project,
        "run",
        json!({"slug": slug, "harness": harness, "prompt": prompt}),
    )?;
    let handle = r["handle"].as_str().unwrap_or("");
    println!("Started session {handle} ({harness}, hosted by docket) for {slug}.");
    println!("Follow it with `dk show {slug}`, answer it with `dk reply {handle} …`, take it over with `dk open {handle}`.");
    Ok(0)
}

fn ls(as_json: bool) -> Result<i32> {
    let p = Project::find_cwd()?;
    let r = project_req(&p, "ls", json!({}))?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(0);
    }
    let goals: Vec<GoalView> = serde_json::from_value(r)?;
    print!("{}", view::render_ls(&goals));
    Ok(0)
}

fn show(target: &str, as_json: bool, all: bool) -> Result<i32> {
    let p = Project::find_cwd()?;
    let r = project_req(&p, "show", json!({"target": target}))?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(0);
    }
    if let Some(g) = r.get("goal") {
        let g: GoalView = serde_json::from_value(g.clone())?;
        print!("{}", view::render_goal(&g, all));
    } else {
        let s: SessionView = serde_json::from_value(r["session"].clone())?;
        print!("{}", view::render_session(&s));
    }
    Ok(0)
}

/// The harness's TUI command (`DOCKET_CLAUDE_TUI` / `DOCKET_OPENCODE_TUI` override it, for tests).
fn tui(harness: &str) -> Result<Command> {
    let var = match harness {
        "claude" => "DOCKET_CLAUDE_TUI",
        "opencode" => "DOCKET_OPENCODE_TUI",
        other => bail!("unknown harness {other:?}"),
    };
    Ok(Command::new(
        std::env::var(var).unwrap_or_else(|_| harness.to_string()),
    ))
}

fn resume_command(s: &SessionView) -> Result<Command> {
    let mut c = tui(&s.harness)?;
    match s.harness.as_str() {
        "claude" => c.args(["--resume", &s.id]),
        _ => c.args(["-s", &s.id]),
    };
    Ok(c)
}

fn open(handle: &str, cancel: bool) -> Result<i32> {
    let p = Project::find_cwd()?;
    let r = project_req(&p, "locate", json!({"session": handle}))?;
    let s: SessionView = serde_json::from_value(r["session"].clone())?;
    let cwd = s
        .cwd
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r["goal_dir"].as_str().unwrap_or(".")));
    match s.place.as_str() {
        "pane" => {
            let pane = s.pane.clone().unwrap_or_default();
            if std::env::var_os("TMUX").is_some() {
                let st = Command::new("tmux")
                    .args(["switch-client", "-t", &pane])
                    .status()?;
                return Ok(st.code().unwrap_or(1));
            }
            println!("Session {} runs in tmux pane {pane}.", s.handle);
            Ok(0)
        }
        "terminal" => {
            println!(
                "Session {} runs in a terminal outside tmux (pid {}).",
                s.handle,
                s.pid.unwrap_or(0)
            );
            Ok(0)
        }
        "background" => {
            let err = tui("claude")?
                .args(["attach", &s.id])
                .current_dir(&cwd)
                .exec();
            bail!("claude attach: {err}")
        }
        "hosted" => {
            if s.activity == "working" || s.activity == "waiting" {
                if cancel {
                    eprintln!("cancelling the running turn…");
                } else {
                    eprintln!("waiting for the running turn to end (Ctrl-C stops waiting; --cancel cuts it off)…");
                }
            }
            project_req(&p, "release", json!({"session": handle, "cancel": cancel}))?;
            let err = resume_command(&s)?.current_dir(&cwd).exec();
            bail!("resuming the session: {err}")
        }
        _ => {
            let err = resume_command(&s)?.current_dir(&cwd).exec();
            bail!("resuming the session: {err}")
        }
    }
}

fn done(slug: &str, force: bool) -> Result<i32> {
    let project = Project::find_cwd()?;
    let mut goal = match project.goal(slug) {
        Ok(g) => g,
        Err(e) => {
            // A close that stopped after archiving: only the folder is left.
            let dir = project.goal_dir(slug);
            if dir.exists() && project.archive_dir().join(slug).join(".goal").exists() {
                std::fs::remove_dir_all(&dir)?;
                println!("Finished closing {slug}.");
                return Ok(0);
            }
            return Err(e);
        }
    };
    let check: GoalView =
        serde_json::from_value(project_req(&project, "goal_check", json!({"slug": slug}))?)?;
    let mut reasons = Vec::new();
    let mut checks = Vec::new();
    let mut delete_remote = Vec::new();
    for r in &goal.file.repos.clone() {
        let rv = check.repos.iter().find(|x| &x.repo == r);
        let pr = rv.and_then(|x| x.pr.clone());
        let merged_head = pr
            .as_ref()
            .filter(|p| p.state == "merged")
            .map(|p| p.head_sha.clone());
        let c = workspace::check_repo(&project, &goal, r, merged_head.as_deref());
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
    if !reasons.is_empty() {
        let head = if force {
            "warning: closing anyway, although"
        } else {
            "Not closing"
        };
        eprintln!("{head} {slug}:");
        for r in &reasons {
            eprintln!("  - {r}");
        }
        if !force {
            eprintln!("Run `dk done {slug} --force` to close it anyway.");
            return Ok(1);
        }
    }
    goal.set_state(GoalState::Closing)?;
    let r = project_req(
        &project,
        "close_goal",
        json!({"slug": slug, "force": force}),
    )?;
    for n in r["notes"].as_array().cloned().unwrap_or_default() {
        println!("{}", n.as_str().unwrap_or(""));
    }
    let notes = workspace::remove_goal(&project, &goal, &checks, &delete_remote, force)
        .context("removing the goal's worktrees")?;
    for n in notes {
        println!("{n}");
    }
    emit(&project, "goal.done", slug, json!({"forced": force}));
    println!(
        "Closed {slug}; its GOAL.md and records are in {}.",
        project.archive_dir().join(slug).display()
    );
    Ok(0)
}

fn serve(action: Option<ServeAction>, foreground: bool) -> Result<i32> {
    if foreground {
        let rt = tokio::runtime::Runtime::new()?;
        rt.block_on(crate::server::run())?;
        return Ok(0);
    }
    match action {
        Some(ServeAction::Stop) => {
            if crate::client::running() {
                request(json!({"cmd": "stop"}))?;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while crate::client::running() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                println!("dk serve stopped.");
            } else {
                println!("dk serve is not running.");
            }
        }
        Some(ServeAction::Status) => {
            if crate::client::running() {
                let r = request(json!({"cmd": "ping"}))?;
                println!(
                    "dk serve is running (pid {}), socket {}",
                    r["pid"],
                    crate::paths::socket_path().display()
                );
            } else {
                println!("dk serve is not running.");
                return Ok(1);
            }
        }
        None => {
            if crate::client::running() {
                println!("dk serve is already running.");
            } else {
                request(json!({"cmd": "ping"}))?;
                println!(
                    "dk serve started; log in {}",
                    crate::paths::server_log().display()
                );
            }
        }
    }
    Ok(0)
}
