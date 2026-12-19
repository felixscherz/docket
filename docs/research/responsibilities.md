# Responsibilities of an ADE

The problem space, split into responsibilities rather than features.
Each one answers a question someone (me, a bot, an agent) asks of the environment.
Consolidated on 2026-12-18 after the conversations in [bots.md](bots.md) and [days.md](days.md);
the reasons for each choice are in [decisions.md](../decisions.md).

## The shape in one paragraph

I talk mostly to **bots**. A bot is a folder with a role, memory and its own configuration, a main chat and threads,
woken by me, by other bots, by schedules and by outside events. Bots that do development work create **workspaces**
from **projects**, start **sessions** in them over ACP, and coordinate with those agents through **messages**.
Every session has a **counterpart**, me or a bot, who receives its questions. I get **notifications** for what needs me
and work through them as a stack. I can always go into a workspace myself: terminal, editor, my own sessions.
All of this runs on one or more **machines**, my laptop among them, and I reach it from the laptop and the phone.
The ADE provides mechanisms; behaviour (how to brief, how to summarize, how to stack PRs) goes into skills.

## The responsibilities

### 1. Define the world

*What can bots and agents work on, and with what?*

- Projects: repositories and where they come from, base branches, the forge, agent context, environment and setup.
- Bots: role, memory folder, integrations (MCP servers, env vars), credentials, authority, triggers.
- Harnesses: how to start each one over ACP, per project where needed (Orca's host-wide launch setting is the failure to avoid).
- Policy: merge policy by risk, per project.
- Layers: shared in git (project, bot roles), machine-local (paths, accounts, credentials), derived runtime state.
- Everything is a file and reachable from the CLI. The UI is a client of the same interface.

### 2. Make places to work

*Where does a piece of work happen, and how is it removed?*

- Create a workspace from a project on a machine: worktrees per repository, branch naming, overlays, setup, ports.
  This is what docket does well.
- Extend it mid-task (add a repository).
- Make the software runnable there when the work needs it (reproducing a bug): services, data, telemetry access.
- Several parties at once: my sessions and a bot's in the same workspace.
- Tear down by deleting, even with unpushed work; bots may do it, including for workspaces I created.

### 3. Run agents

*How does an agent start, continue, stop, and get its messages?*

- Host sessions over ACP on the machine where the workspace lives; one writer per session.
- Deliver messages to a session as prompts, queued while it is busy.
- Route each session's questions and permission requests to its counterpart.
- Give the agent the right environment, account and harness version.
- Discover sessions I started by hand in a workspace, through read-only per-harness adapters.
- Survive restarts of the ADE without losing conversations.

### 4. Run bots

*How does a bot live, wake and remember?*

- A main chat that is compacted in the background, compacted or cleared by hand; threads for separate topics.
- Wake on triggers: me, another bot's message, a schedule, an outside event. Each trigger says whether it starts a new
  thread or goes into an existing conversation, which needs a mapping from an outside conversation to a bot thread.
- Memory in the bot's folder, guarded against concurrent writes from its threads.
- Act with its own credentials where possible, mine otherwise, with optional disclosure that a bot wrote something.
- Authority per bot, widened over time.

### 5. Let bots and agents use the ADE

*What can a bot or an agent do to the environment itself?*

- A CLI for agents and bots: create and delete workspaces, start and drive sessions, send and ask messages,
  read the state of workspaces, sessions and other bots, ask for me.
- Discovery: who exists and what they do.
- Large messages as a receipt pointing to a file.
- What each caller may do follows its authority (a worker agent does not create workspaces; a chief of staff reads everything).

### 6. Know the state of everything

*What is in flight, and what is each thing doing?*

- Sessions: working, waiting on its counterpart, finished, failed, interrupted.
- Workspaces: which machine, which sessions, who is working there.
- Bots: what they are doing, what they wait for.
- Outside the agents: branch, PR, CI.
- Readable by me and, with authority, by bots (the morning catch-up needs it all).

### 7. Get my attention

*What needs me, and how do I work through it?*

- Notifications: a bot asks for me, an agent I am the counterpart of finishes or is blocked.
  Turned off per session where a bot is the counterpart.
- Worked through as a stack, on whichever device I am on.
- What bots bring besides questions: work to review (a PR with its evidence), drafts to send (a reply to a user).
- How these look beyond a chat message is open; Infinitary's cards are the inspiration.

### 8. Go deep

*How do I get my hands on the work?*

- A terminal in any workspace, on whichever machine it lives; my editor there; run the software.
- Talk to a session in full detail, or take it over in its harness's TUI (one writer).
- Start my own sessions next to a bot's.
- Hand the workspace to a bot afterwards by telling it to drive the work there.

### 9. Reach

*From where?*

- Machines: my laptop, an always-on machine, later a cloud sandbox. Work keeps running when the laptop closes.
- Devices: the laptop, and the phone for talking to bots and answering notifications.
- The first version runs on one machine; nothing in it may assume there is only one.

### Not shown by the scenarios

- **Remember and learn** (transcripts, `recall`, the meta-loop) did not come up in the typical day.
  Bots' memory covers what they need; learning from transcripts may be a skill or a bot on top, not a mechanism.
- **Track outcomes** is no longer its own responsibility: the bot that created a workspace, with the ticket,
  knows what it is for; PRs and CI are part of the state (6).

## Primitives

| Primitive | Lifetime | What it is |
| --- | --- | --- |
| **Machine** | months | where workspaces, sessions and bots run; the laptop is one |
| **Project** | months | a definition: repositories, agent context, environment, policy |
| **Bot** | months | a folder (role, memory, configuration) with a main session and threads; may have no project |
| **Workspace** | hours to days | an isolated place made from a project on a machine, holding sessions |
| **Session** | hours | one agent conversation over ACP, in a workspace or a bot's folder, with one counterpart |
| **Trigger** | as long as its bot | what wakes a bot, and where it lands |

Mechanisms rather than primitives: messages, notifications, authority, discovery adapters.

Dropped: goal (replaced by the bot that created the workspace, plus the ticket), card (an inspiration only).

A bot and a workspace have the same shape, a folder with sessions. They differ in lifetime, role, triggers and authority.
Whether they share one mechanism underneath is a design question.

## Layers

```
clients         laptop UI, phone, CLI (me)          CLI (bots, agents)
attention       notifications as a stack
bots            folders, threads, triggers, memory, authority
agents          ACP sessions, counterparts, message delivery, discovery adapters
work            projects, workspaces, PR and CI state
machines        a daemon per machine? one coordinator? (open)
storage         plain files (projects, bots, config) + derived runtime state
```
