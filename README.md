# docket

An agentic development environment. You direct agent work through bots: long-lived agents with a role
and their own folder, which create workspaces from your projects, start agents there and follow the work.
You can go into any workspace and work there yourself. `dk` is the CLI, and everything goes through it,
so bots can do what you can.

- [docs/vision.md](docs/vision.md): what it is for and what it will not do
- [docs/specs/spaces.md](docs/specs/spaces.md): projects, workspaces, bots and their sessions, as built
- [docs/specs/onboarding.md](docs/specs/onboarding.md): making bots and projects in one step, and git credentials
- [docs/files.md](docs/files.md): the files docket writes
- [docs/decisions.md](docs/decisions.md), [docs/open-questions.md](docs/open-questions.md) and
  [docs/research/](docs/research/): why it looks the way it does, and what is still open

The earlier docket, built around goals, is the tag `v0.1.0`.

## Install

```sh
cargo install --path .              # dk
cargo install --path docket-web     # dk-web, the GUI
```

On a Mac, `scripts/install-app.sh` builds and installs the app, `~/Applications/docket.app`, together with `dk` and
`dk-web` of the same build.

## Try it

`dk serve` hosts every session. Nothing starts it for you: run it in a terminal of its own, or as a login service.
The Mac app is the exception: it starts `dk serve` when none runs, and leaves it running when it quits.

```sh
dk serve                                   # leave it running

# a project from git URLs: ~/.docket/projects/acme, with a clone of each in repositories/
dk project new acme git@github.com:acme/api.git git@github.com:acme/web.git
dk project add ~/code/tool                 # or a folder you have: a clone, or a folder with clones in it
cd ~/.docket/projects/acme
dk repo add git@github.com:acme/docs.git   # one more repository, named [repos.docs] in docket.toml
dk ws new fix-login --repo api             # workspaces/fix-login/api on a new branch fix-login, then setup
dk ws new --pr https://github.com/acme/api/pull/42   # pr-42, on the PR's branch

dk session new fix-login --prompt "Find why login fails on Safari"
dk session ls
dk session wait <id>; dk session read <id>
dk send <id> "Now add a test"              # or dk send bot:po "…"
dk session answer <id> 1                   # a permission request or a question
dk session open <id>                       # hand the session to the harness's own TUI, for good

# a bot: ~/.docket/bots/po, with bot.toml, its role in AGENTS.md, and memory/
dk bot new po --role "You look after the backlog of acme. Ask me before you close an issue."
dk bot icon po --color violet --image po.png   # its icon in the GUI (dk project icon for a project)
dk bot start po --prompt "Look at the open issues of acme/api"

dk ws rm fix-login                         # stops its sessions, runs before_delete hooks, removes it
```

Agents use `dk` too: a bot starts an agent with `dk session new`, and the agent reports back with `dk send`. Every
message says who sent it and where to reply ([docs/specs/messages.md](docs/specs/messages.md)). The skill in
[skills/dk](skills/dk/SKILL.md) teaches agents to start such work.

An agent that waits for something ends its turn and has docket wake it:
`dk wake --after "dk pr wait" "The checks are done"`, or `--in 30m` or `--at 17:30`
([docs/specs/triggers.md](docs/specs/triggers.md)).

Several bots can work on something together in a group chat. Only who is mentioned wakes up, and gets what was said since it
last looked ([docs/specs/groups.md](docs/specs/groups.md)):

```sh
dk group new new-api backend frontend
dk send group:new-api "@backend @frontend move both projects to the new API"
dk group read new-api
```

A bot is told in its system prompt that it runs in docket, and reads the skill with `dk skill`. Agents in workspaces and
project folders are told nothing, so install the skill for them; without it they can answer a message, but do not know
how to start an agent. From a clone of this repository:

```sh
mkdir -p ~/.claude/skills && ln -s "$PWD/skills/dk" ~/.claude/skills/dk                      # Claude Code
mkdir -p ~/.config/opencode/skills && ln -s "$PWD/skills/dk" ~/.config/opencode/skills/dk    # opencode
```

An agent in a container sees only the skills installed there.

docket uses the git you have configured and never asks for a password: `git ls-remote <url>` must work without
asking anything. New bots and projects go to `bots_dir` and `projects_dir` in `~/.config/docket/config.toml`, by
default `~/.docket/bots` and `~/.docket/projects`; `--in <folder>` picks another folder for one of them.

Any ACP client can attach to hosted sessions through `dk acp`, for example
`toad acp "dk acp bot:po"` or `toad acp "dk acp <session id>"`.

## Several machines

docket on my laptop can show and use the dockets on other machines I reach with `ssh`, where docket is installed and
`dk serve` runs:

```sh
dk machine add me@server          # the name comes from there; dk machine name sets it
dk machine ls
dk --on server ws new fix-login --project acme
dk session read 0135967329f9@server
dk --on all session ls
```

The GUI then has a section per machine. The daemon connects by itself, so the key has to work without being asked for,
through an ssh agent for example. The design is [docs/specs/machines.md](docs/specs/machines.md).

People who trust each other can share the docket on a server, each from their own laptop:

```sh
dk person add anna --key anna.pub  # on the server: prints a line for ~/.ssh/authorized_keys there
dk machine add me@server           # on Anna's laptop
```

Everything there then says who it is by and whom it is for, and nothing on the server can reach a laptop. They share the
server's account, so this does not keep them from each other's work. The design is
[docs/specs/identities.md](docs/specs/identities.md).

## The GUI

`dk-web` is a web UI on localhost: bots and projects in a sidebar with a spinner where agents are working,
chats with sessions in tabs, permission requests and questions answered in place, and a "Needs you" view.
It is a client of `dk serve`, like `dk`; start it in a terminal of its own:

```sh
dk-web --open        # http://127.0.0.1:7766/?token=…; the token is kept in the state folder
```

`dk watch` prints the stream the sidebar is drawn from. The design is [docs/specs/gui.md](docs/specs/gui.md).

The Mac app shows the same page in a window of its own ([docs/specs/app.md](docs/specs/app.md)).

## Harnesses and launchers

A session runs a harness through a launcher, a command that speaks ACP on stdio. The built-in ones:

| Harness | ACP | TUI (`dk session open`) |
|---|---|---|
| `claude` (default) | `npx --yes @agentclientprotocol/claude-agent-acp@0.117.1` | `claude --resume "$DOCKET_ACP_SESSION_ID"` |
| `opencode` | `opencode acp`, with the note for a bot in its instructions | `opencode --standalone -s "$DOCKET_ACP_SESSION_ID"` |

The Claude Code adapter is pinned to `@agentclientprotocol/claude-agent-acp` 0.117.1.
Set `harness` and `[launchers]` in `bot.toml`, `docket.toml` or `~/.config/docket/config.toml`:

```toml
harness = "opencode"

[launchers]
opencode = { acp = ["opencode", "acp"], tui = ["sh", "-c", "exec opencode --standalone -s \"$DOCKET_ACP_SESSION_ID\""] }

[[on]]                 # event handlers, run by dk serve
event = "session.done"
run = "say done"

[[before_delete]]      # hooks before a workspace or bot is deleted
run = "cp -R \"$DOCKET_DIR/.docket/sessions\" \"$HOME/session-archive/$DOCKET_NAME\""
```

A launcher of your own for opencode has to pass the note on, if a bot uses it: `DOCKET_NOTE` names the file, and
`dk harness ls` shows how the built-in launcher adds it ([docs/specs/awareness.md](docs/specs/awareness.md)).

Configuration is read again on every use, so edits apply without a restart.
`DOCKET_STATE_DIR`, `DOCKET_CONFIG_DIR` and `DOCKET_TIMEOUT_SCALE` are read when `dk serve` starts.
`DOCKET_TEST_SETUP_END_GATE` is for tests only: while the file it names exists, a finished setup waits before
creation takes the workspace's lock again. `DOCKET_TEST_LOCK_WAITING` is for tests only too: when a session start
finds the project's lock held, it writes the file it names before waiting for the lock.

## Develop

```sh
cargo test --workspace           # runs the real dk and dk-web against a fake agent in temporary folders
cargo clippy --workspace --all-targets

# the GUI in a browser (Node; needs cargo build --workspace first)
cd docket-web/e2e && npm ci && npx playwright install chromium-headless-shell && npx playwright test
```

See [AGENTS.md](AGENTS.md) for how work on this repository is done.
