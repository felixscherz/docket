# Spike: docket sessions over ACP, used from Toad

Date: 2026-12-18. Question: can an ACP client work with a session that a host holds and that other clients
also drive? This decides whether `dk acp` (docket as an ACP agent that relays to `dk serve`) can be how I talk to
bots and agents, instead of a chat UI of our own.

## Setup

- [`spikes/acp-proxy/host.mjs`](../../spikes/acp-proxy/host.mjs): a tiny host on a Unix socket in front of one
  `opencode acp` process (opencode 2.6.1, with `permission: ask` for bash and edit). It keeps a log of every
  `session/update` per session, fans updates out to every attached client, queues prompts while a turn runs,
  echoes each prompt to the *other* clients as `user_message_chunk`, and sends permission requests to every
  attached client: the first answer wins, the others are told.
- [`spikes/acp-proxy/acp.mjs`](../../spikes/acp-proxy/acp.mjs): the `dk acp` stand-in, an ACP agent on stdio.
  It advertises `loadSession` and `sessionCapabilities.list`; `session/new` creates a host session,
  `session/load` attaches and replays the host's log, `session/list` lists host sessions, `session/prompt` is
  queued by the host. `--attach <id>` makes `session/new` attach to an existing session instead (fallback).
- [`spikes/acp-proxy/client2.mjs`](../../spikes/acp-proxy/client2.mjs): a scripted second client that loads the
  same session and prompts it or answers permissions, standing in for a bot.
- Toad 0.6.20 (`batrachian-toad`, needs Python 3.14), run as `toad acp 'node acp.mjs' <dir>` in tmux,
  driven with `send-keys` and read with `capture-pane`, with its own `HOME`. Its source was read for the
  behaviour behind what was seen. Logs: [`spikes/acp-proxy/logs/`](../../spikes/acp-proxy/logs/); the raw Toad traces are not kept, since they record the configuration of my own harness.

## Results

| # | Question | Result | Evidence |
|---|---|---|---|
| 1 | Toad starts a session through `dk acp` and chats | **pass** | driven: prompt and answer rendered normally |
| 2 | Toad attaches to an existing session and sees its history | **partial** | driven: Ctrl+R resume calls `session/load`, and Toad rendered the full replayed history, including the other client's turns. But Toad never calls `session/list`: it resumes only sessions in its own database, which are the ones it created itself (source: `toad/acp/agent.py`, `screens/session_resume_modal.py`) |
| 3 | A turn started by another client appears in Toad live | **pass** | driven: the other client's prompt appeared as a user message and the reply streamed in. Source: `session/update` is rendered whatever started the turn; there is no turn check |
| 4 | Toad prompts while another client's turn runs | **pass** | driven: the host queued Toad's prompt; Toad showed the prompt as sent (its source adds a "Please wait" marker) and the answer arrived when the queued turn ran |
| 5 | A permission prompt in both; first answer wins | **partial** | driven: the host took the first answer and the agent went on. Toad kept showing a prompt that was already answered: it blocks Toad's input until I press a key, and that late answer is ignored. ACP has no message to withdraw a request, and Toad's JSON-RPC layer has no cancellation |
| 6 | Fallback: `dk acp --attach <id>` attaches on `session/new` | **pass** | driven: Toad attached to a session another client created, rendered its history (updates sent before the `session/new` response), and continued it (it knew OSPREY) |

CodeCompanion (Neovim), from its source (2026-12-14): it checks `sessionCapabilities.list` and offers a
`/resume` slash command built on `session/list` and `session/load`. So it can attach to sessions it did not create.
How it renders turns it did not start was not tested.

## What it shows for docket

- **A shared session works in a client that expects one owner.** Toad renders any `session/update`,
  including turns it did not start, as long as the host echoes other clients' prompts as `user_message_chunk`
  and does *not* echo a client's own prompt back to it. Queued prompts are fine: the client simply waits longer
  for its `session/prompt` response.
- **`dk acp` must do:**
  - replay the session log on `session/load`, and on an attaching `session/new`, before it responds
  - echo prompts to the other attached clients
  - queue prompts while a turn runs
  - send permission requests to every attached client, taking the first answer and ignoring late ones
  - advertise `loadSession` and `sessionCapabilities.list`
  - attach through an argument (`dk acp bot:po`, `dk acp <session>`) for clients that do not list sessions,
    such as Toad
- **Permissions answered elsewhere are the rough edge.** Options: the host also sends a `tool_call_update`
  (status `failed` or `completed`) so the transcript shows the outcome, though Toad still shows its prompt;
  a later ACP way to withdraw a request (worth raising upstream); or bot-driven sessions running in a permission
  mode that does not ask, so the case is rare.
- **This needs the session log in a form a client can replay.** docket's JSONL log (ACP messages as sent) is
  that form: replay is resending the logged `session/update`s. The spike's log held only updates, plus echoed
  prompts as `user_message_chunk`; docket's log must keep prompts too, which it does.
- **The client's own state can drift.** Toad stores a session it created under the client's name ("New Session"),
  and its sidebar, plan and modes come from what it saw. A session's title and mode changes made elsewhere reach
  it only through updates.

## Open questions

- How CodeCompanion, Zed and other clients render turns they did not start; the protocol allows it, but each
  client decides.
- Whether to raise withdrawing a permission request (or `$/cancel_request` for agent-to-client requests) with ACP.
- Whether `dk acp` passes a client's `mcpServers` and client capabilities (`fs`, `terminal`) through.
  The spike ignored them, and they conflict with "docket adds nothing to a session's context" and with several
  clients sharing a session: whose terminal would the agent use?
- `session/cancel` from one client cancels the turn for everyone; probably right, but it needs to be stated.
