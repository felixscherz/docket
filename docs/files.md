# Files docket writes

[The spaces spec](specs/spaces.md) names the files and their fields; this page documents the layout it leaves
to the build.

## Session record: `.docket/sessions/<id>.toml`

```toml
id = "0135967329f9"
harness = "claude"
acp_session_id = "bb4253f6-…"      # the agent's ID; empty until session/new answers
started_by = "me"                  # or "bot:<name>"
forked_from = "…"                  # only for a fork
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
`repos`. The same `space` object is what `before_delete` hooks get on stdin.

## Other files

- `<bot>/.docket/main`: the main session's ID.
- `<space>/.docket/lock`, `<project>/.docket/lock`: lock files for `flock`; their content is empty.
- `<workspace>/.docket/removing`: written by `dk ws rm` before it removes worktrees, so a rerun after a failed
  removal goes on from there instead of stopping sessions, exporting and running hooks again.
- `$DOCKET_STATE_DIR/dk.sock` and `serve.log`: the socket of `dk serve` and its log.
- `<workspace>/.docket/prs.json`: the last poll of the workspace's PRs (a spike, see [spikes/prs.md](spikes/prs.md)).
