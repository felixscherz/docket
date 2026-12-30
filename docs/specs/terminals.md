# Terminals: a shell in any space

Status: Accepted
Date: 2026-12-30

A terminal in a workspace, bot or project, which I reach from the page and from `dk`. This replaces the spike of
2026-12-19 ([spikes/terminal.md](../spikes/terminal.md)) and says what of it stays. It builds on
[spaces.md](spaces.md), [gui.md](gui.md), [machines.md](machines.md) and [identities.md](identities.md), and changes the
parts listed under "What this changes".

## Background

The spike put a login shell on a pseudo-terminal in `dk serve`, and a tab with ghostty-web in the page. It was meant to
be replaced after the test drive. Since then the app's shortcuts, the States table of projects.md, machines and
identities have been built or designed on it.

[feedback.md](../feedback.md) has no complaint about terminals. So I tried what the spike's note lists as untested, on
`main` at 4792806, on Linux with bash:

| Tried | What happened |
|---|---|
| Leave the shell with `exit` while a background job runs | The terminal never ends. Its tab stays "up" with no shell in it |
| "Kill" with a job that ignores the hangup | The same, and the job runs on |
| `dk ws rm` with such a job | It says "deleted" at once. The terminal stays listed for a workspace that is gone, and the job keeps running |
| `dk serve stop` with such a job | The job survives it |
| Reload the page after a program asked where the cursor is | The replayed question is answered again, and the answer is typed into the shell: one `R` at the prompt per reload |
| Attach to a vim that has printed over 512 KiB | The replay starts in the middle of its output, without the switch to the full screen and to mouse input |
| Two windows of different size on one terminal | The last one to resize wins. The other is not told, and draws lines at the wrong width |

And from the code: `dk` cannot attach, so terminals are the one thing the page can do and `dk` cannot; `dk` in a terminal
is always `me`, also when a bot opened it; and `dk bot rm` leaves the bot's terminals running.

## Fit with the vision

- **Goal it serves:** "In any workspace I can open a terminal, my editor, and my own sessions next to a bot's". It is
  under "In now".
- **Non-goals it comes near:** "Wrapping harness TUIs". A session can be handed to its TUI in a terminal of docket, with
  the escape hatch there is. docket hosts nothing in it and learns nothing from it. "Rebuilding an editor" is why there are
  no splits, no search and no file links: with `dk term attach`, my own terminal application has those.
- **Guardrails it bends:** none. Two are close:
  - 6, docket never reads a TUI: `dk serve` now follows what is on a terminal's screen, only to show it again to somebody
    who attaches. No request returns that text, and nothing in docket acts on it, apart from the title.
  - 7, everything is a command first: `dk term attach` ends the one exception.

## Goals and non-goals

Goals:

- A terminal ends when it should, and nothing of it is left in a deleted workspace.
- Coming back to a terminal shows what was there, in the page, in another window or after a lost connection.
- `dk` can do everything with a terminal that the page can, on linked machines too.
- A project can say what a terminal in its workspaces is, for example a shell in a container.
- A session on any machine can be opened in its TUI from the page.

Non-goals:

- **Surviving a restart of `dk serve`** as a feature of docket. See Reasoning.
- **Agents that read or type into terminals.** An agent runs commands with its harness.
- Splits, tabs within a tab, a terminal under a chat, search, recording.
- Containers for workspaces. This only leaves the place for them.

## Success criteria

- I start a dev server in the background, leave the shell with `exit`, and the tab says that it ended.
- After `dk ws rm`, no process of the workspace's terminals runs, before its folder is removed.
- I leave Neovim open in a terminal on `server`, close the laptop, open it an hour later, and go on typing where I was. The
  mouse works, and quitting Neovim shows the shell as it was before.
- The same terminal is open in the app and in my own terminal application, at different sizes. Whichever I type in looks
  right.
- `dk term attach 3f9a1c2b@server` works like the tab in the page.

## Reasoning

What stays from the spike, because it held up:

- **The terminal lives in `dk serve`**, so it outlives the page, `dk-web`, the app and a lost link, and one request works
  for every client and machine.
- **It is a login shell in the space's folder**, with the environment of `dk serve` and the space's variables. My shell's own
  files set `PATH` and the rest, as in any terminal window.
- **It is not a file.** A record would describe a process that is gone after a restart. The guardrail is about what I
  configure, and that is in files: see "What runs in it".
- **ghostty-web in the page**, one terminal per tab, and ⌘ for the app.

What changes:

- **`dk serve` keeps the screen, not the last bytes.** Replaying bytes causes three of the problems above: it repeats
  questions, loses modes that were set long ago, and cuts a sequence in half. With the screen, attaching costs a few
  kilobytes instead of up to 512, which also helps over a link.
- **`dk serve` answers what a program asks its terminal.** Now every client answers, so two clients answer twice and none
  answers when nobody looks.
- **The size follows the person.** A program can only draw for one size. The client somebody types in is the one that has
  to look right.
- **Ending means the shell, not the last process that holds the terminal.**

Settled from the spike's questions:

- **Terminals end with `dk serve`.** To survive it, each terminal would need a process of its own, and a protocol between it
  and a newer `dk serve`. Closing the laptop does not need that, since `dk serve` runs on; only an update of docket does.
  Who wants it can have it from tmux today: a tmux session started in a docket terminal was still there after
  `dk serve stop` and start, and with the `terminal` setting every terminal can start in one.
- **A setting for what a terminal runs, instead of a feature for sandboxes.** It is the launcher's idea again: the project
  knows how to get into its container, docket does not have to.
- **`dk` in a terminal is who opened it**, as in a session. identities.md decided this.

## Alternatives considered

- **Fix the ends and leave the rest.** Little work. But a reload that types into my shell is the kind of thing that
  makes me use another terminal.
- **tmux under every terminal.** It has the screen, sizes and restarts. It would be a program docket needs on every machine,
  its keys and settings would sit between mine and the program, and its version would decide what works.
- **A holder process per terminal**, so that they survive `dk serve`. The cost is above. It fits later without changing
  what clients see.
- **Keep the bytes, and drop questions from the replay.** It fixes the typing, not the lost modes.
- **AHP for terminals.** It has them as a resource. It stays the plan for clients that are not docket's; the page, `dk` and
  linked machines speak docket's own requests.
- **No `dk term attach`; use `ssh` and `cd`.** That is another shell, not the one with my Neovim in it.

## Design

### Terms

- **Terminal**: a program on a pseudo-terminal that `dk serve` hosts in a space. Usually a shell.
- **Attach**: to see a terminal's screen and type into it. Several clients can be attached to one.

### Commands (NORMATIVE)

```
dk term new <space> [--project <project>] [--attach] [-- <command>...]
dk term attach <id>
dk term ls [--json]
dk term kill <id>
```

- `dk term new` prints the terminal's ID alone on stdout, and says on stderr where it started. With `--attach` it attaches
  instead of printing.
- `dk term ls` shows ID, space, who opened it, since when, whether a program runs in its shell, and the title.
- `dk term attach` and `--attach` need a terminal on stdin and stdout, else they fail with `dk term attach needs a terminal`
  and `--attach` starts nothing. They also fail in the terminal they would attach to: `this is terminal <id>`.
- A terminal starts in the spaces of the States table of [projects.md](projects.md), as today, and in available bots and
  projects.
- `--on` and `@<machine>` work for all four, as machines.md has it. With `allow = "see"`, only `term_ls` is allowed.

### What runs in it (NORMATIVE)

```toml
# docket.toml, bot.toml or ~/.config/docket/config.toml
terminal = ["docker", "exec", "-it", "acme-dev", "bash", "-l"]
```

- With a command after `--`, that command, run by my login shell so that it finds what I would find.
- Else `terminal`, a list started without a shell. The first that has it wins: `bot.toml` for a bot, `docket.toml` for a
  workspace or project, then the user configuration.
- Else `$SHELL -l`, with the `SHELL` of `dk serve`, else `/bin/sh -l`.
- A command after `--` runs on the machine itself, also when `terminal` leads into a container.
- When it cannot be started, `dk term new` fails with the reason, and there is no terminal.

It runs in the space's folder with the environment of `dk serve`, and:

| Variable | Value |
|---|---|
| `DOCKET_SOCKET`, `DOCKET_DIR`, `DOCKET_KIND`, `DOCKET_NAME`, `DOCKET_PROJECT_DIR`, `DOCKET_PORT_OFFSET` | as for a launcher |
| `DOCKET_STARTED_BY` | who opened the terminal |
| `DOCKET_TERMINAL` | the terminal's ID (new) |
| `TERM`, `COLORTERM` | `xterm-256color`, `truecolor` |
| `LANG` | `en_US.UTF-8` when unset |

- `DOCKET_TERMINAL` is one of the identity variables that `dk serve` drops at its start.
- docket's `bin` folder is first on the `PATH` the shell starts with. The shell's own files may put another `dk` before it.
  That one still reaches this `dk serve`, through `DOCKET_SOCKET`.

Guidance: for terminals that survive `dk serve`,
`terminal = ["sh", "-c", "exec tmux -L \"docket-$DOCKET_NAME\" new -A -s main"]`. The tmux server per space matters: with
one for all, a new shell gets the variables of the space that started the server. `dk ws rm` does not end it; a
`before_delete` hook with `tmux -L "docket-$DOCKET_NAME" kill-server` does.

### When it ends (NORMATIVE)

- A terminal ends when the process it was started with exits, whatever else still runs in it. Its output up to then
  reaches every client, then `exit` with the exit code, or `null` when a signal ended it.
- After an `exit` of the shell, programs left behind get the hangup that closing a terminal window gives them. One that
  ignores it goes on.
- `dk term kill`, `dk ws rm`, `dk bot rm` and `dk serve stop` end everything in the terminal: a hangup to every process of
  its session, and after 3 seconds a kill to those that are left. They go on once all are gone. A program that made a
  session of its own, as tmux does, is not touched.
- `dk ws rm` does this in step 2, with the sessions, so before exports, hooks and the removal of files.
  `dk bot rm` does it with the bot's sessions.
- An ended terminal is gone from `dk term ls` and the snapshot. Attaching to it fails with
  `no terminal <id>; it ended, or dk serve restarted`.
- `dk serve stop` and `restart` say how many terminals they ended.

Guidance: the processes of a session are those whose `getsid` is the shell's process ID; job control gives each job a
process group of its own, which is why a signal to the shell's group misses them. The daemon has to wait for the shell
itself and not for the end of the output, which comes only when the last process has closed the terminal.

### The screen (NORMATIVE)

- `dk serve` keeps for each terminal its screen, at least the last 2000 lines above it, and the modes a program has set.
- A client that attaches gets output that draws this: the lines above, the screen with its colours, the cursor, the full
  screen or not, bracketed paste, cursor and keypad keys, and mouse reporting. When a program has the full screen, the
  screen under it comes back when the program leaves it.
- Attaching never sends anything to the program, apart from a new size.
- `dk serve` answers the questions a program asks its terminal, once each, also when nobody is attached. The questions do
  not reach the clients.
- A client that falls behind gets `reset` and then the same as one that attaches.

Guidance:

- The `vt100` crate (MIT, no C or Zig) is a start. Tried with 528 KB of full-screen output: read in 16 ms, and the state it
  gives back was 834 bytes, with the same text, cursor, mouse and paste modes. It does not restore the switch to the full
  screen, gives no lines above while a program has it, and answers no questions. docket has to add these. When that
  gets large, try `alacritty_terminal` or `avt` before writing more.
- Questions to answer: device attributes (`CSI c`, `CSI > c`), status and cursor position (`CSI 5 n`, `CSI 6 n`), and the
  foreground and background colours (`OSC 10 ; ?`, `OSC 11 ; ?`), with the page's colours. Leave others out without an
  answer, as a terminal that does not know them does.
- Measure the memory of a terminal with 2000 full lines.

### Size (NORMATIVE)

- A terminal has one size: that of the client that attached or typed last, whichever came later. While that client is
  resized, the terminal follows it. A new size of any other client counts from when somebody types there.
- Every client is told the size when it attaches and when it changes, and draws the terminal at that size.
- A client that attaches without showing the terminal, such as a tab in the background, gives no size and changes none.

### The request (NORMATIVE)

`term_attach {id, cols?, rows?}`, streaming as before. All data is base64, in both directions, since input need not be
text.

| From `dk serve` | |
|---|---|
| `attached` | `terminal`, `cols`, `rows` |
| `output` | `data` |
| `size` | `cols`, `rows` |
| `reset` | the client clears its screen; `output` follows |
| `exit` | `code` |

| From the client | |
|---|---|
| `input` | `data` |
| `resize` | `cols`, `rows` |

`term_new` gains `command`. A terminal in the snapshot and in `term_ls` has `id`, `created`, `by`, `command`, `title`,
and `busy`: whether a program runs in the foreground of its shell. `for` comes with identities.md.

### `dk term attach` (NORMATIVE)

- It passes every key on, except that `Ctrl+\` and then `d` detaches. `Ctrl+\` and then another key passes both on, and so
  does `Ctrl+\` alone after one second.
- After detaching, or when the terminal ends or the connection is lost, my terminal is as before: its modes reset and the
  cursor visible.
- It exits with the exit code of the terminal's program, 0 after detaching, and 1 when a signal ended the program.
- When the connection is lost it says so and exits 1. It does not connect again:
  `lost the connection; the terminal goes on: dk term attach <id>`, or for `dk serve` itself, `dk serve stopped`.

Guidance: `Ctrl+]` is what telnet uses, but it is "go to definition" in vim. A program can ask for other key
encodings; `Ctrl+\` has to be recognized in those too.

### Who (NORMATIVE)

- `by` is the caller that opened it. `dk` in the terminal acts as that caller, through `DOCKET_STARTED_BY`, as in a
  session. So in a terminal that a bot opened, I act as the bot.
- With identities.md, a terminal has `for` too, and `dk term kill` on one that is for another person needs `--theirs`, as
  `dk session stop` does. Everyone on the machine can attach to it.
- Events: `terminal.started` with `id`, `by` and `command`, and `terminal.exited` with `id` and `code`. `session` is `null`
  in both.

### The page

- NORMATIVE. A terminal is listed under its space with its title: what its program set as the window title, else its
  command, else `terminal`. The title is cut to 80 characters, without control characters. The tab shows the same after
  the space's name.
- NORMATIVE. "Kill" asks first when the terminal is `busy`, and names what the title says. So do "Delete workspace" and the
  app's "Quit and Stop dk serve", beside the sessions they name already.
- NORMATIVE. A tab that shows a terminal at another client's size leaves the rest of its area empty. Typing takes the size.
- NORMATIVE. "Open in TUI" in a chat opens a terminal in the session's space with `dk session open <id>`, on the session's
  machine. It asks first, and says that docket gives the session up for good. It shows only when `dk session open` would
  accept the session.
- Guidance: titles change often, for example with every command. Send a snapshot for them at most once a second.
- Everything else stays: the buttons, ⌘⇧T, closing a tab leaves the terminal running, and tabs connect again by
  themselves.

### What this changes

- spaces.md: the commands, `terminal` in the user configuration and `bot.toml`, the events, `DOCKET_TERMINAL`, and
  terminals in "Deleting a workspace" and "Removing a bot". projects.md: `terminal` in `docket.toml`.
- machines.md: a session on another machine can be opened in its TUI, with
  `dk --on server term new <space> --attach -- dk session open <id>`. identities.md: `--theirs` on `dk term kill`.
- messages.md, "Finding `dk`", and instances.md: in a terminal, the shell's own files have the last word on `PATH`.
- gui.md: `term_*` and `session_open` in "Operations in the GUI", and the snapshot. app.md: what "Quit and Stop" names.
- files.md: nothing. Terminals write no files.
- `AGENTS.md`, Terms: **Terminal**. In guardrail 7's test, `ONLY_IN_PAGE` is empty.
- The `dk` skill: nothing. Agents have no use for terminals.
- open-questions.md: 9 is settled for terminals, except for the keys that detach; libghostty on the server is dropped. In 1, "going deep into
  a sandbox" is settled as the `terminal` setting; in 2, so is the terminal on another machine, not yet the editor.
- decisions.md: a dated entry when this is accepted.
- The spike's requests change without a way back; `dk`, `dk-web` and the daemon are updated together. The link version
  of machines.md goes up.

### Phases

1. **It ends and comes back right.** When it ends, the screen, size, the request, and the page's part of them. Done when the
   first four success criteria hold, the fourth with two windows of the page.
2. **`dk term`.** `attach`, a command after `--`, `terminal`, `DOCKET_STARTED_BY`. Done when the last criterion holds, and
   the fourth as written.
3. **The page.** Titles, the questions before ending something, "Open in TUI".

1 needs nothing that is not on `main`; what concerns machines and `for` follows once #32 and identities are there.

### How it is verified

With the real `dk`, `/bin/sh` as the shell, and a test program that plays a TUI: it takes the full screen, sets modes, asks
questions and prints what it is sent. The tests run `dk term attach` on a pseudo-terminal of their own. Every row of the
table in Background becomes a test. The least obvious others:

- a TUI that prints 2 MB, then a client that attaches: the same screen as one attached from the start; then the program
  leaves the full screen, and both show the shell
- a question asked with no client, with two, and split over two writes
- attaching ten times: the program has received nothing
- `dk ws rm` with a process that ignores the hangup and writes into the workspace: it is gone before the folder is
- a program that made a session of its own survives `dk term kill`
- two clients of different size that type in turn, and a hidden tab that connects again
- input that is not UTF-8, and a character split over two messages
- `dk term attach` without a terminal, in its own terminal, detached, and with the link cut
- in the page, in Chromium and WebKit: reload with a TUI open, and mouse input after it

By hand once, on the Mac: Neovim, Claude Code's and opencode's TUI in the app and in `dk term attach`, with copy, paste and
the mouse. The spike never tried these.

## Revisit when

- Updating docket costs me terminals often enough that I set up tmux everywhere. Then a holder process per terminal is
  worth it.
- Workspaces get containers of their own. Then `terminal` should come from whatever makes the container.
- A command after `--` fails while nobody looks and I miss why, since an ended terminal keeps nothing.
- An agent needs a long-running program that I can see too, such as a dev server.
- ghostty-web falls behind, or a TUI I use looks wrong in it.

## Changes

- 2026-12-30: settled with me that terminals end when `dk serve` restarts, with tmux through the `terminal` setting for who
  needs more.
- 2026-12-30: accepted. The keys that detach stay as drafted, and are not confirmed yet.

## Open questions

1. **Is `Ctrl+\` and then `d` free for me?** Not confirmed yet. It must be a key that neither my shell, Neovim nor my
   terminal application needs. To settle before phase 2, which builds `dk term attach`.
