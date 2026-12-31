# Pull requests: which ones a workspace has, and what becomes of them

Status: Implemented (see Changes)
Date: 2026-12-30

docket knows the pull requests of a workspace, shows them, and says when one is opened or merged, reviewed, or its checks
are done. It replaces the spike of 2026-12-19 ([spikes/prs.md](../spikes/prs.md)), builds on [spaces.md](spaces.md),
[projects.md](projects.md), [machines.md](machines.md) and [identities.md](identities.md), and changes the parts listed
under "What this changes". "PR" also means a GitLab merge request.

## Background

The spike asks `gh` or `glab` once a minute for the PRs of the branch that is checked out in each worktree. It shows them
in the sidebar and in `dk pr ls`, and emits `workspace.pr` when one is new or changes its state. That was enough to see
PRs, and the test drive showed what is missing ([feedback.md](../feedback.md), 2026-12-24): the macOS run of a workspace
passed after its agent had gone idle, and nobody was told.

Reading the spike's code again for this spec gave more:

- **Checks and reviews are shown, but give no event.** Nothing can wake on them.
- **The run nobody was told about would still be missed.** It was started by hand (`workflow_dispatch`), and such runs are
  on the commit but not among the PR's checks ([measured by somebody else](https://github.com/rjskene/pipeline/pull/1951)).
  docket's own macOS tests run at night on `main` or by hand, never for a PR.
- **An error forgets the PRs.** After `gh` failed once, every PR counts as new, and a merged one is reported as merged
  again.
- **A branch name that was used before brings back its old PRs.** A new workspace `fix-login` gets the PR merged last month
  from a branch of that name. A handler that deletes workspaces on a merge would delete the new one.
- **A PR belongs to a workspace only while its branch is checked out.** An agent that makes three stacked PRs in one
  worktree shows the last. A colleague's fork with the same branch name shows up as mine.

## Fit with the vision

- **Goals it serves:** "I see a workspace's PRs on its forge, created and merged, with links", and "A bot can take work from
  a request or a trigger to a PR without me", which today ends when the PR is open and CI starts.
- **Non-goals it comes near:**
  - *Built-in integrations* other than the forge. This is that one, and it only reads. Opening, merging and commenting stay
    with `gh` and `glab`, which agents know.
  - *Rebuilding what the forge does.* No diffs, comments or logs of checks: a link leads there.
  - *Tracking goals.* A merged PR does not make a workspace done.
- **Guardrails it bends**: none. It is the spec that has to come before more is built on the spike. The
  vision has the forge's host set per project; here the host comes from each repository's remote, and only the kind of forge
  is a setting.

## Goals and non-goals

Goals:

- Every PR made in a workspace is found without anybody reporting it, and stays with the workspace until that is deleted.
- Each thing that happens to a PR is one event with a name that says what happened, also when `dk serve` was not running.
- An agent can wait for the checks of what it just pushed, runs it started by hand included.
- From a PR's link I or a bot find the workspace that works on it.
- A forge that does not answer changes nothing that is known, and is said once.

Non-goals:

- **Waking anybody.** Which event wakes which bot, and what it is told, is in [triggers.md](triggers.md).
- **Runs without a PR**, such as a nightly on `main`. A trigger's own check covers them.
- **Review comments.** See Reasoning.
- PRs outside workspaces: a list of everything that waits for my review is the forge's.
- Other forges, and webhooks.

## Success criteria

- An agent pushes and opens a PR, then ends its turn. The macOS run it started by hand fails 20 minutes later. A bot with a
  trigger on `pr.checks_failed` is woken once, with the PR's link.
- An agent makes three stacked PRs in one workspace. All three are in the sidebar, and still are after the first is merged.
- I give a bot a PR's link and it finds the workspace with one command.
- The laptop is offline for an hour while a PR is merged. When it is back there is one `pr.merged`, and nothing else.
- I make a workspace with the name of one I deleted, whose PR was merged. It has no PRs.

## What stays of the spike, and what changes

| | Spike | Here |
|---|---|---|
| Asking through `gh` and `glab`, with their logins | yes | stays |
| Finding PRs by the branch of a worktree | the branch checked out now | stays, and what was found is kept; `dk pr add` for the rest |
| Kind of forge from the remote, or `forge` in `docket.toml` | yes | stays |
| `<workspace>/.docket/prs.json` | the last answer | a record: which PRs, and what was last known |
| How often | every minute, every workspace | every minute while something is about to happen, else every 5 |
| Events | `workspace.pr` for the state | eight `pr.*`, also for checks and reviews |
| Checks | GitHub only, the PR's own | GitLab too, and runs started by hand |
| An error | replaces the PRs | leaves them, and is shown once per project |
| In the page | every PR as a chip | stays, shorter, with old ones folded |

## Reasoning

- **Found by branch, then kept.** Agents open PRs with `gh`, and one that has to report them forgets. The branch finds nearly
  all of them. Keeping what was found is what makes stacked PRs work, and a branch that is switched or deleted after a merge.
  Reporting (`dk pr add`) is for what a branch cannot tell.
- **The workspace keeps the record**, not the state folder. Which PRs belong to it is a fact about the workspace that the
  forge does not have, and it should go when the workspace goes.
- **Polling, at two speeds.** A webhook needs a port, which docket does not open. Most workspaces are quiet most of the
  time, and docket knows when one is not: a turn just ended there, or checks are running.
- **The outcome is in the event's name**, so that neither a handler nor a trigger needs a way to filter on what is inside.
- **An outcome counts when docket has seen it twice.** Right after a push the forge can still give the old commit, or one
  quick check that passed while the others are not listed yet. Half a minute later is cheap; a bot that reports green too
  early is not.
- **No event for review comments.** Agents mostly use my login. My comment and the agent's reply then look the same, and an
  event for them would let a bot wake itself with its own reply. The price: GitHub does not let me request changes on a PR
  opened with my login, so what I write there wakes nobody. I tell the bot in docket.
- **Merged is not done.** Cleaning up after a merge is one line in a bot's trigger or a handler, and some workspaces go on
  with the next PR. This settles for PRs what [open-questions.md](../open-questions.md), 9, asked.
- **The one who polls is the machine**, with the login `gh` has there. A bot's own credentials, when they come, are for what
  it does on the forge, not for looking.

## Alternatives considered

- **Only recorded PRs, by `dk pr add` or `dk pr new`.** Exact, and empty whenever an agent forgets.
- **A wrapper around `gh pr create`.** docket would sit in a tool agents know well, for one more fact.
- **Asking for all open PRs of a repository at once.** Fewer calls with many workspaces, but closed and merged ones need calls
  of their own again. Worth another look if the limit of the forge is ever felt.
- **Check runs of the commit instead of the PR's checks.** They include runs started by hand, but two workflows with a job of
  the same name (`test`, as in this repository) cannot be told apart, and a run that was repeated keeps its first failure.
- **`gh pr checks --watch` instead of `dk pr wait`.** It works today, but misses runs started by hand, and ends at once when
  it is asked before the first check is listed.
- **A marker "done" on workspaces whose PRs are all merged.** The chip says it already.

## Design

### Terms

- **PR**: a pull request on GitHub or a merge request on GitLab, known by its URL.
- **Look**: one time docket asks the forge about a workspace's PRs.
- **Checks**: what runs on the PR's newest commit, its **head**.

### Which PRs belong to a workspace (NORMATIVE)

A workspace has a PR once one of these holds, and keeps it until the workspace is deleted:

1. **Found.** Its head branch is the branch checked out in one of the workspace's checkouts (with a detached `HEAD`: the
   branch in `workspace.toml`), its head repository is that checkout's `origin`, and it is open or was created after the
   workspace.
2. **Made from.** The workspace was created with `--pr`.
3. **Added** with `dk pr add`.

- A PR can belong to several workspaces. Each has its own record and its own events.
- A found PR stays when another branch is checked out, and when its branch is deleted.
- Two URLs are the same PR when host, path and number are, whatever their case. What follows the number (`/files`,
  `#issuecomment-…`, a query) is ignored. `--pr` of `dk ws new` takes such URLs too.

### What docket knows of a PR (NORMATIVE)

| Field | Values |
|---|---|
| `url`, `number`, `title`, `branch`, `head` | as on the forge; `head` is the full commit |
| `repo` | the project's repository whose `origin` it is in, or `null` |
| `state` | `open`, `merged`, `closed` |
| `draft` | `true` or `false` |
| `checks` | `pass`, `fail`, `pending`, or `null` when there are none |
| `review` | `approved`, `changes_requested`, `review_required`, or `null` |
| `source` | `found`, `created_from` or `added` |
| `created` | when it was opened, as on the forge |
| `seen` | when the forge last answered for it |

**Checks** are `fail` when one failed, else `pending` when one is not done, else `pass`.

- GitHub: the PR's own checks, and for each workflow that was started by hand on the head, its newest run. Failed, timed
  out, cancelled, not started and waiting for an action count as failed; skipped, neutral and stale ones as passed.
- GitLab: the pipeline of the merge request's head. `success`, `skipped` and `manual` are `pass`, since with `manual` all that
  runs by itself is done; `failed` and `canceled` are `fail`; anything else is `pending`.

**Review** is GitHub's review decision. On GitLab it is `changes_requested` or `review_required` when GitLab gives that as the
reason why it cannot be merged, else `null`, so `approved` never comes from GitLab.

### Looking (NORMATIVE)

Workspaces are looked at in the states [projects.md](projects.md) lists for PR polling.

- **At once:** when `dk serve` starts, when a project is added, when a workspace was created, when a turn ends in the workspace,
  and for `dk pr ls --refresh`, `dk pr add` and `dk pr wait`.
- **Every `[forge] interval` seconds** (default 60): while an open PR has checks that are pending or were seen only once,
  while a `dk pr wait` runs, and for 10 minutes after a turn ended in the workspace or a head changed.
- **Every five intervals** otherwise.
- `interval = 0` turns this off. `--refresh`, `add` and `wait` still work.
- A merged PR is not asked about again.
- One workspace is looked at once at a time; a request that comes meanwhile gets the result of a look that starts after it.
  A slow forge does not hold up looks at another.
- When a workspace was deleted or stops being active while the forge answered, nothing is written.
- **An error** (no CLI, no login, no network, 30 seconds without an answer) keeps every PR with what was last known and its
  `seen`, and emits nothing. The next look is after five intervals, unless something asks for it. An error of one PR or
  repository does not affect the others.

Guidance:

- For a checkout: `gh pr list --head <branch> --state all --json …` with `headRefOid`, `headRepository`,
  `headRepositoryOwner` and `createdAt` beside the spike's fields, or `glab mr list --source-branch`. `--head` matches forks
  too, so the head repository is compared after.
- For a recorded PR that this did not return: `gh pr view <url>`, run in the project's folder.
- For runs started by hand: `gh run list --commit <head> --event workflow_dispatch`, with `--json
  workflowDatabaseId,databaseId,status,conclusion`, only for open PRs, and the highest `databaseId` of each workflow.
- `glab mr list` has no pipeline, so each open merge request needs a `glab mr view --output json` for `head_pipeline` and
  `detailed_merge_status`.
- 20 quiet workspaces with one repository and one open PR each are 240 looks an hour. GitHub allows a user
  [5,000 points an hour](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api) for
  the queries behind `gh pr`, which agents with the same login share.

### Events (NORMATIVE)

| Event | When |
|---|---|
| `pr.opened` | an open PR was found |
| `pr.merged` | it is merged now, or was when it was found |
| `pr.closed` | it was closed without a merge, or was when it was found |
| `pr.reopened` | it was closed and is open again |
| `pr.checks_passed`, `pr.checks_failed` | the checks of an open PR have this outcome |
| `pr.approved`, `pr.changes_requested` | the review of an open PR became this |

- They replace `workspace.pr`. `space` is the workspace, with its `created_by`; `session` is `null`; `for` is the workspace's;
  `data` has the fields of the PR, and `previous`: the value before of what changed, or `null`.
- **Checks have an outcome** when two looks at least 30 seconds apart gave the same `pass` or `fail` for the same head. Each
  outcome gives one event, unless it is the one told last for this head and no look saw the checks pending since. So a new
  head, checks that are run again, and an outcome that changed each give one.
- For a PR that was made from or added, the first look emits nothing: its state, checks and review are where it starts.
- Every change is found by comparing with the record. So what happened while `dk serve` was not running, or while the forge did
  not answer, gives its events with the next look: one for each kind of change, for where the PR is now.
- The record is written before the events are emitted, so a crash can lose an event and never repeats one.
- Handlers see them as they see other workspace events: mine, the project's, and those of the bot that created the workspace.
  docket writes no default handler for them.

### Commands (NORMATIVE)

```
dk pr ls [<workspace>] [--project <p>] [--refresh] [--json]
dk pr show <url> [--json]
dk pr add <url> [<workspace>] [--project <p>]
dk pr rm <url> [<workspace>] [--project <p>]
dk pr wait [<workspace> | <url>] [--project <p>]
```

- Without a workspace, `add`, `rm` and `wait` mean the one of the current folder, and `ls` means all.
- `ls` prints the PRs of each workspace with state, checks, review, title and URL, when they were seen, and errors.
- `show` prints the PR as last known and every workspace that has it. When none does it fails: `no workspace on <machine> has
  <url>`.
- `add` asks the forge first and records nothing when that fails. It prints the PR as it is now. Adding one that is there
  changes nothing.
- `rm` takes back an `add`. A PR that was found or made from is refused: `<url> belongs to <workspace> by its branch`.
- `wait` ends when the checks of every open PR of the workspace, or of the one PR, have an outcome. It takes its two looks
  itself, so it does not end on an outcome from before a push or before a run was started by hand. It prints a line
  per PR with its outcome and URL, and exits with:

  | Status | When |
  |---|---|
  | 0 | all passed; PRs without checks beside others that passed do not matter |
  | 2 | one failed; it does not wait for the rest |
  | 3 | nothing to wait for: no open PR, none any more, or no checks 2 minutes after it began |
  | 1 | anything else, such as a forge that has not answered for 10 minutes |

- `wait` has no time limit of its own. Killing it ends it, and changes nothing.

### Forge and login (NORMATIVE)

- `forge` is `gh`, `glab` or `none`, in `[repos.<name>]` or at the top of `docket.toml`, else from the host of `origin`: one
  with `github` in it is `gh`, one with `gitlab` is `glab`. For any other, docket looks at nothing, and `dk pr ls` and the
  project's tab say so.
- docket has no setting for hosts and accounts. The CLI takes the host from the remote and the login it has on that machine.

### The page

- NORMATIVE. Under a workspace's row is a chip per PR, a link to the forge: `#12`, with the repository's name when the
  workspace has several, then `draft`, `merged` or `closed` when it is that, and a mark for checks that passed, failed or run.
  A review that is `approved` or `changes_requested` has a mark too. The tooltip has the title, all of it in words, and when
  it was seen.
- NORMATIVE. Open ones come first, newest first. Of the merged and closed ones only the newest is shown, and the rest are
  folded as `+3`.
- NORMATIVE. An error is a mark on the project's row, one per project, with the message in its tooltip. The chips stay, dimmed
  once the PR was not seen for 10 minutes longer than it should have been.
- NORMATIVE. The project's tab shows, for each repository, the forge and the error or why there is none.
- The workspace's tab lists its PRs in full, with "Look now" (`--refresh`) and "Add a PR". ⌘K finds a workspace by a PR's number, title or
  link.
- PRs are not in "Needs you". A bot tells me when its work is ready (`dk notify`), and docket cannot tell a finished PR from
  one the agent still works on.
- In the office, papers stay what they are.

### Other machines (NORMATIVE)

- Each machine looks for its own workspaces, with its own logins. Snapshots of linked machines carry their PRs.
- `dk pr ls`, `show` and `wait` only read, so a machine that is allowed `see` may run them; `add` and `rm` need `full`. `--on all` works for `dk pr ls` and `dk pr show`; `show` then fails only when no machine has the PR.

### The record (NORMATIVE)

`<workspace>/.docket/prs.json`, replaced as a whole:

```json
{ "prs": [ { "url": "https://github.com/acme/api/pull/12", "repo": "api", "number": 12, "title": "Fix the login",
             "branch": "fix-login", "head": "…", "state": "open", "draft": false, "checks": "pass", "review": null,
             "source": "found", "created": "2026-12-30T09:40:00Z",
             "seen": "2026-12-30T10:00:00Z",
             "outcome": { "head": "…", "checks": "pass", "since": "2026-12-30T09:59:20.000Z", "told": "pass" },
             "error": null } ],
  "repos": { "api": { "forge": "gh", "branch": "fix-login", "looked": "2026-12-30T10:00:00Z", "error": null,
                       "note": null } } }
```

- `outcome` is the outcome seen last, since when, and which one the last event was for. A look that sees pending checks or
  another head clears it.
- `error` says why the last look got no answer for this PR or repository, and `note` why nothing is asked for a repository.
- A file that cannot be read counts as none, and is logged. The spike's files are such files.
- The `watch` snapshot has its content as `prs` on each workspace, and `prs_every`: the seconds after which even a quiet
  workspace is looked at again, or `null` when looking is off.

### Teaching agents

The `dk` skill gains:

- PRs you open from the branch in your workspace are found by themselves. For one from another branch that you do not check
  out, run `dk pr add <url>`.
- After a push, do not sit and wait for CI. `dk pr wait` ends when it is done, and `dk wake --after "dk pr wait" "<text>"`
  ([triggers.md](triggers.md)) wakes you then, so that you can end your turn.
- `dk pr show <url>` finds the workspace that works on a PR.

### What this changes

- spaces.md: the events; `dk pr`. projects.md: `forge` no longer points to the spike; URLs for `--pr`.
- gui.md: `prs` in the snapshot is part of the design; the chips, the project's mark, ⌘K. machines.md: `--on all`, and what
  `see` allows.
- files.md: `prs.json`. The README and the `dk` skill. `AGENTS.md`, Terms: **PR**.
- open-questions.md: 9, the questions of the PR spike, and in 10 how a PR's link finds its workspace, are settled. Links to
  tickets and tags stay open.
- decisions.md: a dated entry. "PRs are polled through `gh` and `glab` for now" of 2026-12-19 becomes the design.
- The spike's code (`src/forge.rs`, `Prs` in the page) and its tests are replaced. What reads a PR for `--pr` stays.
- **What breaks:** `workspace.pr` is gone, and `dk pr ls --json` has another shape. PRs that are open when the new docket
  first starts give one `pr.opened` each.

### Phases

1. **The record and the events.** Implemented 2026-12-30. Belonging, looking, checks, events, `ls` and `wait`, with today's chips on the new record.
   Done when the first and fourth success criteria hold with a handler. Triggers on PRs need only this.
2. **Links and the page.** Implemented 2026-12-31. `add`, `rm`, `show`, the chips, errors per project, ⌘K. Done when the second and third hold.

### How it is verified

With fake `gh` and `glab` on the `PATH` of `dk serve`, as the spike's tests have them, and an interval of a second. A test for each
NORMATIVE requirement; the least obvious ones:

- `gh` fails between two looks: no event, and the PRs are still there; merged meanwhile: one `pr.merged`
- a merged PR from before the workspace with the same branch name; one opened and merged between two looks
- a PR from a fork with the same branch name
- three branches checked out one after the other, each with a PR; the first branch deleted
- checks that pass, are pending, and pass again; that fail for two heads in a row; that are seen as passed once and then pending
- a run by hand that failed and was started again and passed; one job name in two workflows, one of them failed
- `dk serve` killed between writing the record and the event
- `dk pr wait` right after a push, while the forge still gives the old head; with no checks at all; with a PR that is merged
  while it waits; with `interval = 0`; killed
- a workspace deleted during a look
- one PR in two workspaces, and `dk pr show` for it

Before building, by hand with the real tools, since the design rests on it and could not be tried where it was written:

1. That a run started by hand is not in `statusCheckRollup`, and is in `gh run list --commit`, on a PR of docket.
2. What `reviewDecision` gives in a repository that requires no review.
3. `head_pipeline` and `detailed_merge_status` in `glab mr view --output json`, on a GitLab I use.

## Revisit when

- `gh` reports its limit was reached.
- Bots get logins of their own. Then review comments can give an event, since who wrote them is known.
- Five minutes is too late for a PR I opened or merged by hand.
- I open the forge to see what docket could have shown, such as conflicts with the base branch.
- docket gets a port for a phone or webhooks.

## Changes

- 2026-12-30: accepted as drafted, with the three questions the draft had open settled as it proposed. A PR that waits for my
  review is not in "Needs you". Runs started by hand count as a PR's checks, so docket can show a PR as failed that GitHub
  shows as green. My review comments wake nobody while agents use my login.
- 2026-12-30, phase 1 implemented. One rule is changed, because it lost news: a head and outcome gave one event until checks
  were seen pending again. When a run started by hand fails, is started again and passes between two looks, and then a third
  one fails, that failure would have been told to nobody. Now an outcome is told whenever it is not the one told last.
- 2026-12-30, adaptations and readings of phase 1:
  - The record has an `error` for a PR as well, since the forge can fail for one of several, and a `note`.
  - A merge request whose branch is in another project than its target is not found by itself, because `glab mr list` does not
    name that project. It needs `dk pr add`.
  - A merge request that is `locked` is one being merged, so it is still open. The spike had it as closed.
  - An outcome of `dk pr wait` counts only from its own looks, so it takes at least 30 seconds, also when the checks were done.
    It waits the 2 minutes for a PR without checks also when others passed, since they may not be listed yet.
  - `dk pr wait` for a PR that no workspace has looks once in the workspace of the current folder before it fails.
  - `dk pr ls --project` lists the workspaces of that project; the spike ignored it without a workspace.
  - One forge gets at most 6 questions at a time.
  - `dk pr show`, `add` and `rm`, the page beyond the chips, and `--on all` for `show` are phase 2.
  - The three things to check by hand with the real tools are still to be checked. The code does not depend on the first two:
    runs started by hand are asked for either way, and a review decision that GitHub leaves out gives no event.
- 2026-12-31, phase 2 implemented. Additions and readings:
  - A PR has `created` in the record and in events, since "newest first" needs it, and the snapshot has `prs_every`, since
    the page cannot tell what is late without knowing how often docket looks. The page learns of each look that saw a PR.
  - `dk pr add` looks at the workspace first. A PR that its branch tells of is then found, with its events, and not added.
  - An added PR whose branch is checked out later counts as found from then on, so `rm` refuses it: the next look would
    bring it back.
  - `dk pr add` refuses a PR whose repository has another `forge` in `docket.toml` than the URL's, as `--pr` does.
  - `dk pr show` also names workspaces that are not looked at, such as one that is being deleted, and shows the PR as the
    workspace that saw it last has it.
  - ⌘K takes a number (`#12` or `12`), words of the title, or a link. What a place's own name matches comes first.
  - The project's mark also shows errors of single PRs, and names the workspaces.
  - The workspace's tab has "Remove" for a PR that was added.
