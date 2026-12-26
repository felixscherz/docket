# The app, checked by hand

What the app's tests cannot reach, since macOS offers no other way ([docs/specs/app.md](../docs/specs/app.md),
"How it is verified"). Go through it after a change to the app, on the app installed with `scripts/install-app.sh`.
Phase 3 adds shortcuts to it.

Agents in a session of docket: never install into `~/Applications` or `$CARGO_HOME/bin`. Install into a scratch folder
(`--app-dir`, `--bin-dir`), and start the app there with `open -n <app> --env DOCKET_STATE_DIR=<folder>/state
--env DOCKET_CONFIG_DIR=<folder>/config`, with the session's `DOCKET_*` variables unset, since `open` passes them on.
A click in the Dock cannot be made from a script.

## Phase 1: `dk serve` and the window

1. With no `dk serve` running, open docket from the Dock: the window says "Starting docket…", then shows docket's
   page; `dk serve status` shows a daemon whose binary is the `dk` in `docket.app`.
2. Start a session with a real harness: it finds the same harnesses as one started from a terminal.
3. Open a terminal in the page and type in it.
4. Close the window with its red button: the app stays in the Dock. Click it there: the window comes back.
5. ⌘W (Window › Close Window) does the same.
6. Quit with ⌘Q while the session works: `dk serve` and the session go on. Open docket again: it connects, and the
   session is still there.
7. `dk serve stop` while the app is open: the banner says "dk serve stopped." with "Start"; nothing restarts it.
   "Start" starts it, and the page reconnects.
8. A link in an agent's text to a web page opens in the browser; the window stays on docket.
9. docket › Quit and Stop dk serve: the alert names the sessions that are working or waiting. "Cancel" leaves both
   running; "Stop and Quit" stops `dk serve` and quits.
10. Make `dk serve` fail (for example, make `instance.toml` in the state folder a folder) and open docket: the window
    says "dk serve did not start", with the end of `serve.log` and "Try again". Undo the cause; "Try again" opens
    docket's page.
11. With a `dk serve` of an older build running, open docket: the alert names both builds and the busy sessions.
    "Keep this one" leaves a line in the banner; "Restart dk serve" restarts it with the app's `dk`.
12. From a terminal in a session of docket, `open -n docket.app` with the session's variables: the app does not start
    (it refuses inside a session).
13. "Delete workspace" on a throwaway workspace: the page asks. "Cancel" keeps it; "Delete workspace" deletes it.

That the window shows docket's page logged in, not the bridge's 401 page, is also a test
(`the_window_shows_docket_page_logged_in`), and the app logs it: "docket: the window shows docket's page".

Last checked: 2026-12-24 by the agent that built phase 1, on a scratch install. Item 1 passed from `open`, not the
Dock, but only once the app was fixed to log the window in; the first check took a page load for docket's page, and
the user's first install showed the 401 page. Items 5, 6 (quit; with the fake agent), 9, 11 and 12 passed. Item 4 could not be checked from a script: macOS does not
activate an app for a synthesized Dock click. Items 2, 3, 7, 8 and 10 were checked through tests only.

## Phase 2: notifications

The rules are tests (`tests/notifications.rs`); what macOS does with them is not. macOS gives notifications only to an
app in `~/Applications` or `/Applications`, so this needs the installed app, and its first two items a Mac that has not
answered for `dev.docket.app` yet.

1. Open docket for the first time: macOS asks whether docket may show notifications. Before answering, "Needs you" says
   "Notifications are off."; its button opens docket's page in the system's settings.
2. Allow them: the line goes within a few seconds.
3. With another tab open, have a session you started ask for permission: a banner names the space and what is asked,
   and there is no second one from Script Editor. Clicking it opens the chat with the request.
4. The same with the window closed (red button): the click brings the window back with the chat.
5. The same, but quit docket before clicking: the click opens docket, which shows the chat.
6. Leave a request's notification in Notification Center and answer it with `dk session answer`: it goes. The number
   in the Dock goes down with "Needs you".
7. Quit docket and have a session ask: Script Editor's notification comes, as before.
8. With a session's chat in front, let it finish a turn: no banner. In another app, it comes.
9. docket › Open at Login is checked, and docket is in the system's Login Items. Log out and in: docket is in the Dock
   without a window. Uncheck it, quit and open docket: it stays unchecked.
10. Name an older `dk` by its path in a `__notify` handler of `config.toml` and open docket: the banner says so.
11. Install again with `scripts/install-app.sh` from a changed build and open it: notifications still come, without a
    new question.
