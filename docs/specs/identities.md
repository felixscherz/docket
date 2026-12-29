# Identities: several people on one docket

Status: Draft
Date: 2026-12-29

A team shares one `dk serve` on a remote machine. Everyone works on the same projects, in workspaces of their own, and
docket knows who each of them is. It builds on [machines.md](machines.md), [spaces.md](spaces.md) and
[messages.md](messages.md), and changes the parts listed under "What this changes".

## Background

docket knows two kinds of caller today: `me` and `bot:<name>`. That is enough while every machine is mine.
[machines.md](machines.md) lets several laptops link to one server, and nothing in it stops those laptops from belonging
to different people. Then:

- Everybody is `me`. Nobody can tell who started a session, or who a shared bot is talking to.
- "Needs you" and notifications show everyone everything.
- `allow = "full"`, right between my own machines, lets everyone on the server run commands on my laptop.
- Everybody's commits and pull requests come from the server's account.

[vision.md](../vision.md) has the team under "Later": "colleagues on shared machines, seeing and talking to the same
bots". This is the smallest step that makes that work.

## Goals and non-goals

Goals:

- Everything on a shared server says who it is by and whom it is for.
- What needs a person reaches that person, also when a bot started the work for them.
- A shared bot knows which person speaks to it.
- Nobody's laptop is open to the others on the server unless its owner says so.
- Commits carry the name of the person the work is for.
- A docket without other people works and looks as it does today, with nothing to set up.

Non-goals:

- **Protecting the people on a server from each other.** They share one account there; see Trust.
- **Roles and permissions, and teams within a server.** "Left for later" says how they would fit.
- **Passwords, accounts or keys of docket's own.** `ssh` says who somebody is.
- One identity across all servers. A person has a name on each server.
- Presence, comments, assigning work to somebody.

## Success criteria

- Anna and I link our laptops to `server`. Each of us creates a workspace of `docket` there, sees the other's, and can
  tell them apart at a glance.
- Anna asks the shared bot `po` for a fix. `po` starts an agent in a new workspace, and the agent asks for permission.
  It is in Anna's "Needs you" and notifies Anna, not me.
- I write to `po` right after. It answers me as me, and does not take my message for Anna's.
- With both laptops linked, no command on `server` can read or run anything on either.
- The commit from Anna's workspace has Anna as its author.
- After `dk person rm anna`, Anna's laptop is cut off, and Anna's workspaces are still there.

## Reasoning

- **`ssh` already knows who it is.** Each person has a key. `authorized_keys` can tie a key to one command, so the
  server knows which person a link belongs to, and the laptop cannot claim to be somebody else. docket stores no secret.
- **Two questions, two answers: who did it, and for whom.** When a bot starts an agent for Anna, "by" is the bot, and that
  must stay. But it is Anna who has to answer the agent. "By" alone gives everyone a shared bot's requests; "for" alone
  hides that a bot did it.
- **"For" follows the conversation, not the bot.** A shared bot works for whoever wrote to it last, and the agents it
  starts in that turn work for the same person. docket sees every turn start, so nobody has to say it.
- **A person is an identity as a bot is**, `user:anna` beside `bot:po`. Records, events and handlers keep one form, and a
  team can later be a third kind.
- **The people of a server are the team.** A server used by one team needs no second list that says so.
- **Being on the list is the only permission.** Whoever can start an agent or open a terminal can do anything the
  server's account can. A finer rule would look like protection and be none.
- **Mistakes are worth a guard, though.** A bot that tidies up merged workspaces should not delete a colleague's by
  accident.

## Alternatives considered

- **An account and a `dk serve` per person on the server.** Real separation of files and credentials, and machines.md
  alone is enough for it. But nobody sees the others' work and no bot is shared, which is the point of the use case. It
  is the right choice for people who should not trust each other with everything.
- **An account per person and one shared `dk serve`**, which asks the socket who is calling. Agents and files would still
  belong to the account of `dk serve`, so it protects little more, and needs groups and file modes set up on every server.
- **The laptop says who it is.** Nothing to set up in `ssh`, but anyone could be anyone, by mistake too.
- **Logging in through GitHub or another provider.** Needs a port, a browser and tokens. It may come with a phone client.
- **Roles from the start** (owner, member, viewer). Only a viewer would be a real limit, and the use case has none.
- **A bot per person.** It works today and stays possible, but the team then has no bot in common.

## Design

### Terms

- **Identity**: who asks docket for something: a person, `user:<name>`, or a bot, `bot:<name>`.
- **Person**: somebody listed in a docket's configuration. A docket with people is **shared**.
- **By**: the identity that did something. It is `started_by` and `created_by`, as today.
- **For**: the person something is done for, or nobody.

### Setting up (NORMATIVE)

```toml
# ~/.config/docket/config.toml on the server
[people.felix]
me = true                              # who `me` is here

[people.anna]
name = "Anna"                          # shown in the page; default: the key
git = "Anna Example <anna@example.com>"   # author and committer of Anna's work
env_file = "~/people/anna.env"         # more variables, such as GH_TOKEN
```

```
dk person add <name> [--key <file|->] [--git <author>] [--me]
dk person ls                          # name, git, linked machines
dk person rm <name>
```

- A person's name follows the rule for bot names. `me`, `all` and `nobody` are reserved.
- Exactly one person has `me = true`. It is who `me` means here: a `dk` run in the server's account by hand, a link without
  a person, and every `me` in records from before there were people. The first `dk person add` therefore needs `--me`, and
  the last person to be removed is that one.
- `dk person add` with `--key` prints the line to add to `~/.ssh/authorized_keys`, and changes nothing in `~/.ssh`:

  ```
  command="/home/dk/.cargo/bin/dk __link --as anna",restrict ssh-ed25519 AAAA… anna@laptop
  ```

  It refuses a file that is not one public key, such as a private one. Several machines of one person are several lines.
- The other person then runs `dk machine add <account>@<server>` on their laptop, as for any machine.
- Changes apply without a restart of `dk serve`. Removing a person cuts their links at once and refuses new ones, whatever is
  still in `authorized_keys`. Their work and its records stay.
- `dk person` changes the docket it runs on, and is not taken over a link.

### Who is on a link (NORMATIVE)

- `dk __link --as <person>` tells the `dk serve` it joins which person the link belongs to. The command that the other end
  asked for is ignored by `sshd`, so machines.md's way of dialling works unchanged.
- An unknown person is refused: `no person anna on server`. Without `--as` the link belongs to the `me` person.
- The first line from a shared docket also has `you`, the name of the person it takes the other side for. `dk machine ls` shows
  it: `server  connected  as anna`. A field that a docket does not know in that line is ignored.
- Everything asked over the link is for that person, whatever the request says. `me` becomes `user:<person>`; a bot stays
  `bot:<name>@<machine>`.
- Two laptops may have the same name. On a shared docket a machine's name belongs to the first instance that linked with
  it. Another is refused: `laptop is the name of another machine here; rename this one with dk machine name`.
  `dk machine rm laptop` on the server frees the name.

### By and for (NORMATIVE)

On a shared docket:

- `started_by` and `created_by` are `user:<name>` where they were `me`. A `me` in an older record is read as the `me` person.
- Sessions, workspaces, messages, prompts and events also have `for`, a person's name or `null`. It is set by docket, never by
  the caller, and is the first of these that applies:
  1. a person asks, over a link or in the server's own account: that person
  2. a session asks, by `DOCKET_SESSION`: whom its running turn is for, else its last one, else whom the session is for
  3. a terminal, setup or hook asks: whom it was started for
  4. docket or a handler asks: `null`
- A turn is for whom its prompt or message is for. A notice of [follow.md](follow.md) is for whom the message was that it
  follows.
- A session's `for` is who it was started for and does not change. What a session waits on is for whom its running turn is.
  So when Ben goes on with Anna's session, its questions go to Ben.
- `null`, and a person who was removed, mean **everyone**: nothing that waits can be seen by nobody.
- Terminals get `DOCKET_STARTED_BY` as sessions do, so that `dk` in Anna's terminal is Anna.
- `--for <person>` and `--mine` filter `dk ws ls` and `dk session ls`, which gain a column `for`.

### What an agent is told (NORMATIVE)

- In a bot's sessions, every prompt and message from a person starts with a line, then a line break, then the text as given:
  `[docket: message from <name>, a user. To answer, reply in this chat.]`
- In other sessions only prompts from somebody other than the person the session is for have it. What I type in my own
  sessions still reaches the agent exactly as I typed it.
- With `--reply-to` the second sentence is `To reply: dk send <reply address> "<text>"`, as in messages.md.
- A text that starts with `/` goes without the line, because the harness would no longer see its command. The log and the
  page say who sent it all the same.
- The page takes who spoke from the core's data, as for messages, and shows the name above the text when it is not mine.
- The header of a message between sessions has `, working for <name>` after the sender when `for` is not `null`.

Guidance: the wording is a first guess. messages.md found that small differences change what an agent does, so try it as it
did, with Claude Code and opencode: two people take turns in one bot session, and the bot has to keep them apart.

### What needs you (NORMATIVE)

- "Needs you", its count and ⌘J have what waits for me or for everyone, on each machine as the person I am there. What waits
  for others is below, folded, as `For others (3)`. Anybody can open and answer it; the log records who did.
- `dk notify` tells the person the caller works for. `--to <person>` names another, `--to all` tells everyone.
- For events of a shared machine, a laptop runs its handlers only when `for` is me there or `null`. In a handler,
  `started_by = "me"` matches me as that machine knows me.

### Whose workspace

- NORMATIVE. In the page, a workspace or session that is for somebody else shows their name. A machine's section has a
  switch, "Mine" or "Everyone's", that starts at "Everyone's" and is remembered.
- NORMATIVE. `dk ws rm` and `dk session stop` on something that is for another person fail unless `--theirs` is given:
  `fix-login is anna's; --theirs deletes it anyway`. The page asks first and names the person.
- Everything else is open to all: reading, prompting, opening a terminal.

### Your laptop (NORMATIVE)

- `allow` gains `none`: the other machine can open nothing here, and messages from it are refused.
- When `allow` is not set, it is `none` for a machine whose first line has `you`, and `full` for any other. So my own machines
  stay as machines.md has them. `dk machine add` says which it is.
- With `full` or `see` on a shared machine, `dk machine ls` says `everyone on server can run commands here`, or `… can read
  sessions here`.
- With `none`, a bot on my laptop that writes to the server cannot get a reply. The header says so, as messages.md has it
  for a sender that takes no messages, and `--follow` is refused.

### Commits and credentials (NORMATIVE)

- Launchers, terminals and setups of what is for a person get `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` and
  `GIT_COMMITTER_EMAIL` from `git`, then the variables in `env_file`. The space's own `env` wins over both.
- They are set when a process starts, from whom the session is for. They do not change when somebody else goes on with it.
- A bot's own sessions get neither, since they serve everyone.
- A missing or unreadable `env_file` fails the start and names the file. docket never logs, prints or exports its values.
- Without `env_file`, pushes, pull requests and model usage are the server account's.

### Trust

What holds: only people with a key get in; a link cannot claim to be another person; nobody on the server reaches a laptop
that has `none`.

What does not: on the server, everyone can read every session and file, `env_file`s included, and an agent or terminal can
run `dk` as anyone. "By" and "for" there are a record among people who trust each other, not evidence. So a token in an
`env_file` should be one that the whole team may see, with as few rights as possible.

### Left for later, and where it fits

| Later | Where it fits | When it is worth it |
|---|---|---|
| **Roles** | `role` on a person, checked where a link's request arrives. `viewer`, who can only read, is the first that would be a real limit | somebody should look but not touch |
| **Teams** | `[teams.<name>]` with people, `team:<name>` as an identity, and allowed in `for` where `null` now means everyone | two teams share a server, or everyone is told too much |
| **Limits between people** | an account or a container per person or workspace ([open-questions.md](../open-questions.md), 1) | not everyone on the server may see everything |
| **A bot's own credentials** | `env_file` in `bot.toml` | a bot should open pull requests as itself |
| **Presence** | the links and attached chats already say who is there | two people type into one session |

### What this changes

- machines.md: "Other people" is no longer a non-goal; `allow` and its default; `__link --as`; `you` in the first line;
  names of machines; which events reach handlers.
- spaces.md: `[people]`, `dk person`, "Who calls `dk`", `for` in records and events, "Any caller may delete any workspace",
  the environment of launchers and terminals, `dk notify --to`.
- messages.md: the header for people; `for` in queues and logs. follow.md: whom a notice is for.
- gui.md, app.md: "Needs you", the names, the switch, notifications.
- `AGENTS.md`, Terms: **Identity**, **Person**, **For**. The `dk` skill: whom work is for, and `--theirs`.
- open-questions.md, 7: settled as a team that trusts each other on a shared machine.
- decisions.md: a dated entry. The rule that what I type reaches the agent as typed gets its second exception.

### Phases

1. **People.** `[people]`, `dk person`, links that belong to a person, `by` and `for`, names in the page, `allow = "none"` and
   its default. Needs phase 1 of machines.md, and comes before its phase 2, which opens the way back to laptops.
2. **For you.** The header for people, "Needs you", `dk notify --to`, `--theirs`, notifications. The last needs phase 3 of
   machines.md.
3. **Commits.** `git` and `env_file`.

A team can start after 1 and 2. 3 needs only 1.

### How it is verified

As in machines.md, with two daemons as laptops linked to a third by `link = ["…/dk", "__link", "--as", "anna"]`. One test
runs the printed `authorized_keys` line against a real `sshd` where there is one. The least obvious cases:

- a request over Anna's link that claims to be from `user:felix`, or names a session as its own that is for me
- Anna and I write to one bot in turn, and each message starts an agent: each agent is for the right person, also when
  the bot gets both reports later and in the other order
- `dk serve` restarted with messages of two people waiting
- `dk person rm` while a turn of theirs runs and waits: it is then everyone's
- a docket with records by `me` that gets its first person
- two laptops with the same name, and one of them away with messages waiting for it
- a laptop without `allow` set, linked to a machine that becomes shared while linked: the way back closes at once
- a docket without people: records, headers, page and `dk` output are as before, byte for byte
- a prompt `/compact` from somebody else

## Revisit when

- Somebody joins who should not be able to do everything.
- A server's update locks people out because their laptops have another link version. machines.md refuses such a link, which
  is fine for one person and a nuisance for a team.
- People keep answering each other's requests, or requests for everyone are answered by nobody.
- A bot mixes up the people it talks to.

## Open questions

1. **Do the people on a shared server trust each other with everything there?** The draft assumes so. If not, an account per
   person has to come first, and most of this builds on something else.
