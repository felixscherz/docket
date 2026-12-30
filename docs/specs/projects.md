# Projects: repositories, checkouts and setup

Status: Implemented (revision 7)
Date: 2026-12-21

How a project describes the workspaces made from it: which repositories, where their checkouts go, which files they
get, and how they are set up. It replaces parts of [spaces.md](spaces.md), listed under "What this replaces", and
leaves the rest of it as it is.

## Background

[spaces.md](spaces.md) gives a project one fixed shape: every repository is a bare clone in `repositories/`, files
reach a worktree only through `overlays/<repo>/` with an optional `setup.sh` per repository, and a workspace is always
`<project>/workspaces/<slug>/` with one folder per repository, on a new branch named after the slug. Using it, and
Orca before it, showed these problems:

- **Files for the workspace, not for one repository.** Harness configuration (`.agents/`, `.opencode/`,
  `opencode.jsonc`) and an `.envrc` belong at a workspace's root, not in a repository. With Orca this needed a
  hand-written setup script (`orca-task-setup.sh`, which links them and runs `direnv allow`); with docket it works
  only because a workspace sits inside the project folder, where harnesses that search parent folders find them.
- **Sessions start beside the repositories, not in them**, so a repository's own `AGENTS.md` is not loaded.
  For a project with one repository, the session belongs inside the checkout.
- **One repository needs a project folder and a second clone.** docket itself would need a project folder with a
  bare clone, beside the clone I already work in.
- **Branches are fixed**: always new, always named after the slug, always from the remote's default branch. Work
  repositories name branches like `feat/ACME-1234`, a review starts from a colleague's PR, and docket's own work
  currently branches from `ade`.

A workspace from an existing branch or PR was deferred until workspaces were designed again
([research/orca-features.md](../research/orca-features.md), item 6); this spec designs it.

## Reasoning

- **A workspace is a folder put together for one piece of work**, from four parts: checkouts (a branch of a
  repository at a path in the workspace), files (what the work needs that git does not hold), setup (commands that
  make it ready) and identity (slug, branches, port offset, record). A project is the recipe for those parts and
  implies no folder layout.
- **Mechanisms in docket, behaviour in a script.** docket makes checkouts and copies the ignored files a project
  asks for; everything else a workspace needs (links, `direnv allow`, installing dependencies, folders that are not
  repositories) is the project's setup command.
- **Existing conventions over our own.** `.worktreeinclude` is what Claude Code, Conductor and others read to copy
  ignored files into new worktrees, so a repository set up for them works with docket. A project can list the same
  patterns in `docket.toml` for repositories it cannot commit to.
- **Every repository is a normal local clone.** Ignored files are copied from a checkout, which a bare clone does
  not have, and the clones I reference already are normal clones; one kind of repository is simpler than two.
- **A failed setup is kept to be debugged.** Checkouts are cheap to make again, so a failure while making them leaves
  nothing behind; a setup that fails, or is cut off, leaves the workspace in place with its output, to be fixed and
  retried without fetching again. Setup can be long, so a caller need not wait for it, and nothing it does blocks
  deleting the workspace.
- **Workspaces are short-lived.** A change to a project applies to workspaces made after it; existing ones are not
  updated. They still do not depend on the project's configuration staying readable: what finding and deleting them
  needs is in their own records and the project's `.docket/`.
- **Deleting never gets stuck on what an agent left behind**, such as a merge in progress or a branch checked out
  elsewhere; what it cannot remove it reports and skips, and a rerun finishes the rest.
- **A project runs code I chose to run.** A project's setup, hooks and launchers run on my machine once I add it to
  the inventory, whether `docket.toml` is mine or committed in a repository.

## Alternatives considered

- **Keeping overlays beside setup.** Two ways to put a file into a workspace; copying ignored files covers what
  overlays copied, and setup does everything else.
- **Only `.worktreeinclude` for the files to copy.** For work repositories I cannot commit to, it means an untracked
  `.worktreeinclude` and an `info/exclude` entry in every clone, edits nobody sees from the project. `include` in
  `docket.toml` puts the same patterns where the project is read.
- **Keeping bare clones for repositories added by URL.** Ignored files would have nothing to be copied from.
- **A setup script per repository.** The work is per workspace (the links in `orca-task-setup.sh` go to the workspace
  root), and one command loops over the checkouts it is given.
- **Checkout kinds for folders that are not git repositories** (link, copy). Setup links or copies them already; a
  `jj workspace add` kind can come when a project needs one.
- **Inferring a single-repository project** from a `docket.toml` without repositories in a git repository. The file
  would no longer say what docket does; `dk init` writes the configuration instead.
- **Cloning a missing repository during `dk ws new`.** A long clone under the project's lock makes other commands
  fail, and without the lock two creations clone at once; `dk repo clone` does it as its own step.
- **Rolling back a workspace whose setup failed.** Loses what is needed to see why, and a retry fetches everything
  again.
- **Holding the workspace's lock while setup runs.** A setup that hangs would block deleting the workspace;
  the state `setting_up` keeps other changes out instead.
- **Workspaces of a single-repository project inside the clone.** A worktree inside the main clone lets harnesses
  load the main clone's `AGENTS.md` besides the worktree's own, lets module resolution and test globs reach across,
  and `git clean -ffdx` in the clone deletes every workspace with its uncommitted work. `dk init` puts them beside
  the clone instead; a project with several repositories keeps `workspaces/` inside its folder.
- **Reading a committed `docket.toml` from `origin/<base>`** instead of the clone's working tree. The working tree
  is the file I edit and see; a second source would surprise more than it protects.
- **Finding workspaces only in the folder `workspaces` names now.** After it changes, running workspaces would vanish
  from listings and their port offsets be given again; the project remembers every folder it used instead.

## Design

### Terms

- **Project**: a folder with `docket.toml`, found through the inventory (unchanged). Its name is its folder's name.
- **Repository**: a local clone that a project names in `docket.toml`.
- **Clone**: a repository's normal (not bare) git working tree, from which worktrees are made and ignored files copied.
- **Checkout**: a worktree of a repository in a workspace, at its **checkout path**, on its branch.
- **Setup**: the project's command that makes a new workspace ready.
- **Workspace folders**: the folders a project's workspaces are in: every folder its `workspaces` setting has named
  when a workspace was created.

### `docket.toml` (NORMATIVE)

```toml
# A project with one repository: docket.toml committed in the repository's clone, as dk init writes it.
harness = "opencode"
workspaces = "../docket-workspaces"

[repos.docket]
path = "."        # the clone is the project folder
checkout = "."    # the workspace is the worktree
```

```toml
# A project with several repositories: docket.toml in a project folder.
harness = "opencode"
setup = "\"$DOCKET_PROJECT_DIR/setup.sh\""

[repos.api]
url = "git@example.com:acme/api.git"
base = "main"
include = ["local.properties"]

[repos.web]
path = "~/code/web"
```

- `workspaces`: the folder new workspaces go in, default `"workspaces"`. A relative path is relative to the project
  folder; `~` is the home folder.
- `setup`: a command run through `sh -c` in each new workspace (see Setup). Optional.
- `[repos.<name>]`: one table per repository. `<name>` matches the slug pattern of spaces.md.
  - `path`: the clone, default `"repositories/<name>"`. A relative path is relative to the project folder; `~` is the
    home folder.
  - `url`: the remote to clone from, used by `dk repo add` and `dk repo clone`. Optional when `path` holds a clone.
  - `base`: the base branch for new branches (see Branches).
  - `checkout`: the checkout path in a workspace, default `<name>`.
  - `include`: gitignore patterns of ignored files to copy from the clone, read after its `.worktreeinclude`
    (see Files). Optional.
  - `forge`: as in the PR spike ([spikes/prs.md](../spikes/prs.md)); also used by `--pr`.
- `forge` at the top of `docket.toml` stays the PR spike's setting for every repository.
- **A project is unreadable** when `docket.toml` does not parse, has a setting this spec does not define, at its top
  level, in a `[repos.<name>]` table or in an `[[on]]` or `[[before_delete]]` table (`repositories` included:
  `repositories is no longer supported; name each repository under [repos]`), or breaks one of these rules on
  checkout paths, compared after removing `.` components, repeated `/` and a trailing `/`:
  - a checkout path is relative, has no `..` component, is not `.git` or `.docket` and does not start with either,
    and is not a parent folder of another repository's checkout path; two repositories never share one;
  - `"."` is a checkout path only when the project names exactly one repository;
  - a `path` that exists and is not an empty folder is the root of a non-bare git working tree. A missing `path`, or
    an empty folder there, is a repository that is not cloned.

  A workspace command that needs the project's configuration fails naming the setting, and `dk project ls` lists the
  project as `unreadable` with the reason. What still works is under "When the project is unreadable".
- `harness`, `[launchers]`, `[[on]]` and `[[before_delete]]` are unchanged. They are read from the project folder's
  `docket.toml` as the working tree holds it, never from a copy in a checkout. In a single-repository project, that is
  whatever branch the clone has checked out.

### On disk (NORMATIVE)

```
<project>/                         a folder, or the clone of a single-repository project
├── docket.toml
├── .docket/
│   ├── lock                       the project's lock
│   └── workspace-folders          the workspace folders, one absolute path per line
├── repositories/<repo>/           clones made by dk repo add or dk repo clone (path's default)
└── workspaces/<slug>/             or in the folder `workspaces` names
    ├── .docket/
    │   ├── workspace.toml
    │   ├── setup.log              the last setup's output; setup.log.1 the one before
    │   ├── setup.pid              while setup runs: its process group ID and start time
    │   ├── lock
    │   └── sessions/              unchanged
    └── <checkout path>/           a worktree per repository; with checkout ".", the folder itself
```

`workspace.toml` keeps the fields of spaces.md and changes these:

- `project`: the project folder, absolute.
- `id`: 12 random hex characters, chosen when the workspace is created. A step that takes the workspace's lock reads
  `workspace.toml` again after taking it; a missing record or a different `id` means the workspace it worked on was
  deleted. The lock is opened without creating `.docket/lock`.
- `state`: `creating`, `setting_up`, `active`, `setup_failed` or `deleting` (see States).
- `ready`: `true` once the workspace has been `active`; `workspace.created` is emitted when it becomes `true`.
- `[repos.<repo>]`: `clone` (the clone, absolute), `checkout` (the checkout path), `branch`, `branch_created`
  (whether docket created the local branch), `base` and `base_commit` (see Branches).

The project's workspaces are the folders in its workspace folders whose `workspace.toml` names it as `project`.
Listings, port offsets and finding a workspace by slug use exactly these. `overlays/` and `docket.toml`'s
`repositories` have no meaning any more.

### States (NORMATIVE)

| State | Sessions start | Terminals start | PR polling | `dk ws add` | `dk ws setup` | `dk ws rm` |
|---|---|---|---|---|---|---|
| `creating` | no | no | no | no | no | yes, waiting for the lock |
| `setting_up` | no | no | no | no | no | yes, ending setup first |
| `active` | yes | yes | yes | yes | yes | yes |
| `setup_failed` | yes | yes | yes | yes | yes | yes |
| `deleting` | no | no | no | no | no | yes, continuing |

Starting a session includes resuming an `interrupted` session and forking one, since each starts a launcher. A state
that refuses sessions does not touch those already running: they keep running and take prompts, and terminals
already open stay open.

A refused session start or terminal says `workspace <slug> is <state>`; a refused `dk ws add` or `dk ws setup` says
`workspace <slug> is <state>`, except in `setting_up`: `setup is running in <slug>`.

The state changes these emit, besides spaces.md's `workspace.error` and `workspace.deleted`:

- `workspace.setup_started` when the state becomes `setting_up`;
- `workspace.setup_failed` (data: `reason`) when it becomes `setup_failed`;
- `workspace.setup_done` when setup succeeds;
- `workspace.created` once, when the workspace first becomes `active`.

### Finding the project (NORMATIVE)

The project of a workspace command is the one named with `--project <name|path>`. Else, from the current directory
upward: when any folder on the way has `.docket/workspace.toml`, the nearest such folder gives its `project`;
otherwise the nearest folder with `docket.toml` is the project. A `workspace.toml` found on the way that cannot be
read fails the command, naming the file. With neither, the command fails as in spaces.md.
So inside any workspace, even one whose checkouts hold a committed `docket.toml`, commands act on the workspace's
project. Commands that write `docket.toml` write the project folder's.

### Repositories (NORMATIVE)

- `dk init [--no-repo]` in a folder writes `docket.toml` (keeping an existing one) and adds the folder to the
  inventory as in spaces.md.
  - When the folder is the root of a git clone and `--no-repo` is not given, `docket.toml` names that clone as the
    only repository, `[repos.<folder name>]` with `path = "."` and `checkout = "."`, and sets
    `workspaces = "../<folder name>-workspaces"`. `/.docket/` is added to the clone's `.git/info/exclude`.
  - Otherwise `docket.toml` names no repository, and `/workspaces/`, `/repositories/` and `/.docket/` are added to
    `.gitignore` when the folder is a git repository.
  - With an existing `docket.toml`, its content is kept and the `info/exclude` or `.gitignore` lines are still added.
- `dk repo add <url|path>… [--name <name>] [--project <name|path>]` adds repositories to `docket.toml`, one after the
  other, keeping its comments and formatting, and holding the project's lock while it edits the file. A name is
  `--name` (only with one argument), else the last path segment without `.git`.
  - A source with `://`, or in the form `user@host:path`, is a URL; any other source is a path. A local bare
    repository is added as a URL, `file://<path>`.
  - A URL is cloned (a normal clone) to `repositories/<name>`, and `[repos.<name>]` gets `url`.
  - A path to an existing clone gets `[repos.<name>]` with `path`. A path starting with `~` is written as given; a
    relative path is resolved against the current directory to check it and written relative to the project folder;
    an absolute path is written as given. A bare repository, or a path that is not the root of a git working tree, is
    refused.
  - Refused before anything is made: a name `docket.toml` already has, an existing folder at `repositories/<name>`,
    and an addition that would make the project unreadable (such as a second repository beside `checkout = "."`).
    A failed clone is removed and `docket.toml` is not changed for it.
  - Each argument succeeds or fails on its own; the command exits 1 when any failed.
- `dk repo clone [<repo>…] [--project <name|path>]` clones each named repository (every one, when none is named) that
  has `url` and no clone at its `path`. A repository without `url` and without a clone fails naming it. A clone goes
  into a missing or empty folder; when it fails, docket removes the folder if it created it and empties it otherwise.
  The others go on; the command exits 1 when any failed.
- `dk project ls` lists a project's repositories from `docket.toml`, marking one without a clone `(not cloned)`, and
  counts its workspaces as above.

### Branches (NORMATIVE)

Before step 4 of creation, `git worktree prune` runs in each clone. Then, for each repository of a new workspace:

- **The base** is `--base`, else the repository's `base`, else the remote's default branch:
  `git ls-remote --symref origin HEAD` after the fetch, else `refs/remotes/origin/HEAD`. In a clone without a remote
  `origin`, nothing is fetched, the base is a local branch, and its default is the branch the clone has checked out.
- **A new branch** is named `--new-branch`, else the slug, and must pass `git check-ref-format --branch`. It is made
  from `origin/<base>` (from `<base>` without `origin`) with no upstream, so pushing it sets one by its own name.
  It is refused when it exists locally or on the remote, or when the base cannot be found. `branch_created = true`;
  `base_commit` is the commit it starts from.
- **An existing branch** must pass `git check-ref-format --branch`, else it fails as `no branch <branch> in <repo>`.
  It is refused when it is checked out in another worktree, the clone itself included, naming that worktree's path.
  Otherwise:
  - a local branch is used. When `origin/<branch>` is ahead and the local branch is an ancestor of it, the local
    branch is fast-forwarded (with `git update-ref`; a rollback does not undo it). When they have diverged, the local
    branch is used with the warning `warning: <branch> in <repo> has diverged from origin/<branch>; using the local
    branch`, except with `--pr`, which refuses it;
  - else `origin/<branch>` gets a local branch tracking it, `branch_created = true`;
  - else it is refused.

  `base` is the base as above and `base_commit` the merge base of the branch and the base. When the base cannot be
  found, both are left empty; when it is found but the branch and the base have no merge base, `base` is recorded
  and only `base_commit` is left empty. Neither fails creation.
- `--new-branch` applies to every repository that gets a new branch, and is refused when none does. `--base` applies
  to every repository: for a new branch it is the start, for an existing one only what `base` records.
- `branch` and `branch_created` are written to `workspace.toml` before the branch or checkout is made, and
  `base_commit` after.

### Creating a workspace (NORMATIVE)

```
dk ws new [<slug>] [--repo <repo>[=<branch>]]… [--branch <branch>] [--pr <url>] [--new-branch <name>]
          [--base <branch>] [--project <name|path>] [--title <text>] [--ref <url>] [--no-wait]
```

- `--repo <repo>` gives the repository a new branch; `--repo <repo>=<branch>` uses an existing branch. The value is
  split at the first `=`; an empty repository or branch is refused.
- `--branch <branch>` is `--repo <repo>=<branch>` in a project with one repository; it is refused in a project with
  several, and together with `--repo` or `--pr`.
- `--pr <url>`, given at most once, uses the PR's head branch in the PR's repository, as if `--repo <repo>=<head>`
  were given. Other repositories may be named with `--repo`; with `--pr` alone, the workspace holds only the PR's
  repository. The slug defaults to `pr-<number>`; it is required otherwise.
- Without `--repo`, `--branch` or `--pr`, a project with one repository uses it with a new branch.
- Without `--no-wait`, the command prints warnings and setup's output as they come and returns when the workspace is
  `active` (exit 0) or creation failed (exit 1). With `--no-wait`, it waits through step 5 and fails there as without
  it, then returns: `created <slug>; setup runs in dk serve, dk ws ls shows its state`, or `created <slug>` when the
  project has no `setup`. Either way, creation runs in `dk serve` and a caller that goes away changes nothing.

**The PR.** The URL's shape decides the forge: `/pull/<number>` is GitHub (`gh`), `/-/merge_requests/<number>` is
GitLab (`glab`); any other URL is `not a PR URL`. The PR's repository is matched first (below); when that repository
sets `forge` to anything else than the URL's forge (`none` included), `--pr` is refused with
`cannot read <url>: <repo>'s forge is <forge>`. The PR is read in `dk serve`, with the project folder as working
directory:

- GitHub: the URL is `https://<host>/<path>/pull/<number>`; `gh pr view <url> --json number,headRefName,isCrossRepository`.
- GitLab: the URL is `https://<host>/<path>/-/merge_requests/<number>`; `glab mr view <number> -R <host>/<path>
  --output json`, using `iid`, `source_branch`, `source_project_id` and `target_project_id`.

The PR's repository is `<host>/<path>` from the URL. It is from a fork when `isCrossRepository` is true, or the two
project IDs differ. `<host>/<path>`, lowercased without a trailing `.git` or `/`, is compared with each repository's
`origin` URL reduced the same way, whether written `user@host:path`, `ssh://user@host/path` or `https://host/path`:
a cloned repository's own `origin`, else its `url` in `docket.toml`. When it matches several repositories, the one
named with a plain `--repo <repo>` (no `=<branch>`) among them is the PR's repository, and that `--repo` does not
count as naming it a second time; with none or more than one of them named so, `--pr` is refused as under Refusals.

**Steps**, run in `dk serve` as in spaces.md:

1. Refuse, making nothing, as listed under Refusals.
2. Holding the project's lock: create the folder `workspaces` names with its missing parents, add its canonical path
   to `.docket/workspace-folders` unless that path is listed, then create `<workspaces>/<slug>/` with a single `mkdir`
   (refuse when it exists, or when any of the project's workspaces, in any of its workspace folders, has the slug). Choose the port offset as in spaces.md among the project's workspaces, write
   `workspace.toml` with state `creating`, a new `id`, `project`, and `[repos.<repo>]` with `clone` and `checkout` for
   every repository, and take the workspace's lock. Release the project's lock.
3. For each repository with `origin`: `git fetch origin` in its clone.
4. For each repository: find its base, check its branch, record it, and make its checkout at its checkout path, creating
   the path's missing parent folders (see Branches). For a checkout at `"."`, `/.docket/` is added to the clone's
   `info/exclude` unless it is there.
5. For each repository: copy its included files (see Files).
6. Set the state to `setting_up`, emit `workspace.setup_started`, start setup and write `setup.pid` (see Setup), and
   only then release the workspace's lock. Without a `setup` command, skip setup and its event and go on to step 7
   still holding the lock.
7. Take the workspace's lock. When the record is the same workspace (its `id`) and still `setting_up` (or the step
   was skipped), set it to `active`, emit `workspace.setup_done` when setup ran and `workspace.created`. When it is
   `deleting`, missing, or another workspace, change nothing, emit nothing, and end with
   `workspace <slug> was deleted during setup` (exit 1).

**When it fails:**

- **Steps 3 to 5**: remove what was made, as in "Removing checkouts" (a rollback), and the folder once nothing in it is
  left behind; emit `workspace.error` with the cause; exit 1 with the cause. When removing fails too, or leaves
  something, print every path and branch left behind (as in spaces.md), including each
  `kept branch <branch> of <repo>: it is checked out in <path>`.
- **Step 6**: take the workspace's lock. When the record is the same workspace and still `setting_up`, set `setup_failed`, emit
  `workspace.setup_failed` with the cause, and exit 1 with the last 20 lines of setup's output (all of them when
  fewer) and `setup failed; fix it and run dk ws setup <slug>, or dk ws rm <slug>`. Otherwise end as in step 7. With `--no-wait`, only the state and the event report it.
- **`dk serve` stops**: a workspace in `creating` stays so, and `dk ws rm` removes it. When `dk serve` stops on
  request (`dk serve stop`, `SIGTERM`, `SIGINT`), it ends the process group of every setup it started (`SIGTERM`,
  then `SIGKILL` after 10 seconds) and leaves the states to its next start. When `dk serve` starts, before it accepts
  requests, it ends the process group of every `setup.pid` that is still alive and has the recorded start time
  (`SIGTERM`, then `SIGKILL` after 10 seconds), removes the file, and sets each workspace in `setting_up` to
  `setup_failed`, emitting `workspace.setup_failed` with `dk serve stopped during setup` and `data.by` `null`.
  The 10 seconds here and in "Deleting a workspace" are scaled by `DOCKET_TIMEOUT_SCALE`.
- **Before `workspace.toml` is written** (`dk serve` stopped during step 2): see "Deleting a workspace".

`dk ws add <slug> <repo>[=<branch>]… [--project <name|path>] [--no-wait]` adds repositories to an `active` or
`setup_failed` workspace, under the current `docket.toml`: steps 3 to 5 for them, after adding them to
`workspace.toml`, then setup over the whole workspace (all its checkouts) through `setting_up`, as in steps 6 and 7.
It holds the workspace's lock for steps 3 to 5, and the state does not change until setup starts; a `dk ws add` or
`dk ws setup` that finds the lock held fails at once with `workspace <slug> is being changed`, and `dk ws rm` waits
for it. Without a `setup` command, the setup part is skipped as in step 6. With `--no-wait`, it returns after step 5
with `added <repos> to <slug>; setup runs in dk serve, dk ws ls shows its state`, or `added <repos> to <slug>` when the
project has no `setup`.
Success sets `active` and emits `workspace.setup_done` when setup ran (and `workspace.created` when it was never
`active`). Without a `setup` command it goes on as step 7 too: it sets `active` from `active` or `setup_failed`, and
emits `workspace.created` when the workspace was never `active`. Refused before anything is made: a repository
already in the workspace, with `<repo> is already in <slug>`; a checkout path not allowed beside the others under the
rules of `docket.toml`, with `checkout path <path> of <repo> is not allowed beside <other>` (`<other>` the repository
whose checkout path it conflicts with); and a checkout path that exists, file, folder or symlink, with
`checkout path <path> of <repo> is taken: <absolute path> exists`. When steps 3 to 5 fail, it removes what it made
for them (a rollback, as in "Removing checkouts") and restores `workspace.toml`, printing what is left behind as in
creation; when setup fails, the checkouts stay and the state becomes `setup_failed`, as in creation.
A known limitation: when `dk serve` stops during steps 3 to 5 of `dk ws add`, the repositories stay in
`workspace.toml`, possibly without their checkouts, and a second `dk ws add` of them is refused; `dk ws rm` still
removes everything.

### Refusals (NORMATIVE)

Each exits 1 with the message on stderr after `dk: `. Those of step 1 make nothing:

| Case | Message |
|---|---|
| a slug that does not match spaces.md's pattern | `<slug> is not a valid slug` |
| no slug and no `--pr` | `a slug is needed` |
| a repository not in `docket.toml` | `no repository <repo> in <project>` |
| a repository named twice, or by `--pr` and `--repo` (except the plain `--repo` that chooses among several matches) | `<repo> named more than once` |
| an empty side of `--repo <repo>=<branch>` | `--repo takes <repo> or <repo>=<branch>` |
| several repositories and none named | `name the repositories with --repo` |
| a project without repositories | `<project> names no repositories; add one with dk repo add` |
| `--branch` with several repositories, `--repo` or `--pr` | `--branch is for a project with one repository; use --repo <repo>=<branch>` |
| `--new-branch` and no repository with a new branch | `--new-branch needs a repository with a new branch` |
| `--new-branch` not a valid branch name | `<name> is not a valid branch name` |
| a repository without a clone | `<repo> is not cloned; run dk repo clone <repo>` |
| `--pr` with a URL that is not a PR's | `cannot read <url>: not a PR URL` |
| `--pr` and its forge CLI is missing or fails | `cannot read <url>: <cause>` |
| `--pr` from a fork | `PRs from forks are not supported` |
| `--pr` whose repository is not in the project | `no repository of <project> is <host/path>` |
| `--pr` whose repository matches several, and not exactly one of them is named with a plain `--repo` | `<host/path> is <a> and <b>; name one with --repo` |

Step 2 refuses, making nothing, `workspace <slug> exists in <folder>` (the default `pr-<number>` too; the caller then
gives a slug). Step 4 fails creation as in "When it fails" with:

| Case | Message |
|---|---|
| a new branch that exists | `branch <branch> exists in <repo>; use --repo <repo>=<branch> or another slug` |
| a base that cannot be found for a new branch | `no base branch <base> in <repo>` |
| no `origin`, no `--base` or `base`, and a clone on no branch | `<repo>'s clone has no branch checked out; name one with --base` |
| an existing branch that is not there | `no branch <branch> in <repo>` |
| an existing branch checked out elsewhere | `branch <branch> is checked out in <path>` |
| `--pr` and a diverged local branch | `branch <branch> in <repo> has diverged from origin/<branch>` |

### Files (NORMATIVE)

- A repository's patterns are the lines of `.worktreeinclude` at the root of its clone's working tree, tracked or
  not, followed by its `include` setting; docket writes them to a temporary file. They are gitignore patterns
  (comments, blank lines, `!`, `/` anchors, `**`). Only the root `.worktreeinclude` is read.
- `.worktreeinclude` is read from the clone's working tree, never from the branch being checked out, as `docket.toml`
  is read from the project folder's working tree: a branch that changes it affects workspaces once the clone has the
  change.
- The files copied are those listed both by `git ls-files --others --ignored --exclude-standard` and by
  `git ls-files --others --ignored --exclude-from=<that file>` in the clone: ignored, untracked files that the
  patterns select, with gitignore's meaning, so a `!` pattern cannot select a file inside a folder a pattern excluded.
  Tracked files are never copied.
- Never copied: an entry those commands list with a trailing `/` (a nested repository or worktree), and anything in
  the project's `.docket/` or a workspace folder when they are inside the clone.
- Each goes to the same relative path in the checkout as a copy: its mode kept, a symlink copied as a symlink (an
  absolute symlink still points where it pointed). A path that exists in the checkout fails the step naming it.
- Without patterns, nothing is copied.

### Setup (NORMATIVE)

- The `setup` command runs through `sh -c` in the workspace folder, in a process group of its own whose ID and start
  time are written to `.docket/setup.pid` and removed when it ends, with `dk serve`'s base environment and these
  variables:

  | Variable | Value |
  |---|---|
  | `DOCKET_DIR` | the workspace folder, absolute |
  | `DOCKET_KIND` | `workspace` |
  | `DOCKET_NAME` | the slug |
  | `DOCKET_PROJECT_DIR` | the project folder, absolute |
  | `DOCKET_PORT_OFFSET` | the port offset |
  | `DOCKET_CHECKOUTS` | one line per checkout: `<repo>`, a tab, the checkout's absolute path, a tab, its branch |

  On stdin it gets the workspace's record as JSON, as in an export's `space`; see the example below.
- Its stdout and stderr go to `.docket/setup.log`, which first moves to `setup.log.1`. It fails when it exits
  non-zero or is ended by a signal. There is no timeout.
- `dk ws setup <slug> [--project <name|path>] [--no-wait]` runs setup again in an `active` or `setup_failed`
  workspace, through `setting_up` as in steps 6 and 7 of creation, and prints its output like `dk ws new`. Success
  sets `active` and emits `workspace.setup_done` (and `workspace.created` when it was never `active`); failure sets
  `setup_failed`. Without a `setup` command it is refused: `<project> has no setup command`. With `--no-wait` it
  returns once setup has started: `setup runs in dk serve, dk ws ls shows its state`. A setup command must be safe to
  run more than once.
- `dk ws show <slug> [--project <name|path>]` prints a workspace: its folder, its record, and the last 20 lines of
  `setup.log` (all of them when fewer; none without the file). It works in every state and in an unreadable project.
  Without `--project` and outside any project, it shows the workspace with that slug in any available project. It fails
  when there is none, `no workspace <slug> in any project`, and when several projects have one, naming them:
  `workspace <slug> is in several projects, name one with --project: <paths>`.

```json
{"kind": "workspace", "name": "fix-login", "dir": "/home/me/acme/workspaces/fix-login",
 "record": {"slug": "fix-login", "title": "fix-login", "created_by": "user:felix", "for": "felix", "state": "setting_up",
   "id": "5c1e0a9b3d27", "ready": false, "created": "2026-12-21T10:00:00Z", "port_offset": 100,
   "project": "/home/me/acme",
   "repos": {"api": {"clone": "/home/me/acme/repositories/api", "checkout": "api", "branch": "fix-login",
     "branch_created": true, "base": "main", "base_commit": "3f2a…"}}}}
```

### Removing checkouts (NORMATIVE)

Deleting a workspace (step 6 of spaces.md's "Deleting a workspace") and rolling back a creation or a `dk ws add`
remove checkouts. Removal never follows a symlink, never treats a clone's main worktree as a checkout, and never
removes anything outside the workspace folder.

First, what is at each recorded checkout path is found:

- The record's `checkout` is checked by the rules of `docket.toml` for checkout paths, after the same normalisation.
  One that breaks them (absolute, with a `..` component, or `.git` or `.docket`) is never a checkout and nothing is
  removed through it: a deletion warns
  `checkout "<path>" of <repo> in the record: <reason>; not removed as a checkout`, and a rollback leaves and
  reports it.
- A path that is, or lies under a folder that is, a symlink inside the workspace folder is a link, not a checkout.
- A checkout is a linked worktree that the clone registers (`git worktree list`) at that path; the clone's own main
  worktree never is. Anything else at the path is not a checkout.
- When the clone's worktrees cannot be listed, nothing at the path is treated as a checkout:
  `cannot list the worktrees of <repo>'s clone: <cause>`.

Then, in this order, so that the record, which a checkout at `"."` holds, is the last thing to go:

1. In each checkout, end a rebase in progress (`git rebase --quit`), remove its bisect state
   (`git bisect reset` would move `HEAD`, so its `BISECT_*` files are deleted), and detach `HEAD` at its commit
   (`git update-ref --no-deref HEAD <commit>`), which works in the middle of a merge too. Otherwise git keeps treating
   the branch as in use.
2. Delete each local branch whose `branch_created` is true, even with unpushed commits. A branch that does not exist
   is skipped. A branch checked out in another worktree is skipped with
   `kept branch <branch> of <repo>: it is checked out in <path>`. A branch docket did not create is left as it was.
   Remote branches are not touched.
3. Remove each checkout, even with uncommitted work, the one at `"."` last: its files first, while the clone still
   registers it (for the checkout at `"."` all but `.git` and `.docket/`), then the worktree with
   `git worktree remove --force --force` (which also removes an entry a crashed `git worktree add` left locked); then
   `git worktree prune` in each clone. A checkout whose files cannot all be removed is left behind, with its record,
   so a rerun continues.

What is not a checkout is handled by the kind of removal:

- **A deletion** removes everything inside the workspace folder. A symlink at a checkout path is removed as a link,
  with `<path> was a symlink, not a checkout of <repo>; removed the link`. Anything else at a checkout path that is not
  a checkout goes with the workspace folder in spaces.md's step 7 (whose removal does not follow symlinks), with
  `<path>: not a checkout of <repo>'s clone; removed with the workspace folder`, or with the `cannot list` warning
  above; `git worktree prune` runs in each clone after the folder is gone. None of these warnings stops the deletion.
- **A rollback** removes only what it made in that run. Anything else at a checkout path, a symlink, and a checkout
  path whose clone's worktrees cannot be listed are left as they are and reported as left behind.

A repository whose `clone` no longer exists is not an error: its branch deletion and `git worktree prune` are skipped,
and its checkout is not removed on its own. A deletion leaves it to step 7's removal of the workspace folder and warns
`clone <clone> of <repo> is missing; removed its checkout`; a rollback leaves and reports it.

When one of these fails, `dk ws rm` again continues from the record, as in spaces.md.

### Deleting a workspace (NORMATIVE)

As in spaces.md, with "Removing checkouts" as its step 6. In addition:

- `dk ws rm <slug|path> [--project <name|path>] [--force]` takes a slug, found among the project's workspaces, or the
  path of a workspace folder. An argument containing `/`, starting with `~`, or equal to `.` or `..` is a path; any
  other is a slug. A slug that none of the project's workspaces has names `<workspace folder>/<slug>` in each of the
  project's workspace folders, under the rule for a folder without a readable `workspace.toml` below.
- `dk ws rm` waits for the workspace's lock without a time limit (a creation or a `dk ws add` holds it while it
  fetches); starting a session keeps the 10 seconds of spaces.md.
- In `setting_up`, it first ends the setup's process group recorded in `setup.pid` (`SIGTERM`, then `SIGKILL` after
  10 seconds), then runs every step of spaces.md, stopping sessions too (a workspace reaches `setting_up` again from
  `setup_failed`, where sessions run).
- In `setup_failed` it works as in `active`.
- Deleting never gets stuck on what is at a checkout path: as "Removing checkouts" says, only registered worktrees go
  through git, and everything else in the workspace folder goes with it in step 7, with a warning.
- **A folder without a readable `workspace.toml`** is removed only when it is directly inside one of the project's
  workspace folders and holds nothing but, at most, a `.docket/` and a `.git` file whose `gitdir:` names a worktree
  entry `<clone>/.git/worktrees/<name>` whose own `gitdir` file points back to this folder. This needs no
  `docket.toml`. Holding the project's lock, docket removes that worktree from that clone and the folder, and deletes
  no branch. Any other folder is refused: `<path> is not a workspace`.

### When the project is unreadable (NORMATIVE)

Existing workspaces do not depend on the project's configuration:

- The project's workspaces are found through `.docket/workspace-folders` as always. `dk ws ls` lists them and says
  the project is unreadable with the reason.
- `dk ws rm` works from `workspace.toml` alone. The project's `[[before_delete]]` hooks cannot be read, which is a
  failed hook as in spaces.md: it stops, and `--force` goes on without them.
- Starting a session ignores the project's `harness` and `[launchers]`: the harness is `--harness`, else the user
  configuration's `harness`, else `claude`, and the session starts when the user configuration or the built-in
  launchers have a launcher for it. Otherwise it fails with the reason the project is unreadable.
- `dk ws show` works from `workspace.toml` alone. `project_show` gives the file's path and text and the reason it is
  unreadable instead of failing.

### The requests (NORMATIVE)

In `src/protocol.rs`, which refuses fields an operation does not have:

- `ws_new`: `slug` (optional), `repos` (a list of `{"repo": …, "branch": …}`, `branch` optional), `branch`, `pr`,
  `new_branch`, `base`, `project`, `title`, `ref`, `no_wait`. The old `repos` as a list of strings is refused.
- `ws_add`: `slug`, `repos` as in `ws_new`, `project`, `no_wait`.
- `ws_setup`: `slug`, `project`, `no_wait`. `ws_rm`: `slug` or `path`, `project`, `force`.
- `repo_add`: `sources` (a list), `name`, `project`. `repo_clone`: `repos`, `project`. `init`: `no_repo`.
  `ws_show`: `slug`, `project`.
- `ws_new`, `ws_add` and `ws_setup` stream: `dk serve` writes `{"type": "out", "text": …}` lines (warnings and
  setup's output) and ends with one `{"type": "result", "ok": true, "data": …}` or
  `{"type": "result", "ok": false, "error": …}`, also with `no_wait`. A request with `op` `ws_new`, `ws_add` or
  `ws_setup` that does not parse is answered with one `result` line with `ok` `false` too. `dk` prints `text` on
  stdout and exits 0 or 1 by the result.
- They join `protocol::STREAMING`, so `dk-web` refuses them on `/api/op` and relays them on `/api/stream` like
  `watch`, passing these lines through unchanged; a bad first message still gets `fatal`. The GUI's "New workspace"
  sends `ws_new` over `/api/stream` and reports its `result` line.

### Code that reads checkouts (NORMATIVE)

Every place that finds a repository's checkout or branch reads them from `workspace.toml` (`checkout`, `branch`),
never as `<workspace>/<repo>` or the slug, and every place that decides by a workspace's state follows the States
table: the PR poller (`src/forge.rs`), terminals (`term_new`), session start (`src/host.rs`), `dk ws add`, exports
(`repos` with `base`, `base_commit` and the checkout's `HEAD`), the `watch` snapshot (each workspace's repositories
with checkout path and branch), `project_show`, and `dk ws ls` (which names every state).

### What this replaces (NORMATIVE)

In [spaces.md](spaces.md):

- **Terms**: a workspace is a folder made from a project with a checkout per repository, in a workspace folder.
- **Names and IDs**: a slug names the workspace and is the default name of new branches.
- **On disk**: the project half, `docket.toml`'s settings and `workspace.toml`'s fields, as above.
- **Projects and workspaces**: `dk init`, `dk repo add`, the project of a workspace command, `dk ws ls` and
  `dk project ls`.
- **Creating a workspace** and **Overlays**, entirely.
- **Port offsets**: chosen among the project's workspaces.
- **The host**: where sessions start, by the States table.
- **Events**: `workspace.setup_started`, `workspace.setup_failed` and `workspace.setup_done` are added;
  `workspace.created` is emitted once, when a workspace first becomes `active`; `workspace.error` still means creation
  failed and was rolled back, or a deletion failed.
- **Deleting a workspace**: step 6 and the additions above; in `setting_up` every step runs.
- **Session exports**: `repos` come from the checkouts as recorded.

Locks, hooks, sessions, launchers, logs and everything else stand. When this spec is accepted, spaces.md gets a
Changes entry pointing here.

No migration: an existing project is unreadable until its `docket.toml` names its repositories as here (see the
guidance for converting one).

### Changes elsewhere

- [gui.md](gui.md): the `watch` snapshot gives each workspace's `repos` as `{"<repo>": {"checkout", "branch"}}` and
  every state; the sidebar marks `setting_up` and `setup_failed`, and a workspace's tab shows the end of `setup.log`;
  the project tab lists the repositories from `docket.toml` (path, remote, base, checkout path, cloned or not); "New
  workspace" sends the new `ws_new` over `/api/stream`, at least the repositories; "The bridge" lists `ws_new`,
  `ws_add` and `ws_setup` among the streaming requests; its table of operations lists `ws_show` (`dk ws show`) as
  proposed for the workspace tab, which is to get the end of `setup.log` from it. Accepting this spec approves these
  changes; gui.md records them as a revision of its own.
- [files.md](../files.md): the fields of `docket.toml` and `workspace.toml`, `workspace-folders` and `setup.pid`.
- On acceptance: [decisions.md](../decisions.md) records normal clones over bare clones, overlays replaced by
  included files and setup, setup kept on failure, and workspaces of a single-repository project beside its clone;
  the deferred "workspaces from existing branches or PRs" there and the item "Workspaces from existing branches or
  PRs" in [open-questions.md](../open-questions.md), 10, point here.

### How it is verified

Every NORMATIVE requirement gets a test. Tests run the real `dk` as in spaces.md, with real git in temporary
folders, remotes that are local bare repositories, and a fake `gh` and `glab` on `PATH` that answer the commands under
"The PR" for a PR from the same repository and one from a fork. Failures are caused this way: a remote URL that does
not exist (step 3), a branch made beforehand (step 4), an included file the branch tracks at the same path (step 5),
a setup that exits 1 or traps `SIGTERM` (step 6), a checkout left mid-merge, a branch checked out in the clone, and a
fake `git` on `PATH` that waits, during which the test kills `dk serve`. The minimum:

- `dk init` in a clone (`docket.toml`, `workspaces` beside the clone, `info/exclude`), with `--no-repo`, outside git
- `dk repo add` with a URL, with several, and with `~` and relative paths kept; refusing a bare repository, a
  duplicate name, an existing folder and a second repository beside `checkout = "."`; a failed clone leaving nothing;
  comments kept
- `dk repo clone` into a missing and into an existing empty folder, a repository without `url`, one failed among
  several, exit codes
- an unreadable project for each rule of `docket.toml`, including `repositories`, nested and unnormalised checkout
  paths; `dk project ls` listing it with the reason and a repository `(not cloned)`
- finding the project: `--project`, inside a single-repository workspace, and inside a checkout of a repository with
  a committed `docket.toml` within a multi-repository workspace; `dk repo add` there writing the project's file
- a single-repository workspace: the folder is the worktree on its branch, `.docket/` not in `git status`, a launcher
  starting in it, launchers read from the project folder's `docket.toml`
- a multi-repository workspace with a referenced clone and a cloned one; a `workspaces` folder outside the project
  shared with another project, each listing only its own; `workspaces` changed, with the earlier workspaces still
  listed and their port offsets not given again
- branches: a new branch without upstream, with `--new-branch`, `--base`, a clone without `origin`, and an unknown
  base; an existing local branch fast-forwarded, a diverged one warned about and refused with `--pr`, a remote-only
  one tracked, a missing one, one checked out in the clone, one blocked by a stale worktree entry that `prune` clears;
  an existing branch with unrelated history (empty `base_commit`); `--pr` with and without a slug, with an existing
  `pr-<n>`, with another `--repo`, from a fork, not in the project, with ssh and https remotes, through `gh` and `glab`
- each row of both Refusals tables
- files: `.worktreeinclude` and `include`, a matching ignored file and folder copied with mode and symlink, a tracked
  file not copied, `!`, a nested repository and the project's workspace folder not copied, an existing path failing
- the States table: session start, terminals, PR polling, `dk ws add`, `dk ws setup` and `dk ws rm` in each state,
  with their messages; each event and its data, and `workspace.created` emitted once
- setup: working directory, variables, `DOCKET_CHECKOUTS`, stdin, `setup.log` and `setup.log.1`, `setup.pid`, a
  signal as failure, output and warnings streamed by `dk ws new`, `--no-wait` with and without `setup` and failing at
  step 5; a failing setup leaving `setup_failed` with the checkouts, the exit code and message; a session starting in
  it; `dk ws setup` succeeding afterwards; `dk ws add` running setup over every checkout, restoring `workspace.toml`
  on failure, and its refusals
- creation failing at steps 3, 4 and 5 leaving nothing behind; `dk serve` stopped in `creating`, in `setting_up` (the
  setup's group ended on restart, the state `setup_failed`) and during step 2 before `workspace.toml` exists, each
  removable by `dk ws rm`; `dk ws rm` of a plain folder and of `.` refused with `is not a workspace`
- deletion: branches docket created deleted and others kept, a missing branch skipped, a branch checked out elsewhere
  kept with its message, a checkout mid-merge removed, `dk serve` stopped between deleting branches and removing a
  `"."` checkout finished by a rerun; `dk ws rm` during setup ending it (with `SIGKILL` for a setup that traps
  `SIGTERM`), stopping sessions, and creation then ending with `was deleted during setup`; `dk ws rm` by path and by
  slug in an unreadable project, with and without `--force`; `dk ws ls` there
- the requests: the new shapes parse, the old `repos` shape and unknown fields are refused, and the streamed lines
  end with one result; `dk-web` refusing `ws_new` on `/api/op` and relaying it on `/api/stream` to its result
- races: a `dk ws rm` that finishes before creation's step 7 (creation ends with `was deleted during setup`), the
  same slug created again meanwhile (the old creation leaves it alone), `dk ws rm` waiting on a creation that rolls
  back (finding no workspace); `dk ws add` holding the lock against a second `dk ws add` and `dk ws setup`;
  `dk ws setup` without a `setup` command
- the first workspace of a project whose workspaces folder and a nested checkout path's parents do not exist yet;
  a leftover folder from step 2 removed in an unreadable project; a checkout mid-rebase and mid-bisect, and a worktree
  entry left locked, removed with their branches
- reading checkouts: the PR poller, an export, the `watch` snapshot, `project_show` and `dk ws ls` in a workspace with
  checkout `"."` and with an existing branch
- revision 6: a slug used in an earlier workspace folder refused; an empty folder at `path` counting as not cloned;
  resuming and forking refused outside `active` and `setup_failed` while a running session keeps taking prompts; a
  session in an unreadable project with a built-in harness; the top-level `forge` accepted and an unknown key in a
  `[repos.<name>]`, `[[on]]` and `[[before_delete]]` table refused; `--pr` refused for a repository whose `forge`
  disagrees; `dk repo add` with a relative path from another folder and a `file://` URL; `/.docket/` excluded for a
  `"."` checkout of a clone `dk init` did not set up; a missing clone removed with a warning; `dk serve stop`
  ending a setup; `dk ws rm` by slug of a leftover folder; `dk ws rm` waiting past 10 seconds for a creation; a
  streamed request that does not parse ending with a `result`; `dk ws show`; the messages of `dk ws add` and
  `--no-wait`
- revision 7: `dk ws add` refusing a checkout path that exists and keeping what is there; `dk ws add` without setup
  making a `setup_failed` workspace `active` with `workspace.created` once; `dk serve stop` leaving `setting_up` for
  the next start's sweep; a session start against a workspace being deleted, and the workspace lock never made
  again (a unit test of the lock); a rollback reporting kept branches and leaving a folder it did not make;
  `dk ws rm` of a checkout path holding a folder the clone does not register, a symlink to the clone (its files and
  `HEAD` untouched), a symlinked parent, a clone made again, a clone whose worktrees cannot be listed, a missing clone
  with a symlinked parent, and a record's `checkout` with `..` (outside files and another workspace's checkout
  untouched), each finishing; a `"."` checkout that cannot be emptied, reported and finished by a rerun; the same
  slug created again while an old creation waits to finish its setup; a PR matching several repositories, chosen
  with `--repo`; an existing branch without a merge base recording its `base`; `dk init` with an existing
  `docket.toml` still adding its ignore lines. `DOCKET_TEST_SETUP_END_GATE`, for tests only, holds a finished setup
  before creation takes the workspace's lock again, while the file it names exists.

### Guidance for building

- **A checkout at `"."`.** git refuses to make a worktree in a folder that is not empty, and the folder holds
  `.docket/` from step 2. Right after the `mkdir`, `git worktree add --no-checkout --detach <folder>` leaves only
  `.git` in it; `.docket/` is written next, and step 4 runs `git checkout --no-track -b <branch> origin/<base>` (or
  switches to the existing branch) and `git reset --hard`, which fills it around `.docket/`. `/.docket/` in the
  clone's `.git/info/exclude` keeps it out of `git status`. Checked with git 2.56.
- **Copies** can be large (`node_modules/`, `.venv/`); copy-on-write (`clonefile`, reflinks) makes them cheap where the
  file system has it. A copied virtualenv keeps absolute paths into the clone; a setup that recreates it is safer.
  Listing ignored files is fast: about 0.2 s for 100,000 files.
- **A setup script** safe to run more than once, for a project like `acme-docket`:

  ```sh
  #!/bin/sh
  set -eu
  for f in .agents .opencode opencode.jsonc .envrc; do
    ln -sfn "$DOCKET_PROJECT_DIR/$f" "$f"
  done
  direnv allow .
  ```

- **Converting an existing project** such as `acme-docket`, with the docket built before this spec: push or keep the
  local branches the bare clones hold, remove the old workspaces with `dk ws rm`, then write `[repos.<name>] url = …`
  for each repository (or `dk repo add` them), run `dk repo clone`, move each `overlays/<repo>/` file into the clone
  and list it in `include`, and turn the overlays' links into the setup script.

- **Adaptations of this guidance, approved with revision 6:**
  - Setup's stdout and stderr both go to `setup.log`, opened for appending, and `dk serve` follows the file to
    stream whole lines as `out`. So "go to `setup.log`" holds literally, and setup does not depend on `dk serve`
    reading a pipe.
  - Copies use `std::fs::copy`, which already uses `fclonefile` on macOS and `copy_file_range` (reflinks) on Linux;
    symlinks are made again from `read_link`. No new dependency.
  - The `"."` checkout follows the guidance above (`worktree add --no-checkout --detach` right after the `mkdir`,
    then `checkout` and `reset --hard` in step 4); other checkouts use a plain `git worktree add`.
  - "The root of a non-bare git working tree" is checked as `<path>/.git` existing (a file or a folder), without
    running git: `docket.toml` is read on every use, PR polls included, and a broken `.git` is caught by the git
    commands that follow.
  - The GUI's "New workspace" waits for the `result` line without `no_wait`, says it is setting up while it waits,
    and shows the error on failure; closing the form changes nothing in the core.

### Not in this spec

- PRs from forks.
- Checkout kinds other than git worktrees, such as `jj` workspaces.
- Overriding a committed `docket.toml`'s launchers per machine ([open-questions.md](../open-questions.md), 6).
- Bringing existing workspaces up to date with a changed project.
- Setup output in the GUI as it runs.
- Processes a setup leaves running after its `sh` exits, outside its process group's end: a follow-up.

## Open questions

- **Launchers in a committed `docket.toml`** may hold paths of one machine. This is
  [open-questions.md](../open-questions.md), 6. Until it is settled, a project's launcher wins over the user
  configuration's (spaces.md), so a launcher for one machine goes in the user configuration under a harness name the
  project does not define.

## Changes

- 2026-12-26, from the test drive: `dk ws show` outside any project finds a slug that only one project has. The other
  workspace commands still need a project.
- 2026-12-23, with [onboarding.md](onboarding.md), approved by me and implemented. Where the two differ, onboarding.md
  holds: `dk project new` and `dk project add` (`dk init` is `dk project add .`); a folder with clones directly inside
  names them; repository names taken from a source are made valid; a second repository beside `checkout = "."` gives
  the first a folder of its own, except when the project folder is the clone; git in `dk serve` has no terminal, and
  access is checked before every clone and fetch, so a clone that fails the check makes no folder at all.
- 2026-12-22: [icons.md](icons.md): `docket.toml` takes `[icon]`; `dk project icon`.
- 2026-12-21, revision 7, approved by me after verification found data-loss paths in removal: removal never follows
  a symlink, never treats a clone's main worktree as a checkout and never removes anything outside the workspace
  folder; only registered worktrees go through git, and a record's `checkout` is checked by `docket.toml`'s rules;
  a deletion removes everything else in the workspace folder with a warning, so it never gets stuck, and a rollback
  removes only what it made and reports the rest; a missing clone's checkout goes with the folder; `dk ws add`
  refuses a checkout path that exists and goes on as step 7 without setup; rollbacks print kept branches; the
  messages of these; a PR matching several repositories takes the one named with a plain `--repo`; an existing branch
  without a merge base records its `base`; `DOCKET_TEST_SETUP_END_GATE` for tests; a setup's leftover processes moved
  to "Not in this spec".
- 2026-12-21: implemented.
- 2026-12-21, revision 6, approved by me before building: `dk ws rm` waits for the workspace's lock without a time
  limit; a slug is refused when any workspace folder of the project has it; an empty folder at `path` is a
  repository not cloned; setup's stdin is an export's `space` (`dir`, `record`); resuming and forking count as
  starting a session, and running sessions are not touched by a state; sessions in an unreadable project use only
  the user's and built-in launchers; the top-level `forge` stays and strict keys reach `[repos]`, `[[on]]` and
  `[[before_delete]]`; `--pr` takes its forge from the URL's shape; `dk repo add` writes relative paths relative to
  the project and takes local bare repositories as `file://` URLs; `/.docket/` excluded for every `"."` checkout; a
  missing clone does not stop a deletion; the limitation of `dk ws add` when `dk serve` stops; setups ended when
  `dk serve` stops and the start's sweep before requests; leftover folders found by slug and how a path is told from
  a slug; a streamed request that does not parse ends with a `result`; `init`'s `no_repo`, the messages of
  `dk ws add` and `--no-wait`; `/repositories/` in `.gitignore`; `dk ws show` (`ws_show`), CLI only for now; smaller
  points (step 6 without setup keeps the lock, existing branch names checked, an unreadable `workspace.toml` while
  finding the project, `dk init` with an existing file, `dk repo add` under the project's lock, `project_show` of an
  unreadable project); and the adaptations of the guidance, each with its reason.
- 2026-12-21: accepted.
- 2026-12-21, revision 5, from reviewing it for acceptance: `dk ws add` emits `workspace.setup_done` only when setup
  ran, as in step 7; `.worktreeinclude` read from the clone's working tree, with the reason; accepting this spec
  approves its changes to gui.md; the open question it settles named.
- 2026-12-21, revision 4, from the third review: a creation `id` checked after every lock; setup started before the
  lock is released; the workspaces folder made with its parents and recorded first; removal ending a rebase or bisect
  and forcing locked entries; leftover folders recognised without `docket.toml`; the streaming requests in `dk-web`;
  `dk ws setup` without a setup command; `dk ws add` holding the lock while it makes checkouts.
- 2026-12-21, revision 3, after a second review: a States table with the events of each state change; leaving
  `setting_up` only from `setting_up`, so a deletion during setup wins; `setup.pid`, so a setup outlives no
  `dk serve`; the project's workspace folders remembered; a folder without a record removed only when it is one;
  detaching with `update-ref` and keeping branches checked out elsewhere; `--pr` commands, a diverged branch refused
  with `--pr`, `worktree prune` before checkouts; base failures; the request shapes and streaming; `dk ws add` and
  `dk ws setup` through `setting_up`; normalised checkout paths; more refusals and tests.
- 2026-12-21, revision 2, after a review: workspaces of a single-repository project beside its clone; `include` in
  `docket.toml`; `--new-branch`, `--base`, branches from a clone without `origin`, no upstream on new branches, existing
  branches fast-forwarded; `--pr` matching and a default slug; the state `setting_up`, setup without the workspace's
  lock, `--no-wait`, `dk ws rm` ending a setup, `setup.log.1`, `DOCKET_CHECKOUTS`, the event `workspace.setup_failed`;
  checkouts removed so the record goes last; existing workspaces removable in an unreadable project; the project
  found from any workspace above; exact rules for included files, checkout paths and refusals; the code that reads
  checkouts; a complete list of what this replaces; guidance moved out of normative sections.
- 2026-12-21: first draft.
