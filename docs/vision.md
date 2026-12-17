# docket: vision

Status: Confirmed
Date: 2026-12-16

Read this before designing a feature,
and whenever a task raises a question of scope.
The problem, the decisions, and what was checked are in [direction.md](direction.md);
the design is in [specs/docket.md](specs/docket.md).

## Purpose

docket organizes agent work around goals.
What matters is telling an agent what I want and enabling it to do it.
A goal says what I want: something I declare, usually a ticket, done when its PR merges.
A workspace enables it: the goal's folder, a worktree per repository,
and everything an agent needs to work there without me setting anything up.
A project defines the world both come from:
its repositories, its forge, and the agent context.
docket shows me every goal with its sessions, PRs, and CI,
so that I know what is in flight and what waits on me.
It is for me first, a developer running a few goals in parallel, each with a few agents.

## The bet

The harness is becoming a detail.
Today the harness's features matter: its TUI, file browsing, its own session view.
Teams already run agents from Slack threads with none of that,
and I expect that to spread:
what remains is a conversation with an agent, working somewhere on some code, toward some outcome.
So docket's lasting value is the organization (project, goal, workspace, outcome),
not any harness's features,
and docket treats the harness as an interchangeable part behind one interface.

What follows from the bet:

- The core, projects, goals, workspaces, and the forge, knows nothing of agents or harnesses.
  The agent layer builds on the core; the CLI and the web UI build on both.
  It is one product in one binary; the boundary is inside it.
- A session belongs to a goal because it works in the goal's folder,
  whoever or whatever started it, me included.
- docket talks to agents as a conversation:
  messages, questions, and permission requests.
  It does not copy a harness's other features.
- docket's web UI is the main place I work with agents.
  A harness's own TUI is a fallback, and may be dropped entirely later.
- A project commits to one harness, and switching harnesses must stay cheap:
  one more implementation of the harness interface, not changes across docket.

## Direction

- **Now:** the experience where I define goals and start sessions in them:
  creating and closing goals safely, starting, reading, and answering sessions in the web UI and the CLI,
  and seeing PRs and CI per goal.
  Getting the core and agent layers apart serves this.
- **Later:** working in a team, from a project definition shared through git
  to a shared server where everyone sees the same goals and answers the same agents.
- **Later:** automation, such as a bot that watches CI and proposes fixes, and sessions that run unattended.
  Nothing now may rule them out, but nothing is built for them yet.

## Goals

- I see every goal of a project, with those needing me first, in one view.
- An agent waiting on me is visible without my looking for it.
- From a goal I reach its conversations, its checkouts, and its PRs.
- An agent started in a goal's workspace finds the goal and the project's agent context there,
  in whichever harness it runs.
- Closing a goal never loses uncommitted or unpushed work unless I force it.
- A session started by hand in a goal's folder shows up like one docket started.
- Supporting another harness touches only the harness layer.

## Non-goals

- **Being a harness.** docket does not run models or tools itself; harnesses do,
  and docket bets on them becoming interchangeable.
- **Rebuilding harness features** such as file browsers, diff viewers, or editors.
  My editor and the forge do those; docket links to them.
- **Tracking every session.** Research and one-off sessions stay off the list; a goal is declared.
- **Coordinating agents with each other** through shared memory or claims.
  It did not help: my bottleneck is my view of the work, not theirs.
- **Owning tickets.** Ticket systems vary and can feed goals in; git and the forge are the constant.
- **Bots and unattended runs, for now.** Later, see Direction.

## Trade-offs

- Organization over harness depth:
  when a feature would tie docket to one harness's specifics, prefer the neutral version or leave it out.
- Not losing work over convenience: refuse and explain rather than guess. (direction.md)
- Plain files in the project over a database or an account:
  the files are the source of truth, and what `dk serve` keeps is derived. (direction.md, spec)
- State that is current over state that is cheap: a record a killed session leaves behind must not mislead. (direction.md)
