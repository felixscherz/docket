# Spike: AHP in front of Claude Code and opencode

Run on 2026-12-18 to check the recommendation in [protocol-brief.md](../research/protocol-brief.md):
build on AHP, with the ADE's own concepts in a layer beside it.
Scripts and config are in [`spikes/ahp/`](../../spikes/ahp/).

## Setup

- **Host:** [`ahp-acp-gateway`](https://github.com/formulahendry/ahp-acp-gateway) 0.2.2 (MIT, about 5,000 lines of JavaScript,
  32 stars). It puts ACP v1 agents behind AHP over a WebSocket and stores state in SQLite.
  Read before running: it spawns the configured agents and a shell for terminals, nothing else.
- **Agents:** `opencode acp` (opencode 2.6.1) and `@agentclientprotocol/claude-agent-acp` via `npx` (Claude Code 2.1.352).
  Configuring a provider is one JSON entry with a command and arguments.
- **Clients:** two small Node scripts on Microsoft's TypeScript SDK `@microsoft/agent-host-protocol` 1.1.0, about 100 lines each.
  The host negotiated AHP 1.1.0.
- Working directories were throwaway folders in the session scratchpad.

## Results

| Check | opencode | Claude Code |
| --- | --- | --- |
| Two clients see the same actions in the same order (`serverSeq`, with the sending client as origin) | yes | yes |
| A second prompt while a turn runs | rejected: "A turn is already active" | same |
| Permission request visible to both clients, answered by the second | yes (with `permission: ask` in the workspace's `opencode.json`) | not tested: Claude ran the command without asking, probably because of my own Claude Code permission settings |
| A later, conflicting answer from the first client | rejected: "Tool call is not pending confirmation" (first answer wins) | n/a |
| A client disconnects, misses a turn, reconnects with its last `serverSeq` | replay of the 10 missed actions, including the turn | replay of 12-14 actions, including the turn |
| A turn in the harness CLI, then back over AHP | the agent remembered it, even while the host held the session | **forked silently** while the host held the session; remembered after the host was stopped first |
| A second chat in a session | "Multiple chats are not implemented" | same |
| First session start | about 1 s | 43 s (the adapter was downloaded by `npx`) |

## What it shows

**AHP works for what I need most.** Several clients on one session, ordered and identical, first answer wins on permissions,
and reconnect with replay worked against both harnesses through a small community host and a usable SDK.
This confirms the direction: build on AHP. [decisions: "Build on AHP or something like it"]

**The ADE needs its own host, not this gateway.** What the gateway lacks is what the ADE needs first:

- **Queued prompts.** The gateway rejects a prompt during a turn; the AHP spec describes queued messages.
  Bots and I will message busy sessions all the time, so the host must queue (as docket's `dk reply` does).
- **Releasing a session** for a handover. With Claude Code, a turn in the CLI while the host kept its adapter process alive
  forked the conversation without any warning; the next AHP turn even branched the transcript again. It worked once the host
  let go first. opencode tolerated it because its ACP server reads the shared session store.
  So one-writer-per-session has to be enforced by the host: an explicit release before a handover, and a reload when taking it back.
- **Turns made outside the host.** After the CLI turn the host still showed only its own turns. The ADE's view of a session
  is incomplete unless it reloads from the harness after a handover, which is where the discovery adapters come in.
- **Workspaces, bots, triggers, messages.** As expected, nothing of the ADE's own layer is there.

**One chat per session is not a problem.** A bot's threads are separate sessions in the bot's folder, and the ADE marks
one of them as the main session. Threads share what they know through the bot's memory files, not a shared conversation,
which is what was decided for bots anyway ([bots.md](../research/bots.md), round 4). A bot then has the same shape as a workspace:
a folder with sessions.

The gateway is a good reference and could be a starting point (MIT, small, readable), but depending on it as is would
mean waiting on a 32-star project for the features the ADE needs first.

**AHP has more than the brief said.** The SDK types include an automation channel (`ahp-automations://`, "early development")
with cron schedules and manual runs, plus canvas and changeset channels. Automations may cover part of what bots' triggers need;
worth reading before designing triggers.

**Harness details still leak.** The same shell tool is `shell` in opencode and `Bash` in Claude Code;
permissions depend on the harness's own configuration (opencode asked only after a workspace `opencode.json` said so).
That fits the non-goal on configuring harnesses: the project's workspace setup decides, through the harness's own files.

## Fork, tested directly over ACP

`session/fork` was tested without the gateway, with a raw ACP client ([`spikes/ahp/fork.mjs`](../../spikes/ahp/fork.mjs)):
tell the main session a codeword, fork it, ask the fork, change the codeword in the fork, ask both.

| | opencode | Claude Code (adapter) |
| --- | --- | --- |
| Advertises `fork` | yes | yes |
| Fork knows the main session's conversation | yes (PELICAN) | yes (PELICAN) |
| Main and fork stay independent afterwards | yes (main PELICAN, fork ZEBRA) | yes |

So a bot can open a thread either empty, relying on its memory files, or as a fork of its main session,
starting with the main session's context. Both work with both harnesses today.

Also seen in the capabilities: both advertise `list`, `resume`, `close`, `delete` and `additionalDirectories`
(several working directories, which fits multi-repo workspaces). The Claude Code adapter also advertises a
`systemPrompt` override, which could carry a bot's role; opencode does not.

## Moving a fork to its own process

The spaces spec in docket gives every session its own agent process. A fork is made in the source's process, so it
has to move: fork there, close the fork there, and load it in a new process. A stopped session is forked by loading
it in a temporary process only for the fork. Tested with
[`spikes/ahp/fork-handover.mjs`](../../spikes/ahp/fork-handover.mjs) (opencode 2.6.1, Claude Code adapter via `npx`).

| Step | opencode | Claude Code (adapter) |
| --- | --- | --- |
| Fork in process A, `session/close` the fork in A | ok | ok |
| `session/load` the fork in process B; it knows the codeword | yes (PELICAN) | yes (PELICAN) |
| Change the codeword in B; main in A unchanged | yes (ZEBRA, PELICAN) | yes |
| The closed fork is gone from A | yes ("session not found") | yes ("Resource not found") |
| The fork in B keeps working after A is killed | yes | yes |
| Stopped main: load it in C, fork, kill C, load the fork in D | yes (PELICAN) | yes (PELICAN) |
| The source is unchanged after being forked from C | yes | yes |

Both work as the spec designs, with no turn needed between fork and load.
Loading replays history as `session/update` notifications, in different granularity
(opencode 6 to 8 per two turns, Claude 2 to 4), so docket's session log must skip the replay rather than
deduplicate it. Both now advertise `resume`, `close`, `loadSession` and `fork`.

## Open after the spike

- Own AHP host, or fork the gateway and add queueing and release?
- Read the AHP automation channel before designing triggers.
- Retest Claude Code permissions with a workspace that sets its own permission mode.
