# Spike: handing a hosted session to the harness's own TUI

Date: 2026-12-18. Question: can docket hand a session it hosts over ACP to the harness's TUI (an Orca-like escape
hatch) and take it back, and can it still learn what happens in the session while the TUI has it?

## Setup

- Claude Code 2.1.352 (TUI `claude`), ACP through `npx --yes @agentclientprotocol/claude-agent-acp`.
- opencode v2.6.1 (TUI `opencode`, ACP `opencode acp`). opencode 2 runs a shared background service by default;
  `--standalone` gives the TUI a private server.
- A raw ACP client ([`spikes/tui/acp.mjs`](../../spikes/tui/acp.mjs)) creates, loads and holds sessions. tmux drives
  the TUIs headlessly. Throwaway git folders; the user's global config was not changed.
- Codeword test: PELICAN over ACP, ZEBRA in the TUI (with a file write that needs permission), OTTER in the TUI
  while ACP still holds the session.
- Per-run notification wiring ([`spikes/tui/workspace-files/`](../../spikes/tui/workspace-files/)):
  - Claude: `claude --settings <file>` with hooks (SessionStart, UserPromptSubmit, Notification, PermissionRequest,
    Stop, SessionEnd) appending their JSON to a file. `--permission-mode default` forces permission prompts,
    since the user's own settings use `bypassPermissions`.
  - opencode: a workspace plugin `.opencode/plugins/docket-events.js` in the opencode 2 shape
    (`export default { id, setup(ctx) }`, events from `ctx.event.subscribe`), plus `opencode.json` setting
    `edit` and `bash` to `ask`.

Logs: [`spikes/tui/logs/`](../../spikes/tui/logs/).

## Results

| Question | Claude Code | opencode |
| --- | --- | --- |
| 1. Release over ACP, open the TUI on the ACP session ID; it shows the conversation and knows PELICAN | pass: `claude --resume <id>` | pass: `opencode -s <id>` |
| 2. A TUI turn (ZEBRA), exit, `session/load` over ACP: the ACP side knows ZEBRA | pass | pass |
| 2. The load replay includes the TUI's turns, tool calls included | pass: 8 updates (user, agent, `tool_call` Write, `tool_call_update`) | pass: 12 updates (also thoughts and a skill call) |
| 3. Turn end while in the TUI | pass: `Stop` hook | pass: `session.execution.succeeded` (opencode 2 has no `session.idle`) |
| 3. Waiting for permission while in the TUI | pass: `PermissionRequest` and `Notification` (`permission_prompt`) hooks | pass: `permission.asked`, then `permission.replied` |
| 3. The event carries the ACP session ID | pass: `session_id` equals the ACP ID | pass: `sessionID` equals the ACP ID |
| 3. `DOCKET_SESSION` from the TUI's environment reaches the handler | pass | only with `--standalone`; the shared service runs the plugin without the TUI's environment |
| 4. ACP still holds the session while the TUI runs | fail: the two diverge silently. Both append to the same transcript as separate branches; OTTER is on disk but neither the held process nor a later load sees it | partial: one linear history in opencode's database, so each side sees the other's turns at its next prompt (ACP answered OTTER), but the TUI does not show the other side's turns until reopened, and nothing stops two turns at once |

## What it shows for docket

- **A TUI mode works for both harnesses as a clean handover.** The ACP session ID is the harness's own session ID,
  so a launcher needs one more command template next to its ACP command:
  - `claude = { acp = [...], tui = ["claude", "--resume", "$DOCKET_ACP_SESSION_ID", "--settings", "$DOCKET_HOOKS"] }`
  - `opencode = { acp = ["opencode", "acp"], tui = ["opencode", "-s", "$DOCKET_ACP_SESSION_ID"] }`

  `DOCKET_ACP_SESSION_ID` would join the launcher variables. Careful with opencode's `-s`: it creates the session
  when the ID does not exist, so a wrong ID silently starts a new conversation.
- **Release is mandatory.** For Claude, holding the session in two processes loses turns silently. For opencode it is
  coherent in storage but not on screen, and two turns can collide. docket must stop the session's launcher
  (mark it handed over) before starting the TUI, and refuse sends while it is out.
- **The gap can be logged on return.** The `session/load` replay after the TUI exits contains every TUI turn with
  its tool calls. docket can append the part of the replay beyond what its log already has, marked as from the TUI.
  That changes one rule in the spaces spec ("the replay is not logged again"): after a handover, the new tail of
  the replay is logged. It needs a reliable way to find where its log ends in the replay (count of user turns
  is the simplest; replay granularity differs per harness).
- **Notifications while out need something docket injects, per harness.** Both harnesses can tell docket about
  turn ends and permission prompts with the right session ID, but only through harness-specific wiring:
  - Claude: hooks passed with `--settings` for that run only. Nothing is written into the workspace.
    The hooks merge with the user's own hooks.
  - opencode: a plugin file in the space (`.opencode/plugins/`). The shared background service picked it up
    with hot reload, so it also reports sessions I start by hand in that folder, but without `DOCKET_SESSION`;
    it has to identify the session by its ID. The plugin API changed between opencode 1 and 2 (Orca ships both
    shapes), so this is code docket would maintain per harness version.

  This is the per-harness adapter the vision avoids, and it conflicts with "docket adds nothing to a session's
  context" only loosely: hooks and plugins change no prompt, but they are harness configuration docket owns.
  The alternative is no notifications while a session is in the TUI, which is acceptable for an escape hatch
  where I am looking at the session anyway.
- **First run of Claude in a new folder asks whether to trust it.** A docket workspace hits that prompt once per
  folder in the TUI (the ACP adapter did not ask). Pre-trusting would mean writing to the user's global
  `~/.claude.json`, which docket should not do.

## Open questions

- Is a TUI mode without notifications enough, or are per-harness hooks and plugins worth carrying?
  (Orca does carry them, and installs its opencode plugin globally.)
- How docket finds the end of its log in a replay after a handover, robustly across harnesses.
- Whether to run opencode's TUI `--standalone` (isolated, gets the environment) or on the shared service
  (what I get when I run `opencode` myself).
- Claude Code hooks in a space's own `.claude/settings.json` would also cover sessions I start by hand; not tested.
