# Following a message: hearing when an agent's turn ends

Status: Implemented
Date: 2026-12-26

A session that sends a message can ask docket to tell it when the turn that message starts has ended, blocked or
failed. It builds on [messages.md](messages.md) and changes the parts listed under "What this changes".

## Background

From the test drive ([feedback.md](../feedback.md), 2026-12-24): the tech lead bot started an agent in a workspace. The
agent's closing summary went into its own chat, not to the bot, and it held the one thing the agent had not reported: a
screenshot of my whole screen. The bot saw it only because it ran `dk session read`.

Today a bot hears back only when the agent runs `dk send`. An agent that forgets, leaves something out, fails, or waits
on a permission request looks the same to the bot as one that is still working.

## Goals and non-goals

Goals:

- A bot that wants to know learns, without polling, that the work it asked for has stopped, and why.
- It chooses this for each message. A bot that does not ask is woken no more than today.
- What the agent does is unchanged: it is not told that someone follows, and `dk send` stays its way to report.

Non-goals:

- **Forwarding the agent's answer.** The notice says where to read it.
- Following a session for good, or turns that others start in it, such as those I drive myself.
- Waking a bot for events outside docket, such as CI. `dk wake` does that ([triggers.md](triggers.md)).
- Timeouts for an agent that keeps working and says nothing.

## Success criteria

- A bot starts an agent with `--follow` and ends its turn. The agent does the work and never runs `dk send`. The bot is
  woken, reads the session and tells me the result.
- The same when the agent's process dies, when the launcher of a resumed session fails, and when the agent waits on a
  permission request.
- I then talk to that agent in its chat, and the bot is not woken.

## Reasoning

- **Per message, not per session.** The bot asks about work it gave, so the turn of its own message is what matters.
  There is no standing subscription to list, cancel or clean up, and turns I drive in the same session wake nobody.
- **A notice, not the answer.** The answer can be long, and forwarding it would put docket between two agents. The
  notice names the command that reads it.
- **It comes even when the agent replied.** In the test drive the agent had reported, and what was missing was in the
  summary after the report. The cost is one more turn for the bot.
- **docket sends it**, as it already does when a workspace is deleted. A notice has no reply address and is never
  followed itself, so notices cannot keep two bots going.

## Alternatives considered

- **Always, for every session a bot starts.** Nothing to forget, but every turn wakes the bot, also those I drive.
- **Keep docket as it is.** The agent reports with `dk send`, and a bot that wonders runs `dk session read`. The skill
  could tell bots to look more often, but an idle bot has no turn to look in.
- **A handler in `bot.toml`** on `session.done` that runs `dk send bot:<name>`. It is possible today, but the message
  arrives as if I had typed it, and the handler also matches the bot's own turns, so it can wake the bot forever unless
  the script filters them out.
- **`dk session wait` in the bot's turn.** It blocks the bot's conversation for as long as the work takes.

## Design

### Terms

- **Follow**: to ask, when sending a message, for notices about the turn it starts. The **follower** is the sender.
- **Notice**: the message docket sends to the follower.

### Asking (NORMATIVE)

```
dk send <address> <text>... --follow
dk session new <space> --prompt <text> --follow
dk bot start <name> --prompt <text> --follow
```

- With `dk session new` and `dk bot start`, `--follow` needs `--prompt`.
- With `dk send`, `--follow` counts as a flag before the text or as the last words after it, together with
  `--reply-to` in either order. Anywhere else it is text.
- Notices go to the sender's own address, as messages.md defines it for replies: `bot:<name>` for the bot's main session
  at that moment, else the sender's session ID. `--reply-to` does not change where notices go.
- A session that takes no messages, and is not a bot's main session, cannot follow: the command fails with
  `session <handle> is <state> and cannot take notices`.
- Outside a session there is nobody to tell, so it is refused and nothing is sent:
  `--follow needs a session to tell; run it in one`.

### Notices (NORMATIVE)

A notice is a message from docket, with the header messages.md gives it, and this text:

```
[docket: message from docket. It cannot receive replies.]
You follow session <id> in workspace <slug> of project <name>. It <what happened>. To see what it last said: dk session read <id>
```

The session is named as `<sender>` is in the header of a message. `<what happened>` is one of:

| When | Text |
|---|---|
| the turn ended with `end_turn` | `ended its turn` |
| the turn ended with another stop reason | `ended its turn early: <stop reason>` |
| the turn ended in an error | `failed: <error>` |
| the agent's process exited, or `dk serve` stopped, during the turn | `was interrupted and its turn is lost` |
| the session was stopped during the turn | `was stopped` |
| the message could not be delivered (messages.md, "Undelivered") | `is <state> and did not get your message` |
| the session waits on a request or question | `waits on an answer, which the user sees in docket` |

- A followed message gives exactly one of the first six, and at most one of the last before it: only the first
  time its turn waits.
- An error is cut to its first line and 200 characters, with control characters replaced by spaces.
- A turn that was lost with `dk serve` gives its notice when `dk serve` starts again.
- A notice is sent as `dk send` sends a message. It wakes a follower that is `interrupted`, and one for a bot that
  cannot run waits in the bot's queue. When the follower is a session that takes no messages any more, or its space is
  gone, the notice is dropped and logged in `serve.log`.
- A notice that cannot be sent never changes the followed session.
- When `dk serve` dies between the end of the turn and the notice, the notice can be lost. It is never sent twice.

### Keeping it (NORMATIVE)

- The follower is stored with the message in its queue, as `follow`, and in the log entry of its prompt beside
  `message_id`. So it survives a restart like the message itself.
- `dk session show` lists who follows its running turn and its waiting messages, as `followed_by` in the JSON.

Guidance: the turn that starts from a message keeps its follower beside the turn. The places that emit `session.done`,
`session.waiting`, `session.interrupted`, `session.ended`, `session.error` and `message.undelivered` are where the
notices belong. They must be sent without holding the lock of the followed session, since two sessions can follow
each other.

### Teaching agents

The `dk` skill gains, under "Starting an agent": use `--follow` for work whose end you must not miss. After the notice,
read the session before you call the work done. When it waits on an answer, the user sees that; tell them if it is
urgent, and do not answer a permission request yourself.

### What this changes

- messages.md: `--follow` in Sending. Its non-goal "Telling a sender that its agent is blocked, failed or silent" now
  holds only for a message nobody follows, and "The sender is not told" under Undelivered likewise.
- spaces.md: the commands, and `dk session show`.
- decisions.md: a dated entry that revises two others. On 2026-12-23, "docket does nothing for an agent that is
  blocked". On 2026-12-24, "docket does not step in when an agent does not reply": it still sends no reminder and
  forwards no answer, but tells a sender that asked.
- `skills/dk/SKILL.md`, as above.

### How it is verified

With the fake agent, a test for each NORMATIVE requirement. The least obvious ones:

- each row of the table, byte for byte
- a followed turn, then a turn I start in the same session: one notice
- a turn that waits twice: one notice for waiting and one for the end
- an agent that replies with `dk send` and then ends its turn: both arrive
- `dk serve` killed while the followed message waits, and while its turn runs
- a follower that is a bot whose main session was cleared, a thread that is `interrupted`, and one that is `ended`
- two sessions that follow each other and end at the same time
- `--follow` outside a session, without `--prompt`, and inside the text of `dk send`

By hand once, with Claude Code: the first success criterion.

## Revisit when

- Bots forget `--follow` and miss the end of work. Then following every session a bot starts
  deserves another look.
- The notice after a full report mostly costs a turn and tells the bot nothing new.

## Changes

- 2027-01-01, with revision 2 of [machines.md](machines.md): the follower may be on another machine, and the texts for it.
- 2026-12-30, with [identities.md](identities.md): a notice is for the person the followed message was for.
- 2026-12-27: accepted, with the two questions the draft had open settled as it proposed. A follow lasts for the turn of
  one message, not for the session. An agent that waits on an answer gives a notice.
- 2026-12-27, implemented. Adaptations and readings:
  - A session that takes no messages cannot follow, which the draft left open. The alternative was to accept
    `--follow` and drop every notice.
  - Notices to one follower arrive in the order things happened.
  - When `dk serve stop` ends a turn, the next start reports it as lost, as after a crash. This also makes the event
    `session.interrupted` with `lost_turn` reliable there: before, it was missing when `dk serve` still wrote down
    that the turn was lost.
  - A fork starts with a copy of its source's log. Its follower hears nothing about the fork.

## Not settled

- A message waiting for `bot:<name>` is deleted with the bot's folder. Its follower is not told, since no session of the
  bot ever had it.
