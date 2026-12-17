# Docket: track goals, not sessions

Status: Problem statement, direction, and decisions; the design is in specs/docket.md
Date: 2026-12-14, revised 2026-12-15 after comparing with Kepler and Conductor and testing ACP

A fresh look at my own development workflow.
It started in glovebox (a platform for running agents in container sandboxes)
and was written without regard to what glovebox already has:
glovebox's decisions are not binding here.
Docket is a separate tool, in its own repository.

## How I work today

- I work project by project.
  My main project is the Remote Cloud Testing (RCT) workspace:
  the source repositories live in one place,
  the agent configuration sits at the top level,
  and agents create task-specific worktrees (`worktrees/<task>/<repo>/`) when they change code.
- I run a few agent sessions in parallel, each in its own tmux pane,
  and open a new one when a task is done.
  Mostly opencode, sometimes Claude Code or pi.
- To go deep on one codebase I start a session inside that repository,
  with the code open in my editor beside it.
  The session is no different in kind, only narrower,
  and it picks up the repository's own agent configuration.
- Work comes mostly from tickets and is done when its PR is merged.
  Later, CI failures and Slack threads should start work too.
- About 3 goals are in flight at once. I could handle more if I trusted my view of them.
- While agents run I try to keep the other threads busy.
  I review mostly by reading what the agent wrote and discussing it in the conversation,
  or by reading the PR on GitHub.
  I open code locally mostly for design work, to explore the codebase myself.
- Agents already clone repositories, create worktrees, and start on a ticket well.
  That part needs no new tool.

## What goes wrong

- **I lose track of what is in flight.**
  Sessions are spread over tmux panes.
  The opencode desktop app shows sessions, but sessions are the wrong unit:
  the unit I think in is the goal, usually a ticket, and I rarely go back to an old session.
- **Agents wait on me without my noticing.**
  An agent asks a question or finishes, and sits idle until I happen to look.
- **Orchestrating and going deep fight each other in one chat.**
  A long-lived bot session (`bots/psp-maintainer`) gave me one place to hand out and follow work,
  but once it managed several parallel threads,
  diving into one problem meant reading past the noise of all the others.
- **I can't find the checkout an agent works in**
  when I want to open it in my editor, see what the agent sees, or work on the code beside it.
- **Worktrees and sessions are not cleaned up** after a goal is done; they pile up.
- **Shared agent memory has not helped.**
  The `agent-memory` setup (runs, claims, a shared memory) coordinates agents with each other,
  but my bottleneck is my own view of the work, not theirs.

## What I need

- **A goal is something I declare explicitly.**
  Not every session is one: research, exploration, and one-off tasks need no tracking.
  A goal usually comes from a ticket and ends with a merged PR.
  It often spans several repositories and runs several agents at once.
- **A list of goals per project**, not one global list, with a state for each goal:
  an agent is working / an agent is waiting on me / an agent has finished and I should look /
  PR open / CI red / merged.
  Blocked goals must stand out; notifications can come later.
- **From a goal, its agents' conversations**, where I review and discuss, and its PRs.
- **From a goal, its checkouts**, to open in my editor.
- **Cleanup when a goal ends**: its worktrees and sessions go away.
- **Any harness.** I switch between opencode, Claude Code, and pi,
  so nothing may tie me to one of them.
- **CLI and TUI first**, since I live in the terminal.
  A web interface, for the phone and a more polished experience, comes later.
- **Git and the forge are the constant.**
  Across my projects git and GitHub or GitLab are always there;
  the ticket system varies (Jira in RCT), so it can feed goals in but cannot be relied on.

Later: long-lived responsibilities, such as a bot that watches CI and fixes flaky tests,
or one that cuts CI times.
These mostly produce goals, so they would feed the same list rather than be a concept of their own.

## Related tools

Compared on 2026-12-15, from their documentation; neither was used hands-on.

- **Kepler** (GitKraken) is the closest.
  Its unit, the Task, spans several repositories and starts from an idea, an issue, or a PR
  (Jira, Linear, GitHub, GitLab).
  It creates a worktree per agent, installs hooks into each harness to learn its state,
  falls back to idle detection, and also tracks sessions started in my own terminal,
  taking them over only when asked and warning that two writers corrupt a conversation.
  A **Needs you** group gathers waiting agents and PRs with failing checks.
  Archiving never deletes uncommitted or unpushed work without confirmation,
  and treats a branch whose commits are in a PR, merged, or pushed as safe to delete.
  It talks to agents in two ways, chosen per session and fixed once it starts:
  a chat over ACP (the Agent Client Protocol), or the harness's own TUI in an embedded terminal.
  It is a commercial desktop app.
- **Conductor** is a Mac app with one repository, one branch, and one PR per workspace,
  hosting the agents in its own interface.
  A goal across several repositories would be several workspaces,
  so it is a session multiplexer rather than a goal tracker.

I build docket rather than adopt Kepler:
it lives in the terminal beside my panes, keeps its state in plain files inside the project,
supports any harness including pi, and needs no account.
From Kepler it takes:
finding sessions it did not launch,
hooks with a fallback rather than hooks alone,
one "needs you" view across agents and CI,
cleanup that never loses unpushed work,
and ACP alongside the TUI, with one difference:
a docket session can move between the TUI and ACP, because both work on the same harness session.


## Direction

docket keeps the goals of a project, each with its workspace (a worktree per repository),
the agent sessions working on it, and its PRs and CI.
A background process, `dk serve`, hosts sessions over ACP by default,
follows the sessions it does not host (TUIs in my panes, the harnesses' background processes),
and emits events that commands I configure act on.
I manage goals from the command line with `dk ls`, `dk show`, and `dk reply`;
going deep is the harness TUI's job, and docket hands a session over to it.
Revised 2026-12-16: the web UI is the main place I work with agents, going deep included,
and the harness TUI is a fallback (see [vision.md](vision.md)).

The design is in [specs/docket.md](specs/docket.md).

## Decisions

Decided 2026-12-14 unless dated otherwise.
Where a decision was revised, the revision says what changed and why.

- **The tool is called docket** (2026-12-15),
  with `dk` as the shorthand command, in its own repository.
- **A goal is declared explicitly** and usually ends with a merged PR.
  Research and one-off sessions stay off the list.
- **A session belongs to the goal whose folder it runs in** (2026-12-15).
  Sessions docket did not launch count too.
  Revises "the tool launches sessions":
  launching stays the convenient way in,
  but a resume typed by hand or a session an agent started must not hide from the list.
- **One build, not two versions** (2026-12-15).
  ACP and `dk serve` are part of the first build.
  Revises "no background process yet" and "ACP stays out of v1".
- **Sessions are hosted over ACP by default** (2026-12-15);
  `dk run --tui` starts the harness's TUI in the pane I run it from instead.
  Revises "the tool does not host sessions":
  it hosts none in terminals, so there is still no hidden set of panes for sessions to hide in.
- **`dk serve`, one per user**, serves every project (2026-12-15);
  goal lists stay per project.
  A foreground ACP chat without it was rejected:
  no walking away from a running turn, and nothing for a later web frontend.
- **High-level management from the command line** (2026-12-15):
  `dk ls`, `dk show`, `dk reply`.
  No chat interface and no dashboard in the first build;
  diving deep is the harness's concern.
  Revised 2026-12-16: the web UI is the main place I work with agents, going deep included;
  the harness's TUI is a fallback and may be dropped later.
  The harness is becoming a detail (see [vision.md](vision.md), The bet),
  so the conversation docket shows is what lasts. The CLI stays for managing goals.
- **The goal view shows each session's last message** and any open request.
  Revised 2026-12-16 for the web UI, which I now prefer for working:
  it shows each session's whole conversation, read from the harness's store; the CLI keeps the last message.
  An agent's last message alone did not say whether it was still working in the background.
- **One writer per session.**
  A session runs in one place at a time:
  moving it means it stops in one place before it continues in another,
  unless the harness itself lets several clients share a session,
  as opencode's service does for its TUIs.
  Sessions docket hosts never share: `opencode acp` runs its own server (checked 2026-12-15).
- **Claude Code and opencode, with a focus on ACP** (2026-12-15).
  pi waits, but nothing in the design may rule it out.
- **A project commits to one harness** (2026-12-16).
  `harness` in `docket.toml` is the only harness docket starts, reads, and lists in the project;
  sessions of other harnesses in its goal folders are ignored, and there is no per-session override.
  Moving a project's goals and sessions to another harness is out of scope.
  Narrows "any harness": nothing ties me to one harness across projects, but each project picks one.
  Watching every installed harness read-only was considered and rejected:
  I want the project to commit, and accept that a session I start in another harness is invisible.
- **Session state is kept current by `dk serve`** (2026-12-15)
  from the ACP streams and the harnesses (`claude agents --json`, opencode's service).
  A Claude Code hook only reports that a session waits on me.
  Revises "hooks write state into `.goal/`": nothing would correct a record a killed session left stale.
- **The Claude Code hook goes into `~/.claude/settings.json`** (2026-12-15),
  installed by `dk setup` after I confirm.
- **`dk reply` reaches only sessions hosted by docket** (2026-12-15).
  It never types into a pane, which may show a permission menu or my half-written message.
- **Cancelling a running turn needs an explicit flag** (2026-12-15).
- **If `dk serve` crashes, the turn in flight is lost** (2026-12-15).
  The conversation up to that turn stays in the harness's store;
  the session is marked interrupted.
- **A permission request or question waits until I answer it** (2026-12-15),
  without a timeout or automatic rules.
- **ACP adapters are pinned** to versions docket was tested with (2026-12-15).
- **Events with command handlers** (2026-12-15).
  docket emits events and runs the commands I configure, with the event as JSON on stdin,
  like Claude Code's hooks, so docket needs no plugin system.
  A macOS notification is the built-in default handler.
- **The tool creates a goal's worktrees** (2026-12-15),
  one per repository named in `dk new`, on a branch named after the goal.
  Agents may still add worktrees.
- **`dk new <slug> <text>` writes `<text>` into `GOAL.md`** (2026-12-15).
  Fetching the ticket can come later.
- **`dk new` succeeds fully or leaves nothing** (2026-12-15).
  The base is the forge's current default branch (`git remote set-head origin --auto`),
  which may be `develop`, with an override per repository.
  If the fetch fails, `dk new` stops rather than use a stale local branch.
- **`dk done` refuses while work could be lost** (2026-12-15):
  uncommitted or unpushed work, an open PR, or a running session.
  `--force` goes on anyway.
  It removes the worktrees and branches, moves `GOAL.md` and `.goal/` to `goals/.archive/<slug>/`,
  and keeps the conversations in the harnesses' stores.
- **Worktree setup through `.worktreeinclude`** (2026-12-15),
  the convention Conductor, Kepler, and Claude Code's desktop app share.
  No setup script: agents set up the rest themselves.
  Revised 2026-12-16: overlays and a setup script (below) set up worktrees;
  `.worktreeinclude` stays for repositories that are checkouts, and bare ones have nothing for it to copy.
- **Repositories are bare clones** (2026-12-16), `repositories/<repo>.git`, added with `dk repo add <url>`.
  Every change happens in a goal's worktree; there is no checkout beside them to drift or to work in by mistake.
  Checkouts in `repositories/<repo>/` keep working.
  The cost: going deep in one repository also happens in a goal.
- **Overlays set up a goal's worktrees** (2026-12-16).
  The project keeps the files a repository's worktrees need and git does not have,
  such as `.env.local`, in `overlays/<repo>/`.
  `dk new` links each file into every new worktree, copies those named `*.copy` (without the suffix),
  and then runs `overlays/<repo>/setup.sh` if there is one.
  docket adds the files to the repository's excludes, so they are never committed
  and never count as uncommitted work.
  Revises "No setup script": some repositories need dependencies installed or a database seeded
  before an agent can test anything, and the agent should not have to work that out each time.
- **Each goal gets a port offset** (2026-12-16), 100, 200, and so on, unique among the project's open goals.
  `setup.sh` and every session docket starts get it as `DOCKET_PORT_OFFSET`,
  so goals running dev servers side by side do not collide on ports.
  What to do with it is the repository's business.
- **Per-goal MCP servers and skills wait** (2026-12-16).
  Choosing for each goal which of the project's MCP servers and skills its sessions get was considered
  and left for later. The agent context still comes from the project root.
- **`GOAL.md` stays freeform** (2026-12-16): no template.
- **Rust** (2026-12-15).
  Handlers are commands, so in-process TypeScript plugins are not needed,
  and ACP has an official Rust crate.
- **Repository-local agent configuration is not picked up at first.**
  Sessions start in the goal workspace and miss a repository's own `AGENTS.md`.

## Checked

Tested on 2026-12-15 with Claude Code 2.1.347, on a throwaway repository and worktree.

- **opencode joins a running session** with `opencode -s <id>`: I have done it before.
- **`claude rm` leaves a goal's worktree alone.**
  A background session started in a worktree runs there and creates no worktree of its own;
  `claude stop` and `claude rm` left the worktree in place, whether it was clean or had uncommitted work.
- **Claude Code's `--bg` chooses its own session ID** and ignores `--session-id`,
  so the tool records the ID `claude --bg` prints.
  Interactive sessions do accept `--session-id`.
- **Claude Code asks once per repository to trust a folder** before `claude --bg` runs in it.
  A worktree inherits the trust of its repository, so a goal workspace made of worktrees of
  already trusted repositories needs no prompt; a fresh clone does.
- **The last message can be read from the transcript**
  (`~/.claude/projects/<folder>/<session-id>.jsonl`),
  and `claude agents --json` lists interactive and background sessions with their status.
- **Replying to a Claude Code session from outside its TUI**:
  - *Open in a tmux pane*: typing into the pane (`tmux send-keys`) works, as if I had typed it.
  - *Not running anywhere*: `claude -p --resume <id> "<reply>"`, or `claude --bg --resume <id> "<reply>"`,
    continues the same session.
  - *Background session*: `claude stop <id>`, then `claude --bg --resume <id> "<reply>"`,
    continues the same session under the same ID, with the options it was started with.
    Passing other flags, such as `--model`, starts a copy instead.
    Resuming without stopping it first also starts a copy.
  - *Never resume a session that is open in a TUI.*
    A headless `claude -p --resume` while the TUI was open wrote its turn into the same transcript,
    the TUI never saw it, and the TUI's next turn branched from the same earlier message:
    the conversation silently forked.
    This confirms one writer per session.

So a reply from the goal view depends on where the session lives:
type into its pane, wake it in the background, or resume it headless.
Claude Code has no command to send a message into a running session.
Typing into a pane was later dropped (decided 2026-12-15):
a pane may be showing a permission menu or a half-written message.

Tested on 2026-12-15 with opencode 2.4.5 and `@agentclientprotocol/claude-agent-acp` 0.117.1,
through a minimal ACP client, in a throwaway folder.

- **opencode's TUIs connect to a shared background service by default**
  (`opencode service status`), which `opencode api` and `opencode session list` query.
  No `opencode serve` is needed to read their state.
- **ACP sessions are the harness's own sessions.**
  A session started over ACP appeared in `opencode session list`,
  and under `~/.claude/projects/` for Claude Code.
- **One session works through ACP and the CLI in turn.**
  Claude Code: a session started over ACP was continued by `claude -p --resume <id>`,
  then loaded back over ACP (`session/load`), which saw the turn the CLI added.
  opencode: `opencode run -s <id>` continued a session started over ACP.
- **Both adapters advertise** `loadSession` and session `list`, `resume`, `close`, and `fork`.
- **From the ACP documentation, not tested:**
  the client starts the agent as a child process over stdio;
  a remote transport over HTTP is a draft;
  agents asking the client a question (`elicitation/create`) is based on an MCP release candidate;
  ACP says nothing about two clients on one live session.

Tested on 2026-12-15 with Claude Code 2.1.347 and `@agentclientprotocol/claude-agent-acp` 0.117.1.

- **The Claude Code adapter loads the project's `CLAUDE.md` and runs its hooks**, as the CLI does.
  In a folder Claude Code has never trusted, neither the adapter nor `claude -p` loads the project's `CLAUDE.md`,
  without a warning.
- **Claude Code's questions arrive over ACP as `elicitation/create`**:
  a form with the question, the options and their descriptions, and an "Other" text field.
  The client must advertise elicitation support.
- **A plain folder inside a trusted folder needs no trust prompt**:
  the interactive `claude` opened in it directly.
- **`.worktreeinclude` is a shared convention**, not Kepler's own:
  Conductor, Claude Code's desktop app, and standalone tools read it.
  A file is copied when it is ignored by git and matches a pattern, in `.gitignore` syntax.

Tested on 2026-12-15 with opencode 2.4.5, through a minimal ACP client, in a throwaway folder.

- **`opencode acp` does not use the shared background service.**
  It starts a private server (`opencode serve --stdio --port 0`) on the same session database,
  and rejects `--server`.
  The shared service can read a session started over ACP,
  but its event stream does not show that session's turns.
- **A CLI turn on a session held open over ACP did not fork it**:
  the ACP client's next turn knew what the CLI turn added.
  The ACP client got no notification of that turn, so its view was stale until then.
  Two turns at once were not tested.
- **The service's event stream (`GET /api/event`) carries what docket needs for TUI sessions**:
  `session.execution.started`, `.succeeded`, `.failed`, `.interrupted`, `session.idle`,
  `permission.asked`, `permission.replied`, `form.created`, and `form.replied` for questions.
  The API also lists active sessions (`GET /api/session/active`)
  and open permission requests (`GET /api/permission/request`).
