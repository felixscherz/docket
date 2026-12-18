# Landscape

What other ADEs and adjacent ideas do, gathered 2026-12-18.
Most writing on ADEs is by vendors or about their own products; treat rankings and claims accordingly.
Details marked *(unverified)* come from secondary write-ups or summaries I did not check line by line.

## What the field calls an ADE

There is no settled definition. The common core across write-ups:

- run several agents in parallel, each isolated (almost always a git worktree per agent or task)
- show each agent's state (working, waiting, done) and gather what needs the human
- keep diff, terminal and PR flow next to the task
- take work in from trackers, PR queues, schedules
- reach agents from other devices (phone apps are common now)

GitKraken adds spend and delivery analytics and cross-repo tasks; Warp adds governance and cloud execution.
One explainer frames the ADE as the supervisor and the agent CLI as the "harness" it supervises.

Sources: [GitKraken, 6 ADEs compared](https://www.gitkraken.com/blog/6-agentic-development-environments-compared-2026) (sells Kepler),
[What is an ADE (dev.to)](https://dev.to/nora_podium/what-is-an-agent-development-environment-ade-a-plain-explainer-with-the-open-source-options-4ign) (author builds Podium),
[Warp open-sources its ADE](https://www.warp.dev/newsroom/2026/4/28/warp-open-sources-its-agentic-development-environment).

## Products

| Product | Unit of work | Isolation | How it hosts agents | UI | Config |
| --- | --- | --- | --- | --- | --- |
| **Orca** (MIT) | worktree per task, grouped by project | worktree, plus its own browser | any terminal agent (30+), optional chat UI per agent | terminals, sidebar, "Needs you" | app settings; `orca.yaml` and `.worktreeinclude` per repo |
| **Infinitary** (MIT) | task, run by one crewmate at a time | worktree per task; "deliberately social" isolation | Pi in-process for most providers, Claude Code client for Claude; no ACP | cards from a single "first mate" | `settings.json`, `.infinitary` folder for project automation |
| **Kepler** (GitKraken) | task from idea, issue or PR, multi-repo | worktree per agent | ACP chat or the harness TUI, fixed per session; hooks plus idle detection | Needs-you group, agent graph | per-action prompt, model, skills |
| **Conductor** (Mac) | workspace = one repo, branch, PR | local worktree or cloud | a small set of agents in its own chat | chat, PR, CI | `.worktreeinclude` |
| **Emdash** | ticket from Linear, GitHub, Jira… | worktree, local or SSH | 30+ CLI agents | issue-tracker intake | local SQLite |
| **T3 Code** | thread | local or remote machine | Claude Code, Codex, any ACP agent | threads, phone apps | |
| **OpenHands** | | local, Docker or VM | own agent, plus any ACP agent | Agent Canvas | |
| **Google's agent manager** | | | | standalone app split out of the IDE (I/O 2026) | |
| **Gas Town** (Yegge) | beads (issues) | worktree per worker | Claude Code sessions in roles | a "Mayor" you talk to | |

### Orca, in more detail

Source: [orca.dev docs](https://orca.dev/docs/cli/orchestration), [README](https://raw.githubusercontent.com/stablyai/orca/HEAD/README.md).

- **Project** = a repo or a group of repos; **worktree** per task with a start-from ref; child worktrees nest under a parent.
- **Orchestration CLI** (experimental): a **run** is a namespace with a coordinator inbox;
  **tasks** move through pending/ready/dispatched/completed/failed/blocked;
  a **dispatch** is one attempt of a task on a terminal;
  **messages** (`send`, `ask`, group addresses `@all`, `@idle`, `@codex`) and **decision gates**.
  The CLI talks to the running app.
- **Bots**: "A bot takes jobs from its chat, Slack, Linear, GitHub or a schedule."
  "Each bot has a name, a purpose, a memory and automations, and lives in a folder on one computer."
  Markdown memory (`SOUL.md`, `MEMORY.md`); hands code changes to a worker in a worktree; "Needs you" on its Home.
- **Automations**: scheduled prompts against a repo or worktree; bots use the same system.

### Infinitary, in more detail

Source: [infinitary-labs/infinitary-apps](https://github.com/infinitary-labs/infinitary-apps) and its `docs/`
*(architecture and orchestrator docs summarized, not read in full)*.

- You talk to one **first mate**: "one persistent model session" that decides to answer, ask, steer, or spawn.
  It resumes across restarts. There is no workspace picker; it infers the project from what you say.
- **Crewmates** do tasks, each in its own worktree. Results come back to the first mate through a durable SQLite inbox.
  A finished crewmate stays idle and steerable.
- **Cards are the only UI channel.** `emit_card` is the only card channel and "final assistant text is unused for the UI."
  A card is a **decision** (2-3 actions, one default) or a **result** (note, figure, merge comparison) with evidence.
- Other primitives in its catalog: programs (scripted task loops), standing directions, knowledge graph,
  automation, secrets, integrations, model routing ("intelligence buckets"), live reads, panels.
- It owns the harness: Pi runs in-process; Claude goes through the installed Claude Code. It does not use ACP.

### Gas Town

Sources: [Maggie Appleton on Gas Town](https://maggieappleton.com/gastown),
[O'Reilly: Yegge wants you to stop looking at your code](https://www.oreilly.com/radar/steve-yegge-wants-you-to-stop-looking-at-your-code/),
[The New Stack on the cloud version](https://thenewstack.io/steve-yegges-ai-agent-orchestration-project-gas-town-comes-to-the-cloud-and-brings-the-wasteland-with-it/?p=22823710).

- The **Mayor**, roughly a persistent Claude Code session, is who you talk to: it splits specs into tasks and delegates.
- **Polecats** are throwaway workers: take a task, open a merge request, get destroyed.
  A **witness** watches workers, a **refinery** handles merges.
- **Beads**, an issue tracker, is the durable ledger: tasks, fixes and merge requests as queryable records.
- Yegge himself warns against using it seriously; read it as an experiment in running 20-30 agents.

## Protocols

### Agent Client Protocol (ACP)

- A **registry** since January 2026 ([Zed](https://zed.dev/blog/acp-registry), [registry](https://agentclientprotocol.com/registry)):
  an agent registers once and every ACP client can install it.
  Listed: Claude Code (through an adapter), Codex CLI, Copilot CLI, opencode, Gemini CLI, Amp, Cursor, Devin, Junie, Kimi, Qwen Code, and more.
- **One client, one agent, over stdio.** A remote transport (Streamable HTTP or WebSocket) is an
  [RFD](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport), not yet standard.
  Several clients on one session are not specified.
- **Questions arrive as `elicitation/create`** (a form with options), permissions as requests with options.
  Both are card-shaped already.
- **Agent Host Protocol (AHP)** from Microsoft is a layer for N clients over shared agent sessions:
  a host speaks AHP to clients and ACP to agents, syncs state, and sequences mutations
  ([AHP and ACP](https://microsoft.github.io/agent-host-protocol/guide/ahp-and-acp)). Worth reading before designing a daemon.

What docket checked (2026-12-15): ACP sessions are the harness's own sessions,
Claude Code's adapter loads `CLAUDE.md` and runs hooks, adapters advertise load/list/resume/close/fork,
and `opencode acp` runs a private server, so the shared opencode service does not see its turns.

## Adjacent ideas

### Ambient agents and the agent inbox (LangChain)

Sources: [Introducing ambient agents](https://blog.langchain.com/introducing-ambient-agents),
[UX for agents, part 2: ambient](https://blog.langchain.com/ux-for-agents-part-2-ambient),
[agent-inbox](https://github.com/langchain-ai/agent-inbox).

- Agents triggered by events, not by a chat message.
- Three ways they involve a human: **notify** (this matters, I did nothing), **question** (I need input),
  **review** (approve before I act). This is a useful taxonomy for cards.
- The **agent inbox**: one list of open threads between a person and their agents, like email plus a ticket queue.
- Move the human from *in* the loop to *on* the loop: watch and intervene, not approve every step.

### Personal agents (OpenClaw and friends)

Sources are community write-ups *(unverified)*, e.g. [Inside OpenClaw](https://dev.to/entelligenceai/inside-openclaw-how-a-persistent-ai-agent-actually-works-1mnk).

- A folder per agent: `SOUL.md` (identity, injected every call), `MEMORY.md` plus daily logs, `HEARTBEAT.md`.
- A **gateway** daemon routes all messages (chat apps, cron, hooks) to the agent.
- A **heartbeat** wakes the agent on a schedule; cheap checks first, the model only when needed.
- Memory as tools the agent calls (`memory_search`) rather than prefetched.
- Orca's bots are this pattern applied to development.

### Jobs, not tasks (Cognition)

From a talk by Walden Yan: give an agent a responsibility
("keep the bug queue at zero") and let it work out the tasks; every result comes with proof.
This is the strongest argument for bots as a primitive.

## Patterns that recur

- **Worktree per unit of work** is universal. Multi-repo workspaces are rare (Kepler, Orca's project groups, docket).
- **One conversational front door** (Infinitary's first mate, Gas Town's Mayor, Orca's bots) delegating to
  short-lived workers is converging as the answer to "too many agents".
- **A durable ledger under the agents** (Gas Town's beads, Infinitary's SQLite inbox, Orca's run/task/dispatch).
  The conversation is not the state.
- **Needs-you** as a first-class view everywhere.
- **Two hosting camps**: wrap the TUI in a PTY (Orca, Emdash, Claude Squad) or talk a protocol (T3 Code, OpenHands, Kepler's chat mode).
  A third: own the harness (Infinitary with Pi, Warp, OpenHands' own agent).
- **Config in the app** is common; config as code is rare beyond `.worktreeinclude` and a per-repo YAML.
