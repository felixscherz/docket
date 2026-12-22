# Icons for bots and projects, and a calmer sidebar

Status: Implemented (revision 1)
Date: 2026-12-22

Every bot and project gets an icon, so I can tell them apart at a glance; the GUI gets a chat header that shows
where a chat is, and sidebar rows whose buttons stay out of the way. It builds on [spaces.md](spaces.md),
[projects.md](projects.md) and [gui.md](gui.md).

## Background

The GUI tells bots and projects apart only by name, in the same type and colour. With a few bots and projects it is
hard to find one quickly, and harder in tabs and "Needs you", where a session shows only a handle and a space label.
A chat says where it is only in its tab and footer. Every bot row always shows `Clear`, `>_` and `+`, and `Clear`
replaces the main session in one click with no confirmation.

## Reasoning

- **An icon needs no setup.** Every bot and project has one by default: the first character of its name on a colour
  derived from the name. Settings only refine it.
- **Files are the source of truth, and everything is a command.** The settings live in `bot.toml` and `docket.toml`,
  so a bot's avatar is versioned with its role and a project's logo can point at a file already in its repository;
  `dk bot icon` and `dk project icon` set them, so a bot can choose its own avatar.
- **One place resolves the icon.** `dk serve` turns settings and defaults into a resolved icon and the snapshot carries
  it, so every client, the CLI included, draws the same thing and the rules are tested once, in Rust.
- **The shape says the kind.** Bots are round and projects are square, so two items with the same letter and colour
  still differ.
- **An icon never breaks anything.** A setting that cannot be used falls back to the default and is reported; the bot
  or project stays as available as it was.
- **Images are served, never trusted.** They come from the bot's or project's own folder, are recognised by their
  bytes, and are served so that an SVG cannot run script in `dk-web`'s origin.

## Alternatives considered

- **Icons in the user configuration** (`[projects."<path>"]` in `config.toml`). Keeps personal choices out of a
  committed `docket.toml`, but splits a project's settings in two places and does nothing for bots.
- **Defaults computed in the page.** Simpler, but a second copy of the rules for every future client, and the CLI
  would show nothing.
- **Two letters for hyphenated names** (`acme-po` → `AP`). Tells prefixed names apart without settings, but reads
  worse at 13–15 px; `text` covers the clash.
- **A colour from a hashed hue** (`hsl(h, 45%, 45%)`). More variety, but uneven contrast; greens and yellows wash
  out. **Colours assigned so no two match**: adding a bot would recolour others, and icons must be stable.
- **Raster images only.** Safer by construction, but takes away the avatar a bot can write without an image tool.
- **Images from any path**, such as `~/Pictures`. Convenient, but nobody else can check it out, and `dk-web` would
  serve files from anywhere.
- **Images as `data:` URIs in the snapshot.** Would resend up to a megabyte per icon in every snapshot, up to ten
  times a second.
- **An icon per workspace.** Workspaces are short-lived and live under their project; their slug tells them apart.

## Design

### The settings (NORMATIVE)

`bot.toml` and `docket.toml` take an optional `[icon]` table, the same in both:

```toml
[icon]
color = "violet"        # a palette name, or "#rrggbb"
text  = "PO"            # one or two characters instead of the default
image = "avatar.png"    # a file in the bot's or project's folder, relative to it
```

- Every key is optional. An unknown key inside `[icon]` makes `docket.toml` unreadable, as any unknown setting does
  there, and is ignored in `bot.toml`, as unknown settings are there.
- `color` is one of the palette names below, or `#rrggbb` (hex digits in either case).
- `text` is one or two grapheme clusters, with no whitespace or control characters.
- `image` is a path relative to the folder. It is usable when it resolves, symlinks followed, to a regular file inside
  the folder, of at most 1 MiB (1,048,576 bytes), whose first bytes make it PNG, JPEG, GIF, WebP or SVG. The
  extension does not count. An SVG is a file whose text, after an optional byte order mark, whitespace, an XML
  declaration, comments and a `<!DOCTYPE …>`, starts with `<svg`.
- A value of the wrong type (`color = 3`) counts as a value that cannot be used, not as an unreadable file. So does an
  `icon` that is not a table: every part takes its default.

### The resolved icon (NORMATIVE)

`dk serve` resolves every bot's and project's icon from its settings and defaults:

```json
"icon": { "text": "P", "color": "#8560ac", "image": "9f2c41d07a3e5b18", "problem": null }
```

- `text`: the `text` setting when usable, else the default text of the name.
- `color`: the `color` setting as `#rrggbb` in lower case when usable, else the default colour of the name.
- `image`: a token of 16 lower-case hex digits when the image is usable, else `null`. The token changes when the
  resolved file's path, size, modification time or inode changes; working it out never reads the file. Whether the
  file is an image does need its bytes; `dk serve` remembers the answer per token, so a snapshot does not read an
  unchanged image again.
- `problem`: `null`, or one sentence per setting that was set but could not be used, joined by `; `, in the order
  color, text, image. A setting that
  cannot be used falls back on its own: a bad `color` keeps a good `text` and `image`.
- The name is the bot's name, or the project's name as the snapshot gives it. A bot whose `bot.toml` cannot be read,
  or that is in conflict, uses its folder's name and the defaults; a project whose folder is missing or whose
  `docket.toml` cannot be read uses its name and the defaults. Their `problem` is `null`; their state is shown as now.

**Default text.** The name is split into extended grapheme clusters, and the first one whose first character is a
letter or a digit is taken; when none is, the first cluster is. It is upper-cased when its upper case is a single
grapheme cluster, so an `é` written as `e` and a combining accent gives `É` too. Examples: `acme-po` → `A`, `7042-hotfix` → `7`, `.dotfiles` → `D`, `élan` → `É`, `ßeta` → `ß`,
`日本` → `日`, `🦀` → `🦀`. An empty name gives `?`.

**Default colour.** The 32-bit FNV-1a hash of the name's UTF-8 bytes, modulo 10, picks from this palette, in order:

| # | name | colour |
| --- | --- | --- |
| 0 | red | `#b05550` |
| 1 | orange | `#a95f23` |
| 2 | amber | `#996b00` |
| 3 | olive | `#777b0d` |
| 4 | green | `#3b8040` |
| 5 | teal | `#008478` |
| 6 | sky | `#007aa6` |
| 7 | blue | `#5171bb` |
| 8 | violet | `#8560ac` |
| 9 | pink | `#a7547e` |

**Problems**, with `<path>` the `image` setting as written and `<what>` `bot` or `project`:

| Case | `problem` |
| --- | --- |
| image missing | `icon image <path>: not found` |
| image unreadable | `icon image <path>: cannot be read: <error>` |
| absolute, `~`, or resolving outside the folder | `icon image <path> is outside the <what> folder` |
| a folder or other non-regular file | `icon image <path> is not a file` |
| over 1 MiB | `icon image <path> is larger than 1 MiB (<size> MiB)`, the size to one decimal |
| not a recognised type | `icon image <path> is not PNG, JPEG, GIF, WebP or SVG` |
| bad `color` | `icon color "<value>" is not a palette name or #rrggbb` |
| bad `text` | `icon text "<value>" must be one or two characters` |
| `image` not a string | `icon image <value> is not a path` |
| `icon` not a table | `icon is not a table` |

An image outside the folder is never opened, so its size or type is never reported.

### Where the resolved icon goes (NORMATIVE)

- The `watch` snapshot ([gui.md](gui.md)) gives each bot and each project an `icon`.
- A new core request `icon_show {space}`, with `space` `bot:<name>` or `project:<name|path>`, returns the resolved
  icon and the settings as written (`{"settings": {"color", "text", "image"}, "icon": …}`, a missing setting as
  `null`).
- A new core request `icon_read {space}` returns `{"mime", "data", "v"}` for a usable image: its content type
  (`image/png`, `image/jpeg`, `image/gif`, `image/webp` or `image/svg+xml`), its bytes in base64 and its token. It
  checks the image as the snapshot does when it reads it, and fails with the problem, or with `no icon image` when
  `image` is not set.
- A bot or project that cannot be found fails these requests as other requests on that space do.
- For a project whose `docket.toml` cannot be read, `icon_show` gives the defaults with every setting `null`, and
  `icon_set` fails with why it cannot be read.

### Setting the icon (NORMATIVE)

```
dk bot icon <name> [--json]
dk bot icon <name> [--color <c>] [--text <t>] [--image <file>] [--no-color] [--no-text] [--no-image]
dk project icon [<name|path>] [the same flags]      # without a name: the project found from the current directory
dk bot new … [--color <c>] [--text <t>] [--image <file>]
```

- Without flags, `dk bot icon` and `dk project icon` print the text, colour, image and any problem (`--json`: the
  `icon_show` result, also after flags set something). With flags they send `icon_set {space, color?, text?, image?, clear: [...]}`; `dk serve`
  applies it under the lock it holds for other changes to that space, and a new snapshot follows.
- A flag and its `--no-` form together fail: `--color and --no-color cannot be combined`.
- `icon_set` checks every given value as the resolved icon would, and refuses with that problem, changing no file,
  when any one cannot be used. Otherwise it writes all of them, keeping the file's comments and formatting, and
  removes the `--no-` keys; when `[icon]` is left empty, it is removed. When `icon` is not a table, it is refused
  with that problem.
- `--image <file>`, given relative to the caller's working directory: a file inside the folder is recorded as its path
  relative to the folder. "Inside" goes by the path as given, so a symlink in the folder is recorded as given, and is
  refused, not copied, when it leads outside. A file outside is checked, then copied to `<folder>/icon.<ext>`, with `<ext>` from its type
  (`png`, `jpg`, `gif`, `webp`, `svg`), and `icon.<ext>` is recorded. The copy is refused when `icon.<ext>` exists
  and is not the current image: `<folder>/icon.<ext> already exists`.
- When the copy was made and writing the file then fails, the copy is removed, and the command fails with the
  write's error; when the copy replaced the current image, that image is put back. A failed command changes no file.
- `--no-image` removes the setting and never deletes a file.
- `dk bot new` with these flags writes `[icon]` into the new `bot.toml`, after the same checks; a refused value makes
  no bot.
- Any caller may set any bot's or project's icon; how a bot picks one belongs in its role or a skill.

### The page

**NORMATIVE.** The icon is drawn from the resolved icon: `text` in white when white reaches 4.5:1 against
`color`, else in white or black, whichever contrasts more, on `color`, or the image (`object-fit: cover`) from `GET /api/icon`. Bots are round and projects are
rounded squares. Every icon has a faint inset border, so a colour close to the background still shows. When
`problem` is set, the icon has a small dot, and hovering the icon shows the problem. An image that fails to load
falls back to the text. A workspace has no icon of its own: where it or its sessions appear, they show their
project's icon.

Guidance on where icons appear:

| Place | Icon |
| --- | --- |
| Sidebar: bot and project rows | 18 px, before the name |
| Sidebar: workspace and session rows | none of their own; a bot's 13 px icon replaces the text `bot:<name>` for who created or started it |
| Tabs | 15 px: the bot's for its sessions and terminals; the project's for the project tab and its workspaces' |
| "Needs you" | 28 px on each entry: the bot's, or the project's for a workspace or project session |
| Chat header | 28 px |
| Bot and project tabs | 40 px in the heading, with the settings and any problem |

**NORMATIVE. A chat header.** Every chat has a header with the space's icon, where the chat is
(`<project> › <workspace> › <handle>`, `<project> › <handle>`, or `<bot> › <handle>`), and the session's state and
activity. The state moves here from the chat's footer.

**NORMATIVE. Quieter rows.** A sidebar row shows its action buttons (`Clear`, `Start`, `>_`, `+`, `✓`) only while it is
hovered, holds keyboard focus, or is the active row; hidden buttons stay reachable with Tab. `Clear` asks first: the first click turns it into
`Clear main session?` with `Yes` and `No`, and only `Yes` sends `bot_clear`; leaving the row or `No` puts it back.

Editing an icon from the page waits: the bot and project tabs show the settings and the command that sets them.

### The bridge and security (NORMATIVE)

- `GET /api/icon?space=<space>&v=<token>`: `dk-web` sends `icon_read` and answers with the bytes and its `mime` as the
  content type; with `Cache-Control: private, max-age=31536000, immutable` when `v` equals the token it returned, and
  `no-store` when not; and with `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox` and
  `X-Content-Type-Options: nosniff` always. When `icon_read` fails, it answers 404; when `dk serve` is not reachable,
  503.
- The route has the same cookie and `Host` checks as every other request.

### Failures

Covered in the sections above; in short:

| Case | What I see | What is left |
| --- | --- | --- |
| a setting cannot be used | default for that part, a dot, the problem on hover and in `dk … icon` | the file as it was |
| unknown key in `[icon]` | `docket.toml`: the project unreadable, as now; `bot.toml`: nothing | the file as it was |
| `icon_set` with a bad value | refused with the problem | no file changed |
| copy made, write fails | the write's error | the copy removed |
| the image changes or goes after a snapshot | the new image on the next snapshot; `/api/icon` gives 404 meanwhile and the page shows the text | nothing |
| a hand edit to `[icon]` | shown at the next snapshot, which comes with any session change, or on reload | nothing |

`dk serve` does not watch the files.

### How it is verified

Every NORMATIVE requirement gets a test, with the real `dk` and the fake agent as in spaces.md. The minimum:

- unit tests: default text for `acme-po`, `7042-hotfix`, `.dotfiles`, `élan`, `ßeta`, `日本`, an emoji and an empty
  name; fixed FNV-1a results for a few names, so a change to the hash fails; every palette colour against white text
  at 4.5:1 and against the dark background at 3:1
- each setting set and cleared with `dk bot icon` and `dk project icon`, comments in the file kept; `[icon]` removed
  when emptied; `dk bot new` with the flags
- every problem in the table, from a hand-edited file: the problem shown, the bot or project still `ok` or available;
  and from `icon_set`: refused, the file byte for byte unchanged
- an image symlink inside the folder accepted; one leading outside refused without the target being read
- copying an image in, refusing an existing `icon.<ext>`, and removing the copy when the write fails
- an unknown key in `[icon]`: the project unreadable, the bot `ok`
- the snapshot's `icon`, and its token changing when the image changes; `icon_read` returning the bytes and type
- a bot session running `dk bot icon` on its own bot
- `dk-web`: `/api/icon` without the cookie 401, with a wrong `Host` 403, for a problem 404, the headers and caching
- Playwright: icons in the sidebar, tabs, "Needs you" and the chat header; an image shown; a `dk bot icon --color`
  recolouring the page; a deleted image falling back to the text with the dot; row buttons hidden until hover or
  focus; `Clear` sending nothing until `Yes`

### Specs that change

Accepting this spec approves these changes, recorded in each spec's Changes section when it is built:

- [spaces.md](spaces.md): `bot.toml` takes `[icon]`; `dk bot icon`; `dk bot new`'s flags.
- [projects.md](projects.md): `docket.toml` takes `[icon]`; `dk project icon`.
- [gui.md](gui.md): the snapshot's `icon`; `icon_show`, `icon_set` and `icon_read`; `/api/icon` under the bridge and
  security; the chat header; quieter rows; the operations table.
- [files.md](../files.md): `icon.<ext>` in a bot's or project's folder.

### Not in this spec

- Editing an icon from the page, which needs an upload path.
- A light theme, unread marks, the waiting count in the browser tab title, collapsible sidebar groups, and replacing
  `alert()` with errors shown in place: later GUI revisions.
- Watching `bot.toml` and `docket.toml` for changes.

## Open questions

None.

## Changes

- 2026-12-22: implemented. One adaptation of the guidance: there is no bot tab (clicking a bot opens its main
  session), so a bot's settings are not listed in the page; the icon in a bot's chat header shows any problem and the
  command that sets it on hover. A row's buttons lie over the end of the row, so hidden ones take no room.
- 2026-12-22, revision 1, settled with me before building, from the builder's review: an SVG may have a doctype;
  the text is white whenever white reaches 4.5:1, so that every palette colour gets the same text; an `icon` that is
  not a table and an `image` that is not a string; the order of problems; the file type remembered per token; an
  accent written as a combining character; an unreadable `docket.toml`; symlinks given to `--image`; the current image
  put back when a write fails; `--json` with flags; which row buttons hide; the state moves to the chat header.
