# What I bring

My own experience, gathered from docket's docs (`~/workspaces/personal/docket/docs/`),
my own notes,
and what I said on 2026-12-18.

## How I work

- Project by project. A project is a set of repositories plus agent context at the top level.
- About 3 goals in flight at a time, each with a few agents. I could handle more if I trusted my view of them.
- My time goes into design sessions and review, not generation.
- I go deep for technical design: explore the code myself, run things, read in my editor.
- Work mostly comes from tickets and ends with a merged PR. Later: CI failures, Slack threads, schedules.

## docket (2026-12-14 to now)

docket organizes agent work around goals: a goal (usually a ticket) has a workspace
(a worktree per repository), sessions, PRs and CI. `dk serve` hosts sessions over ACP.

What worked or held up:

- **Goal, not session, is the unit I think in.** I rarely go back to an old session.
- **Project → isolated workspace → sessions.** The project holds repositories, forge, agent context;
  the workspace is created from it and torn down safely.
- **Bare clones, overlays, `setup.sh`, a port offset per goal**: what a multi-repo workspace needs to be usable
  without an agent working it out each time.
- **Cleanup that refuses to lose work** (uncommitted, unpushed, open PR, running session).
- **Plain files in the project are the source of truth**; the daemon's state is derived.
- **Events with command handlers** instead of a plugin system.
- **ACP works for Claude Code and opencode.** Sessions over ACP are the harness's own sessions,
  so they can move between ACP, the CLI and the TUI (one writer at a time).
- **The bet: the harness is becoming a detail.** What lasts is the organization (project, goal, workspace, outcome)
  and the conversation.

What did not satisfy me:

- The web UI. It became the main place I work, but it is a chat view of sessions, and that is not what I want at scale.
- Reading sessions docket did not start needed harness-specific APIs (`claude agents --json`, opencode's service):
  the adapter problem came back through the side door.
- One harness per project was a simplification I chose, not something I like.
- Bots were a non-goal, but my `bots/psp-maintainer` experiment showed I want them.

## Orca (tried 2026-12-17)

What I liked:

- **One place for every running agent** with "needs you" attention, without giving up the terminal.
- **Workspaces from projects**, much like docket.
- **The `orca` CLI given to agents**: runs, tasks, dispatches, messages, decision gates.
  Agents can address each other (`@all`, `@idle`, by handle).
- **Bots**: a name, a purpose, Markdown memory, automations, a folder of their own;
  they take jobs from chat, Slack, Linear, GitHub or a schedule and hand code changes to workers in worktrees.
  Simple to set up.

What got in the way:

- **Configuration lives in the app.** Agent launch commands are host-wide settings, not per project.
  Multi-repo workspaces cannot be set up through the CLI alone.
- **A lot of adaptation**: `ocenv` to pick the opencode account and database,
  `direnv exec . opencode` to get the environment into the agent, no clear way to restart a bot's agent
  after its environment changed.
- **Wrapping 30+ TUIs** is broad, but each one is an adapter to maintain,
  and agents in a TUI are driven by Orca holding the PTY and typing into it.

## The tools I built and dropped

From my notes on the agent tools I have tried. These lessons matter for the ADE because several of them argue against
ideas I am excited about now (see [open-questions.md](../open-questions.md)).

- **A tool for something an agent can already do gets absorbed**, usually within weeks, by a skill or the harness.
- **What survived serves the human or the sandbox, not the agent**: stk (my attention), glovebox (containment).
- **I have to stay the throttle.** Every orchestration attempt produced more output than I could review.
- **Agents should talk through tasks, not messages.** Free agent-to-agent messaging was the part to avoid
  (beehive, Software Factory Engine); a CLI as the boundary and tasks as the channel worked better.
- **Remembering is searching, not writing notes.** Deciding at write time what will matter guesses wrong.
- **Isolation is all or nothing.** Partial isolation of a harness fights its internals.
- **Persistent Agents**: folders with `ROLE.md`, `STATUS.md`, journal, inbox. Archived because it turned out
  to be about keeping information, not about agents. Kept: state persists, not the agent;
  every handoff is a file; hand over a responsibility, not a task.

## Positions that constrain the design

From my notes on AI engineering:

- The bottleneck is design distance and human attention, not generation.
- Review by risk and evidence, not by reading every line.
- Give agents only what they cannot find out themselves.
- Where agents run and what they may do are separate decisions (the trust ladder).
- What to build: a vendor-neutral on-ramp from local agents to hosted agents, where the team owns its data.

## What I want, as stated on 2026-12-18

- Most of my work in the ADE is orchestrating through **bots**, not creating projects and workspaces by hand
  or micromanaging agents.
- Agents reach me through something **richer than chat**; Infinitary's cards are the inspiration, not a feature to copy.
- **One overview** of everything running, notifying me when I am needed, as in Orca.
- **Going deep stays possible**: a terminal in any workspace to run commands, read files, open my editor.
- **Configuration in files** that I can version, and **everything reachable from the CLI**.
- **An agent-facing CLI** for discovery and messaging, as in Orca.
- **ACP only** for hosting, instead of wrapping every harness's TUI; per-harness adapters only to discover sessions I start by hand.
- Primitives: **project → workspace → sessions**, and **bots** on top. No goal primitive.

These became decisions on 2026-12-18: [decisions.md](../decisions.md).
