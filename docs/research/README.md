# Research

The problem-space notes the ADE started from, gathered from 2026-12-18 on, before docket was redesigned
around them: what an ADE is responsible for, which primitives it might need, and which of my assumptions
needed challenging. They were kept in a repository of their own, `what-are-ades`, until they moved here.
They are dated background and are not kept up to date; what holds now is in
[../vision.md](../vision.md), [../decisions.md](../decisions.md), [../open-questions.md](../open-questions.md)
and the [specs](../specs/).

Started 2026-12-18 from docket, a day with Orca, the Infinitary demo, and my notes.

## Read in this order

1. [learnings.md](learnings.md): what I bring from docket, Orca, and about 15 tools I built and dropped.
2. [landscape.md](landscape.md): what other ADEs and adjacent ideas do, with sources.
3. [responsibilities.md](responsibilities.md): the parts and responsibilities of an ADE, and candidate primitives.
4. [../decisions.md](../decisions.md): what is decided so far, and why.
5. [../open-questions.md](../open-questions.md): the questions still open.
6. [bots.md](bots.md) and [days.md](days.md): concrete bots and a typical day, used to test the ideas.
7. [protocol-brief.md](protocol-brief.md): AHP and ACP for several clients and machines.
8. [../spikes/ahp.md](../spikes/ahp.md): what happened when two clients shared Claude Code and opencode sessions over AHP.
9. [../spikes/acp-proxy.md](../spikes/acp-proxy.md): docket sessions exposed over ACP, used from Toad alongside another client.
10. [../spikes/tui-handover.md](../spikes/tui-handover.md): handing a hosted session to the harness's own TUI and back,
    with hooks and plugins for notifications.
11. [orca-features.md](orca-features.md): Orca's features against docket on 2026-12-19, with my verdicts.

## Working definition

An ADE is where a person defines the world agents work in, hands them work, and keeps track of that work,
when there are too many agents to sit in one terminal with each of them.
An IDE is built around a person editing code. An ADE is built around a person directing agents
and judging their results, with a way to go deep when that is needed.
