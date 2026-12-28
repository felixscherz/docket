# Onboarding: starting a bot or a project in one step

Status: Implemented
Date: 2026-12-23

A name and a role make a bot; a folder, or a name and git URLs, make a project; from the CLI and from the GUI.
It builds on [spaces.md](spaces.md), [projects.md](projects.md) and [gui.md](gui.md), and changes the parts listed
under "What this changes".

## Background

Everything needed to set up bots and projects exists, but in pieces a new user has to know and put together:

- `dk bot new <path> --name <name>` makes a bot folder, but asks where bots should live before there are any, and
  leaves the role as a placeholder to be edited in `AGENTS.md`. A bot started right after it has no role.
- A project from git URLs takes `mkdir`, `cd`, `dk init` and `dk repo add`. A failed URL shows only at the last step.
- A project from a folder takes `cd` and `dk init`. A folder that holds several clones becomes a project without
  repositories, and each clone has to be added again by path.
- The GUI makes bots, with a required folder and no role, and cannot make projects at all: its empty state names a
  CLI command.
- **Git in a `dk serve` started in a terminal can hang.** It runs with `GIT_TERMINAL_PROMPT=0`, which git obeys and ssh does not. With
  `dk serve` running in a terminal, ssh asks about an unknown host key or a passphrase on that terminal, and
  the clone or fetch waits for an answer that the bot or the page asking for it cannot see. Tried on 2026-12-23 with
  git 2.56 and OpenSSH 10.3: with a controlling terminal, `git ls-remote` over ssh to an unknown host still ran
  after 12 seconds; in a session of its own (`setsid`), it failed after 2 with `Host key verification failed`.
  (`dk serve restart` starts it detached already, so there ssh fails instead of asking.)

## Goals and non-goals

Goals:

- A name and a role are enough to make a bot that knows its role when it starts.
- A folder, or a name and git URLs, are enough to make a project that workspaces can be made from.
- Both work the same from the CLI, the GUI and a bot.
- Where new bots and projects go has a default, and is configurable beside the inventory.
- When git cannot reach a repository, I learn it before anything is made, with the reason, and never by
  waiting longer than 30 seconds.

Non-goals:

- **Handling git credentials.** docket stores none, asks for none and has no login. The git I have configured is what
  it uses.
- **Creating repositories** on a forge, or `git init`.
- **Writing a role for me**, or templates of roles. A role is text; a bot or a skill can help write it.
- **Harness configuration in a new bot** (skills, MCP servers, `.claude/`, `opencode.json`), as the vision has it.
- **Starting `dk serve`**, or a first-run wizard.
- Moving or renaming bots and projects, and removing projects.

## Success criteria

- With `dk serve` running and no configuration, `dk bot new po --role "…"` and `dk bot start po` give a bot whose
  first session reads that role.
- With `dk serve` running and no configuration, `dk project new acme <url> <url>` and
  `dk ws new fix --project acme --repo api` give a workspace.
- Both can be done from an empty GUI without a terminal.
- With a URL I have no access to, `dk project new` fails without a prompt in any terminal, names every URL that failed with
  git's reason, and leaves no folder and no configuration change.

## Reasoning

- **New projects and bots are the existing ones, made in one step.** No new kind of thing: the result is the same
  `bot.toml`, `docket.toml` and inventory entry I could write by hand.
- **Where new ones go is a setting; where they are found stays the inventory.** The default folder is not searched.
  A new bot gets its own entry as today, so changing the setting never makes an existing bot disappear, and
  `dk bot rm` keeps its meaning. Someone who wants a folder searched writes a glob, as today.
- **Your git is the credential store.** ssh keys and agents, `insteadOf`, credential helpers and `gh auth setup-git`
  already solve this, per host and per account. A second store would have to keep up with them, and agents run git in
  workspaces with the same setup anyway: a clone docket could make with credentials of its own would fail at the
  agent's first push.
- **Git runs in `dk serve`, never in the CLI.** Cloning in `dk`, with my terminal, could answer prompts, but every
  later `dk ws new` fetches in `dk serve`; a repository that only my terminal can reach would fail there. Checking
  where the work will run is the honest check. It also makes a bot, the page and me get the same result.
- **Check first, then keep.** Wrong URLs and missing access are the common failures and cheap to find, so all
  are checked before anything is made. After that, a failed clone (network, disk) keeps the project and the other
  clones, since cloning can be long and `dk repo clone` finishes it.
- **A project made from one URL holds the clone; its workspaces are the repository.** The project folder has
  `docket.toml`, `repositories/<repo>` and `workspaces/`, as with several URLs, so a second repository can be added
  later. A clone I already have stays where it is, and `dk project add` makes that folder the project.

## Alternatives considered

- **Searching the default folder without an inventory entry.** Less in `config.toml`, but a changed setting would
  lose bots, and it would be a second way to be found.
- **Using the first `bots` glob as the place for new bots.** No new setting, but it makes the order of a list mean
  something, and a glob that finds bots is not always where new ones should go.
- **Making the project folder the clone when there is one URL.** A session in the project itself would start in the
  repository and load its `AGENTS.md`; now it starts one level above. But a second repository would have to go inside
  the first, `docket.toml` would be an untracked file in it, and workspaces would need a folder beside the project.
- **Tokens or deploy keys in docket's configuration.** See Reasoning. Bots with credentials of their own are a later
  design (vision, "Later"); it can give a bot's sessions another environment.
- **Passing prompts on to the CLI or the page** (`GIT_ASKPASS` into docket). Works for one clone, then every fetch
  asks again, also when a bot makes the workspace at night.
- **`GIT_SSH_COMMAND="ssh -o BatchMode=yes"`** to stop prompts. It replaces a `core.sshCommand` I configured;
  a session without a terminal does not.
- **All or nothing for clones.** Loses finished clones of large repositories to one network error.
- **`dk project new` choosing by its argument** (a folder, or URLs). One command with two meanings; `new` and `add`
  already mean "make" and "take what exists" for bots.
- **A display name beside the bot's name.** A second name to keep apart, and icons already tell bots apart.
- **`--path` naming the exact folder.** A project's name is its folder's name, so `new acme --path ~/code/foo` would
  make a project called `foo`. `--in` names the parent, and the folder always ends in the name.
- **Making the project first and showing each repository as cloning, failed or ready.** It suits slow clones, but a
  mistyped URL leaves a project to clean up, and docket has no command that removes one.
- **A command that only checks access** (`dk repo check`). `git ls-remote` is that check; it can come when the
  error text turns out not to be enough.
- **Stopping `GIT_ASKPASS` and credential helpers too**, so that nothing could ever ask. It would break those that
  answer silently, which is how many people's git works; a time limit covers the ones that wait.

## Design

### Terms

No new primitives. Bot, project, repository, clone and inventory are as in [spaces.md](spaces.md) and
[projects.md](projects.md). Two settings and two commands are new: `bots_dir`, `projects_dir`, `dk project new` and
`dk project add`.

### Where new bots and projects go (NORMATIVE)

```toml
# ~/.config/docket/config.toml
bots_dir = "~/.docket/bots"            # where dk bot new makes a bot; the default
projects_dir = "~/.docket/projects"    # where dk project new makes a project; the default
bots = ["/home/me/.docket/bots/po"]    # the inventory, as before
```

- A new bot's folder is `<bots_dir>/<name>` and a new project's `<projects_dir>/<name>`; `--in <folder>` replaces
  `bots_dir` or `projects_dir` for one command. The folder's own name is always the bot's or project's name. Missing parent folders are created.
- `~` is the home folder. A value that is then not absolute fails the command that needs it, naming the setting.
- **A name I type is made a valid one**: lower-cased, each run of characters the slug pattern of spaces.md does not
  allow becomes `-`, and `-` at either end is dropped. `Product Owner` makes `product-owner`, and the command prints
  the name it used. Only that name is stored. When nothing valid is left, it is refused.
- They only say where new ones go. docket loads nothing from these folders by itself: a new bot or project is added to `bots` or
  `projects` unless an entry matches it already. The GUI offers to add the bots it finds in `bots_dir` (see "The GUI"). Changing them moves nothing and loses nothing.
- A user configuration that docket writes itself holds both as comments, with their defaults.

### Creating a bot (NORMATIVE)

```
dk bot new <name> [--role <text>|-] [--in <folder>] [--project <name|path>] [--harness <harness>]
           [--color <c>] [--text <t>] [--image <file>]
```

- The layout is that of spaces.md: `bot.toml`, `AGENTS.md`, the `CLAUDE.md` symlink, `memory/` and `.gitignore`.
- `--role` is the text under `## Role` in `AGENTS.md`, as given, without leading and trailing blank lines.
  `--role -` reads it from standard input. The rest of the starter `AGENTS.md` is unchanged.
- Without a role, or with an empty one, `AGENTS.md` keeps today's placeholder, and the command says
  `<name> has no role yet; write it in <folder>/AGENTS.md`.
- As today, the folder must be missing or empty, a name the inventory has is refused, and a failure leaves nothing.
  When the folder holds a `bot.toml`, the refusal says `dk bot add <folder>` adds it.
- It prints the folder and `start it with dk bot start <name>`. It does not start the bot.

### Creating a project from git URLs (NORMATIVE)

```
dk project new <name> [<url|path>…] [--in <folder>] [--harness <harness>]
```

1. **Refuse, making nothing**, when no valid name is left, a project in the inventory has that name, the
   folder exists and is not empty (naming `dk project add <folder>`), two sources give the same repository name, or a source is one that `dk repo add` refuses.
2. **Check access.** For every URL, at once: `git ls-remote <url> HEAD`, each for at most 30 seconds. When any fails,
   print every failure (see Git and credentials) and make nothing. An empty repository passes with the warning
   `<repo> is empty; push a first commit before making a workspace`.
3. **Make the project**: the folder; `docket.toml` with `harness` and every repository, `url` for a URL and `path` for
   a path as `dk repo add` writes them; `.gitignore` with `/workspaces/`, `/repositories/` and `/.docket/`; and the
   inventory entry. All of this step or nothing.
4. **Clone** every URL to `repositories/<repo>`, at once, printing each when it is done or has failed.

- **When a clone fails**, the project and the other clones stay. The repository shows as `(not cloned)`, and the command
  exits 1 with git's reason and `the project is made; run dk repo clone --project <name> to clone what is missing`.
- **With exactly one source**, its table also gets `checkout = "."`, so sessions start in the repository, as `dk init`
  does for a clone.
- **When `dk repo add` adds a second repository** beside one with `checkout = "."`, it removes that `checkout`, so both
  get folders of their own in new workspaces, and says so. Existing workspaces keep their layout and cannot take the
  second repository. Only a project whose folder is the clone itself (`path = "."`) still refuses, as today.
- With no source, the project has no repository yet, and the command says `dk repo add` adds one.
- The work runs in `dk serve`; a caller that goes away changes nothing. If `dk serve` stops during step 4, what was
  not finished is `(not cloned)`.
- It prints the folder and, when a clone exists, a `dk ws new` command that works for this project.

### Creating a project from a folder (NORMATIVE)

`dk project add <folder> [--no-repo]` makes an existing folder a project where it is. `dk init` is the same for the
current folder. What it writes depends on the folder:

| The folder | `docket.toml` |
|---|---|
| has `docket.toml` | kept |
| is the root of a clone | names that clone as the only repository, as `dk init` does today |
| holds clones directly inside it | names each as `[repos.<name>]` with `path = "<folder name>"` |
| anything else | names no repository |

- A clone directly inside is a folder, not hidden and not a symlink, whose `.git` is a folder; linked worktrees and
  submodules, whose `.git` is a file, are left out. Clones deeper down are not looked for.
- The command names every repository it wrote, and says `dk repo clone` when a kept `docket.toml` has repositories
  that are not cloned.
- `--no-repo` names no repository, in every row but the first.
- A missing folder is refused; nothing in the folder is moved, and nothing is cloned.

### Names of repositories (NORMATIVE)

Where a repository's name is taken from a URL or a folder (`dk repo add` without `--name`, `dk project new`,
`dk project add`), it is lower-cased and each run of characters the slug pattern does not allow becomes `-`: `MyApp.git`
is `myapp`. A name given with `--name` is still checked, not changed. When that gives no valid name, or one already taken, that source is refused; `dk project add` leaves
that clone out instead and says so.

### Git and credentials (NORMATIVE)

- docket uses the git I have configured, as `dk serve`'s user and with its environment. It has no setting for
  credentials and never asks for any itself.
- **No git that `dk serve` runs can wait for an answer on a terminal.** Each git process runs in a session of its own, without
  a controlling terminal, with `GIT_TERMINAL_PROMPT=0`, `SSH_ASKPASS_REQUIRE=never` and no standard input. Everything
  else (`core.sshCommand`, `GIT_ASKPASS`, credential helpers, `insteadOf`) is left as configured. This holds for
  every git command, so for the fetch of `dk ws new` too.
- A `GIT_ASKPASS` program or credential helper that opens a window can still ask me there. So that nothing waits for
  it forever, the access check above, with its 30 seconds, also runs before each fetch and clone of `dk ws new`,
  `dk ws add`, `dk repo add` and `dk repo clone`. A check that runs out of time fails with
  `no answer within 30 seconds; git may be waiting for a password`.
- When a check, a clone or a fetch fails to reach a remote, the error is git's own, then once per command:

  ```
  docket uses your git setup and cannot answer prompts. This must work without asking anything:
    git ls-remote <url>
  If it does in your terminal, dk serve runs with a different environment (SSH_AUTH_SOCK, PATH). Restarting it from
  that terminal fixes this, but interrupts every running session, so it is for the user to do, not for an agent.
  ```

- A URL with a password in it (`https://user:secret@host/…`) is refused by `dk repo add` and `dk project new`, without
  repeating the password: `docket.toml` would hold it. A user name alone is fine.

### The requests (NORMATIVE)

- `bot_new`: `name`, and optional `role`, `in`, `project`, `harness`, `color`, `text`, `image`.
- `project_new`: `name`, `sources`, and optional `in`, `harness`. Streaming, with `out` lines and one `result`, like
  `ws_new`; its `data` has the project's `name` and `path`.
- `project_add`: `path`, and `no_repo`. It replaces `init`; `dk init` sends it.
- The `watch` snapshot gets `new_in: {"bots": <folder>, "projects": <folder>}`, absolute, or `null` for a setting
  that is not usable, so the page can show where a new one goes.
- The `watch` snapshot gets `found_bots: [{"name": <name>, "path": <folder>}]`, sorted by name: the folders directly in
  `bots_dir` with a usable `bot.toml` that no `bots` entry matches. A bot whose name the inventory has already is left
  out, since adding it would put both in conflict.

### The GUI

- NORMATIVE. **New bot** asks for a name and a role (several lines), and shows the folder it will make, with the
  name as it will be stored, while I type. Project, harness and another parent folder are under "More". Only the name is required; without a role, the form says the
  bot will not know what it is for.
- NORMATIVE. **New project**, a `+` beside "Projects", offers two ways: **From git URLs**, with a name, one URL per
  line and the folder it will make, sending `project_new` over `/api/stream` and showing its lines; and
  **From a folder**, with a path, sending `project_add`. A relative path starts from the home folder.
- NORMATIVE. A failure shows in the form, which keeps what I typed. When the project was made and a clone failed, the
  form gives way to the project tab with the error, where each repository that is not cloned has "Clone"
  (`repo_clone`).
- NORMATIVE. **Bots that are not added.** The bots in `found_bots` are listed under Bots, each with "Add", which sends
  `bot_add`. The list is unfolded when no bot is in the inventory and folded to one line otherwise. Nothing is added
  without a click, so a bot I took out with `dk bot rm` does not come back by itself.
- With no bots, found ones included, or no projects, the sidebar offers these forms instead of naming a command.
- After creating, the page opens the new project's tab, or shows the new bot with its "Start".

```
Bots                         +     Projects                      +
┌───────────────────────────┐     ┌────────────────────────────────┐
│ Name   po                 │     │ (•) From git URLs ( ) A folder │
│ Role   You look after the │     │ Name  acme                     │
│        backlog of acme …  │     │ URLs  git@github.com:acme/api… │
│ ~/.docket/bots/po         │     │       git@github.com:acme/web… │
│ > More                    │     │ ~/.docket/projects/acme        │
│              [Create bot] │     │               [Create project] │
└───────────────────────────┘     └────────────────────────────────┘
```

### Guidance for building

- Clone into a temporary folder with a name of its own beside the target and rename it when done, so a clone cut off by a crash never looks
  finished; remove leftovers before cloning again. End git's process
  group when `dk serve` stops on request, since Ctrl-C no longer reaches it. `dk repo clone` and `dk repo add` get the same.
- Pass `--` before URLs and paths given to git.
- As for creating a workspace, the project's lock is held only while files are written, not while cloning.
- A timeout ends the git process group, since ssh is a child of git.

### What this changes

- **`dk bot new`** takes the name as its argument and the parent folder as `--in`; `--name` is gone. An old call fails on
  `--name` and makes nothing (spaces.md, "Bots").
- **`dk init`** in a folder that holds clones now names them (spaces.md, projects.md "Repositories").
- **Repository names** taken from a source are made valid instead of refused (projects.md "Repositories").
- **`dk repo add`** beside `checkout = "."` changes that setting instead of refusing (projects.md "Repositories").
- **git in `dk serve`** has no terminal, for every command, and checks access before a fetch (projects.md).
- **gui.md**: the operations table (`bot_new`, `project_new`, `project_add` in place of `init`, `repo_clone`), the
  "New bot" text and the snapshot.
- Existing bots, projects and configuration files stay valid. The README's "Try it" starts with these commands.

### How it is verified

As in the other specs: the real `dk` in a throwaway home with local bare repositories, no network. A `git` on `PATH`
stands in for one that needs a terminal: it opens `/dev/tty`, and the test, which gives `dk serve` a pseudo-terminal,
checks that it cannot. An HTTP server that answers 401 checks the refusal and that nothing was made. A repository
removed between check and clone, through the same stand-in, checks a failed clone and `dk repo clone` after it. An askpass program that never returns checks the time limit. The
forms are tested with Playwright.

## Revisit when

- I keep passing `--in`, or move projects out of `~/.docket/projects` by hand: the default is wrong.
- A repository passes the check and a later fetch or an agent's push fails for lack of access: the check
  does not check enough.
- Restarting `dk serve` to pick up a changed environment happens more than rarely, for example with a login service.
- I often start sessions in a project made from one URL, and they miss the repository's `AGENTS.md`.
- Workspaces made before a second repository was added get in the way.
- Bots get credentials of their own, or docket runs on several machines, each with its own git setup.

## Open questions

- **Private repositories when `dk serve` runs as a login service.** Its environment is not my shell's. The error
  says so; whether docket should read the login shell's environment is left until a login service is in use. A builder
  does nothing for it.

## Changes

- 2026-12-27, approved by me and implemented: the sidebar offers the bots in `bots_dir` that are not in the inventory,
  with `found_bots` in the snapshot. With a configuration that did not list them, the page said "No bots yet" while
  three bots were in `~/.docket/bots`.
- 2026-12-23, with [instances.md](instances.md): in a development build the defaults of `bots_dir` and `projects_dir` are
  in its instance.
- 2026-12-23, implemented. Adaptations and gaps settled while building:
  - A URL or a path given as the name is refused (`the name comes first`). Made into a valid name,
    `dk project new <url>` and the old `dk bot new <path>` would have made something with a name nobody meant.
  - For a clone that exists, the error names `git -C <clone> ls-remote origin` as the command to try, not the URL:
    the clone's own git configuration counts there.
  - An empty answer for `HEAD` is asked again for branches before a repository is called empty, since a remote's `HEAD`
    can name a branch it does not have.
  - `dk serve` stopping ends git that talks to a remote, and what waited for it does not go on, so no rollback starts
    while `dk serve` exits.
  - `project_new` gives `name`, `path`, `message` and `problem` (why clones failed, or `null`); `bot_new` and
    `project_add` give `name`, `path` and `message`.
- 2026-12-23: accepted, with the layout of a project made from one URL settled (Reasoning, Alternatives).
- 2026-12-23, after a review by a fresh reader: `--in` replaces `--path`, typed names are made valid, a second
  repository no longer needs an edit by hand, the 30-second access check also guards fetches, and the error text
  says what a restart costs.
