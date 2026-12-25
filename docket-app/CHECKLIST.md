# The app, checked by hand

What the app's tests cannot reach, since macOS offers no other way ([docs/specs/app.md](../docs/specs/app.md),
"How it is verified"). Go through it after a change to the app, on the app installed with `scripts/install-app.sh`.
Phases 2 and 3 add notifications and shortcuts to it.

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
