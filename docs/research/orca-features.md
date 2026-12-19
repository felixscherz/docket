# Orca's features against docket

Dated 2026-12-19. Orca's CLI (its `orca-cli` skill, `orca --help` and the automations reference) was read against
[../vision.md](../vision.md), the specs and [../decisions.md](../decisions.md), to find what could make sense for
docket at this stage. Closing sessions as done came from Orca too and was built the same day
([../specs/gui.md](../specs/gui.md), "Done"). What I decided about each feature is under "My verdict"; the decisions
are in [../decisions.md](../decisions.md) and the open design in [../open-questions.md](../open-questions.md) (10).

## Candidates

1. **A status line per workspace** (`orca worktree set --comment`, `--unread`). Agents set a short status at
   checkpoints; it shows on the workspace's card. For docket: a free-text note in `workspace.toml`,
   `dk ws note`, an event, a line in the sidebar; not Orca's fixed statuses, which track tickets.
   **My verdict: deferred.** An agent in a workspace does not know docket started it; telling agents about `dk`
   when they run comes first.
2. **One view of work in flight** (`orca worktree ps --since`). Each workspace with its project, owner, PR and issue,
   and every agent with its last prompt and reply. For docket: `dk ps`, from files that already exist.
   **My verdict: deferred, kept for later.** It needs a definition of what makes work "in flight".
3. **Links on a workspace and a reverse lookup** (`orca reference add/remove/find`). PR and issue URLs attached to a
   worktree; `reference find` returns the worktrees and agents that own one. For docket, a bot woken by a CI failure
   on a PR could find the workspace working on it. **My verdict: yes, to design well:** URL matching first class
   (a PR link finds the workspace that works on it), perhaps with tags and a search over them.
4. **Search over transcripts** (`orca search`). One index over every agent's transcript. For docket: a scan of the
   session logs it already writes. **My verdict: deferred.** It is worth it if it searches every session of a
   harness, also those started outside docket. ACP has no search, so launchers would need a search interface of
   their own; that could become an onboarding bridge into docket.
5. **Schedules and timed wake-ups** (`orca automations`, with a precheck, run history, and a choice between the
   bot's chat and a new one per run). **My verdict: yes, as a trigger**, designed with triggers.
6. **A workspace from an existing branch or PR** (`orca worktree create --pr`, `--base-branch`). Today
   `dk ws new` stops when the branch exists. **My verdict: good, needs design** of workspaces: which branches a
   workspace may use, and that deleting it leaves a branch it did not create.

Already possible with existing mechanisms: Orca's cleanup rules are an `[[on]]` handler on the PR event running
`dk ws rm`; port offsets cover Orca's ports, a GUI link aside.

## What does not fit

**My verdict: agreed, these are non-goals**, except the embedded browser and diff tabs.

- Orchestration runs, tasks, dispatches and decision gates: structured coordination between agents.
- Fixed workspace statuses (`todo`, `in-review`, `completed`): tracking goals or owning tickets.
- Driving agents through `terminal send/read/wait --for tui-idle`: wrapping harness TUIs.
- Slack, Gmail, Calendar, Drive, Linear and Jira commands, and bot connectors: outside integrations, which are a
  bot's MCP servers and CLI tools.
- `account add/select` and per-harness agent hooks: configuring harnesses.
- Choosing chat or CLI per agent, `claude-teams`: the harness is a detail.
- Plugins and artifact publishing: product surface outside docket's mechanisms.
- Paired environments, `serve`, idempotent retries: the several-machines stage, revisited with the topology.
- The embedded browser, computer use, the emulator, and file and diff tabs: out while the GUI runs in a browser;
  **I may revisit the embedded browser and diff tabs once docket is a GUI app** rather than a page.
