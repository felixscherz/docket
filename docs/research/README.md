# What are ADEs?

Reference material and problem-space notes for an agentic development environment (ADE)
that I want to design. It stays in the problem space on purpose: what an ADE is responsible for,
which primitives it might need, and which of my assumptions need challenging. It does not design one yet.

Started 2026-12-18 from docket, a day with Orca, the Infinitary demo, and my notes.

Start with [docs/vision.md](docs/vision.md): what the ADE is for, its goals and non-goals.

## Read in this order

1. [docs/learnings.md](docs/learnings.md): what I bring from docket, Orca, and about 15 tools I built and dropped.
2. [docs/landscape.md](docs/landscape.md): what other ADEs and adjacent ideas do, with sources.
3. [docs/responsibilities.md](docs/responsibilities.md): the parts and responsibilities of an ADE, and candidate primitives.
4. [docs/decisions.md](docs/decisions.md): what is decided so far, and why.
5. [docs/challenges.md](docs/challenges.md): the questions still open.
6. [docs/bots.md](docs/bots.md) and [docs/days.md](docs/days.md): concrete bots and a typical day, used to test the ideas.
7. [docs/protocol-brief.md](docs/protocol-brief.md): AHP and ACP for several clients and machines.
8. [docs/spike-ahp.md](docs/spike-ahp.md): what happened when two clients shared Claude Code and opencode sessions over AHP.
9. [docs/spike-acp-proxy.md](docs/spike-acp-proxy.md): docket sessions exposed over ACP, used from Toad alongside another client.
10. [docs/spike-tui-handover.md](docs/spike-tui-handover.md): handing a hosted session to the harness's own TUI and back, with hooks and plugins for notifications.

## Working definition

An ADE is where a person defines the world agents work in, hands them work, and keeps track of that work,
when there are too many agents to sit in one terminal with each of them.
An IDE is built around a person editing code. An ADE is built around a person directing agents
and judging their results, with a way to go deep when that is needed.
