# docket: goals, their workspaces, and the agent sessions working on them

Status: Accepted
Date: 2026-12-15

## Background

I work project by project, with about 3 goals in flight at once,
each usually a ticket that is done when its PR merges,
and a few agent sessions per goal in tmux panes (opencode, Claude Code, sometimes pi).
What goes wrong:
I lose track of what is in flight,
agents wait on me without my noticing,
I can't find the checkout an agent works in,
and worktrees and sessions pile up after a goal is done.
[direction.md](../direction.md) states the problem, the related tools (Kepler, Conductor),
and every decision with its date; this spec is the design built from them.

Today nothing ties a goal to its sessions or checkouts.
The harnesses each keep their own sessions:
Claude Code in `~/.claude/projects/` and its background process (`claude agents --json`),
opencode in its background service (`opencode service`, `opencode api`).
Both speak ACP (the Agent Client Protocol) through adapters,
and a session started over ACP is the harness's own session,
which its CLI can continue and ACP can load again (see direction.md, Checked).

## Reasoning

- **The goal is the unit, not the session.**
  I think in tickets and rarely return to an old session,
  so docket lists goals, and sessions only as parts of them.
- **Membership by folder.**
  A session belongs to a goal because it runs in the goal's folder.
  Launching through docket cannot be the only way in:
  a resume typed by hand, a second pane, or a session an agent starts would hide,
  and losing track is the problem.
- **Messages over terminals.**
  I review by reading what an agent wrote and the PR.
  ACP gives one message format for every harness,
  so docket hosts sessions over ACP by default and shows and answers them from the command line.
  Going deep is the harness TUI's job: docket hands the session over.
- **One writer per session.**
  Two programs writing one conversation fork it silently (checked with Claude Code).
  Every move of a session between places goes through docket's checks.
- **State must not go stale.**
  A background process, `dk serve`, keeps state current from the harnesses and the ACP streams,
  instead of trusting files that a killed session leaves behind.
- **Extend by commands, not plugins.**
  docket emits events and runs configured commands,
  so notifications, tmux flags, and Slack are scripts, in any language.
- **Never lose work by accident.**
  Creating a goal either fully succeeds or leaves nothing;
  closing one refuses while anything could be lost, unless forced.

## Alternatives considered

- **Adopt Kepler.**
  It has most of the features, but it is a commercial desktop app beside my terminal,
  keeps its state outside the project, and does not support pi.
- **Ledger without a background process, hooks writing state files** (the first direction).
  Rejected: nothing corrects a record left stale by a killed or crashed session,
  and notifications and hosted sessions need a process anyway.
- **Build in two versions, TUI sessions first and ACP later.**
  Rejected 2026-12-15: one design, built once, with ACP as the default.
- **A foreground ACP chat without `dk serve`.**
  Rejected: a third chat interface beside the harness TUIs,
  with no walking away from a running turn and nothing for a web frontend.
- **A chat TUI inside docket.**
  Rejected: `dk show` and `dk reply` cover managing at a high level,
  and the harness TUIs already do going deep.
- **Typing replies into a pane (`tmux send-keys`).**
  Rejected: the pane may show a permission menu or my half-written message.
- **One adapter process for many hosted sessions.**
  Rejected: one crash would take down every session on it.
- **TypeScript**, for ACP's official SDK and in-process plugins.
  Rejected for Rust: ACP has an official Rust crate,
  plugins are commands so their language does not matter,
  and Node is needed only for the Claude Code adapter either way.

## Design

### Terms

- **Project**: a directory with `docket.toml` at its root.
- **Harness**: an agent tool docket runs sessions in: Claude Code (`claude`) or opencode (`opencode`).
  A project commits to one, its **project's harness**;
  a session of any other harness is **foreign** to it.
- **Goal**: a folder `goals/<slug>/` in a project.
- **Goal ID**: the first 12 hex characters of the SHA-256 of the goal's slug.
  Its **handle** is the shortest prefix of it, at least 4 characters, that no other open goal's ID starts with.
- **Session**: one harness session, identified by its harness and the harness's session ID.
- **Place** of a session: `hosted` (by `dk serve` over ACP), `pane` (a TUI in a tmux pane),
  `background` (the harness's own background process), or `ended`.
- **Activity** of a session: `working`, `waiting` (a permission request or a question),
  `unread` (its last turn ended after I last looked), `idle`,
  `interrupted` (a hosted turn was cut off by a crash), or `error`.

### On disk (NORMATIVE)

```
<project>/
├── docket.toml
├── repositories/                   the folder is configurable
│   ├── <repo>.git/                 a bare clone, made by `dk repo add`
│   └── <repo>/                     or a checkout
├── overlays/<repo>/                files every new worktree of <repo> gets, and setup.sh
└── goals/
    ├── <slug>/
    │   ├── GOAL.md                 what should be achieved; written by `dk new`, then by me and agents
    │   ├── .goal/
    │   │   ├── goal.toml           slug, title, source, repos, state, created, port_offset
    │   │   └── sessions/<id>.toml  one per session docket has seen
    │   └── <repo>/                 worktree of repositories/<repo>, branch <slug>
    └── .archive/<slug>/            GOAL.md and .goal/ of a closed goal
```

- NORMATIVE. `goal.toml` has a `state` of `creating`, `active`, or `closing`.
- NORMATIVE. A repository named `<repo>` is `repositories/<repo>.git`, a bare clone,
  or `repositories/<repo>/`, a checkout. When both exist, every command that uses `<repo>` fails and names both.
  `<repo>` never includes `.git`.
- NORMATIVE. A session record holds the harness, the session ID, whether docket hosts it,
  the last agent message, any open request, queued replies, when I last looked,
  and when I closed it, if I did.
- The format of each file is the builder's, as long as it is TOML and documented.
- `dk init` writes `docket.toml` and, when the project root is a git repository,
  adds `/goals/` to its `.gitignore`.
- `docket.toml` names the repositories folder, the project's harness,
  per-repository base-branch overrides, adapter commands (see Sessions), and event handlers (see Events).

### Processes

- **`dk serve`**: one per user, listening on a Unix socket in the user's runtime or state directory.
  `dk` starts it when it needs it and it is not running.
  It hosts the ACP sessions, keeps every session's state current,
  polls the forge, and emits events.
  It remembers each project `dk` was run in and watches all of them.
- **`dk`**: the CLI. Everything except `dk cd` and `dk edit` goes through `dk serve`.
- Goals are files in the project and the files are the source of truth;
  `dk serve` keeps only state derived from them and from the harnesses.

### Sessions

- NORMATIVE. A session belongs to the goal whose folder contains its working directory,
  however it was started.
  Sessions outside goal folders are not shown.
- **One harness per project** (NORMATIVE).
  - `harness` in `docket.toml` is the project's harness; `claude` when it is not set.
    `dk run`, `dk host`, `dk open`, and the web UI start and resume sessions only with it,
    and there is no way to pick another harness for one session.
  - Foreign sessions are ignored:
    `dk ls`, `dk show`, and the web UI do not list them, they do not count toward a goal's status,
    `dk done` neither refuses because of them nor stops them,
    `dk serve` writes no records and emits no events for them, and does not read other harnesses for the project.
    The one exception is a session `dk serve` hosts: it stays listed until it is closed,
    so no adapter runs unseen.
  - A handle that names only a foreign session's record fails with
    `session <handle> belongs to <harness>; this project uses <harness>`.
  - A `harness` that docket does not know makes every request in that project fail with
    `unknown harness "<name>" in docket.toml; docket knows claude, opencode`.
    `dk serve` leaves the project out of its polls; other projects are not affected.
  - Changing a project's harness is not supported:
    the old harness's sessions stay in the harness and their records stay in `.goal/`,
    hidden. Moving goals or sessions to another harness is out of scope.
- **Hosted sessions** run through one ACP adapter process each, started by `dk serve`:
  `opencode acp`, and `@agentclientprotocol/claude-agent-acp` for Claude Code.
  NORMATIVE. Adapter versions are pinned in docket's configuration.
  NORMATIVE. The adapter command is the harness's `adapter` command (see Harness commands).
  When an adapter fails before its session starts, `dk run` fails with the adapter's last stderr lines.
  `dk serve` advertises elicitation support, so Claude Code's questions arrive as `elicitation/create` forms.
  Activity comes from the protocol:
  a prompt running is `working`,
  an open `session/request_permission` or `elicitation/create` is `waiting`,
  the end of a turn is `unread` until I look.
  NORMATIVE. A hosted session keeps the commands its adapter last announced
  (ACP `available_commands_update`: name, description, input hint), replacing them on each announcement,
  and `dk serve` reports them with the session.
  docket shows them as the adapter sends them, built-in ones such as `compact` included;
  a prompt `/<name> <input>` reaches the agent unchanged, which is how ACP invokes a command.
- **Sessions docket does not host** are discovered and followed by `dk serve`:
  - Each is read with its harness's `api` command, in the project root (see Harness commands).
  - Claude Code: `claude agents --json` (session ID, directory, pid, busy or idle), polled every few seconds,
    and a check that the pid is alive.
    "Waiting" comes from a hook (`Notification`, cleared by `UserPromptSubmit`) that reports to `dk serve`.
    Reports for sessions docket hosts are ignored.
  - opencode: its background service's event stream (`GET /api/event`):
    `session.execution.started` is working;
    `session.execution.succeeded`, `.failed`, `.interrupted`, and `session.idle` end a turn;
    `permission.asked` and `form.created` (a question) are waiting,
    until `permission.replied`, `form.replied`, or `form.cancelled`.
    `GET /api/session/active` and the session endpoints fill in state when `dk serve` starts.
  - The pane of a session is found by matching its pid, or an ancestor's, against `tmux list-panes`.
- **Harness commands** (NORMATIVE).
  docket runs a harness in three ways, each a command it starts without a shell:

  | Use | docket appends | Runs in | Must |
  |---|---|---|---|
  | `adapter` | nothing | the goal folder | speak ACP over stdio |
  | `api` | `GET <path>` (opencode), `--json` (Claude Code) | the project root | print the answer as JSON on stdout and exit 0, or exit non-zero |
  | `tui` | `-s <id>` or `--prompt <text>` (opencode), `--resume <id>` or the prompt (Claude Code) | the session's or goal's folder | start the harness's TUI |

  - They are set in `[harnesses.<name>]` of `~/.config/docket/config.toml` and of the project's `docket.toml`:
    `command` is the harness itself, and `adapter`, `api`, and `tui` override one use.
    Only the project's harness's entry is used for a project;
    the user's file may hold an entry for every harness, as defaults for the projects that pick it.
  - From `command`, opencode's adapter is `command` + `acp`, its api `command` + `api`, its tui `command`;
    Claude Code's api is `command` + `agents`, its tui `command`, and its adapter is not derived.
  - For each use, the project's file wins over the user's;
    within a file, the use's own key wins over `[adapters]`, which wins over `command`.
    Without any, the defaults: the pinned adapters, `opencode api`, `claude agents`, `opencode`, `claude`.
    An empty command is an error.
  - `[adapters]` stays as another name for `adapter`.
  - How a command reaches the right data, server, or credentials is the command's business, not docket's:
    a wrapper such as ocenv owns that.
  - When an `api` command fails, runs longer than 5 seconds, or prints no JSON,
    its sessions keep the state of its last good read, marked as last known,
    and `dk ls`, `dk show`, and the web UI show one line naming the harness, the command, and the reason.
    A request waits for it at most those 5 seconds.
    A default `api` command that does not exist is a harness not installed: no sessions, and no line.
- NORMATIVE. The Claude Code hook is installed into `~/.claude/settings.json` by `dk setup`,
  only after I confirm.
  The hook exits quickly and successfully in every case:
  outside a goal, without `dk serve` running, or on any error.
  It never starts `dk serve`.
- NORMATIVE. Wherever a command takes a goal (`<slug>` below, except in `dk new`),
  it takes the goal's slug or a prefix of its ID, case ignored:
  an open goal whose slug is exactly the text is that goal;
  otherwise a prefix of at least 4 characters that starts exactly one open goal's ID names that goal.
  A prefix that starts several goals' IDs fails with
  `"<prefix>" matches goals <handle> (<slug>), …; type more of its ID`, and the command changes nothing.
  A shorter hex prefix that names no goal fails naming the 4-character minimum.
  In `dk show`, a text that is no goal's slug but names both a goal by its ID and a session by its handle
  fails with `"<text>" names goal <handle> (<slug>) and session <handle>; type more of the one you mean`.
  The slug stays the goal's folder, branch, `DOCKET_GOAL`, and the goal in events.
- "When I last looked" is updated by `dk show` for that session, `dk reply`, `dk open`,
  and, for pane sessions, by the `UserPromptSubmit` hook.
- Session handles on the command line are unique prefixes of the session ID within the project;
  the builder may add a shorter alias.

### Commands

```sh
dk init                                    # make this directory a project
dk setup                                   # install the Claude Code hook, after confirming
dk repo add <url> [<name>]                 # clone a repository, bare, into repositories/<name>.git
dk new <slug> <text> [--repo <repo>]…      # goal folder, GOAL.md with <text>, a worktree per repo
dk add <slug> <repo>…                      # a worktree per repo added to a goal that exists
dk cd <slug>                               # shell function: cd into the goal folder
dk cd [--root]                             # shell function: cd to the project root
dk path [<slug>|--root]                    # print the goal folder, or the project root
dk shell-init [zsh|bash|sh]                # the shell function for dk cd, and tab completion
dk edit <slug>                             # open the goal folder in my editor
dk run <slug> [<prompt>] [--tui]           
                                           # start a session: hosted by default, in this pane with --tui
dk ls                                      # the project's goals, those needing me first
dk show <slug|session> [--all]             # sessions, last messages, open requests; PRs and CI
dk reply <session> <text|option>           # prompt a hosted session or answer its request
dk cancel <session>                        # cancel a hosted session's running turn
dk close <session> [--cancel]              # I am finished with a session: stop hosting it, hide it
dk open <session> [--cancel]               # go to where the session is, or bring it into this pane
dk host <session>                          # move a session that runs nowhere into dk serve
dk done <slug> [--force]                   # check, stop sessions, remove worktrees, archive
dk serve [status|stop]                     # the background process; normally started by dk
dk web                                     # open the web UI in the browser
```

- NORMATIVE. `dk path` without a goal, and `dk path --root`, print the project root:
  the folder with `docket.toml`, found from the current directory as every command finds it.
  `dk cd` and `dk cd --root` go there through the shell function from `dk shell-init`, as plain `cd` goes home;
  `dk cd <slug>` still goes to the goal folder.
  `--root` together with a goal is a usage error (exit 2).
  Outside a project, both fail with the "not in a docket project" error,
  and the shell function leaves the current directory unchanged and returns non-zero.
  The shell function (zsh, bash, and `sh`) passes every other command to `dk` unchanged.
- NORMATIVE. **Tab completion.** For zsh and bash, `dk shell-init` also registers tab completion for `dk`;
  for `sh` it prints only the shell function.
  Subcommands and flags complete, and so do:
  goal slugs for the goal argument of `dk cd`, `dk path`, `dk edit`, `dk run`, `dk add`, `dk done`, and `dk show`,
  and repository names, as `dk new --repo` accepts them, for `dk new --repo` and the repositories of `dk add`.
  The names come from the project found from the current directory, at the moment tab is pressed;
  archived goals are not offered.
  Outside a project, or when the project cannot be read, nothing is offered and nothing is printed to the terminal.
  In zsh the registration needs `compinit` to have run, so `eval "$(dk shell-init zsh)"` goes after it;
  when it has not run, the eval still succeeds and only completion is missing.
  `dk` answers completion requests itself when `DOCKET_COMPLETE` names the shell
  (clap_complete's dynamic completion, with its variable renamed so a stray `COMPLETE` in the environment cannot trigger it).
- `dk run` without `<prompt>` tells the agent to read `GOAL.md` and work toward it.
  It starts the project's harness.
  NORMATIVE. `--claude` and `--opencode` fail with
  `the harness is set per project: harness = "<name>" in docket.toml`,
  and a request to `dk serve` that names a harness other than the project's is refused.
  Hosted, it returns at once and prints the session's handle.
  With `--tui` it replaces itself with the harness's TUI in this pane, in the goal folder.
- `dk ls` shows, per goal:
  its handle (NORMATIVE: as the first column, `ID`), the goal's state (needs me, working, idle, merged and ready for `dk done`),
  its sessions' activity, and per repository the PR and CI status and the change summary.
  A goal needs me when a session is `waiting`, `unread`, `interrupted`, or `error`, or CI is red.
- NORMATIVE. The **change summary** of a worktree is the files changed, lines added, and lines removed
  between its working tree and the merge base of its HEAD with the repository's base
  (`origin/<default branch>`, or the override), as `git diff --shortstat <merge-base>` counts them:
  committed and uncommitted changes to tracked files, untracked files not counted.
  It shows `?` when the base cannot be resolved.
  `dk serve` refreshes it with the forge poll and when the worktree changes; computing it never fetches.
- `dk show` shows the goal's port offset, and each session's place, activity, last agent message,
  an open request with its numbered options, and queued replies.

#### `dk repo add` (NORMATIVE)

1. `<name>` defaults to the last path segment of `<url>` without `.git`.
   Refuse if `repositories/<name>.git` or `repositories/<name>` exists.
2. `git clone --bare <url> repositories/<name>.git`.
3. Set `remote.origin.fetch` to `+refs/heads/*:refs/remotes/origin/*`, `git fetch origin --prune`,
   and `git remote set-head origin --auto`.
4. Delete the local branches the bare clone made from the remote's branches,
   so a branch exists locally only when a goal made it.

When a step fails, it removes `repositories/<name>.git` and exits non-zero with the cause.

#### `dk reply` (NORMATIVE)

- It reaches only hosted sessions.
  For any other session it refuses and names `dk open`.
  It never types into a pane.
- On a permission request, `<option>` is the option's number as `dk show` lists it, or its ID.
- On a question, `<text|option>` answers the form: an option's number, or free text for its "Other" field.
- On an idle or unread session, `<text>` is a new prompt.
  On an `interrupted` session, docket loads the session again and then sends the prompt.
- On a working session, the reply is queued and sent when the turn ends;
  `dk show` lists it as queued.

#### `dk open` (NORMATIVE)

It never starts a second copy of a session that is running.

| Place | What `dk open` does |
|---|---|
| pane | switches tmux to that pane; outside tmux it prints the pane |
| background (Claude Code) | `claude attach <id>` in this pane |
| opencode service, live | attaches to the session there, which opencode allows between clients of its service |
| hosted | waits for a running turn to end (`--cancel` cancels it instead), closes the session, stops its adapter, then resumes the session in this pane |
| ended | resumes the session in this pane |

#### `dk host` (NORMATIVE)

It refuses while the session runs anywhere else, and names where.
Otherwise it loads the session into a new adapter process.

#### `dk close` (NORMATIVE)

- It marks the session closed in its record and never deletes anything:
  the conversation stays in the harness.
- A hosted session is closed with `session/close` and its adapter stopped.
  While it runs a turn or waits on me, `dk close` refuses and names `--cancel`,
  which cancels the turn first.
- A session running in a TUI or in opencode's service is only marked closed:
  docket cannot stop it.
  While it is working or waiting on me, `dk close` refuses.
- `dk show <slug>` leaves closed sessions out and prints their count, naming `--all`, which lists them.
  `dk ls` and the goal's status leave them out.
- A closed session is open again when `dk reply`, `dk open`, or `dk host` uses it,
  or when it is working, waiting on me, or has ended a turn I have not read.

### Creating a goal: `dk new` (NORMATIVE)

1. Refuse if `goals/<slug>/` or the archive entry for `<slug>` exists.
2. Write `goal.toml` with state `creating` and the goal's port offset (see Port offsets).
3. For each repository: `git fetch origin`, then `git remote set-head origin --auto`,
   and take the base from `refs/remotes/origin/HEAD`, unless `docket.toml` overrides it.
   If the fetch fails, stop; never fall back to a local branch.
4. Create the worktree `goals/<slug>/<repo>` on a new branch `<slug>` from the base.
   If the branch exists locally or on the remote, stop.
5. For a repository that is a checkout, copy the files named by its `.worktreeinclude`:
   a file is copied when it is ignored by git and matches a pattern in `.worktreeinclude`,
   which uses `.gitignore` syntax.
   No `.worktreeinclude`, or a bare repository, no copying.
6. Put the repository's overlay files into the worktree (see Overlays).
7. When every worktree is made, run each repository's `setup.sh`, in the order the repositories were named.
8. Write `GOAL.md` with `<text>`, set the state to `active`,
   and emit `worktree.created` per repository and `goal.created`.

When a step fails, `dk new` removes the worktrees and branches it created and the goal folder,
and exits non-zero with the cause; for a failed `setup.sh`, the cause includes the end of its output.
If removing fails too, it prints every path and branch left behind.
If `dk new` is killed, the goal stays in state `creating`:
`dk ls` shows it as incomplete, and `dk done --force` removes it.

### Adding repositories to a goal: `dk add` (NORMATIVE)

When a goal's scope grows, `dk add <slug> <repo>…` gives it a worktree per named repository,
made as `dk new` makes one. `<slug>` is a slug or an ID prefix, as for every goal argument.
It runs in `dk serve`, holding the goal's lock, which `dk done` holds too, so neither runs while the other changes the goal.

1. Refuse, changing nothing, when the goal is not `active` (`creating` or `closing`),
   a repository is named twice or is already in `goal.toml`'s `repos`,
   `goals/<slug>/<repo>` exists, or a repository is unknown or both bare and a checkout.
2. Add the repositories to `goal.toml`'s `repos`, before any worktree is made.
3. For each repository, in the order named, `dk new`'s steps 3 to 6:
   fetch and take the base (never falling back to a local branch),
   create the worktree `goals/<slug>/<repo>` on a new branch `<slug>` from the base (stop if the branch exists locally or on the remote),
   copy `.worktreeinclude` files, and put the overlay files in.
4. When every new worktree is made, run each new repository's `setup.sh`, in the order named,
   with the same environment as for `dk new`.
5. Emit `worktree.created` per repository, with the same data as `dk new`,
   and print `  <repo>/  worktree on branch <slug>` per repository.

When a step fails, `dk add` removes the worktrees and branches it created,
puts `goal.toml`'s `repos` back as they were, and exits non-zero with the cause;
for a failed `setup.sh`, the cause includes the end of its output.
The goal's other worktrees are never touched.
If removing fails too, it prints every path and branch left behind.
If `dk add` is killed, the repositories stay listed in `goal.toml`, so `dk done` removes what was made of them;
a listed repository whose worktree is missing does not stop `dk done`.

Sessions running in the goal see the new folder; nothing restarts them.

### Overlays (NORMATIVE)

`overlays/<repo>/` at the project root holds what every new worktree of `<repo>` needs and git does not have.
No folder, nothing to do.

- Every file in it, at any depth, except `setup.sh` at its top, goes to the same relative path in the worktree,
  creating folders as needed.
  A file whose name ends in `.copy` is copied, without the suffix;
  every other file becomes a symlink to the overlay file's absolute path.
- An overlay never replaces a file: when the path exists in the worktree,
  tracked or copied through `.worktreeinclude`, `dk new` fails and names it.
- Each path is added to the repository's `info/exclude`, once, as `/<path>`,
  so it never shows in `git status` and `git add -A` never stages it.
  So `dk done` does not count overlay files as uncommitted work,
  and what an agent changed in a copied file is gone after `dk done`.
- `setup.sh`, when it exists, runs in the worktree after every worktree of the goal has its overlay files.
  If it is not executable, `dk new` fails and says so.
  Its environment has `DOCKET_PROJECT_DIR`, `DOCKET_GOAL` (the slug), `DOCKET_GOAL_DIR`, `DOCKET_REPO`,
  and `DOCKET_PORT_OFFSET`, paths absolute.
  A non-zero exit fails `dk new`. There is no timeout.

Guidance: a symlinked file is shared by every goal, so editing it in one goal changes it in all of them;
a file an agent or `setup.sh` may change belongs in a `.copy`.
Overlays apply when a worktree is made; a goal that exists gets later changes only through its symlinks.

### Port offsets (NORMATIVE)

- A goal's port offset is the smallest multiple of 100, from 100,
  that no other goal folder in `goals/` holds, whatever its state.
  Archived goals hold none, so `dk done` frees its offset.
  A goal made before port offsets existed holds none and gets none.
- `dk serve` assigns offsets one goal at a time per project, so two goals created at once never share one.
- `DOCKET_PORT_OFFSET` is set for `setup.sh` and for every process docket starts for the goal's sessions:
  the adapters `dk serve` runs and the TUIs of `dk run --tui` and `dk open`.
  A session I start by hand does not have it; it is in `.goal/goal.toml`,
  and `setup.sh` can write it where the repository reads its ports.

### Closing a goal: `dk done` (NORMATIVE)

Without `--force`, `dk done` refuses, listing every reason, when:

- a worktree has uncommitted changes;
- a worktree has unpushed commits:
  its HEAD is neither on its remote branch nor the head commit of its merged PR,
  which covers squash merges and remote branches deleted after merging;
- a PR of the goal is open;
- a session of the goal is working, or runs in a pane or the harness's background.

With `--force` it lists the same reasons as warnings and goes on.

Steps, each safe to repeat:

1. Set the state to `closing`.
2. Close hosted sessions and stop their adapters; with `--force`, cancel running turns first.
   With `--force`, stop sessions in panes (SIGTERM) and in the background (`claude stop`).
3. Per repository: remove the worktree (forcibly with `--force`) and delete the local branch.
   Delete the remote branch only when its PR is merged, and never the default branch.
4. Move `GOAL.md` and `.goal/` to `goals/.archive/<slug>/` and remove the goal folder.
5. Emit `goal.done`.

Conversations stay in the harnesses' stores; `dk done` deletes none.
If `dk done` stops partway, the goal stays in state `closing` and running `dk done` again finishes it.

### Hosted sessions when something fails (NORMATIVE)

- **The adapter process exits**: the session becomes `interrupted` and `session.interrupted` is emitted.
  The conversation up to the last finished turn stays in the harness's store.
- **`dk serve` crashes or is stopped**: the adapters stop with it and running turns are lost.
  On start, `dk serve` marks every session it hosted that was working as `interrupted`.
- **A prompt fails** (login expired, quota used up, adapter error):
  the session becomes `error` with the adapter's message, and `session.error` is emitted.
- **A permission request or question is never answered**: the session waits, without a timeout
  and without automatic answers.

### Events (NORMATIVE)

Events:
`goal.created`, `goal.done`, `worktree.created`,
`session.started`, `session.working`, `session.waiting`, `session.done`,
`session.interrupted`, `session.error`,
`pr.opened`, `pr.merged`, `ci.failed`, `ci.passed`.

Each is delivered as one JSON object:

```json
{
  "event": "session.waiting",
  "time": "2026-12-15T09:12:00Z",
  "project": "/path/to/project",
  "goal": "ACME-7042-upload-retry",
  "session": { "id": "…", "harness": "claude", "place": "hosted", "activity": "waiting" },
  "data": { "message": "…", "options": ["…"] }
}
```

`goal` and `session` are `null` when they do not apply; `data` depends on the event.

Handlers are configured in `~/.config/docket/config.toml` and the project's `docket.toml`, and both apply:

```toml
[[on]]
event = "session.waiting"   # an event name, or a prefix such as "session.*"
run = "my-notifier --title docket"
```

- Each handler runs through `sh -c` in the project root,
  with the event JSON on stdin and `DOCKET_EVENT` set to its name.
- Handlers run asynchronously; docket never waits on one.
  A handler is killed after 10 seconds.
  Failures are logged and not retried.
- A built-in handler sends a macOS notification for `session.waiting`, `session.done`, and `ci.failed`.
  It is on by default and can be turned off in the configuration.

### Web UI

`dk serve` also serves a web UI, for reading what agents say and answering them
in a cleaner way than the terminal allows.
The CLI stays complete; the web UI uses the same requests.

#### What it shows and does (NORMATIVE)

- Goals of every project `dk serve` knows, those needing me first,
  with their status, PRs, CI, and change summaries per repository, and the goal's port offset.
- A goal's sessions, closed ones behind a count.
- A session's conversation, rendered as Markdown (see below); the CLI keeps showing the last message.
- Progress of a hosted session while its turn runs:
  the agent's text and tool calls of the running turn, updated as they stream.
- An open question or permission request, with its options as buttons and, for questions, a text answer.
- A reply box for hosted sessions, ended ones included (replying loads them again).
- NORMATIVE. A session docket hosted and no longer runs gets the reply box wherever its harness lists it,
  unless it is running somewhere else, where `dk reply` would refuse it:
  in a pane, in a terminal, in Claude Code's background, or working or waiting in opencode's service.
  opencode's service lists every stored session, those docket hosted included,
  so its list cannot tell a session that ended from one idle in a TUI.
  `dk serve` reports with each session whether it takes a reply (`replyable`), and the page follows it.
- Other sessions running in a TUI or in opencode's service are read-only:
  the page shows their place, activity, and last message, and names `dk open <session>`,
  but offers no reply.
- Actions: start a session (`dk run`), reply or answer, cancel a turn, close a session,
  create a goal (`dk new`, with the project's repositories to choose from),
  and finish a goal (`dk done`): the page shows why `dk done` refuses and offers to close anyway.
- **Starting a session connects first, then asks for the prompt**,
  so the harness's commands (skills among them) are known while I write it:
  - Opening the start dialog starts the session without a prompt:
    the adapter starts, `session/new` runs, `session.started` is emitted,
    and the session is hosted and `idle`, with no turn and no other event.
  - The dialog then shows a prompt box. Sending it is a reply to the session;
    an empty prompt sends what `dk run` sends without one.
  - Cancelling the dialog before sending closes the session as `dk close` does:
    its adapter stops and the session is hidden.
    Closing the browser instead leaves it hosted and idle until I close it.
  - When the adapter fails to start, the dialog shows the error `dk run` would show, and no session is left.
- **`/` offers the session's commands** in the start dialog's prompt box
  and in a hosted session's reply box, but not while the session waits on a question or permission request.
  Typing `/` at the start of the box lists the commands, filtered as I type,
  each with its description and input hint; choosing one inserts `/<name> `.
  With no commands announced, nothing is listed and the text is sent as typed.
- The page updates by itself when anything it shows changes, without reloading.
- Opening a session marks it read; showing a goal's list does not.

#### A session's conversation

The session view shows the whole conversation, read from the harness's own store,
so it is the same wherever the session runs (hosted, a TUI, Claude Code's background, opencode's service).

- NORMATIVE. It shows, oldest at the top:
  my prompts;
  the agent's text, merged between two prompts or notices;
  the agent's tool calls, collapsed with that text into a count that opens to each call's name and title;
  and notices: a background task finished (Claude Code's `task-notification` summary, opencode's `synthetic` message)
  and the conversation was compacted.
  It leaves out thinking, tool output, system reminders, hook output, and subagents' own conversations.
- The newest messages come first; older ones load on request.
- Claude Code: the transcript (`~/.claude/projects/<folder>/<id>.jsonl`) is read along the branch
  that ends at its newest entry, across compactions.
  opencode: `GET /api/session/<id>/message`, paged with its cursor, through the project's `api` command.
- Each harness turns its store into the same messages behind one harness method;
  nothing else in docket reads a store's format.
- NORMATIVE. A running hosted turn is not shown twice:
  while a hosted session works or waits, its conversation ends with that turn's prompt,
  and the turn's live progress follows it.
- While a session docket does not host works, an open session view reads its conversation again every few seconds.
- NORMATIVE. When the store cannot be read (no transcript, the `api` command fails or times out, nothing in it parses),
  the view shows the last message and progress as before, and one line `conversation unavailable: <reason>`.
  Lines that do not parse are skipped. A session whose store has nothing yet shows an empty conversation.
  Reading one session's store never delays any other request.
- NORMATIVE. **A hosted turn the agent starts itself**, without a prompt
  (Claude Code does when a background task finishes):
  its updates do not go into the last turn's progress.
  Once they stop for a moment, docket reads the session's last message from the store;
  when it differs from the recorded one, docket records it and the turn's end, so the session is `unread`,
  and emits `session.done`. `dk show` and `dk ls` see the same.
  The session does not show `working` during such a turn.

#### A reply to something that changed (NORMATIVE)

- The page sends, with every reply, what it was answering:
  the open request it showed, or none.
- If the session's open request is no longer that one, `dk serve` refuses the reply and sends nothing.
  The page keeps the text as a draft, shows what changed, and lets me send it again.
- Drafts are kept in the browser per session until sent, across reloads.

#### Access (NORMATIVE)

- It listens on `127.0.0.1` only; the port is set by `web_port` in `config.toml`, by default 7766.
  If the port is taken, `dk serve` runs without the web UI and logs why.
- A secret token in the state directory, readable only by me, guards it.
  `dk web` opens `/login?token=…`, which sets an `HttpOnly`, `SameSite=Strict` cookie.
  Every `/api` request without the cookie is refused with 401.
- Requests whose `Host` is not `127.0.0.1:<port>` or `localhost:<port>` are refused with 403,
  and so are state-changing requests whose `Origin`, when present, is not that host.

#### Building it

- The frontend is a TypeScript app built with Vite, in `web/`.
  `cargo build` builds it and embeds the result in the binary, so `dk` stays one file to install;
  building docket needs Node, which the Claude Code adapter needs anyway.
- `dk new` and `dk done` move into `dk serve`, so the web UI and the CLI share one implementation.

### Forge

- PR and CI state per repository come from `gh` (GitHub) or `glab` (GitLab),
  chosen by the remote's host, for the branch checked out in each worktree.
  The branch is read from the worktree's HEAD, never stored.
- `dk serve` polls active goals about every minute and on demand.
- When the forge cannot be reached or the CLI is not logged in,
  `dk ls` and `dk show` show the last known state with its age, or `?`, and never block.

### Stack

Rust, with the `agent-client-protocol` crate, tokio, and clap.
Node is required on the machine for the Claude Code adapter.

### How it is verified

- NORMATIVE. Every normative requirement has an automated check.
- A fake ACP agent, part of the test suite, that starts sessions, announces commands, asks for permission,
  asks questions, runs long turns, fails prompts, and exits on cue.
  It drives `dk reply` (including queueing), `dk cancel`, `dk open`, `dk host`,
  and the failure paths of hosted sessions without spending tokens.
- A crash test: kill `dk serve` during a turn, start it again,
  and check that the session is `interrupted` and a reply resumes it.
- Git tests on temporary repositories with a bare remote:
  a default branch of `develop`, a stale `origin/HEAD`, an unreachable remote,
  an existing branch with rollback, a `.worktreeinclude`,
  `dk repo add` (a `develop` default, a failed clone leaving nothing, a name in use),
  a goal from a bare repository, overlays (nested, symlinked and `.copy`, a clash with a tracked file,
  excludes that keep `git status` clean and `dk done` willing),
  `setup.sh` (its environment and order, a failure rolling back every worktree, a file that is not executable),
  `dk add` (each refusal, a branch on origin, a failed `setup.sh` leaving the other worktrees, a race with `dk done`),
  port offsets (the smallest free one, freed by `dk done`, in the fake agent's environment),
  the change summary (committed, uncommitted, untracked, a base that cannot be resolved),
  each refusal of `dk done`, a squash merge, a remote branch deleted after merging,
  and `dk done` resumed after stopping partway.
- The forge and the harness discovery behind interfaces,
  tested with recorded output of `gh`, `glab`, `claude agents --json`, and opencode's API.
- Conversations: recorded stores (a Claude Code transcript with a background-task notification, a branch,
  a compaction, and a subagent; opencode pages with a cursor and a `synthetic` message),
  and the fake agent writing a transcript, including a turn it starts itself.
- Event handlers: a handler that hangs is killed, one that fails is logged, neither blocks docket.
- End-to-end tests against the pinned real adapters, run on demand because they cost tokens.

### Not in this build

A terminal dashboard (`dk` without arguments), phone or network access to the web UI,
live progress for sessions docket does not host (their conversation refreshes instead),
`working` during a hosted turn the agent starts itself, tool output and subagents' conversations in the web UI, notifications that open the web UI,
headless runs started by webhooks or CI, fetching tickets,
pi (through `pi-acp`; nothing here may rule it out),
a launchd service for `dk serve`, remote agents,
sessions scoped to one repository within a goal,
choosing MCP servers and skills per goal, a template for `GOAL.md`, a prefix for goal branches,
converting a checkout in `repositories/` to a bare clone (`dk repo add` it again under the same name after moving the checkout away),
and stopping idle hosted adapters without `dk close`.

## Open questions

- **A project folder Claude Code does not trust.**
  There, Claude Code, through the CLI or the adapter, silently skips the project's `CLAUDE.md`.
  Until it is settled, `dk init` tells me to open Claude Code once in the project root to trust it;
  docket does not read Claude Code's internal configuration.
- **opencode TUIs on another server.**
  The stream covers sessions run by opencode's background service.
  A TUI started with `--standalone` or `--server <url>` runs elsewhere;
  on the test machine one TUI was connected to a different port than the service.
  Until it is settled, docket finds such sessions in `opencode session list` by directory
  and shows their activity as unknown.
- **Two turns at once on one opencode session**, from a hosted session and a TUI, is untested.
  docket's one-writer rules prevent it.
- **Which parts are normative** is my proposal in this Draft;
  the review may move requirements in or out.

## Changes

- 2026-12-17: tab completion.
  Typing goal slugs and repository names in full is slow and error-prone.
  `dk shell-init zsh|bash` now also registers completion, and `dk` itself lists the project's goals and repositories
  when the shell asks, so the names are current without regenerating a script.
  Rejected: a static completion script from `clap_complete::generate`, which can complete subcommands but not names;
  a hand-written zsh `_dk` function calling a hidden `dk` listing command, which duplicates the argument structure
  clap already has. clap_complete's dynamic completion is behind its `unstable-dynamic` feature,
  so a clap_complete upgrade may need code changes; the tests catch that.
  Session IDs are not completed yet: they come from `dk serve` and the harnesses, not from the project's folders.

- 2026-12-17: dk cd to the project root.
  From inside a goal's folder there was no short way back to the project root.
  `dk cd` without a goal now goes there, as plain `cd` goes home, `dk cd --root` says so explicitly,
  and `dk path` / `dk path --root` print it.

- 2026-12-17: dk add.
  A goal's scope grows, and an agent working in it finds it needs another repository,
  but only `dk new --repo` made a goal's worktrees, so the only way was making a new goal or a worktree by hand.
  `dk add <slug> <repo>…` gives an active goal a worktree per repository, made exactly as `dk new` makes one,
  and lists it in `goal.toml`.
  It runs in `dk serve`, like `dk new` and `dk done`, so the web UI can offer it later,
  and it holds a lock per goal that `dk done` now holds too.
  It is all or nothing for the repositories it adds, and never touches the goal's other worktrees.
  The repositories are listed before their worktrees are made, so a `dk add` that is killed leaves nothing `dk done` misses.
  Rejected: running it in the CLI process, which cannot take the goal lock in `dk serve`
  and could race `dk done`; keeping the repositories that succeeded when a later one fails,
  which breaks "succeeds fully or leaves nothing" and leaves me to work out what was added.
  A web UI button for it is left for later.

- 2026-12-17: goal IDs.
  Some slugs, ticket keys among them, are awkward to type.
  Each goal now has an ID like a commit or container ID, and its shortest unique prefix, at least 4 characters,
  names the goal wherever a slug does; `dk ls` shows it, and `dk new` prints it.
  The ID is derived from the slug, so existing goals have one, `goal.toml` is unchanged, and nothing can drift.
  An exact slug wins over an ID prefix, and an ambiguous prefix is refused rather than guessed.
  Rejected: a random ID stored in `goal.toml`, which needs a backfill for existing goals
  and adds a missing or edited ID as a way to fail.
  Showing the handle in the web UI and passing the ID to sessions and events are left for later.

- 2026-12-16: bare repositories, overlays, port offsets, and change summaries.
  Worktrees came from checkouts in `repositories/`, which drift and invite working outside a goal,
  and `.worktreeinclude` could only copy ignored files that sat in such a checkout.
  Repositories are now bare clones made by `dk repo add`; checkouts keep working.
  The files a worktree needs and git lacks live in `overlays/<repo>/`, linked or copied into each new worktree
  and excluded from git, and an optional `setup.sh` does the rest,
  so an agent does not have to work out the setup in every goal.
  Each goal gets a port offset, so dev servers of goals side by side do not collide.
  `dk ls` and the web UI show per worktree how much changed since the base.
  Rejected: shipping each goal a chosen subset of the project's MCP servers and skills (left for later);
  a `GOAL.md` template (I keep it freeform);
  a setup failure leaving the goal in place with a warning (it breaks "succeeds fully or leaves nothing");
  overlay files left visible to git (an agent's `git add -A` would commit secrets, and `dk done` would refuse forever).

- 2026-12-16: the whole conversation in the web UI.
  Showing only the last message hid whether an agent was still working:
  a turn could end with "I started the tests in the background" and the result come later.
  For hosted Claude Code sessions it was worse: the turn Claude Code starts when a background task finishes
  arrived with no prompt open, so docket showed no new message and emitted no event,
  and its text was merged into the last turn's progress.
  The web UI now shows the conversation from the harness's store, with notices for finished background tasks,
  and such a turn now updates the last message and the read state.
  The CLI is unchanged.
  Rejected: following background tasks through the Claude Code adapter's JetBrains-only extension and opencode's
  jobs endpoint (dependencies beyond the scope); agents reporting their state with `dk` (awkward in a TUI);
  an ACP client library for the browser (acp-components), which makes the browser the ACP client,
  where `dk serve` must stay the one client, and cannot show sessions docket does not host.

- 2026-12-16: replying to an opencode session docket hosted before `dk serve` restarted.
  After a restart, such a session had no reply box in the web UI.
  opencode's service lists every stored session, so docket saw the session as in the service, not as ended,
  and the page made every session in the service read-only.
  `dk reply` already accepted it, since it refuses a session in the service only while it works or waits,
  and a turn from another client did not fork an opencode session (see direction.md).
  Now `dk serve` reports whether a session takes a reply, by the same rule as `dk reply`, and the page follows it.
  Rejected: reporting such a session as `ended`. After `dk open` it may be open in an opencode TUI,
  and the service cannot tell, so "not running" would be false.

- 2026-12-16: harness commands in the web UI's prompts.
  I want to invoke a skill from a prompt, but nothing showed which skills a project's harness has.
  Both adapters announce their commands, skills included, with ACP's `available_commands_update`
  right after `session/new`, before any prompt.
  So a hosted session keeps that list, and the web UI's start dialog connects before I write the prompt,
  offering the list on `/`.
  Rejected: saving the list per project from earlier sessions, which is stale or missing for the first session,
  and reading each harness's skill folders, which is harness-specific and misses built-in commands.
  The CLI is unchanged: `dk run` still starts and prompts in one step.

- 2026-12-16: one harness per project.
  docket watched and offered every harness in every project,
  and claude-or-opencode branches ran through `dk serve` and the CLI.
  A project now commits to one harness and ignores sessions of others,
  and the code reaches a harness only through one interface (`src/harness/`),
  implemented for Claude Code and opencode, so another harness is one more implementation.
  Rejected after review: watching every installed harness read-only while hosting only the project's one.
  It keeps sessions started by hand in another harness visible and `dk done` safe around them,
  but I want a project to commit to one harness; the cost is that such sessions are invisible to docket.
  Also rejected: renaming the `opencode` place to a generic `service`,
  because places are part of the events contract.

- 2026-12-16: harness commands.
  In an ocenv workspace, sessions live on the workspace's own opencode server and data,
  but discovery ran plain `opencode`, which reads the default ones,
  so `dk host` said there was no such session, and `dk open` would have created an empty one.
  Deriving the read command from the adapter (dropping `acp`) was tried and failed:
  plain `opencode api` on the workspace's data never reaches ocenv's server.
  docket now names the three commands it runs per harness (adapter, api, tui) and their contract,
  and leaves reaching the right server to the command.
  A server URL and password in docket's configuration, and reading ocenv's state file, were rejected:
  both make docket learn what the wrapper already knows.
  A failing or hanging `api` command used to be silent and could stall the poll; it now times out and is shown.
- 2026-12-15: adapter commands per project.
  In a project whose `opencode` is a wrapper with its own server and data
  (ocenv workspaces), `opencode acp` from `PATH` refused to start,
  and `dk run` said only that the adapter exited.
  A global adapter command cannot fix one project without moving every other project's sessions.
  So `docket.toml` can set `[adapters]` too, and a failed start shows what the adapter wrote to stderr.
- 2026-12-15: `dk close`.
  Sessions piled up in a goal until `dk done`,
  and every idle hosted one kept its adapter process running.
  `dk close` hides a session I am finished with and stops its adapter.
  Stopping idle adapters automatically was considered and left out.
- 2026-12-15: web UI.
  Using docket from the CLI showed that the model works
  but reading agents' Markdown in the terminal and typing answers as shell strings do not,
  and that nothing showed what a running turn was doing.
  A web UI served by `dk serve` replaces the planned terminal dashboard;
  progress is shown for hosted sessions first.
  `dk new` and `dk done` move into `dk serve` so the web UI can run them.
