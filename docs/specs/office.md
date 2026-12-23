# The office: a view of all work as a place

Status: Implemented
Date: 2026-12-22

A tab in `dk-web` that shows bots, projects, workspaces and sessions as a pixel-art office seen from above, live.
It builds on [gui.md](gui.md) and changes nothing in the core.

## Background

The sidebar lists everything, but as text: seeing where work is going on means reading it.
The spike ([`docs/spikes/office.md`](../spikes/office.md)) showed that an office is readable at a glance and fun to
look at, and that `watch` and `session_read` already give all it needs.

## Goals and non-goals

- See at a glance who is working, who waits on me, and which project is quiet.
- Answer a request there, and get from a person to their chat.
- Not a second GUI: starting, ending and prompting sessions, and creating things, stay in the sidebar and the tabs.
- Rooms do not keep their place: they are arranged anew to be drawn as large as possible.

## Success criteria

- A session started anywhere appears at its table without a reload, and leaves when it ends.
- A permission request or question can be answered without leaving the office.
- Clicking a person and "Open chat" shows that session's chat.

## Reasoning

- **A tab in `dk-web`**, not a page of its own: it gets the token, the `watch` stream and the chats, and one more
  tab is all it takes. The spike's own server had no token.
- **Watch and answer, nothing more.** A request is what makes me stop at a table, so it is answered there; for
  everything else the chat and the sidebar exist.
- **A picture of the primitives, not new ones.** Rooms, tables and people are never names in the CLI or in files.

## Alternatives considered

- **A game engine or sprite sheets.** Nicer art, but a dependency and binary files. Lost to a canvas and sprites
  written as text in the source.
- **Fixed places for rooms.** Easier to remember, but needs a stored layout and leaves holes. Not needed for now.

## Design

### What stands for what (NORMATIVE)

| docket | office |
| --- | --- |
| bot | a robot at a desk in the bots' room, in its icon's colour; switched off when it has no main session |
| a bot's other sessions | small robots beside its desk |
| project | a room with its icon and name; closed when `available` is `false` |
| workspace | a table with its slug, which grows with its sessions |
| session in a workspace | a person at its table, who looks the same every time |
| session in a project folder | a person at a counter labelled `folder` in the project's room |
| `started_by` | the shirt: the bot's colour, else white |
| `activity` | dots for `working`, `!` for `waiting`, a coffee for `idle`; `!` is yellow when `started_by` is `me` |
| state `interrupted`, `error`, `handed_over` | `Z`, `X`, `>_` |

Guidance: a room is dimmed when none of its sessions works or waits; the laptop's lid is coloured by harness; boxes on a table mean it
is being set up, a red flag that setup failed; papers are its PRs; a `notify` event of a session shows as a speech
bubble for ten seconds. A person seen from behind shows `working` on the screen instead of dots.

### The tab

- NORMATIVE. "Office" in the sidebar, under "Needs you", opens the tab. Like other tabs it is remembered.
- NORMATIVE. It draws the page's own `watch` snapshot. A new session walks in, from its bot's desk when a bot
  started it, otherwise through the entrance; an ended one walks out. Nothing moves while the tab is hidden, and
  people take their seats at once then, or when the system asks for reduced motion.
- A bar shows the numbers, who needs me, and a legend. Drag pans, scroll zooms, `0` fits, `N` goes to the next
  session that needs me, Escape closes the dialogue.
- NORMATIVE. Everything that can be clicked is also a button for the keyboard and screen readers, whose label says
  what it is and its activity or state.

### The dialogue (NORMATIVE)

- Clicking a person or robot shows its handle, where it is, activity or state, harness, model, who started it, and
  what it said in its last turn (`session_read`, read again when its activity changes), with "Open chat".
- When it has an open request, the dialogue has the same card as the chat (gui.md, "Requests in the chat"), which
  answers with `session_answer` and the request's `rid`.
- Clicking a table shows the workspace's facts, with "Open workspace"; the counter and a room's sign offer "Open
  project"; a switched-off robot's desk says how to start it.
- The dialogue closes when what it is about is gone.

### Failures (NORMATIVE)

- When `dk serve` is not reachable, the office keeps its last state under gui.md's banner, and answering is disabled.
- When an answer fails, the core's error is on the card, and stays until the next request or the dialogue closes.
- When a request is resolved elsewhere, its card goes; the dialogue does not say by whom, the chat does.
- When `session_read` fails, its error is shown in place of what was said.

### How it is verified

- Playwright, `docket-web/e2e/tests/office.spec.js`, against `dk-web` and `dk serve` with the fake agent, through the
  buttons and by clicking on the canvas. How it looks is checked by eye.

## Revisit when

- There are so many projects that the office no longer fits at a readable size.
- I look for a room where it used to be.
- I want to start or prompt sessions from here.

## Open questions

None for this build.
