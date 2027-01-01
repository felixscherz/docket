//! The `dk` command line.

use crate::client::{request, request_exit, request_stream};
use crate::instance::{self, Recorded, Role};
use crate::protocol::{RepoArg, Request};
use anyhow::{anyhow, bail, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

#[derive(Parser)]
#[command(
    name = "dk",
    version = crate::BUILD,
    about = "docket: direct agent work through bots, workspaces and sessions"
)]
struct Cli {
    /// Do it on another machine (see `dk machine ls`); `all` lists what is on every one, for the `ls` commands.
    #[arg(long, value_name = "MACHINE")]
    on: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon in the foreground; `stop` or `restart` it, or show which one `dk` uses with `status`.
    Serve {
        #[arg(value_parser = ["stop", "restart", "status"])]
        action: Option<String>,
        /// With `status`: as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Make this folder a project where it is, as `dk project add .` does.
    Init {
        /// Name no repository, even in a clone.
        #[arg(long)]
        no_repo: bool,
    },
    /// Projects.
    Project {
        #[command(subcommand)]
        cmd: ProjectCmd,
    },
    /// Repositories of a project.
    Repo {
        #[command(subcommand)]
        cmd: RepoCmd,
    },
    /// Workspaces.
    Ws {
        #[command(subcommand)]
        cmd: WsCmd,
    },
    /// Bots.
    Bot {
        #[command(subcommand)]
        cmd: BotCmd,
    },
    /// Group chats with several bots.
    Group {
        #[command(subcommand)]
        cmd: GroupCmd,
    },
    /// The machines this docket is linked to.
    Machine {
        #[command(subcommand)]
        cmd: MachineCmd,
    },
    /// Print the `dk` skill, which explains how agents use `dk`.
    Skill,
    /// The harnesses a new session can use, and the launcher each one runs.
    Harness {
        #[command(subcommand)]
        cmd: HarnessCmd,
    },
    /// Sessions.
    Session {
        #[command(subcommand)]
        cmd: SessionCmd,
    },
    /// The PRs of workspaces, on GitHub through gh or on GitLab through glab.
    Pr {
        #[command(subcommand)]
        cmd: PrCmd,
    },
    /// Terminals in spaces, hosted by dk serve (a spike: docs/spikes/terminal.md).
    Term {
        #[command(subcommand)]
        cmd: TermCmd,
    },
    /// Send a message to a session or a bot; it waits while a turn runs. Prints the ID of the session it went to. To a
    /// group, post in it: that wakes the bots it mentions with @<name>, and prints the entry's number.
    Send {
        /// A session ID or handle, bot:<name> for the bot's main session, started if needed, or group:<name>.
        address: String,
        /// The text; `-` reads it from standard input.
        #[arg(required = true, allow_hyphen_values = true)]
        text: Vec<String>,
        /// Where the reply goes, instead of to you.
        #[arg(long)]
        reply_to: Option<String>,
        /// Tell you when the turn this starts ends, fails or waits on an answer.
        #[arg(long)]
        follow: bool,
    },
    /// Wake the session this runs in once, with a text: at a time, or when a command has ended. It returns at once, so
    /// end the turn after it. Prints the wake-up's ID.
    #[command(args_conflicts_with_subcommands = true)]
    Wake {
        #[command(subcommand)]
        cmd: Option<WakeCmd>,
        #[command(flatten)]
        when: WakeWhen,
        /// What to tell the session; `-` reads it from standard input.
        #[arg(required = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Send a notification (a `notify` event) from the caller.
    Notify {
        /// The person to tell, or `all` for everyone, instead of the one you work for.
        #[arg(long, value_name = "PERSON")]
        to: Option<String>,
        text: Vec<String>,
    },
    /// Stream snapshots of every bot, workspace and session, and every event, as JSON lines.
    Watch {
        /// Those of the linked machines too, each line with its machine.
        #[arg(long)]
        machines: bool,
    },
    /// An ACP agent on stdio that attaches to sessions hosted by dk serve.
    Acp {
        /// A session ID or handle, bot:<name>, project:<name|path>, or a workspace slug; without one, the space
        /// around the current directory.
        target: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// Inspect docket itself, without dk serve.
    Debug {
        #[command(subcommand)]
        cmd: DebugCmd,
    },
    /// The people of this docket: its owner, and those I share it with.
    Person {
        #[command(subcommand)]
        cmd: PersonCmd,
    },
    /// The far end of a link: joins stdin and stdout to dk serve.
    #[command(name = "__link", hide = true)]
    Link {
        /// The person the link belongs to; the owner when left out.
        #[arg(long = "as")]
        as_: Option<String>,
    },
    #[command(name = "__fake-agent", hide = true)]
    FakeAgent,
    #[command(name = "__notify", hide = true)]
    NotifyMac,
}

#[derive(Subcommand)]
enum MachineCmd {
    /// List the machines: name, state, since when, and build or what is wrong.
    Ls {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Link to the docket on a machine I reach with ssh; its name comes from there.
    Add {
        /// What ssh takes as a destination.
        destination: String,
        /// The dk there, when it is not found by itself.
        #[arg(long)]
        dk: Option<String>,
    },
    /// Unlink a machine. What runs there goes on.
    Rm { name: String },
    /// Show or set the name of this machine.
    Name { name: Option<String> },
}

#[derive(Subcommand)]
enum PersonCmd {
    /// Add a person who may use this docket from their own machine.
    Add {
        name: String,
        /// Their public ssh key, a .pub file or `-` for standard input: prints the line for ~/.ssh/authorized_keys.
        #[arg(long)]
        key: Option<String>,
    },
    /// List the people, with the machines they are linked from.
    Ls,
    /// Remove a person: their links end at once, and their work stays.
    Rm { name: String },
    /// Show or set the name of this docket's owner.
    Owner { name: Option<String> },
}

#[derive(Subcommand)]
enum DebugCmd {
    /// Print where docket's files are: the user configuration with the inventory.
    Paths,
}

#[derive(Subcommand)]
enum ProjectCmd {
    /// Create a project folder and clone its repositories, after checking that git can reach every one.
    New {
        name: String,
        /// Git URLs to clone, or paths of clones you have.
        sources: Vec<String>,
        /// The folder to make it in, instead of projects_dir (~/.docket/projects).
        #[arg(long = "in")]
        in_: Option<String>,
        #[arg(long)]
        harness: Option<String>,
    },
    /// Make an existing folder a project where it is: a clone, or a folder with clones directly inside it.
    Add {
        folder: String,
        /// Name no repository.
        #[arg(long)]
        no_repo: bool,
    },
    /// List every project with its repositories, workspaces and live sessions.
    Ls,
    /// Show where a project is configured: its files, inventory entry, repositories, harnesses and launchers.
    Show {
        /// A project name or path; the project around the current folder when left out.
        project: Option<String>,
    },
    /// Show a project's icon, or set it with flags.
    Icon {
        /// A project name or path; the project around the current folder when left out.
        project: Option<String>,
        #[command(flatten)]
        icon: IconArgs,
    },
}

/// The flags of `dk bot icon` and `dk project icon` (docs/specs/icons.md).
#[derive(clap::Args)]
struct IconArgs {
    /// red, orange, amber, olive, green, teal, sky, blue, violet, pink, or #rrggbb.
    #[arg(long)]
    color: Option<String>,
    /// One or two characters.
    #[arg(long)]
    text: Option<String>,
    /// An image; one outside the folder is copied to icon.<ext> in it.
    #[arg(long)]
    image: Option<String>,
    /// Go back to the default colour.
    #[arg(long)]
    no_color: bool,
    /// Go back to the default text.
    #[arg(long)]
    no_text: bool,
    /// Remove the image setting; the file stays.
    #[arg(long)]
    no_image: bool,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum RepoCmd {
    /// Add repositories to docket.toml: a URL is cloned to repositories/<name>, a path names an existing clone.
    Add {
        #[arg(required = true)]
        sources: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// Clone the repositories (every one when none is named) that have a url and no clone yet.
    Clone {
        repos: Vec<String>,
        #[arg(long)]
        project: Option<String>,
    },
}

#[derive(Subcommand)]
enum HarnessCmd {
    /// List the harnesses of a space (a workspace slug, bot:<name> or project:<name|path>), or of the project.
    Ls {
        space: Option<String>,
        #[arg(long)]
        project: Option<String>,
        /// Only those of the user configuration and the built-in ones.
        #[arg(long)]
        user: bool,
    },
}

#[derive(Subcommand)]
enum PrCmd {
    /// List the PRs of one workspace, or of every active one.
    Ls {
        /// A workspace slug.
        workspace: Option<String>,
        #[arg(long)]
        project: Option<String>,
        /// Ask the forge now instead of showing what was last known.
        #[arg(long)]
        refresh: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Wait until the checks of a workspace's PRs, or of one PR, are done. Exits with 0 when they passed, 2 when one
    /// failed, and 3 when there is nothing to wait for.
    Wait {
        /// A workspace slug or a PR's URL; the workspace of the current folder when left out.
        target: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
}

#[derive(Subcommand)]
enum TermCmd {
    /// Start a login shell in a space (a workspace slug, bot:<name> or project:<name|path>); attach to it from the GUI.
    New {
        space: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// List the terminals dk serve hosts.
    Ls,
    /// End a terminal.
    Kill { id: String },
}

#[derive(Subcommand)]
enum WsCmd {
    /// Create a workspace: a checkout per repository, its included files, then the project's setup.
    New {
        /// The slug; with --pr it defaults to pr-<number>.
        slug: Option<String>,
        /// A repository with a new branch, or <repo>=<branch> for an existing branch; repeated.
        #[arg(long = "repo")]
        repos: Vec<String>,
        /// The existing branch, in a project with one repository.
        #[arg(long)]
        branch: Option<String>,
        /// A PR or MR URL: its head branch in its repository.
        #[arg(long)]
        pr: Option<String>,
        /// The name of new branches (default: the slug).
        #[arg(long)]
        new_branch: Option<String>,
        /// The base branch.
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long = "ref")]
        ref_: Option<String>,
        /// Return once the checkouts are made; setup runs on in dk serve.
        #[arg(long)]
        no_wait: bool,
    },
    /// Add repositories to a workspace, then run setup over the whole workspace.
    Add {
        slug: String,
        /// <repo> or <repo>=<branch>.
        #[arg(required = true)]
        repos: Vec<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        no_wait: bool,
    },
    /// Run the project's setup again in a workspace.
    Setup {
        slug: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        no_wait: bool,
    },
    /// Show a workspace: its folder, its record and the end of setup.log. Outside a project, it is found by its slug
    /// in every project.
    Show {
        slug: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// List workspaces.
    Ls {
        #[arg(long)]
        project: Option<String>,
        /// Only what is for this person.
        #[arg(long = "for", value_name = "PERSON")]
        for_: Option<String>,
    },
    /// Delete a workspace, its sessions and its checkouts, even with unpushed work.
    Rm {
        /// A slug, or the path of a workspace folder.
        target: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        force: bool,
        /// Delete it although it is for another person.
        #[arg(long)]
        theirs: bool,
    },
}

#[derive(Subcommand)]
enum WakeCmd {
    /// List this session's wake-ups; outside a session, every one.
    Ls,
    /// Remove a wake-up, and end its command.
    Rm { id: String },
}

#[derive(clap::Args)]
#[group(required = true, multiple = false)]
struct WakeWhen {
    /// After a while: 90s, 30m, 2h or 3d.
    #[arg(long = "in", value_name = "DURATION")]
    in_: Option<String>,
    /// At a time: 17:30, or "2026-12-31 08:00", on this machine's clock.
    #[arg(long, value_name = "TIME")]
    at: Option<String>,
    /// When a command has ended, with its exit status and the end of its output. It runs in this folder.
    #[arg(long, value_name = "COMMAND")]
    after: Option<String>,
}

#[derive(Subcommand)]
enum GroupCmd {
    /// Make a group of these bots. A bot that makes one is in it too.
    New { name: String, bots: Vec<String> },
    /// List the groups: name, members and last entry.
    Ls {
        /// Closed ones too.
        #[arg(long)]
        all: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// The members, each with its session for the group and what it is doing.
    Show {
        name: String,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print what was said.
    Read {
        name: String,
        /// Only what came after this entry.
        #[arg(long, default_value_t = 0, value_name = "NUMBER")]
        since: u64,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Say whom a text would wake, without posting it.
    Wakes {
        name: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
    },
    /// Add bots.
    Add {
        name: String,
        #[arg(required = true)]
        bots: Vec<String>,
    },
    /// Take bots out, and end their sessions for the group.
    Drop {
        name: String,
        #[arg(required = true)]
        bots: Vec<String>,
    },
    /// End the bots' sessions for the group, and take no more entries.
    Close {
        name: String,
        /// Also when it is for another person.
        #[arg(long)]
        theirs: bool,
    },
    /// Take entries again in a closed group.
    Reopen { name: String },
    /// Delete the group and what was said in it, and end the bots' sessions for it.
    Rm {
        name: String,
        /// Also when it is for another person.
        #[arg(long)]
        theirs: bool,
    },
}

#[derive(Subcommand)]
enum BotCmd {
    /// Create a bot folder and add it to the inventory.
    New {
        name: String,
        /// What the bot does, for whom, and what it may do on its own; `-` reads it from standard input.
        #[arg(long, allow_hyphen_values = true)]
        role: Option<String>,
        /// The folder to make it in, instead of bots_dir (~/.docket/bots).
        #[arg(long = "in")]
        in_: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        harness: Option<String>,
        /// The icon's colour: red, orange, amber, olive, green, teal, sky, blue, violet, pink, or #rrggbb.
        #[arg(long)]
        color: Option<String>,
        /// The icon's text: one or two characters.
        #[arg(long)]
        text: Option<String>,
        /// The icon's image, copied into the bot's folder.
        #[arg(long)]
        image: Option<String>,
    },
    /// Show a bot's icon, or set it with flags.
    Icon {
        name: String,
        #[command(flatten)]
        icon: IconArgs,
    },
    /// Add an existing bot folder to the inventory.
    Add { path: String },
    /// List bots.
    Ls,
    /// Remove a bot from the inventory (and with --delete, its folder).
    Rm {
        name: String,
        #[arg(long)]
        delete: bool,
        #[arg(long)]
        force: bool,
    },
    /// Resume or start the bot's main session.
    Start {
        name: String,
        /// A message to send it, as `dk send` does; `-` reads it from standard input.
        #[arg(long, allow_hyphen_values = true)]
        prompt: Option<String>,
        /// Where the reply to the prompt goes, instead of to you.
        #[arg(long, requires = "prompt")]
        reply_to: Option<String>,
        /// Tell you when the turn this starts ends, fails or waits on an answer.
        #[arg(long, requires = "prompt")]
        follow: bool,
    },
    /// Stop the main session and start a new one.
    Clear { name: String },
}

#[derive(Subcommand)]
enum SessionCmd {
    /// Start a session in a space: bot:<name>, project:<name|path> (in the project folder), or a workspace slug.
    New {
        space: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        harness: Option<String>,
        #[arg(long)]
        fork: Option<String>,
        /// A message to send it, as `dk send` does; `-` reads it from standard input.
        #[arg(long, allow_hyphen_values = true)]
        prompt: Option<String>,
        /// Where the reply to the prompt goes, instead of to you.
        #[arg(long, requires = "prompt")]
        reply_to: Option<String>,
        /// Tell you when the turn this starts ends, fails or waits on an answer.
        #[arg(long, requires = "prompt")]
        follow: bool,
    },
    /// List sessions, of one space (bot:<name>, project:<name|path> or a workspace slug) or of every one.
    Ls {
        space: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        all: bool,
        /// Only what is for this person.
        #[arg(long = "for", value_name = "PERSON")]
        for_: Option<String>,
    },
    /// Describe a session: its state, its space and the other sessions there. In a session, without an ID, this one.
    Show {
        /// A session ID or handle; the session this command runs in when left out.
        id: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// The agent's text from the last turn and any open request.
    Read {
        id: String,
        #[arg(long)]
        all: bool,
    },
    /// Wait until the turn ends (0), the session waits on an answer (2), timeout (3), or it is not running (4).
    Wait {
        id: String,
        #[arg(long)]
        timeout: Option<f64>,
    },
    /// Answer the open permission request (option ID or number) or question (text or JSON).
    Answer { id: String, answer: Vec<String> },
    /// Stop a session.
    Stop {
        id: String,
        /// Stop it although it is for another person.
        #[arg(long)]
        theirs: bool,
    },
    /// Hand the session to its harness's TUI for good, and open the TUI here.
    Open { id: String },
    /// Write the session export.
    Export {
        id: String,
        #[arg(long)]
        out: Option<String>,
    },
}

pub fn main() -> i32 {
    let cli = Cli::parse();
    if let Cmd::Skill = cli.cmd {
        // Needs no docket, so it comes before finding one. A closed pipe, as with `| head`, is no failure.
        use std::io::Write;
        let _ = std::io::stdout().write_all(crate::awareness::skill().as_bytes());
        return 0;
    }
    let role = match &cli.cmd {
        Cmd::Serve { action: None, .. } => Role::Daemon,
        _ => Role::Client,
    };
    if let Err(e) = instance::init(role) {
        eprintln!("dk: {e:#}");
        return 1;
    }
    let internal = std::env::args().nth(1).is_some_and(|a| a.starts_with("__"));
    if !internal && instance::uses_development_instance() {
        let name = instance::development_name(instance::current()).unwrap_or_default();
        eprintln!("dk: development docket {name}");
    }
    match on_machine(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("dk: {e:#}");
            1
        }
    }
}

/// Run a command where `--on` says (docs/specs/machines.md).
fn on_machine(cli: Cli) -> Result<i32> {
    let Some(on) = cli.on.clone() else {
        return run(cli);
    };
    let elsewhere = match &cli.cmd {
        Cmd::Serve { .. }
        | Cmd::Machine { .. }
        | Cmd::Person { .. }
        | Cmd::Debug { .. }
        | Cmd::Init { .. }
        | Cmd::Wake { cmd: None, .. }
        | Cmd::Link { .. }
        | Cmd::FakeAgent
        | Cmd::NotifyMac => bail!("--on does not go with this command; run it on {on}"),
        Cmd::Session {
            cmd: SessionCmd::Open { .. },
        } => bail!(
            "a session is opened in a terminal on its own machine; run dk session open on {on}"
        ),
        c => c,
    };
    if on != "all" {
        crate::client::set_machine(&on);
        return run(cli);
    }
    let machines = request(Request::MachineLs)?;
    let mut code = 1;
    for m in machines.as_array().into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or("");
        if m["dialled_this"] == true {
            continue;
        }
        if m["state"] != "connected" {
            eprintln!(
                "dk: {name} is away: {}",
                m["reason"].as_str().unwrap_or("still connecting")
            );
            continue;
        }
        crate::client::set_machine(name);
        let ls = match elsewhere {
            Cmd::Bot { cmd: BotCmd::Ls } => bot(BotCmd::Ls),
            Cmd::Project {
                cmd: ProjectCmd::Ls,
            } => project(ProjectCmd::Ls),
            Cmd::Ws {
                cmd: WsCmd::Ls { project, for_ },
            } => ws(WsCmd::Ls {
                project: project.clone(),
                for_: for_.clone(),
            }),
            Cmd::Session {
                cmd:
                    SessionCmd::Ls {
                        space,
                        project,
                        all,
                        for_,
                    },
            } => session(SessionCmd::Ls {
                space: space.clone(),
                project: project.clone(),
                all: *all,
                for_: for_.clone(),
            }),
            Cmd::Pr {
                cmd:
                    PrCmd::Ls {
                        workspace: None,
                        project,
                        refresh,
                        json: false,
                    },
            } => pr(PrCmd::Ls {
                workspace: None,
                project: project.clone(),
                refresh: *refresh,
                json: false,
            }),
            Cmd::Group {
                cmd: GroupCmd::Ls { all, json: false },
            } => group(GroupCmd::Ls {
                all: *all,
                json: false,
            }),
            _ => bail!(
                "--on all goes with dk bot ls, dk group ls, dk project ls, dk ws ls, dk session ls and dk pr ls"
            ),
        };
        match ls {
            Ok(_) => code = 0,
            Err(e) => eprintln!("dk: {e:#}"),
        }
    }
    Ok(code)
}

fn machine(cmd: MachineCmd) -> Result<i32> {
    match cmd {
        MachineCmd::Ls { json } => {
            let v = request(Request::MachineLs)?;
            if json {
                print_data(&v);
                return Ok(0);
            }
            for m in v.as_array().into_iter().flatten() {
                println!("{}", machine_line(m));
            }
            Ok(0)
        }
        MachineCmd::Add { destination, dk } => {
            // Before ssh asks for anything.
            request(Request::Ping)?;
            let (theirs, found) = crate::machines::probe(&destination, dk.as_deref())?;
            let name = theirs.name;
            let said = request(Request::MachineAdd {
                name: name.clone(),
                ssh: destination,
                dk: (found != "dk").then_some(found),
            })?;
            print_data(&said);
            // dk serve dials without asking anything, which may fail where my terminal did not.
            let mut now = Value::Null;
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let all = request(Request::MachineLs)?;
                now = all
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|m| m["name"] == name.as_str() && m["dialled_this"] != true)
                    .cloned()
                    .unwrap_or_default();
                if now["state"] == "connected" || now["state"] == "away" {
                    break;
                }
            }
            println!("{}", machine_line(&now));
            if now["shared"] == true {
                println!(
                    "{name} is shared: others work there too, and nothing on it can ask this machine for anything"
                );
            }
            Ok(if now["state"] == "away" { 1 } else { 0 })
        }
        MachineCmd::Rm { name } => simple(Request::MachineRm { name }),
        MachineCmd::Name { name } => simple(Request::MachineName { name }),
    }
}

fn person(cmd: PersonCmd) -> Result<i32> {
    match cmd {
        PersonCmd::Add { name, key } => {
            let key = match key.as_deref() {
                None => None,
                Some("-") => Some(std::io::read_to_string(std::io::stdin())?),
                Some(f) => {
                    let e = |e| anyhow!("reading {f}: {e}");
                    Some(std::fs::read_to_string(f).map_err(e)?)
                }
            };
            // As it is: what docket prints of other sentences could change in a key.
            let v = request(Request::PersonAdd { name, key })?;
            println!("{}", v.as_str().unwrap_or(""));
            Ok(0)
        }
        PersonCmd::Ls => {
            for p in request(Request::PersonLs)?.as_array().into_iter().flatten() {
                let machines: Vec<&str> = p["machines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let what = match (p["owner"] == true, machines.is_empty()) {
                    (true, true) => "owner".to_string(),
                    (true, false) => format!("owner, linked from {}", machines.join(", ")),
                    (false, true) => "not linked".into(),
                    (false, false) => format!("linked from {}", machines.join(", ")),
                };
                let text = |k: &str| p[k].as_str().unwrap_or("").to_string();
                println!("{:<16} {:<20} {what}", text("name"), text("shown"));
            }
            Ok(0)
        }
        PersonCmd::Rm { name } => simple(Request::PersonRm { name }),
        PersonCmd::Owner { name } => simple(Request::PersonOwner { name }),
    }
}

fn machine_line(m: &Value) -> String {
    let text = |k: &str| m[k].as_str().unwrap_or("");
    let state = if m["this"] == true {
        "this machine"
    } else {
        text("state")
    };
    let what = match text("reason") {
        "" if m["dialled_this"] == true => {
            format!("{}, linked from there by {}", text("build"), text("person"))
        }
        "" if m["shared"] == true && m["this"] != true => {
            format!("as {}, {}", text("you"), text("build"))
        }
        "" => text("build").to_string(),
        r => r.to_string(),
    };
    format!(
        "{:<16} {state:<12} {:<20} {what}",
        text("name"),
        text("since")
    )
    .trim_end()
    .to_string()
}

/// A name, ID or address with its machine, when one was named.
fn q(v: &Value) -> String {
    crate::client::named(v.as_str().unwrap_or(""))
}

/// ` on <machine>` after what is no name.
fn on_which() -> String {
    crate::client::machine()
        .map(|m| format!(" on {m}"))
        .unwrap_or_default()
}

fn print_data(v: &Value) {
    match v {
        Value::String(s) => println!("{}", crate::client::named_in(s, &[])),
        Value::Null => {}
        other => println!(
            "{}",
            serde_json::to_string_pretty(other).unwrap_or_default()
        ),
    }
}

/// `dk watch`: print the stream until `dk serve` stops.
fn watch(machines: bool) -> Result<i32> {
    use std::io::{BufRead, Write};
    let mut stream = crate::client::connect()?;
    let mut line = serde_json::to_vec(&crate::client::line(Request::Watch { machines })?)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    let mut out = std::io::stdout().lock();
    for l in std::io::BufReader::new(stream).lines() {
        let Ok(l) = l else { break };
        // Another machine that cannot be reached.
        if l.contains("\"fatal\"") {
            let v: Value = serde_json::from_str(&l)?;
            if v["type"] == "fatal" {
                bail!("{}", v["message"].as_str().unwrap_or(""));
            }
        }
        if writeln!(out, "{l}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    Ok(0)
}

fn simple(req: Request) -> Result<i32> {
    print_data(&request(req)?);
    Ok(0)
}

fn print_message(v: &Value) {
    let name = v["name"].as_str().unwrap_or("");
    println!(
        "{}",
        crate::client::named_in(v["message"].as_str().unwrap_or(""), &[name])
    );
}

/// Print the message about a bot or project that was made.
fn made(req: Request) -> Result<i32> {
    let v = request(req)?;
    print_message(&v);
    Ok(0)
}

/// Print the data; exit with the code `dk serve` gives.
fn with_exit(req: Request) -> Result<i32> {
    let (v, code) = request_exit(req)?;
    print_data(&v);
    Ok(code.unwrap_or(0))
}

fn run(cli: Cli) -> Result<i32> {
    match cli.cmd {
        Cmd::Serve { action, json } => serve(action, json),
        Cmd::Init { no_repo } => made(Request::ProjectAdd {
            path: ".".into(),
            no_repo,
        }),
        Cmd::Repo {
            cmd:
                RepoCmd::Add {
                    sources,
                    name,
                    project,
                },
        } => with_exit(Request::RepoAdd {
            sources,
            name,
            project,
        }),
        Cmd::Repo {
            cmd: RepoCmd::Clone { repos, project },
        } => with_exit(Request::RepoClone { repos, project }),
        Cmd::Ws { cmd } => ws(cmd),
        Cmd::Project { cmd } => project(cmd),
        Cmd::Bot { cmd } => bot(cmd),
        Cmd::Session { cmd } => session(cmd),
        Cmd::Pr { cmd } => pr(cmd),
        Cmd::Skill => unreachable!("printed before finding a docket"),
        Cmd::Harness {
            cmd:
                HarnessCmd::Ls {
                    space,
                    project,
                    user,
                },
        } => {
            let v = request(Request::HarnessLs {
                space,
                project,
                user,
            })?;
            for h in v["harnesses"].as_array().cloned().unwrap_or_default() {
                let mark = if h["default"] == true { "*" } else { " " };
                let what = match h["acp"].as_array() {
                    Some(a) => a
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                    None => h["error"].as_str().unwrap_or("").to_string(),
                };
                println!(
                    "{mark} {:<14} {:<8} {what}",
                    h["name"].as_str().unwrap_or(""),
                    h["source"].as_str().unwrap_or("")
                );
            }
            Ok(0)
        }
        Cmd::Term { cmd } => term(cmd),
        Cmd::Send {
            address,
            text,
            reply_to,
            follow,
        } => send(address, text, reply_to, follow),
        Cmd::Wake { cmd: Some(cmd), .. } => wake_cmd(cmd),
        Cmd::Wake {
            cmd: None,
            when,
            text,
        } => wake(when, text),
        Cmd::Notify { to, text } => simple(Request::Notify {
            to,
            text: text.join(" "),
        }),
        Cmd::Watch { machines } => watch(machines),
        Cmd::Group { cmd } => group(cmd),
        Cmd::Machine { cmd } => machine(cmd),
        Cmd::Person { cmd } => person(cmd),
        Cmd::Link { as_ } => crate::machines::far_end(as_),
        Cmd::Acp { target, project } => crate::acp_agent::run(target, project),
        Cmd::Debug {
            cmd: DebugCmd::Paths,
        } => debug_paths(),
        Cmd::FakeAgent => Ok(crate::fake_agent::run()),
        Cmd::NotifyMac => Ok(crate::events::notify_mac()),
    }
}

/// The text of `--prompt`: `-` reads it from standard input, as `dk send` does.
fn prompt_text(prompt: Option<String>) -> Result<Option<String>> {
    match prompt.as_deref() {
        Some("-") => Ok(Some(std::io::read_to_string(std::io::stdin())?)),
        _ => Ok(prompt),
    }
}

/// `dk send`. Words after the text's first are text, so that a text may start with `-`; only a last `--reply-to
/// <address>` and `--follow`, in either order, are still flags.
fn send(
    to: String,
    mut words: Vec<String>,
    mut reply_to: Option<String>,
    mut follow: bool,
) -> Result<i32> {
    loop {
        let n = words.len();
        if !follow && n >= 2 && words[n - 1] == "--follow" {
            follow = true;
            words.pop();
        } else if reply_to.is_none() && n >= 2 && words[n - 2] == "--reply-to" {
            reply_to = words.pop();
            words.pop();
        } else if let (None, Some(a)) = (
            &reply_to,
            words.last().and_then(|w| w.strip_prefix("--reply-to=")),
        ) {
            reply_to = Some(a.to_string());
            words.pop();
        } else {
            break;
        }
    }
    let text = if words == ["-"] {
        std::io::read_to_string(std::io::stdin())?
    } else {
        words.join(" ")
    };
    let bot = to.starts_with("bot:").then(|| to.clone());
    let v = request(Request::Send {
        to,
        text,
        reply_to,
        follow,
    })?;
    if let Some(n) = v["n"].as_u64() {
        println!("{n}");
        let names = |k: &str| -> Vec<String> {
            let l = v[k].as_array().into_iter().flatten();
            l.filter_map(|b| b.as_str().map(str::to_string)).collect()
        };
        let woke = match names("woke").as_slice() {
            [] => "nobody".to_string(),
            l => l.join(", "),
        };
        eprintln!(
            "posted to {} as {n}; woke {woke}",
            crate::client::named(&format!("group:{}", v["group"].as_str().unwrap_or("")))
        );
        if !names("told").is_empty() {
            eprintln!("notified {}", names("told").join(", "));
        }
        for note in names("notes") {
            eprintln!("{note}");
        }
        return Ok(0);
    }
    match v["id"].as_str() {
        // The ID alone is on stdout, for scripts.
        Some(id) => {
            let id = crate::client::named(id);
            println!("{id}");
            match bot {
                Some(bot) => eprintln!("sent to {} (session {id})", crate::client::named(&bot)),
                None => eprintln!("sent to session {id}"),
            }
        }
        None => eprintln!(
            "queued for {}, which cannot run now: {}",
            q(&v["queued"]),
            v["reason"].as_str().unwrap_or("")
        ),
    }
    Ok(0)
}

/// `dk wake`.
fn wake(when: WakeWhen, text: Vec<String>) -> Result<i32> {
    let text = if text == ["-"] {
        std::io::read_to_string(std::io::stdin())?
    } else {
        text.join(" ")
    };
    let v = request(Request::Wake {
        r#in: when.in_,
        at: when.at,
        after: when.after,
        text,
    })?;
    // The ID alone is on stdout, for scripts.
    println!("{}", v["id"].as_str().unwrap_or(""));
    match v["at"].as_str() {
        Some(at) => eprintln!("wakes this session at {at}"),
        None => eprintln!("wakes this session when the command has ended"),
    }
    Ok(0)
}

fn wake_cmd(cmd: WakeCmd) -> Result<i32> {
    match cmd {
        WakeCmd::Ls => {
            let v = request(Request::WakeLs)?;
            for w in v.as_array().into_iter().flatten() {
                let when = match (w["at"].as_str(), w["after"].as_str()) {
                    (Some(at), _) => format!("at {at}"),
                    (None, after) => format!("after {}", shell_word(after.unwrap_or(""))),
                };
                let text = w["text"].as_str().unwrap_or("");
                println!(
                    "{:<14} {:<14} {when}  {}",
                    q(&w["id"]),
                    q(&w["to"]),
                    text.lines().next().unwrap_or("")
                );
            }
            Ok(0)
        }
        WakeCmd::Rm { id } => simple(Request::WakeRm { id }),
    }
}

/// `dk debug paths`: one `<label>  <path>` line per file, resolved here as dk serve resolves them.
fn debug_paths() -> Result<i32> {
    let paths = [("config", crate::paths::user_config())];
    let width = paths.iter().map(|(l, _)| l.len()).max().unwrap_or(0);
    for (label, path) in paths {
        println!("{label:<width$}  {}", path.display());
    }
    Ok(0)
}

/// Refuse to end the daemon this command runs in.
fn refuse_inside(action: &str) -> Result<()> {
    if !instance::inside() {
        return Ok(());
    }
    let what = match std::env::var("DOCKET_SESSION") {
        Ok(s) if !s.is_empty() => "session",
        _ => "terminal",
    };
    bail!("dk serve {action} would end the {what} it runs in; run it outside docket")
}

/// `dk serve status`: which docket `dk` uses, and its daemon when one answers.
fn serve_status(as_json: bool) -> Result<i32> {
    let i = instance::current();
    let mut v = json!({
        "instance": instance::development_name(i).unwrap_or_else(|| "installed".into()),
        "socket": i.socket,
        "chosen_by": i.chosen.as_str(),
        "running": false,
        "config": i.config,
    });
    if let Some(r) = Recorded::read(&i.state) {
        v["binary"] = json!(r.binary);
        v["config"] = json!(r.config);
    }
    if crate::client::connect().is_ok() {
        v["running"] = json!(true);
        if let Value::Object(d) = request(Request::Status)? {
            v.as_object_mut().expect("an object").extend(d);
        }
    }
    let running = v["running"] == true;
    if as_json {
        print_data(&v);
    } else {
        let text = |k: &str| v[k].as_str().unwrap_or("unknown").to_string();
        println!("instance   {}", text("instance"));
        println!("chosen by  {}", text("chosen_by"));
        println!("socket     {}", text("socket"));
        match running {
            true => println!(
                "daemon     process {}, version {}",
                v["pid"],
                text("version")
            ),
            false => println!("daemon     not running"),
        }
        println!("binary     {}", text("binary"));
        println!("config     {}", text("config"));
    }
    Ok(if running { 0 } else { 1 })
}

fn serve(action: Option<String>, as_json: bool) -> Result<i32> {
    if as_json && action.as_deref() != Some("status") {
        bail!("--json goes with dk serve status");
    }
    if let Some(a @ ("stop" | "restart")) = action.as_deref() {
        refuse_inside(a)?;
    }
    match action.as_deref() {
        Some("status") => serve_status(as_json),
        None => {
            if std::env::var_os("DOCKET_SESSION").is_some() {
                bail!("dk serve refuses to start inside a session (DOCKET_SESSION is set)");
            }
            instance::make_folder()?;
            instance::prepare_daemon();
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(crate::server::serve())?;
            Ok(0)
        }
        Some("stop") => {
            request(Request::Stop)?;
            crate::daemon::wait_gone()?;
            println!("dk serve stopped");
            Ok(0)
        }
        Some("restart") => {
            let i = instance::current();
            let recorded = Recorded::read(&i.state);
            let mut binary = std::env::current_exe()?;
            // An installed dk does not take a development instance over.
            if let (None, Some(r)) = (&i.dev, &recorded) {
                if r.target.is_some() {
                    if !r.binary.is_file() {
                        bail!(
                            "the development build {} of this docket is gone; build it again, or stop this docket \
                             with dk serve stop",
                            r.binary.display()
                        );
                    }
                    binary = r.binary.clone();
                }
            }
            let mut config = i.config.clone();
            if crate::client::connect().is_ok() {
                if let Some(r) = recorded {
                    config = r.config;
                }
                request(Request::Stop)?;
                crate::daemon::wait_gone()?;
            }
            crate::daemon::start(&binary, &config, &[])?;
            println!(
                "dk serve restarted; it logs to {}",
                crate::paths::server_log().display()
            );
            Ok(0)
        }
        _ => unreachable!(),
    }
}

/// Is a `dk ws rm` argument a path (with `/`, from `~`, or `.` or `..`) rather than a slug?
fn is_path_arg(s: &str) -> bool {
    s.contains('/') || s.starts_with('~') || s == "." || s == ".."
}

fn ws(cmd: WsCmd) -> Result<i32> {
    match cmd {
        WsCmd::New {
            slug,
            repos,
            branch,
            pr,
            new_branch,
            base,
            project,
            title,
            ref_,
            no_wait,
        } => {
            let v = request_stream(Request::WsNew {
                slug,
                repos: repos.iter().map(|r| RepoArg::parse(r)).collect(),
                branch,
                pr,
                new_branch,
                base,
                project,
                title,
                r#ref: ref_,
                no_wait,
            })?;
            match &v {
                Value::String(s) => println!("{s}"),
                _ => println!(
                    "created workspace {} in {}",
                    q(&v["slug"]),
                    v["dir"].as_str().unwrap_or("")
                ),
            }
            Ok(0)
        }
        WsCmd::Add {
            slug,
            repos,
            project,
            no_wait,
        } => {
            print_data(&request_stream(Request::WsAdd {
                slug,
                repos: repos.iter().map(|r| RepoArg::parse(r)).collect(),
                project,
                no_wait,
            })?);
            Ok(0)
        }
        WsCmd::Setup {
            slug,
            project,
            no_wait,
        } => {
            print_data(&request_stream(Request::WsSetup {
                slug,
                project,
                no_wait,
            })?);
            Ok(0)
        }
        WsCmd::Show { slug, project } => {
            let v = request(Request::WsShow { slug, project })?;
            println!("{}", v["dir"].as_str().unwrap_or(""));
            if let Ok(t) = toml::to_string(&v["record"]) {
                print!("{t}");
            }
            let log = v["setup_log"].as_array().cloned().unwrap_or_default();
            if !log.is_empty() {
                println!("\nsetup.log (last {} lines):", log.len());
                for l in log {
                    println!("{}", l.as_str().unwrap_or(""));
                }
            }
            Ok(0)
        }
        WsCmd::Ls { project, for_ } => {
            let v = request(Request::WsLs {
                project,
                r#for: for_,
            })?;
            for p in v.as_array().cloned().unwrap_or_default() {
                println!("{}{}", p["project"].as_str().unwrap_or(""), on_which());
                if let Some(why) = p["unreadable"].as_str() {
                    println!("  (the project is unreadable: {why})");
                }
                for w in p["workspaces"].as_array().cloned().unwrap_or_default() {
                    let state = match w["state"].as_str() {
                        Some("creating") => "incomplete (creating)",
                        Some(s) => s,
                        None => "?",
                    };
                    let repos: Vec<String> = w["repos"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|r| r.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    println!(
                        "  {:<24} {:<22} {:<14} for {:<10} sessions {:<3} {}",
                        q(&w["slug"]),
                        state,
                        q(&w["created_by"]),
                        w["for"].as_str().unwrap_or("-"),
                        w["sessions"].as_u64().unwrap_or(0),
                        repos.join(",")
                    );
                }
            }
            Ok(0)
        }
        WsCmd::Rm {
            target,
            project,
            force,
            theirs,
        } => {
            let (slug, path) = if is_path_arg(&target) {
                (None, Some(target))
            } else {
                (Some(target), None)
            };
            simple(Request::WsRm {
                slug,
                path,
                project,
                force,
                theirs,
            })
        }
    }
}

fn pr(cmd: PrCmd) -> Result<i32> {
    let (workspace, project, refresh, as_json) = match cmd {
        PrCmd::Ls {
            workspace,
            project,
            refresh,
            json,
        } => (workspace, project, refresh, json),
        PrCmd::Wait { target, project } => {
            let (v, code) = request_exit(Request::PrWait { target, project })?;
            for p in v.as_array().into_iter().flatten() {
                println!("{:<9}  {}", text(&p["outcome"]), text(&p["url"]));
            }
            if v.as_array().is_some_and(Vec::is_empty) {
                println!("no open PR");
            }
            return Ok(code.unwrap_or(0));
        }
    };
    let v = request(Request::PrLs {
        workspace,
        project,
        refresh,
    })?;
    if as_json {
        print_data(&v);
        return Ok(0);
    }
    for w in v.as_array().into_iter().flatten() {
        println!("{}", q(&w["workspace"]));
        if let Some(e) = w["error"].as_str() {
            println!("  error: {e}");
        }
        let prs = w["prs"].as_array().cloned().unwrap_or_default();
        for p in &prs {
            let state = match text(&p["state"]) {
                "open" if p["draft"] == true => "draft",
                s => s,
            };
            let mut more: Vec<String> = Vec::new();
            if p["state"] == "open" {
                let checks = p["checks"].as_str().map(|c| format!("checks {c}"));
                more.extend(checks);
                more.extend(p["review"].as_str().map(|r| r.replace('_', " ")));
            }
            println!(
                "  {:<12} #{:<5} {state:<7} {:<32} {}  {}  (seen {})",
                p["repo"].as_str().unwrap_or("-"),
                p["number"],
                more.join(", "),
                text(&p["title"]),
                text(&p["url"]),
                p["seen"].as_str().map(clock).unwrap_or("never".into()),
            );
            if let Some(e) = p["error"].as_str() {
                println!("  {:<12} error: {e}", "");
            }
        }
        let repos = w["repos"].as_object();
        for (repo, r) in repos.into_iter().flatten() {
            if let Some(e) = r["error"].as_str() {
                println!("  {repo:<12} error: {e}");
            } else if let Some(n) = r["note"].as_str() {
                println!("  {repo:<12} {n}");
            } else if !prs.iter().any(|p| p["repo"] == **repo) {
                println!("  {repo:<12} no PR for {}", text(&r["branch"]));
            }
        }
        if repos.is_none_or(|r| r.is_empty()) && prs.is_empty() {
            println!("  not looked at yet");
        }
    }
    Ok(0)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// A time as the clock here has it.
fn clock(time: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(time)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| time.into())
}

fn term(cmd: TermCmd) -> Result<i32> {
    match cmd {
        TermCmd::New { space, project } => {
            let v = request(Request::TermNew {
                space,
                project,
                cols: None,
                rows: None,
            })?;
            println!("started terminal {} in {}", q(&v["id"]), q(&v["space"]));
            Ok(0)
        }
        TermCmd::Ls => {
            let v = request(Request::TermLs)?;
            for t in v.as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<10} {:<30} {:<22} {}",
                    q(&t["id"]),
                    q(&t["space"]),
                    t["created"].as_str().unwrap_or(""),
                    q(&t["by"])
                );
            }
            Ok(0)
        }
        TermCmd::Kill { id } => simple(Request::TermKill { id }),
    }
}

/// `dk bot icon` and `dk project icon`: set what the flags say, if any, and print the icon.
fn icon(space: String, args: IconArgs) -> Result<i32> {
    let clear: Vec<String> = [
        (args.no_color, "color"),
        (args.no_text, "text"),
        (args.no_image, "image"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, k)| k.to_string())
    .collect();
    let (color, text, image) = (args.color, args.text, args.image);
    let v = if color.is_none() && text.is_none() && image.is_none() && clear.is_empty() {
        request(Request::IconShow { space })?
    } else {
        request(Request::IconSet {
            space,
            color,
            text,
            image,
            clear,
        })?
    };
    if args.json {
        print_data(&v);
        return Ok(0);
    }
    let from = |k: &str| {
        if v["settings"][k].is_null() {
            " (default)"
        } else {
            ""
        }
    };
    let icon = &v["icon"];
    println!(
        "text   {}{}",
        icon["text"].as_str().unwrap_or(""),
        from("text")
    );
    println!(
        "color  {}{}",
        icon["color"].as_str().unwrap_or(""),
        from("color")
    );
    let image = match &v["settings"]["image"] {
        Value::Null => "-".to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    println!("image  {image}");
    if let Some(p) = icon["problem"].as_str() {
        println!("problem: {p}");
    }
    Ok(0)
}

fn project(cmd: ProjectCmd) -> Result<i32> {
    match cmd {
        ProjectCmd::New {
            name,
            sources,
            in_,
            harness,
        } => {
            let v = request_stream(Request::ProjectNew {
                name,
                sources,
                r#in: in_,
                harness,
            })?;
            print_message(&v);
            if let Some(p) = v["problem"].as_str() {
                eprintln!("dk: {p}");
                return Ok(1);
            }
            Ok(0)
        }
        ProjectCmd::Add { folder, no_repo } => made(Request::ProjectAdd {
            path: folder,
            no_repo,
        }),
        ProjectCmd::Icon {
            project,
            icon: args,
        } => {
            let p = match project {
                Some(p) => p,
                None if crate::client::machine().is_some() => {
                    bail!("name the project{}", on_which())
                }
                None => crate::inventory::find_project_from(&std::env::current_dir()?)?
                    .ok_or_else(|| anyhow!("no project; run it in a project or name one"))?
                    .display()
                    .to_string(),
            };
            icon(format!("project:{p}"), args)
        }
        ProjectCmd::Show { project } => simple(Request::ProjectShow { project }),
        ProjectCmd::Ls => {
            let v = request(Request::ProjectLs)?;
            for p in v.as_array().cloned().unwrap_or_default() {
                let name = crate::client::named(p["name"].as_str().unwrap_or("?"));
                let path = p["path"].as_str().unwrap_or("");
                match p["status"].as_str() {
                    Some("ok") => {
                        let repos: Vec<String> = p["repos"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|r| {
                                        let n = r["name"].as_str().unwrap_or("?");
                                        if r["cloned"] == false {
                                            format!("{n} (not cloned)")
                                        } else {
                                            n.to_string()
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let repos = if repos.is_empty() {
                            "-".to_string()
                        } else {
                            repos.join(",")
                        };
                        println!(
                            "{name:<16} {path}  repos {repos}  workspaces {}  sessions {}  harness {}",
                            p["workspaces"],
                            p["sessions"],
                            p["harness"].as_str().unwrap_or("-")
                        );
                    }
                    st => println!(
                        "{name:<16} {path}  {}: {}",
                        st.unwrap_or("?"),
                        p["reason"].as_str().unwrap_or("")
                    ),
                }
            }
            Ok(0)
        }
    }
}

fn group(cmd: GroupCmd) -> Result<i32> {
    let print_json = |v: &Value| -> Result<i32> {
        println!("{}", serde_json::to_string_pretty(v)?);
        Ok(0)
    };
    let members = |v: Value| -> Result<i32> {
        let l: Vec<&str> = v.as_array().into_iter().flatten().map(text).collect();
        println!("{}", l.join(" "));
        Ok(0)
    };
    match cmd {
        GroupCmd::New { name, bots } => simple(Request::GroupNew {
            name,
            members: bots,
        }),
        GroupCmd::Ls { all, json } => {
            let v = request(Request::GroupLs { all })?;
            if json {
                return print_json(&v);
            }
            for g in v.as_array().into_iter().flatten() {
                let name = crate::client::named(text(&g["name"]));
                if let Some(e) = g["error"].as_str() {
                    println!("{name:<16} {e}");
                    continue;
                }
                let l: Vec<&str> = g["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(text)
                    .collect();
                let last = match g["last"]["n"].as_u64() {
                    Some(n) => format!(
                        "#{n} {} {}",
                        text(&g["last"]["from"]),
                        clock(text(&g["last"]["time"]))
                    ),
                    None => "nothing said yet".into(),
                };
                let closed = if g["closed"] == true { "  closed" } else { "" };
                println!("{name:<16} {}  {last}{closed}", l.join(" "));
            }
            Ok(0)
        }
        GroupCmd::Wakes { name, text: said } => {
            let v = request(Request::GroupWakes { name, text: said })?;
            for l in v["notes"].as_array().into_iter().flatten() {
                eprintln!("{}", text(l));
            }
            for b in v["wakes"].as_array().into_iter().flatten() {
                println!("bot:{}", text(b));
            }
            for p in v["tells"].as_array().into_iter().flatten() {
                println!("user:{}", text(p));
            }
            Ok(0)
        }
        GroupCmd::Show { name, json } => {
            let v = request(Request::GroupShow { name })?;
            if json {
                return print_json(&v);
            }
            println!("{}  {}", q(&v["name"]), text(&v["path"]));
            if v["closed"] == true {
                println!("closed");
            }
            for m in v["members"].as_array().into_iter().flatten() {
                let what = match (m["unavailable"].as_str(), m["session"].as_str()) {
                    (Some(e), _) => e.to_string(),
                    (None, Some(id)) => format!(
                        "{} {} {}",
                        crate::client::named(id),
                        text(&m["state"]),
                        text(&m["activity"])
                    ),
                    _ => "not woken yet".into(),
                };
                println!("{:<16} {what}", q(&m["name"]));
            }
            Ok(0)
        }
        GroupCmd::Read { name, since, json } => {
            let v = request(Request::GroupRead { name, since })?;
            if json {
                return print_json(&v);
            }
            for e in v.as_array().into_iter().flatten() {
                println!(
                    "#{} {}, {}\n{}\n",
                    e["n"],
                    text(&e["from"]),
                    clock(text(&e["time"])),
                    text(&e["text"])
                );
            }
            Ok(0)
        }
        GroupCmd::Add { name, bots } => members(request(Request::GroupAdd {
            name,
            members: bots,
        })?),
        GroupCmd::Drop { name, bots } => members(request(Request::GroupDrop {
            name,
            members: bots,
        })?),
        GroupCmd::Close { name, theirs } => simple(Request::GroupClose { name, theirs }),
        GroupCmd::Reopen { name } => simple(Request::GroupReopen { name }),
        GroupCmd::Rm { name, theirs } => simple(Request::GroupRm { name, theirs }),
    }
}

fn bot(cmd: BotCmd) -> Result<i32> {
    match cmd {
        BotCmd::New {
            name,
            role,
            in_,
            project,
            harness,
            color,
            text,
            image,
        } => {
            let role = match role.as_deref() {
                Some("-") => Some(std::io::read_to_string(std::io::stdin())?),
                _ => role,
            };
            made(Request::BotNew {
                name,
                role,
                r#in: in_,
                project,
                harness,
                color,
                text,
                image,
            })
        }
        BotCmd::Icon { name, icon: args } => icon(format!("bot:{name}"), args),
        BotCmd::Add { path } => simple(Request::BotAdd { path }),
        BotCmd::Ls => {
            let v = request(Request::BotLs)?;
            for b in v.as_array().cloned().unwrap_or_default() {
                match b["status"].as_str() {
                    Some(st) => println!(
                        "{:<16} {}  {st}: {}",
                        crate::client::named(b["name"].as_str().unwrap_or("?")),
                        b["path"].as_str().unwrap_or(""),
                        match &b["reason"] {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        }
                    ),
                    None => println!(
                        "{:<16} {}  project {}  main {} {} {}",
                        q(&b["name"]),
                        b["path"].as_str().unwrap_or(""),
                        crate::client::named(b["project"].as_str().unwrap_or("-")),
                        crate::client::named(b["main"].as_str().unwrap_or("-")),
                        b["state"].as_str().unwrap_or(""),
                        b["activity"].as_str().unwrap_or("")
                    ),
                }
            }
            Ok(0)
        }
        BotCmd::Rm {
            name,
            delete,
            force,
        } => simple(Request::BotRm {
            name,
            delete,
            force,
        }),
        BotCmd::Start {
            name,
            prompt,
            reply_to,
            follow,
        } => simple(Request::BotStart {
            name,
            prompt: prompt_text(prompt)?,
            reply_to,
            follow,
        }),
        BotCmd::Clear { name } => simple(Request::BotClear { name }),
    }
}

fn session(cmd: SessionCmd) -> Result<i32> {
    match cmd {
        SessionCmd::New {
            space,
            project,
            harness,
            fork,
            prompt,
            reply_to,
            follow,
        } => simple(Request::SessionNew {
            space,
            project,
            harness,
            fork,
            prompt: prompt_text(prompt)?,
            reply_to,
            follow,
        }),
        SessionCmd::Ls {
            space,
            project,
            all,
            for_,
        } => {
            let v = request(Request::SessionLs {
                space,
                project,
                all,
                r#for: for_,
            })?;
            for g in v.as_array().cloned().unwrap_or_default() {
                println!("{}", q(&g["space"]));
                for s in g["sessions"].as_array().cloned().unwrap_or_default() {
                    println!("{}", session_line(&s));
                }
            }
            Ok(0)
        }
        SessionCmd::Show { id, json } => session_show(id, json),
        SessionCmd::Read { id, all } => {
            let v = request(Request::SessionRead { id, all })?;
            print!("{}", v.as_str().unwrap_or(""));
            Ok(0)
        }
        SessionCmd::Wait { id, timeout } => {
            let (v, code) = request_exit(Request::SessionWait { id, timeout })?;
            print_data(&v);
            Ok(code.unwrap_or(0))
        }
        SessionCmd::Answer { id, answer } => simple(Request::SessionAnswer {
            id,
            rid: None,
            answer: answer.join(" "),
        }),
        SessionCmd::Stop { id, theirs } => simple(Request::SessionStop { id, theirs }),
        SessionCmd::Open { id } => {
            if let Some((id, m)) = id
                .rsplit_once('@')
                .filter(|(_, m)| *m != crate::machines::my_name())
            {
                bail!("a session is opened in a terminal on its own machine; run dk session open {id} on {m}");
            }
            open(&id)
        }
        SessionCmd::Export { id, out } => {
            let v = request(Request::SessionExport { id })?;
            let text = serde_json::to_string_pretty(&v)?;
            match out {
                Some(f) => std::fs::write(f, text + "\n")?,
                None => println!("{text}"),
            }
            Ok(0)
        }
    }
}

/// One session in a list.
fn session_line(s: &Value) -> String {
    format!(
        "  {:<8} {:<12} {:<8} {:<10} {:<14} for {}{}",
        q(&s["handle"]),
        s["state"].as_str().unwrap_or(""),
        s["activity"].as_str().unwrap_or(""),
        s["harness"].as_str().unwrap_or(""),
        q(&s["started_by"]),
        s["for"].as_str().unwrap_or("-"),
        if s["main"].as_bool() == Some(true) {
            "  (main)"
        } else {
            ""
        }
    )
}

/// `dk session show`: the session named, or the one this command runs in.
fn session_show(id: Option<String>, as_json: bool) -> Result<i32> {
    let id = id
        .or_else(|| {
            std::env::var("DOCKET_SESSION")
                .ok()
                .filter(|s| !s.is_empty() && crate::client::machine().is_none())
        })
        .ok_or_else(|| match crate::client::machine() {
            Some(m) => anyhow!("name the session on {m}"),
            None => anyhow!(
                "not in a docket session (DOCKET_SESSION is not set); name one: dk session show <id>"
            )
        })?;
    let v = request(Request::SessionShow { id })?;
    if as_json {
        print_data(&v);
        return Ok(0);
    }
    let (s, sp) = (&v["session"], &v["space"]);
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let current = s["current"] == true;
    let row = |label: &str, value: String| println!("{label:<11} {value}");
    row(
        "session",
        format!(
            "{} (handle {}){}{}",
            q(&s["id"]),
            q(&s["handle"]),
            if current { ", this session" } else { "" },
            if s["main"] == true {
                ", the bot's main session"
            } else {
                ""
            }
        ),
    );
    row(
        "state",
        format!("{}, {}", text(&s["state"]), text(&s["activity"])),
    );
    row("harness", text(&s["harness"]));
    row("started by", q(&s["started_by"]));
    row("for", s["for"].as_str().unwrap_or("nobody").to_string());
    if let Some(n) = s["queued"].as_u64().filter(|n| *n > 0) {
        row(
            "waiting",
            format!("{n} message{}", if n == 1 { "" } else { "s" }),
        );
    }
    let followers: Vec<String> = s["followed_by"]
        .as_array()
        .into_iter()
        .flatten()
        .map(q)
        .collect();
    if !followers.is_empty() {
        row("followed by", followers.join(", "));
    }
    if let Some(f) = s["forked_from"].as_str() {
        row("forked from", crate::client::named(f));
    }
    let (kind, name) = (text(&sp["kind"]), q(&sp["name"]));
    row(
        "space",
        match kind.as_str() {
            "workspace" => format!("workspace {name}"),
            _ => format!("{kind}:{name}"),
        },
    );
    row("folder", text(&sp["dir"]));
    if let (Some(p), true) = (sp["project"].as_str(), kind != "project") {
        let base = std::path::Path::new(p)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        row("project", format!("{}  {p}", crate::client::named(&base)));
    }
    if let Some(o) = sp["port_offset"].as_u64() {
        row("ports", format!("offset {o}"));
    }
    let others = v["others"].as_array().cloned().unwrap_or_default();
    if !others.is_empty() {
        println!("\nother sessions here");
        for o in &others {
            println!("{}", session_line(o));
        }
    }
    if current {
        println!("\ncommands");
        let commands = session_commands(sp, &others);
        let width = commands.iter().map(|(c, _)| c.len()).max().unwrap_or(0);
        for (command, what) in commands {
            println!("  {command:<width$}  {what}");
        }
    }
    Ok(0)
}

/// The commands an agent gets from here with, for its own session: each with what it does.
fn session_commands(sp: &Value, others: &[Value]) -> Vec<(String, &'static str)> {
    let name = sp["name"].as_str().unwrap_or("");
    let kind = sp["kind"].as_str().unwrap_or("");
    let project = sp["project"]
        .as_str()
        .map(|p| format!(" --project {}", shell_word(p)))
        .unwrap_or_default();
    let mut out = Vec::new();
    if kind == "workspace" {
        out.push((
            format!("dk ws show {name}{project}"),
            "this workspace: repositories, branches, setup",
        ));
    } else if project.is_empty() {
        out.push(("dk ws ls".into(), "the workspaces of every project"));
    } else {
        out.push((format!("dk ws ls{project}"), "the project's workspaces"));
    }
    if let Some(h) = others.first().and_then(|o| o["handle"].as_str()) {
        out.push((
            format!("dk session read {h}"),
            "what another session last said",
        ));
    }
    out.push(("dk notify \"<text>\"".into(), "notify the user"));
    out
}

/// A word as a shell takes it: quoted when it has more than plain characters.
fn shell_word(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:@%,".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// `dk session open`: hand over in dk serve, then run the TUI here in the foreground.
fn open(id: &str) -> Result<i32> {
    let v = request(Request::SessionOpen { id: id.to_string() })?;
    let tui: Vec<String> = serde_json::from_value(v["tui"].clone())?;
    let Some((prog, args)) = tui.split_first() else {
        bail!("empty tui command")
    };
    let mut cmd = std::process::Command::new(prog);
    cmd.args(args).current_dir(v["dir"].as_str().unwrap_or("."));
    for var in crate::names::IDENTITY_VARS
        .iter()
        .chain(instance::FOLDER_VARS)
    {
        cmd.env_remove(var);
    }
    if let Some(env) = v["env"].as_object() {
        for (k, val) in env {
            cmd.env(k, val.as_str().unwrap_or(""));
        }
    }
    // The dk of this dk serve comes first, as for a launcher.
    if let Some(bin) = v["bin"].as_str() {
        let path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{bin}:{path}"));
    }
    let status = cmd.status()?;
    Ok(status.code().unwrap_or(1))
}
