# A typical day

Step 1 of the next steps in [open-questions.md](../open-questions.md): a day of work as I want it to go with the ADE,
walked through the [responsibilities](responsibilities.md) to find what it needs and what is missing.
Described on 2026-12-18.

## The day

1. **Morning: catch up.** I ask a bot to catch me up on what happened and what needs my attention since I last looked:
   my colleagues' work, what agents did overnight, new issues, new Jira tickets.
2. **Deep work: a design.** I am designing a messaging system: its semantics, architecture, low-level design,
   maybe the wire protocol. I go into an existing workspace, use a terminal, open Neovim, read the code,
   and go back and forth with an agent in a focused mode.
3. **In parallel: a typing cleanup.** A bot finds the existing type and lint errors in a Python codebase,
   gets rid of them, and opens a PR for me to review when it is done.
4. **In parallel: bug reports.** A bot watches a Microsoft Teams channel. When a user reports a problem, it is triggered,
   reads the message, tries to reproduce the issue, and briefs me with a possible response.
   If there is a real bug it can fix without my input, it prepares a PR.
5. **Handing off the design.** When an agent has reviewed the design and I am happy with it, I hand it to a bot:
   "we finalized this design; have agents implement it and prepare a stacked PR for me to review."
6. **Evening: work for the night.** I ask a bot to find tasks agents can run overnight: clear objectives,
   progress possible without my input for a while. I review their state the next morning (step 1).

## Walked through the responsibilities

| Step | Responsibilities | What it needs |
| --- | --- | --- |
| 1 catch up | 4 state, 5 attention, 6 delegation, 11 reach | A bot that can see across projects, other bots and workspaces, and outside sources (forge, Jira, colleagues' work). The summary itself is a skill. |
| 2 design | 9 go deep, 3 run agents | A prepared workspace I am the counterpart of; terminal, editor, a session I talk to in detail; a fresh-context design review. |
| 3 typing | 2 workspaces, 6, 8 outcomes, 5 | A delegated workspace; the bot tells me a PR is ready for review. |
| 4 bugs | 6 triggers, 1 integrations, 2, 3, 5 | A Teams trigger; a workspace where the system can actually run to reproduce; a brief to me (a draft reply, with evidence); authority to open a PR. |
| 5 hand off | 6, 2, 8 | Moving work from my prepared workspace to a bot: the design and its context go with it. Stacked PRs are a skill. |
| 6 night | 6, 11 reach, 4 | Agents keep running while I am away from the computer; the morning catch-up closes the loop. |

Not used by this day: 10 (remember and learn: the meta-loop, transcripts). It may belong to a different kind of day, or not be the ADE's job.

## What the day shows

- **The catch-up bot needs to see everything.** Other bots' state, every workspace, every project, plus outside sources.
  That makes it a chief of staff above projects, and the ADE's state must be readable through the CLI by a bot
  with that authority.
- **Workspaces change hands.** In step 5 a workspace I worked in (prepared, me as counterpart) passes to a bot,
  or the bot starts new workspaces from what is in mine. Either the counterpart of a workspace can change,
  or a handoff carries a pointer to the design.
- **Some work must run while I am away.** Steps 3, 4 and 6 run while I am busy or gone; step 6 runs overnight.
  If the laptop is closed, the agents stop, unless they run on an always-on machine. This is the first scenario that
  forces a decision about where agents run (local, a home server, the cloud).
- **Reproducing a bug needs a running system.** The workspace must be able to run the software (setup, services, data),
  and the bot may need telemetry. That is the environment side of responsibility 2, and the territory of agent environments.
- **Bots bring me two things besides questions**: work to review (a PR, with evidence) and drafts to send (a reply to a user).
  Both are notifications from a bot asking for me, which the stack of notifications holds.
- **How many bots?** The day has a catch-up bot, a typing bot, a bug bot, an implementation bot, and a night-planning bot.
  Some hold a responsibility (bugs), some are a single piece of work (typing, implementation).
  Are the single pieces of work bots of their own, or work I give to one delivery bot?

## Answers (2026-12-18)

- **Agents run on other machines.** The ADE needs a server, or a notion of several machines it can run on.
  I work on my laptop during the day, but when I close it (on a train, say) long-running work must go on,
  and I may keep talking to bots from my phone.
- **No limit on bots.** This day covers one large project; I can think of bots for other parts of work and life,
  such as one that finds lunch spots. Bots are cheap and many, and not all of them are about code.
- **Handoff is telling a bot to drive work in a workspace.** The bot may message an existing session, drive it,
  or start new ones there. I may be in the same workspace at the same time, reading code or driving my own session.

What follows:

- **Machine is a primitive.** Workspaces and sessions live on a machine; my laptop and phone are clients.
  Going deep (terminal, Neovim) must reach a workspace on another machine.
  Hosting stays ACP over stdio on the machine that runs the agent; clients reach that machine's daemon over the network,
  which is the gap AHP is meant to fill.
- **Bots do not need a project.** A bot may have no project and no workspace at all (the lunch-spot bot).
  The development parts (project, workspace) are one use of bots, not their frame.
- **The counterpart belongs to a session, not a workspace**, since I and a bot can work in one workspace at once.
  So notifications are turned off per session, not per workspace (revises round 5 in [bots.md](bots.md)).
- **A bot can take over a session I started.** One writer per session still holds: if I am in that session's
  harness TUI, the bot cannot drive it at the same time. Through the ADE, my messages and the bot's are queued in turn.
- **Shared workspaces can conflict on files**: my edits and a bot's agents' edits in the same worktree. Accepted for now.

- **My laptop hosts workspaces too.** The first experiments run on one machine; the design keeps several machines in mind.
- **A bot without a project is just a bot.** The lunch-spot bot is an example of a general bot; the ADE does not
  treat it differently.
