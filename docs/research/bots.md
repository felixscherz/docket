# Bots I use or want

Step 1 of the next steps in [open-questions.md](../open-questions.md): concrete bots, to test the bot primitive against.
From a conversation on 2026-12-18. The first three came out of using Orca; the CI bot is one I want.

## Lessons from my earlier tools

How the lessons from Persistent Agents, beehive, Brigade and `bots/psp-maintainer` ended up after these conversations:

| Lesson | Status |
| --- | --- |
| "I have to stay the throttle." | Open: is the notification stack enough of a brake ([open-questions.md](../open-questions.md), 3)? |
| "Agents should talk through tasks, not messages." | Revised: messages over a CLI, betting on models. |
| "Remembering is searching, not writing notes." | Narrowed: a bot writes memory so a cleared chat can continue. |
| Persistent Agents was about keeping information, not agents. | Answered: the value is the bot's responsibility and delegation. |
| Orchestrating and going deep fight in one chat. | Answered: threads per topic, and going deep happens in a workspace. |

## The bots

### Setup partner (Orca, used)

- **Job**: get Orca into a shape I can work with, together with me.
- **What I did with it**: asked how Orca implements things and how to configure them; had it record the workarounds I applied.
- **Woken by**: me, in conversation.
- **Scope**: the tool itself, above any project.
- **Memory**: a log of configuration decisions and workarounds.

### Product owner (ACME project, used)

- **Job**: the project's backlog and sprint, on my behalf.
- **What I did with it**: asked what is active in the sprint and in the backlog; had it create workspaces for tickets
  so agents could start on them; had it clean up tickets, move their statuses, and write comments as me.
- **Access**: the project's Jira, through MCP and environment variables set up by hand in its folder.
- **Woken by**: me, in conversation.
- **Scope**: one project.
- **How it felt**: like a teammate carrying something out for me or taking on a responsibility.

### CI performance owner (ACME project, wanted)

- **Job**: be responsible for CI performance across the project: measure and track it, propose improvements,
  and carry them out by creating workspaces and starting agents.
- **Woken by**: open, probably a schedule and CI events as well as me.
- **Scope**: one project.
- **Memory**: measurements over time, and what it tried.

### Bot creator (Orca, used)

- **Job**: create and wire up new bots: role, MCP servers, environment variables, credentials.
- **Why it existed**: setting up the product owner meant working around Orca in the bot's folder by hand.
- **Woken by**: me.
- **Scope**: the tool itself.

## What they show

- **Two kinds of bot.** The setup partner, the product owner and the bot creator are *partners I talk to*.
  The CI owner *holds a responsibility and acts on its own*. The product owner sits in between.
  They differ in how they are woken, what they may do without me, and how they report back.
- **Bots live at two levels.** Some are about the ADE itself (setup partner, bot creator), some about one project
  (product owner, CI owner). So bots are defined both above projects and inside them.
- **Each bot has its own reach**: integrations, credentials and environment differ per bot (Jira for the product owner,
  CI data for the CI owner). Wiring this up was the hard part in Orca.
- **Bots create workspaces.** The product owner made one per ticket, the CI owner would make one per improvement.
  The bot that creates a workspace knows why it exists, and the ticket holds the intent.
  This may be the answer to "recording intent" (open questions, section 2).
- **Bots act as me.** The product owner commented in Jira as me. That is authority, and it needs a rule.
- **The meta bots partly exist because Orca's configuration was hard.** If bots and configuration are files,
  "create a bot" and "record a workaround" become edits to those files. Then the setup partner and the bot creator
  might be one bot that looks after the ADE's configuration, or a skill rather than a bot.

## Round 2 (2026-12-18)

### Bots orchestrate, not only dispatch

In Orca I still started the work in the product owner's workspaces myself, but only because I was trying things out.
The product owner should brief an agent in the new workspace and start the work itself.

The product owner and a chief of staff may partly merge: the product owner also keeps track of the work in progress
on each ticket in its workspace.

What follows:

- A bot needs the same view of the work that I have: session state, agents waiting, PRs, CI.
  The agent-facing interface must give bots state and events, not only commands.
- The bot that creates a workspace is the record of why it exists and how it is going, with the ticket holding the intent.

### Authority grows with trust

I asked the product owner to comment as me because I was still hands-on.
As I get used to it, I will let it comment on my behalf, update ticket progress and so on without asking.

What follows:

- Authority is granted per bot and widened over time, so it needs to be easy to change, in the bot's configuration.
- Kinds of authority seen so far: act as me in an external system, create workspaces, start agents, merge.

### Bots start on their own

Bots need triggers:

- time: schedules, cron
- external events: a ticket created, the bot mentioned in a chat
- other bots invoking them
- me

### Merging depends on the change and the project

Some changes I am comfortable letting agents or bots merge on their own; others need human review,
or need to ask me before merging. This varies by project and needs more experience.

What follows:

- A merge policy by risk, per project, matches reviewing agent work by risk and evidence, and the trust ladder.
  It probably belongs to the project (or repository), not to the bot.

## Round 3 (2026-12-18)

### Questions go to whoever started the work

A bot I asked to carry out work creates a workspace, starts agents there, and tells them to report back to the bot
(through a CLI command), not to me. Their questions go to the bot.
It depends on the mode: if I ask a bot to prepare a workspace for me to work in, I go in and talk to the agents myself.

What follows:

- A workspace (or a session) has a **counterpart**: the bot or me. It decides where the agent's questions,
  permission requests and reports go.
- The ADE hosts the sessions over ACP, so it receives every permission request and elicitation.
  It routes them to the counterpart; a bot answers them or escalates to me.
- Two modes of workspace so far: **delegated** (a bot is the counterpart) and **prepared** (I am).

### Bots act with my credentials for now, their own when possible

I give bots my credentials, because a separate account (a second GitHub account, say) is not always possible.
In some cases I tell the bot to prefix comments and messages with a note that my bot wrote them on my behalf,
so other people and agents can calibrate.
Giving a bot its own credentials, and so its own identity, must be possible wherever it can be done.

What follows:

- Credentials are configured per bot, falling back to mine.
- Disclosure (a prefix saying a bot wrote this) is a per-bot setting.

### Bots and agents talk through messages

Follow Orca: bots and agents exchange messages through a CLI. Agents work best with messages and will only get better.
When a message gets large, they exchange a receipt pointing to a file with the rest (a messaging detail).
Trust agents to orchestrate each other; the ADE provides the messaging.

What follows:

- This reverses "agents should talk through tasks, not messages" from my earlier tools, on the bet that models
  get better at coordinating. It matches "tools get absorbed": structure I impose is what models outgrow.
- The ADE must deliver a message to a session: as a prompt, queued if the session is busy (as docket's `dk reply` does).
- A message to a bot that is not running wakes it, so a message is a trigger.
- The messaging CLI needs discovery (who exists, what they do), send and ask, and an inbox.

## Round 4 (2026-12-18)

### One main chat, more threads when needed

As in Orca: a bot has one main chat that looks like a single session and is compacted in the background.
I can also compact it by hand, or clear it and start fresh, relying on the memory the bot wrote.
I can start separate threads with the same bot, for example one per ticket with the product owner,
instead of cramming everything into one chat.
Threads writing to the bot's memory at the same time can conflict; guard against it, or fail with a clear error.

What follows:

- A bot is not a session. It is a folder (role, memory, configuration) with one main session and any number of threads.
  That is the same shape as a workspace with sessions; the differences are lifetime, role, triggers and authority.
- Clearing a session is cheap only if the bot writes down what matters, so memory is part of the bot's job.
- Concurrent writes to the bot's folder need a guard.

### Catching up is a skill; notifications are built in

To catch up, I read what the bots said or ask them for an update, perhaps with a skill that tells them to summarize
the work done and the decisions waiting for me. That is built on top of the ADE, not into it.

Built in: notifications when a bot needs my attention, or when an agent has finished or is blocked,
which I work through as a stack (as in Orca, and as stk does).

What follows:

- A principle: **the ADE provides mechanisms; behaviour goes into skills.** Summaries, briefing styles and update routines are skills.
- Notifications come from session state the ADE knows (finished, blocked, waiting) and from bots asking for me explicitly.

### Bots clean up

A bot may tear down a workspace on its own, and I may ask bots to clean up workspaces I created.

## Round 5 (2026-12-18)

- **Delegated workspaces send me no notifications.** Rather than routing notifications to the bot, they are turned off
  for the workspace, and the bot relies on its agents messaging it through the CLI. Nothing needs routing.
- **Teardown deletes, even with unpushed work or untracked files**, whether I or a bot does it.
  This revises docket's "refuse while work could be lost".
- **Where a trigger lands is configurable.** A new Jira ticket starts a new thread, since it is worked on from there.
  A chat message (Slack, Teams) may belong to a conversation the bot is already in, so it goes into that thread.
  The ADE needs to map an external conversation to a bot's thread.

The bot questions are closed for now; the typical days are in [days.md](days.md).
