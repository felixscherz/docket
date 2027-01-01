# Decisions

Decisions about the problem space, with the reasoning behind each.
A decision is revised by a later dated entry, not silently edited.

## 2026-12-18

- **Bots are the main way I work with the ADE.**
  Using Orca, I mostly talked to bots while they orchestrated agents in the background.
  That kept my attention on what matters and hid the underlying tasks from me.
  This experience outweighs the lessons from Persistent Agents, beehive and Brigade.
  Those lessons now shape how bots are designed (see [bots.md](research/bots.md#lessons-from-my-earlier-tools)),
  not whether they exist.

- **No goal primitive.**
  The workspace is the unit of isolated work, made from a project. What a piece of work is for, and when it is done,
  is recorded by another mechanism, still open.
  docket's `GOAL.md` was weak because it is really a brief for agents, not a record for me.
  What docket does well, and what carries over, is creating workspaces from a project.

- **Agents are hosted over ACP only.**
  Claude Code needs an adapter, and that is accepted.
  Per-harness interfaces will stop being a differentiator: ACP covers most agents, and Microsoft's
  Agent Host Protocol (AHP) is working on several clients sharing one agent session.

- **Per-harness adapters are allowed for discovery only.**
  When I drop into a workspace and start a harness's TUI there, a harness-specific adapter may let the ADE learn about
  that session (that it exists, its state, its transcript). Hosting and driving sessions stays ACP.

- **Cards are inspiration, not a feature.**
  Infinitary's cards show that agents can reach me through something richer than chat messages.
  The question kept is how agents communicate with me beyond chat; building a card system is not a goal.

- **Absorption is a filter for every responsibility.**
  Before building a part, ask whether a harness or model will do it soon.
  What lasts: the view across harnesses and projects, my attention, multi-repo workspaces from a shared definition,
  configuration I own as files, and workspace lifecycle (create and tear down).

## 2026-12-18, from the bots conversation ([bots.md](research/bots.md))

- **Bots orchestrate fully.** A bot creates a workspace, briefs agents and starts them, and follows the work.
  The bot that created a workspace, together with the ticket, is the record of why it exists.
- **Every session has a counterpart**, a bot or me, and the agent's questions and permission requests go to it.
  A bot answers them or escalates to me. (First said per workspace; see the typical-day entry below.)
- **Authority is per bot and widens over time**: acting as me elsewhere, creating workspaces, starting agents, merging.
- **Merge policy is by risk and belongs to the project**, not the bot.
- **Bots start on their own** through triggers: schedules, external events, messages from other bots, and me.
- **Bots use my credentials by default, their own where possible**, with optional disclosure that a bot wrote something.
- **Bots and agents coordinate through messages over a CLI**, with large messages passed as pointers to files.
  This revises "agents should talk through tasks, not messages": I bet on models getting better at coordinating.
- **A bot is a folder with a main session and threads.** The main chat is compacted in the background,
  can be compacted or cleared by hand, and the bot's written memory carries it across.
- **Mechanisms in the ADE, behaviour in skills.** Catching up, summaries and briefing are skills on top.
- **Notifications are built in** (a bot needs me, an agent finished or is blocked), worked through as a stack.
- **Bots may tear down workspaces**, including ones I created.
- **Notifications can be turned off per session** (first said per workspace, revised the same day once a workspace
  could be shared by me and a bot). A bot's sessions have them off; the bot hears from its agents through messages.
- **Teardown deletes, even with unpushed or untracked work.** Revises docket's "refuse while work could be lost".
- **Where a trigger lands is configured per trigger**: a new thread, or an existing conversation (for chat messages).

## 2026-12-18, from the typical day ([days.md](research/days.md))

- **Agents run on machines other than my laptop**, so long-running work survives the laptop closing,
  and I can talk to bots from my phone.
- **Bots are many and cheap, and need no project.**
- **The counterpart is per session.** I and a bot can work in one workspace at once.
- **Handoff is telling a bot to drive work in a workspace**: it may drive existing sessions or start new ones.
- **My laptop hosts workspaces too.** The first experiments run on one machine,
  but the design assumes several machines from the start.
- **A bot without a project is just a bot.** The ADE does not treat non-code bots (the lunch-spot example) differently;
  a bot's reach comes from its own configuration, not from a project.

## 2026-12-18, from the vision ([vision.md](vision.md))

- **For me first, with nothing ruling out a team later.**
- **No rebuilt editor, diff viewer or file browser.**
- **Outside events come in through the ADE's CLI** (later a webhook) and fire a configured trigger.
  Outgoing integrations are a bot's MCP servers and CLI tools, not part of the ADE.
- **The forge is the one built-in integration**: PRs created and merged, with links, through `gh` or `glab`,
  with forge and host set per project.
- **Configuring harnesses is a non-goal.** The ADE copies configuration into workspaces and launches agents as a project says;
  logging in to providers and harness setup stay with the harness.
- **Trust over micromanagement.** A bot filters what reaches me.
- **Build on AHP or something like it**, extending or implementing it ourselves if needed. The protocol is not where the ADE differs.
- **Bots act fully, whatever woke them.** A bot with an outside trigger is scoped by whoever creates it.
  Revises the open question on the "lethal trifecta" in [open-questions.md](open-questions.md).
- **Sandboxing belongs to the workspace** *(direction, needs design)*: how a project creates workspaces decides whether
  a workspace is a sandbox and how its agent is launched inside it.
- **An overview of work in flight, organized by project**: each project lists its workspaces with their state.
- **A bot is fully described by files**, so bots can set up other bots.

## 2026-12-18, from the AHP spike ([spikes/ahp.md](spikes/ahp.md))

- **A bot's threads are separate sessions**, one of them marked by the ADE as the main session. No multiple chats per session needed.
- **A bot thread may start empty or as a fork of the main session** (ACP `session/fork`, works with opencode and Claude Code).

## 2026-12-18, from the spaces design (docket branch `ade`, `docs/specs/spaces.md`)

- **The ADE is docket's next version**, on the branch `ade`, taking over the repository; `dk` stays the command.
- **Workspaces and bots share one mechanism** (a space: a folder with sessions and a launcher).
- **Bots live anywhere and are found through an inventory** of paths and globs; projects too.
- **A bot's role is its `AGENTS.md`**; memory is not guarded against concurrent edits.
- **Harness per session**, with a project default; one harness per project is dropped.
- **Launchers are commands run with `DOCKET_*` environment variables**, not placeholders.
- **Deleting exports every session and runs `before_delete` hooks**; a failure stops the delete until `--force`.
- **`dk bot rm` keeps the bot's folder** unless `--delete`.
- **Clean break from docket's goals**; no migration.

## 2026-12-18, from reviewing the spaces spec

- **Counterparts are dropped.** A session records who started it (`started_by`, inherited through `DOCKET_STARTED_BY`);
  agents decide whom to ask, and docket has no routing rule.
- **Notifications are only event handlers**, filterable by `started_by`, plus explicit `dk notify`.
  Defaults on macOS use `osascript`.
- **The `ade` branch starts from nothing but the spec and vision**; the goal-based docket stays on `main`.
- **`dk serve` starts only by hand or as a login service**, never from a command and never inside a session,
  and clears identity variables at start. Creation and deletion run in it, so an agent can delete its own workspace.
- **Sessions are logged by docket as JSONL** (all ACP messages, replay on load skipped); the log is the conversation
  in exports.
- **After a crash, sessions are `interrupted` and resume on the next send**; a bot's ended or failed main session
  is replaced on the next start or message.
- **A project exists only through the inventory**; a bot never picks a default project.
- **Forks get a process of their own** (fork, close, load elsewhere), confirmed by a spike on both harnesses.
- **docket adds nothing to a session's context**: no system prompt, instructions or MCP servers; skills come later.
- **Configuration is re-read on every use**, so edits (later from a GUI) apply at once; a setting that needs a restart
  says so.

## 2026-12-18, from the chat and TUI spikes

- **No built-in chat.** `dk acp` lets ACP clients (Toad, CodeCompanion, Zed) attach to hosted sessions; it passes
  nothing from the client through, and does not support mode, model or config changes on shared sessions.
- **Handing a session to its harness's TUI is a one-way escape hatch.** docket releases the session for good and
  never takes it back; work taken into a TUI is finished there. Notification hooks for TUIs live in launcher scripts,
  not in docket.

## 2026-12-19, the GUI

- **The GUI includes chat**, reversing "No built-in chat" for the GUI. The core (`dk serve`, the CLI, `dk acp`)
  is unchanged; the GUI (`dk-web`, a separate crate and process, a web UI on localhost) is one client of the core
  among others, with bots and projects in a sidebar, chats in tabs, and a "needs you" view.
  The design is docket's `docs/specs/gui.md`.

## 2026-12-19, before the test drive

- **Spike features before designing further.** A first try showed docket is not yet useful enough for serious
  work. PR tracking and a terminal in the GUI are built as spikes, without specs, so a real test drive can give
  feedback; their design is revisited afterwards ([spikes/prs.md](spikes/prs.md),
  [spikes/terminal.md](spikes/terminal.md)). Triggers and messaging, several machines, discovery adapters and
  per-bot credentials wait until after the test drive.
- **The sandbox is the workspace.** A sandbox, when there is one, outlives sessions; terminals and sessions run
  in it. This leans open question 1 towards a container per workspace.
- **PRs are polled through `gh` and `glab`** for now, from the branches of a workspace's worktrees.
- **The GUI's terminal is libghostty in the browser** (ghostty-web, its VT parser as WASM), with the shell on a
  pseudo-terminal hosted by `dk serve`, so terminals outlive the page like sessions do.

## 2026-12-19, after the first test drive

- **Operations come to the CLI first; the GUI exposes them where they make sense.** Every operation is a core
  request and a `dk` command before it is in the page, so bots can use it; the GUI offers those I reach for while
  looking at it, next to what they act on. Operations for agents and scripts stay in the CLI. The GUI spec keeps
  the list ([specs/gui.md](specs/gui.md), "Operations in the GUI").

## 2026-12-19, Orca's features

From [research/orca-features.md](research/orca-features.md).

- **Done closes a session.** As in Orca, a session I am finished with is marked done in the GUI and leaves the
  sidebar; it is `dk session stop`, so the session is `ended` ([specs/gui.md](specs/gui.md), "Done").
- **Links on workspaces are worth designing next among Orca's ideas:** URLs attached to a workspace, matched first
  class so a PR link finds the workspace working on it, perhaps with tags and a search over them
  ([open-questions.md](open-questions.md), 10).
- **Schedules and timed wake-ups are triggers**, designed with them, after the test drive.
- **Deferred:** a status line per workspace (agents must first know `dk` runs them), a view of work in flight
  (needs a definition of in flight), search across harness transcripts (needs a search interface for launchers,
  since ACP has none), and workspaces from existing branches or PRs (needs design of workspaces).
- **Orca's orchestration runs and tasks, fixed workspace statuses, driving agents through TUI terminals,
  integrations with outside services, account management, harness-specific modes, plugins and artifact publishing
  stay out**, as the vision's non-goals say. The embedded browser and diff tabs stay out while the GUI is a page,
  and may be revisited once docket is a GUI app.

## 2026-12-19, the core's requests

- **Requests to `dk serve` are typed, and a request with a field its operation does not have is refused.** Each
  operation's fields are defined once, in `src/protocol.rs`, and `dk`, `dk acp`, `dk serve` and `dk-web` build and
  read requests through it. Before, each wrote the JSON out by hand, and a misspelled or missing field was read as
  `""`, `false` or a default, so the mistake surfaced far from its cause or not at all. The page cannot share the
  types; a test checks that it sends only operations the core defines, and its Playwright tests catch a wrong field,
  since `dk serve` now refuses it. Replies stay untyped for now.

## 2026-12-21, projects

From [specs/projects.md](specs/projects.md), accepted today.

- **Every repository is a normal clone**, referenced where I already have one or cloned by `dk repo add`, instead
  of a bare clone in the project. Ignored files are copied from a clone's checkout, which a bare clone lacks, and
  one kind of repository is simpler than two.
- **Overlays are replaced by included files and one setup command.** docket copies the ignored files that
  `.worktreeinclude` or `include` selects; links, `direnv allow` and dependencies are the project's setup command.
- **A failed setup is kept to be debugged**: the workspace stays, in `setup_failed`, with its checkouts and
  `setup.log`, to be fixed and retried with `dk ws setup`. A failure while making checkouts still leaves nothing.
- **Workspaces of a single-repository project sit beside its clone**, not inside it, so harnesses do not load the
  clone's `AGENTS.md` and `git clean` in the clone cannot delete them.
- **Workspaces can start from existing branches and PRs.** This revises the deferral of 2026-12-19
  ("Orca's features"): workspaces are now designed again, in the projects spec.

## 2026-12-22, the office

From [specs/office.md](specs/office.md), after the [spike](spikes/office.md).

- **The GUI has an office**: a tab in `dk-web` that draws bots, projects, workspaces and sessions as a pixel-art
  office, from the same `watch` stream as the sidebar. It is a view, not new primitives.
- **It is for watching and answering.** Requests can be answered there; everything else stays in the chat, the
  sidebar and the tabs.
- **Rooms may move** when projects or workspaces change, so that the office is drawn as large as possible.

## 2026-12-23, onboarding

From [specs/onboarding.md](specs/onboarding.md), accepted today.

- **docket handles no git credentials.** The git I have configured must reach a repository without asking anything.
  docket checks access before it makes a project, and git in `dk serve` has no terminal to wait on.
- **New bots and projects go to `~/.docket/bots` and `~/.docket/projects`**, configurable as `bots_dir` and
  `projects_dir`. The inventory still says where they are found.
- **A clone that fails after the access check keeps the project** and the other clones; `dk repo clone` finishes it.
- **A project made from one URL holds the clone**, and its workspaces are the repository, so a second repository can
  be added later. The project folder is the repository only when I give docket a clone I already have.

## 2026-12-23, messages

From [specs/messages.md](specs/messages.md), accepted today.

- **Messaging is designed now, before the rest of the test drive.** This revises 2026-12-19 ("before the test
  drive"): without agents that report back, a test drive cannot show whether bots work. Triggers come after it.
- **A message says who sent it and where to reply**, in a line docket puts before its text. This narrows "docket adds
  nothing to a session's context" of 2026-12-18. What I type into a chat stays as I typed it.
- **The sender decides where the reply goes**; without a choice, it comes back to the sender's own conversation.
- **`dk send` replaces `dk session send`**, for sessions and for bots.
- **docket does nothing for an agent that is blocked**: it does not reply, and I resolve it. "Needs you" therefore
  lists every waiting session, also those bots started, without notifying me of them.
- **A message is delivered at most once, and a failure pauses its queue.** docket does not retry, except once when
  `dk serve` starts.
- **The `dk` skill lives in this repository**, versioned with the CLI.
- **Group chats are a direction, not designed yet**: a session per bot and group, bots waking each other with
  `@name`, and the skill, not docket, keeping them from going on forever ([open-questions.md](open-questions.md), 11).

## 2026-12-23, the app

From [specs/app.md](specs/app.md), accepted today, after the [spike](spikes/app.md).

- **docket gets a Mac app, with Tauri, around the page we have.** This revises "a web UI for now" in the GUI spec's
  alternatives. `dk-web` in the browser stays. It is for me only for now, and a phone app is not part of it.
- **The app starts `dk serve` when none runs, and leaves it running when it quits.** This revises "`dk serve` starts
  only by hand or as a login service" of 2026-12-18. Still, no command starts it and nothing inside a session does.
- **The handlers still decide what notifies me.** `dk __notify` hands the event to the app, whose notifications lead to
  the session.
- **After I quit the app, notifications lead nowhere again**, as today; an event does not bring the app back. The app
  opens at login, hidden, so this is rare.
- **⌘ is the app's, also in a terminal**; every other key reaches the shell. No global shortcut for now.

## 2026-12-23, awareness

From [specs/awareness.md](specs/awareness.md), accepted today.

- **docket tells bots that they run in docket**, with a short fixed note in their system prompt over ACP. This revises
  "docket adds nothing to a session's context" of 2026-12-18, which the header of messages had already narrowed.
- **It only ever appends** to a harness's system prompt, and never replaces it.
- **Only bots get the note, to start with.** Agents in workspaces and project folders have the `dk` skill, and a message
  from docket makes them aware of it.
- **A harness that takes no system prompt over ACP gets the note as a file**, named in `DOCKET_NOTE`, which its launcher
  passes on. The built-in opencode launcher does.
- **`dk skill` prints the `dk` skill** from the binary, so that a bot can read it where it is not installed.

## 2026-12-23, instances

From [specs/instances.md](specs/instances.md), accepted today.

- **I develop docket in docket.** A `dk` that is installed is my docket; a `dk` run from Cargo's target folder gets an
  instance of its own, one per worktree, and works only with projects and bots inside it.
- **The running `dk serve` is called the daemon**, and stays `dk serve`: no separate `docketd`, which would be one more
  binary to keep at the same version.
- **`DOCKET_SOCKET` says which daemon a client talks to**, as `DOCKER_HOST` does. Sessions get it instead of the state
  and configuration folders. A development build follows it only to a daemon of its own build.
- **`dk serve` may start inside a session of another instance.** This narrows "never inside a session" of 2026-12-18.
- **`dk serve stop` and `restart` are refused inside the docket they would end**, for bots and terminals too, so only
  I update my docket, from outside it.
- **Development instances use the fake agent** unless a real harness is chosen.
- **It prevents mistakes, not harm**: `cargo install`, `pkill` and copied builds are forbidden in `AGENTS.md` only.
- **docket's own `docket.toml` is committed**, with generic names only, since this repository is public.

## 2026-12-24, the header of messages

- **The header says that a message comes from another agent and not from the user, and that `dk send` is the only way to
  answer it.** It revises the wording of 2026-12-23, with which Claude Code often answered in its own chat
  ([specs/messages.md](specs/messages.md), Reasoning, has the measurements).
- **docket does not step in when an agent does not reply.** It sends no reminder and forwards no answer: docket stays out
  of a conversation, and what an agent should do is said in the message and in the skill.

## 2026-12-27, following a message

From [specs/follow.md](specs/follow.md), accepted today, after the test drive.

- **A sender can ask to hear what becomes of the turn its message starts**, with `--follow`: that it ended, failed, was
  lost or stopped, or waits on an answer. This revises "docket does nothing for an agent that is blocked" of 2026-12-23:
  I still resolve it, and "Needs you" still shows it, but a bot that asked knows too.
- **docket still forwards no answer and sends no reminder**, as decided on 2026-12-24. The notice names the command that
  reads the session.
- **A follow is for one turn**, not for a session, so turns I drive myself in the same session wake no bot.

## 2026-12-29, several machines

From [specs/machines.md](specs/machines.md), accepted today.

- **A daemon per machine, linked directly**, without a coordinator. The daemons hold the links, so the page, `dk` and bots
  reach every machine through the daemon they already talk to.
- **A link is a command on stdio, mostly `ssh`.** docket opens no port and has no accounts or keys of its own.
- **Everything belongs to its machine.** Names, IDs and addresses take `@<machine>`, the sidebar has a section per machine,
  and two projects with the same name are two projects.
- **A linked machine may do everything on this one unless I say otherwise**, bots included. That way back opens with the
  second phase; until then a machine that was dialled can ask for nothing.
- **Work stays on the machine it was made on.**

## 2026-12-30, guardrails

From going through the vision, the decisions and the code again.

- **The principles become guardrails**, numbered in `AGENTS.md`, with tests for those a test can check. They gather rules
  that were only in entries here, such as absorption as a filter, or in single specs.
- **Every new spec says how it fits the vision**, and what is missing under "Now" goes first unless I choose otherwise.
  Until now nothing compared the order of work with the vision: bots that wake on their own are under "Now" since
  2026-12-18, and got a spec only today.
- **Triggers are designed next, alongside building identities.**
- **A spike gets a spec before a feature builds on it.** PRs and terminals are still the spikes of 2026-12-19.
- **docket's own parts speak docket's own requests.** AHP stays the plan for clients that are not docket's. This narrows
  "Build on AHP or something like it" of 2026-12-18 to what has been built.

## 2026-12-30, triggers

From [specs/triggers.md](specs/triggers.md), accepted today.

- **A bot's triggers are in its `bot.toml`.** They fire on a schedule, on an event of docket, when a check command prints
  something new, or when a program runs `dk trigger fire`.
- **A session can ask to be woken once**, at a time or when a command ends, with `dk wake`. So an agent that waits for CI
  ends its turn.
- **What wakes a bot is a message**, delivered at most once. It says that the user did not type it, and which part came
  from outside. That helps the agent and is no protection.
- **A schedule missed while the machine slept is made up for once**, and the message says when it was due.
- **A trigger that starts to fail notifies me once.**
- **An outside conversation belongs to a bot's session by a key** that whoever fires the trigger gives.
- **What a script of a handler sends is called a script's message**, not mine. This settles the open question of the
  messages spec.
- **How docket learns about pull requests and CI is left to a spec of its own.**

## 2026-12-30, pull requests

From [specs/prs.md](specs/prs.md), accepted today, in place of the spike of 2026-12-19.

- **PRs are polled through `gh` and `glab`**, with the logins they have on the machine. "For now" of 2026-12-19 becomes the
  design. docket only reads from the forge; agents open, merge and comment themselves.
- **A PR found by a workspace's branch stays with the workspace** until that is deleted. `dk pr add` is for what the branch
  does not tell, and a PR's link finds its workspace.
- **Each thing that happens to a PR is one event with its outcome in the name**, such as `pr.checks_failed`. What wakes on it
  is a trigger's or a handler's.
- **Runs started by hand count as a PR's checks**, so docket can show a PR as failed that the forge shows as green.
- **`dk pr wait` ends when the checks are done**, for an agent that asks to be woken then.
- **Merged does not mean done.** docket deletes and marks nothing.
- **A PR that waits for my review is not in "Needs you".** The bot tells me.
- **My review comments wake nobody while agents use my login**, since docket cannot tell mine from theirs.

## 2026-12-30, terminals

From [specs/terminals.md](specs/terminals.md), accepted today, in place of the spike of 2026-12-19.

- **Terminals stay in `dk serve`, and end when it restarts.** Who needs more starts tmux through the `terminal` setting.
- **`dk serve` keeps a terminal's screen**, not its last output, and answers what programs ask their terminal. It is only
  to show the screen again to who attaches: docket still reads no TUI.
- **A terminal ends with its shell**, and deleting a workspace ends everything in its terminals first.
- **`dk term attach` ends the one exception** to "whatever the page can do, `dk` can".
- **A project says what its terminals run**, such as a shell in a container. docket gets no feature for containers.
- **`dk` in a terminal is who opened it**, no longer always me.
- **Agents do not read or type into terminals.** They run commands with their harness.

## 2026-12-30, several people on one docket

From [specs/identities.md](specs/identities.md), accepted today.

- **Everybody has a name, and `me` is gone**, on a docket with one person too. A person is `user:<name>`, as a bot is
  `bot:<name>`. There is no way over for old records and handlers. Handlers and
  filters name people too: nothing stands for "whoever I am".
- **Everything says who it is by and whom it is for.** A bot's agents work for the person whose message started them.
- **`ssh` says who somebody is.** A key is tied to a person in `authorized_keys`; docket has no accounts or tokens.
- **The people of a server trust each other and share its account.** docket records who did what, and does not protect them from
  each other. That settles open question 7.
- **A shared machine can do nothing on my laptop unless I say so.** This narrows "a linked machine may do everything on this
  one" of 2026-12-29 to machines that are mine alone.
- **The server uses a login of the team's.** Tokens of one's own are left for later, with the options in the spec.
- **Phase 2 lets an agent see who spoke**, with a line before what a person wrote on a shared docket.

## 2027-01-01, several machines, cut down

From a conversation about a team with laptops and servers of several kinds, in revision 2 of
[specs/machines.md](specs/machines.md).

- **The whole task runs on the other machine.** A bot starts an agent there and hears back. Nothing unfinished moves, and no
  task runs on several machines.
- **Every machine is treated the same: it can use those on its own list, and gets nothing from being on another's.** This
  replaces "a linked machine may do everything on this one unless I say otherwise" of 2026-12-29 and its narrowing of
  2026-12-30. There is no setting for it.
- **A bot hears from another machine through the follow notices there are**, and I through `dk notify`, "Needs you" and my
  handlers. Nothing gets a second way.
- **A bot may answer its agent on another machine itself**, or ask me. I need not be linked to that machine.
- **What a bot asks me waits until I have seen it.** Reaching me sooner is for a tool of the bot's own.
- **I tell bots which machine is for what.** docket does not choose; tags may come later.
- **A message to a machine that is away fails**, and the office shows this machine only.
