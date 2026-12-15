# docket

Track goals, not sessions.

docket keeps a list of the goals in flight in a project,
each with its own workspace (a worktree per repository),
the agent sessions working on it, and its PRs and CI.
It shows which goal waits on me,
takes me to a goal's sessions and code,
and cleans up when the goal is done.
It hosts agents (Claude Code, opencode) over ACP (the Agent Client Protocol),
so I can follow and answer them from the command line,
finds any session running in a goal's folder, including the TUIs in my own panes,
and hands a session over to its harness's TUI when I want to go deep.

The command is `docket`, with `dk` as a shorthand.

Status: design. No code yet.
See [docs/direction.md](docs/direction.md) for the problem and the decisions,
and [docs/specs/docket.md](docs/specs/docket.md) for the design.
