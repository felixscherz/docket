# Identities: several people on one docket

Status: Accepted; phases 1 and 2 are implemented, except what waits for phases 2 and 3 of machines.md (see Phases and Changes)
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
- Everybody has a name, also on a docket with one person, where nothing has to be set up for it.

Non-goals:

- **Protecting the people on a server from each other.** They share one account there; see Trust.
- **Roles and permissions, and teams within a server.** "Left for later" says how they would fit.
- **Tokens of each person's own.** The server has its own logins; "Bringing your own tokens" has the options for later.
- **Passwords, accounts or keys of docket's own.** `ssh` says who somebody is.
- One identity across all servers. A person has a name on each server.
- Presence, comments, assigning work to somebody.

## Success criteria

- Anna and I link our laptops to `server`. Each of us creates a workspace of `docket` there, sees the other's, and can
  tell them apart at a glance.
- Anna asks the shared bot `po` for a fix. `po` starts an agent in a new workspace, and the agent asks for permission.
  It is in Anna's "Needs you", not in mine.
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
- **Nobody is `me`.** `me` says who somebody is only while there is one person, and keeping it beside names would give
  every record and check two forms. So the word goes, on a docket with one person too.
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
- **Owner**: the person whose docket it is. Every docket has one.
- **Person**: the owner, or somebody listed in the docket's configuration. A docket with people besides its owner is
  **shared**.
- **By**: the identity that did something. It is `started_by` and `created_by`, as today.
- **For**: the person something is done for, or nobody.

### Setting up (NORMATIVE)

```toml
# ~/.config/docket/config.toml on the server
[machine]
owner = "felix"                           # default: the account's user name, made a valid name

[people.felix]                            # the owner needs an entry only for settings
git = "Felix Example <felix@example.com>"

[people.anna]
name = "Anna"                             # shown in the page; default: the key
git = "Anna Example <anna@example.com>"   # author and committer of Anna's work
```

```
dk person add <name> [--key <file|->] [--git <author>]
dk person ls                          # name, git, linked machines
dk person rm <name>
dk person owner [<name>]              # show or set the owner's name
```

- A person's name follows the rule for bot names. `all` and `nobody` are reserved.
- The owner is who a `dk` in the account itself is, outside a session or terminal, and whose a link without a person is. The
  owner cannot be removed. Another name for the owner holds from then on; records keep the old one.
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
- An unknown person is refused: `no person anna on server`. Without `--as` the link belongs to the owner.
- The first line also has `you`, the name of the person a docket takes the other side for, and `shared`, whether it is shared.
  `dk machine ls` shows it: `server  connected  as anna`. Unknown fields in that line are ignored.
- Everything asked over the link is for that person, whatever the request says. A person becomes `user:<person>`; a bot stays
  `bot:<name>@<machine>`.
- Two laptops may have the same name. On a shared docket a machine's name belongs to the first instance that linked with
  it. Another is refused: `laptop is the name of another machine here; rename this one with dk machine name`.
  `dk machine rm laptop` on the server frees the name.

### By and for (NORMATIVE)

- `started_by`, `created_by`, `from` and the caller in a request are `user:<name>` where they were `me`, on every docket. A
  request that names no caller is the owner's.
- `me` is gone, without a way over: a record that has it is by nobody docket knows, and a handler with
  `started_by = "me"` is refused as a mistake in the configuration that names the owner.
- Sessions, workspaces, messages, prompts and events also have `for`, a person's name or `null`. It is set by docket, never by
  the caller, and is the first of these that applies:
  1. a person asks: that person
  2. a session asks, by `DOCKET_SESSION`: whom its running turn is for, else its last one, else whom the session is for
  3. a terminal, setup or hook asks: whom it was started for
  4. docket or a handler asks: `null`
- A turn is for whom its prompt or message is for. A notice of [follow.md](follow.md) is for whom the message was that it
  follows.
- A session's `for` is who it was started for and does not change. What a session waits on is for whom its running turn is.
  So when Ben goes on with Anna's session, its questions go to Ben.
- `null`, and a person who was removed, mean **everyone**: nothing that waits can be seen by nobody.
- Terminals get `DOCKET_STARTED_BY` as sessions do, so that `dk` in Anna's terminal is Anna.
- `--for <person>` filters `dk ws ls` and `dk session ls`, which gain a column `for`.

### What an agent is told (NORMATIVE)

On a shared docket:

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
- For events of a shared machine, a laptop runs its handlers only when `for` is me there or `null`.
- A handler names people as it names bots: `started_by = "user:felix"`, or a list, `["user:felix", "user:fscherz"]`, for
  somebody with other names on other machines. The handlers that docket writes at first name the owner, so a session a bot
  started for me is in "Needs you" and does not notify me, as before.

### Whose workspace

- NORMATIVE. On a shared docket, a workspace or session that is for somebody else shows their name in the page. A machine's
  section has a
  switch, "Mine" or "Everyone's", that starts at "Everyone's" and is remembered.
- NORMATIVE. `dk ws rm` and `dk session stop` on something that is for another person fail unless `--theirs` is given:
  `fix-login is anna's; --theirs deletes it anyway`. The page asks first and names the person.
- Everything else is open to all: reading, prompting, opening a terminal.

### Your laptop (NORMATIVE)

- `allow` gains `none`: the other machine can open nothing here, and messages from it are refused.
- When `allow` is not set, it is `none` for a machine that says it is `shared`, and `full` for any other. So my own machines
  stay as machines.md has them. `dk machine add` says which it is.
- With `full` or `see` on a shared machine, `dk machine ls` says `everyone on server can run commands here`, or `… can read
  sessions here`.
- With `none`, a bot on my laptop that writes to the server cannot get a reply. The header says so, as messages.md has it
  for a sender that takes no messages, and `--follow` is refused.

### Commits and logins (NORMATIVE)

- Launchers, terminals and setups of what is for a person get `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` and
  `GIT_COMMITTER_EMAIL` from `git`. The space's own `env` wins over them. Without `git`, nothing is set.
- They are set when a process starts, from whom the session is for. They do not change when somebody else goes on with it.
- A bot's own sessions do not get them, since they serve everyone.
- Pushes, pull requests and model usage are the server account's. Guidance: give it a login of the team's, limited to the
  team's repositories, not one person's.

### Trust

What holds: only people with a key get in; a link cannot claim to be another person; nobody on the server reaches a laptop
that has `none`.

What does not: on the server, everyone can read every session and file, and an agent or terminal can run `dk` as anyone. "By"
and "for" there are a record among people who trust each other, not evidence.

### Bringing your own tokens

Not part of this spec; the options for later. With them, Anna's pull requests are opened by Anna, and model usage is counted
per person.

| | Option | Who can use the token | With the laptop closed | Cost |
|---|---|---|---|---|
| A | **A file per person on the server**, `env_file` in `[people.anna]`, given to what is for Anna | everyone on the server can read it | works | small |
| B | **From the laptop, kept in memory.** The laptop sends it over the link; `dk serve` gives it to what it starts for Anna | the same while something runs with it, but it is on no disk and in no backup | works, until `dk serve` restarts | small to medium |
| C | **Stays on the laptop.** `git` and `gh` on the server ask Anna's laptop over the link, which does the request or gives a token for a short time | others only while the laptop is linked, and the laptop can ask first | no push, no pull request | medium; not for model logins, which are needed all the time |
| D | **A proxy on the server in an account of its own**, which adds the token to requests to the forge or the model | everyone can use it through the proxy, nobody can read or take it | works | medium to large, and root once to set it up |
| E | **An account per person on the server.** `dk serve` starts what is for Anna as Anna, whose files are Anna's | only Anna | works | large: rights to switch accounts, shared repositories, and only Anna may prompt or open a terminal in Anna's sessions |

- A to D keep the shared account and the trust in each other. They differ in how a token can leak, not in what a
  colleague could do with it on the server. E is the only one that keeps people apart, and changes what this spec is built on.
- A container per person does not do what E does as long as the shared account starts the containers.
- In all of them a shared bot's own sessions use the server's login, since they serve everyone.
- **When it is wanted, A first**, with a token that reaches only the team's repositories and expires. It fits the trust there
  is, adds one setting and rules out none of the others. D when a token must not leak through an agent, E when people must
  not be able to act as each other.

### Left for later, and where it fits

| Later | Where it fits | When it is worth it |
|---|---|---|
| **Roles** | `role` on a person, checked where a link's request arrives. `viewer`, who can only read, is the first that would be a real limit | somebody should look but not touch |
| **Teams** | `[teams.<name>]` with people, `team:<name>` as an identity, and allowed in `for` where `null` now means everyone | two teams share a server, or everyone is told too much |
| **Limits between people** | an account or a container per person or workspace ([open-questions.md](../open-questions.md), 1) | not everyone on the server may see everything |
| **Tokens per person** | "Bringing your own tokens" | pull requests or model usage must be a person's own |
| **A bot's own credentials** | as for a person, in `bot.toml` | a bot should open pull requests as itself |
| **Presence** | the links and attached chats already say who is there | two people type into one session |

### What this changes

- machines.md: "Other people" is no longer a non-goal; `allow` and its default; `__link --as`; `you` and `shared` in the
  first line;
  "`me` stays `me`";
  names of machines; which events reach handlers.
- spaces.md: `me` everywhere, and names in handlers; `owner`, `[people]`, `dk person`, "Who calls `dk`", `for` in records
  and events, "Any caller may delete any workspace",
  the environment of launchers and terminals, `dk notify --to`.
- messages.md: the header for people; `for` in queues and logs. follow.md: whom a notice is for.
- gui.md, app.md: "Needs you", the names, the switch, notifications.
- `AGENTS.md`, Terms: **Identity**, **Person**, **For**. The `dk` skill: whom work is for, and `--theirs`.
- open-questions.md, 7: settled as a team that trusts each other on a shared machine.
- decisions.md: a dated entry. The rule that what I type reaches the agent as typed gets its second exception.

### Phases

1. **People.** `me` replaced by the owner's name, `[people]`, `dk person`, links that belong to a person, `by` and `for`,
   names in the page, `allow = "none"` and
   its default. Needs phase 1 of machines.md, and comes before its phase 2, which opens the way back to laptops.
2. **For you.** The header for people, "Needs you", `dk notify --to`, `--theirs`, notifications. The last needs phase 3 of
   machines.md.
3. **Commits.** `git`.

A team can start after 1 and 2. 3 needs only 1.

### How it is verified

As in machines.md, with two daemons as laptops linked to a third by `link = ["…/dk", "__link", "--as", "anna"]`. One test
runs the printed `authorized_keys` line against a real `sshd` where there is one. The least obvious cases:

- a request over Anna's link that claims to be from `user:felix`, or names a session as its own that is for me
- Anna and I write to one bot in turn, and each message starts an agent: each agent is for the right person, also when
  the bot gets both reports later and in the other order
- `dk serve` restarted with messages of two people waiting
- `dk person rm` while a turn of theirs runs and waits: it is then everyone's
- a docket with records by `me`: it starts, shows them, and names each handler that has to change
- two laptops with the same name, and one of them away with messages waiting for it
- a laptop without `allow` set, linked to a machine that becomes shared while linked: the way back closes at once
- a docket with only its owner: no headers, names, switch or `for` in its page, and nothing to set up
- a prompt `/compact` from somebody else

## Revisit when

- Somebody joins who should not be able to do everything.
- A server's update locks people out because their laptops have another link version. machines.md refuses such a link, which
  is fine for one person and a nuisance for a team.
- People keep answering each other's requests, or requests for everyone are answered by nobody.
- A bot mixes up the people it talks to.

## Changes

- 2027-01-01, with [groups.md](groups.md): `--theirs` for `dk group close` and `dk group rm`. Everybody is in every group.
- 2026-12-30, phase 1 implemented. Adaptations and readings:
  - `DOCKET_FOR` in terminals, setups, hooks and handlers has whom they work for, empty for nobody. Sessions do not have it:
    whom their work is for changes with every turn, so docket looks it up by `DOCKET_SESSION`.
  - What a handler or a setup does is by the docket's owner or by who started it, as before, and only its "for" is new.
  - A hook runs for whom its workspace or bot is, whoever deletes it.
  - Prompts typed in an attached client are logged with `from` and `for` too, since the page has to show who spoke.
  - A configuration with `started_by = "me"` stays usable, or one old handler would stop everything. That handler does not
    run; `dk serve` and a banner in the page name it, with what to write. In a `docket.toml` or `bot.toml` it is an error,
    as any other mistake there.
  - A link ends with a line from the machine that was dialled that says whether it takes the other, which a name that is
    taken needs. That changes the link version to 2.
  - A link is also ended, and dialled again at once, when the owner's name or whether the docket is shared changes. That is
    how a laptop learns of it, and how the way back closes.
  - The way back to a laptop is closed to everyone until phase 2 of machines.md, whatever `allow` says. `allow = "none"` and
    its default are in place for it, and with them the reason that the other machine gets. `--allow`, and
    `everyone on server can run commands here` in `dk machine ls`, come with that phase. `dk machine add` says when a
    machine is shared.
  - Names of machines are recorded on every docket, but refused only on a shared one, where they can belong to somebody else.
  - A person on another machine is `user:anna@server` in what `dk` prints, as a bot is, since the name is one on that server.
    The page shows the name alone, and "you" for me.
  - "Mine" also has what is for nobody or for a person who was removed, a bot's main session, and a workspace of
    somebody else while a session in it is mine.
  - `git` and `--git` come with phase 3.
- 2026-12-30, before phase 1 was merged, requested by me: only names. Handlers name people in `started_by`, one or a list, instead
  of `mine = true`, and `dk` has no `--mine`, which `--for` does with a name. Somebody with different names on
  different machines lists each. `dk person owner <name>` changes the name in the handlers of the user configuration too, so
  that notifications do not stop. The switch in the page keeps its words.
- 2026-12-30, phase 2 implemented. Adaptations and readings:
  - A log entry and a queued message have `header`, which says that the first line of the text is docket's. The page used to
    tell it by the sender, which no longer works, since a person's text has a line or not. Chats from before show the
    line as text.
  - A command that starts with `/` goes without the line also with `--reply-to`; the reply address is then only in the log.
  - With `--reply-to` in one's own session, the header stays that of messages.md, `message from the user`.
  - Snapshots have `for` in a session's `request`: whom its running turn is for. "Needs you" and the office go by it.
  - `--theirs` compares with whom the caller works for, so a bot that Anna asked can end what is Anna's. What is for somebody
    who was removed needs it no longer.
  - The log has `by` beside the answer to a request.
  - The link version is 3, since an older docket would ignore `--to` and `--theirs` without a word.
  - The wording of the line was not tried with Claude Code and opencode yet, since the tests never call a model. That is still
    to do.
  - Handlers on a laptop for events of a shared machine wait for phase 3 of machines.md, which brings those events there; and
    the header that says that nothing on a laptop can be answered is, until its phase 2, the one that messages from another
    machine have now.

## Open questions

None. Settled on 2026-12-30: the server uses a login of the team's and nobody's own tokens, and the people on a shared server trust each other with everything there, and share its account.
