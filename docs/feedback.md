# Test-drive feedback

## 2026-12-19: Harness and model visibility

When setting up an ACME project, it was difficult to tell which OpenCode profile and model a session was using.
The harness field in the GUI is free text, so it is not clear which harnesses are available or what launcher a
choice will use. The project initially launched OpenCode with the wrong profile; the chat then used DeepSeek.
Configuring the launcher to select the ACME profile worked.

The chat does not show the selected model. The OpenCode ACP session reported its current model in a
`session/update` config option, but the GUI did not show it. Make the active harness and model easier to see,
and make available harness choices discoverable. Investigate using ACP's reported model where the agent provides it;
this feedback does not settle whether or how the GUI should let me change it.

## 2026-12-19: Project details

Clicking a project in the web UI should show its details, including its path, where it is configured, and the
launcher it uses. This would make it easier to understand a project and check its setup without leaving the UI.

## 2026-12-19: Separate bot sessions

The web UI only opens the bot's main chat. There is no way to start a separate session with the same bot from
the UI, even though a bot can have several sessions. It would be useful to start and switch between them.

## 2026-12-19: Create workspaces in the web UI

The web UI can start sessions in an existing workspace, but cannot create a workspace. It would be useful to create
one from the project in the UI instead of switching to the CLI.

## 2026-12-24: Working on docket through docket

From a day of directing agents that work on docket from inside docket: the tech lead bot starting sessions in
workspaces, and the agent of the app-phase-1 workspace reporting back. Items that agent reported are marked as such.

### Messages

`dk send` prints only the session id of the recipient. The app-phase-1 agent expected something like
"sent to bot:docket-tech-lead (session …)", and had to guess that a bare id meant the message had gone through.
Fixed in #27: it also says where the message went, on stderr.

Messages cross. The agent's "still waiting for your answer" arrived after the tech lead bot's answer
had already reached it, when it was already building. Nothing in a message says what its sender had seen when it
wrote it, so the tech lead bot checked with `dk session read` to tell whether the agent was really still waiting.

### Sessions a bot starts

A bot is not told when a session it started ends its turn. The app-phase-1 agent's closing summary went into its
own chat and not to the bot that started it, and that summary held the one thing the agent had not reported: it had
taken a screenshot of my whole screen. The tech lead bot saw it only by reading the session with `dk session read`.
A direction worth looking at, not decided: a general way for a bot to opt in to a callback when another session ends
a turn, rather than docket wiring in a message to the bot that started it. Fixed in #28 by `--follow`, with which
the sender opts in to a notice when the turn ends.

Nothing wakes a bot when CI finishes. The macOS run on app-phase-1 passed after the agent had gone idle, and nobody
was told. `dk wake --after` lets an agent ask to be woken then; waking a bot nobody told to wait needs triggers.

An agent in a workspace can take a screenshot of the whole screen (`screencapture`). That is a permission of the
harness, not of docket, but it bears on sandboxing through the workspace.

### CLI

`dk ws show <slug>` run outside a project folder fails with "no project", even when the slug is unique across all
projects. The tech lead bot expected it to find the workspace. Fixed in #27 for `dk ws show`; the other `dk ws`
commands, such as `dk ws rm`, still need a project.

`dk session new --prompt -` sends a literal "-" as the prompt, while `dk send ... -` reads the text from stdin. The
help for `--prompt` says it works "as dk send does", so the tech lead bot expected it to read
stdin too. Fixed in #27, for `dk bot start` too.

### The app

Reported by the app-phase-1 agent. `open` hands the caller's environment to the app, `DOCKET_SESSION` and
`DOCKET_SOCKET` included. So the installed app, opened from a terminal in docket, follows `DOCKET_SOCKET` and then
refuses. That is correct, but surprising.

Reported by the app-phase-1 agent. If `XDG_STATE_HOME` is set only in a shell's rc file, the app opened from Finder
and `dk` in a terminal use different state folders, and so different dockets. It is not the case on this Mac.

### Tests

Reported by the app-phase-1 agent. A full `cargo test --workspace`, run while another build ran in parallel, gave 11
failures of "launcher did not create a session within 120 seconds", in the `project_sessions` and `setup` tests.
Run again alone, they passed. The timeouts are too tight for a machine under load. Partly fixed in #27: a session
has 60 seconds instead of 6 to start in the tests, but the 120-second failures, which come from docket's own
limit, were not reproduced.
