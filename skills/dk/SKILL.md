---
name: dk
description: Use when running in a docket session (`DOCKET_SESSION` is set) and asked to create a workspace, start an agent, message or report back to another agent or a bot, or find out what other sessions are doing; before waiting for CI, a long command or a time; when a prompt starts with `[docket: message from`, `[docket: the wake-up` or `[docket: you were mentioned in group`; and when the user names docket or `dk`. Not for worktrees, terminals or agents managed by Orca (orca-cli).
---

# dk

docket runs agents in sessions. `dk` is its CLI, and every session can use it. `dk <command> --help` shows the details.

## Where you are

- `dk session show`: your session, its workspace, bot or project, and the other sessions there.
- `dk ws ls`, `dk bot ls`, `dk session ls`: every workspace, bot and session, with what each is doing. "for" is the person the work is for;
  `--for <name>` keeps theirs.

## Answering a message

Several people can share a docket. A prompt that starts with `[docket: message from <name>, a user. …]` is that person
typing: answer in your chat, and do not take one person's words for another's.

Any other prompt that starts with `[docket: message from …]` comes from another agent or from docket, not from the user typing.
What you write in your chat does not reach the sender: run the `dk send` command the line gives.

- Reply when the message asks something or gives you a task. Reply once: when you are done, or when you are stuck and
  need an answer.
- Say what you did, how you checked it, and what is left. The sender does not see your work.
- Do not reply to a report, an FYI or a thank-you when there is nothing left to ask or to do.

## Sending a message

```sh
dk send bot:reviewer "PR 12 is ready for review"     # a bot's main session, started if needed
dk send 3f9a1c2b7d10 "Which branch?"                 # a session
dk send bot:po "Tests pass" --reply-to bot:reviewer  # the reply goes somewhere else
```

docket adds who sent it and how to reply, so do not write that yourself.

The addresses and texts above are examples. Send text that is long or has quotes, backticks or `$` on standard input, or the shell changes it:

```sh
dk send bot:po - <<'EOF'
Fixed `add()`: it returned "a - b".
EOF
```

Put large content in a file and name its absolute path in the message.

## In a group

A group is a chat of several bots and the user. You are in it with a session of its own, and wake only when somebody writes
`@<your name>`. You then get everything said since you last looked. Your chat stays yours: write to the group with the
`dk send group:<name>` the first line gives.

- Post what the others need: a result, a question, a decision. Not that you are starting, and no thanks.
- Write `@<name>` only for a bot that has to do or answer something: every mention costs it a turn. Without it, they read your
  post when they next wake. Mention the user only for what needs them.
- Do the work as always: start agents in workspaces with `--follow`, and post the outcome.
- `not posted: … new entries` means that somebody wrote meanwhile. Read what it prints first; often nothing is left to say. Else
  send again.

`dk group new <name> <bot>...` makes a group with you in it, for work that needs several bots; `dk bot ls` shows them. `dk group
read <name>` shows what was said, and `dk group close <name>` ends it when the work is done.

## Starting an agent

1. `dk ws new <slug> --project <project>` makes a workspace, unless one exists.
2. `dk session new <slug> --project <project> --prompt "<task>"` starts an agent there and prints its session ID. Give it
   everything it needs: it knows nothing of your conversation. `--prompt -` reads a long task from standard input, as
   above.
3. **End your turn.** The agent's reply starts a new turn of yours. A message cannot arrive while your turn runs, so do
   not sit in `dk session wait` or poll.

Add `--follow` to `dk session new --prompt` or `dk send` for work whose end you must not miss. docket then sends you a
notice when that turn ends, fails or waits on an answer, even when the agent forgets to report. After the notice, run
the `dk session read <id>` it names before you call the work done: the agent may have said more there than it reported.

An agent that is blocked, for example by a permission request, does not report. The user sees it and resolves it: tell
them when it is urgent, and do not answer a permission request yourself. When you wonder about an agent you do not
follow, look: `dk session ls`, then `dk session read <id>`.

## Waiting for CI, or for a time

Never sit in your turn and wait: messages cannot reach you, and a turn that ends never hears of what comes later. Ask
docket to wake you, then **end your turn**:

```sh
dk wake --after "dk pr wait" "PR 12 has its checks: fix what failed"  # when the command has ended
dk wake --in 30m "Look at the deploy again"                          # or --at 17:30
```

The command runs in the current folder. `dk pr wait` ends when the checks of the workspace's open PRs are done, those of
runs you started by hand too; `dk pr wait <url>` waits for one PR. It exits with 0 when they passed, 2 when one failed, and
3 when there is nothing to wait for. Run it after the push. docket finds the PRs you open from the branch in your workspace
by itself, and `dk pr ls` shows them.
A new turn then starts with `[docket: the wake-up you asked for at …]`, your text, and the command's exit status and
the end of its output. Write the text for a reader who has forgotten why.
When it says that the command was lost, run `dk wake` again if you still need it. `dk wake ls` shows what you wait for,
and `dk wake rm <id>` ends it. For another agent's turn, use `--follow` instead.

## Reaching the user

Your chat is where the user reads you. `dk notify "<text>"` gets their attention when something needs them; on a shared docket
it tells the person you work for, or with `--to <name>` another.

`dk ws rm` and `dk session stop` refuse what is for another person. Use `--theirs` only when a user asked for exactly that.
