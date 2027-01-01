# Group chats: several bots working on something together

Status: Implemented
Date: 2027-01-01

A group is a chat of mine with several bots. I say what I want, the bots exchange messages and split up the work, and each
starts its own agents as it does today. Only a mention wakes a bot. It builds on [messages.md](messages.md),
[spaces.md](spaces.md), [identities.md](identities.md) and [machines.md](machines.md), and changes the parts listed under
"What this changes".

## Background

Work that touches two projects needs two bots. Today I carry messages between their chats, or the bots send each other
messages with `dk send`, and then nobody sees the whole exchange: each message is in the chat of the bot that got it.

[open-questions.md](../open-questions.md), 11, has the directions of 2026-12-23: a session per bot and group, and bots that
wake each other with `@name`. messages.md left room for an address `group:<name>`, which records a message rather than
running it as a prompt.

[cookout](https://github.com/mattpocock/cookout) (read at `a8dd1bc`, 2027-01-01), a board where people and agents share
channels and threads, has answers to the questions that were open. What this takes from it, and what not, is under
"Reasoning".

## Fit with the vision

- **Goals it serves:** "I spend most of my day talking to bots", and "A bot can take work from a request … to a PR without
  me", for work that needs more than one bot.
- **Non-goals it comes near:**
  - *Structured coordination between agents.* A group has messages and nothing else: no tasks, claims, states or threads.
  - *Built-in behaviour.* Who leads, how work is split and when a bot should mention another is for the bots' roles and
    the skill.
- **Guardrails it bends:** 10, "docket stays out of conversations". A bot that is woken gets what was said in the group
  since it last looked, under a header. That is decided with this spec.
- **Order:** the vision does not name group chats, and bots that wake on their own (phase 1 of
  [triggers.md](triggers.md)) are under "Now" and not built. I chose to build groups first.

## Goals and non-goals

Goals:

- One place where I coordinate several bots and read everything they say to each other.
- I decide who is woken by whom I mention. A message that mentions nobody costs nothing.
- A bot that is woken knows what was said meanwhile.
- Bots delegate from a group with what there is: workspaces, sessions, `--follow`.
- There is one way to wake a bot. A group uses the queues and sessions of messages.md.

Non-goals:

- **Threads in a group.** Another subject is another group.
- **A lead bot**, or bots that wake without being mentioned.
- **A limit in docket on bots that keep waking each other.** The skill says when to mention, and I can close the group.
- Read receipts, reactions, reminders and an inbox.
- Agents of workspaces as members. They report to the bot that started them.
- Members on other machines, for now. See "Other machines".

## Success criteria

- I write `@backend @frontend move to the new API` in a group. Both wake. `backend` starts an agent in a workspace, hears
  back from it in its session for the group, and posts `@frontend the endpoint is ready`. `frontend` wakes and starts its
  own agent. I typed one message.
- I write something without a mention. No model runs. The next bot that is mentioned takes it into account.
- Two bots that were both asked the same thing do not both answer it: the second sees the first one's answer before its own
  is posted.
- What a bot discussed with me in its main chat is not in the group, and the group is not in its main chat.
- `dk serve` is killed after I sent a message and before the bot woke. After it starts again, the bot is woken once.

## Reasoning

- **A group is one conversation, as a thread of cookout is.** cookout has channels with threads because a board lasts and
  holds many subjects. Here each subject can have its own group, and each bot's session then holds only that subject.
- **Everything is recorded, only a mention wakes.** This is cookout's rule too. Every other rule costs a turn per bot
  and message, and several bots answer at once.
- **The same rule for me as for bots**, except `@all`. cookout's `@here` is likewise plain text when an agent writes it: one
  bot should not be able to set off all others.
- **A bot gets everything since it last looked, not only the message that mentions it.** cookout gives the agent the mention,
  and its skill tells it to read the rest. docket knows what the bot has seen, so it can save that step, and what I wrote
  without a mention does not get lost.
- **The text is made when the turn starts, not when the mention is sent.** A bot that was busy while it was mentioned three
  times wakes once and sees the newest state, not three old ones.
- **A bot cannot post past what it has not seen.** From cookout (`thread_moved`). Two bots asked at once both start to
  write; the one that is later gets the other's answer first and can decide to say nothing.
- **A bot posts with `dk send`; its own chat stays its own.** So its work and thinking stay out of the group, as decided on
  2026-12-24: docket forwards no answers.
- **A fresh session, not a copy of the main one.** It keeps the bot on the subject and works with every harness. What the
  group needs from my chat with a bot, I say, or I point the bot to it: `dk session read`.
- **A group is a folder**, like a bot, so that its members are a file I can write and version.

## Alternatives considered

- **The bot's main session takes part.** Nothing new to start, but all groups and my own talk with the bot would share one
  context, and a group's message would wait behind whatever I am doing there.
- **Threads, or channels with threads.** See Reasoning. It can be added if groups turn out to hold several subjects.
- **Every message wakes every bot**, or a lead bot that wakes for what mentions nobody. Settled: nobody, for now. A
  lead is one setting more in `group.toml` if it is missed.
- **A group without docket**: bots that send each message to all others with `dk send`. It works today, costs a turn per
  bot and message, and nobody has the whole conversation.
- **Running a cookout board beside docket.** It is made for agents in many places that join by themselves. docket
  already has the sessions, the queues and the people, and would get a second way to wake bots.

## Design

### Terms

- **Group**: a chat with a name and members, addressed as `group:<name>`.
- **Member**: a bot listed in the group. The people of the docket are in every group.
- **Entry**: one message in the group, with a number that counts up from 1.
- **Mention**: `@<name>` in an entry, naming a member or a person, or `@all`.
- **Group session**: a member's session for one group.

### A group (NORMATIVE)

```toml
# <groups_dir>/new-api/group.toml        groups_dir defaults to ~/.docket/groups
members = ["backend", "frontend"]        # names of bots on this machine
closed = false                           # default
```

- A group is a folder in `groups_dir` with a `group.toml`, and the folder's name is its name, which follows the rule for bot
  names. There is no list of groups elsewhere.
- `group.toml` is read on every use. A member that is no bot on this machine is shown as unavailable; the rest works.
- The entries are in `.docket/chat.jsonl` in that folder, and are only added to.

### Commands (NORMATIVE)

```
dk group new <name> <bot>...             # a bot that runs it becomes a member too
dk group ls [--all]                      # name, members, last entry; --all: closed ones too
dk group show <name>                     # members, each with its session and what it is doing
dk group read <name> [--since <n>]       # the entries
dk group wakes <name> <text>              # whom a text would wake and tell; posts nothing
dk group add <name> <bot>...
dk group drop <name> <bot>...            # no longer a member; ends its group session
dk group close <name>                    # ends its group sessions; takes no entries until reopened
dk group reopen <name>
dk group rm <name>                       # deletes the folder
dk send group:<name> <text>|-            # posts an entry
```

- Bots may run all of them, creating a group included: they have `dk`, and what I can do with it, they can.
- `dk send` prints the entry's number, and on stderr who was woken: `posted to group:new-api as 12; woke backend`, or
  `; woke nobody`. A mention that names nobody in the group is pointed out there too.
- To a group, `--reply-to` and `--follow` are refused, and a group is refused as a `--reply-to` address.
- People and sessions of members may post. Any other session is refused: `bot:po is not in group new-api`, or, for a session
  in a workspace, `only people and members post in a group; report to who asked you`. This is a guard against
  mistakes, not protection.
- `rm` and `close` on a group somebody else created take `--theirs` on a shared docket, as in identities.md.

### Mentions (NORMATIVE)

- `@<name>` counts at the start of the text or after a character that is not a letter, digit or one of `@ . / _ -`, and when
  the name is a whole one. Nothing in a code block or between backticks counts.
- A member's name wakes that bot. Mentioning oneself does nothing.
- A person's name notifies that person as `dk notify --to <name>` does, with the group and the start of the text. `@user:<name>`
  names the person when a member has the same name.
- `@all` from a person wakes every member. From a bot it is plain text, and `dk send` says so.
- An entry that mentions nobody wakes and notifies nobody.

### Waking a member (NORMATIVE)

- An entry is written to the group before anything else happens. Then, for each member it wakes, a **wake** is put into the
  queue of that member's group session. It is a message as in messages.md, delivered in a turn of its own.
- **A group session** is an ordinary session in the bot's folder, started at the first mention, with `started_by` the bot and
  `group` in its record. It starts with the bot's role and memory, as `dk session new bot:<name>` does. One in `ended`,
  `error` or `handed_over` counts as none, and the next mention starts another.
- **At most one wake waits** for a group session. A mention while one waits adds none.
- **Its text is made when its turn starts**: the header and every entry after the last one the session has seen, without what
  that session wrote itself. The session has then seen them. When no mention is left that
  the bot has not seen, the wake is dropped.
- A new group session has seen nothing. It gets the latest entries, at most 50 and 20,000 characters, with a line that says
  how many came before and that `dk group read` has them. The same limit holds for a member that missed a lot.
- A wake is for the person whom the newest entry that mentions the bot is for.
- The queue file has the wake without its text; the session's log has the prompt as the agent got it.
- **After a crash.** When `dk serve` starts, it puts back a wake for each mention that a member has neither seen nor has a wake
  for. Mentions in entries it has seen are never repeated.
- A bot that is unavailable keeps its wake until it can run, as messages.md has it for a bot that cannot run.

### What a bot gets (NORMATIVE)

```
[docket: you were mentioned in group new-api, with bot:frontend and felix, a user. They do not see this chat: the only way to write to them is to run dk send group:new-api "<text>". Only @<name> in it wakes a bot.]

#11 felix (user), 2027-01-01 14:02
The old endpoint has to stay until Friday.

#12 bot:frontend, 2027-01-01 14:05
@backend which version has the new endpoint?
```

- Everything after the header's line is what was said in the group, and a line that says how much was left out. Control characters other than line breaks and tabs are removed.
- Guidance: the wording is a first guess. messages.md found that agents often answer in their own chat, and that small
  changes of the header matter. Try this one in the same way, with Claude Code and opencode.

### Posting past something new (NORMATIVE)

- When a group session posts and there are entries by others it has not seen, nothing is posted. The command exits 1 and prints
  them: `not posted: 2 new entries in group:new-api. Read them, and send again if it still holds`. The session has then seen
  them, so sending again posts, unless something newer came.
- A wake that waits for entries seen this way is dropped, as above.
- It does not hold for people, or for other sessions of a member.

### Delegating

Nothing new. A group session starts agents with `dk session new … --prompt … --follow`. The report and the notice come
back to the group session, since that is the sender. What the others need to know, the bot posts.

### Closing (NORMATIVE)

- `close` ends the group sessions as `dk session stop` does, and drops waiting wakes. So it is also how I stop bots that keep
  each other going. Agents they started elsewhere go on, and their reports to an ended session are undelivered, as
  messages.md has it.
- A closed group can be read. Posting fails: `group new-api is closed; dk group reopen new-api`.
- After `reopen`, a mention starts a new group session, which gets the latest entries.

### The page

- "Groups" in the sidebar, in its machine's section, below the bots. A row shows the name, a mark when there are entries I have
  not seen, and a spinner while a member works.
- The group opens in a tab: the entries with the sender's icon, and a message box that completes `@` with the members and
  says before I send who will be woken: `wakes backend`, or `wakes nobody`.
- Its header shows each member with what it is doing: working, waiting for an answer, failed. A click opens its group
  session, where I see its work and can talk to it alone.
- A request of a group session is in "Needs you" as any other, with the group's name.
- New, add, drop, close and delete are the operations above. Each `dk group` command is a request, as everywhere.

### Other machines

- A group belongs to its machine and its members are bots there. From the laptop I use one on `server` like everything else
  there: in its section, or as `dk --on server send group:new-api …`.
- `bot:po@laptop` as a member is refused for now: `members are bots on this machine`.

### Teaching agents

The `dk` skill gains a section on groups:

- Post what others need: a result, a question, a decision. Not that you are starting, and not thanks.
- Mention a bot only when it has to do or answer something. Every mention costs it a turn.
- Do the work in workspaces with agents of your own, and post the outcome.
- When your post is refused because of something new, read it first. Often there is nothing left to say.
- Mention a person only for what needs them.

### What this changes

- messages.md: the address `group:<name>`; a message whose text is made when its turn starts; its non-goal on group chats.
- spaces.md: `groups_dir`, `dk group`, `group` in a session's record. files.md: the group's folder.
- gui.md: the sidebar, the tab, the operations. The `dk` skill. identities.md: `--theirs`.
- `AGENTS.md`: the list of specs; Terms: **Group**, **Mention**.
- open-questions.md: 11 is settled.
- decisions.md: a dated entry, when this is accepted. It narrows "docket stays out of conversations" by the header and the
  entries a woken bot gets.

### Phases

1. **Groups in `dk`.** Everything but the page. Done when the first success criterion holds with two real bots.
2. **The page.** Done when I run a piece of work over two projects from a group.

### How it is verified

With the fake agent, a test for each NORMATIVE requirement. The least obvious cases:

- a member mentioned three times while its turn runs: one more turn, with all entries
- two members asked at once, and both post: the second is refused once, then posts
- a refused post that showed the entry of a waiting wake: the wake is dropped
- `dk serve` killed between writing the entry and the wake, and between the wake and its turn: woken once
- `@all` from a person and from a bot; `@name` in backticks, in an e-mail address and in `@name-two`; a bot and a person
  with the same name
- a member removed, and a group closed, while a wake waits and while its turn runs
- a group session that was stopped, or failed to start, and is mentioned again
- an entry whose text looks like a header or like another entry
- a group edited by hand into something invalid

By hand, with Claude Code and with opencode: the first and third success criteria.

## Revisit when

- Bots keep each other going, or I close groups to stop them. Then a limit in docket is worth a look.
- I keep forgetting to mention anyone. Then a lead bot is.
- A bot waits for another that failed, and nobody notices.
- One group holds several subjects at once.
- I often have to repeat in a group what I told a bot in its main chat.

## Changes

- 2027-01-01, phase 2 implemented. Adaptations and readings:
  - The page asks the core whom a text wakes, with `group_wakes`, so that it has no reading of mentions of its own. By guardrail 7
    that is a command too, `dk group wakes`.
  - `watch` has every group with its members, closed ones too. The sidebar folds the closed ones.
  - `dk group show` and the page name a group session in `error`, until another one takes over.
  - "Entries I have not seen" are kept in the browser, per group. What I wrote is never one.
  - What a bot posts is shown as Markdown, what a person wrote as it is. An entry says whom it woke.
  - A session for a group is named after it, `backend in new-api`, in the sidebar, its tab and "Needs you". ⌘K finds groups.
- 2027-01-01, accepted. Bots may create groups. Groups are built before triggers. Members stay bots of one machine for now.
- 2027-01-01, phase 1 implemented. Adaptations and readings:
  - Whether a member has to wake follows from the entries and from what it was shown, so nothing about it is kept twice. When a
    bot cannot run or its session does not start, the mention is tried again at the next mention and when `dk serve` starts.
  - A wake is dropped when no unseen mention is left, not only when nothing is new: a refused post can have shown the mention, and
    what came after it may mention nobody.
  - "Without the bot's own" means what the same session wrote. What the bot posted from its main session, or from an earlier
    session for the group, is shown with `(you)`, since the session does not know it.
  - A time has its date, since a bot may wake days later.
  - Ending a group session by hand while a wake waits means that the bot is not woken for it again. There is no event
    `message.undelivered` for a wake, because the entry is still in the group.
  - A group session that cannot be resumed is replaced at once, as a bot's main session is, and not only at the next mention.
  - `@bot:<name>` is a mention too, as the prompt names members that way, and capitals do not matter. A bot called `all` cannot be
    a member.
  - `drop`, `close` and `rm` run by a group session of the same group do not wait for it to end.
  - A person's message is written down with the person on every docket, not only on a shared one, as `felix (user)`.
  - The header was not tried with real agents yet. That is part of the first success criterion, by hand.

## Open questions

1. **Bots of several machines in one group.** Left out for now. It would need the links to carry wakes and the entries
   before them, which is best decided once messages between machines are settled.
