# Files docket writes

[The spaces spec](specs/spaces.md) names the files and their fields; this page documents the layout it leaves
to the build.

## Session record: `.docket/sessions/<id>.toml`

```toml
id = "0135967329f9"
harness = "claude"
acp_session_id = "bb4253f6-…"      # the agent's ID; empty until session/new answers
started_by = "user:felix"          # or "bot:<name>", with "@<machine>" when it is on another one
for = "felix"                      # the person it was started for; absent when it is for everyone
forked_from = "…"                  # only for a fork
group = "new-api"                  # only for a bot's session for a group chat
created = "2026-12-18T22:14:31Z"
ended = "…"                        # set when state becomes ended or error
state = "active"                   # starting, active, interrupted, handed_over, error, ended

[launcher]                         # the launcher the session was started with
acp = ["npx", "--yes", "@agentclientprotocol/claude-agent-acp@0.117.1"]
tui = ["sh", "-c", 'exec claude --resume "$DOCKET_ACP_SESSION_ID"']   # absent without a tui command
```

## Session log: `.docket/sessions/<id>.jsonl`

One JSON object per line: `{"time", "dir", "message"}`, where `dir` is `out` (docket to the agent) or `in`
(the agent to docket) and `message` the JSON-RPC message. Logged: `session/prompt` requests and their responses
(the end of each turn), `session/update` notifications, `session/request_permission` and `elicitation/create`
requests and docket's answers. A handover adds `{"time", "dir": "out", "note": "handed to its TUI"}`.

The prompt of a message ([specs/messages.md](specs/messages.md)) also has, beside `message`: `message_id`; `from`
(`user:<name>`, `docket`, `bot:<name>` or a session ID); `reply_to`, when there is one; and `follow`, the address that follows it
([specs/follow.md](specs/follow.md)), when one does. A prompt typed in an attached client
has `from` too, and both have `for`, the person it is for, and `header`, whether the first line of the text is one that docket put
there. The answer to a request has `by`, who gave it. Two more notes:

- `{"time", "dir": "out", "note": "turn lost"}`: the agent or `dk serve` ended during a turn.
- `{"time", "dir": "out", "note": "undelivered", "text", "message_id"}`: a message that waited when the session ended.

## Queues: `.docket/sessions/<id>.queue.jsonl` and `<bot>/.docket/queue.jsonl`

The messages waiting for a session, and for a bot whichever main session it has. One JSON object per line:
`{"id", "seq", "to", "from", "for", "reply_to", "header", "text"}`, where `seq` is the message's place in the order of arrival and `text`
what the agent will get, header included. `follow` is there when someone follows it. A message leaves the file once its prompt is in the session's log.

A group's wake ([specs/groups.md](specs/groups.md)) waits there with `group` and an empty `text`. Its log entry has `group_seen`, the
last entry the prompt showed.

## Group: `<groups_dir>/<name>/`

`groups_dir` is in the user configuration, by default `~/.docket/groups`. `group.toml` has `members`, names of bots, and `closed`.

- `.docket/chat.jsonl`: what was said, one JSON object per line: `{"n", "time", "from", "for", "session", "wakes", "text"}`, where
  `n` counts up from 1, `session` is the bot's session that wrote it, and `wakes` are the members it wakes.
- `.docket/state.json`: `created`, `created_by` and `for`, and for each member that was woken its `session`, the last entry that
  session has `seen`, and the last one that is `handled`, after which a mention wakes it.

## Export: `.docket/sessions/<id>/export.json`

```json
{
  "space": { "kind": "workspace", "name": "w", "dir": "…", "record": { "…": "workspace.toml as JSON" } },
  "session": { "…": "the record" },
  "launcher": { "acp": ["…"], "tui": ["…"] },
  "repos": { "api": { "base": "main", "base_commit": "…", "head": "…" } },
  "conversation": [ "…the log entries, in order…" ]
}
```

For a bot, `space.record` is `bot.toml` as JSON, `space.main_session` the main session's ID, and there is no
`repos`. For a project session, `space.kind` is `project`, `space.record` is `docket.toml` as JSON (`null` when it
is missing or the project is unreadable), and there is no `repos`
([specs/project-sessions.md](specs/project-sessions.md)). The same `space` object is what `before_delete` hooks get
on stdin.

## Project: `<project>/docket.toml` and `<project>/.docket/`

`docket.toml`'s settings are in [specs/projects.md](specs/projects.md), "`docket.toml`": the top-level `harness`,
`workspaces`, `setup`, `forge`, `[launchers]`, `[[on]]`, `[[before_delete]]` and `[icon]` ([specs/icons.md](specs/icons.md)), and a `[repos.<name>]` table per
repository with `path`, `url`, `base`, `checkout`, `include` and `forge`. Any other setting makes the project
unreadable.

- `<project>/.docket/workspace-folders`: every folder the project's workspaces have been made in, one absolute,
  canonical path per line; the project's workspaces are the folders in them whose `workspace.toml` names it.
- `<project>/.docket/sessions/`: the project's own sessions, laid out as in any space: `<id>.toml`, `<id>.jsonl`
  and `<id>/export.json` ([specs/project-sessions.md](specs/project-sessions.md)). When the project folder is the
  root of a git working tree, starting a session adds `/.docket/` to its `info/exclude`.

## Workspace: `<workspace>/.docket/`

`workspace.toml`:

```toml
slug = "fix-login"
title = "fix-login"
created_by = "user:felix"
for = "felix"
created = "2026-12-21T10:00:00Z"
state = "active"            # creating, setting_up, active, setup_failed or deleting
port_offset = 100
id = "3f9c1a7b2e04"         # chosen at creation; a different id after a lock means another workspace
ready = true                # true once it has been active
project = "/home/me/workspaces/acme"

[repos.api]
clone = "/home/me/workspaces/acme/repositories/api"
checkout = "api"            # "." when the workspace folder is the worktree
branch = "fix-login"
branch_created = true       # docket made the local branch, so dk ws rm deletes it
base = "main"
base_commit = "…"
```

- `setup.log`: the last setup's stdout and stderr; `setup.log.1` the one before.
- `setup.pid`: while setup runs, its process group ID and start time (`<pgid> <start>`), so a later `dk serve` ends
  a setup an earlier one left.
- `include-<repo>`: the patterns of included files, only while step 5 lists them.

## Other files

- `<bot>/.docket/main`: the main session's ID.
- `<bot>/icon.<ext>`, `<project>/icon.<ext>`: an icon image copied in by `dk bot icon --image`, `dk project icon --image`
  or `dk bot new --image`; `<ext>` is `png`, `jpg`, `gif`, `webp` or `svg`. While it is written, `.docket/icon.new`
  and `.docket/icon.old` hold the new image and the one it replaces.
- `<space>/.docket/lock`, `<project>/.docket/lock`: lock files for `flock`; their content is empty.
- `<space>/.docket/wakes.json`: the space's wake-ups ([specs/triggers.md](specs/triggers.md)) until their messages are
  accepted, a list of `{"id", "to", "asked", "for", "text"}` with `at` (a time) or `after` (a command); for a command also
  `process`, its process group and start time, while it runs, and `ended`, what became of it. Gone when there are none.
- `<workspace>/.docket/removing`: written by `dk ws rm` before it removes worktrees, so a rerun after a failed
  removal goes on from there instead of stopping sessions, exporting and running hooks again.
- `$DOCKET_STATE_DIR/bin/dk`: a symlink to the binary `dk serve` runs from, first on the `PATH` of launchers and TUIs.
- `$DOCKET_STATE_DIR/dk.sock` and `serve.log`: the socket of `dk serve` and its log.
- `$DOCKET_STATE_DIR/machine-id`: this instance's ID for other machines ([specs/machines.md](specs/machines.md)).
- `$DOCKET_STATE_DIR/machine-names.json`: the names of machines that linked to this one, each with that machine's ID
  ([specs/identities.md](specs/identities.md)). `dk machine rm` frees one.
- `$DOCKET_STATE_DIR/machines/<name>.json`: the last snapshot of a linked machine, `{"as_of", "snapshot"}`, shown while it is
  away. Deleted by `dk machine rm`.
- `$DOCKET_STATE_DIR/app.sock` (mode 0600): where the Mac app takes events from `dk __notify`, one JSON line with the
  event, answered by `{"answer": "handled"}` when `osascript` is not to show it ([specs/app.md](specs/app.md)). It is
  left behind when the app quits; nothing answers on it then.
- `$DOCKET_STATE_DIR/app-login-off`: empty; there while "Open at Login" is turned off in the app's menu.
- `$DOCKET_STATE_DIR/note.md`: the note that tells a bot it runs in docket ([specs/awareness.md](specs/awareness.md)),
  written when `dk serve` starts. Launchers of bots find it through `DOCKET_NOTE`.
- `$DOCKET_STATE_DIR/instance.toml`: the `binary` of the `dk serve` that last ran there, its `config` folder,
  and the `target` folder of a development build.
- `~/.docket/dev/<name>-<hash>/`: the instance of a development build ([instances.md](specs/instances.md)), with `state/`,
  `config/`, `bots/`, `projects/`, and `source`, the path of the worktree it belongs to. Deleted after the worktree.
- `<workspace>/.docket/prs.json`: the workspace's PRs and what was last known of each ([specs/prs.md](specs/prs.md), "The
  record").
