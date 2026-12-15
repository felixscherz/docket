# Agent instructions

docket tracks a project's goals, their workspaces, and the agent sessions working on them.

## Read before working

- [docs/direction.md](docs/direction.md): the problem, the agreed direction, the decisions so far,
  and what was checked about the harnesses.
  Read it before designing or building anything.
  Its decisions stand until the user changes them.
- [docs/specs/docket.md](docs/specs/docket.md): the design to build.
  Follow the design skill's rules for building from a spec: build it only once its status is `Accepted`.

## Build and test

- `cargo build`, `cargo test`, `cargo clippy --all-targets`.
- The tests run the real `dk` binary in a throwaway environment (`tests/common/mod.rs`):
  temporary state and config folders, repositories with bare remotes,
  the fake ACP agent (`dk __fake-agent`, `src/fake_agent.rs`) as adapter,
  a fake forge (`DOCKET_FAKE_FORGE`), and a fake `claude agents` (`DOCKET_CLAUDE`).
- `cargo test --test e2e -- --ignored` runs against the real adapters; it spends tokens.
- Every `NORMATIVE` requirement in the spec has a test; keep it that way.

## Terms

- **Project**: a directory with its repositories, agent configuration, and its own list of goals.
- **Goal**: something the user declares explicitly, usually from a ticket, done when its PR merges.
- **Goal workspace**: the goal's folder, with `GOAL.md` and a worktree per repository.
- **Session**: one agent session working in a goal's folder, in any harness, hosted by docket or not.
