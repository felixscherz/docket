# Messages between sessions

Status: Implemented
Date: 2026-12-23

A session can send a message to another session or to a bot, and the message says who sent it and where to reply.
It builds on [spaces.md](spaces.md) and [project-sessions.md](project-sessions.md), and changes the parts listed
under "What this changes".

## Background

A bot is meant to create a workspace, start an agent there and hear back from it ([vision.md](../vision.md), "Now").
Today `dk session send` queues bare text into a session, and that is not enough to hear back:

- The receiving agent cannot tell a bot's prompt from mine, and does not know that anyone waits for an answer.
- It has no address to answer to. `started_by` names the bot, not which of the bot's sessions started the work, so an
  agent that looks it up reports to the bot's main session even when a thread asked.
- Queued prompts are only in the memory of `dk serve`, so a report that waits for a busy bot is lost in a restart.
- `dk` may not be on the `PATH` of a session at all.

## Goals and non-goals

Goals:

- An agent that gets a message knows who sent it and how to reply, from the message alone, in any harness.
- The sender chooses where the reply goes; without a choice it comes back to the sender's own conversation.
- A message `dk` accepted waits safely until its turn starts, through a restart of `dk serve` and a crash of the
  receiving agent's process. When its session ends or fails first, I can find out.
- What I type into a chat reaches the agent exactly as I typed it.

Non-goals:

- **Telling a sender that its agent is blocked, failed or silent**, unless it asked with `--follow`
  ([follow.md](follow.md)). Such an agent does not reply, and I resolve it.
  docket adds no routing, no handlers in `bot.toml` and no timeouts for it.
- Inboxes, message types, read receipts, matching replies to requests, and broadcast. Large content goes in a file,
  and the message names it.
- Interrupting a running turn. A message waits until the turn ends.
- Proving who sent a message. As everywhere in `dk`, identity comes from the environment and is not verified.
- Triggers and schedules. A later spec; what they send will be messages.
- Messages between machines.
- **Group chats**: a chat of mine with several bots, where I send to one or to all and they reply into the chat. A
  later spec, which this one must leave possible (see Terms, Address).

## Success criteria

- A bot starts an agent in a workspace from one of its threads and ends its turn. The agent does the work and its
  report starts a new turn in that same thread, with nothing about reporting written in the bot's prompt.
- The same with `--reply-to bot:reviewer`: the report arrives in `reviewer`'s main session.
- `dk serve` is killed while a report waits for a busy bot. After it starts again, the bot gets the report once.
- In the chat, I can tell which prompts came from which session, and which are mine.

## Reasoning

- **The header is in the prompt text**, because that is the one thing every harness shows its model. It narrows the
  rule that docket adds nothing to a session's context: docket says where a message came from, and nothing else.
- **The header carries the whole reply command**, so an agent needs no skill to reply. Checked on 2026-12-23 with
  Claude Code (Sonnet) and a stub `dk`, one run each: asked a question, given a task without a request to report, and
  given another reply address, the agent ran the right `dk send`; given an "FYI, nothing to do" it did not reply.
- **The header shows the short, quoted form.** A report with backticks and `$(…)` could be run by the shell, so that
  form was tried against one that shows a heredoc: three runs each, four with Claude Code and two with opencode, on a
  report that had to quote both. Every report arrived intact, so the shorter form stays.
- **The header says that the sender is another agent, not the user, and that `dk send` is the only way to answer it.**
  Claude Code often took a message for the user's and answered in its chat, where the sender does not see it. Measured on
  2026-12-24 with Claude Code (Sonnet) and the `dk` skill: an agent asked by a bot to start another agent and report its
  session ID, the headers taking turns under the same conditions.

  | Header | `bot:po` | `bot:po`, repeated | `bot:b-claude` |
  |---|---|---|---|
  | `message from <sender>. To reply: …` | 7 of 12 replied | 9 of 12 | 4 of 8 |
  | `another agent, <sender>, not from the user. To reply: …` | 7 of 12 | | |
  | the same with `It does not see this chat. To reply, run: …` | 6 of 12 | | |
  | the same with `It does not see this chat: the only way to answer it is to run …` | 11 of 12 | 11 of 12 | 8 of 8 |

  An FYI got no needless reply with the first or the last header, 6 runs each. Runs of eight or fewer misled twice here, so
  a new wording needs as many runs, beside the old one. docket does nothing when an agent still does not reply: it neither
  reminds the agent nor forwards its last answer, which would be docket acting in a conversation on its own.
- **Reports end an exchange.** The header offers a reply on every message, so two agents could go on forever. In four
  two-turn runs with Claude Code, the bot answered a question and left three final reports without a reply.
- **The reply address is fixed by the sender when it sends**, so nothing has to work out later whose conversation a
  piece of work belongs to. It replaces neither `started_by` nor adds a counterpart to a session.
- **A queue per address.** A message to `bot:<name>` waits with the bot, not with whichever main session it has, so
  replacing that session moves nothing and loses nothing.
- **At most once, not at least once.** An agent that gets a task twice may do it twice. A lost turn is in the log and
  gives an event.
- **docket does not retry on its own**, except once when it starts. What made an agent fail (an expired login, a rate
  limit) mostly fails again, and each try could use up a message.
- **A bot's main session replies as `bot:<name>`**, not by its ID, since `dk bot clear` replaces that session while
  the work it started goes on.
- **A blocked agent is mine to resolve.** "Needs you" shows it. A rule for telling the bot would bring back
  counterparts, which were dropped.

## Alternatives considered

- **Leaving the return address to the sender's prompt.** Nothing added by docket, but every bot must remember it and
  know its own session ID, and what a prompt leaves out is lost silently.
- **Metadata beside the text** (ACP `_meta`). Harnesses do not show it to the model.
- **Delivering an agent's last answer to whoever prompted it**, as a subagent returns its result. It needs no reply
  command, but every turn would report, including those I drive in the same session, and it is a routing rule.
- **An inbox the agent reads** (`dk inbox`). An idle agent never looks; a prompt wakes it.
- **`dk session wait` in the bot's turn.** It works today and stays, but it blocks the bot's conversation for as long
  as the work takes.
- **Keeping `dk session send` for IDs and adding a command for bots.** Two commands for one thing.

## Design

### Terms

- **Message**: text sent to an address with `dk send`, with `--prompt` when a session or bot is started, or by docket
  itself. It is delivered as a prompt, in a turn of its own.
- **Address**: where a message goes: a session, by ID or handle, or `bot:<name>`, the bot's main session.
  Other kinds may follow as `<kind>:<name>`, such as `group:<name>` for a group chat, and the kind decides what
  delivering means: a group would record a message, not run it as a prompt. So code that takes, stores or shows an
  address, a reply address or a sender does not assume that it is a session or a bot.
- **Sender**: the session `dk` was called from, or me when it was called outside a session.
- **Reply address**: the address a message tells its receiver to reply to.

### Sending (NORMATIVE)

```
dk send <address> <text>... [--reply-to <address>] [--follow]
dk send <address> -         [--reply-to <address>] [--follow]     # the text is read from stdin
```

- It replaces `dk session send`, which is removed. The request is `send` with `to`, `text` and optionally `reply_to`,
  and replaces `session_send`.
- `bot:<name>` is the bot's main session, started if needed. An ID or handle is looked up as
  for every session command. An address that is neither fails: `no session or bot <address>`.
- It returns when the message is accepted, without waiting for the turn, and prints the ID of the session it went to.
  On stderr it says so in words: `sent to session <id>`, or `sent to bot:<name> (session <id>)`.
  A message is **accepted** once it is on disk (see Delivery).
- **To a session.** An `interrupted` one is resumed first, and one in `starting` is waited for. One in `error`, `ended`
  or `handed_over` refuses, as spaces.md has it; when it belongs to a bot and is not its main session, the error
  ends with `; its bot is bot:<name>`. When the command fails, nothing was accepted, unless `dk serve` died before
  it could answer.
- **To a bot.** A message to an available bot is accepted before its main session is resumed or started. When that
  fails, or the main session is `handed_over`, the command exits 0, prints no ID, and says on stderr
  `queued for bot:<name>, which cannot run now: <reason>`.
- `--follow` asks for a notice about what becomes of the turn the message starts ([follow.md](follow.md)). `--prompt`
  takes it too.
- A message to the calling session itself is refused: `that is this session`. Empty text is refused: `nothing to send`.
- `--reply-to` must name an address that exists; a session must not be in `error`, `ended` or `handed_over`. Otherwise
  the command fails and nothing is sent. Naming a bot does not start it.
- `dk session new --prompt` and `dk bot start --prompt` send their prompt as a message, with the same header, and
  take `--reply-to`, which needs `--prompt`. A prompt of `-` is read from stdin.
  `--reply-to` is checked before a session is started.

### The header (NORMATIVE)

A message from a session starts with one line, then a line break, then the text as given, all in one text block:

```
[docket: message from another agent, <sender>, not from the user. It does not see this chat: the only way to answer it is to run dk send <reply address> "<text>"]
```

- `<sender>` is one of `bot:<name>, session <id>`; `session <id> in workspace <slug> of project <name>`;
  `session <id> in project <name>`. IDs are full, not handles, since a handle can become ambiguous. Control characters
  in a project's name are
  replaced by spaces.
- `<text>` is literal: the header shows the form of the command.
- The reply address is the one from `--reply-to`, with a handle written as the full ID. Without it, it is
  `bot:<name>` when the sender is that bot's main session at that moment, else the sender's session ID.
- When docket cannot deliver to the sender (`handed_over`, `ended` or `error`) and `--reply-to` is not given, the
  part after `not from the user.` is only `It cannot receive replies.`
- A message from me has no header. With `--reply-to` it is
  `[docket: message from the user. To reply: dk send <reply address> "<text>"]`.
- `<sender>` is read from `DOCKET_SESSION`. When it names a session `dk serve` does not know, sending fails:
  `DOCKET_SESSION names no session: <id>`.
- What docket sends to bots when a workspace is deleted is a message to `bot:<name>`, and starts with the
  line `[docket: message from docket. It cannot receive replies.]`.
- A wake-up a session asked for has a header of its own ([triggers.md](triggers.md), "Wake-ups"), and is from `docket`.
- Prompts from attached clients (`dk acp`, the GUI's chat) are not messages: they reach the agent as they came.

### Delivery (NORMATIVE)

- **Queues.** A message to a session waits in `.docket/sessions/<id>.queue.jsonl` of its space; a message to
  `bot:<name>` in `.docket/queue.jsonl` of the bot, which the bot's current main session works through. A session
  runs its messages, the bot's when it is the main session, and prompts from attached clients in the order they came,
  one turn each. Each message is stored with its place in that order.
- **Once.** A message has an ID. It is written to its queue before it is accepted, and removed once its prompt is in
  the session's log, whose entry carries the ID. A queued message whose ID is in the log of a session of that space is
  removed, not delivered. So docket delivers no message twice.
- **A lost turn is not repeated.** When the agent's process or `dk serve` dies after a message is in the log, it is not
  sent again, since the agent may have acted on it.
- **A failure pauses the queue.** When a turn ends in an error, or the agent's process exits, the messages waiting stay
  where they are, so a failing agent does not use them up. The next message or prompt sent there, or `dk bot start`,
  resumes the session as spaces.md has it, or starts a new main session, and all waiting messages are then
  delivered in order. Prompts from attached clients end as spaces.md has it.
- **When `dk serve` starts**, it tries once, for every session and bot in an available space with messages waiting, to
  resume the session or start a main session and deliver them. When that fails, they wait as after any failure.
  For every session whose turn was lost, it emits `session.interrupted` with `data.lost_turn` `true`.
- **A main session that is stopped or handed over** leaves the bot's messages in the bot's queue. The next main session
  delivers them, whatever starts it.
- **Undelivered.** When a session becomes `ended`, `error` or `handed_over`, the messages waiting for its ID are not
  delivered. Each gets an entry in the session's log, `{"time", "dir": "out", "note": "undelivered", "text"}` with the
  text as the agent would have got it, and an event `message.undelivered` with `from`, `to` and `text` in its `data`.
  The sender is not told, unless it follows the message ([follow.md](follow.md)), and docket writes no default handler for the event.
- **Handover.** An `active` session with a turn running or a message about to run cannot be handed to its TUI, as
  spaces.md has it. An `interrupted` one, or one whose queue is paused, can.
- **One change at a time.** Resuming, stopping and handing over a session exclude each other, and so do starting and
  clearing a bot's main session: a session stopped while it resumes ends up `ended`, and a message sent during
  `dk bot clear` goes to the new main session.
- Deleting a space deletes its waiting messages, without an event.

### Finding `dk` (NORMATIVE)

`dk serve` keeps a folder `bin` in its state folder with one symlink, `dk`, to the binary it runs from, and puts that
folder first on the `PATH` of every launcher, TUI, terminal, handler, hook and setup. So the `dk` an agent finds
speaks to this `dk serve`. A launcher that sets its own `PATH`, or starts a container, must provide `dk` itself.

### Seeing messages

- `dk session show` gives the number of messages waiting, the bot's included for a main session, as `queued` in its
  JSON.
- `dk session show` no longer offers `dk bot start <name> --prompt` to reach the bot that started a session: that may
  be the wrong one of its sessions, and the message says where to reply.
- A message's log entry has a `message_id`, `from` (`user:<name>`, `docket`, `bot:<name>` or a session ID), `for` and
  `reply_to` beside `message`. NORMATIVE. `message` stays exactly what the agent got.
- The chat in the GUI shows the header of a message as a small line above the text, with the sender linking to its
  chat, and `reply to <address>` when that is not the sender. It takes them from the core's data, not by
  parsing the text, so that text I type that looks like a header stays text. An ACP client over `dk acp` sees the
  text with its header.

### Blocked agents in "Needs you" (NORMATIVE)

"Needs you" lists every session whose `activity` is `waiting`, whoever started it, not only mine. An entry of a session
a bot started names the bot. The default notification handlers stay as they are, so such a session is listed but
does not notify me.

### Teaching agents

An agent can reply from the header alone. Starting the exchange is what a bot has to be taught, and that is a
skill, `dk`, not a feature. It lives in this repository, `skills/dk/`, versioned with the CLI it describes, and is
installed like any skill; docket does not install it. It says at least:

- how to find out where you are (`dk session show`) and who else is there;
- to start work with `dk session new <workspace> --prompt`, then **end the turn**: the reply starts a new one. A message
  cannot arrive in a turn that sits in `dk session wait`;
- to reply when a message asks something or gives a task, once, when done or stuck; not to acknowledge acknowledgements;
- to send long text, or text with quotes, backticks or `$`, on stdin through a quoted heredoc, and to put large content
  in a file;
- that a blocked agent will not report, so a bot that wonders looks with `dk session ls`.

The starter `AGENTS.md` of a new bot gets one sentence: `dk` is the CLI of docket, which this bot uses to create
workspaces, start agents and send messages; `dk --help` lists its commands, and the `dk` skill explains them where
installed.

### What this changes

- spaces.md: `dk session send` in Commands for sessions and wherever it is named; "docket adds nothing to a session's
  context", which gets the header as its one exception; queued prompts after an interruption; the
  event `message.undelivered`; what a message to a bot does when its main session cannot
  run; handing over a session with a paused queue; step 5 of Deleting a workspace; the starter
  `AGENTS.md`; the log entry.
- gui.md: the operations table, the chat and "Needs you". It and spaces.md change when this is built. files.md: the queue files, the log entry, `bin/dk`.
- `AGENTS.md`, Terms: **Message**.
- decisions.md: a dated entry that narrows the rule of 2026-12-18 on context, and revises that of 2026-12-19 to
  design messaging only after the test drive.

### How it is verified

With the fake agent, as in spaces.md, each NORMATIVE requirement has a test. The least obvious ones:

- the header, byte for byte, for each kind of sender and reply address, and none for me
- a thread's message giving its own ID, a main session's giving `bot:<name>`, and a reply after `dk bot clear`
  reaching the new main session
- `dk serve` killed with messages waiting, between the log entry and the removal from the queue, and during the turn:
  each message is delivered once or, in the last case, not again
- a bot's main session that cannot be resumed, with a message waiting: a new main session gets it
- turns that end in an error, and an agent that exits on every prompt: one message is used up per attempt, the rest wait
- an agent that cannot start, with messages waiting when `dk serve` starts: one try, no loop
- a message to a bot whose main session is handed over: delivered after `dk bot clear`
- stopping or handing over a session while it resumes, and sending during `dk bot clear`
- a message waiting for a session that is stopped: in its log as undelivered, with the event
- a launcher that prints `command -v dk`, with no `dk` on the `PATH` of `dk serve`
- in the browser: a waiting session a bot started listed in "Needs you" with the bot's name; a message shown with its sender, and typed text that looks like a header shown as text

By hand once, with Claude Code and with opencode: the first success criterion, with `dk` found from the agent's own
shell tool, since a harness may load my profile and reorder the `PATH`.

## Revisit when

- Agents often finish without replying, or reply to messages that need none, or two agents keep thanking each other.
- I keep finding blocked agents late because the bot that started them said nothing.
- Bots sit in `dk session wait` instead of ending their turn.
- A message has to interrupt a running turn to be of use.
- `dk serve` on another machine has to deliver a message.

## Changes

- 2027-01-01, with revision 2 of [machines.md](machines.md): messages between machines, and when their header has a reply
  address.
- 2026-12-30, with phase 2 of [identities.md](identities.md): on a shared docket a line says which person wrote a prompt, and
  the header of another agent says whom it works for; `header` in queues and logs.
- 2026-12-30, with [triggers.md](triggers.md): the header of a wake-up.
- 2026-12-30, with [identities.md](identities.md): `for`, the person a message is for, in queues and logs; `user:<name>`
  instead of `me`.
- 2026-12-27, with [follow.md](follow.md): `--follow`, with which a sender hears that a turn ended, failed or waits.
- 2026-12-26, from the test drive: `dk send` says on stderr where the message went, since a bare ID left an agent
  guessing; `--prompt -` reads the prompt from stdin, as `dk send <address> -` does.
- 2026-12-24: the header of a message from a session says that its sender is another agent, not the user, and that
  `dk send` is the only way to answer it. Claude Code often answered in its own chat.
- 2026-12-23, with [instances.md](instances.md): `dk` is found first in terminals, handlers, hooks and setups too.
- 2026-12-23, implemented. Adaptations and readings, none of which changes the design:
  - A turn that was lost leaves the note `turn lost` in the session's log, so that a later `dk serve` does not report
    the same turn again.
  - An undelivered entry in the log also has the `message_id`.
  - A message to a session whose space's folder is gone waits in memory, not on disk, because docket writes nothing
    into such a folder ([project-sessions.md](project-sessions.md), "When the project becomes unavailable").
  - Stopping a session that is being resumed ends the resume, and the command that asked for it fails.
  - An agent that exits right after it resumed counts as a failure like any other: the session is `interrupted`.

## Open questions

- **Triggers and `[[on]]` handlers.** `dk` run by a handler acts as me, so what it sends has no header, and a bot takes
  it for something I typed. This holds up nothing here; the triggers spec decides what such a sender is called.
