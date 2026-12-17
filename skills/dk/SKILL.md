---
name: dk
description: Use when working with docket's `dk` CLI or inside a docket project - the user asks to create a goal, start or answer a session, or add a repository to a goal; the working directory is a goal folder (`goals/<slug>/` with `GOAL.md` and `.goal/`) or a project with `docket.toml`; or the work in a goal turns out to need another repository. Not for changing docket's own code (follow that repository's AGENTS.md).
---

# dk

docket organizes agent work around goals.

- **Project**: a folder with `docket.toml` at its root. Its repositories are in `repositories/`
  (`<repo>.git` bare, or `<repo>/` a checkout).
- **Goal**: something the user declares, usually from a ticket, done when its PR merges.
  It is the folder `goals/<slug>/`: `GOAL.md` (what should be achieved), `.goal/` (docket's records),
  and one git worktree per repository at `goals/<slug>/<repo>/`, on branch `<slug>`.
- **Session**: one agent session whose working directory is inside a goal folder, however it was started.
  You are probably one.

Every command that takes a goal takes its slug or a prefix (4+ characters) of the ID in the first column of `dk ls`.
`dk` finds the project from the current folder or any folder above it, so run it from anywhere inside the project.

## Working in a goal

You are in a goal when a folder above you holds `GOAL.md` and `.goal/goal.toml`;
the goal folder is `goals/<slug>/` under the project root.

- Read `GOAL.md` first. It is the goal's brief, shared with the user and other sessions.
  Keep it current: when the user changes or extends what the goal should achieve, or decides something about it,
  write that into `GOAL.md`.
- Make code changes in the worktree of the repository they belong to, on the branch `<slug>` it already has.
  Do not switch branches or make worktrees by hand: docket tracks the goal's PRs by that branch,
  and `dk add` makes new worktrees.
- Do not edit `.goal/`; docket owns it.
- Files placed by the project's overlay are excluded from git in the worktree (`info/exclude`), so they never
  show in `git status`. Some are symlinks shared by every goal: editing one changes it for all of them.
  Changes to copied overlay files are lost when the goal closes.
- Dev servers: add `DOCKET_PORT_OFFSET` to their ports so goals running side by side do not collide.
  Sessions docket starts have it in their environment; otherwise it is `port_offset` in `.goal/goal.toml`,
  and `dk show <goal>` prints it.
- The goal is done when its PR merges and the user runs `dk done <goal>`. Do not run `dk done` yourself
  unless the user asks, and never `dk done --force`: it discards uncommitted and unpushed work and stops
  running sessions.

## When the goal needs another repository

```sh
dk repo add <url> [<name>]      # only if the project lacks it (not in repositories/)
dk add <goal> <repo>…           # worktree goals/<slug>/<repo> on branch <slug>, overlay, setup.sh
```

`dk add` refuses when the goal is not active, the repository is already in the goal, or `<slug>` already exists
as a branch in that repository (locally or on origin). On failure it changes nothing in the goal's other worktrees.
Then update `GOAL.md` with what the new repository is for, and tell the user you added it.

## Creating a goal

Create a goal only when the user asks for one.

```sh
dk repo add <url> [<name>]                                  # each repository the project lacks
dk new <slug> "<text>" --repo <repo>… [--source <ticket-url>]
```

- `<slug>` names the folder and the branch in every repository: short, lowercase, hyphenated,
  such as `fix-login-timeout`. Letters, digits, `-`, `_`, `.`; not starting with `.` or `-`.
  It must not be used by an open or closed goal, nor exist as a branch.
- `<text>` becomes `GOAL.md`; its first line is the goal's title. Write what should be achieved and how to tell
  it is done, not the steps.
- `--source` records where the goal comes from, such as the ticket link.
- `dk new` is all or nothing: on failure it removes what it made.

## Navigating

`dk cd` needs the shell function from `dk shell-init`, which an agent's shell usually lacks;
use `dk path` and `cd "$(dk path …)"` instead.

- `dk path <goal>` / `dk cd <goal>`: the goal folder.
- `dk path` / `dk cd` (or `--root`): the project root.

## Sessions

- `dk ls`: the project's goals, those needing the user first, with sessions, PRs, CI, and change summaries.
- `dk show <goal>`: its sessions, last messages, open requests, queued replies, PRs and CI, port offset.
  `dk show <session>`: one session.
- `dk run <goal> ["<prompt>"]`: start a session hosted by docket in the project's harness; it prints the
  session's handle. Without a prompt the agent is told to read `GOAL.md` and work toward it.
  Start sessions only when the user asks; `--tui` takes over the terminal, so do not use it.
- `dk reply <session> <text|option>`: prompt a hosted session, or answer its permission request or question
  (an option's number as `dk show` lists it). It reaches only sessions docket hosts.
  Answer another session's permission request or question only when the user tells you the answer.
- Leave other sessions alone unless the user asks: no `dk close`, `dk cancel`, `dk open`, or `dk host` on them.
