# Machines: several dockets, one view

Status: Implemented (revision 2, see Changes)
Date: 2026-12-29

My docket links to the dockets on other machines. The app shows them together, `dk` reaches all of them, and bots see
work and send messages across them. It builds on [spaces.md](spaces.md), [gui.md](gui.md),
[messages.md](messages.md), [follow.md](follow.md) and [instances.md](instances.md), and changes the parts listed under
"What this changes".

## Background

Agents stop when my laptop closes. [vision.md](../vision.md) has several machines as what comes next, and
[open-questions.md](../open-questions.md), 2, leaves the topology open: a daemon per machine that clients connect to, or a
coordinator that knows them all.

Much of what is needed is there. A daemon owns its bots, projects and sessions; every client reaches it through one
socket, with one JSON request per connection; and the page sends those same requests. What is missing is a way for that
socket to reach further than one machine, and names that say which machine is meant.

## Goals and non-goals

Goals:

- I see the work on all my machines in one window, each machine with its bots and projects, and one "Needs you".
- Whatever I can do in the page or with `dk` here, I can do on a linked machine: chats, terminals, new workspaces.
- A bot on one machine gives a whole task to an agent on another, hears what becomes of it, and answers its questions.
- A machine that is away costs nothing: the rest works.
- No port is opened, and docket has no accounts or keys of its own.

Non-goals:

- **A coordinator, or syncing state between machines.** Each daemon owns what it has.
- **Moving a workspace, session or bot to another machine.** It lives where it was made.
- **Installing, updating or starting docket on another machine**, or setting up git and harness logins there.
- **Passing requests on.** A machine reaches the machines on its own list, not the ones behind them.
- **Moving unfinished work, running one step elsewhere, or one task on several machines.** A task runs where it was started.
- **Choosing a machine.** I tell a bot which one is for what, in its role. Tags may come later.
- **Reaching me away from my computer.** What a bot asks waits for me; a bot that needs more gets a tool for it, such as one
  for Slack.
- Other people: [identities.md](identities.md) adds them.
- A phone client. An always-on machine makes it more useful, but it needs a design of its own.

## Success criteria

- I start an agent on `server` from the app on my laptop, close the laptop for an hour, open it, and see what the agent
  did meanwhile, without reconnecting anything by hand.
- A bot on `server` gets a report of a bug on macOS. It starts an agent in a workspace on the Mac, which reproduces it, and
  ends its turn. The bot hears when the agent asks something or is done, also when the link was down at that moment. The
  Mac has nothing of `server` on its list.
- What a bot on `server` asks me while my laptop is closed is in "Needs you" when I open it.
- A session on `server` that waits for me is in "Needs you", and notifies me as one on the laptop does.
- With `server` switched off, everything on the laptop is as fast as before.

## Reasoning

- **A daemon per machine, linked directly.** It is what [protocol-brief.md](../research/protocol-brief.md) recommended.
  A coordinator would be one more thing to run, and nothing would work without it.
- **The daemons hold the links, not the clients.** The page, `dk` and every bot then reach all machines through the
  daemon they already talk to. If the app held them, bots would see nothing, and closing the app would cut the link.
- **A link is a command that speaks on stdio**, as a launcher is. With `ssh` that gives login, encryption and host
  keys as I have them set up, and no port to open. The same link works with `docker exec -i` or anything else that
  runs a command somewhere.
- **Every machine is treated the same: it can use those on its own list, and being on another's gives it nothing back.** One
  rule for laptops and servers, and no setting for what a machine may do. Who can run `dk` on `server` can do everything
  there already, so a link adds no power over the machine it dials. To let `server` use my laptop, I add the laptop
  on `server`, which needs `ssh` to it.
- **Hearing of an agent needs no way back.** The machine that started it dialled the link, and collects over it what the
  other one has to tell.
- **One way to wake a bot, and one to reach me.** A notice from another machine is the follow notice that
  [follow.md](follow.md) has, and arrives as the same message. What I see of another machine comes from the same
  `dk notify`, "Needs you" and handlers as here. Neither gets a second way for other machines.
- **Requests pass through unchanged.** A linked machine gets the request a local client would have sent. Chats,
  terminals and later operations work across machines without code of their own.
- **A name belongs to its machine**, not to a list of nicknames on each. `bot:po@laptop` then means the same everywhere,
  and an address can be passed on in a message.
- **Everything belongs to a machine, and nothing is merged by name.** `docket` on the laptop and `docket` on `server` are
  two projects, with their own clones, settings and workspaces, and either may have a workspace `fix-login`. So the
  machine is part of the name, in the page as in `dk`. Work is organized by machine first, then by project.
- **A request to a machine that is away fails, and says so.** One that runs hours later would be a surprise, and a sender
  that is told can choose what to do. Only notices wait, since nobody is there to hear that one failed.

## Alternatives considered

- **Only a setting in the app: a list of dockets to switch between.** Little to build, but one at a time, and bots
  gain nothing.
- **Forwarding the socket with `ssh -L` and `ssh -R`.** No protocol of our own, and `DOCKET_SOCKET` would work as it is.
  It does nothing for names or for notices that wait, which need the daemon anyway. A socket forwarded to
  `server` also stays behind after a lost connection and blocks the next one, unless its sshd is set up for it.
- **An HTTP or WebSocket port on each daemon**, over Tailscale or TLS. Needed for a phone some day. Until then it is
  tokens to manage and a port that starts agents.
- **AHP between machines.** It covers sessions and terminals of one host per connection, not projects, workspaces, bots
  or messages. It stays the plan for other clients; this is between dockets.
- **`dk` running `ssh server dk …` itself.** A bot can do that today. No view, no messages back, a new login each time.
- **One list of projects over all machines**, with projects of the same name as one entry. It follows the
  vision's overview by project more closely, but the same name does not make two projects the same, and what is where gets hard to see.

## Design

### Terms

- **Machine**: a daemon as others see it, with a name. Usually a computer; a container with its own `dk serve` counts.
- **Link**: the connection between two daemons. The one that starts it **dials**.
- **This machine**: the one whose daemon a client talks to.

### Setting up (NORMATIVE)

```toml
# ~/.config/docket/config.toml on the laptop
[machine]
name = "laptop"                       # default: the host name, made a valid name

[machines.server]
ssh = "felix@server"                  # anything ssh takes as a destination
dk = "/home/felix/.cargo/bin/dk"      # default: dk

[machines.box]
link = ["docker", "exec", "-i", "box", "dk", "__link"]    # instead of ssh and dk
```

```
dk machine ls                         # name, state, since when, build
dk machine add <destination> [--dk <path>]
dk machine rm <name>
dk machine name [<name>]              # show or set this machine's name
```

- A machine's name follows the rule for bot names. `all` is reserved.
- `dk machine add` runs `ssh` once in my terminal, so that I can accept a host key. Without `--dk` it tries `dk`,
  `~/.cargo/bin/dk` and `~/.local/bin/dk` there. It takes the name from the other machine and writes the entry. When there
  is no answer it writes nothing and says what failed.
- A `[machines.<name>]` whose machine gives another name is not linked: `<name> calls itself <other>`.
- Changes to these settings apply without a restart of `dk serve`.

### The link (NORMATIVE)

- `dk serve` dials every entry in `[machines]`. With `ssh` it runs
  `ssh -T -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 <ssh> <dk> __link`.
- `dk __link` connects to the `dk serve` of its machine and joins it to its own stdin and stdout. It does not start
  one: when none runs it fails with the usual message, which `dk machine ls` then shows.
- Each side first writes a line that starts with `docket-link ` and holds its name, an ID that is chosen once per
  instance, its link version, its build, and whether it is a development instance. What a shell prints before that line
  is skipped, up to 64 KB.
- After that the link carries many streams at once, opened by the one that dialled. One the other side opens is refused. Each
  stream is one connection as on the
  socket: a request line, then what the operation sends.
- A link is refused, with the reason in `dk machine ls`: to the machine itself; to one with this machine's
  name; between a development instance and an installed docket; and between two link versions:
  `server has link version 3, this docket 4; update docket on server`. The link version changes with every change to
  requests, replies or snapshots that an older docket would misread.
- A machine that dials again replaces its earlier link: after a laptop slept, the other side can still hold a dead one.
  Two machines may have each other on their lists; each then uses the link it dialled.
- A lost link is dialled again after 1 second, then after twice as long each time, up to 60. `dk machine ls` and the
  page show `connected`, `connecting`, or `away` with the reason.
- When a link is lost, a request on it fails with `lost the connection to <name>; the request may have run`.

### Naming what is on another machine (NORMATIVE)

- `--on <machine>` before any command that uses the daemon sends it to that machine:
  `dk --on server ws new fix-login --project docket`. It is not taken by `dk serve`, `dk machine`
  or `dk session open`, which needs a terminal there.
- The machine is part of the name of everything on it. The name of a project, workspace or bot, a session ID and an
  address may all end in `@<machine>`: `docket@server`, `fix-login@server`, `bot:po@server`, `0135967329f9@server`. A command
  that takes one goes to that machine without `--on`, and fails when its arguments name different machines.
  `@` with this machine's own name is the same as none.
- `--on all` works for `dk bot ls`, `dk project ls`, `dk ws ls`, `dk session ls` and `dk pr ls`, and adds the machine to each row.
  Machines that are away are named on stderr.
- A name without a machine means this machine, or the one in `--on`. `dk` never looks for it on the others, and says so
  when it finds nothing: `no workspace fix-login on laptop`.
- What `dk` prints about another machine has `@<machine>` on every name, ID and address, so that it can be used as printed.
- Nothing is taken from the current folder on another machine. A project has to be named, and a relative path is refused:
  `<path> is relative; name the path on <machine>`.
- When the machine is away: `<name> is away: <reason>`, exit 1. A machine nobody configured: `no machine <name>`. One that only
  dialled this one: `<name> is not among the machines of <this machine>; dk machine add on <this machine> adds it`.

In the protocol, a request may have `on` beside `ctx`. The daemon opens a stream on that link, sends the request without
`on`, and copies both ways.

### Who asks (NORMATIVE)

- The daemon that receives a request over a link sets the asking machine from the link, whatever the request says.
- Who is on a link, and what a person becomes, is in [identities.md](identities.md). A bot becomes `bot:<name>@<machine>`, in `started_by` and `created_by` too. A machine reads its own
  name in such an address as none.
- The machine that was dialled allows everything except stopping its daemon.
- The machine that dialled allows the other nothing.
- On a shared machine, `dk machine add` says that everyone there can now use the other machine, as the person who added it.

### Messages (NORMATIVE)

`dk send bot:po@server "…"` and `--prompt` work across machines as messages.md has it, with these differences:

- The header names the machine after the sender's session: `another agent, bot:po, session <id> on machine laptop, not from
  the user`. It gives the reply address `bot:po@laptop` when `laptop` is on the receiver's own list. Else it says that the
  sender cannot receive replies, and the sender hears through `--follow`.
- A message for a machine that is away is refused.
- `--reply-to` is refused across machines.

### Following across machines (NORMATIVE)

`--follow` works with `dk send`, `dk session new` and `dk bot start` on another machine as follow.md has it, with these
differences:

- The machine of the follower notes the follow before it sends the request: whom to tell, and for which person. It sends the
  follow's ID along. When the request fails, it forgets it.
- The machine where the turn runs keeps each notice until the follower's machine has taken it. That one asks for them over
  the link it dialled, as soon as it is up and for as long as it lasts. So a notice waits while the link is down, and
  survives a restart of either `dk serve`.
- A notice arrives once, also when the link ends before the other side heard that it was taken.
- A notice nobody here asked for is dropped and logged, so that a linked machine can reach no other session. One is cut to
  1000 characters, without control characters.
- The notice names the machine: `You follow session <id> in workspace <slug> of project <name> on machine <machine>. It …`. The
  command in it reads `dk session read <id>@<machine>`.
- When the session waits, the text is `waits on an answer, which only you were told. To see the question: dk session read
  <id>@<machine>. To answer it: dk session answer <id>@<machine> <answer>`. My laptop need not be linked to that machine, so the
  bot is who decides: it answers, or asks me.
- Each side keeps the last 1000 follows or notices of a machine. Giving a machine another name loses the notices on their way
  to it.

### Watching several machines (NORMATIVE)

- `watch` takes `machines: true`. The stream then also has `{"type": "machines", "machines": […]}`, at the start and
  whenever a state changes, and the snapshots and events of every machine in `[machines]`, each line with
  `"machine": "<name>"`. Lines about this machine have none. Without `machines`, `watch` is as before.
- The daemon keeps the last snapshot of each of them in `machines/<name>.json` in its state folder. While a machine is
  away it sends that one, with `"as_of"`, the time it was taken.
- For events of a linked machine, the daemon that dialled runs the handlers of its **user configuration**, with
  `machine` in the event. Handlers of projects and bots run only on their own machine.
  They run only when `for` is who I am there, or nobody. In `started_by`, a bot of this machine has no `@`. So a notification
  handler here notifies me of other machines too.
- Events that happen while a link is down are not sent later. What still waits for me is in the snapshot, also what
  `dk notify` said (gui.md, "Needs you").

### The page

```
┌─────────────────────────────┐
│ Needs you               2   │    from all machines
│ Office                      │
│ ▾ LAPTOP                    │    this machine first
│   Bots                   +  │
│     po                      │
│   Projects               +  │
│     docket                  │
│       machines-spec         │
│ ▾ SERVER ●                  │
│   Bots                   +  │
│     nightly                 │
│   Projects               +  │
│     docket                  │    another project than the laptop's
│       fix-flaky-ci          │
│ ▸ BOX ○ away, 14:02         │
└─────────────────────────────┘
```

- NORMATIVE. The sidebar has a section per machine, this one first and the others in the order of the configuration. Each has
  the machine's own bots and projects, as the sidebar shows them today. Nothing in one section is merged with another. With
  no `[machines]`, there are no sections and the page looks as it does today.
- NORMATIVE. A section's heading shows the machine's name and state and, for one that is away, the reason. It folds, and the
  page remembers which are folded. A folded one still shows whether something in it works or waits.
- NORMATIVE. "Needs you" and ⌘J cover all machines. Outside the sidebar, in "Needs you", tabs, headers and ⌘K, what is on
  another machine has a badge with its name.
- NORMATIVE. A machine that is away keeps its rows, dimmed, with the time of the snapshot. They open no chat or terminal
  and offer no operations, and its entries in "Needs you" are not counted.
- NORMATIVE. Chats and terminals connect again by themselves when their machine is back.
- "New bot", "New project", "New workspace" and "New session" are in a machine's section and act on that machine, so no
  form asks for one.
- The office shows this machine only.
- In the Mac app, a notification about another machine names it, and opens the session there. When that machine is away,
  its notifications stay.
- Guidance: tab keys, session lookups and operations all need the machine beside the ID or path. Leaving the keys of
  this machine as they are keeps saved tabs working.

### Teaching agents

The `dk` skill gains a section: `dk machine ls` shows the machines, `--on` and `@<machine>` reach them, IDs are used as
printed, and paths in a message mean nothing on another machine, so push a branch or put the content in the
message. Work on another machine is started with `--follow`, and the bot may answer what the agent asks, or asks me. The note for bots stays as it is.

### What this changes

- spaces.md: `[machine]`, `[machines]`, `dk machine`, `--on`; events have `machine`.
- messages.md: its non-goal "Messages between machines"; the header; addresses with `@`.
- follow.md: the follower and the command in a notice may name a machine.
- gui.md, app.md, office.md: the sidebar, `watch`, and notifications that open a session on another machine.
- instances.md: a development instance links only to development instances.
- files.md: `machines/` and the instance's ID in the state folder. `AGENTS.md`, Terms: **Machine**, **Link**.
- open-questions.md, 2: the topology, moving work and where a bot lives are settled. An editor on another machine stays open.

### Phases

1. **See and use every machine.** Implemented 2026-12-29. Links, `dk machine`, `--on`, `watch` over machines and the page. The way back is closed:
   a machine that was dialled can open nothing.
   Done when I work a day on `server` from the app, terminals included.
2. **Bots across machines, and what waits for me.** Implemented 2027-01-01. `--follow`, what `dk notify` said, handlers and
   notifications for linked machines, and the skill.

### How it is verified

Two or three daemons with their own folders on one computer, linked by `link = ["…/dk", "__link"]` with the other's
`DOCKET_SOCKET`, and the fake agent. No test needs `ssh`, but one checks the command line with a fake `ssh` on `PATH`.
The least obvious cases:

- a link cut while a turn runs, and during a `dk ws new`
- a notice left while the link is down, with either daemon restarted before it is back, and one given twice: it arrives once
- a notice that nobody asked for
- a request that claims to come from another machine
- two machines that dial each other; a machine that dials itself; two with the same name; two link versions
- noise on stdout before the first line
- the same session ID and the same project name on two machines, in the page
- a terminal that prints without end next to a chat on one link: the chat stays usable

By hand once, over real `ssh`: closing the laptop for an hour with an agent running and one waiting to report.

## Revisit when

- I want to reach docket from my phone, or from a machine I have no `ssh` to.
- Two servers need each other often, and linking them directly is a burden. Then passing requests on is worth a look.
- I want a server to use a laptop it cannot reach with `ssh`.
- Telling every bot which machine is for what gets tedious. Then machines get tags.
- Messages to machines that are away fail often enough to be a nuisance.
- Updating docket on every machine at once is a chore, or link versions differ most of the time.
- I look for one project's work in several sections again and again.

## Changes

- 2027-01-01, revision 2, settled with me in a conversation about a team with laptops and servers of several kinds, and
  implemented. Cut: requests from a machine that was dialled, and with them `allow`; the queue of messages for machines that
  are away; the office for other machines. New: following across machines without a way back, and notices that wait for me.
  `allow` in a configuration is ignored. The link version is 5. Waking a bot by a bug report itself is
  [triggers.md](triggers.md)'s; until that is built, a script does it with `dk send bot:<name>`.
- 2026-12-30, with [identities.md](identities.md): several people on one machine. A link belongs to a person
  (`dk __link --as`); the first line has `you` and `shared`; after it, the machine that was dialled says whether it takes the
  other, so the link version is 2; `allow = "none"`, the default for a shared machine; the name of a machine belongs to the
  first that has it on a shared docket.
- 2026-12-29, accepted. Settled with me on the way: a bot on a linked machine may do everything on this one (`full`), and
  everything is under its machine in the page, with nothing merged by name.
- 2026-12-29, phase 1 implemented. Adaptations and readings:
  - A machine that is linked already is not refused; the newer link takes the older one's place. The draft's refusal would
    have kept a laptop out after it slept, until `server` noticed that the old link was dead.
  - A machine with this machine's own name is not linked, since `@<name>` could mean either.
  - Until phase 2, `dk machine add` has no `--allow`, `allow` in the configuration has no effect, and `--reply-to` and
    `--follow` across machines fail. `--on` with a machine that only dialled this one says that it takes no requests yet.
  - `dk machine ls` also lists the machines that dialled this one. `--json` on it is for scripts.
  - `dk machine add` says after a moment whether `dk serve` could link too: it dials without a terminal, so a key that asks
    for a passphrase works in `add` and fails there.
  - `--on` is also refused for `dk init`, `dk debug` and, as a command that needs this machine, `dk session show` without
    an ID.
  - `dk watch --machines` prints the stream with `machines: true`.
  - JSON that `dk` prints, and the text of a session, are the other machine's own, without `@<machine>` added.
  - `--on all` takes nothing from the current folder on this machine either, so that every machine lists the same things.
  - Events of linked machines run no handlers yet, and give no notifications; that is phase 3. A `dk notify` there shows in
    "Needs you". The office shows this machine only until then.

## Open questions

1. **Does the `ssh` key work without being asked?** I reach my machines with `ssh`. The draft assumes that the key comes
   from an ssh agent and needs no touch or fingerprint; one that does would ask at every reconnect.
