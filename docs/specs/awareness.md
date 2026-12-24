# Awareness: how agents know about docket

Status: Implemented
Date: 2026-12-23

A bot knows from its first turn that it runs in docket and that `dk` is its tool. Every other agent finds out through
the `dk` skill when it needs to. It builds on [spaces.md](spaces.md) and [messages.md](messages.md), and changes the
parts listed under "What this changes".

## Background

An agent docket starts does not know that docket started it. Asked to "start another agent", it uses its harness's own
subagents, which neither I nor other bots can see. The `dk` skill (`skills/dk/`, from messages.md) explains `dk`, but
an agent has to be made aware that there is something to load.

Until now docket added nothing to a session's context. Since November 2026, ACP has a stable way to add to it: an
agent that advertises `sessionCapabilities.systemPrompt` takes a `systemPrompt` on `session/new`, `session/load` and
`session/resume`, which in the mode `append` is added to the harness's own instructions
([RFD](https://agentclientprotocol.com/rfds/client-system-prompt.md)). The Claude Code adapter docket pins (0.117.1)
advertises it. opencode 2.6.6 does not, but loads instruction files its configuration names.

## Goals and non-goals

Goals:

- A bot knows, in every session it has in its folder, that it runs in docket, what `dk` is for, and where to read how
  to use it.
- An agent in a workspace or a project folder can learn the same when it needs to, and pays nothing for it otherwise.
- What I type reaches the agent exactly as I typed it, the first prompt included.

Non-goals:

- **Replacing a harness's system prompt.** docket only ever appends.
- **Telling sessions in workspaces and project folders about docket up front.** To start with, the skill is enough.
- Carrying a bot's role or memory in the system prompt. They stay in its folder, where every harness reads them.
- A setting for the text, or to turn it off. What a bot should do differently goes in its `AGENTS.md`.
- Installing the skill into harnesses.

## Success criteria

- With Claude Code and with opencode, a new bot whose `AGENTS.md` does not mention docket, asked to have an agent do
  something in a workspace, reads the skill and starts the agent with `dk`.
- The same bot, asked for a quick look into a file with a subagent, uses its harness's subagent.
- An agent in a workspace, with the skill installed, that gets a message with a task involving other agents, loads the
  skill and uses `dk`.
- The context of a session in a workspace or project folder is the same as before this spec.

## Reasoning

- **Bots only.** Directing other agents is what a bot is for. An agent in a workspace mostly has a task of its own, and
  the moment docket matters to it is when a message arrives. The message's header names docket and `dk`, and the
  skill's description names the header.
- **The system prompt, not the first prompt.** It is separate from the conversation, survives compaction, and leaves
  my prompts as I typed them.
- **The note says when, the skill says how.** The note is in every turn of a bot, so it is short and changes rarely.
- **`dk skill` beside the installed skill.** An installed skill can be missing or older than `dk`. The one in the binary
  is always there and always matches.
- **A file and a variable for harnesses without the capability.** docket offers the text the same way to every
  launcher, and what a harness does with it is in its launcher. The core has no code for one harness.

Checked on 2026-12-23 with a stub `dk`, one run per case, with Claude Code (Sonnet, `systemPrompt`) and opencode (its
default model, an instruction file):

| Session | Prompt | Both harnesses |
|---|---|---|
| no note, no skill | start another agent in this workspace | used their own subagent |
| the note | have an agent in workspace `demo` fix typos | `dk skill`, then `dk session new demo` |
| the note | use a subagent to search this folder | used their own subagent, no `dk` |
| no note, the skill installed | a message with a header, asking to start an agent and report | loaded the skill, `dk session new`, `dk send` |

An earlier wording that said "start an agent" always means `dk` worked too, but would have turned quick help into
sessions. opencode's instruction files are added to those a project's `opencode.json` names, not put in their place.
The runs with the skill used a shorter text than `skills/dk/SKILL.md` has now.

## Alternatives considered

- **The note in every session.** The simplest rule, but most sessions in workspaces never need it.
- **Only the skill.** Then a bot's awareness depends on what is installed and on the harness noticing it.
- **Only the starter `AGENTS.md`.** Bots made by hand or added with `dk bot add` do not have it, and it is mine to edit.
- **A line in the first prompt.** It works in every harness, but changes what I typed and is lost in compaction.
- **docket setting opencode's variable itself.** Custom launchers would get the note without an edit, but the core would
  know about one harness.
- **An MCP server.** Its tools would sit in the context of every turn, and `dk` already does everything.

## Design

### Terms

- **Note**: the fixed text that tells a bot it runs in docket.
- **`dk` skill**: `skills/dk/SKILL.md` in this repository, which explains how to use `dk`.

### The note (NORMATIVE)

```
You are running as a bot in docket, the user's agentic development environment. docket runs agents in workspaces (folders with git worktrees made from the user's projects) and bots (long-lived agents like you). Its CLI is `dk`, on your PATH.

Use `dk` to create workspaces, to start agents in them, to message other sessions and bots, and to notify the user. Work that belongs in a workspace, that the user should be able to see, or that outlives your turn goes to an agent started with `dk`; for quick help within your turn, your own subagents are fine. Before you first use `dk`, load the `dk` skill, or run `dk skill`, which prints it.
```

- It is the same for every bot and session, and holds no name or ID: `dk session show` gives those.
- It is for sessions whose space is a bot: the main session, other sessions in the bot's folder, and forks. A session a
  bot starts in a workspace or project folder does not get it.

### Sending the note over ACP (NORMATIVE)

- When the agent advertises `sessionCapabilities.systemPrompt`, every `session/new`, `session/load` and
  `session/resume` docket sends for a session in a bot carries

  ```json
  "systemPrompt": {"mode": "append", "content": [{"type": "text", "text": "<the note>"}]}
  ```

- docket never sends the mode `override`, and never sends `systemPrompt` to an agent that does not advertise it or for
  a session outside a bot.
- docket does not send it on `session/fork`, where the field is not stable. A fork gets the note when docket loads it in
  its own process. A stopped session that is loaded only to be forked gets it in that load too.
- An agent that answers with an error fails the start or resume like any other error there (spaces.md).
- The note is not a prompt: it is not in the session's log, and the GUI does not show it.

### The note for launchers (NORMATIVE)

- `dk serve` writes the note to `note.md` in its state folder when it starts, in one step, so that no reader sees half
  of it. When it cannot, it logs that and runs on, and `DOCKET_NOTE` is not set.
- The ACP launcher of a session in a bot gets `DOCKET_NOTE`, the absolute path of that file, whether or not its agent
  advertises `systemPrompt`: docket learns that only after the launcher runs. No other launcher, TUI, terminal,
  handler, hook or setup gets it, and `dk serve` removes it from its own environment when it starts. It is dropped
  wherever docket's identity variables are, so a TUI that a bot's agent opens does not inherit it.
- The built-in `opencode` launcher adds the file to opencode's instructions when `DOCKET_NOTE` is set, by setting
  `OPENCODE_CONFIG_CONTENT` for opencode. When that variable is already set, it leaves it as it is, and the bot
  runs without the note. The same holds when the path has a `"` or a `\`, which JSON would need escaped.
- A session whose agent does neither runs without the note, and nothing fails.

Guidance: this launcher was tried. The built-in one is a single line, as `dk harness ls` shows it, and also checks the
path.

```sh
if [ -n "$DOCKET_NOTE" ] && [ -z "$OPENCODE_CONFIG_CONTENT" ]; then
  export OPENCODE_CONFIG_CONTENT="{\"instructions\":[\"$DOCKET_NOTE\"]}"
fi
exec opencode acp
```

A launcher of my own for opencode, such as one that runs `ocenv acp`, needs the same lines if a bot uses it; it was tried
with `ocenv`, which passes the variable on. One used only in workspaces needs no change. A launcher that starts a
container has to mount the file.

### `dk skill` (NORMATIVE)

- `dk skill` prints the text of `skills/dk/SKILL.md` as it was when `dk` was built, without its frontmatter, and exits 0.
- It needs no `dk serve`, and works inside and outside a session. It does not look for a docket at all, so it cannot fail
  for one, and a development build prints no `development docket` line for it.

### Agents outside bots

Nothing is added to their sessions. They find out in one of two ways:

- **The installed skill.** Its description names `[docket: message from` and `DOCKET_SESSION`. NORMATIVE: the description
  keeps naming the start of the header, as messages.md defines it.
- **The header of a message**, which carries the whole reply command, so an agent without the skill can still answer.

The README says how to install the skill for each harness, and that agents in workspaces depend on it. An agent inside
a container sees only the skills installed there.

### Sessions that already exist

- With Claude Code, a bot's session gets the note the next time docket resumes it.
- With opencode, a session keeps the launcher it was started with, so a bot has the note from its next new session
  on, for its main session after `dk bot clear`.

### What this changes

- spaces.md: "docket adds nothing to a session's context" gets the note as its second exception, after the header; the
  built-in `opencode` launcher; the launcher variables gain `DOCKET_NOTE`; `dk skill` joins the commands that need no
  `dk serve`.
- files.md: `note.md` in the state folder. README: installing the skill.
- `AGENTS.md`: this spec in the list, and **Note** under Terms.
- decisions.md: a dated entry that revises the rule of 2026-12-18 on context.
- open-questions.md, 10: "Telling agents they run in docket" is settled here.
- The starter `AGENTS.md` of a new bot keeps its section on `dk`: a harness that gets no note still reads that.

### How it is verified

With the fake agent, which can advertise the capability and records the requests and environment it gets:

- a bot's `session/new`, `session/load` and `session/resume` carry the note, byte for byte, in the mode `append`
- none of them carries `systemPrompt` when the agent does not advertise it
- a session in a workspace and one in a project folder, both started by a bot, get neither `systemPrompt` nor
  `DOCKET_NOTE`
- a fork in a bot gets the note when it is loaded, and `session/fork` does not carry it
- an agent that refuses the prompt: the start fails with its error
- `DOCKET_NOTE` names a file with the note; it is absent from the TUI's environment, and when the file cannot be written
- `DOCKET_NOTE` in the environment `dk serve` was started with does not reach a session in a workspace
- the built-in opencode launcher, with a stub `opencode` on the `PATH`: `OPENCODE_CONFIG_CONTENT` with and without
  `DOCKET_NOTE`, and when it was already set
- the session's log holds the first prompt as typed and no note
- `dk skill` without `dk serve` prints the skill without frontmatter; the skill's description contains
  `[docket: message from`

By hand once, with Claude Code and with opencode and the real `dk`: the success criteria.

## Revisit when

- Agents in workspaces miss that they could use `dk`, or answer messages badly, although the skill is installed: then
  they need the note too, or the header has to name the skill.
- Bots start sessions for work a subagent should do, or the other way round.
- opencode advertises `systemPrompt`: the built-in launcher then stops passing the file, or bots get the note twice.
- docket has more to tell a bot than this note.

## Known limits

- What a bot's agent starts itself inherits the environment of its launcher. So an `opencode` that a bot on opencode runs
  is told that it is a bot, and so are the opencode sessions of a development docket that bot starts. Preventing it
  would need code for opencode in the core.
- The built-in opencode launcher runs through `sh`: when opencode is not installed, the start fails with the shell's
  message instead of docket's.

## Open questions

None that hold up building it.

## Changes

- 2026-12-23, before building, from reading the spec against the code: paths the opencode launcher cannot pass on;
  `dk skill` looks for no docket and prints no development line; a TUI opened by a bot's agent; loading a stopped session
  to fork it; the known limits. The spec was silent on each.
- 2026-12-23, after building, checked by hand with the real `dk`, Claude Code (Sonnet) and opencode (its default model):
  - A bot asked to have an agent do something ran `dk skill`, then `dk session new`: one run each.
  - A bot asked for a quick look with a subagent used its own: one run each.
  - An agent in a workspace, with the skill installed, that got a message loaded the skill and used `dk session new`: three
    of three runs each. opencode reported back with `dk send` every time, Claude Code in none of the three: it answered in
    its chat. The header of messages was changed for that on 2026-12-24 ([messages.md](messages.md)).
