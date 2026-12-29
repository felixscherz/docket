# Instances: working on docket in docket

Status: Implemented
Date: 2026-12-23

How agents that docket hosts can build, run and break a docket of their own, without reaching the one that hosts them.

## Background

I want to develop docket with docket: a bot makes workspaces of docket's repository and starts agents there. Those
agents must run what they build, `dk serve` and the GUI included. Today nothing keeps that away from the docket I use:

- **Which docket a `dk` talks to is decided by the environment only.** Every build uses the same default folders, and a
  session inherits `DOCKET_STATE_DIR` when its `dk serve` was started with it. So `target/debug/dk` in a session
  talks to my docket.
- **A development build can take over.** Tried on 2026-12-23 in a throwaway folder: with `DOCKET_SESSION` set,
  `dk serve` refuses to start, but a development build's `dk serve restart` stopped the running host and started
  itself in its place, on the same state folder.
- **An agent cannot run its own `dk serve` at all**, since `dk serve` and `dk-web` refuse to start when
  `DOCKET_SESSION` is set, even with folders of their own.
- **New bots and projects go to `~/.docket`**, whichever state and configuration folders are set.
- **Two GUIs share a cookie.** `dk_token` is set for `127.0.0.1`, and cookies do not separate ports, so opening an
  agent's GUI logs me out of mine.
- **Two hosts can share a project or bot.** Each `dk serve` marks running sessions as interrupted and ends running
  setups in every space of its inventory when it starts. An agent's host that lists my project would do that to my
  sessions, whatever its state folder is.

## Goals and non-goals

Goals:

- An agent that builds docket and runs it in the obvious way reaches a docket of its own, without being told how.
- It cannot stop, replace or change my docket by mistake with a build of its own.
- It still reaches my docket with `dk`, to report back.
- Agents in different workspaces do this at once without meeting each other. Agents in one workspace share one.

Non-goals:

- **Security against an agent that means harm.** Agents run as me and can write any file of mine. This prevents
  mistakes.
- **Mistakes that go around the build**: `cargo install`, `pkill dk`, or copying the binary out of `target/`.
  `AGENTS.md`
  forbids them; nothing stops them.
- **Isolating other software's state**: `~/.claude`, git credentials, the forge.
- **Named profiles**, such as a work and a private docket. The environment variables still allow it.
- **Updating my docket automatically.** I install a new version myself.

## Success criteria

- In a session of my docket, in a workspace of docket, `cargo build --workspace`, `target/debug/dk serve restart`,
  `target/debug/dk bot new x --role y` and `target/debug/dk-web` all work, and my docket's processes,
  `config.toml`, bots and projects are unchanged afterwards.
- In the same session, `dk session show` shows that session in my docket.
- Two workspaces doing this at once each see only their own bots and sessions.
- Three agents have built features of docket for a week in docket, and I never had to repair my docket.

## Reasoning

- **The binary decides, not the environment.** Agents forget to source a file, and a session inherits variables. What
  an agent just built is under `target/`, however it is started; what I use is installed. That difference is always
  there.
- **One address, as Docker has.** Every command except starting the daemon needs only its socket, so `DOCKET_SOCKET`
  says
  which docket is meant, as `DOCKER_HOST` does. The folders are the daemon's own business, like `dockerd --data-root`,
  and are no longer inherited by its sessions.
- **The address alone is not enough.** Every session inherits it, and it names my docket. So a development build follows
  it only to a daemon of its own build.
- **Containment over ownership marks.** A development instance only works with what is inside its own folder. Marking
  each project and bot with its owner would cover more, but adds a state that goes stale when I move my docket.
  A lock the running host holds on each space would not go stale; it is the next step if containment is not enough.
- **The development folder is outside the worktree.** Inside it, commands in a project there would find the
  `.docket/workspace.toml` of my docket's workspace further up and act on my project, and agents there would load
  docket's own `AGENTS.md`. It would also exceed the 104 bytes macOS allows for a socket's path.
- **Identity belongs to an instance.** `DOCKET_SESSION` names a session of one docket. To any other docket it is noise,
  and it is the reason an agent cannot start a host of its own.

## Alternatives considered

- **Instructions in `AGENTS.md` and a script that sets the variables.** No code, and good enough for the first days,
  but one forgotten `source` reaches my docket.
- **`[env]` in `.cargo/config.toml`.** Works for `cargo run` and `cargo test`, not for `target/debug/dk`.
- **`cfg!(debug_assertions)` to recognise a development build.** Misses `cargo build --release`.
- **A container or a second macOS user per workspace.** Real isolation, but no Mac app, a second login for every
  harness, and slow builds. It belongs to sandboxed workspaces ([open-questions.md](../open-questions.md), 1).
- **A binary `docketd` of its own.** Clearer in `ps`, but a second thing to build, install and keep at the same version
  as `dk`. `dk serve` is the daemon, as `dk-web` is the GUI.
- **Passing the state and configuration folders to sessions**, with a third variable to tell inherited from chosen
  ones. An earlier draft; three variables for what one address says.
- **`dk --instance <name>`.** Useful for profiles, but the agent would have to remember it.

## Design

### The primitives

- **Daemon** (new name for what the specs call the host): the running `dk serve`. It hosts the sessions, and everything
  else (`dk`, `dk-web`, `dk acp`, the app) is a client of it.
- **Instance** (new): what one daemon owns: a state folder, a configuration folder, and the bots, projects and sessions
  it knows. One instance has at most one daemon.
- **`DOCKET_SOCKET`** (new): the address of a daemon, the path of its `dk.sock`. It says which docket a client talks to.
- **Development build** (new): a `dk` or `dk-web` that runs from Cargo's target folder. Any other is **installed**.
- **Development instance** (new): the instance a development build uses by default. There is one per target folder, so
  one per worktree.

My docket is the instance of the installed `dk`. In a session, `dk` is the docket that hosts me, and
`target/debug/dk` is the docket I am building.

### What a daemon tells its children (NORMATIVE)

- `dk serve` gives every launcher, TUI, terminal, handler, hook and setup `DOCKET_SOCKET`, the absolute path of its
  socket, and its `bin` folder ([messages.md](messages.md), "Finding `dk`") first on `PATH`. It removes
  `DOCKET_STATE_DIR` and `DOCKET_CONFIG_DIR` from their environment.
- So an installed `dk` in any of them reaches the instance it runs in, a development instance included.
- Before it listens, `dk serve` writes `instance.toml` in its state folder, with `binary` (its canonical path) and
  `config` (its configuration folder), and fails to start when it cannot. The file stays when it stops.

### Seeing which docket it is (NORMATIVE)

- `dk serve status` prints the instance (`installed`, or the development instance's name), the socket, the daemon's
  process ID, version and binary, its configuration folder, and what chose it: `DOCKET_SOCKET`, `DOCKET_STATE_DIR`,
  `development build` or `default`. `--json` gives the same. When no daemon answers, it prints what is known, says so
  and exits 1.
- A development build that uses its development instance prints `dk: development docket <name>` on stderr first, for
  every command except docket's internal ones, whose names start with `__`, and `dk skill`, which uses no docket.
- `dk serve is not running; start it with dk serve` also names the socket that was tried.

### Which instance a `dk` uses (NORMATIVE)

- A binary is a development build when its canonical path is inside the target folder it was built in, whose path is
  recorded in the binary at build time, or when a parent folder holds Cargo's `CACHEDIR.TAG`. That folder is its target
  folder. (Cargo writes the tag only into a target folder it created itself, so the tag alone is not enough.)
- **Starting a daemon** (`dk serve`) never reads `DOCKET_SOCKET`; it uses folders. An installed `dk` finds them as in
  [spaces.md](spaces.md). A development build uses `DOCKET_STATE_DIR` and `DOCKET_CONFIG_DIR` when set, else its
  development instance, and ignores `XDG_STATE_HOME` and `XDG_CONFIG_HOME`.
- **Every other command**, `dk serve stop`, `restart` and `status` included, is a client. An installed client uses
  `DOCKET_SOCKET`, else `dk.sock` in its state folder. A development build uses `DOCKET_SOCKET` only when the
  `instance.toml` beside that socket names a binary in its own target folder; otherwise it ignores it and uses `dk.sock`
  in the state folder it would start a daemon on. What a client needs besides the socket (`serve.log`, the GUI's
  token) is in the socket's folder. `dk serve restart` starts the daemon on the instance it stopped, with the
  configuration folder in its `instance.toml`. It starts the `dk` that was called, except that an installed `dk` acting
  on an instance whose `instance.toml` names a development build starts that build, and fails, stopping nothing, when
  the build is gone: `the development build <path> of this docket is gone; build it again, or stop this docket with
  dk serve stop`.
- `dk debug paths` shows the configuration folder in the `instance.toml` beside `DOCKET_SOCKET` when the client uses
  that socket, since a session has no folder variables.
- For a development build, both folder variables are set or neither, else it fails:
  `set both DOCKET_STATE_DIR and DOCKET_CONFIG_DIR, or neither`. They must be in the same parent folder, which is then
  the **instance folder**, else it fails: `DOCKET_STATE_DIR and DOCKET_CONFIG_DIR must be next to each other`. So a
  state
  folder of its own never goes with my configuration.
- A development build given folders refuses, exits 1 and changes nothing when the state folder's `instance.toml` names a
  binary outside its target folder, or when either folder is the one an installed `dk` uses without variables:
  `this dk is a development build (<path>); <folder> belongs to the installed docket. Unset DOCKET_STATE_DIR and
  DOCKET_CONFIG_DIR to use its own instance`.
- An installed `dk` is not restricted, so I can look into a development instance:
  `DOCKET_SOCKET=~/.docket/dev/<name>/state/dk.sock dk bot ls`.

### The development instance (NORMATIVE)

- Its instance folder is `~/.docket/dev/<name>-<hash>/`, with `state/`, `config/`, `bots/` and `projects/`. `<name>` is
  the name of the
  folder that holds the target folder, cut to 24 characters, and `<hash>` 8 hex characters of a hash of the target
  folder's path. The file `source` in it holds the path of the folder that holds the target folder.
- When it has no `config.toml`, the first command that needs it writes one: `bots_dir` and `projects_dir` in the
  instance, no notification handlers, and the harness `fake`, which is the fake agent of the tests. A real harness is
  chosen per session or in that file. A development build whose folders are set by the variables writes the same file
  when there is none.
- A development build's `bots_dir` and `projects_dir` are `bots/` and `projects/` in its instance folder when the
  configuration does not set them.
- **A development build works only with what is inside its instance folder**, also when the folder variables are set.
  Adding a project, bot or repository clone outside it is refused:
  `<path> is outside this development instance (<folder>)`. An entry
  outside it in `config.toml` or `docket.toml`, written by hand, is listed as unreadable with that reason, and
  `dk serve` does nothing with it. One repository or workspace folder outside it in a `docket.toml` makes the whole
  project unreadable. Paths outside it in a project's `.docket/workspace-folders`, and workspaces whose `workspace.toml`
  names a project or clone outside it, are ignored in the same way. Finding a project or space from the current directory stops at the folder's edge,
  so inside my docket's workspace a development build finds none, and one has to be named.
- A repository can still be cloned from any URL, `file://` included.

### Whose session (NORMATIVE)

- When `DOCKET_SOCKET` is set and is not the socket a `dk` or `dk-web` uses or would listen on, that process drops the
  identity
  variables of spaces.md before anything else. So in a session of my docket a development build has the caller `me`,
  no current session, and may start `dk serve` and `dk-web`.
- Within its own instance, `dk serve` and `dk-web` refuse to start in a session, as today.
- `dk serve stop` and `dk serve restart` are refused when `DOCKET_SOCKET` is the daemon they would act on, in a
  session as in a docket terminal: `dk serve <action> would end the <session or terminal> it runs in; run it outside
  docket`.
- The daemon checks this too: `dk serve` refuses a stop request whose `ctx.session` is one of its own sessions. This
  also
  stops builds from commits older than this spec, and builds that broke the checks above. It does not cover their other
  commands, so agents start only from commits that have this.

### The GUI of a development build (NORMATIVE)

- `dk-web` names its cookie `dk_token_<port>`.
- A development build's `dk-web` takes a free port when `--port` is not given, and the page shows the instance's
  `<name>` (else the name of its instance folder) in its title and in a bar at the top, so I never mistake it for mine.
- An installed `dk-web` that shows a development instance shows the bar and the title too.

### Cleaning up

- NORMATIVE. `dk serve` and `dk-web` of a development instance stop within a minute of the folder in `source`
  disappearing, so
  deleting a workspace leaves no host behind. `cargo clean` does not end it.
- NORMATIVE. When a development build starts `dk serve`, it removes every folder in `~/.docket/dev/` whose `source`
  names a folder that is gone and whose `dk.sock` nobody answers on. A folder without that file is left alone.

### docket as a project

- `docket.toml` is committed in this public repository, as `dk init` writes it, with generic names only: the repository
  `docket` and relative paths, no launcher, account or customer name. It names no `base`: work starts from the
  repository's default branch, `main`.
- Workspaces start from `origin/main`, so only what is pushed reaches them.
- My clone is where I merge and install. No agent works in it.
- Each workspace has its own target folder. A shared `CARGO_TARGET_DIR` would give all of them one instance.
- My docket is updated only by me, outside docket, from a commit whose tests pass: `cargo install` for both binaries,
  then `dk serve restart`. Running turns are lost, and sessions resume on the next message. Going back is installing
  the earlier commit.
- `AGENTS.md` says: `dk` is the docket that hosts you, for reporting back; test with `target/debug/dk`; never run
  `cargo install`, `pkill` or `killall` on docket, and never copy a build out of `target/` to run it.
- The first version with this has to be installed as my docket before agents start hosts in it. Until then its sessions
  have no `DOCKET_SOCKET`.

### What this changes in other specs

- spaces.md, "The host": the refusal of `dk serve` in a session is per instance; the variables gain `DOCKET_SOCKET`,
  children no longer get the folder variables, and "the host" is called the daemon.
- messages.md, "Finding `dk`": `bin` is first on `PATH` for terminals, handlers, hooks and setups too.
- gui.md: the refusal of `dk-web` likewise, the cookie's name, and the default port of a development build.
- app.md: an app run from a target folder uses its development instance, and needs its own bundle identifier.
  `dk __notify` is a handler without the state folder in its environment now, so it finds `app.sock` beside
  `DOCKET_SOCKET`.

### How it is verified

Rust tests copy `dk` out of the target folder to act as the installed one, start a host with it, and run the
development build against it with and without its folders in the environment. The harnesses of the Rust and browser
tests drop `DOCKET_SOCKET`, so they also pass when run in a session; tests that compare a session's whole environment
expect the new variable. Tests of the default development instance need a short `HOME`, for the socket's path. The rest
follows the statements above.

## Revisit when

- An agent reaches my docket by a way this does not cover, such as running `cargo install`.
- I want several instances for their own sake, such as work and private.
- Agents need real harnesses in development instances so often that `fake` as the default is in the way.
- Workspaces become sandboxes, which may make the development instance unnecessary.

## Open questions

None that hold up building. It builds on "Finding `dk`" of messages.md, which must be merged first.

## Changes

- 2026-12-29, with [machines.md](machines.md): a development instance links only to development instances.
- 2026-12-23, before building: workspaces start from `origin/main` instead of `origin/ade`, and `docket.toml` names no
  `base`. `ade` was merged into `main`, which is the repository's default branch.
- 2026-12-23, before building, from reading the spec against the code: which `dk` a restart starts and with which
  configuration folder; what `dk debug paths` shows in a session; no development line for internal commands; the
  starter configuration and default folders also when the folder variables are set; containment for
  `.docket/workspace-folders` and `workspace.toml`, and what one repository outside does to its project; the bar in an
  installed `dk-web`. The spec was silent or unclear on each.
- 2026-12-23, while building. Adaptations, none of which changes the design:
  - `instance.toml` also has `target`, the target folder of a development build, so that an installed `dk` knows a
    development instance without looking at the build.
  - `dk ws rm <path>` takes any workspace's folder, so a development build checks it like an added one.
  - A development instance's folder and `source` are made when something is first written there, not when it is only
    asked about: `dk serve status` makes nothing.
  - The name of a development instance is shown without its hash.
  - The bar and the title are in the page `dk-web` serves, not drawn by its script.
- 2026-12-23, with [awareness.md](awareness.md): no development line for `dk skill`, which uses no docket.
