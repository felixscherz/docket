# Project sessions: chatting with an agent in a project

Status: Implemented (revision 3)
Date: 2026-12-21

A project becomes a third kind of space, beside workspaces and bots, so a session can run in the project folder.
It builds on [spaces.md](spaces.md) and [projects.md](projects.md), and is built after projects.md.

## Background

Sessions run only in spaces, and a space is a workspace or a bot ([spaces.md](spaces.md), "Terms"). To ask an agent
about a project, change its `docket.toml` or setup script, or have it create workspaces, I need a workspace made for
no piece of work, or a bot with `project = …`, which brings a role and memory I do not want for a quick question.

The project folder is where that work belongs. For a project with one repository it is the repository's clone
([projects.md](projects.md), `dk init`); for one with several, it is the folder with `docket.toml`, the setup
script and `repositories/`.

## Reasoning

- **A project folder is a folder sessions can run in**, like any space: docket starts the launcher there, records
  the sessions in its `.docket/`, and leaves the rest to the agent and the harness.
- **The project is the context.** An agent there that runs `dk` acts on that project, since projects.md finds the
  project from the current directory; it can create workspaces, add repositories and read the project's state.
- **Nothing new to configure.** Launchers, harness and handlers come from the project's `docket.toml` and the user
  configuration, as for its workspaces.
- **The working tree is shared.** In a single-repository project the session works in my main clone, on whatever
  branch it has checked out, beside my own edits. That is what asking for the project folder means; isolation is
  what workspaces are for.

## Alternatives considered

- **A main session per project, as a bot has.** A project has no role and no memory; a bot with `project = …` is
  already a long-lived agent tied to a project. Project sessions are plain sessions, as many as I start.
- **A scratch workspace for project chats.** Gives isolation, but not the project folder, and a workspace to delete.
- **Refusing project sessions in a single-repository project**, or warning about the shared clone. The clone is the
  project folder there, and that is the folder I asked for.
- **Requiring a readable `docket.toml`.** A project being converted to projects.md's `[repos]` is unreadable, and an
  agent there is a good way to fix it.

## Design

### Terms (NORMATIVE)

- **Space**: a folder in which sessions run: a workspace, a bot or a project.
- **Project session**: a session whose space is a project; it runs in the project folder.

### Naming a project space (NORMATIVE)

- Wherever a command or request takes a space (`<space>` in `dk session new` and `dk session ls`, `<target>` in
  `dk acp`, the `space` of a request), `project:<name|path>` names a project: its name or its path, resolved as in
  spaces.md's "Names and IDs" (an ambiguous name fails listing both paths). Its label, in `dk session ls` and
  wherever docket names a space, is `project:<name>`. With `project:<…>`, `--project` is ignored, as with `bot:`.
- A name that matches no project in the inventory fails as for workspace commands: `no project named <name> in the
  inventory`. A path, or a name that matches only unavailable projects, names a project that may be unavailable
  (see Starting and running).
- `dk acp` without a target, and every other command that finds its space from the current directory, look upward:
  a folder with `.docket/workspace.toml` on the way gives that workspace, wherever it is; otherwise the nearest
  folder with `bot.toml` or `docket.toml` gives that bot or project. A `docket.toml` folder that the inventory does
  not match is no space: the command fails with `<path> is not in the inventory; run dk init there`.
  A folder with both `bot.toml` and `docket.toml` gives the bot. A `bot.toml` folder is a space as before, whether
  or not the inventory matches it.
- A folder on the way with `.docket/` but no `workspace.toml`, `bot.toml` or `docket.toml`, directly inside one of a
  project's workspace folders, is no space: the command fails with `<path> is not a workspace`, starts nothing, and never goes on to the project
  or a bot above it. (A `workspace.toml` that cannot be read fails the command, naming the file, as in projects.md.)

### Starting and running (NORMATIVE)

- A project session starts only when the project is available: matched by the inventory, its folder present, with
  `docket.toml`. Otherwise it fails: `project <name> is unavailable: <reason>`, where the reason is
  `not in the inventory`, `<path> does not exist` or `no docket.toml`. Resuming an `interrupted` session and forking
  one count as starting a session, as in projects.md's "States".
- It needs no readable `docket.toml`, except for its launcher: when `docket.toml` cannot be read and the harness's
  launcher does not come from the user configuration or the built-in ones, it fails naming the setting, as in
  projects.md's "When the project is unreadable". Its harness is `--harness`, else the project's `harness` when
  `docket.toml` can be read, else the user configuration's, else `claude`.
- Launchers resolve as for a workspace: the project's `docket.toml`, the user configuration, the built-in ones.
- Starting it checks that the project is available, then takes the project's `.docket/lock` as spaces.md's "Locks"
  says for any space, creating `.docket/` when it is missing but never the project folder, and checks again holding
  the lock. Its records and logs are in `<project>/.docket/sessions/`, as in any space.
- When the project folder is the root of a git working tree, starting a session adds `/.docket/` to its
  `info/exclude` unless it is there, so the session's files stay out of `git status`.
- The launcher runs in the project folder with spaces.md's variables set as follows:

  | Variable | Value |
  |---|---|
  | `DOCKET_DIR` | the project folder, absolute |
  | `DOCKET_KIND` | `project` |
  | `DOCKET_NAME` | the project's name |
  | `DOCKET_PROJECT_DIR` | the project folder, absolute |
  | `DOCKET_BOT_ID`, `DOCKET_PORT_OFFSET` | unset |

  The others (`DOCKET_HARNESS`, `DOCKET_SESSION`, `DOCKET_STARTED_BY`) are as for any session.
- Everything spaces.md says of sessions holds for project sessions: several at once, forks, `dk session open`, `dk
  acp` attaching, exports, logs. A project has no main session. `dk session open` hands over a project session
  while its folder exists.
- `harness_ls` for a project space lists the user's and the built-in harnesses when `docket.toml` cannot be read,
  and its default is the harness a new session would get. So do `dk harness ls` without a space in a project and
  `project_show`'s harness list, which use the project space.
- `dk project ls` counts a project's own sessions that are not `ended` in its `sessions`, with its workspaces'.
- `dk serve` finds project sessions through the inventory, as it finds bots' sessions. Session IDs and handles are
  looked up across them too.

### When the project becomes unavailable (NORMATIVE)

- A project session that is running when its project becomes unavailable (its folder is removed, its `docket.toml`
  is removed, or the inventory no longer matches it) keeps running. `dk session ls` lists it, and `dk send` and
  `dk session read`, `wait`, `answer` and `stop` work on it; a new session there fails as above, and so does resuming or forking
  one.
- `dk serve` finds a session it already holds by its ID or handle, whatever its state, until it restarts, even when
  its project is unavailable. `dk session ls` without a space lists such sessions under their project's label;
  `dk session ls project:<…>` naming an unavailable project fails as a new session there would. This holds when the
  project's folder is made again too: a session `dk serve` holds is found whether or not the disk shows it.
- When a space's folder no longer exists, for every kind of space, docket writes no session record or log into it,
  so it never makes the folder again; the session's state is kept in `dk serve`, and the first skipped write for
  that folder is noted in `serve.log`. So while a project's folder is gone, `dk session read` shows nothing new for
  its sessions.
- After `dk serve` restarts, sessions of a project the inventory does not match are not found, as for a bot, though
  their records stay on disk.
- Nothing docket does deletes a project or its sessions; deleting a workspace does not touch them.

### Events, handlers and exports (NORMATIVE)

- An event of a project session has `space` `{"kind": "project", "name": <name>, "dir": <folder>, "project":
  <folder>, "created_by": null}`.
- `[[on]]` handlers in the project's `docket.toml` run for events of its project sessions, as for its workspaces'.
  When `docket.toml` exists but cannot be read, its handlers are skipped and that is written to `serve.log`, one
  line per event; when it is missing, they are skipped without a note. The user configuration's still run.
- An export of a project session has `space.kind` `project` and `space.record` `docket.toml` as JSON (the file's
  own tables and values), or `null` when it is missing or the project is unreadable as projects.md defines it, and
  no `repos`.

### The GUI (NORMATIVE)

These change [gui.md](gui.md):

- The `watch` snapshot gives each available project `sessions`, a list of `SESSION`; an unavailable project has
  `sessions: []`, as it has no workspaces, so its sessions are shown neither in the sidebar nor in "Needs you".
- The sidebar lists a project's sessions under it, above its workspaces. The project's row shows the busiest of its
  own sessions (waiting over working over idle), as a bot's does.
- The project tab has "New session": a prompt and a harness from `harness_ls` for the project space, as for a
  workspace, which sends `session_new` with the space `project:<path>`.
- "Needs you" lists project sessions started by me like any other.
- The Operations table's `session_new` row adds the project tab.

### How it is verified

Every NORMATIVE requirement gets a test, with the real `dk` and the fake agent as in spaces.md. The minimum:

- `dk session new project:<name>` and `project:<path>` in a multi-repository project and in a single-repository
  project (the clone), with the launcher's working directory and variables; an ambiguous name; a session in an
  unavailable project (not in the inventory, folder gone, no `docket.toml`) failing with its reason
- an unreadable `docket.toml`: a built-in or user launcher starts, a project launcher fails naming the setting, the
  harness falls back to the user configuration's
- finding the space from the current directory: in a project folder, in a workspace beside a single-repository
  project's clone, in a checkout with a committed `docket.toml` inside a multi-repository workspace, and in a
  `docket.toml` folder outside the inventory
- `dk acp` without a target in a project folder; a fork and `dk session open` in a project
- an agent in a project session running `dk ws new`, creating a workspace in that project with `created_by` `me`
- a running project session after its folder's `docket.toml` is removed: listed, sent to, stopped; a new one,
  a resume and a fork refused; after its folder is removed: still stopped, and the folder not made again; after
  `dk serve` restarts, not found
- a folder with `.docket/` and no `workspace.toml` in a workspace folder: `dk acp` without a target and
  `dk session new` from it refuse and start nothing; a bot folder and a project folder there are that bot and
  that project
- `/.docket/` added to `info/exclude` in a single-repository project; `harness_ls` in an unreadable project;
  `dk project ls` counting project sessions
- the test of an agent running `dk ws new` uses a fake agent prompt, `sh <command>`, that runs the command in the
  session's folder with its environment
- events with the project `space`; a handler in `docket.toml` run, skipped when the file is unreadable; an export
- the snapshot's project `sessions`; Playwright: the sidebar row with its activity, "New session" from the project
  tab, a project session in "Needs you"

### Not in this spec

- A main session per project.
- Isolating a project session from the main clone.
- Finding project sessions after their project leaves the inventory and `dk serve` restarts; their records stay on
  disk.
- Showing what a session says while its space's folder is gone: no log is written, so `dk session read` shows
  nothing new.

## Open questions

None.

## Changes

- 2026-12-23, with [messages.md](messages.md): `dk send` replaces `dk session send`. Messages to a session whose
  folder is gone wait in memory.
- 2026-12-22, revision 3, approved by the user on 2026-12-22, implemented: the fail-closed rule covers only a
  folder with neither `bot.toml` nor `docket.toml`. A bot or project folder directly inside a workspace folder (for
  example with `workspaces = ".."`) was refused as a workspace without its record, though its own file says what
  it is.
- 2026-12-21: revision 2 implemented. `dk session new` from a workspace folder without its record names a space
  explicitly, so the test refuses its own slug there (the project is found as projects.md says, and has no such
  workspace); `dk acp` without a target is the command that finds its space from that folder.
- 2026-12-21, revision 2, approved by the user on 2026-12-21, after an independent review: a folder with `.docket/`
  but no `workspace.toml` in a project's workspace folders fails closed when the space is found from the current
  directory; the two adaptations below become normative (no session record or log written into any space folder
  that is gone, and harness lists that work in an unreadable project); held sessions are found when a project
  folder is made again; the two accepted limitations go under "Not in this spec". spaces.md points here for the
  first of them.
- 2026-12-21, adaptations after an independent review, awaiting the user's approval: the rule that docket writes
  no session record or log into a folder that no longer exists, so it never makes it again, applies to every kind
  of space, not only projects; and `dk harness ls` without a space and `project_show`'s harness list now succeed in
  an unreadable project, listing the user's and the built-in harnesses, since both use the project space's
  `harness_ls`. `dk serve` also finds a session it holds when its project folder is made again, as the rule
  "until it restarts" says.
- 2026-12-21: implemented. Adaptations of the guidance: the test of an agent running `dk ws new` calls the `dk`
  under test by its path, since a `dk` on the agent's `PATH` may be another build; in a folder that no longer
  exists, `dk session read` has no text to show, since no log is written there.
- 2026-12-21, revision 1, approved by the user on 2026-12-21, from the builder's review: unavailable projects are
  reported with their reason, and a resume or fork counts as a start; the lock never makes the project folder again;
  sessions an unavailable project leaves running are found until `dk serve` restarts, and no file is written into a
  removed folder; a folder with `bot.toml` and `docket.toml` gives the bot, and bots outside the inventory stay
  spaces; `/.docket/` goes into `info/exclude`; the label `project:<name>`; exports, handler notes, `harness_ls` and
  `dk project ls` made precise; the snapshot keeps `sessions: []` for an unavailable project; the fake agent's
  `sh` prompt for the test. spaces.md and gui.md point here.
- 2026-12-21: first draft; accepted the same day.
