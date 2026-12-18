# Open questions

What is still open after the walk-through on 2026-12-18. What was settled is in [decisions.md](decisions.md);
the conversations that settled it are in [bots.md](bots.md) and [days.md](days.md).

## 1. Bots acting on outside input with my credentials

New, raised by the bug-report bot: a message from anyone in a Teams channel wakes a bot that holds my credentials,
can read private code and data, and can open PRs and post replies.
That is all three parts of Simon Willison's "lethal trifecta": private data, untrusted content, and a way to send things out.
A crafted bug report could steer the bot.

- Which triggers carry untrusted content (chat from others, tickets from customers) and which do not (my messages, schedules)?
- Does a bot woken by untrusted content get less authority for that thread?
- Is this a reason to push for bots' own credentials, scoped narrowly, sooner rather than later?

## 2. Several machines

Decided: several machines from the start, the laptop one of them, one machine in the first experiments.

- **Topology**: a daemon per machine that clients connect to one by one, or one coordinator that knows every machine?
  Where does a bot live, and can it create a workspace on another machine?
- **Going deep remotely**: a terminal and Neovim in a workspace on another machine (ssh, a remote terminal in the UI).
- **The protocol between clients and machines**: read Microsoft's
  [AHP](https://microsoft.github.io/agent-host-protocol/guide/ahp-and-acp) and the ACP
  [remote transport RFD](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport) before deciding.
- **Moving work**: does a workspace ever move between machines, or does it live where it was created until it is deleted?

## 3. Bots in more detail

- **Throttling**: "I have to stay the throttle" did not come up again. Does a bot need a limit on work in flight
  (open workspaces, PRs waiting for my review), or is my notification stack enough of a brake?
- **Conversation mapping**: how does the ADE know a Teams message belongs to an existing bot thread?
- **Memory guard**: how threads of one bot avoid clobbering its memory files.
- **Where bot folders live**: in a project's git repository, in my own git repository of bots, or machine-local?
- **Bot and workspace as one mechanism**: both are folders with sessions. Worth unifying, or kept apart?

## 4. Beyond chat messages

Cards are not a feature, but the question stays: when a bot brings me a PR to review or a reply to send,
what does it look like, and how do I act on it from the phone?

## 5. Discovery adapters

Per-harness adapters may find sessions I start by hand in a workspace.

- What do they need to report: existence, state, the transcript?
- Can a session I started in a TUI be handed to a bot afterwards (`session/load` over ACP worked for Claude Code and opencode in docket's checks)?

## 6. Configuration layout

Settled: files, CLI first, layers for shared, machine-local and runtime.
Open: the concrete layout, especially machine-local settings per machine (accounts, `ocenv`-style environments,
harness commands) and credentials per bot.

## 7. Scope: me alone, or a team?

My stated "what to build" is a vendor-neutral on-ramp from local agents to hosted agents for a team.
Several machines and an always-on host move the ADE closer to that. Should the design leave room for colleagues
on the same machines and bots, or is it personal by design?

## 8. Smaller questions

- **One harness per project**: docket required it. With ACP hosting, is it still needed?
- **Sandboxing**: worktrees on the host, or a container per workspace? It matters more once bots act on outside input (1).
- **Measuring**: how would I know the ADE helps? Work in flight at once, time agents wait on me,
  how often I must open a session to understand what a bot did.
- **Absorption check**: harnesses are moving towards long-lived agents and remote control. Re-check which parts they absorb.

## Next steps

1. Read AHP and the ACP remote transport RFD (question 2).
2. Decide the topology of machines and where bots live (2, 3).
3. Spike on one machine: one bot that creates a workspace from a project, starts ACP agents that message it
   through a CLI, and notifies me only when it needs me.
