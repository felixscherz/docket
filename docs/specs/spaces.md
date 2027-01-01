# Spaces: workspaces, bots, and the sessions in them

Status: Implemented; parts replaced by [projects.md](projects.md) (see Changes)
Date: 2026-12-18, revised the same day after a fresh-context review (see Changes)

The first spec of docket as an agentic development environment (ADE), on the `ade` branch.
It covers projects, workspaces and bots on disk, the inventory that finds them,
the sessions that run in them and how their agents are launched,
the minimal commands to drive all of this, events and notifications, and deleting with session exports.

## Background

**This replaces docket entirely.** The `ade` branch starts from an empty repository except for this spec,
`docs/vision.md`, `AGENTS.md`, `README.md` and repository housekeeping. The earlier docket (goals, `GOAL.md`,
the web UI, its TUI handover with take-back, discovery of sessions not started by docket, forge polling) served as inspiration only;
nothing of it carries over unless this spec says so. Its code is in the history of `main` and may be reused
where it fits this spec, but is not a constraint.

The problem: I want to direct agent work mostly through **bots**, long-lived agents with a role and their own folder,
which create **workspaces** from **projects**, start agents there and follow the work,
while I can always go into a workspace myself. Bots and workspaces turned out to have the same shape:
a folder in which several agent sessions run.

The vision is `docs/vision.md`. The decisions and research behind it are
[`docs/decisions.md`](../decisions.md), [`research/bots.md`](../research/bots.md),
[`research/days.md`](../research/days.md), [`research/protocol-brief.md`](../research/protocol-brief.md)
and [`spikes/ahp.md`](../spikes/ahp.md). They explain why; this spec says what to build.

## Reasoning

- **One mechanism under two kinds.** Starting, stopping, forking, exporting and deleting sessions are the same
  in a bot and a workspace, so they are built once.
- **Mechanisms in docket, behaviour in skills.** docket provides folders, sessions, launchers, events and a CLI.
  How a bot briefs agents, keeps memory or reports to me is its role and its skills.
- **No routing rules.** Who started a session is a fixed fact the agent can read; agents and bots decide
  whom to ask. docket does not decide whose a question is.
- **Files are the source of truth, and everything is a command.** A bot is set up by writing files,
  so bots can create bots; every action is a `dk` command, so bots can do what I can.
- **The harness is a detail.** Agents are hosted over ACP; a harness is a name for a launcher command,
  chosen per session.
- **Teardown is cheap, creation is all-or-nothing, and sessions I asked to archive are never lost silently.**

## Alternatives considered

- **Keeping docket's goals and commands.** Goals were a brief for agents, not a record for me; the commands
  were built around them. A clean break is cheaper than carrying them.
- **Separate models for bots and workspaces.** The session code would exist twice.
- **Bots inside project folders**, or **all bots in one user folder.** An inventory of paths and globs lets a bot
  live anywhere, including its own repository, and keeps projects free of bots.
- **The bot's role as a system prompt.** Only the Claude Code adapter supports an override;
  `AGENTS.md` is read by every harness from the working directory.
- **Guarding bot memory against concurrent writes.** Constrains bots more than the risk is worth.
- **A counterpart per session** (who answers its questions and gets its notifications).
  It has to change mid-session on handovers and when a bot messages an agent it did not start,
  and it is a routing rule to keep in mind. `started_by` plus explicit messages and notifications does the same job.
- **Placeholders in launcher arguments.** A second syntax; environment variables are simpler and scriptable.
- **A built-in chat (`dk chat`).** A chat UI docket would build and keep improving; ACP clients (Toad in the
  terminal, CodeCompanion in Neovim, Zed) already are one, and `dk acp` lets them attach (spiked:
  [`docs/spikes/acp-proxy.md`](../spikes/acp-proxy.md)).
- **Passing a client's MCP servers and capabilities through `dk acp`.** It would add to a session's context, and a
  session several clients share cannot take its tools from one of them.
- **Wrapping the harness's TUI while docket keeps hosting the session (as Orca does).** Claude Code silently forks
  and loses a turn, and with opencode nothing stops two turns running at once; a handover releases the session instead
  (spiked: [`docs/spikes/tui-handover.md`](../spikes/tui-handover.md)).
- **Taking a session back from its TUI.** It needs docket to find the TUI's turns in a replay and log them, which
  breaks on compaction, rejected prompts and turns lost in a crash. Work I take into a TUI I finish there.
- **Notification hooks and plugins for TUIs built into docket.** They are per harness and change between versions;
  a launcher's `tui` command can be a script that adds them.
- **A built-in container feature.** A launcher can start a container; docket does not configure environments.
- **One harness per project.** Nothing depends on it once agents are hosted over ACP.
- **Continuing a delete when the archive hook fails.** Loses sessions I configured to keep.

## Design

### Terms

- **Project**: a folder with `docket.toml`, holding repositories. Its **name** is its folder's name.
- **Space**: a folder in which sessions run; a workspace or a bot. On the command line, `bot:<name>` or a workspace slug.
- **Workspace**: a space made from a project, `<project>/workspaces/<slug>/`, with a worktree per repository.
- **Bot**: a space with a role: a folder with `bot.toml`, found through the inventory. It may name a project.
- **Session**: one ACP session in a space, identified by its **docket ID**.
- **Harness**: the name of a launcher, such as `claude` or `opencode`.
- **Launcher**: the command that starts an ACP agent for a session.
- **Main session**: the one session of a bot that is its main chat.
- **started_by**: who started a session or created a workspace: `user:<name>` or `bot:<name>`. It never changes.
- **for**: the person something is done for, or nobody ([identities.md](identities.md)).
- **Inventory**: the paths and globs in the user configuration where docket finds bots and projects.

### Names and IDs (NORMATIVE)

- A bot name and a workspace slug match `[a-z0-9][a-z0-9._-]{0,63}` and are valid git branch names.
- A docket session ID is 12 lowercase hex characters, chosen at random when the session is created.
  Its **handle** is the shortest prefix of at least 4 characters that no other session's ID starts with.
  Every command that takes a session takes an ID or a handle; an ambiguous prefix fails and lists the matches.
- A project is named on the command line by its name or its path. Two projects with the same name in the inventory
  make a name ambiguous; the command fails and lists both paths.

### On disk (NORMATIVE)

```
<project>/
├── docket.toml
├── .docket/lock                   the project's lock (see Locks); in the project's .gitignore
├── repositories/<repo>.git/       bare clones (the folder name is set by `repositories` in docket.toml)
├── overlays/<repo>/               files every new worktree of <repo> gets, and setup.sh
└── workspaces/<slug>/
    ├── .docket/
    │   ├── workspace.toml
    │   ├── lock
    │   └── sessions/
    │       ├── <id>.toml
    │       ├── <id>.jsonl         the session's log (see Session logs)
    │       └── <id>/export.json
    └── <repo>/                    worktree of <repo>, branch <slug>

<bot>/                             anywhere; often its own git repository
├── bot.toml
├── AGENTS.md                      the bot's role
├── CLAUDE.md                      a symlink to AGENTS.md
├── memory/                        the bot's own; docket never reads or writes it
└── .docket/                       in the bot's .gitignore
    ├── main                       the main session's docket ID
    ├── lock
    └── sessions/
        ├── <id>.toml
        ├── <id>.jsonl
        └── <id>/export.json
```

- `docket.toml`: `repositories` (default `"repositories"`), `harness` (the project's default harness),
  `[repos.<repo>] base` (a base branch override), `[launchers]`, `[[on]]`, `[[before_delete]]`.
- `workspace.toml`: `slug`, `title`, `created_by`, `ref` (optional), `state` (`creating`, `active` or `deleting`),
  `created`, `port_offset`, and `[repos.<repo>]` with `base` (the base branch) and `base_commit` (the commit the
  worktree was created from).
- `~/.config/docket/config.toml` (the user configuration; see the host for its folder): `bots`, `projects`
  (see Inventory), `harness`, `[launchers]`, `[[on]]`, `[[before_delete]]`, `[machine]` and `[machines]` ([machines.md](machines.md)).
- `bot.toml`: `name`, and optionally `project` (a project name or path), `harness`, `[launchers]`, `[[on]]`,
  `[[before_delete]]`. Later specs add settings (credentials, triggers).
- A session record (`<id>.toml`): `id`, `harness`, `launcher` (the launcher it was started with, `acp` and `tui`), `acp_session_id`,
  `started_by`, `forked_from` (optional), `created`, `ended` (optional), and `state`:
  `starting`, `active`, `interrupted`, `handed_over` (given to its TUI for good), `error` or `ended`. `ended` is set when the state becomes `ended` or `error`.
- Files are TOML, exports JSON; the field layout beyond the names above is the builder's and is documented
  in [docs/files.md](../files.md).

### Inventory (NORMATIVE)

```toml
# ~/.config/docket/config.toml
bots = ["~/bots/*", "~/work/acme-po"]
projects = ["~/workspaces/acme"]
```

- An entry is a path or a shell-style glob (`*`, `?`, `[…]`; no `**`); `~` is the home folder. A folder matched by a `bots` entry is a bot when it has
  `bot.toml`; one matched by a `projects` entry is a project when it has `docket.toml`.
  A glob match without the file is ignored; a plain path without it is listed as unavailable.
- A bot whose `bot.toml` is invalid is listed as unavailable with the reason. Two bots with the same `name`
  are listed as a conflict naming both paths. No session starts for an unavailable or conflicting bot.
- Commands that change the configuration file keep its comments and formatting, and write absolute paths.
- A project exists for docket only through the inventory. Every workspace command checks that its project is
  matched by a `projects` entry, and fails otherwise: `<path> is not in the inventory; run dk init there`.

### Projects and workspaces (NORMATIVE)

- `dk init` in a folder writes `docket.toml` (keeping an existing one), creates `repositories/`, adds `/workspaces/` and `/.docket/` to `.gitignore`
  when the folder is a git repository, and adds the folder to `projects` unless an entry already matches it.
- `dk repo add <url> [--project]` makes a bare clone `repositories/<name>.git`, where `<name>` is the last path
  segment of the URL without `.git`, and sets its fetch refspec so `origin/*` refs exist.
- **The project of a workspace command** is the one named with `--project`, else the nearest folder upward from the
  current directory that has `docket.toml`. With neither, the command fails: `no project; run it in a project or pass --project`.
  A bot's `project` setting is never used as a default. `dk ws show` alone then looks in every project
  ([projects.md](projects.md)).
- `dk ws ls` with no project and outside any project lists the workspaces of every project, grouped by project.
- `dk project ls` lists every project in the inventory, from any folder: its name, path, repositories (the bare
  clones in its repositories folder), number of workspaces, number of sessions not `ended` in them, and its
  `harness`. A project matched by a plain path without `docket.toml` is listed as `missing`, and one whose
  `docket.toml` does not parse as `unreadable` with the reason; the command still exits 0.

### Creating a workspace (NORMATIVE)

`dk ws new <slug> --repo <repo> [--repo <repo>…] [--project <name|path>] [--title <text>] [--ref <url>]`
(`--repo` is repeated, once per repository):

1. Refuse, creating nothing, when a repository is named twice or does not exist.
2. Holding the project's lock: create `workspaces/<slug>/` with a single `mkdir` (refuse when it exists),
   take the workspace's lock, choose the port offset, and write `workspace.toml` with state `creating`,
   `created_by`, `title` (default: the slug), `ref`, the offset, and `[repos.<repo>]` for every named repository
   with `base` and `base_commit` empty. Then release the project's lock;
   the workspace's lock is held until the command ends.
3. For each repository: `git fetch origin`; the base is `[repos.<repo>] base` or else the remote's default branch
   (`git remote set-head origin --auto`, then `refs/remotes/origin/HEAD`). If the fetch fails, stop.
4. Create the worktree `workspaces/<slug>/<repo>` on a new branch `<slug>` from `origin/<base>`,
   and record `base` and `base_commit`. If a branch `<slug>` exists locally or on the remote, stop.
5. Put the repository's overlay files into the worktree (see Overlays).
6. When every worktree is made, run each repository's `overlays/<repo>/setup.sh`, in the order named.
7. Set the state to `active` and emit `workspace.created`.

When a step fails, the command removes every worktree, branch and folder it made, emits `workspace.error` with the
cause, and exits non-zero with the cause;
for `setup.sh`, the cause includes the last 20 lines of its output. If removing fails too, it prints every path and
branch left behind. If the command is killed, the state stays `creating`; `dk ws ls` shows the workspace as incomplete,
and `dk ws rm` removes it: for each repository listed in `workspace.toml`, the worktree if there is one and the local
branch `<slug>` if it exists, then `git worktree prune` and the folder.

`dk ws add <slug> <repo>…` adds repositories to an `active` workspace with steps 3 to 6 for those repositories,
after adding them to `workspace.toml`; on failure it removes what it made for them and restores `workspace.toml`.

### Overlays (NORMATIVE)

- Every file in `overlays/<repo>/`, at any depth, except a top-level `setup.sh`, goes to the same relative path in
  the worktree. A file whose name ends in `.copy` is copied without the suffix; every other file becomes a symlink
  to the overlay file's absolute path.
- An overlay never replaces a file: when the path exists in the worktree, creation fails and names it.
- Each path is added once to the repository's `info/exclude` as `/<path>`.
- `setup.sh` must be executable; `dk serve` runs it in the worktree with the same base environment as launchers,
  plus the launcher variables of the workspace (see Launchers) without `DOCKET_SESSION`, `DOCKET_HARNESS`,
  `DOCKET_STARTED_BY` and `DOCKET_BOT_ID`, and with `DOCKET_REPO` (the repository's name) added. A non-zero exit fails creation. There is no timeout.

### Port offsets (NORMATIVE)

A workspace's port offset is the smallest multiple of 100, from 100, that no other workspace folder of the project
holds, whatever its state; a folder in `workspaces/` without a readable `workspace.toml` holds none. It is chosen while the project's lock is held, so two workspaces never get the same one.

### Bots (NORMATIVE)

- `dk bot new <path> --name <name> [--project] [--harness]` creates the folder (it must not exist, or be empty),
  writes `bot.toml`, a starter `AGENTS.md`, the `CLAUDE.md` symlink, an empty `memory/` and a `.gitignore` with `.docket/`,
  and adds the path to `bots` unless an entry already matches it. It does all of this or nothing:
  on failure it removes the folder if it created it and leaves the configuration file unchanged.
- The starter `AGENTS.md` says the folder is the bot's home, that `memory/` is its own, and that several of its
  sessions may edit `memory/` at the same time, so edits should be small and files re-read before changing them.
  It also says what `dk` is ([messages.md](messages.md), "Teaching agents").
- `dk bot add <path>` adds an existing bot folder to `bots`, after checking `bot.toml`; when an entry already
  matches it, it changes nothing and says so.
- `dk bot ls` lists every bot with its path, project, main session ID and that session's state and activity,
  or `unavailable` or `conflict` with the reason.

### Locks (NORMATIVE)

A space's `.docket/lock` is taken with an exclusive `flock` by the process changing the space
(creating, adding repositories, deleting, starting a session). Starting a session holds it only while checking the
space's state and writing the session record, so a session cannot start in a workspace that is being deleted.
A project's `.docket/lock` is held only while a workspace folder is created and its port offset chosen. The operating system releases it
when the process ends, so no lock outlives its holder. A command that cannot take the lock within 10 seconds fails
and says another command is changing the space.

### The daemon: `dk serve` (NORMATIVE)

The running `dk serve` is the daemon; older text calls it the host. Which one a `dk` talks to is in
[instances.md](instances.md).

- One `dk serve` per user hosts every session over ACP. It runs only when I start it, by hand or as a login service
  (guidance: a launchd agent or systemd user unit running `dk serve`), or when the Mac app starts it as it opens or
  on its "Start" ([app.md](app.md)). No command starts it implicitly.
- Every `dk` command except `dk serve` and `dk debug` talks to it over a Unix socket (see below), since sessions, events and
  deletion run there. When it is not running, the command fails: `dk serve is not running; start it with dk serve`.
  Workspace creation runs in `dk serve` like deletion; `dk ws new` waits for its result. ("The command" in
  Creating a workspace means that work in `dk serve`; "killed" means `dk serve` died while creating.)
- A second `dk serve` while one answers on the socket exits with `dk serve is already running`; a socket file
  nobody answers on is removed and replaced.
- `dk serve` refuses to start in a session of its own instance (`DOCKET_SESSION` is set, and `DOCKET_SOCKET` is unset or
  the socket it would listen on). In a session of another docket it drops that identity and starts
  ([instances.md](instances.md), "Whose session").
- At start, `dk serve` removes `DOCKET_DIR`, `DOCKET_KIND`, `DOCKET_NAME`, `DOCKET_PROJECT_DIR`, `DOCKET_HARNESS`,
  `DOCKET_SESSION`, `DOCKET_STARTED_BY`, `DOCKET_BOT_ID` and `DOCKET_PORT_OFFSET` from its own environment,
  so no identity leaks into the launchers and handlers it starts. It also removes `DOCKET_STATE_DIR` and
  `DOCKET_CONFIG_DIR` and sets `DOCKET_SOCKET`, the absolute path of its socket: what it starts reaches it by that.
- Each session runs in its own launcher process.
- **docket adds nothing to a session's context**, with two exceptions. It sends no instructions and no MCP servers
  (`session/new` gets `mcpServers: []`); what an agent knows comes from its working directory, such as a bot's
  `AGENTS.md`. In `initialize` it advertises only form elicitation, so agents can ask questions that
  `dk session answer` answers; no `fs` or `terminal` client capabilities. The exceptions are the line that says who
  sent a message and where to reply ([messages.md](messages.md), "The header"), and the note that tells a bot it runs in
  docket, added to its system prompt ([awareness.md](awareness.md)). Skills that teach agents about `dk`
  are installed separately and are not part of this spec.
- **Configuration is re-read on every use.** `dk serve` reads the user configuration, `docket.toml` and `bot.toml`
  each time it needs them (the inventory, launchers, handlers, hooks), so an edit to a file, by hand or later by a
  GUI, applies to the next action without a restart. A running session keeps the launcher it was started with.
  A setting that takes effect only after `dk serve restart` must say so where it is defined; in this spec, only the
  environment variables read at start (`DOCKET_STATE_DIR`, `DOCKET_CONFIG_DIR`, `DOCKET_TIMEOUT_SCALE`).
- `dk send` to a session whose turn is running queues the message; queued messages are delivered in order,
  one turn each, when the running turn ends. They are kept on disk, wait after a turn that failed, and survive a
  restart ([messages.md](messages.md), "Delivery").
- `dk serve` listens on `dk.sock` in docket's state folder (`$XDG_STATE_HOME/docket`, default `~/.local/state/docket`),
  and logs to `serve.log` there. `DOCKET_STATE_DIR` and `DOCKET_CONFIG_DIR` override the state folder and the
  configuration folder (`$XDG_CONFIG_HOME/docket`, default `~/.config/docket`), so tests run isolated.
  `DOCKET_TIMEOUT_SCALE` (a positive number, default 1) multiplies every timeout in this spec except a `--timeout` given on the command line, so tests can
  exercise them quickly. `dk serve stop` stops it; `dk serve restart` stops and starts it; both are refused inside the
  docket they would end. `dk serve status` shows which docket `dk` uses.
- **Sessions after a failure.** When `dk serve` starts, every record in `starting` or `active` becomes `interrupted`;
  a running turn was lost. When a launcher exits after its session started, the session becomes `interrupted`.
  `dk send` to an `interrupted` session resumes it with its recorded launcher (ACP `session/resume` when the
  agent advertises `agentCapabilities.sessionCapabilities.resume`, else `session/load` when it advertises
  `loadSession`) and then sends the text.
  When the resume fails, the session becomes `error`.
  `dk send` to a session in `error` or `ended` fails: `session <handle> is <state>; start a new one or fork it`.
  To a session in `handed_over` it fails: `session <handle> was handed to its TUI; open it with dk session open`.
  A `handed_over` session stays so when `dk serve` restarts.
- Sessions start only in `active` workspaces and in available bots.
- ACP clients reach single sessions through `dk acp`; how clients that want the whole host reach it (AHP) is a
  later spec.

### Where docket's files are: `dk debug paths` (NORMATIVE)

`dk debug paths` prints where docket's files are, one per line as `<label>  <path>`, with the labels padded to the
longest so the paths line up. It reads nothing and needs no `dk serve`: it resolves the paths in its own process,
from its own environment (`DOCKET_CONFIG_DIR`, `XDG_CONFIG_HOME`, `HOME`), as `dk serve` does, or from the
`instance.toml` beside `DOCKET_SOCKET` when that is set ([instances.md](instances.md)), and prints them
whether or not the files exist. A `dk serve` started with a different environment may use other files.

| Label | Path |
|---|---|
| `config` | the user configuration, with the inventory: `config.toml` in the configuration folder |

Later specs add rows; a label, once printed, keeps its meaning.

### Launchers (NORMATIVE)

- A launcher is a command, a list of arguments started without a shell, that speaks ACP over stdio.
  It is written either as that list, or as a table with `acp` (the list) and optionally `tui`, the command that opens
  a session in the harness's own TUI (see Opening a session in its TUI). Like every launcher, `tui` takes no
  placeholders; it reads `DOCKET_ACP_SESSION_ID`, so a TUI that needs the ID as an argument goes through `sh -c`
  or a script.
- `[launchers]` maps a harness name to a launcher, in a bot's `bot.toml`, a project's `docket.toml`,
  and `~/.config/docket/config.toml`. For a session, the first of these that names its harness wins:
  the bot's `bot.toml` (for a session in a bot), the project's `docket.toml` (for a session in a workspace),
  the user configuration, then the built-in launchers:
  `claude`: `acp = ["npx", "--yes", "@agentclientprotocol/claude-agent-acp@<version>"]`,
  `tui = ["sh", "-c", "exec claude --resume \"$DOCKET_ACP_SESSION_ID\""]`;
  `opencode`: `acp` runs `opencode acp`, with the note for a bot added to its instructions
  ([awareness.md](awareness.md)), `tui = ["sh", "-c", "exec opencode --standalone -s \"$DOCKET_ACP_SESSION_ID\""]` (`--standalone` runs the TUI in its
  own process, so plugins see its environment, `DOCKET_SESSION` included).
  Any name with a launcher is a harness.
- A session's harness is the one passed with `--harness`, else the bot's `harness` (in a bot) or the project's
  `harness` (in a workspace), else the user configuration's `harness`, else `claude`.
  A harness without a launcher fails the command and names where launchers are set.
- A launcher runs in the space's folder with these variables added to `dk serve`'s environment:

  | Variable | Value |
  |---|---|
  | `DOCKET_SOCKET` | the socket of this `dk serve`, absolute |
  | `DOCKET_DIR` | the space's folder, absolute |
  | `DOCKET_KIND` | `workspace` or `bot` |
  | `DOCKET_NAME` | the workspace's slug or the bot's name |
  | `DOCKET_PROJECT_DIR` | the project's folder; for a bot, its project's folder, unset without one or when its project is not found (logged as a warning) |
  | `DOCKET_HARNESS` | the session's harness |
  | `DOCKET_SESSION` | the session's docket ID |
  | `DOCKET_STARTED_BY` | `user:<name>` or `bot:<name>` |
  | `DOCKET_BOT_ID` | the bot's name, for a session in a bot; unset otherwise |
  | `DOCKET_PORT_OFFSET` | the workspace's port offset; unset in a bot |
  | `DOCKET_NOTE` | the file with the note for bots, only for the ACP launcher of a session in a bot ([awareness.md](awareness.md)) |

- A launcher must pass these variables on to the agent (a container launcher too), so that `dk` run by the agent
  knows who calls it.
- When a launcher exits before its session is created, or does not complete ACP `initialize` and session creation
  within 120 seconds, the session's state becomes `error` and the command that started it fails with the last
  20 lines of the launcher's stderr.
- NORMATIVE. The Claude Code launcher pins the release of `@agentclientprotocol/claude-agent-acp` current when this is
  built, and the version is named in docket's documentation.

Guidance: a launcher that needs arguments built from the space is a script that reads the variables, for example
`docker run -i --rm -v "$DOCKET_DIR:$DOCKET_DIR" -w "$DOCKET_DIR" -e DOCKET_SESSION … my-image opencode acp`.

### Who calls `dk` (NORMATIVE)

The caller of `dk` is `bot:<DOCKET_BOT_ID>` when `DOCKET_BOT_ID` is set, else the value of `DOCKET_STARTED_BY`
when that is set, else the person in `DOCKET_FOR`, else the owner of the docket ([identities.md](identities.md)). So an agent in a session a bot started acts for that bot,
and sessions it starts are the bot's too. That is what `created_by` and `started_by` record. docket does not verify it.

### Sessions (NORMATIVE)

- A session belongs to the space it was started in, and its working directory is the space's folder.
- `started_by` is the caller of the command that started it. A bot starting a session in itself records `bot:<self>`.
- **Main session.** `dk bot start <name> [--prompt <text> [--reply-to <address>] [--follow]]` resumes the bot's main session
  (only sends the prompt
  when it is running), or, when it has none,
  starts one and writes its ID to `.docket/main`. A main session in `ended` or `error` counts as none (one in
  `handed_over` does not: a message to the bot waits for the next main session), here and
  wherever docket sends to a bot's main session ("starting it if needed"). `dk bot clear <name>` stops the main session
  (as `dk session stop`; with no main session it just starts one), starts a new one and makes it the main session.
  When the main session cannot be resumed (the agent rejects `session/resume` and `session/load`), docket marks it
  `error`, starts a new main session, and emits `session.error` for the old one with the reason.
- **Forks.** `dk session new <space> --fork <id>` forks a session of the same space. When the source is not running
  (`interrupted`, `ended` or `error`), `dk serve` loads it only for the fork, stops that process afterwards and
  leaves the source's state unchanged; when it cannot load it, the fork fails and nothing is created. Then it calls ACP `session/fork` on the source's agent process, closes the new ACP session there,
  and starts a new launcher process (the source's launcher) that loads it; so every session keeps a process of its
  own. The fork records `forked_from`, and its log starts with a copy of the source's log.
  When the agent does not advertise both `agentCapabilities.sessionCapabilities.fork` and `loadSession`,
  the command fails with that reason and nothing is created. Without `sessionCapabilities.close`, the forked ACP session is left open
  on the source's process. The fork's load replay is not logged (see Session logs).
- Several sessions run in a space at once, started by me and by bots.

### Commands for sessions (NORMATIVE)

| Command | Does |
|---|---|
| `dk session new <space> [--project <name\|path>] [--harness <name>] [--fork <id>] [--prompt <text> [--reply-to <address>] [--follow]]` | starts a session and prints its ID; `--harness` with `--fork` fails, since a fork keeps the source's harness |
| `dk session ls [<space>] [--project <name\|path>] [--all]` | lists sessions not `ended` (`--all`: every one) with state, activity (`working`, `waiting` or `idle`), harness and started_by; without a space, every session, grouped by space |
| `dk session show [<id>] [--json]` | describes a session (see Showing a session) |
| `dk session read <id> [--all]` | prints the agent's text from the last turn and any open permission request or question; `--all` the whole conversation, from the session's log |
| `dk send <address> <text> [--reply-to <address>] [--follow]` | sends a message to a session or a bot, queued while a turn runs ([messages.md](messages.md)); `--follow` tells the sender what becomes of the turn ([follow.md](follow.md)) |
| `dk group new\|ls\|show\|read\|wakes\|add\|drop\|close\|reopen\|rm`, `dk send group:<name> <text>` | group chats with several bots ([groups.md](groups.md)) |
| `dk wake --in <duration> \| --at <time> \| --after '<command>' <text>`, `dk wake ls`, `dk wake rm <id>` | wakes the session it runs in once, later or when a command has ended ([triggers.md](triggers.md)) |
| `dk session wait <id> [--timeout <s>]` | blocks until the turn ends (exit 0) or the session waits on an answer (exit 2); exit 3 on timeout; returns at once when no turn runs, with exit 2 when a request is open and 0 otherwise; exit 4 when the session is or becomes `interrupted`, `error`, `ended` or `handed_over`; exit 4 at once for a session in `handed_over` |
| `dk session answer <id> <option or text>` | answers its open permission request (ACP `session/request_permission`, by option ID or its number, counted from 1 in the order `dk session read` lists them) or question (ACP `elicitation/create`, form mode): plain text for a form with a single string field, else a JSON object matching the form's `requestedSchema`; an answer that does not match fails without being sent |
| `dk session stop <id>` | cancels a running turn, closes the ACP session (when the agent supports `close`), ends the launcher, marks it `ended` |
| `dk session open <id>` | hands the session to its harness's TUI for good and opens the TUI in this terminal (see Opening a session in its TUI) |
| `dk session export <id> [--out <file>]` | writes the session export (see Session exports) to the file, or to stdout |

A `<space>` is `bot:<name>` or a workspace slug (with `--project` or the current project).
Session IDs and handles are looked up across every session of every available space.
`dk bot start` and `dk session new` print the session's ID and return once a given prompt is sent,
without waiting for the turn.
`dk notify <text>` emits a `notify` event from the caller; its space is the one in `DOCKET_DIR` and its session the one
in `DOCKET_SESSION`, each `null` when unset.

### Showing a session (NORMATIVE)

`dk session show [<id>]` tells an agent which session it runs in and where it can go from there.

- Without an ID it shows the **current session**, the one in `DOCKET_SESSION`. When that is unset or empty it fails:
  `not in a docket session (DOCKET_SESSION is not set); name one: dk session show <id>`.
- The variable only names the session; everything else comes from `dk serve`, so the command fails without it, as
  every command does.
- It prints the session's ID, handle, state, activity, harness, `started_by`, `forked_from` when set, and whether it
  is the current session and a bot's main session; its space's kind, name and folder; the project's name and path
  when a workspace or bot has one; a workspace's port offset; and the space's other sessions that are not `ended`.
- For the current session it ends with commands that have the real names filled in: `dk ws show` for its workspace, or
  `dk ws ls` in a bot or a project; `dk session read` for another session of the space, when there is one;
  and `dk notify`. It gives the number of messages waiting (`queued` in the JSON) and who follows its running turn and those messages
  (`followed_by`, a list of addresses).
- `--json` prints `session` (as `session_ls` gives it, with `current` and `forked_from`), `space` (`kind`, `name`, `dir`, `project`,
  `port_offset`) and `others`, without the commands.

### Clients over ACP: `dk acp` (NORMATIVE)

`dk acp [<target>] [--project <name|path>]` is an ACP agent on stdio that any ACP client can start as its agent command. It relays to
sessions hosted by `dk serve`, so a client attaches to a session that bots and other clients use at the same time.

- **Target.** `<target>` is a session ID or handle, `bot:<name>`, or a workspace slug (with `--project` or the current
  project). Without one, the target is the space whose folder contains the client's working directory
  (the nearest folder upward with `.docket/workspace.toml` or `bot.toml`); outside any space, `dk acp` fails at
  `initialize` with that reason.
- **`initialize`** advertises `loadSession`, `sessionCapabilities.list`, and the baseline prompt content (text and
  resource links; no images, audio or embedded resources). The client's own `fs` and `terminal` capabilities are not
  used; whether it advertised form elicitation decides how it gets questions (below).
- **`session/new`** attaches to the target session when the target is a session, to the bot's main session (starting
  it if needed) when the target is a bot, and otherwise starts a new session in the space, as `dk session new` would.
  Its result's `sessionId` is the docket ID. When it attaches to an existing session, it first replays the log as
  `session/load` does. The client's `cwd` and `mcpServers` are ignored: docket adds nothing to a session's context.
- **`session/list`** lists the sessions of the target's space that are not `ended`, each with the docket ID as
  `sessionId` and the space's folder as `cwd`.
- **`session/load`** attaches to a session of that space by docket ID and replays its log to the client as
  `session/update` notifications: each prompt as `user_message_chunk`, then the agent's updates as logged.
  Its `cwd` and `mcpServers` are ignored. Attaching to a session in `handed_over`, `error` or `ended` replays its log;
  prompts to it fail as stated below.
- **On attach**, after the replay, the client gets the session's open permission request or question, if any.
- **Session IDs.** Every message `dk acp` sends to a client carries the docket ID as `sessionId`, never the agent's
  ACP session ID.
- **While attached**, the client gets every `session/update` of the session, whoever started the turn. Prompts sent by
  others (`dk send`, other clients) reach it as `user_message_chunk`; its own are not echoed.
- **`session/prompt`** is queued like a message, but only in memory, with its content blocks passed to the agent as
  they came and
  logged as sent. Its response comes when that prompt's turn ends, with the agent's `stopReason`. To a session in
  `handed_over`, `error` or `ended` it fails with the message `dk send` gives.
- **`session/cancel`** cancels the session's running turn, whoever started it, and ends this client's own queued
  prompts with `stopReason` `cancelled`. Other clients' queued prompts still run.
- **Permission requests** go to every attached client; **questions** go to clients that advertised form elicitation,
  and the others get an `agent_message_chunk` saying a question waits for `dk session answer <handle>`.
  Both stay answerable with `dk session answer`. The first answer wins. ACP cannot withdraw a request, so the other
  clients get an `agent_message_chunk` naming the answer and who gave it, and their later answers are ignored.
  These notes from `dk acp` go only to clients and are not logged.
- **When the session changes state**, a client's pending and queued prompts end as follows, and the client stays
  attached:

  | The session | Running prompt | Queued prompts |
  |---|---|---|
  | is handed to its TUI | (none: a handover needs an idle session with nothing about to run) | (none) |
  | becomes `interrupted` | `stopReason` `cancelled` | error `session <handle> was interrupted; send again` |
  | becomes `error` or `ended`, or its space is deleted | `stopReason` `cancelled` | error naming the state |
- **Other methods** (`session/set_mode`, `session/set_model`, setting config options, `authenticate`, and any not
  named here) return method-not-found, and the agent's `modes` and `configOptions` are not passed on: a change would
  affect everyone sharing the session.
- **When `dk serve` stops or cannot be reached**, `dk acp` exits, so the client sees its agent end.
- **Disconnecting** a client changes nothing in the session.
- `dk acp` is a caller like any `dk` command: sessions it starts record `started_by` from its environment.

Guidance: Toad does not call `session/list`, so it reaches an existing session through a target
(`toad acp "dk acp bot:po"`); CodeCompanion's `/resume` uses `session/list` and `session/load`.

### Opening a session in its TUI (NORMATIVE)

`dk session open <id>` hands a hosted session to its harness's own TUI, for good. It is an escape hatch: work I take
into a TUI I finish there. From the handover on, docket does not host, log or watch the session.

1. Refuse unless the session's recorded launcher has a `tui` command, and its state is `active` or `interrupted`
   with no turn running and nothing about to run; messages that wait after a failure do not prevent it and become
   undelivered. A running turn fails with `session <handle> is working; wait or stop it`.
2. `dk serve`, holding the space's lock, marks it `handed_over`, logs one entry `{"time", "dir": "out",
   "note": "handed to its TUI"}`, emits `session.handed_over`, closes the ACP session (when the agent supports
   `close`) and ends its launcher process.
3. `dk session open` runs the `tui` command itself, in the foreground of my terminal, in the space's folder, with its
   own environment minus the `DOCKET_*` identity variables (as `dk serve` removes them), plus the launcher variables
   of the session (see Launchers) and `DOCKET_ACP_SESSION_ID` (the session's ACP session ID). It exits with the TUI's
   exit status.

- The session stays `handed_over` after the TUI exits; docket never hosts it again. `dk session open` on a
  `handed_over` session skips steps 1 and 2 and runs the TUI again.
- Messages to it, prompts from `dk acp`, forks and `dk bot start` (for a bot's main session) fail for a `handed_over`
  session.
  A bot whose main session is `handed_over` gets a new one with `dk bot clear`.
- Stopping a `handed_over` session (`dk session stop`, `dk bot clear`, `dk bot rm`, deletion) marks it `ended`; there
  is no process to end, and a TUI still running is not touched.
- Its export holds the log up to the handover.

Guidance:
- To be notified while a TUI has the session, the `tui` command can be a script that adds the harness's own hooks
  for that run, calling `dk notify` (which picks up `DOCKET_SESSION` from the launcher variables). For Claude Code,
  `claude --settings <file>` with `Stop` and `Notification` hooks works per run without changing my settings; for
  opencode, a plugin in the workspace's `.opencode/plugins/` subscribed to `session.execution.succeeded` and
  `permission.asked`; it sees `DOCKET_SESSION` only because the built-in `tui` command passes `--standalone`, and it
  also reports sessions I start by hand in that folder. docket does not ship or install these.
- `opencode -s` with an unknown ID silently starts a new session; `-s` together with `--standalone` was not tested
  in the spike, so the first build checks it.
- Claude Code asks whether to trust the folder the first time its TUI opens in a new workspace; docket does not
  pre-trust folders.

### Events and notifications (NORMATIVE)

Events: `workspace.created`, `workspace.deleted`, `workspace.error`, `bot.added`, `bot.removed`,
`session.started`, `session.working`, `session.waiting`, `session.done` (a turn ended),
`session.interrupted`, `session.error`, `session.ended`, `session.handed_over`, `message.undelivered`, `notify`, and those
of pull requests, `pr.*` ([prs.md](prs.md), "Events").

```json
{
  "event": "session.waiting",
  "time": "2026-12-18T09:12:00Z",
  "space": { "kind": "workspace", "name": "acme-7042", "dir": "/…/workspaces/acme-7042", "project": "/…/acme", "created_by": "bot:po" },
  "session": { "id": "3f9a1c2b7d10", "harness": "claude", "started_by": "bot:po", "state": "active" },
  "data": { "message": "…" }
}
```

`space` and `session` are `null` when they do not apply; `project` is `null` for a bot without a project;
`created_by` is the workspace's (`null` for a bot); workspace events (`workspace.*`) have `session` `null` and
`data.by` set to the caller;
`data` holds the event's details (`notify`: `text` and `from`; `session.waiting`: the request; `session.error`:
`reason`;
`session.interrupted`: `lost_turn` when `dk serve` finds at its start that a turn was lost; `message.undelivered`:
`from`, `to` and `text`).
`bot.added` is emitted by `dk bot new` and `dk bot add`, `bot.removed` by `dk bot rm`.

- Every event is handed to `dk serve`, which runs the handlers; a short command such as `dk notify` returns
  once `dk serve` has the event.
- `[[on]]` handlers have `event` (a name or a prefix such as `session.*`), `run` (a shell command) and optionally
  `started_by` (`"user:<name>"`, `"bot:<name>"` or a list of them, matched against the event's session; a handler with
  `started_by` never matches an event whose `session` is `null`). They are read from the user
  configuration, the project's `docket.toml` (for events in that project's workspaces) and the bot's `bot.toml`
  (for events in that bot, for events of sessions that bot started, wherever they run, and for events of
  workspaces it created). Each runs through `sh -c` in the space's folder (the home folder when `space` is `null`
  or the folder no longer exists), with the event JSON on
  stdin and `DOCKET_EVENT` set to the event's name and no other `DOCKET_*` identity variable, so `dk` run by a
  handler acts as the owner, for nobody (`DOCKET_FOR` is empty); asynchronously; it is killed after 10 seconds, and failures are written to
  `serve.log`, not retried.
- **Notifications are handlers.** docket has no other notification mechanism. The first `dk` command that writes the
  user configuration file, when it does not exist, writes, on macOS, handlers that show a notification (`osascript`) for `session.waiting` and
  `session.done` with the owner in `started_by`, and for every `notify`. When docket's Mac app runs, it shows them instead
  ([app.md](app.md), "Notifications"). I change or remove them like any handler.

### Deleting a workspace (NORMATIVE)

`dk ws rm <slug> [--project] [--force]` hands the deletion to `dk serve`, which carries out these steps holding the
workspace's lock, so the deletion completes even when the caller's own session is one that step 2 stops.
`dk ws rm` waits for the result and prints it; when the caller's session (`DOCKET_SESSION`) is in the workspace,
it returns as soon as `dk serve` has accepted the deletion. The result is logged to `serve.log` either way,
and a failure emits `workspace.error` with the reason.

1. Set the state to `deleting`.
2. Stop every session in the workspace at once (as `dk session stop`); a running turn is lost. A session in
   `handed_over` is marked `ended`; a TUI still running in my terminal is outside docket and loses its files in step 6.
3. Write each session's export to `.docket/sessions/<id>/export.json`.
4. Run the `before_delete` hooks (see Hooks).
5. For each bot that started a session in the workspace and is not the caller, send a message to the bot
   (as `dk send bot:<name>`, from docket): `workspace <slug> of <project> was deleted by <caller>`,
   where `<project>` is the project's name.
   A bot that is unavailable is skipped, and that is logged.
6. Remove each worktree, even with uncommitted or unpushed work, and delete its local branch.
   Remote branches are not touched. Sessions I run by hand in the folder lose their files.
7. Remove the workspace folder and emit `workspace.deleted`.

- When step 3 or 4 fails, the command stops before step 5, leaves the workspace in `deleting` with its files intact,
  and exits non-zero naming what failed. With `--force`, a failed export or hook is reported and skipped.
- When step 6 or 7 fails, the state stays `deleting`, everything left is printed, and `dk ws rm` again continues.
- Any caller may delete any workspace; what is for another person needs `--theirs` ([identities.md](identities.md)).
- A workspace in state `creating` has no sessions: steps 2 to 5 are skipped.

### Removing a bot (NORMATIVE)

`dk bot rm <name> [--delete] [--force]` is handed to `dk serve` like `dk ws rm`. It first checks the inventory:
a bot matched only by a glob cannot be removed from the inventory, so without `--delete` it fails before anything is
stopped. Then, holding the bot's lock: stop its sessions, export them to
`<bot>/.docket/sessions/<id>/export.json`, run the `before_delete` hooks (stopping on failure unless `--force`),
then remove its inventory entry and emit `bot.removed`. With `--delete`, the folder is deleted too.

### Session exports (NORMATIVE)

An export is one JSON document with: `space` (kind, name, folder, and `workspace.toml` or `bot.toml` as JSON,
plus the main session ID for a bot), `session` (the record), `launcher` (the command used),
for a workspace `repos` (each repository's `base`, `base_commit` and the worktree's `HEAD` commit),
and `conversation`: the entries of the session's log, in order.

### Session logs (NORMATIVE)

`dk serve` appends to `.docket/sessions/<id>.jsonl` as a session runs, one JSON object per line, with `time`,
`dir` (`out` for what docket sent, `in` for what the agent sent) and `message` (the ACP JSON-RPC message as sent
or received): every prompt, every `session/update`, every permission request and question with its answer, and the
end of every turn. Lines are written before the message is passed on, so the log survives a crash of `dk serve`
up to the last message. When a session is resumed and the agent replays its history, the replay is not logged again.
The log is deleted with its space. On deletion, exports are written for the `before_delete` hooks; without a hook
that copies them, they are deleted with the space too.

### Hooks (NORMATIVE)

```toml
[[before_delete]]
run = "cp -R \"$DOCKET_DIR/.docket/sessions\" \"$HOME/session-archive/$DOCKET_NAME-$(date +%s)\""
```

- For a workspace, the hooks in the user configuration and the project's `docket.toml` run; for a bot, those in the
  user configuration and its `bot.toml`. User hooks run first.
- Each runs through `sh -c` in the space's folder, synchronously, with the space's launcher variables (without the
  per-session ones: `DOCKET_SESSION`, `DOCKET_HARNESS`, `DOCKET_STARTED_BY`, `DOCKET_BOT_ID`) and the space's record
  as JSON on stdin (as in an export's `space`).
- A non-zero exit, or running longer than 5 minutes, is a failure.

### How it is verified

Every NORMATIVE requirement gets a test; the list below is the minimum. Each test writes its own user configuration
before running `dk`, so the default notification handlers are never written or fired; one test checks the defaults'
content in a configuration it lets `dk` create, without emitting events.
Tests run the real `dk` binary with `DOCKET_STATE_DIR` and `DOCKET_CONFIG_DIR` in a temporary folder, against
a fake ACP agent and a fake launcher. The fake agent is a hidden subcommand, `dk __fake-agent`, that answers
`initialize`, `session/new`, `session/prompt`, `session/cancel`, `session/load`, `session/resume`, `session/fork` and
`session/close`,
can raise a permission request and a question, replays history on `session/load` with `user_message_chunk` for
prompts, and has environment switches to stop advertising fork and to reject
`session/resume` and `session/load` (the earlier docket's `src/fake_agent.rs` on `main` is a starting point).
The fake launcher is a script the tests write into a temporary folder; it records its environment and working
directory, then runs the fake agent, or exits non-zero with given stderr:

- every normative command's success path, and creation failing at each step leaving nothing behind
- a killed creation leaves `creating`, which `dk ws rm` removes
- deletion: sessions stopped and exported, bots that started sessions get the prompt, a failing export or hook stops
  in `deleting`, `--force` continues, a failing removal is finished by a rerun
- the inventory: missing paths, invalid `bot.toml`, glob matches without `bot.toml`, duplicate names, comments kept
- launcher precedence and harness choice, the exact variables, a launcher that exits or times out
- `DOCKET_BOT_ID` turning into `created_by` and `started_by`
- the main session: first start, clear, a main session that cannot be resumed
- forks, and a fork to an agent without the capability
- queued sends, and `interrupted` after `dk serve` is killed and a resume on the next send
- `dk acp`, driven by a scripted ACP client in the tests: each target form, new, list, load with replay, turns from
  another client, a queued prompt, a permission request answered by the other client, cancel, disconnect
- `dk session open` with a fake `tui` script that records its environment: refused while working or without `tui`,
  the launcher process ended, `handed_over` refusing sends, prompts, forks and `dk bot start`, opening again,
  stopping a handed-over session
- `dk acp` with unsupported methods (method-not-found) and when `dk serve` is stopped (it exits)
- handlers filtered by `started_by`, `dk notify`, and the session log: its content, no duplicates after a resume,
  and the export's `conversation`
- `dk debug paths` printing the environment's configuration file with and without `dk serve` running, when the file
  is missing, and under `DOCKET_CONFIG_DIR`

### Not in this spec

- The AHP host interface and clients that want the whole host (an overview, other machines, a phone).
- Messages between bots and agents: [messages.md](messages.md).
- Triggers and schedules; credentials and authority.
- A sandbox that outlives a session (a container per workspace), terminals into it, and reaching `dk serve` from
  inside a container.
- Finding sessions started by hand in a space; the forge; a web UI.

## Open questions

None for this build. AHP, messaging, triggers and sandboxes are later specs,
listed under "Not in this spec", and this spec says what the build does until then.

## Changes

- 2027-01-01, with [groups.md](groups.md): `dk group`, `groups_dir`, and `group` in a session's record.
- 2026-12-30, with phase 2 of [identities.md](identities.md): `dk notify --to`; `dk ws rm` and `dk session stop` need
  `--theirs` for what is for another person.
- 2026-12-30, with [triggers.md](triggers.md): `dk wake`.
- 2026-12-30, with [identities.md](identities.md): people have names, and `me` is gone; `[machine] owner`, `[people]` and
  `dk person`; `for` in records and events, `--for`; one or more names in `started_by` of handlers; terminals have `DOCKET_STARTED_BY`,
  and terminals, setups, hooks and handlers `DOCKET_FOR`.
- 2026-12-29, with [machines.md](machines.md): `[machine]` and `[machines]`, `dk machine`, and `--on` and `@<machine>` for
  what is on another machine.
- 2026-12-27, with [follow.md](follow.md): `--follow`; `followed_by` in `dk session show`.
- 2026-12-26, from the test drive: `dk ws show` works outside any project ([projects.md](projects.md)).
- 2026-12-23, with [awareness.md](awareness.md): bots get a note in their system prompt; `DOCKET_NOTE`; the built-in
  `opencode` launcher; `dk skill`, which needs no `dk serve`.

- 2026-12-23, with [instances.md](instances.md): the host is called the daemon; `DOCKET_SOCKET` instead of the folder
  variables for everything it starts, with its `dk` first on `PATH`; `dk serve` is refused only in a session of its own
  instance; `dk serve stop` and `restart` are refused inside the docket they would end; `dk serve status`.
- 2026-12-23, with [messages.md](messages.md), approved by me and implemented. Where the two differ, messages.md holds:
  `dk send` replaces `dk session send` and takes bots; messages start with a line saying who sent them and where to
  reply; the queue is on disk; the event `message.undelivered`; `dk session show` no longer offers `dk bot start
  --prompt`; the `dk` of this `dk serve` is first on the `PATH` of launchers and TUIs.
- 2026-12-23, with [onboarding.md](onboarding.md), approved by me and implemented. Where the two differ, onboarding.md
  holds: `dk bot new <name>` with `--role` and `--in` instead of a path and `--name`; `bots_dir` and `projects_dir` in
  the user configuration; names typed for new bots are made valid.
- 2026-12-22: `dk session show`, so an agent can find out which session it runs in and what is around it. Nothing
  tells an agent to run it yet; that will be a skill.
- 2026-12-22: [icons.md](icons.md): `bot.toml` takes `[icon]`; `dk bot icon`; `dk bot new` takes `--color`, `--text`
  and `--image`.
- 2026-12-21: [project-sessions.md](project-sessions.md), revision 2: `dk serve` writes no session record or log
  into a space folder that no longer exists, for every kind of space, so it never makes the folder again; the first
  skipped write is noted in `serve.log`. Where the two differ, project-sessions.md holds.
- 2026-12-21: [project-sessions.md](project-sessions.md) makes a project a third kind of space: Terms, the
  `<space>` of commands and requests (`project:<name|path>`), Locks (a session start takes the project's lock),
  the launcher variables (`DOCKET_KIND` `project`), Events, Session exports and how `dk acp` finds its space from
  the current directory. Where the two differ, project-sessions.md holds.
- 2026-12-21: [projects.md](projects.md) replaces parts of this spec: Terms, Names and IDs, the project half of On
  disk, Projects and workspaces, Creating a workspace, Overlays, Port offsets, where sessions start in The host,
  Events, step 6 of Deleting a workspace and Session exports. Where the two differ, projects.md holds.
- 2026-12-19: `dk debug paths` prints where docket's files are (for now the user configuration with the inventory),
  without `dk serve`, so I or a bot can see which configuration file docket reads.
- 2026-12-19: `dk project ls`, so a bot (or I) can see every project, including those without workspaces,
  and their repositories.
- 2026-12-18, implemented: the field layouts are documented in `docs/files.md`.
- 2026-12-18, last review: the TUI handover is one way, so docket never takes a session back or logs TUI turns;
  `dk acp` does not support mode, model or config changes, and exits when `dk serve` goes away.
- 2026-12-18, review of `dk acp` and the TUI handover: replay on an attaching `session/new`, open requests on attach,
  questions only to clients with elicitation, prompts passed through as content blocks, cancel ends the client's own
  queued prompts, what prompts get on state changes, stopping a handed-over session, the TUI's environment,
  `--standalone` for opencode's TUI, docket IDs in relayed messages; compaction in a TUI is not recovered from.
- 2026-12-18, after the ACP proxy and TUI handover spikes: `dk acp` lets ACP clients attach to hosted sessions,
  passing nothing through; `dk session open` hands a session to its harness's TUI and logs the TUI's turns on return;
  launchers get an optional `tui` command.
- 2026-12-18, sixth review: docket adds nothing to a session's context; configuration is re-read on every use;
  tests write their own configuration; smaller clarifications. The review loop stopped here.
- 2026-12-18, fifth review: answers to forms; workspace events carry `created_by` and reach the bot that created the
  workspace; every command needs `dk serve`, and creation runs there too; `DOCKET_TIMEOUT_SCALE`; edge behaviour.
  The fork design was spiked against opencode and Claude Code and works as written
  ([`docs/spikes/ahp.md`](../spikes/ahp.md), "Moving a fork to its own process").
- 2026-12-18, fourth review: the branch starts from nothing but this spec; `dk serve` is started only by me and
  never inside a session, and clears identity variables; projects exist only through the inventory; bot handlers
  see events of sessions the bot started; forking a stopped session; session start takes the lock.

- 2026-12-18, third review: deletion runs in `dk serve`, so an agent can delete its own workspace;
  a main session in `ended` or `error` counts as none; a killed creation can be cleaned up; smaller clarifications.
- 2026-12-18, second review: session logs as JSONL files (also the export's conversation); sessions after a crash
  become `interrupted` and resume on send; `started_by` is inherited through `DOCKET_STARTED_BY`;
  notifications are only handlers, with filters by `started_by`; forks get their own process; a project lock
  for workspace creation; events run in `dk serve`; the launcher is recorded; command outputs and exit codes.
- 2026-12-18: after a fresh-context review. docket is replaced entirely and nothing carries over;
  counterparts are dropped for `started_by`, explicit messages and configurable notifications;
  added the minimal command set, the host's minimal behaviour (queueing, interruption), names and IDs,
  launcher precedence and `DOCKET_BOT_ID`/`DOCKET_STARTED_BY`, project resolution without a bot default,
  file locks, the event schema, hooks and exports for bots, and the test infrastructure.
- 2026-12-24, with phase 1 of [app.md](app.md): the Mac app too may start `dk serve`.
