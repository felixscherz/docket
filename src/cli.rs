//! The `dk` command line.

use crate::client::request;
use crate::project::{GoalState, Project};
use crate::view::{self, GoalView, SessionView};
use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};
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
    /// Manage the project's repositories
    Repo {
        #[command(subcommand)]
        action: RepoAction,
    },
    /// Create a goal: its folder, GOAL.md with <text>, and a worktree per repository on branch <slug>
    New {
        slug: String,
        text: String,
        #[arg(long = "repo", add = ArgValueCompleter::new(complete_repo))]
        repos: Vec<String>,
        /// Where the goal comes from, such as a ticket link
        #[arg(long)]
        source: Option<String>,
    },
    /// Add repositories to a goal: a worktree per repository on branch <slug>, made as `dk new` makes them
    Add {
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it"
        )]
        slug: String,
        /// Repositories of the project to add, as for `dk new --repo`
        #[arg(value_name = "REPO", required = true, add = ArgValueCompleter::new(complete_repo))]
        repos: Vec<String>,
    },
    /// Print a goal's folder, or without a goal the project root (`dk cd` goes there through `dk shell-init`)
    Path {
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it; without it, the project root"
        )]
        slug: Option<String>,
        /// The project root, the folder with docket.toml (the same as giving no goal)
        #[arg(long, conflicts_with = "slug")]
        root: bool,
    },
    /// Go to a goal's folder, or without a goal to the project root (needs the shell function from `dk shell-init`)
    Cd {
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it; without it, the project root"
        )]
        slug: Option<String>,
        /// The project root, the folder with docket.toml (the same as giving no goal)
        #[arg(long, conflicts_with = "slug")]
        root: bool,
    },
    /// Print the shell function that makes `dk cd` change directory
    ShellInit {
        #[arg(default_value = "zsh")]
        shell: String,
    },
    /// Open a goal's folder in your editor
    Edit {
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it"
        )]
        slug: String,
    },
    /// Start a session for a goal in the project's harness: hosted by docket over ACP,
    /// or the harness's TUI here with --tui
    Run {
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it"
        )]
        slug: String,
        /// What to tell the agent; by default, to read GOAL.md and work toward it
        prompt: Option<String>,
        /// Gone: the harness is set per project, with `harness` in docket.toml
        #[arg(long, hide = true)]
        claude: bool,
        /// Gone: the harness is set per project, with `harness` in docket.toml
        #[arg(long, hide = true)]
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
        #[arg(add = ArgValueCompleter::new(complete_goal))]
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
    /// Open the web UI in the browser
    Web {
        /// Print the login link instead of opening it
        #[arg(long)]
        print: bool,
    },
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
        #[arg(
            value_name = "GOAL",
            add = ArgValueCompleter::new(complete_goal),
            help = "The goal's slug, or a prefix of its ID as `dk ls` shows it"
        )]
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
enum RepoAction {
    /// Clone a repository, bare, into repositories/<name>.git
    Add {
        url: String,
        /// The repository's name in goals; by default the URL's last part without .git
        name: Option<String>,
    },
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

/// Set by the shell to the shell's name when it asks `dk` for completions (clap_complete's dynamic completion).
pub const COMPLETE_ENV: &str = "DOCKET_COMPLETE";

/// Answers a completion request and exits when `DOCKET_COMPLETE` is set; otherwise returns.
pub fn complete_if_asked() {
    clap_complete::CompleteEnv::with_factory(<Cli as clap::CommandFactory>::command)
        .var(COMPLETE_ENV)
        .bin("dk")
        .completer("dk")
        .complete();
}

/// Names starting with `current`, as completion candidates.
fn candidates(
    names: impl IntoIterator<Item = String>,
    current: &std::ffi::OsStr,
) -> Vec<CompletionCandidate> {
    let current = current.to_string_lossy();
    names
        .into_iter()
        .filter(|n| n.starts_with(current.as_ref()))
        .map(CompletionCandidate::new)
        .collect()
}

/// The slugs of the project's active goals; nothing outside a project.
fn complete_goal(current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
    let Ok(p) = Project::find_cwd() else {
        return Vec::new();
    };
    candidates(p.goals().into_iter().map(|g| g.file.slug), current)
}

/// The project's repository names, as `dk new --repo` accepts them; nothing outside a project.
fn complete_repo(current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
    let Ok(p) = Project::find_cwd() else {
        return Vec::new();
    };
    candidates(p.repo_names(), current)
}

/// The completion registration for `shell`, as `dk` prints it when asked with `DOCKET_COMPLETE`.
/// In zsh it registers only when `compinit` has run, so the eval never fails.
fn completion_registration(shell: &str) -> Result<String> {
    let out = Command::new(std::env::current_exe()?)
        .env(COMPLETE_ENV, shell)
        .output()?;
    if !out.status.success() {
        bail!(
            "could not generate {shell} completion: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let script = String::from_utf8(out.stdout)?;
    Ok(if shell == "zsh" {
        format!("if (( $+functions[compdef] )); then\n{script}\nfi\n")
    } else {
        script
    })
}

/// Set by the shell function from `dk shell-init` when it runs `dk cd`, which then prints only the folder.
const SHELL_FUNCTION_ENV: &str = "DOCKET_SHELL_FUNCTION";

/// The folder `dk path` prints and `dk cd` goes to: the goal's folder, or without a goal the project root.
fn target_dir(goal: Option<&str>) -> Result<PathBuf> {
    let p = Project::find_cwd()?;
    match goal {
        Some(g) => Ok(p.goal_ref(g)?.dir),
        None => Ok(p.root),
    }
}

/// The shell function `dk shell-init` prints (zsh, bash, and POSIX sh).
/// `dk cd …` changes directory only when `command dk cd …` succeeds; `dk cd --help` and
/// everything else go to `command dk` unchanged.
fn shell_function() -> String {
    format!(
        r#"dk() {{
  if [ "$1" = cd ]; then
    case " $* " in
      *" -h "*|*" --help "*) command dk "$@"; return ;;
    esac
    local d
    d="$({SHELL_FUNCTION_ENV}=1 command dk "$@")" && cd "$d"
  else
    command dk "$@"
  fi
}}
"#
    )
}

pub fn run(cli: Cli) -> Result<i32> {
    match cli.cmd {
        Cmd::Init => init(),
        Cmd::Setup { yes } => crate::hook::setup(yes).map(|_| 0),
        Cmd::Repo {
            action: RepoAction::Add { url, name },
        } => repo_add(&url, name.as_deref()),
        Cmd::New {
            slug,
            text,
            repos,
            source,
        } => new(&slug, &text, &repos, source.as_deref()),
        Cmd::Add { slug, repos } => add(&slug, &repos),
        Cmd::Path { slug, root: _ } => {
            println!("{}", target_dir(slug.as_deref())?.display());
            Ok(0)
        }
        Cmd::Cd { slug, root: _ } => {
            let dir = target_dir(slug.as_deref())?;
            if std::env::var_os(SHELL_FUNCTION_ENV).is_none() {
                eprintln!("dk cd needs the shell function: add `eval \"$(dk shell-init zsh)\"` to your shell's rc file.");
            }
            println!("{}", dir.display());
            Ok(0)
        }
        Cmd::ShellInit { shell } => {
            if !matches!(shell.as_str(), "zsh" | "bash" | "sh") {
                bail!("supported shells: zsh, bash");
            }
            print!("{}", shell_function());
            if shell != "sh" {
                print!("{}", completion_registration(&shell)?);
            }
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
            if claude || opencode {
                let p = Project::find_cwd()?;
                bail!(
                    "the harness is set per project: harness = {:?} in docket.toml",
                    p.config.harness
                );
            }
            run_session(&slug, prompt.as_deref(), tui)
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
        Cmd::Web { print } => web(print),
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

fn repo_add(url: &str, name: Option<&str>) -> Result<i32> {
    let project = Project::find_cwd()?;
    eprintln!("cloning {url}…");
    let dir = crate::workspace::add_repo(&project, url, name)?;
    println!("Added {}.", dir.display());
    Ok(0)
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
             # repositories: folder with the repositories, bare clones (`dk repo add <url>`) or checkouts\n\
             # goals: folder for goal workspaces; overlays/<repo>/: files and setup.sh for new worktrees\n\
             # harness: the one harness this project's sessions run in: claude or opencode\n\
             # [repos.<name>] base = \"develop\"   to override a repository's base branch\n\
             # [harnesses.opencode] command = [\"ocenv\"]   to run a harness through a wrapper here (also: adapter, api, tui)\n\
             # [[on]] event = \"session.waiting\" run = \"...\"   to handle events\n{}",
            toml::to_string_pretty(&cfg)?
        );
        std::fs::write(&path, text)?;
        println!("Wrote {}.", path.display());
    }
    let project = Project::open(&root)?;
    if !project.root.join(&project.config.repositories).is_dir() {
        println!(
            "Note: no {}/ folder yet. Add repositories with `dk repo add <url>`, or set `repositories` in docket.toml.",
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
    let r = project_req(
        &project,
        "new",
        json!({"slug": slug, "text": text, "repos": repos, "source": source}),
    )?;
    println!(
        "Created goal {slug} ({}) in {}",
        r["handle"].as_str().unwrap_or(""),
        r["dir"].as_str().unwrap_or("")
    );
    for r in repos {
        println!("  {r}/  worktree on branch {slug}");
    }
    println!("Next: `dk run {slug}` to start an agent on it, or `dk cd {slug}`.");
    Ok(0)
}

fn add(goal_ref: &str, repos: &[String]) -> Result<i32> {
    let project = Project::find_cwd()?;
    let r = project_req(&project, "add", json!({"slug": goal_ref, "repos": repos}))?;
    let slug = r["slug"].as_str().unwrap_or(goal_ref);
    println!("Added to goal {slug}:");
    for r in repos {
        println!("  {r}/  worktree on branch {slug}");
    }
    Ok(0)
}

fn edit(slug: &str) -> Result<i32> {
    let p = Project::find_cwd()?;
    let dir = p.goal_ref(slug)?.dir;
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

fn run_session(goal_ref: &str, prompt: Option<&str>, in_tui: bool) -> Result<i32> {
    let project = Project::find_cwd()?;
    let goal = project.goal_ref(goal_ref)?;
    let slug = goal.file.slug.as_str();
    if goal.file.state != GoalState::Active {
        bail!("goal {slug} is not active ({:?})", goal.file.state);
    }
    let h = crate::harness::for_project(&project)?;
    let harness = h.name();
    let prompt = prompt.unwrap_or(DEFAULT_PROMPT);
    if in_tui {
        project_req(&project, "register", json!({}))?;
        let err = h
            .tui_new(prompt)
            .envs(goal.session_env())
            .current_dir(&goal.dir)
            .exec();
        bail!("starting {harness}: {err}");
    }
    eprintln!("starting a hosted {harness} session…");
    let r = project_req(&project, "run", json!({"slug": slug, "prompt": prompt}))?;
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

/// The command that resumes session `s` in this pane, with the project's harness.
fn resume_command(s: &SessionView, project: &Project) -> Result<Command> {
    let h = crate::harness::for_project(project)?;
    if s.harness != h.name() {
        bail!(
            "session {} belongs to {}; this project uses {}",
            s.handle,
            s.harness,
            h.name()
        );
    }
    Ok(h.tui_resume(&s.id))
}

fn open(handle: &str, cancel: bool) -> Result<i32> {
    let p = Project::find_cwd()?;
    let r = project_req(&p, "locate", json!({"session": handle}))?;
    let s: SessionView = serde_json::from_value(r["session"].clone())?;
    let env = r["goal_dir"]
        .as_str()
        .and_then(|d| crate::project::Goal::load(Path::new(d)).ok())
        .map(|g| g.session_env())
        .unwrap_or_default();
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
            let h = crate::harness::for_project(&p)?;
            let Some(mut cmd) = h.tui_attach(&s.id) else {
                bail!("{} cannot attach to a background session", h.name());
            };
            let err = cmd.envs(env).current_dir(&cwd).exec();
            bail!("attaching to the session: {err}")
        }
        "hosted" => {
            // Check before releasing it: a foreign hosted session cannot be resumed here.
            resume_command(&s, &p)?;
            if s.activity == "working" || s.activity == "waiting" {
                if cancel {
                    eprintln!("cancelling the running turn…");
                } else {
                    eprintln!("waiting for the running turn to end (Ctrl-C stops waiting; --cancel cuts it off)…");
                }
            }
            project_req(&p, "release", json!({"session": handle, "cancel": cancel}))?;
            let err = resume_command(&s, &p)?
                .envs(env.clone())
                .current_dir(&cwd)
                .exec();
            bail!("resuming the session: {err}")
        }
        _ => {
            let err = resume_command(&s, &p)?
                .envs(env.clone())
                .current_dir(&cwd)
                .exec();
            bail!("resuming the session: {err}")
        }
    }
}

fn done(goal_ref: &str, force: bool) -> Result<i32> {
    let project = Project::find_cwd()?;
    let slug = &project.goal_slug(goal_ref)?;
    let r = project_req(&project, "done", json!({"slug": slug, "force": force}))?;
    let reasons: Vec<String> = r["reasons"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if !r["closed"].as_bool().unwrap_or(false) {
        eprintln!("Not closing {slug}:");
        for x in &reasons {
            eprintln!("  - {x}");
        }
        eprintln!("Run `dk done {slug} --force` to close it anyway.");
        return Ok(1);
    }
    if !reasons.is_empty() {
        eprintln!("warning: closing anyway, although:");
        for x in &reasons {
            eprintln!("  - {x}");
        }
    }
    for n in r["notes"].as_array().cloned().unwrap_or_default() {
        println!("{}", n.as_str().unwrap_or(""));
    }
    if let Some(a) = r["archive"].as_str() {
        println!("Closed {slug}; its GOAL.md and records are in {a}.");
    }
    Ok(0)
}

fn web(print: bool) -> Result<i32> {
    request(json!({"cmd": "ping"}))?;
    let file = crate::paths::web_file();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let info: Value = loop {
        if let Some(v) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        {
            break v;
        }
        if std::time::Instant::now() > deadline {
            bail!(
                "dk serve has no web UI; see {}",
                crate::paths::server_log().display()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let url = format!(
        "{}/login?token={}",
        info["url"].as_str().unwrap_or(""),
        crate::web::token()?
    );
    if print {
        println!("{url}");
        return Ok(0);
    }
    let status = std::process::Command::new("open").arg(&url).status();
    if !matches!(status, Ok(s) if s.success()) {
        println!("Open {url}");
    }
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
