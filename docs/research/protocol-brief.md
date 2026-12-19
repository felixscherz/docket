# Protocol brief: AHP and ACP for several clients and machines

For the open question on machines ([open-questions.md](../open-questions.md), 2): how do several clients (laptop UI, phone, CLI, bots)
watch and drive the same sessions, and how do they reach agents on several machines?
Researched 2026-12-18 from the AHP and ACP documentation. Not tested; version labels in the AHP docs are inconsistent,
so treat details as "as documented", to be confirmed in a spike.

## In short

- **ACP alone does not solve it.** It is one client, one agent. Several clients on one session are "up to the Agent",
  and remote transport is still an RFD. Something in between has to own sessions and fan them out.
- **AHP is that something.** A host speaks ACP down to agents and AHP up to any number of clients, with sequenced,
  shared session state. It covers most of what my ADE's daemon would otherwise have to invent for sessions.
- **AHP stops at sessions.** It has no projects, workspaces, bots, triggers, agent-to-agent messaging, credentials
  or machine discovery. Those are exactly what the ADE is for, which fits "the harness is becoming a detail".

## Agent Host Protocol (AHP)

Microsoft, MIT, JSON-RPC 2.0, usually over WebSocket.
"AHP defines how a portable, standalone sessions server communicates with its clients"
([what is AHP](https://microsoft.github.io/agent-host-protocol/guide/what-is-ahp.html)).
"AHP is a coordination layer. ACP is a communication layer." "AHP is a mutex over ACP"
([AHP and ACP](https://microsoft.github.io/agent-host-protocol/guide/ahp-and-acp.html)).

**Maturity.** Versioned (1.0.0, 1.1.0, 1.2.0 draft); the session channel is marked stable; no release dates found.
VS Code's agent host is the reference server and VS Code's Agent Sessions view a client.
SDKs in Rust, TypeScript, Swift, Kotlin, Go and .NET.
Community hosts that put ACP agents behind AHP: `hydra-ahp`, an AHP-ACP Gateway, AgentConnect (serves Claude Code)
([implementations](https://microsoft.github.io/agent-host-protocol/guide/implementations.html)).

**Several clients on one session**, as documented:

- State is a tree per channel (root, session, chat, terminal, changeset), changed only by actions through reducers.
  Clients get a snapshot, then ordered actions with a server sequence number.
- Clients dispatch actions optimistically; the host sequences, broadcasts, or rejects them.
- "Only one turn runs at a time per chat"; other input is queued, visible to all clients
  ([state model](https://microsoft.github.io/agent-host-protocol/guide/state-model.html)).
- Permission requests: "the first `chat/toolCallConfirmed` wins". Any subscribed client may answer.
- Questions: `session/inputNeeded` gathers pending input from every chat, so a phone can answer without following each chat
  ([elicitation](https://microsoft.github.io/agent-host-protocol/guide/elicitation.html)).
- Reconnect with the last seen sequence number and get missed actions, or fresh snapshots after a long gap.

**Several machines.** Each host is a separate connection; there is no discovery and no cross-host model.
The TypeScript SDK has a `MultiHostClient` that keeps one connection per host with its own reconnect.
Authentication rides on the transport (headers on the WebSocket upgrade) or an `authenticate` command with a bearer token.

**Also there.** Sessions with several working directories as equal peers (fits multi-repo workspaces);
terminals as first-class PTY resources (fits going deep from the UI); reading and writing files through the host.

**Out of scope** ([doctrine](https://microsoft.github.io/agent-host-protocol/guide/doctrine.html)):
agent reasoning, tool schemas, model routing, credentials, UI layout, agent-to-agent coordination, replacing ACP.
No command to create worktrees.

## Agent Client Protocol (ACP)

**Stable today**: stdio only. Stabilized features include `session/list`, `session/resume`, `session/close`,
elicitation, and auth status. **ACP v2** is in preview: `session/load` is replaced by `session/resume` with `replayFrom`,
prompts return a message id, client `fs/*` and `terminal/*` methods are removed
([migration](https://agentclientprotocol.com/protocol/v2/migration.md)).

**Several clients.** "Whether a session can be active on more than one connection at once is up to the Agent"; the agent may
refuse or take the session away from the other connection
([session setup](https://agentclientprotocol.com/protocol/v2/session-setup.md)). No RFD for fan-out exists.

**Remote transport** ([RFD](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport)): active since 2026-07,
Goose's reference implementation in progress. One `/acp` endpoint, Streamable HTTP or WebSocket, several sessions per connection,
authentication left to headers, "in-flight messages are not replayed" in v1. Multiple sessions per connection, not multiple
clients per session.

**Fork** is widely implemented (claude-agent-acp, codex-acp, opencode, Goose and others): a session can be copied
into a new one. A possible mechanism for a bot's threads.

**MCP over ACP** (draft, [RFD](https://agentclientprotocol.com/rfds/mcp-over-acp.md)): the client can give the agent
tools over the existing ACP connection. The daemon could offer its agent-facing tools this way, but only for agents that
support it (a Claude Code adapter prototype exists, unpublished). A CLI works with every harness today.

**Proxy chains** (draft): a linear chain of proxies between one client and one agent. Not a fan-out design.

## What this means for the ADE

### A host per machine, no coordinator (for now)

Each machine runs one ADE host. It hosts ACP agents over stdio and serves clients over AHP (or an AHP-like protocol).
Clients (laptop UI, phone, CLI) keep a list of machines from configuration and connect to each, as `MultiHostClient` does.
No central coordinator and no discovery until several machines make it necessary.

- A workspace lives on the machine whose host created it, and stays there until it is deleted.
- A bot lives on a machine too, preferably the always-on one. A bot is just another client: to create a workspace on
  another machine, it talks to that machine's host, through the same CLI I use.
- The CLI is an AHP client plus the ADE's own commands. So "the UI is a client of the CLI's interface" becomes
  "the UI, the CLI and bots are all clients of the hosts".

### The ADE's own layer sits beside AHP

AHP covers sessions, chats, permissions, questions, terminals and files. The ADE adds what AHP leaves out:
projects, workspaces, bots and their triggers, messages between agents and bots, notifications, credentials, and the list of machines.
Whether those become AHP extensions (extra channels) or a separate API on the same host is a design question.

### The counterpart is a policy above "first answer wins"

AHP lets any client answer a permission request. The ADE's counterpart rule then decides *who is told*:
a bot's sessions notify the bot, mine notify me; both may still answer. This fits AHP rather than fighting it.

### Options

| | Build on AHP | Own protocol, AHP-like | Own protocol, minimal |
| --- | --- | --- | --- |
| Effort | low for sessions; ADE layer on top | high | low now, high later |
| Clients for free | VS Code Agent Sessions, SDKs incl. Swift for a phone app | none | none |
| Risk | young protocol, Microsoft-governed, inconsistent versions | reinventing state sync | multi-client and reconnect break later |
| Fits the bet | yes: the protocol layer is absorbed, the ADE keeps the organization | partly | no |

My recommendation: build on AHP if a spike confirms it works with Claude Code and opencode,
and keep the ADE's own concepts in a layer the ADE owns.

## To check in a spike

1. Run an existing ACP-to-AHP host (AgentConnect or the AHP-ACP Gateway) with `claude-agent-acp` and `opencode acp`.
2. Attach two clients to one session: prompt from both, answer a permission request from the second, disconnect and reconnect.
3. Check whether a session hosted there can still be continued in the harness's TUI (one writer) and picked up again.
4. Try `session/fork` as the mechanism for a bot's threads.

## Not found

The AHP multi-host guide (404), AHP release dates and roadmap, which agents implement ACP's remote transport,
and the Qwen daemon design document (404).
