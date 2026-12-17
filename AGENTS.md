# Agent instructions

docket tracks a project's goals, their workspaces, and the agent sessions working on them.

## Read before working

- [docs/vision.md](docs/vision.md): what docket is for, where it is going, and what it will not do.
  Read it before designing a feature and whenever a task raises a question of scope.
- [docs/direction.md](docs/direction.md): the problem, the agreed direction, the decisions so far,
  and what was checked about the harnesses.
  Read it before designing or building anything.
  Its decisions stand until the user changes them.
- [docs/specs/docket.md](docs/specs/docket.md): the design to build.
  Follow the design skill's rules for building from a spec: build it only once its status is `Accepted`.

## Build and test

- `cargo build`, `cargo test`, `cargo clippy --all-targets`.
  `build.rs` runs `npm ci` (first time) and `npm run build` in `web/`, and `src/web.rs` embeds `web/dist`;
  `DOCKET_SKIP_WEB_BUILD=1` builds without the web UI.
- The web UI is a React and TypeScript app in `web/`, built with Vite.
  `cd web && npm run dev` serves it with hot reload against the `dk serve` on port 7766
  (open `dk web --print`'s link once so the browser has the login cookie).
  `npm run typecheck` checks it.
- The tests run the real `dk` binary in a throwaway environment (`tests/common/mod.rs`):
  temporary state and config folders, repositories with bare remotes,
  the fake ACP agent (`dk __fake-agent`, `src/fake_agent.rs`) as adapter,
  a fake forge (`DOCKET_FAKE_FORGE`), and a fake `claude agents` (`DOCKET_CLAUDE`).
- `tests/web.rs` covers the web UI's HTTP side: access rules, progress, stale replies, read marks, live changes.
  The page itself has no automated tests yet; check changes to it in a browser.
- `cargo test --test e2e -- --ignored` runs against the real adapters; it spends tokens.
- Every `NORMATIVE` requirement in the spec has a test; keep it that way.
- `skills/dk/SKILL.md` teaches agents to use `dk`; change it with any command it describes.
  It is installed with `npx skills add . -g -s dk -a claude-code opencode`, not by `dk`;
  the installed copy does not follow edits, so reinstall it after changing the skill.

## Terms

- **Project**: a directory with its repositories, agent configuration, and its own list of goals.
- **Goal**: something the user declares explicitly, usually from a ticket, done when its PR merges.
- **Goal workspace**: the goal's folder, with `GOAL.md` and a worktree per repository.
- **Session**: one agent session working in a goal's folder, in any harness, hosted by docket or not.
