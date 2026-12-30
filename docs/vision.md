# Vision

Status: Confirmed, 2026-12-18; revised 2026-12-30.
Sources in brackets: [D] [decisions.md](decisions.md), [B] [research/bots.md](research/bots.md),
[T] [research/days.md](research/days.md), [P] [research/protocol-brief.md](research/protocol-brief.md),
[L] [research/learnings.md](research/learnings.md); [dk] is the earlier docket's `docs/vision.md`, at the tag `v0.1.0`.
The rules that follow from it are the guardrails in [AGENTS.md](../AGENTS.md).

Read this before designing a feature, and whenever a task raises a question of scope.

## Purpose

The ADE is where I direct agent work through bots.
I talk to bots; they create workspaces from my projects, start agents there, and follow the work,
and they bring me only what needs me. [D, B]
When I want to, I go into any workspace and work there myself. [D, T]
It is for me first: a developer with several large projects and many streams of work,
and bots for other parts of work and life too. Nothing in it may rule out a team later. [T, D]

## The bet

- **The harness is becoming a detail.** Agents are interchangeable behind ACP; what lasts is the organization
  (projects, workspaces, bots) and the conversation. [dk, D]
- **The protocol is not the product.** How clients and agents talk is solved by ACP and AHP (or something like AHP),
  even if the ADE has to extend or implement them itself. The ADE's value is its organization and primitives. [P, D]
- **Models get better at coordinating.** The ADE provides mechanisms (workspaces, sessions, messages, triggers,
  notifications); how bots brief, summarize and orchestrate is left to the models and to skills. [D, B]

## Direction

- **Now:** a bot wakes on its own or because I ask, creates a workspace from a project, starts ACP agents that report
  back to it through a CLI, and notifies me only when it needs me. Built, except for waking on its own.
- **Next:** several machines, linked directly, so work survives my laptop closing; and a team that trusts each other
  sharing one of them, seeing and talking to the same bots. [D, T]
- **Later:** talking to bots from my phone. [D, T]

## Goals

- I spend most of my day talking to bots; I open a workspace only when I choose to go deep. [T]
- I see all work in flight organized by machine, then by project: each project lists its workspaces with their state
  (sessions working or waiting, who is working there, PRs). [D]
- A bot can take work from a request or a trigger to a PR without me: create the workspace, brief and start agents,
  answer their questions or pass them to me. [B]
- A bot wakes on its own: on a schedule, another bot's message, mine, or an outside event handed to the ADE
  (a CLI call at first, a webhook later). [B, D]
- What needs me arrives as a notification I work through as a stack; sessions a bot started do not notify me unless I configure them to. [D]
- In any workspace I can open a terminal, my editor, and my own sessions next to a bot's. [D, T]
- I see a workspace's PRs on its forge, created and merged, with links, through `gh` or `glab`,
  with the forge and its host set per project (GitHub Enterprise hosts differ). [D]
- Any ACP agent can run in the ADE; supporting another harness changes nothing in the ADE. [D]
- How a project creates its workspaces decides how isolated they are: a workspace can be a sandbox, with the agent
  launched inside it (opencode in a container that mounts the workspace, say). Needs design. [D]
- Everything I configure is a file I can version, and everything the UI can do, the CLI can, and so bots can. [D]
- A bot is fully described by files: role, MCP servers, environment, credentials, triggers.
  Writing them is all it takes to set one up, so bots can set up other bots. [L, D]
- Work keeps running when I close my laptop, and I can reach bots from my phone. [D] (Next and later, not now.)

## Non-goals

- **Being a harness.** The ADE runs no models and no tools of its own; harnesses do. [dk]
- **Configuring harnesses.** The ADE does not offer its own way to log in to providers or set up opencode, Claude Code
  and others. It can copy configuration files into workspaces and launch agents the way a project says; the rest is the harness's. [D]
- **Wrapping harness TUIs.** Agents are hosted over ACP only; docket never wraps or scrapes a TUI while it hosts a
  session. The one exception is an explicit escape hatch: handing a session to its harness's own TUI for good,
  released by docket; work taken into a TUI is finished there. Per-harness adapters may only discover sessions I start by hand. [D]
- **Built-in behaviour.** Catch-up summaries, briefing styles, stacked PRs and similar workflows are skills, not features. [D]
- **Built-in integrations with outside services** other than the forge. Incoming events reach the ADE through its CLI
  (later a webhook) and fire a configured trigger; outgoing calls (Jira, Teams) are the MCP servers and CLI tools a bot is given. [D]
- **Tracking goals or owning tickets.** The bot that created a workspace, with the ticket, knows what it is for. [D]
- **Structured coordination between agents** (task boards, claims). Agents and bots talk through messages. [D]
- **Policing bots.** The ADE does not cut a bot's authority because of what woke it. Whoever creates a bot with an outside
  trigger scopes its permissions and blast radius. [D]
- **Guarding workspaces against deletion.** Tearing down deletes, even with unpushed work. Asking before a colleague's
  is deleted is a guard against a mistake, not a lock. [D]
- **Protecting people on one machine from each other.** They share its account and trust each other with everything on it.
  People who should not do that use separate machines or accounts. [D]
- **A card system.** Richer ways for agents to reach me are welcome; a card framework is not the goal. [D]
- **Rebuilding an editor, diff viewer or file browser.** My editor and the forge do that; the ADE gets me there. [dk, D]

## Scope

- **In now:** projects, workspaces, ACP sessions that record who started them, bots with several sessions and triggers,
  the messaging CLI, notifications, a terminal into any workspace, forge PR status.
- **Next:** several machines, and people on a shared one.
- **Later:** a phone client, a webhook for outside triggers, sandboxed workspaces, bots with their own credentials. [D]
- **Out:** everything under non-goals.

## Trade-offs

- **Trust over micromanagement:** agents and bots get room to act; a bot filters what reaches me, even if I see less
  of what its agents do. Micromanagement does not scale. [D]
- **Mechanisms over behaviour:** when in doubt, build the mechanism and leave the behaviour to a skill. [D]
- **Messages over structure:** prefer a message to a schema when agents coordinate. [D]
- **Neutral over harness depth:** a feature that ties the ADE to one harness is left out or made neutral. [dk]
- **Files over app settings:** configuration is never only in the app. [D]
- **Existing protocols over our own:** agents are hosted over ACP, and clients that are not docket's will reach it over AHP.
  Between docket's own parts (`dk`, the page, the app, linked machines) go docket's own requests. [D]
