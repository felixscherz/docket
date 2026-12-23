# Spike: a terminal in the GUI, hosted by dk serve

Date: 2026-12-19. Question: does a terminal into any workspace, in the GUI's tabs next to the chats, make docket
usable for real work the way it did Orca? This is a spike built into docket itself, not a design. It is meant to
be replaced once the test drive shows what the terminal should be, especially once a workspace can be a sandbox.

There is no spec. It is built into the core and the GUI so it can be used day to day, and it is marked as a spike
in the code (`src/terminal.rs`, the `term_*` requests, `TerminalView` in `docket-web/web/app.js`).

## Prior art

Orca's terminal is xterm.js in the renderer with node-pty in Electron's main process.
[ghostty-web](https://github.com/coder/ghostty-web) 0.4.0 (MIT, by Coder for their own agentic environment, Mux)
compiles libghostty's VT parser to WASM and puts an xterm.js-compatible API around it. The WASM is inlined
in one ES module, so it can be vendored like the page's other libraries with no build step.

## What it does

- **The terminal lives in `dk serve`, not in `dk-web`.** It outlives the page, `dk-web` restarts and clients, the
  same way sessions do, and the CLI can reach it. `dk-web` only relays.
- `term_new {space, project?, cols?, rows?}` starts `$SHELL -l` (that of `dk serve`, else `/bin/sh`) on a
  pseudo-terminal (`openpty`, the shell in its own session with the terminal as its controlling terminal).
  Its folder is the space and its environment is `dk serve`'s plus the space's `DOCKET_*` variables
  (`DOCKET_DIR`, `DOCKET_KIND`, `DOCKET_NAME`, `DOCKET_PROJECT_DIR`, `DOCKET_PORT_OFFSET`), `TERM=xterm-256color`,
  `COLORTERM=truecolor`, and `LANG=en_US.UTF-8` when unset. There is no `DOCKET_SESSION` or `DOCKET_STARTED_BY`,
  so `dk` in the terminal acts as me.
- Any space works: workspaces (only `active` and `setup_failed` ones), bots and available projects (the shell runs
  in the project folder).
- `term_attach {id}`, a streaming request like `attach`: `attached`, then the last 512 KiB of output, then live
  output as `{"type":"output","data":<base64>}`, and `{"type":"exit","code":…}`. The client sends
  `{"type":"input","data":<text>}` and `{"type":"resize","cols","rows"}`. Several clients can attach at once.
  The last resize wins.
- `term_ls` and `term_kill {id}` (SIGHUP to the shell's process group, SIGKILL after three seconds).
- A terminal ends when its shell exits, when it is killed, when its workspace is deleted (`dk ws rm` kills it
  with the sessions), or when `dk serve` stops. Events: `terminal.started` and `terminal.exited`.
- The `watch` snapshot gives each workspace, bot and available project its `terminals` (`id`, `created`, `by`).
- CLI: `dk term new <space>`, `dk term ls`, `dk term kill <id>`. There is no `dk term attach`.
- GUI: a `>_` button on each workspace, bot and project, and "New terminal" in the project tab, open a new terminal
  in a tab. Its terminals are listed under it,
  and clicking one opens its tab. Closing the tab leaves the terminal running; Kill ends it. After a reload, or
  when `dk serve` comes back, the tab attaches again and replays recent output.
- Vendored: `docket-web/web/vendor/ghostty-web.js` (see its README).

Tests: `tests/spikes.rs` (a shell over the socket: environment, folder, resize, replay to a second client, kill,
deletion) and `docket-web/e2e/tests/spikes.spec.js` (typing into the page, reload, exit). Also checked by hand:
`vi`, colours and Unicode render. Not tested: agent TUIs (Claude Code, opencode), mouse, copy and paste,
very large output.

## Questions to revisit when designing this

- **The sandbox is the workspace.** A terminal now runs on the host. Once a workspace can be a container that
  outlives its sessions (open question 1), the terminal should open inside it, so `term_new` becomes something the
  workspace's launcher or sandbox provides (`docker exec`, `ssh`), not a host shell. Should the terminal command be
  configurable per project, like launchers (`[terminal] command = [...]`)?
- **Persistence.** Terminals end with `dk serve`, which loses running commands on a restart or an upgrade.
  Keep them in a separate process per terminal (a small pty holder, or tmux/zellij/abduco), so `dk serve` can
  restart and reattach? This also decides what a terminal is on another machine (open question 2).
- **Is a terminal part of the workspace's state?** It is in memory only, so `dk ws ls` and files do not show it.
  "Files are the source of truth" would put a record in `.docket/terminals/`. Is it worth it for a shell?
- **Who is in the terminal?** `dk` there acts as me. If a bot opens a terminal (it can, through `dk term new`),
  should `DOCKET_STARTED_BY` be the bot's? Should a bot be able to read and type into terminals at all, or only
  me?
- **Environment.** The shell inherits `dk serve`'s environment, which as a login service can lack my PATH and
  locale. `-l` helps, but should the terminal get my login environment, the launcher's environment, or the
  project's (like `ocenv`, open question 6)?
- **The CLI.** There is no `dk term attach` for a terminal on the command line. With a pty holder or tmux it
  would come almost for free, along with attaching from another machine over ssh.
- **Terminals for sessions.** Orca's lesson is that a terminal next to an agent is what makes going deep work.
  Should a session's TUI handover (`dk session open`) open in a GUI terminal tab, so handing a session to its
  TUI does not need a separate terminal window?
- **Layout.** One terminal per tab. Splits, a terminal under a chat, and terminals that start a command
  (`npm run dev`, the workspace's `setup`) are not there yet.
- **libghostty on the server.** ghostty-web parses the VT stream in the browser. Parsing on the server too
  (libghostty-vt in `dk serve`) would allow a real screen snapshot on attach instead of a raw replay, and let
  bots read what a terminal shows. Is that worth a Zig/C dependency in the core?
- **Security.** The terminal is behind `dk-web`'s token and Origin check, like everything else, but it is a
  shell on my machine. Reaching the GUI from another machine (a phone) would need more than a token.
