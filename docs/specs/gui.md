# The GUI: `dk-web`

Status: Implemented (revision 5)
Date: 2026-12-19, revised the same day after the first test drive (see Changes)

A web UI on localhost for directing agent work in docket: the bots and projects in a sidebar,
chats with sessions in tabs, and what needs me in one place.
It builds on `docs/specs/spaces.md`, which it does not change except for one new operation, `watch`.

## Background

`docs/specs/spaces.md` built the core: projects, workspaces, bots, sessions hosted by `dk serve`, the `dk` CLI,
and `dk acp` for ACP clients such as Toad. Using the primitives from the CLI works,
but it is not enough to judge docket as an ADE.

Two days with Orca ([`docs/research/learnings.md`](../research/learnings.md)) showed what I need from a GUI.
Its window has bots in a sidebar, each with its chats, and below them the projects with their workspaces;
the middle holds tabs, each a chat or a terminal; a spinning circle on a bot or workspace shows where agents are working.
My main workflow was switching between talking to bots and going deep into workspaces.
The panel on the right (chat search, file tree, integrations) I hardly used.

The vision (`docs/vision.md`) asks for one overview of all work by project with the state of each workspace,
notifications I work through as a stack, and talking to bots.
[`docs/decisions.md`](../decisions.md) had decided "no built-in chat": chat was left to ACP clients through `dk acp`.
That decision is reversed for the GUI: the GUI is an app built on top of the core, and it includes chat,
as one client of the core among others.

## Reasoning

- **The GUI is a client, not part of the host.** The core (`dk serve` and the CLI) stays as it is; the GUI talks to
  `dk serve` over the same socket and protocol as `dk` and `dk acp`. A crash or bug in the GUI cannot take sessions
  down, and the GUI keeps no state of its own that could be lost.
- **The same protocol, passed through.** The page sends the core's own requests, so "everything the UI can do,
  the CLI can" holds by construction, and the GUI needs no second API kept in step with the first.
- **Operations come to the CLI first; the GUI exposes them where they make sense.** A new operation is a core
  request and a `dk` command before it is anything in the page, so bots get it too. The GUI then offers it where
  I would reach for it while looking at the page: next to the thing it acts on, for things I do often or need to
  check. Operations meant for agents and scripts (waiting, reading, exporting, notifying) stay in the CLI.
  The table under "Operations in the GUI" says which operation is where.
- **One stream for the overview.** The sidebar needs live state across every session; the core gets one read-only
  operation that streams it, which the CLI and bots can use too.
- **Small and dependency-light.** A sidebar, tabs, a chat and a few forms do not need a frontend build;
  `cargo install` must keep working without Node.
- **Localhost is not private.** Any web page in my browser can send requests to localhost, so the GUI must refuse
  requests that do not come from its own page.

## Alternatives considered

- **`dk serve` serves the page.** One process less to start, but it puts an HTTP stack and frontend files in the host,
  and a UI bug could take sessions down. Lost to a separate process.
- **A typed REST API in the bridge.** Nicer to call, but a second interface to keep in step with the core. Lost to
  passing the core's requests through.
- **Sending only changes in `watch`.** Less traffic, but both sides must stay exactly in step; one user's snapshot is
  small. Lost to sending whole snapshots.
- **React or Svelte with Vite.** Better tooling, but npm in every build. Lost to Preact with htm, vendored, no build.
- **A desktop app (Tauri) or a TUI.** A desktop app makes terminals easier but adds a second build and release.
  Lost to a web UI for now; we go from there if we need more.

## Design

### Crates and processes (NORMATIVE)

- The repository is a Cargo workspace. The root package `docket` (the core: library and the `dk` binary) stays where
  it is; a new package `docket-web` in `docket-web/` holds the GUI and builds the binary `dk-web`. The GUI is a
  library, which `dk-web` and the Mac app ([app.md](app.md)) run.
- `docket-web` depends on `docket`; `docket` never depends on `docket-web`.
- `dk-web` is a separate process that I start by hand, like `dk serve`. `dk serve` does not start it, and it does not
  start `dk serve`.
- `dk-web` refuses to start in a session of the docket it would show (`dk-web refuses to start inside a session`; see
  [instances.md](instances.md), "Whose session"), and removes the
  same identity variables from its environment as `dk serve` does at start.
- `dk-web` listens on `127.0.0.1` only, port 7766 unless `--port` says otherwise; a development build takes a free port. It prints its URL, with the token
  (see Security), on start. `--open` also opens the URL in the browser.
- It finds `dk serve` the way `dk` does: `DOCKET_SOCKET`, else `dk.sock` in the state folder, with
  `DOCKET_STATE_DIR` honoured ([instances.md](instances.md)).

### The core: `watch` (NORMATIVE)

A new streaming operation on the socket, and a CLI command over it.

- Request: `{"op": "watch", "ctx": {…}}`. The connection then stays open and `dk serve` writes JSON lines:
  - first `{"type": "snapshot", "snapshot": …}`;
  - for every event emitted (the events of `docs/specs/spaces.md`, in the same JSON as handlers get),
    `{"type": "event", "event": …}`;
  - a new snapshot after any event or any change of a session's state or activity, at most one every 100 ms,
    and always one within 100 ms after the last change.
- The snapshot:

  ```json
  {
    "bots": [
      { "name": "po", "path": "/…/bots/po", "project": "/…/acme", "main": "3f9a1c2b7d10",
        "status": "ok", "icon": ICON, "sessions": [ SESSION, … ] }
    ],
    "projects": [
      { "path": "/…/acme", "name": "acme", "available": true, "icon": ICON,
        "workspaces": [
          { "slug": "acme-7042", "title": "…", "state": "active", "created_by": "bot:po",
            "repos": { "api": { "checkout": "api", "branch": "acme-7042" } }, "sessions": [ SESSION, … ] }
        ] }
    ]
  }
  ```

  The snapshot also has `new_in`, where new bots and projects go, and `found_bots`, the bots there that are not in the
  inventory ([onboarding.md](onboarding.md)).
  `ICON` is the resolved icon ([icons.md](icons.md)). `SESSION` is the object the `session_ls` operation gives for a session (`id`, `handle`, `harness`, `started_by`,
  `state`, `activity`, `space`, `main`, `model`, `launcher`), plus `request`: the open request as
  `{"rid", "method", "params"}`, or `null`. `model` is the model the session's agent last reported, as
  `{"id", "name"}`, or `null` (see "Harness and model"); `launcher` is the `acp` command the session was started with.
  A workspace also has `prs`, and the snapshot `prs_every` ([prs.md](prs.md), "The record"). The spike of terminals adds `terminals` to a workspace,
  a bot and an available project ([`docs/spikes/terminal.md`](../spikes/terminal.md)); they are not part of this spec.
  Sessions in `ended` are left out. A project whose folder is missing has `available` `false` and no workspaces. A bot that is unavailable or in conflict has `status` `unavailable` or `conflict`,
  a `reason`, and no sessions. A workspace's `state` is one of [projects.md](projects.md)'s states (`creating`, `setting_up`, `active`,
  `setup_failed`, `deleting`), or `unreadable` when its `workspace.toml` cannot be read.
  `activity` is `working` (a turn running or queued), `waiting` (an open request) or `idle`.
- The stream ends when the client closes the connection or `dk serve` stops.
- `dk watch` prints the stream's lines as they come, until interrupted or until `dk serve` stops (exit code 0 then);
  when `dk serve` is not running it fails like every command.

### The bridge (NORMATIVE)

`dk-web` serves the page and passes the core's protocol through.

- `GET /` and the page's files: the page, embedded in the binary at compile time.
- `POST /api/op`: the body is one core request without `ctx`, such as `{"op": "session_ls"}`. `dk-web` adds `ctx`
  without a `caller`, which is the docket's owner, `cwd` the home folder, and `session` and `dir` `null`, sends it to `dk serve`, and returns
  its response unchanged (`{"ok": true, "data": …, "exit": …}` or `{"ok": false, "error": "…"}`) with status 200.
  When `dk serve` is not reachable, it returns status 503 with
  `{"ok": false, "error": "dk serve is not running; start it with dk serve"}`.
- `GET /api/stream` (a WebSocket): the page's first message is a streaming core request without `ctx`
  (`{"op": "watch"}`, `{"op": "attach", "id": "…"}`, `ws_new`, `ws_add`, `ws_setup`, `project_new`, or the terminal spike's
  `term_attach`); `dk-web` adds `ctx` as above and opens a socket connection for it. These are
  `protocol::STREAMING`, which `/api/op` refuses. For `ws_new`, `ws_add`, `ws_setup` and `project_new`, the lines are those of
  [projects.md](projects.md), "The requests", passed through unchanged, ending with one `result` line; a bad first
  message still gets `fatal`.
  From then on each line from `dk serve` is one text message to the page, and each text message from the page is one
  line to `dk serve`. When `dk serve` closes the connection, `dk-web` closes the WebSocket; when the page closes the
  WebSocket, `dk-web` closes the connection. When `dk serve` is not reachable, `dk-web` sends
  `{"type": "fatal", "message": "dk serve is not running; start it with dk serve"}` and closes.
- `GET /api/icon?space=<space>&v=<token>`: the image of a bot's or project's icon, from `icon_read`, with the headers
  [icons.md](icons.md) gives.
- `dk-web` forwards every operation; it holds no state about sessions.

### Security (NORMATIVE)

- A token, 32 random bytes as hex, is kept in `web-token` in the state folder (mode 0600), created on first start and
  reused, so a browser stays logged in when `dk-web` restarts.
- `GET /?token=<token>` sets the cookie `dk_token_<port>` (`HttpOnly`, `SameSite=Strict`, `Path=/`) and redirects to `/`.
- Every request needs the cookie with the right token; without it, `dk-web` answers 401 and the page says to open the
  URL `dk-web` printed.
- Every request whose `Host` header is not `127.0.0.1:<port>` or `localhost:<port>` is refused with 403.
- A WebSocket whose `Origin` is not `http://127.0.0.1:<port>` or `http://localhost:<port>` is refused with 403.

### The page

The layout follows Orca's left and middle. Unmarked items are guidance.

- **Sidebar.** Bots first: each bot with its main session and its other sessions.
  Then each project with its workspaces, and under each workspace its sessions.
  A session is shown by its handle, harness and who started it; hovering it shows its model and launcher.
- NORMATIVE. **Activity.** A session shows a spinning circle while its `activity` is `working`, a "waiting" mark while
  it is `waiting`, and nothing when `idle`. A bot or workspace shows the busiest of its sessions (waiting over working
  over idle), so I can see where work is happening without opening anything.
  A session in `interrupted`, `error` or `handed_over` shows its state as text.
- **Workspace states.** A workspace in `setting_up` shows that setup is running, and one in `setup_failed` shows
  that its setup failed.
- **Tabs.** The middle holds tabs: a chat on one session, a project's details, a workspace's details, or the office
  ([office.md](office.md)).
  Clicking a session opens or focuses its tab, clicking a bot opens its main session, clicking a project or
  workspace opens its details. Open tabs are remembered in the browser's local storage.
- **Chat.** A tab attaches with `attach` and draws the replay and then the live updates:
  my prompts, other clients' prompts and messages, the agent's text as Markdown (sanitized), runs of tool calls folded
  to
  one line, and plans. A text box at the bottom sends a prompt; Stop cancels the running turn.
- **Messages.** A message from a session, a bot or docket ([messages.md](messages.md)) has a small line above its text:
  who sent it, linked to that chat, and `reply to <address>` when that is not the sender. The line comes from the
  core's data (`message_id`, `from` and `reply_to` beside the update), so text I type that looks like a header stays
  text.
- **Runs of tool calls.** The tool calls between two messages are one line, collapsed by default. While the agent
  works on them, the line shows the title of the current call and the number of calls so far; afterwards only the
  number, such as "12 tool calls". Both name failed calls. Clicking the line, or Enter or Space on it, expands it to
  the calls, and it stays expanded while updates arrive. Thoughts and plans after a run's first call belong to the
  run: they expand with it, except its latest plan, which stays visible below the line. Requests are never folded:
  one ends the run before it, open or answered. The replay is folded the same way.
- **Tool calls.** In an expanded run, each call has a line with its title and status, which also counts the files
  its diffs change. When the call has content, locations or raw input, clicking the line expands it: the locations
  as paths (with their line), each `diff` as a line diff of its path (a new file when `oldText` is null; unchanged
  runs folded to three lines of context), each `content` block as text, and, when there is no content, the raw input
  as JSON. `terminal` content is named, not shown, since docket does not offer ACP terminals. A field of a
  `tool_call_update` replaces the same field of the call.
- **Permission requests show what they ask for.** A permission card shows the tool call's details, expanded: the
  call in the chat with the same ID, with the request's own `toolCall` fields over it. Options of kind `allow_*`
  and `reject_*` are marked apart.
- **Stop reasons.** A turn that ends with a stop reason other than `end_turn` (`cancelled`, `max_tokens`,
  `max_turn_requests`, `refusal`) says so in the chat, whoever sent its prompt: the page takes the reason from
  the `session.done` event. It is shown only live: replay does not carry stop reasons, so turns that ended before
  the tab attached show none.
- **Slash commands.** The chat keeps the agent's last `available_commands_update` (live or from the replay).
  While the text box holds `/` and the start of a name, a menu lists the matching commands with their
  descriptions; arrows move, Tab, Enter or a click completes `/<name> `, Escape closes it. A command that takes
  input shows its hint under the box. The command is sent as an ordinary text prompt, as ACP has it.
- NORMATIVE. **Requests in the chat.** An open permission request shows its options as buttons; a question shows a
  form with a field per property of its schema. Answering sends `session_answer` through `/api/op` with the request's
  `rid` and the option's ID or the answer as JSON (`session_answer` takes an optional `rid` and refuses with
  `that request was already answered` when a later request is open by then). When the request is resolved by anyone else, the card closes with "answered by <by>" and
  my answer is not sent; when my answer arrives after another one, the core's error is shown on the card.
- **The keyboard.** The Mac app's shortcuts call the page's commands, and a request can be answered with the arrow keys,
  Enter and Tab ([app.md](app.md), "Keyboard"). In the browser only "Go to" has a key, ⌘K.
- NORMATIVE. **Needs you.** A view that lists every session whose `activity` is `waiting`, whoever started it, with its
  space, the request and the bot that started it, if one did, and every `notify` event received while the page is
  open, newest first.
  Clicking an entry opens its tab; a `notify` entry can be dismissed. The default notification
  handlers still notify me only of sessions I started. `notify` events are held in the page only, so those sent while
  no page is open reach me only through the
  notification handlers. In the Mac app, "Needs you" also says when notifications are off, and when a clicked
  notification's session is gone ([app.md](app.md), "Notifications").
- **Harness and model.** The chat's footer shows the session's harness and model; hovering it shows the launcher.
  The model is what the agent reports in ACP config options of category `model` (in the responses to
  `session/new` and `session/load`, and in `config_option_update`), or in the unstable `models` field; the core
  keeps the last one per session, and after a restart reads it from the session log. Changing the model from the
  GUI is not in this spec.
- **New session.** A workspace and a bot each have "New session": a prompt and a harness chosen from a list,
  which sends `session_new`. The list comes from `harness_ls`: every harness the space can resolve (its bot's or
  project's launchers, the user's, the built-in ones), with where each comes from; the default is preselected, the
  chosen harness's launcher command is shown, and "Other…" takes a name. A bot's form can instead fork its main
  session (`session_new` with `fork`).
- **Done.** A session I am finished with is marked done: "Done" in the chat's footer, and a ✓ on its row in the
  sidebar on hover, send `session_stop`, so the session becomes `ended`, leaves the sidebar, and its tab closes.
  When its `activity` is `working` or `waiting`, the page asks first, since the turn or the request is lost.
  A bot's main session has no "Done"; "Clear" replaces it. A failure shows the core's error where I clicked.
- **Bots.** "Start" (`bot_start`) when it has no main session, and "Clear" (`bot_clear`), which asks first.
- **Icons, the chat header and row buttons** are in [icons.md](icons.md), "The page": every bot and project has an
  icon, a chat's header says where it is and its session's state, and a row shows its buttons only while hovered,
  focused from the keyboard or active.
- **Project details.** A tab with what `project_show` gives: the folder, `docket.toml` (its path and text), the
  inventory entry and the user configuration it is in, each repository from `docket.toml` with its path, remote,
  base, forge, checkout path and whether it is cloned, the number of workspaces, and the harnesses with their
  launchers. It is read again each time the
  tab is shown, since configuration is re-read on every use. A project has "New workspace": a slug, a title and the
  repositories to include, which sends `ws_new` over `/api/stream` and reports its `result` line.

### Operations in the GUI

Every operation of the core, and where it is in the GUI.

| Operation | `dk` command | In the GUI |
| --- | --- | --- |
| `watch` | `dk watch` | the sidebar, the "Needs you" view and the office |
| `attach` | `dk acp` | the chat |
| `session_new` | `dk session new` | "New session" on a workspace or bot, with a harness or a fork of the bot's main session; "New session" in the project tab ([project-sessions.md](project-sessions.md)) |
| `session_answer` | `dk session answer` | request cards in the chat and in the office |
| `session_stop` | `dk session stop` | "Done" in the chat's footer and on a session's row in the sidebar (see "Done") |
| `session_read` | `dk session read` | what a session last said, in the office |
| `session_ls`, `session_wait`, `send` | `dk session ls/wait`, `dk send` | not as such: the sidebar and the chat show and send the same |
| `wake`, `wake_ls`, `wake_rm` | `dk wake`, `dk wake ls/rm` | no: they are for agents; the chat shows the message that wakes |
| `session_show` | `dk session show` | no: it is for agents; the sidebar and the chat show the same |
| `session_open` | `dk session open` | no: the handover is a one-way escape to a TUI in another window; revisit with the terminal spike |
| `session_export` | `dk session export` | no: an export is a file for scripts |
| `bot_start`, `bot_clear` | `dk bot start/clear` | "Start" and "Clear" on a bot; "Clear" asks first |
| `icon_show`, `icon_read` | `dk bot icon`, `dk project icon` | the icons, and the settings in the project tab ([icons.md](icons.md)) |
| `icon_set` | `dk bot icon`, `dk project icon` with flags | no: from the CLI for now |
| `bot_new` | `dk bot new` | "New bot" under Bots: a name and a role; another folder, a project and a harness under "More" ([onboarding.md](onboarding.md)) |
| `project_new` | `dk project new` | "New project" under Projects, from git URLs, over `/api/stream` |
| `bot_add` | `dk bot add` | "Add" under Bots, on a bot found in `bots_dir` ([onboarding.md](onboarding.md)); from another folder only from the CLI |
| `bot_rm`, `bot_ls` | `dk bot rm/ls` | no: rare, and `bot_rm` is better done where its folder is |
| `project_ls` | `dk project ls` | the sidebar (from `watch`) |
| `project_show` | `dk project show` | the project tab |
| `project_add` | `dk project add`, `dk init` | "New project" under Projects, from a folder |
| `repo_add` | `dk repo add` | "Add repository" in the project tab: a URL |
| `harness_ls` | `dk harness ls` | the harness list in "New session", "New bot" and the project tab |
| `ws_new` | `dk ws new` | "New workspace" on a project |
| `ws_ls` | `dk ws ls` | the sidebar (from `watch`) |
| `ws_add` | `dk ws add` | "Add repositories" in the workspace tab |
| `ws_setup` | `dk ws setup` | no: from the CLI for now |
| `ws_show` | `dk ws show` | the workspace tab, for its record and the end of `setup.log` |
| `repo_clone` | `dk repo clone` | "Clone" in the project tab, on a repository that is not cloned |
| `ws_rm` | `dk ws rm` | "Delete workspace" in the workspace tab, after a confirmation that names its sessions and says unpushed work is lost; `--force` only from the CLI |
| `pr_ls` | `dk pr ls` | the chips under a workspace (from `watch`); "Look now" in the workspace tab is its `--refresh` |
| `pr_add`, `pr_rm` | `dk pr add/rm` | "Add a PR", and "Remove" on one that was added, in the workspace tab |
| `pr_show` | `dk pr show` | "Go to", which finds a workspace by a PR's number, title or link |
| `pr_wait` | `dk pr wait` | no: it is for agents |
| `notify` | `dk notify` | no: it is for agents; its events show in "Needs you" |
| `machine_ls` | `dk machine ls` | the sidebar's sections (from `watch`) |
| `machine_add`, `machine_rm`, `machine_name` | `dk machine add/rm/name` | no: `ssh` may have to ask in a terminal |
| `acp_*`, `ping`, `stop` | `dk acp`, `dk serve stop` | no |

The **workspace tab** is opened by clicking a workspace. It shows its slug, title, folder, who created it,
its repositories with their checkout path, branch and base, its PRs ([prs.md](prs.md), "The page"), its sessions, the end of `setup.log`, and the
operations above. How they work:

- The workspace tab is read again (`ws_show`) each time it is shown and when the workspace's state or repositories
  change. When the workspace cannot be read, it shows the core's error.
- "Add repositories" shows in `active` and `setup_failed` only. It lists the project's cloned repositories that the
  workspace does not have, each with an optional existing branch, and sends `ws_add` over `/api/stream`.
- "Delete workspace" shows in every state. Its confirmation names the workspace's sessions and says that unpushed and
  uncommitted work is lost; it does not count that work. When the workspace is deleted, its tab and the tabs of its
  sessions and terminals close; when it fails, the core's error stays in the tab.
- "Add repository" takes a URL and an optional name. The page refuses what is not a URL (no `://` and no
  `user@host:path`), since the core would read it as a path from the home folder. `repo_add` answers with `exit` 1 and
  the reason when a repository was not added, which the page shows as an error.
- "New bot" and "New project" are in [onboarding.md](onboarding.md), "The GUI". A relative folder starts from the home
  folder. The bot is not started, and its icon is set with `dk bot icon`.
- NORMATIVE. `harness_ls` takes `user: true` (`dk harness ls --user`), not combined with a space or a project: the
  harnesses of the user configuration and the built-in ones, with the user configuration's default. "New bot" offers
  these, since a project's launchers do not start a bot's sessions.

The spikes' operations
(`pr_ls`, `term_*`) are in the GUI as their notes describe, outside this table.

### Failures (NORMATIVE)

- When `dk serve` is not reachable, on load or later, the page shows a banner
  `dk serve is not running; start it with dk serve`, keeps the last snapshot and open chats visible, disables every
  control that sends, and retries every 2 seconds. When it is reachable again, the banner goes, the sidebar
  resubscribes and every open tab reattaches and draws its replay again. Text typed into a prompt box is kept.
- A prompt sent while a turn is running is queued by the core; the chat shows it as queued until its turn starts.
- A prompt to an `interrupted` session resumes it, as `dk send` does; any error the core returns is shown in
  the tab, and the session stays as the core left it.
- A tab on a `handed_over`, `ended` or `error` session is read-only and says why.
- When an operation started from the page fails (any operation in the table above, such as `session_new`,
  `ws_new` or `session_answer`), the core's error text is shown where I clicked. Nothing is retried.
- When `dk-web` stops or the browser tab closes, nothing changes in the core.

### How it is verified

- `watch`: Rust integration tests in the style of `tests/`: the first line is a snapshot with the right shape; a new
  session, a prompt, a question and its answer produce events and snapshots with the right `activity` and `request`;
  `dk watch` exits 0 when `dk serve` stops.
- The bridge: Rust tests against a running `dk-web` and `dk serve` with the fake agent: no cookie gives 401, a wrong
  `Host` gives 403, a foreign `Origin` on the WebSocket gives 403, `/?token=` sets the cookie, `/api/op` passes a
  request through as the owner (a session it starts has the owner in `started_by`), `/api/op` gives 503 when `dk serve`
  is down, and a WebSocket `attach` relays replay and live updates.
- The page: Playwright tests against `dk-web` and `dk serve` with the fake agent, in their own CI job, in Chromium
  and in WebKit, the Mac app's engine:
  the spinner while working, answering a permission request in place, "answered by" when the CLI answers first,
  a queued prompt, the banner when `dk serve` is killed and the reconnect when it comes back;
  the model and harness in the chat, the harness list and its launcher, the project tab, creating a workspace, and
  a new and a forked bot session (`docket-web/e2e/tests/test-drive.spec.js`); "Done" on an idle, a waiting and a
  working session, and none on a bot's main session (`docket-web/e2e/tests/done.spec.js`); the workspace tab,
  "Add repositories", "Delete workspace", "Add repository" and "New bot" (`docket-web/e2e/tests/operations.spec.js`); the commands
  and answering with the keyboard (`docket-web/e2e/tests/keyboard.spec.js`). Node is needed only for these.
- The chat's tool call details, permission diffs, stop reasons and slash commands: Playwright tests
  (`docket-web/e2e/tests/chat-acp.spec.js`) with the fake agent, which reports two commands on `session/new` and
  has the prompts `edit`, `permission edit`, `work <file>` (a run of tool calls) and `stop <reason>`.
- The model, `harness_ls` and `project_show`: Rust tests with the fake agent, which reports a model in
  `session/new` and changes it on the prompt `model <id>` (`tests/test_drive.rs`).

### Not in this spec

Search, a file tree, desktop notifications from the browser, the handover from the GUI, changing a session's model,
and reaching the GUI from another machine. Terminals and PRs have specs of their own
([terminals.md](terminals.md), [prs.md](prs.md)).

## Open questions

None for this build.

## Changes

- 2026-12-31, with phase 2 of [prs.md](prs.md): a workspace's PRs in its tab, one mark for a forge that does not answer on
  the project's row, and "Go to" by a PR.
- 2026-12-30, with phase 2 of [identities.md](identities.md): "Needs you", its count and ⌘J have what waits for me or for
  everyone, and what waits for others is folded below; ending or deleting what is for somebody else names them first.
- 2026-12-30, with [identities.md](identities.md): the snapshot has `you`, `people`, `mistakes` and `for`; on a shared docket
  the page names the others and their work, and a machine's section has the switch "Mine" or "Everyone's"; a banner names
  what has to change in the configuration.
- 2026-12-29, with [machines.md](machines.md): a section per linked machine in the sidebar, and `machines` in `watch`; a
  request may name another machine with `on`, which `dk-web` passes on, also from `/api/icon?…&on=<machine>`. A chat keeps
  what it showed until its session answers again.
- 2026-12-27, with [onboarding.md](onboarding.md), approved by me and implemented: the sidebar offers the bots in
  `bots_dir` that are not in the inventory, with `found_bots` in the snapshot and `bot_add` behind "Add".
- 2026-12-23, with [instances.md](instances.md): `dk-web` reaches the daemon at `DOCKET_SOCKET`, and is refused only in
  a session of that docket. The cookie is named after the port, so two dockets do not log each other out. A development
  build takes a free port, and the page of a development instance names it in its title and in a bar at the top.
- 2026-12-23, with [messages.md](messages.md), approved by me and implemented: messages show their sender in the chat;
  "Needs you" lists every waiting session, naming the bot that started it. The office's list of who needs me is the
  same list; its `!` stays yellow only for sessions I started.
- 2026-12-23, with [onboarding.md](onboarding.md), approved by me and implemented: "New bot" asks for a role,
  "New project" makes projects from URLs or a folder, "Clone" in the project tab, and `new_in` in the snapshot.
- 2026-12-22, with [office.md](office.md), approved by me: the office tab, with "Office" in the sidebar;
  `session_read` and `session_answer` are used there.
- 2026-12-22, approved by me: the note on the spikes' additions to the snapshot names projects too, since the
  terminal spike now gives an available project its `terminals`.
- 2026-12-22, requested and approved by me: runs of tool calls are folded to one line in the chat,
  so that a session shows mainly what the agent answers ("Runs of tool calls"). Built in the page alone.
- 2026-12-22, with [icons.md](icons.md), implemented: the snapshot's `icon`; `icon_show`, `icon_set` and `icon_read`;
  `GET /api/icon`; the chat header, which takes over the state from the footer; quieter rows; "Clear" asks first.
- 2026-12-22, revision 5, settled with me before building the proposed operations: how the workspace tab, "Add
  repositories", "Delete workspace", "Add repository" and "New bot" work, and `harness_ls` with `user`. Implemented.
  `dk bot new` now takes a folder starting with `~` as written, as the page sends it.
- 2026-12-21, with [project-sessions.md](project-sessions.md), whose "The GUI" section changes this spec: the
  snapshot gives each available project its own `sessions`; the sidebar lists them under the project, above its
  workspaces, with the project row showing their activity; the project tab has "New session", sending
  `session_new` with the space `project:<path>`; "Needs you" lists them; the table of operations adds the project
  tab to `session_new`. Where the two differ, project-sessions.md holds.
- 2026-12-21, revision 4, approved by me with [projects.md](projects.md): the snapshot gives each workspace's
  `repos` with checkout path and branch, and every state; the sidebar marks `setting_up` and `setup_failed`; the
  project tab lists the repositories from `docket.toml`; "New workspace" sends `ws_new` over `/api/stream`; the
  bridge streams `ws_new`, `ws_add` and `ws_setup`; the proposed workspace tab shows the end of `setup.log`, which
  it gets from `ws_show` (`dk ws show`), listed as proposed in the table of operations (projects.md revision 6).
  Built with projects.md: the snapshot, the sidebar marks (with sessions and terminals offered in `setup_failed`
  too), the project tab's repositories, and "New workspace" over `/api/stream`, waiting for its `result` and
  showing its error; the workspace tab stays proposed.
- 2026-12-19, approved by me: "End session" is built as "Done", after Orca's way of closing sessions so they
  leave the sidebar: in the chat's footer and on a session's row, asking first only when a turn or a request would
  be lost, closing the tab, and not on a bot's main session. Implemented.
- 2026-12-19, revision 3, approved by me: more of ACP in the chat, built in the page alone: tool call details
  (diffs, output, locations), the tool call's details on permission cards, stop reasons other than `end_turn`,
  and a menu of the agent's slash commands. Stop reasons come from `session.done` events and are live only;
  showing them in replay would change the attach stream, which `dk acp` clients share. Implemented.
- 2026-12-19, revision 2, after the first test drive ([`docs/feedback.md`](../feedback.md)), approved by me:
  - Added the rule that operations come to the CLI first and the GUI exposes them where they make sense, and the
    table of operations in the GUI.
  - Recorded what was built from the feedback ahead of this revision: `model` and `launcher` in `SESSION`, the
    harness list (`harness_ls`, `dk harness ls`), the project tab (`project_show`, `dk project show`), "New
    workspace" (`ws_new`), and "New session" on a bot, new or forked. This reverses "creating workspaces stays in
    the CLI" and takes forks off "Not in this spec".
  - Proposed, not built: "End session", "New bot", "Add repository", a workspace tab with "Add repositories" and
    "Delete workspace".
  - Noted the spikes' additions to the snapshot and the bridge (`prs`, `terminals`, `term_attach`) as outside this
    spec.

- 2026-12-19, implemented: `session_answer` takes an optional `rid`, so an answer from the page never lands on a
  later request; the snapshot gives each project `available`; `/api/op` answers 400 to a request that is not JSON
  or that is a streaming operation.
- 2026-12-19: accepted.
- 2026-12-24, with phase 1 of [app.md](app.md): `docket-web` is a library with the `dk-web` binary; the page's tests
  run in WebKit too, where Tab reaches every button; in the app, the page's banner has "Start".
- 2026-12-25: the page asks and shows errors in dialogs of its own, not the browser's, which the Mac app's web view
  lacks ([app.md](app.md), "Changes").
