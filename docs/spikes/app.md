# Spike: docket as a Mac app

Date: 2026-12-23. Question: can a small Tauri app show the page of `dk-web`, run or find `dk serve`, give native
notifications that lead to a session, and take shortcuts the browser keeps? The design that came of it is
[app.md](../specs/app.md).

Code in `spikes/app/`, outside the Cargo workspace. Nothing in `dk` or `dk-web` changed. To try it by hand:

    cargo build --workspace && spikes/app/try.sh     # a docket of its own, with a notification to click
    spikes/app/try.sh stop                           # removes the app and its files

Run on macOS 26.6 with tauri 2.13.1, wry 0.58.2 and tauri-plugin-notification 2.8.1.

## What it showed

- **`dk serve` can be started by the app and outlive it.** Started in a session of its own (`setsid`), it kept
  running when the app quit, and the next start of the app connected to it.
- **Its environment must come from a login shell.** Opened as from Finder, the app has only
  `/usr/bin:/bin:/usr/sbin:/sbin`. With the environment of `$SHELL -l -i`, read in 105 ms, a launcher found
  `claude`, `opencode` and `node`.
- **Notifications need no Apple developer account, but a proper place.** The current API
  (`UNUserNotificationCenter`) refused the ad-hoc signed app in a temporary folder ("Notifications are not allowed for
  this application"), and gave the permission prompt for the same app in `~/Applications`.
- **An unanswered prompt ended in a refusal.** The prompt disappeared when the app quit, and the next start got
  "not allowed" without a prompt. macOS still reports no error when such an app sends a notification, so the app must
  ask for its permission state.
- **A click arrives.** Tried by hand with `try.sh`: with the permission given, a click on the notification of a waiting
  session reached the app, which opened that session's chat.
- **A notification can be withdrawn** with that API. Tauri's plugin cannot do so on macOS, by its own documentation.
- **Shortcuts reach the app.** ⌘1, ⌘2, ⌘W and ⌘T, sent through the application as key events, ran the menu's items
  with the page focused.
- **The terminal swallows ⌘ keys.** Tried by hand, ⌘1 switched tabs, but not from a terminal: ghostty-web encodes ⌘
  with a key for the shell and marks the event as handled, so macOS never offers it to the menu. A `keydown` listener
  on the terminal's box, in the capture phase, that stops ⌘ keys other than ⌘C and ⌘V lets them through: checked on
  the real page in WebKit and Chromium, where Ctrl and plain keys still reached the terminal.
- **A closed window can stay hidden**, and events still arrive.
- **The page works in WebKit**, with two differences. The Playwright tests with `--browser=webkit` passed 58 of 60:
  - `icons.spec.js:117`: Tab does not reach buttons, as in Safari.
  - `office.spec.js:76`, a click on a person: failed in the suite, and in 2 of 5 runs alone, where Chromium passed
    5 of 5. The cause is not known.

## Not shown

- A click with the window closed, or with the app not running.
- Shortcuts from a terminal in the app itself, with the listener above.
- Whether the permission survives a rebuild, which changes an ad-hoc signature.
