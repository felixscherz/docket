# Phases of the app

Spec: [app.md](app.md)
Status: Accepted
Date: 2026-12-23

Phase 1 comes first. Phases 2 and 3 need only phase 1 and can be built in either order or at once.

## Phase 1: Open the app instead of two terminals

Status: Implemented (2026-12-24; what was adapted is in [app.md](app.md), "Changes")

- **Delivers:** "`dk serve` and the app" (NORMATIVE), "The window and the page" (its NORMATIVE parts), and "Building and
  installing" (NORMATIVE). The page's tests also run in WebKit, with the office's missed click explained and fixed.
- **Leaves out:** the "notification settings" link (phase 2). The menu has the usual Mac items, "Quit and Stop
  dk serve" and "Close Window" on ⌘W, which becomes "Close Tab" in phase 3.
- **Depends on:** none.
- **Lets us check:** the criteria on opening after a login with the same harnesses, and on quitting without interrupting
  a session; whether WebKit is good enough for a day's work; the revisit situation of finding `dk serve` stopped.
- **Done when:** I run the install command, open docket from the Dock with no `dk serve` running, work with a real
  harness and a terminal, quit, open it again, and the session has gone on.

## Phase 2: Notifications that lead to the session

Status: Implemented (2026-12-26; what was adapted is in [app.md](app.md), "Changes")

- **Delivers:** "Notifications" (NORMATIVE), with opening at login and the link to the notification settings.
- **Leaves out:** the request taking the focus after a click (phase 3).
- **Depends on:** phase 1. The Dock shows whatever number "Needs you" has, so it need not wait for messages.md.
- **Lets us check:** the criteria on the click and on answered requests; the open question whether the permission survives
  a rebuild, to be answered first; clicks with the window closed and with the app not running, which the spike did
  not show; the revisit situation of missed or double notifications.
- **Done when:** a real agent asks for permission while the window is closed, I click the notification and see its
  request, and a request answered with `dk session answer` takes its notification away.

## Phase 3: The keyboard

Status: Implemented (2026-12-26; what was adapted is in [app.md](app.md), "Changes")

- **Delivers:** "Keyboard" (its NORMATIVE parts): the shortcuts, ⌘K, ⌘J, answering a request, and ⌘ keys from a terminal.
- **Leaves out:** nothing.
- **Depends on:** phase 1. After phase 2, a request also takes the focus when I come from a notification; whichever of
  the two phases is built last adds that.
- **Lets us check:** the criterion on using it with the keyboard only; whether the shortcuts are the right ones.
- **Done when:** starting in a terminal tab, I reach a waiting session, answer an option and a form, open a new
  session and close its tab, all without the mouse.

## Not planned yet

- A development instance for an app run from a target folder: waits until [instances.md](instances.md) is built.
