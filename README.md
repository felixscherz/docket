# docket

Track goals, not sessions.

docket keeps a list of the goals in flight in a project,
each with its own workspace (a worktree per repository),
the agent sessions working on it, and its PRs and CI.
It shows which goal waits on me,
takes me to a goal's sessions and code,
and cleans up when the goal is done.
It hosts agents (Claude Code, opencode) over ACP (the Agent Client Protocol),
so I can follow and answer them in a web UI or from the command line,
finds any session running in a goal's folder, including the TUIs in my own panes,
and hands a session over to its harness's TUI when I want to go deep.

The command is `docket`, with `dk` as a shorthand.

Status: first build, for trying out day to day.
See [docs/direction.md](docs/direction.md) for the problem and the decisions,
and [docs/specs/docket.md](docs/specs/docket.md) for the design.

## Try it

You need Rust and Node (npm) to build it, `git`, and `gh` or `glab` for PR and CI state.
`cargo build` builds the web UI in `web/` and embeds it in the binary.
Hosting Claude Code sessions needs Node (`npx`) for its ACP adapter;
hosting opencode sessions needs `opencode`.

```sh
cargo install --path .                    # installs dk and docket into ~/.cargo/bin
eval "$(dk shell-init zsh)"               # in ~/.zshrc: makes `dk cd <slug>` change directory
dk setup                                  # asks, then adds docket's hook to ~/.claude/settings.json
```

In a project (a folder with your repositories in `repositories/`):

```sh
dk init                                   # writes docket.toml, ignores goals/ if the project is a git repository
dk new ACME-7042 "Retry uploads on 503" --repo acme-api
dk run ACME-7042                           # a hosted Claude Code session; --opencode for opencode, --tui for a TUI here
dk ls                                     # goals, those needing you first
dk show ACME-7042                          # sessions, last messages, open questions, PRs and CI
dk reply <session> 2                      # answer a question or permission request by number, or with text
dk reply <session> "make the mock faster" # prompt it; queued if it is working
dk web                                    # open the web UI: read, answer, start and close sessions and goals
dk open <session>                         # take the session over in this pane (waits for a running turn)
dk close <session>                        # finished with it: stop hosting it, hide it from dk show (--all lists it)
dk done ACME-7042                          # refuses while work could be lost; --force to close anyway
```

`dk serve` starts by itself on first use and logs to `~/.local/state/docket/serve.log`.
Events (`session.waiting`, `ci.failed`, …) are logged to `events.log` next to it
and sent as macOS notifications; run your own commands on them with `[[on]]` in
`~/.config/docket/config.toml` or `docket.toml`:

```toml
[[on]]
event = "session.waiting"      # or a prefix such as "session.*"
run = "jq -r .data.message | say"
```

Set `notify = false` in `~/.config/docket/config.toml` to turn the built-in notification off.

docket runs each harness in three ways: its ACP adapter for hosted sessions (`adapter`),
its API to read sessions it does not host (`api`, run in the project root), and its TUI (`tui`).
To run a harness through a wrapper, set `[harnesses.<name>]` in `~/.config/docket/config.toml`,
or in `docket.toml` for one project (the project's entry wins). `command` sets all three;
`adapter`, `api`, and `tui` override one. Commands are not run through a shell, so give absolute paths:

```toml
[harnesses.opencode]
command = ["ocenv"]        # adapter: ocenv acp, api: ocenv api, tui: ocenv
adapter = ["env", "XDG_DATA_HOME=/Users/me/.local/share/opencode-work", "/Users/me/.opencode/bin/opencode", "acp"]
```

Without configuration, the adapters are `opencode acp` and a pinned
`@agentclientprotocol/claude-agent-acp`. `[adapters]` still works as another name for `adapter`.
When an `api` command fails or takes longer than 5 seconds, `dk ls`, `dk show`, and the web UI say so,
and its sessions show their last known state.

If an adapter fails to start, `dk run` shows the last lines it wrote to stderr;
everything it writes is in `~/.local/state/docket/adapters/<harness>.log`.

## Web UI

`dk web` opens the web UI that `dk serve` serves on `http://127.0.0.1:7766`
(`web_port` in `~/.config/docket/config.toml` changes the port).
It shows every project's goals, renders what agents wrote as Markdown,
shows what a hosted session is doing while its turn runs,
and lets you answer questions and permission requests with a click.
Sessions running in a TUI are read-only there: `dk open` takes you to them.

It listens on 127.0.0.1 only, and only a browser that opened the login link from `dk web`
(which sets a cookie) can use it.
