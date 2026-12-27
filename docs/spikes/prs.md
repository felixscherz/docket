# Spike: PRs of a workspace, polled from gh and glab

Date: 2026-12-19. Question: is a workspace's PR state, seen in the sidebar and the CLI, enough to follow work to
the forge while test-driving docket? This is a spike built into docket itself, not a design. It is meant to be
replaced once the test drive shows what PR tracking should be.

There is no spec. It is built into the core and the GUI so it can be used day to day, and it is marked as a spike
in the code (`src/forge.rs`, the `pr_ls` request, `Prs` in `docket-web/web/app.js`).

## What it does

- `dk serve` runs a poller. Every `[forge] interval` seconds (user configuration, default 60, `0` turns it off) it
  goes through every active workspace of every available project. Adding a project polls its workspaces at once
  (unless polling is off), since their `prs.json` can be from days before.
- For each repository of a workspace it runs the forge's CLI in the worktree, for the branch checked out there
  (the workspace slug when HEAD is detached):
  - `gh pr list --head <branch> --state all --limit 20 --json number,title,state,url,isDraft,updatedAt,reviewDecision,statusCheckRollup`
  - `glab mr list --source-branch <branch> --all --per-page 20 --output json`
  The CLI's own login and host settings decide which forge host it talks to. Running in the worktree lets it pick
  up the repository from the remote, GitHub Enterprise and self-hosted GitLab included.
- Which CLI to use: `forge = "gh" | "glab" | "none"` under `[repos.<name>]` in `docket.toml`, else at the
  top of `docket.toml`, else from the origin remote's host (`github` in the host means `gh`, `gitlab` means
  `glab`). A remote it cannot place gets a quiet note, not an error.
- The result goes to `<workspace>/.docket/prs.json`:

  ```json
  { "checked": "2026-12-19T10:00:00Z",
    "repos": { "api": { "forge": "gh", "branch": "feat",
      "prs": [ { "number": 12, "title": "…", "url": "…", "state": "open", "draft": false,
                 "updated": "…", "review": "review_required", "checks": "pass" } ] } } }
  ```

  `state` is `open`, `merged` or `closed`. `checks` is `pass`, `fail`, `pending` or null (gh only). `review` is
  gh's `reviewDecision` in lower case, or null. A repository whose CLI failed has `error` instead of PRs.
- When a PR is new to `prs.json` or its state changed, `dk serve` emits a `workspace.pr` event with the PR, `repo`
  and `previous` (the old state, or null). `[[on]]` handlers see it like any other event, so a bot can wake on a
  merge, or I can get a notification.
- The `watch` snapshot gives each workspace `prs` (the content of `prs.json`).
- `dk pr ls [WORKSPACE] [--project P] [--refresh] [--json]` shows the last poll. With `--refresh` it polls now.
- The GUI shows a chip per PR under the workspace row: number, state, a check mark, the title in the tooltip,
  and a link to the forge. A failing CLI shows as a red chip with the error in its tooltip.

Tests: `tests/spikes.rs` (fake `gh` and `glab` on dk serve's PATH) and `docket-web/e2e/tests/spikes.spec.js`.

## Questions to revisit when designing this

- **Which PRs belong to a workspace?** Here it is one branch per worktree, the one checked out. An agent that opens
  PRs from other branches (stacked PRs, a branch per task), or a PR in a repository the workspace does not
  hold, is missed. Should a workspace record its PRs (`dk pr add <url>`, an agent reporting them), with polling
  only following up on recorded ones?
- **Polling or events?** Polling every workspace every minute costs API calls and lags. Webhooks would need a
  reachable endpoint, which comes with several machines (open question 2). `gh` also offers
  `gh api` with ETags.
- **What is a PR's state worth showing?** Review decision and checks only come from gh. GitLab has pipelines
  and approvals that `glab mr list` does not give without more calls. What do I want at a glance: needs my
  review, CI failing, merged (the workspace can go)?
- **Should merged mean done?** A merged PR could mark the workspace as ready to delete, or start a
  `before_delete`-like hook. That touches open question 4 in [open-questions.md](../open-questions.md): what a
  workspace is for and when it is done.
- **Who owns the forge configuration?** Per project, per repository, or found from the remote? Hosts and accounts
  differ between machines (open question 6), and a bot may need its own credentials (`GH_TOKEN` per bot).
- **Event naming.** `workspace.pr` is added outside the spaces spec's event list. Should PR events be
  `pr.opened`, `pr.merged`, …, and should they reach the bot that created the workspace by default?
- **Where the state lives.** `prs.json` is a file in the workspace, so it survives restarts and a new PR
  emits an event even if `dk serve` was down. It is a cache of the forge, though, not a source of truth.
  Should it be in the state folder instead?
- **"Needs you".** Should a PR that waits for my review show in the "Needs you" view?
