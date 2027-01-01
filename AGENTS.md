# Agent instructions

docket is an agentic development environment (ADE): I direct agent work through bots,
which create workspaces from my projects, start agents there over ACP and follow the work,
and I can go into any workspace myself. `dk` is its CLI.

docket was started over in December 2026. The earlier docket (goals, a web UI) is the tag `v0.1.0`;
it is inspiration, not something to keep or migrate.

## Read before working

- [docs/vision.md](docs/vision.md): what docket is for, where it is going, and what it will not do.
  Read it before designing a feature and whenever a task raises a question of scope.
- [docs/specs/](docs/specs/): the designs to build: [spaces.md](docs/specs/spaces.md) for the core,
  [projects.md](docs/specs/projects.md) for projects, checkouts and setup,
  [project-sessions.md](docs/specs/project-sessions.md) for sessions in a project folder,
  [icons.md](docs/specs/icons.md) for icons of bots and projects,
  [onboarding.md](docs/specs/onboarding.md) for making bots and projects in one step,
  [messages.md](docs/specs/messages.md) for messages between sessions,
  [follow.md](docs/specs/follow.md) for hearing when an agent's turn ends,
  [awareness.md](docs/specs/awareness.md) for how agents know about docket,
  [terminals.md](docs/specs/terminals.md) for terminals in spaces,
  [gui.md](docs/specs/gui.md) for the GUI, [office.md](docs/specs/office.md) for its office tab,
  [machines.md](docs/specs/machines.md) for several machines,
  [identities.md](docs/specs/identities.md) for several people on one docket,
  [app.md](docs/specs/app.md) for the Mac app, built in the phases of [app-phases.md](docs/specs/app-phases.md),
  [instances.md](docs/specs/instances.md) for working on docket in docket,
  [triggers.md](docs/specs/triggers.md) for bots that wake on a schedule or an outside event,
  [prs.md](docs/specs/prs.md) for the pull requests of a workspace,
  [groups.md](docs/specs/groups.md) for group chats with several bots.
- [docs/decisions.md](docs/decisions.md): what is decided and why, as dated entries.
  Read it when a spec's reasoning is not enough.
- [docs/open-questions.md](docs/open-questions.md): what is not decided yet.

## Where documents go

All of docket's design lives in this repository:

- `docs/vision.md`: changes only with my approval, in its own commit. When a decision or an accepted spec departs from
  it, propose the change to it in the same pull request.
- `docs/decisions.md`: a decision is added as a new dated entry; one that revises an earlier entry says so,
  and earlier entries are not edited. Accepting a spec adds an entry.
- `docs/open-questions.md`: questions still open; a question that gets settled moves to `decisions.md` or a spec.
- `docs/specs/<slug>.md`: designs to build.
- `docs/research/`: the dated background the ADE started from; not kept up to date.
- `docs/spikes/<name>.md`, with code and logs in `spikes/<name>/`: experiments and what they showed.
  This repository is public: in committed logs, replace private paths with `$SCRATCH` and `~`, and leave out
  traces that record my own configuration.

## Building from a spec

- Build from a spec only once its status is `Accepted`; otherwise ask first.
- Read it in full. Before building, list every ambiguity, gap or contradiction you find, including failure paths
  it does not cover, and settle them with me.
- Build `NORMATIVE` parts exactly as written. A heading ending in `(NORMATIVE)` covers its section;
  a paragraph starting with `NORMATIVE.` covers itself. Unmarked parts are guidance: adapt them where the code
  calls for it, and record each adaptation and its reason.
- A spec changes only with my approval. When building shows it is wrong, update it and record the change and its
  reason in its Changes section before building differently.
- Set the status to `Implemented` in the change that completes it.

## Guardrails

The vision and the decisions, as rules for every change. When a change breaks one, stop and ask me first; when I agree,
record it as a dated entry in `docs/decisions.md`. **CI** marks what a test checks (`tests/guardrails.rs`,
`docket-web/tests/page_requests.rs`, `scripts/check-docs.sh`); do not get around a check by weakening it.

What to build:

1. **A feature serves a goal in the vision**, and what is missing under "Now" goes before "Next" and "Later" unless I
   choose otherwise. A new spec has a section "Fit with the vision" (**CI**): the goal it serves, the non-goals it comes
   near, and the guardrails it bends.
2. **Mechanisms in docket, behaviour in skills.** When a role, a skill or an `[[on]]` handler can do it with the `dk`
   there is, docket does not.
3. **Not what will be absorbed.** Do not build what a harness or a model will likely do soon. What lasts is the view
   across harnesses and projects, my attention, workspaces and their lifecycle, and configuration I own as files.
4. **The forge is the only built-in integration.** Outside events come in through `dk`; what goes out is a bot's own MCP
   servers and commands.

How it is built:

5. **The harness is a detail.** Never build for one harness what ACP gives for all. Only the built-in launchers in
   `src/config.rs` know one by name (**CI**).
6. **Existing protocols over our own.** Agents are hosted over ACP, and docket never drives or reads a TUI. A spec that
   adds a protocol of docket's own says why ACP and AHP do not do.
7. **Everything is a command first.** The page and the app do nothing that `dk` cannot (**CI**), so bots can do what I can.
8. **Files are the source of truth.** Nothing I configure is only in the app or in the daemon's state, and writing files
   is enough to set up a bot.
9. **Nothing assumes one machine or one person.** Everything belongs to the machine it was made on, nothing is merged by
   name, no machine depends on a coordinator, and records say who did something.
10. **docket stays out of conversations.** What it tells an agent is the header of a message, the note for bots, and what
    a follow, a trigger, a wake-up or a group sends. Anything more needs a decision.
11. **docket keeps no secrets and opens no port beyond localhost.** Logins are those of `git`, `ssh`, the forge's CLI and
    the harnesses.
12. **A guard against mistakes is not protection.** Whoever can run `dk` on a machine can do everything there. Say which
    of the two a check is, and do not add permissions that look like a limit and are none.
13. **No backwards compatibility yet.** docket is not in a phase where it has to keep old configuration, records, commands
    or protocols working. Make the breaking change, without migrations, aliases or fallbacks, and say in the pull request
    what breaks.
14. **A spike is not a foundation.** Before a feature builds on a spike, the spike gets a spec.

## Build and test

- Rust, with the stable toolchain from `rust-toolchain.toml`, in a Cargo workspace: the core `docket` at the root
  (`dk`), and the GUI `docket-web/`, a library with the `dk-web` binary, which depends on the core and never the
  other way round. `cargo build --workspace`, `cargo test --workspace`, `cargo clippy --workspace --all-targets`.
- The Mac app `docket-app/` ([docs/specs/app.md](docs/specs/app.md)) is a Tauri app in a Cargo workspace of its own,
  which depends on `docket` and `docket-web` and shares the root's `target/`; nothing depends on it, and nothing at
  the root needs it. On macOS, after `cargo build --workspace`: `cargo test`, `cargo clippy --all-targets` in
  `docket-app/`. Its tests run the app's start-up through `docket-app __startup` and its
  notifications through `docket-app __notifications`, with a stub for macOS, against the real `dk`, its shortcuts through
  `docket-app __shortcuts`, and one opens the window, which needs a logged-in desktop; the rest of what needs a window
  is in `docket-app/CHECKLIST.md`, checked by hand. `scripts/install-app.sh` builds and installs it: never
  run it with its defaults in a session, which would replace the docket that hosts you; give it `--app-dir` and
  `--bin-dir` in a scratch folder.
- The GUI's page is Preact with htm, vendored in `docket-web/web/vendor/` (see its README), with no build step.
  Its browser tests are Playwright in `docket-web/e2e/` (`npx playwright test` after `cargo build --workspace`), in
  Chromium and in WebKit, the app's engine.
- The tests run the real `dk` binary in a throwaway environment, with a fake ACP agent and fake launchers,
  as each spec's "How it is verified" describes. They never call a real model.
- Every `NORMATIVE` requirement in a spec has a test; keep it that way.
- `cargo fmt` and `cargo clippy` run as pre-commit hooks and in CI (`.github/workflows/ci.yml`).
- CI tests pull requests on Linux only; macOS runs every night on `main` (`.github/workflows/macos.yml`). So run
  `cargo test --workspace` on the Mac before opening a pull request, and the app's tests when it changed.

## Working on docket in docket

In a session of docket, two dockets are in play ([docs/specs/instances.md](docs/specs/instances.md)):

- `dk` is the docket that hosts you. Use it to report back, never to try your changes.
- `target/debug/dk` is the docket you are building. Test with it, `dk serve` and `target/debug/dk-web` included: it has
  an instance of its own for this worktree, with a fake agent. `target/debug/dk serve restart` starts it with your
  latest build, and `target/debug/dk serve status` shows which docket it is. `target/debug/docket-app`, the Mac app,
  uses that instance too, and starts that `dk serve` when none runs.
- Never run `cargo install`, `pkill` or `killall` on docket, and never copy a build out of `target/` to run it. That
  would reach the docket that hosts you.

I update my own docket, outside docket, from a commit whose tests pass.

## Commits

- Commit messages are conventional commits (`feat:`, `fix:`, `docs:`, ...);
  the `commit-msg` hook in `.pre-commit-config.yaml` enforces it, and git-cliff builds release notes from them.
- Run `prek run --all-files` before committing.

## Terms

- **Project**: a folder with `docket.toml` and its repositories, listed in the inventory.
- **Workspace**: a folder made from a project for one piece of work, with a worktree per repository.
- **Bot**: a folder with `bot.toml`, a role in `AGENTS.md` and its own memory; a long-lived agent with a main session.
- **Identity**: who asks docket for something: a person, `user:<name>`, or a bot, `bot:<name>`.
- **Person**: the owner of a docket, or somebody in its `[people]`. A docket with others than its owner is shared.
- **For**: the person something is done for, or nobody, beside who it is **by**.
- **Space**: a workspace or a bot; the folder sessions run in.
- **Session**: one ACP session in a space.
- **Message**: text one session, or I, send to an address (a session or `bot:<name>`) with `dk send`; it says who sent
  it and where to reply.
- **Group**: a chat of mine with several bots, `group:<name>`. A bot takes part with a session of its own for it.
- **Mention**: `@<name>` in a group, which wakes that bot or notifies that person.
- **Wake-up**: a message a session asked docket with `dk wake` to send it once, at a time or when a command has ended.
- **Note**: the fixed text docket adds to a bot's system prompt, saying that it runs in docket and has `dk`.
- **Launcher**: the command that starts an ACP agent for a session; a harness is a launcher's name.
- **Daemon**: the running `dk serve`, which hosts the sessions; `dk`, `dk-web` and the app are its clients.
  Older specs call it the host.
- **Instance**: what one daemon owns: its state and configuration folders, and the bots, projects and sessions it knows.
  `DOCKET_SOCKET` says which daemon a client talks to.
- **Machine**: a daemon as others see it, with a name; usually a computer.
- **Link**: the connection between the daemons of two machines, mostly over `ssh`. The one that starts it dials.
- **Development build**, **development instance**: a `dk` run from Cargo's target folder, and the instance of its own it
  uses, one per worktree.
- **App**: docket's Mac app, which shows the GUI in a window of its own; one client of `dk serve` among others.
