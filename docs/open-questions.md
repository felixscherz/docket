# Open questions

What is still open after the walk-through on 2026-12-18. What was settled is in [decisions.md](decisions.md);
the conversations that settled it are in [bots.md](research/bots.md) and [days.md](research/days.md).
Updated 2026-12-19 for what the [spaces spec](specs/spaces.md) and the [GUI spec](specs/gui.md) settled:
a settled point says where, and an open question that gets settled moves to [decisions.md](decisions.md) or a spec.

## 1. Sandboxing through the workspace

Decided as a direction: bots act fully whatever woke them, and whoever creates a bot scopes its blast radius
([decisions.md](decisions.md)). The tool for that is the workspace: how a project creates workspaces decides whether
each one is a sandbox, and how its agent is launched inside it (opencode in a container that mounts the workspace).

- **Launch per workspace**: settled in the spaces spec. A harness names a launcher command, set in the user
  configuration, a project or a bot and chosen per session, and a launcher may start a container; docket has
  no container feature of its own. Still open: a sandbox that outlives a session (a container per workspace).
- **Going deep into a sandbox**: the terminal opens inside the container, not on the host; my editor reaches its files through the mount.
- **Discovery adapters** must look inside the sandbox to find sessions I start there.
- **Bots**: a bot's own sessions run somewhere too. If a bot's folder is launched the same way as a workspace,
  bots get sandboxing for free, which argues for bots and workspaces sharing one mechanism (3).
- **Credentials and network**: what goes into the sandbox, and what stays outside (glovebox kept credentials outside).
- Prior art: glovebox, Dagger container-use.

## 2. Several machines

Decided: several machines from the start, the laptop one of them, one machine in the first experiments.

- **Topology**: a daemon per machine that clients connect to one by one, or one coordinator that knows every machine?
  Where does a bot live, and can it create a workspace on another machine?
- **Going deep remotely**: a terminal and Neovim in a workspace on another machine (ssh, a remote terminal in the UI).
- **The protocol between clients and machines**: see [protocol-brief.md](research/protocol-brief.md).
  It suggests a host per machine speaking ACP to agents and AHP to clients, with the ADE's own layer beside it.
- **Moving work**: does a workspace ever move between machines, or does it live where it was created until it is deleted?

## 3. Bots in more detail

- **Throttling**: "I have to stay the throttle" did not come up again. Does a bot need a limit on work in flight
  (open workspaces, PRs waiting for my review), or is my notification stack enough of a brake?
- **Conversation mapping**: how does the ADE know a Teams message belongs to an existing bot thread?
- **Memory guard**: settled in the spaces spec: not guarded. A new bot's `AGENTS.md` asks its sessions to keep
  edits to `memory/` small and to read a file again right before changing it.
- **Where bot folders live**: settled in the spaces spec: anywhere, found through the inventory of paths and globs,
  including a repository of their own.
- **Bot and workspace as one mechanism**: settled in the spaces spec: both are spaces, folders in which sessions run.

## 4. Beyond chat messages

Cards are not a feature, but the question stays: when a bot brings me a PR to review or a reply to send,
what does it look like, and how do I act on it from the phone?

## 5. Discovery adapters

Per-harness adapters may find sessions I start by hand in a workspace.

- What do they need to report: existence, state, the transcript?
- Can a session I started in a TUI be handed to a bot afterwards (`session/load` over ACP worked for Claude Code and opencode in docket's checks)?

## 6. Configuration layout

Settled: files, CLI first, layers for shared, machine-local and runtime. The spaces spec sets the user configuration,
`docket.toml` and `bot.toml`; the files docket writes are in [files.md](files.md).
Open: the layout across machines, especially machine-local settings per machine (accounts, `ocenv`-style environments,
harness commands) and credentials per bot.

## 7. Scope: me alone, or a team?

My stated "what to build" is a vendor-neutral on-ramp from local agents to hosted agents for a team.
Several machines and an always-on host move the ADE closer to that. Should the design leave room for colleagues
on the same machines and bots, or is it personal by design?

## 8. Smaller questions

- **One harness per project**: settled in the spaces spec: no; the harness is chosen per session.
- **Measuring**: how would I know the ADE helps? Work in flight at once, time agents wait on me,
  how often I must open a session to understand what a bot did.
- **Absorption check**: harnesses are moving towards long-lived agents and remote control. Re-check which parts they absorb.

## 9. From the spikes for the test drive

PR tracking and a terminal in the GUI were built as spikes on 2026-12-19, to make docket usable enough for a real
test drive (see [decisions.md](decisions.md)). Each spike note lists the design questions to revisit once the
test drive has given feedback:

- [spikes/prs.md](spikes/prs.md): which PRs belong to a workspace, polling against events, what state to show,
  whether merged means done, forge configuration and credentials, event names.
- [spikes/terminal.md](spikes/terminal.md): the terminal inside the sandbox, terminals that outlive `dk serve`,
  whether a terminal is a file, who is in it, its environment, `dk term attach`, session TUIs in GUI terminals,
  layout, libghostty on the server.

The first feedback items ([feedback.md](feedback.md)) were also built on 2026-12-19, outside a spec: the model an
agent reports and the launcher of each session, a list of harnesses with their launchers (`dk harness ls`),
project details (`dk project show` and a project tab), creating workspaces from the GUI, and more sessions with a
bot (new, or forked from its main session). Questions they raise:

- **Changing the model.** docket now shows the model from ACP config options (`session/new`, `session/load`,
  `config_option_update`) but cannot change it. ACP's `session/set_config_option` would allow it; the feedback left
  open whether the GUI should, and a shared session would then change for every client.
- **Where the model is kept.** It is in memory, and read back from the session log after a restart. Should the
  session record carry it, so it is in a file like the rest of a session?
- **Harness choice.** The list is every launcher a space can resolve plus the built-in ones. Should a project be
  able to restrict it (only `acme` for the ACME project), so a wrong profile cannot be picked?
- **Progress.** Creating a workspace from the GUI gives no progress while repositories are fetched. (The GUI spec
  was brought up to date in its revision 2, with a table of which operations the GUI exposes.)
- **Bot sessions.** A bot can now have sessions I start, besides those it starts. Do they need a name or a purpose,
  so I can tell them apart from its main session and from each other?

## 10. From Orca's features

What Orca does that docket may take up later ([research/orca-features.md](research/orca-features.md)); decided
on 2026-12-19 in [decisions.md](decisions.md).

- **Links and tags on workspaces** (next to design). URLs attached to a workspace and found by reverse lookup, so a
  PR link finds the workspace that works on it. How are URLs matched (a PR's URL against its branch, normalised
  forms, GitHub Enterprise hosts)? Are tags the general form, with URLs a kind of tag, and how are they searched?
  Who attaches them: `dk ws new --ref`, bots, the PR poller? Does `ref` in `workspace.toml` become a list?
- **Telling agents they run in docket**: settled in the [awareness spec](specs/awareness.md). Bots are told in their
  system prompt; agents elsewhere have the `dk` skill. A status line per workspace is still open, and an agent in a
  workspace would not report one unprompted.
- **Claude Code answers messages in its chat.** Asked by a bot to start an agent and report its session ID, Claude Code
  (Sonnet, 2026-12-23) started it but told its own chat, in 3 of 3 runs, so the bot got no reply. The header had the reply
  command and the agent had loaded the skill, which says the sender does not see the chat. Saying it again in the skill's
  steps for starting an agent helped in 2 of 8 runs, and a sentence in the message in 3 of 6. opencode replied each time.
  Should docket notice a turn that ends without a reply, and remind the agent or tell the sender?
- **What is "in flight".** A view of all work in flight (`dk ps`) needs a definition first: open sessions, open PRs,
  workspaces not deleted?
- **Searching every session of a harness**, also those started outside docket. ACP has no search, so launchers
  would implement a search interface of their own; it could become a bridge that onboards outside sessions into
  docket (see 5).
- **Schedules** go with triggers.

## 11. Group chats

I want a chat with several bots, for example of different projects for a cross-project task, where I choose whether a
message goes to one bot or to all, and they reply into the chat. Orca has this. It would build on
[specs/messages.md](specs/messages.md), as an address `group:<name>`. Open:

- **Directions so far** (2026-12-23, not yet designed): a bot takes part with a separate session per group. A bot wakes
  another by tagging it in its reply, `@other-bot`, as in Slack or Teams; a reply without a tag wakes nobody.
- **No limit in docket on bots waking each other.** The skill tells bots to tag another only when they need an answer
  from it or need it to act. To revisit if bots still keep each other going.
- What does a tagged bot get: only the reply that tags it, or everything in the chat since it was last woken?
- Does a bot's session for a group start empty, with the bot's role and memory, or as a fork of its main session?
- What counts as a tag: only names of members, and not in code (`@property`)? Does `@all` exist for bots?
- Where does a group live, as a file, and can a bot create one?

## Next steps

1. Done: [protocol-brief.md](research/protocol-brief.md) and [spikes/ahp.md](spikes/ahp.md). AHP works; the ADE needs its own host (queueing, release for handover).
2. Decide the topology of machines (2).
3. Done, as docket itself: the [spaces spec](specs/spaces.md) (projects, workspaces, bots, sessions, events) and the
   [GUI spec](specs/gui.md), built on one machine. A first try showed it is not yet enough for serious work, so
   PR tracking and a GUI terminal were added as spikes (9). Next is test-driving it with them, then revisiting
   the design.
4. Open, from [decisions.md](decisions.md): with no goal primitive, how what a workspace is for, and when it is done,
   gets recorded.
