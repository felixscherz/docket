# The app: docket on the Mac

Status: Implemented
Date: 2026-12-23

A Mac app that shows docket's GUI in a window of its own, brings me to what needs me from a notification, and
can be used from the keyboard. It builds on [gui.md](gui.md) and [spaces.md](spaces.md).
The spike behind it is [spikes/app.md](../spikes/app.md).

## Background

The GUI is a page in the browser, served by `dk-web`. Three things get in the way of using it all day:

- **A notification leads nowhere.** `dk __notify` shows it through `osascript`, so clicking it cannot open the
  session that waits. I have to find the browser tab, then the session.
- **The browser owns the keyboard.** ⌘W, ⌘T and ⌘1 to ⌘9 act on the browser's tabs, not docket's.
- **Starting takes two processes and a URL.** `dk serve` and `dk-web` each need a terminal.

## Goals and non-goals

Goals:

- From a notification, one click brings me to the session that needs me.
- I can switch, open and close things without the mouse.
- Opening the app is all it takes to use docket; it uses a `dk serve` that already runs.

Non-goals:

- **A phone app**, other platforms, and connecting to a `dk serve` on another machine.
- **Distribution to others**: signing with a developer account, notarizing, automatic updates.
- **A second GUI.** The page stays one codebase, and `dk-web` in the browser stays.
- An embedded browser and diff tabs. [decisions.md](../decisions.md) lets them be revisited once there is an app;
  they are not part of it.
- Answering a request from the notification itself.

## Success criteria

- With the window closed, a permission request of a session I started shows a notification; clicking it shows that
  session's chat with the request.
- After a request is answered anywhere, the app's notification for it is gone.
- After a login, opening the app gives a working GUI, and a session started in it finds the same harnesses as one
  started from a terminal.
- Quitting the app does not interrupt a session.
- I can get from any tab to any session, and answer what waits, with the keyboard only.

## Reasoning

- **Tauri around the page we have.** It is Rust like the rest, uses the system's WebKit, and needs no second UI.
- **The handlers still decide what notifies me.** Notifications are `[[on]]` handlers in my configuration, filtered by
  `started_by`. An app that chose its own events would be a second rule beside them, and notify twice. So the app is
  a better way for `dk __notify` to show an event, and nothing else.
- **`dk serve` stays a process of its own.** Sessions must survive a crash, an update or quitting of the app.
- **The page gets no access to the Mac.** It shows text written by agents, so the app calls the page, and what the page
  can ask of the app is a fixed, harmless list.
- **After I quit the app, a notification is only a text again.** Quitting is deliberate, so an event does not bring the
  app back. Opening at login keeps that case rare.

## Alternatives considered

- **Safari's "Add to Dock".** Almost no work, but it cannot start `dk serve` and gives no shortcuts of docket's own.
- **Electron.** One engine everywhere and a strong embedded browser, but it adds Node and its own Chromium to a Rust
  project. Worth another look if the embedded browser becomes the point.
- **SwiftUI or a Rust-native UI.** The page, the chat and the office would be written and kept a second time.
- **Tauri's notification plugin.** It reports clicks, but cannot withdraw a notification on macOS.
- **The app watches events and notifies by itself.** Simpler, but a second rule beside the handlers.
- **`dk serve` as a login service only.** It would run before the app is opened, but needs setting up, and the app
  must cope without it anyway.
- **`dk __notify` opens the app when it is not running.** Every notification would lead somewhere, but the app would
  come back each time I quit it.
- **An installed Chromium web app with web notifications.** Little native code, but something must still start
  `dk serve`, and its shortcuts were not tested.
- **`dk serve` inside the app's process.** One process less, but quitting the app would end every session.

## Design

### The primitives

- **The app** (new): the Mac application `docket`, a client of `dk serve` that shows the page. The crate is
  `docket-app`, which depends on `docket` and `docket-web`; neither depends on it.
- Everything else keeps its name and meaning. The app adds no operation to the core.

### `dk serve` and the app (NORMATIVE)

- When it opens, the app connects to the `dk serve` that answers on `dk.sock`. When none does, it starts one, with the
  environment of my login shell and detached from the app.
- Quitting the app leaves `dk serve` running, whoever started it. The menu has "Quit and Stop dk serve", which names
  the sessions that are working or waiting and asks first.
- When `dk serve` stops while the app is open, the app does not start it again by itself. The page's banner says that
  it stopped, and has a "Start" button in the app.
- When `dk serve` does not start, the window says so, with the end of `serve.log` and "Try again".
- The app refuses to start when `DOCKET_SESSION` is set, as `dk serve` and `dk-web` do.
- This revises "`dk serve` starts only by hand or as a login service" (decisions.md, 2026-12-18). It still holds
  that no command starts it, and nothing inside a session does.

- When the running `dk serve` is of another build than the app, the app says so and offers to restart it, naming the
  sessions that are working or waiting. It goes on working with it as far as it can.

Guidance: the environment is read once per start from `$SHELL -l -i`, with a time limit, after which `dk serve` is
started with the app's own environment and the window says so. The app carries the `dk` it was built with.
The "Start" button is a link the app catches (see "The window and the page"). To compare builds, `dk serve` says its own in
the answer to `ping`; one that does not say it is another build.

### Notifications (NORMATIVE)

- `dk __notify` offers its event to the app over a socket in the state folder, `app.sock` (mode 0600). The app answers
  `handled` when it showed the event or left it out by a rule below, and `dk __notify` is done. When there is no app,
  no answer within a second, or no permission, `dk __notify` shows the event through `osascript`, as today. The app
  shows nothing for an offer whose sender has gone. So a handler needs no change, once the `dk` it names is current.
- A notification names the space, its machine when that is another one, and what happened. For `session.waiting` it says what is asked.
- Clicking it brings the window to the front, also when it was closed, and opens the session's chat. Clicking one
  that is left from before the app quit opens the app and does the same. An event without a session opens
  "Needs you". When the session is gone, "Needs you" opens and says so.
- A session has at most one notification for `session.waiting` and `session.done` together; a new one replaces it.
  - One for `session.waiting` is not shown when the session no longer waits, and is withdrawn once it does not.
  - One for `session.done` is withdrawn when the session starts another turn.
  - Both are withdrawn when I look at the session's chat, and when the session ends.
  - When the app opens, it withdraws those that no longer hold.
- A `notify` event has a notification of its own, withdrawn when I click it or dismiss it in "Needs you".
- No notification is shown for the session whose chat is in the active tab of the focused window.
- The number on the icon in the Dock is the number on "Needs you". What "Needs you" lists is not decided here
  ([gui.md](gui.md), [messages.md](messages.md)).
- The app asks for permission the first time it opens. While it has none, "Needs you" says that notifications are
  off, with a button to the system's settings.
- The app opens at login, hidden, unless I turn that off in its menu.

### Keyboard

NORMATIVE. Every shortcut is an item in the app's menu, uses ⌘, and works while a terminal or a text box has the
focus, so keys without ⌘ always reach the shell.

| Shortcut | What it does |
| --- | --- |
| ⌘K | Go to: type part of a name, choose a bot, project, workspace, session or terminal |
| ⌘J | Go to the next entry of "Needs you" |
| ⌘1 to ⌘8, ⌘9 | the tab at that place, the last tab |
| ⌘⇧[ and ⌘⇧] | the tab to the left, to the right |
| ⌘W, ⌘⇧W | close the tab (the window, when no tab is open), close the window |
| ⌘T | New session in the space of the current tab |
| ⌘⇧T | New terminal in the space of the current tab |
| ⌘0 | "Needs you" |

- NORMATIVE. An open request can be answered with the keyboard alone. It takes the focus when I come to its chat by
  ⌘J or a notification, and ⌘J in a chat that waits focuses its request. For options, the arrow keys choose and Enter
  answers; nothing is chosen beforehand, so a stray Enter answers nothing. In a form, Tab reaches every field and
  button, also in WebKit, where it skips buttons by default.
- Guidance: the terminal library takes ⌘ keys for itself today. A listener in front of it keeps all but ⌘C and ⌘V from
  it, without preventing them ([spikes/app.md](../spikes/app.md)).
- The page has one function per command, which the menu calls. In the browser, "Go to" also opens with ⌘K.

### The window and the page

- NORMATIVE. Closing the window hides it; the app stays in the Dock, and clicking it there shows the window again.
- NORMATIVE. The window shows only docket's page. A link to anywhere else opens in my browser.
- NORMATIVE. The page has no access to the app's native functions. It can ask for two things, through links the app
  catches: start `dk serve`, and open the notification settings. The same links in an agent's text do nothing.
- Guidance: `docket-web` becomes a library with the `dk-web` binary on top, and the app runs that bridge in its own
  process, with the security of gui.md unchanged. It uses a fixed port other than 7766, since the page's open tabs
  are stored per address, and any free port when that one is taken.

### Building and installing

- NORMATIVE. One command in the repository builds the app and installs it in `~/Applications`, signed ad hoc. macOS
  gives no notifications to an app in a temporary folder. It installs the `dk` of the same build too.
- NORMATIVE. `cargo build --workspace` and `cargo install` for `dk` and `dk-web` need nothing new. The app is built
  and tested apart, on macOS.

- Once [instances.md](instances.md) is built: an app run from a target folder uses its development instance, with a
  bundle identifier of its own, so it never takes over my docket or its notifications.

### What this changes in other specs

These change when the part is built:

- spaces.md, "The host": the app too may start `dk serve`.
- gui.md: `docket-web` is a library with the `dk-web` binary; the shortcuts and the keys of a request; WebKit as a
  second browser in the page's tests.
- files.md: `app.sock`.
- `AGENTS.md`: the crate, and how the app is built and tested.

### How it is verified

- `dk serve`, `app.sock` and the choice of `osascript`: Rust tests, with a stub in place of macOS's notifications and
  `osascript`.
- The commands and the request card's keys: Playwright tests of the page, in Chromium and in WebKit.
- By hand, since macOS offers no other way: the permission, a banner, a click with the window open, closed and the
  app not running, and every shortcut with a terminal focused. The list is kept with the app.

## Revisit when

- I still get `osascript` notifications often, or miss some, or get them twice.
- WebKit keeps breaking what works in Chromium, or the terminal is worse than in the browser.
- I want an embedded browser: Tauri's support for several webviews in a window is still marked unstable.
- Others are to install it, or `dk serve` runs on another machine.
- I often find `dk serve` stopped after a login, which argues for a login service.

## Open questions

- **Does the permission survive a rebuild?** An ad-hoc signature changes with each build. If it does not, the
  install command signs with a certificate made once on this Mac.
- ~~**Why does a click in the office sometimes miss in WebKit?**~~ Answered while building phase 1; see Changes.

## Changes

- 2026-12-24, phase 1 ([app-phases.md](app-phases.md)), settled with the tech lead before building. Adaptations, none
  of which changes the design:
  - **Which build.** A build id, `<version>+<commit>`, with `.dirty.<hash>` when the sources differ from the commit,
    is fixed at compile time in one place, `docket::BUILD` (`build.rs`), so `dk`, `dk-web` and the app get it the
    same way. `dk serve` puts it as `build` beside `data` in its answer to `ping` (`data` stays `"pong"` for older
    clients), and `dk --version`, `dk-web --version` and `dk serve status` show it. The version alone, the same
    everywhere today, could not tell builds apart.
  - **The window's messages.** When `dk serve` does not start, the window shows a page of the app's own, not
    docket's page, with the error, the last 20 lines of `serve.log` and "Try again". Lines for docket's page (the
    login shell gave no environment; a daemon of another build was kept) go through one function the app calls on
    the page, `window.docketApp.notice(text)`; the page never calls the app.
  - **The caught links** are `docket-app://start` and `docket-app://retry` with a key new for each launch, `?k=…`,
    which the app gives the page as `#app=<key>` when it opens it. The page keeps it for reloads of the tab and shows
    "Start" only when it has one, so the page in the browser is unchanged. The app ignores a link without the key,
    and the page's sanitizer already drops unknown schemes from agents' text.
  - **The login environment** is read each time the app starts `dk serve`, not once per launch, within 5 s
    (scaled by `DOCKET_TIMEOUT_SCALE`); after that `dk serve` has the app's own environment and the page's banner
    says so.
  - **Another build.** An alert names both builds and the sessions that are working or waiting, with
    "Restart dk serve" and "Keep this one"; keeping it puts a line in the banner.
  - **"Quit and Stop dk serve"** always asks, naming the sessions that are working or waiting or saying there are
    none. A stop that fails is shown, and the app stays open. Both alerts are the app's own (`NSAlert`), not
    Tauri's dialog plugin, which shows them through the system and cannot be driven by the checklist's scripts.
  - **Installing.** `scripts/install-app.sh` builds `dk`, `dk-web` and the app once, in release, installs
    `~/Applications/docket.app` with that `dk` inside, and copies `dk` and `dk-web` to `$CARGO_HOME/bin`, where
    `cargo install` puts them, so the `dk` on `PATH` is the app's build. `--app-dir` and `--bin-dir` install
    elsewhere; with either default it refuses to run in a session of docket. A running app at the destination is
    quit first and not reopened. The bundle identifier is `dev.docket.app`.
  - **The crate.** `docket-app/` is a Cargo workspace of its own, sharing the root's `target/`, so that the root
    workspace and Linux need nothing of Tauri's. An app run from `target/` is a development build by the rules of
    [instances.md](instances.md), so it already uses the development instance and the `dk` beside it; a bundle
    identifier of its own for it stays unbuilt. The installed app's page is on port 7767, else any free one; a
    development build's on any free one.
  - **Tests.** The app has two internal commands, `docket-app __startup` and `docket-app __busy`, which run its
    start-up and its list of busy sessions without a window, so Rust tests run them against the real `dk`. One test
    opens the window (see "Logging the window in" below); the rest of what needs a window is in
    `docket-app/CHECKLIST.md`, checked by hand.
  - **The office's missed click in WebKit**: the canvas got its size from a `ResizeObserver`, which WebKit can call
    only after the first frames. Until then the office drew the canvas's default 300 × 150 stretched over the pane,
    with the camera fitted to it, so a click there missed; the test read a person's place in that moment. The office
    now measures the canvas when its tab is shown, and reports no places before it has.
  - **Tab in WebKit**, which skips buttons by default, reaches every button: the page gives each button without a
    tabindex `tabindex="0"`. This is part of phase 3's keyboard, built now so that the page's tests pass in WebKit.
- 2026-12-24, phase 1, after the first install showed only the bridge's 401 page. Adaptations:
  - **Logging the window in.** Opening `/?token=` in the window did not log it in, for two reasons in WebKit: it
    stores the cookie of that answer's redirect but leaves it off the redirected request, and it leaves the
    `SameSite=Strict` cookie off a navigation away from the app's own page (`tauri://localhost`), which it counts as
    coming from another site, though the request says `Sec-Fetch-Site: none`. The bridge and its cookie stay as
    [gui.md](gui.md) has them. The app puts that cookie (`HttpOnly`, `SameSite=Strict`, `Path=/`, for `127.0.0.1`)
    into the window's store itself, through `docket_web::Bridge::cookie`, and opens docket's page from
    `about:blank`, without the token in the window's address or history.
  - **Checking the window.** Once a page of docket's origin loads, the app checks that it is docket's page (its
    script ran) and not the bridge's 401 page, and logs which. When it is not, the window shows the app's own page,
    "docket did not open", with "Try again". A test opens the window and expects docket's page.
  - **A development build's store.** The window of a development build has a WebKit store that ends with the app:
    its page is on a new port every launch, so nothing it stored would be found again, and no cookie from an earlier
    run can hide a login that fails. The installed app keeps its store, and so the page's tabs.
- 2026-12-25, phase 1, after a review. Adaptations:
  - **The page's dialogs.** The app's web view shows none of the browser's: `confirm` answers "Cancel" and `alert`
    shows nothing. So "Delete workspace" and "Done" on a busy session did nothing. The page asks and tells in dialogs
    of its own, in the browser too. The focus starts on "Cancel".
  - **The login environment** is read up to a mark after it, not to the end of the shell's output, which a process
    that the shell's startup files leave running can hold open past the time limit.
  - **Busy sessions that cannot be listed.** The alerts then say so, rather than that no session is busy.
  - **A `dk serve` that does not stop** within 25 s (scaled by `DOCKET_TIMEOUT_SCALE`), which leaves room for the
    20 s it may take, is a failed stop: the app shows it, stays open and starts no other. `dk serve stop` and
    `dk serve restart` fail the same way.
- 2026-12-26, phase 2 ([app-phases.md](app-phases.md)). What the spec left open, and adaptations, none of which changes
  the design:
  - **How the app knows what I look at.** The page still never calls the app. The app asks it, once a second and for
    every offer, through `window.docketApp.state(allowed)`: the session in the active tab, the number on "Needs you",
    and the `notify` events dismissed there, each named by a key both sides make from the event. So a notification of
    a chat I open goes within about a second, and the number in the Dock follows as late. A click calls
    `window.docketApp.open(session)`, again each second until a page is there to take it.
  - **What still holds.** The app follows `dk serve` with `watch`. Before it shows or withdraws anything it asks for a
    new snapshot, since one in the stream can be older than the notification. A `session.done` is also left out when the
    session already works again, and a `session.waiting` when another request is open by then, which has its own event.
  - **The session I look at** has no notification for any of its events, `dk notify` included.
  - **A click on a `notify` event** opens the chat of the session that sent it, or "Needs you" without one; its entry in
    "Needs you" stays until I dismiss it. Other events a handler of mine passes to `dk __notify` are treated alike.
  - **The offer.** One JSON line each way. The app gives up on an offer after 0.8 of the second its sender waits, so
    that both do not show it. The app asks macOS not to slow it down in the background, which would cost it that second.
  - **After a restart**, a left notification is known by its identifier, which has the session and a hash of the
    docket's state folder, so apps of several instances leave each other's alone. A request is compared by its text.
  - **Opening at login** uses `SMAppService`, whose switch is also in the system's settings; what I turn off in either
    place stays off. Only the installed app on the default folders does it. An app run from a target folder is in no
    bundle, so macOS gives it no notifications, and `osascript` shows them.
  - **No sound**, as before.
  - **Tests.** `docket-app __notifications` runs all of it but macOS and the window, for which it has a stub that prints
    what it is told, against the real `dk serve` and `dk __notify`.
  - **The signature.** `scripts/install-app.sh` still signs ad hoc, but gives the signature a requirement that names only
    the bundle identifier. Without one it names the hash of the one build. Whether macOS then keeps the permission is
    not shown yet, so the open question stays, and with it the certificate as the way out.
  - **Handlers that name another `dk`.** The first try by hand showed no notification of docket's: the handlers named
    the path of the `dk` that had first written the configuration, a build from before the app that no installation
    replaced, so `osascript` showed them. A new configuration now has `dk __notify`, which is the daemon's own `dk`
    (messages.md, "Finding `dk`"). For an earlier one, the app says in the page's banner which other `dk` its handlers
    run; it does not change the configuration.
- 2026-12-26, phase 3 ([app-phases.md](app-phases.md)). What the spec left open, and adaptations, none of which changes
  the design:
  - **The menu.** "File" has New Session, New Terminal, Close Tab and Close Window; "Go" has the rest. An item calls
    `window.docketApp.commands.<name>()`, one function per command. A command brings a closed window back, except ⌘W and
    ⌘⇧W, which do nothing then. `closeTab()` answers whether there was a tab, and the app closes the window when there
    was none, or when the window shows the app's own page.
  - **"Go to"** finds by words in the path (`proj › w › 3f9a`), names that start with the text first. A bot stands for
    its main session; choosing one that has none starts it.
  - **⌘T and ⌘⇧T without a space**, as in "Needs you" and the office, ask for one first, in the same list. ⌘T opens the
    form "New session" over the page.
  - **⌘J** goes to the entry after the last one, and round. In a chat that waits it focuses the request, and from the
    request it goes on. A `notify` event is an entry of "Needs you", so ⌘J focuses it there, where Tab reaches
    "Dismiss". When nothing waits, "Needs you" opens and says so.
  - **The focus.** A request's card has it first, with no option chosen; the arrows go through the options and round.
    For a form too it is the card, not the first field, since Enter in a field answers. After an answer it stays on the
    closed card, from where Tab reaches the text box. Any other command that shows a chat focuses its text box, and one
    that shows a terminal the terminal; a click with the mouse moves no focus.
  - **⌘⇧[ and ⌘⇧]** go round at the ends.
  - **While the page asks something** ("Delete workspace?"), the commands do nothing. ⌘W closes "Go to" and "New session"
    first.
  - **Tab in WebKit** skips checkboxes and lists as well as buttons, so these get `tabindex="0"` too.
  - **Tests.** `docket-app __shortcuts` presses every shortcut on the app's menu, without a window, and prints the items
    it reached. That the web view passes a key on to the menu, from a terminal too, is in `docket-app/CHECKLIST.md`.
- 2027-01-01, with revision 2 of [machines.md](machines.md): notifications about sessions on linked machines follow the same
  rules. Whether one still holds is asked of that machine; while it is away, its notifications stay. A notice dismissed in
  another window withdraws its notification too.
