# Changelog

All notable changes to this project will be documented in this file.

## [0.1.0] - 2026-12-17

First release, for trying docket out day to day.

### Added

- Goals with a workspace per goal: `GOAL.md` and a worktree per repository (`dk new`, `dk add`, `dk done`).
- Hosted Claude Code and opencode sessions over ACP, started with `dk run` and answered with `dk reply`.
- Sessions found in a goal's folder even when docket does not host them, including TUIs in your own panes.
- `dk ls` and `dk show`, with the goals waiting on you first, and PR and CI state from `gh` or `glab`.
- A web UI served by `dk serve` and opened with `dk web`.
- Events with macOS notifications and `[[on]]` commands.
- `dk cd` and tab completion for goal and repository names through `dk shell-init`.
