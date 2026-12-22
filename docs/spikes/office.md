# Spike: docket as a retro office

Date: 2026-12-22. Settled and built the same day as a tab in `dk-web`: [office.md](../specs/office.md).

Question: is a top-down, pixel-art office a fun and readable overview of bots, projects,
workspaces and sessions, and can it be built on the `dk` commands that exist?

Code in `spikes/office/`, apart from the product: plain Node and a canvas, no dependencies, no build step.
Nothing in `dk` or `dk-web` changed.

    node spikes/office/serve.mjs --open           # the running docket, from a shell where `dk` reaches it
    node spikes/office/serve.mjs --demo --open    # made-up data that keeps changing; needs no dk serve

`--port` changes the port (7767), `$DK` the `dk` it runs.

## What it shows

| docket | office |
| --- | --- |
| bot | a robot at a desk in the bots' room, in its icon's colour; grey when it has no main session |
| a bot's other sessions | small robots beside its desk |
| project | a room, with its icon and name on the wall; dimmed when nobody there works or waits, "closed" when its folder is missing |
| workspace | a table, which grows with its sessions |
| session in a workspace | a person at the table, who looks the same every time (drawn from the session's ID) |
| session in the project folder | a person at a dark counter labelled "folder" |
| who started a session | the shirt: the bot's colour, or white (with a tie, from the front) for mine |
| harness | the colour of the laptop's lid |
| activity | dots while working, `!` while waiting (yellow when I started it), a coffee when idle |
| `interrupted`, `error`, `handed_over` | `Z`, `X`, `>_` |
| workspace being set up, or failed | boxes, or a red flag |
| PRs | sheets of paper on the table |
| `notify` from a session | a speech bubble for ten seconds |

A new session walks in: from its bot's desk when a bot started it, otherwise through the entrance. An ended one
walks out. Clicking a person opens a dialogue box with its state, its open request and what it last said. Clicking
a table or a robot shows its facts. Drag pans, scroll zooms, `0` fits, `N` goes to the next session that needs me.

## How it works

`serve.mjs` runs `dk watch` and passes its lines on as server-sent events; the page draws each snapshot. Clicking a
person runs `dk session read`. These two commands were enough; the snapshot has everything else.
When `dk watch` ends, the page says why, keeps the last office, and the server tries again every two seconds.

It is read-only, listens on 127.0.0.1 and checks `Host`. Unlike `dk-web` it has no token, so any process on this
machine can read what it shows, including what sessions said.

## Checked

By hand and with throwaway scripts, not in CI: the demo; a real `dk serve` with the fake agent (sessions starting,
a permission request, a session stopped while its dialogue was open, `dk serve` killed and restarted); and my own
running docket. Not checked: walks that start at a bot's desk against a real `dk serve` (only the demo has them),
PR papers from a real forge, `notify` bubbles, dozens of projects.

## Questions it left, settled in the spec

- **Where it lives.** A tab in `dk-web` would get its token, its `watch` stream and its chats: clicking a person
  could open the chat. `dk-web` has no links to a tab yet, so the separate page cannot do that.
- **Watch or act.** Should I answer a permission request in the dialogue box, or start a session by clicking an
  empty chair, or is this only for looking?
- **Moving rooms.** Rooms are placed anew for each snapshot, to be as large as possible. A new workspace can move
  other rooms, which works against remembering where things are.
- **Size.** When the office does not fit, it stays at a minimum zoom and I pan. With many projects, should quiet
  ones shrink or share a floor?
