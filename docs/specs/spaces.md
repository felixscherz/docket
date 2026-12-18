# Spaces: workspaces and bots

Status: Draft
Date: 2026-12-18

The first spec of docket as an agentic development environment (ADE), on the `ade` branch.
It covers the model underneath workspaces and bots: what each is on disk, how sessions in them are recorded,
how agents are launched there, and how both are created and deleted.
docket's current spec, [docket.md](docket.md), stays in force on `main` until this branch takes over.

The problem space, the vision and the decisions behind this spec are in the `what-are-ades` repository
(`~/workspaces/personal/what-are-ades`): `docs/vision.md`, `docs/decisions.md`, `docs/bots.md`, `docs/days.md`,
`docs/protocol-brief.md` and `docs/spike-ahp.md`.

## Background

docket today organizes agent work around goals: a goal folder in a project, a worktree per repository,
the sessions working in it, and its PRs. Using Orca changed what I want: I mostly talk to **bots**,
long-lived agents with a role and their own folder, which create workspaces from projects, start agents in them,
and follow the work. I go into a workspace myself only to go deep.

What carries over from docket is creating workspaces from a project:
bare clones, a worktree per repository, `.worktreeinclude`, overlays, `setup.sh`, port offsets, all-or-nothing creation.
What goes: the goal as a concept (`GOAL.md` was a brief for agents, not a record for me),
refusing to delete a workspace with unpushed work, and one harness per project.

Bots and workspaces turned out to have the same shape: a folder with several agent sessions.
A bot's main chat is one of its sessions, marked as the main one; its threads are further sessions.

This spec does not cover the host process and AHP, messaging between agents and bots, triggers, notifications,
or the full configuration layout; those are later specs (see Open questions).

## Reasoning

- **One mechanism under two kinds.** Hosting, counterparts, handover, launching and stopping sessions
  are the same for a bot and a workspace. Writing them once keeps both consistent, and sandboxing is solved once.
- **Mechanisms in docket, behaviour in skills.** docket provides folders, sessions and launchers;
  how a bot writes memory or briefs agents is its role and its skills.
- **Files are the source of truth, and everything is scriptable.** A bot is set up by writing files,
  so bots can create bots. The inventory is a list of paths and globs, so a new folder under a listed glob is a new bot.
- **The harness is a detail.** Agents are hosted over ACP, so the harness is chosen per session,
  and how an agent is started (environment, container) is a launcher command the project or bot owns.
- **Teardown is cheap and expected**, but creation leaves nothing half-made,
  and sessions I asked to archive are never lost silently.

## Alternatives considered

- **Separate models for bots and workspaces.** Simpler to name, but the session code would exist twice
  and sandboxing would have to be designed twice.
- **Bots inside project folders** (`<project>/bots/<name>/`). Puts bots in projects that do not need them
  and leaves no place for bots without a project.
- **All bots in one user folder.** Simple, but less flexible than an inventory of paths,
  which also lets a bot live in its own repository anywhere.
- **The bot's role as a system prompt.** Only the Claude Code adapter supports a system-prompt override (spike),
  and it hides the role from the bot. `AGENTS.md` is read by every harness from the working directory.
- **Guarding memory against concurrent writes**, through a `dk memory` command or a git repository per bot.
  Either constrains bots more than the risk is worth; bots are told that concurrent edits happen.
- **Launcher arguments with placeholders** (`{dir}`). Shorter for one-liners, but a second syntax to define and escape.
  Environment variables are what `setup.sh` already gets, and a launcher script can be run by hand.
- **A built-in container feature.** Pushes docket toward configuring harnesses and environments, a non-goal;
  a launcher can start a container.
- **Keeping one harness per project.** With ACP hosting, nothing in docket depends on it.
- **Continuing the delete when the archive hook fails.** Loses sessions I configured to keep;
  stopping only delays a delete.

## Design

### Terms

- **Space**: a folder where agent sessions run. Every space is a workspace or a bot.
  The word is internal to the design and the code; the CLI says workspace and bot.
- **Workspace**: a space made from a project, `<project>/workspaces/<slug>/`, with a worktree per repository.
- **Bot**: a space with a role, a folder anywhere that has a `bot.toml` and is listed in the inventory.
  It names a project or none.
- **Session**: one ACP session in a space, identified by docket's own session ID.
  It has a harness, a **counterpart**, and, in a bot, may be the bot's **main** session.
- **Counterpart** of a session: who its questions, permission requests and notifications go to,
  `me` or `bot:<name>`.
- **Launcher**: the command that starts an ACP agent for a session in a space.
- **Inventory**: the paths and globs in the user configuration where docket finds bots and projects.

### On disk (NORMATIVE)

```
<project>/
├── docket.toml
├── repositories/                  as in docket.md
├── overlays/<repo>/               as in docket.md
└── workspaces/<slug>/
    ├── .docket/
    │   ├── workspace.toml
    │   ├── lock
    │   └── sessions/
    │       ├── <id>.toml
    │       └── <id>/export.json   written before the workspace is deleted
    └── <repo>/                    worktree of repositories/<repo>, branch <slug>

<bot>/                             anywhere; often its own git repository
├── bot.toml
├── AGENTS.md                      the bot's role
├── CLAUDE.md                      a symlink to AGENTS.md
├── memory/                        the bot's own; docket never reads or writes it
└── .docket/                       ignored by git (docket adds it to .gitignore when it creates the bot)
    ├── main                       the ID of the main session
    ├── lock
    └── sessions/<id>.toml
```

- NORMATIVE. `workspace.toml` holds `slug`, `title`, `created_by` (`me` or `bot:<name>`), `ref` (optional, such as a ticket URL),
  `repos`, `state` (`creating`, `active` or `deleting`), `created` and `port_offset`.
- NORMATIVE. `bot.toml` holds `name`, and optionally `project` (a project path), `harness` and `launcher`.
  Other settings (credentials, triggers, authority) are added by later specs.
- NORMATIVE. A session record holds the harness, the harness's ACP session ID, the counterpart,
  `forked_from` (a session ID, when forked), `created`, `closed` (when closed), and `state`
  (`starting`, `active`, `interrupted`, `error` or `ended`).
- The format of each file is the builder's, as long as it is TOML (or JSON for exports) and documented.
- docket's `goals/` folders and `.goal/` records are not read. There is no migration.

### Inventory (NORMATIVE)

```toml
# ~/.config/docket/config.toml
bots = ["~/bots/*", "~/work/acme-po"]
projects = ["~/workspaces/acme"]
```

- An entry is a path or a glob; `~` expands to the home folder.
  A folder matched by a `bots` entry is a bot when it contains `bot.toml`;
  a folder matched by a `projects` entry is a project when it contains `docket.toml`.
  A glob match without the file is ignored; a plain path without it is reported.
- `dk bot new <path> --name <name>` creates the folder (it must not exist, or must be empty),
  writes `bot.toml`, a starter `AGENTS.md` and the `CLAUDE.md` symlink, adds `.docket/` to `.gitignore`,
  and adds the path to `bots` unless an entry already matches it.
- `dk bot add <path>` adds an existing bot folder to `bots`, after checking its `bot.toml`.
- `dk init` adds the project to `projects` unless an entry already matches it.
- A bot whose path is missing or whose `bot.toml` is invalid is listed as unavailable with the reason,
  and no session starts for it.
- Two bots with the same `name` are both listed as a conflict, naming both paths, and no session starts for either.
- The starter `AGENTS.md` says what the folder is for and that several sessions of the bot may edit
  `memory/` at the same time, so edits should be small and re-read before changing.

### Sessions

- NORMATIVE. A session belongs to the space whose folder is its working directory.
- NORMATIVE. A session's harness is chosen when it starts:
  the one asked for, else the bot's `harness`, else the project's default harness in `docket.toml`.
  Any harness docket knows can be used in any space.
- NORMATIVE. The counterpart is `me` when I start the session, and `bot:<name>` when a bot starts it through `dk`.
  It changes only through an explicit handover command (designed with messaging).
- NORMATIVE. A bot has at most one main session, named in `.docket/main`.
  Starting a bot with no main session, or clearing its main chat, starts a new session, makes it the main one,
  and marks the previous main session `ended`.
- NORMATIVE. A new session in a bot starts empty or as a fork of another session of the same bot
  (ACP `session/fork`), as asked; a fork records `forked_from`.
  A harness that does not advertise `fork` makes a fork request fail with that reason.
- Sessions in a workspace may have different counterparts at the same time; I and a bot can both work there.

### Launchers (NORMATIVE)

- A launcher is a command given as a list of arguments, started without a shell, that speaks ACP over stdio.
- A project sets one per harness in `docket.toml`; a bot sets its own in `bot.toml`.
  Without one, the harness's ACP command is used (as docket's `adapter` command today).
- It runs with the space's folder as its working directory and these variables added to docket's environment:

  | Variable | Value |
  |---|---|
  | `DOCKET_DIR` | the space's folder, absolute |
  | `DOCKET_KIND` | `workspace` or `bot` |
  | `DOCKET_NAME` | the workspace's slug or the bot's name |
  | `DOCKET_PROJECT_DIR` | the project root, absolute; unset for a bot without a project |
  | `DOCKET_HARNESS` | the session's harness |
  | `DOCKET_SESSION` | docket's ID of the session |
  | `DOCKET_PORT_OFFSET` | the workspace's port offset; unset for a bot |

- `setup.sh` gets the same variables, with `DOCKET_REPO` added and `DOCKET_SESSION` and `DOCKET_HARNESS` unset.
- When a launcher exits or fails before its ACP session starts, the session's state becomes `error`,
  and whoever asked for it (me or the bot) gets the error with the last lines of the launcher's stderr.

Guidance: a launcher that needs arguments built from the space, such as a container with the folder mounted,
is a script in the project or the bot that reads these variables, for example
`docker run -i --rm -v "$DOCKET_DIR:$DOCKET_DIR" -w "$DOCKET_DIR" my-image opencode acp`.

### Creating a workspace (NORMATIVE)

`dk ws new <slug> --repo <repo>… [--title <text>] [--ref <url>]` follows docket.md's "Creating a goal"
steps 1 to 7 with these changes:

- The folder is `workspaces/<slug>/` and the record is `.docket/workspace.toml`; no `GOAL.md` is written.
- Step 1 refuses only when `workspaces/<slug>/` exists; there is no archive.
- `created_by` is `bot:<name>` when a bot's session runs the command, else `me`.
- When the last step succeeds, the state becomes `active` and `workspace.created` is emitted.

When a step fails, everything the command made (worktrees, branches, the folder) is removed,
and it exits non-zero with the cause; for a failed `setup.sh`, the cause includes the end of its output.
If removing fails too, every path and branch left behind is printed.
If the command is killed, the state stays `creating`; `dk ws ls` shows it as incomplete and `dk ws rm` removes it.

Adding repositories to a workspace follows docket.md's `dk add`, as `dk ws add`.

### Creating a bot (NORMATIVE)

`dk bot new` writes all its files and the inventory entry, or nothing:
when a step fails, it removes the folder it created (only if it created it) and restores the configuration file,
and exits non-zero with the cause.

### Deleting a workspace (NORMATIVE)

`dk ws rm <slug> [--force]`, with the workspace's lock held:

1. Set the state to `deleting`.
2. Stop every session in the workspace at once. A running turn is lost.
3. Write each session's export to `.docket/sessions/<id>/export.json` (see Session exports).
4. Run the `before_delete` hooks (see Hooks).
5. Send each bot that is the counterpart of one of its sessions a message:
   `workspace <slug> was deleted by <me | bot:name>`.
6. Remove each worktree (even with uncommitted or unpushed work) and delete its local branch.
   Remote branches are not touched.
7. Remove the workspace folder and emit `workspace.deleted`.

- When step 3 or 4 fails, the command stops before step 5, leaves the workspace in state `deleting` with
  its folder and worktrees intact, and exits non-zero naming what failed. `--force` skips the failed export
  or hook and continues.
- When step 6 or 7 fails, the state stays `deleting`, everything left behind is printed,
  and running `dk ws rm` again continues from there.
- A bot may delete any workspace, including one I created.

### Removing a bot (NORMATIVE)

`dk bot rm <name> [--delete] [--force]` stops the bot's sessions at once, exports them and runs the
`before_delete` hooks as for a workspace (stopping on failure unless `--force`), and removes the bot from the inventory.
The folder stays, unless `--delete` is given.
When the bot is matched by a glob rather than its own entry, it cannot be removed from the inventory without
`--delete`, and the command says so.

### Session exports (NORMATIVE)

`dk session export <id> [--out <file>]` writes one JSON document with:
the space's kind, name, path and record (`workspace.toml` or `bot.toml` with its main session);
the session record; the harness and its ACP session ID; the launcher command;
for a workspace, each repository's base and head commit; and the session's conversation as the host recorded it.

The conversation's format is defined with the host (AHP actions, see Open questions).
Until then, an export holds everything else and says that the conversation is not included.

### Hooks (NORMATIVE)

```toml
[[before_delete]]
run = "cp -R \"$DOCKET_DIR/.docket/sessions\" \"$HOME/session-archive/$DOCKET_NAME-$(date +%s)\""
```

- `before_delete` hooks are set in `~/.config/docket/config.toml`, a project's `docket.toml`, and a bot's `bot.toml`;
  all that apply run, in that order.
- Each runs through `sh -c`, in the space's folder, synchronously, with the launcher variables
  (without `DOCKET_SESSION` and `DOCKET_HARNESS`) and the space's record as JSON on stdin.
- A non-zero exit, or running longer than 5 minutes, is a failure (see Deleting a workspace).

These differ from docket's `[[on]]` event handlers, which run asynchronously and never stop anything.

### Events

`workspace.created`, `workspace.deleted`, `bot.added`, `bot.removed` replace `goal.created` and `goal.done`.
Session events stay as in docket.md, with the space in place of the goal.

### How it is verified

Tests run against docket's fake agent and a fake launcher:

- creating a workspace with a failure injected at each step leaves nothing behind; a killed creation leaves
  `creating`, which `dk ws rm` removes
- creating a bot that fails leaves no folder it made and an unchanged configuration
- deleting a workspace with a running session stops it, exports it, and messages its counterpart bot
- a failing export or `before_delete` hook leaves the workspace intact in `deleting`; `--force` continues;
  a failing removal leaves `deleting`, and a rerun finishes
- the inventory with a missing path, an invalid `bot.toml`, a glob match without `bot.toml`, and two bots with one name
- a launcher gets exactly the variables in the table, in the space's folder; a launcher that exits non-zero
  marks the session `error` with its stderr
- the main session pointer: first start, clearing, a main session that cannot be resumed
- forking a bot session, and a fork request to a harness without `fork`

### Not in this spec

- The host process and AHP: hosting sessions, queueing prompts, releasing a session for a handover, the action log.
- Messaging between agents and bots, discovery, and the agent-facing CLI; the handover command.
- Triggers, notifications, and how a bot is woken.
- Credentials, authority, and the rest of the configuration layout.
- A sandbox that outlives single sessions (a container per workspace), so that terminals and discovery adapters work inside it.
- Discovery of sessions I start by hand in a space's terminal.
- The web UI and the overview of projects and their workspaces.

## Open questions

- **The conversation in an export**: AHP actions from the host are the harness-neutral record. Until the host spec
  defines how long they are kept and in which format, exports leave the conversation out.
- **A bot whose main session cannot be resumed** (the harness lost it): this spec starts a new main session;
  how I am told belongs to the notifications spec. Until then, docket logs it and emits `session.error` for the old one.
- **Command names**: `dk ws` and `dk bot` are working names; the CLI is designed with messaging.
- **Sandboxes and terminals**: with a container launcher, a terminal opened in the workspace runs on the host, not in
  the container. Until a sandbox spec exists, that is how it works.
