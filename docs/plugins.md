# Writing a gh-tui plugin

A plugin is a program that gh-tui runs. It can:

- add keys that act on the selected pull request, or issue when it asks for issues,
- ask which of a list of items to use, in a searchable popup gh-tui draws, which can open
  at once and fill in as slower sources answer,
- draw one character in each pull request's row of a table, and in Stacks,
- supply [live fields](#live-fields) for views and rules,
- draw one row in each pull request's details, with up to 12 rows under it,
- add files to an item's page, one to a tab, beside its conversation and its details,
- keep a little JSON about each pull request, which gh-tui stores and hands back,
- do the same for issues, when it asks for them, and be sent a whole unit of work.

It can be written in any language. [`plugins/herdr`](../plugins/herdr) and
[`plugins/notes-dir`](../plugins/notes-dir) are complete examples.

## Install

A plugin is a folder in `~/.config/gh-tui/plugins/` that holds a `plugin.json`. gh-tui loads
each folder there when it starts, in the order of their names, and skips the ones whose
names start with a dot. A symlink to a folder works.

```
~/.config/gh-tui/plugins/herdr/
  plugin.json
  gh-tui-herdr
```

If a plugin fails to load, gh-tui skips it. Open the list to see why in red under the tabs.

## The manifest

```json
{
  "protocol": 1,
  "name": "herdr",
  "run": ["./gh-tui-herdr"],
  "heading": "⌂",
  "show_every": 5,
  "kinds": ["pr", "issue"],
  "keys": [{ "key": "h", "action": "go", "help": "Go to the item's herdr tab" }]
}
```

| Field | Meaning |
|---|---|
| `protocol` | Always `1`. A later gh-tui that changes the protocol refuses a plugin for another one, rather than misreading it. |
| `name` | Lowercase letters, digits, `-` and `_`. It names the plugin in the config, in the details and in the key bar, and it is where its data is kept. |
| `run` | The command. Parts that start with `./` or `../` are paths in the plugin's folder; a first part without a `/` is found on `PATH`. |
| `heading` | One character over the plugin's column in the list. The default is the first letter of the name. |
| `show_every` | Seconds between `show` calls, besides the ones gh-tui makes when something changes. Leave it out unless what you show changes without gh-tui knowing. |
| `fields` | The [live fields](#live-fields) the plugin supplies, by key. |
| `kinds` | The kinds of item it acts on: `pr`, `issue` or both. The default is `["pr"]`. See [Issues](#issues). |
| `whole_units` | `true` sends a key pressed on a unit of work every part of the unit. The default is `false`. See [Units of work](#units-of-work). |
| `preview` | An action, often one a key runs too, whose reply's files join an item's page when it opens. See [Files on an item's page](#files-on-an-items-page). |
| `keys` | Each key is one character and runs one action. `help` is its line in the `?` list. |

A key that gh-tui uses in a view where the plugin's keys work, or that an earlier plugin
has, is left out, with a message that names the view when only some views use it: `l` is
gh-tui's in views that show issues, and a number is a tile's in a view with that many
tiles. A later gh-tui can take a key for itself, as it took `u` to mark a pull request read
or unread, `v` and `s` for views and sorting, `[` and `]` for the parts of a unit of work,
and `e` and `R` to set a value by hand and make a rule from it: a plugin that had the key
loses it in the same way.

A plugin's keys work in each view that shows a kind of item it acts on. They act on the
selected item, and in a view of units of work, on the part in focus, or on the whole unit
for a plugin with `whole_units`. On an item of a kind it does not act on, the key bar says
so, and the plugin is not called. A view shows the plugins' columns where its `columns` has
`"plugin.*"`, as Work, My move and Reviewing do, and Waiting in
[`docs/examples/config.toml`](examples/config.toml). In a view of units,
`issue.plugin.NAME` and `pr.plugin.NAME` reach the marks of the parts in filters. Unknown
fields are an error, so that a misspelt one is not quietly ignored.

The config file can turn a plugin off, move its keys, and give it settings of its own:

```toml
[plugin.herdr]
enabled = false
keys = { go = "H" }

[plugin.herdr.settings]
review = { agent = "claude", skill = "rust-review" }
```

A plugin's settings come in each request it is sent, as `settings`, in JSON. A plugin with
none in the config is sent no `settings`. gh-tui does not read them: the plugin checks them,
and says what is wrong in its reply. A gh-tui from before settings refuses a config that
has them.

## How gh-tui runs it

gh-tui runs the command with the action as one more argument: `./gh-tui-herdr go`. It
writes a request as JSON to stdin, closes it, and reads a reply as JSON from stdout.

- The command runs in the folder gh-tui was started in, usually a checkout of the
  repository. `GH_TUI_PLUGIN_DIR` holds the plugin's own folder.
- It must exit with 0. Otherwise the key bar shows its exit status and the last line it
  wrote to stderr.
- It has 5 seconds. Then it is killed together with every process it started, which are in
  a process group of their own.
- Calls to one plugin are made one after another, never at the same time. Calls run in the
  background, so the interface does not wait for them. While a key's action runs, the key
  bar says `Asking NAME…`.

### Actions

- A key's action, such as `go`, about the selected item.
- The action a pick names, such as `create`, about the same items, with the item
  picked. See [Picks](#picks).
- The action of a pick's load, such as `workspaces`, with the source to load. See
  [Loading more items](#loading-more-items).
- `show`, about every open item of the kinds it acts on: when gh-tui starts, after each
  read of GitHub, when the plugin's data changes, and every `show_every` seconds. Several
  `show` calls that are waiting become one. A plugin cannot use `show` as a key's action.

### The request

```json
{
  "protocol": 1,
  "repo": "acme/rocket",
  "action": "go",
  "prs_fetched_at": "2026-12-07T16:25:00Z",
  "prs": [
    {
      "pr": {
        "number": 101,
        "title": "Parse launch windows from the schedule file",
        "url": "https://github.com/acme/rocket/pull/101",
        "author": "ann",
        "base": "main",
        "head": "feature/101",
        "head_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa65",
        "draft": false,
        "status": "Not Reviewed",
        "status_id": "not_reviewed",
        "updated_at": "2026-12-07T16:20:00Z",
        "closes": [12]
      },
      "data": { "tab": "w1:t3" }
    }
  ]
}
```

`head` is the branch name. `head_oid` is the full commit ID at its tip. Both come in every
request about a pull request.

`prs_fetched_at` is when gh-tui last read the open pull requests from GitHub, or `null`
until that read completes. Timer calls can repeat the same snapshot. A plugin that
compares snapshots across windows can ignore older ones. A status can still change
between GitHub reads, for example when you set it by hand.

`status` is the display name for a pull request or issue. Match `status_id` in rules
so they keep working when the name changes. Both are `null` when no rule gives a status.

`data` is what the plugin keeps about that pull request, or `null`. `settings`, which the
example leaves out, is the plugin's settings from the config. `closes` lists the
issues of this repository that its closing references name, open or closed. After a pick,
the request also has `picked`: the `value` of the item picked. For a load, it has `load`:
the `value` of the source. For a plugin with `whole_units`, a key's request, and the
requests of a pick that follows it, have `focus`: the number of the item the key acted on.

### Issues

A plugin whose `kinds` has `issue` is sent issues too, in a list of their own beside `prs`.
Its request always has `issues`, even when the list is empty. A plugin that acts on pull
requests only is never sent `issues`. A key on an issue sends that issue alone, with `prs` empty.

```json
{
  "protocol": 1,
  "repo": "acme/rocket",
  "action": "go",
  "prs_fetched_at": null,
  "prs": [],
  "issues": [
    {
      "issue": {
        "number": 12,
        "title": "Launch window parser drops leap seconds",
        "url": "https://github.com/acme/rocket/issues/12",
        "author": "bo",
        "labels": ["bug"],
        "assignees": ["ann"],
        "status": "Fix Open",
        "status_id": "fix_open",
        "updated_at": "2026-12-07T16:20:00Z",
        "closed_by": [101]
      },
      "data": null
    }
  ]
}
```

`closed_by` lists the open pull requests that will close the issue when they merge. With a
pull request's `closes`, it lets a plugin find the other parts of a unit of work, as the
herdr plugin does to offer one tab for an issue and the pull request that closes it.

GitHub numbers issues and pull requests from one sequence in each repository, so a number
names one item. The reply's `data` and `show`, and `gh-tui data`, take an issue's number as
they take a pull request's.

### Units of work

In Work, My move and Reviewing, an issue and the pull requests that will close it are one
line, a unit. A key there acts on the part in focus, which `[` and `]` move, and the request
has that part alone, as on any other line.

A plugin with `"whole_units": true` is sent every open part of the unit instead, of the
kinds it acts on: its issues in `issues`, then its pull requests in `prs`. `focus` names the
part in focus. A unit sends only open items.

```json
{ "protocol": 1, "repo": "acme/rocket", "action": "open",
  "focus": 114,
  "prs": [{ "pr": { "number": 114, "...": "..." }, "data": null }],
  "issues": [{ "issue": { "number": 93, "...": "..." }, "data": null }] }
```

A unit's line shows one mark of each plugin, chosen by gh-tui: the mark of the pull request
that gives the unit its stage, else of its issue, else of another of its pull requests. The
pull request that gives the stage is the one the matching rule of `stage` names in its
conditions on `pr.`, such as `pr.decision:approved`. The unit's details show each part's row
under that part.

### The reply

Every field may be left out, and so may the whole reply.

```json
{
  "message": "Went to herdr tab #101",
  "tone": "good",
  "data": { "101": { "tab": "w1:t3" }, "102": null },
  "show": {
    "101": { "mark": "»", "color": "yellow", "line": "agent working · ground › #101" }
  }
}
```

| Field | Meaning |
|---|---|
| `message` | Shown in the key bar for a few seconds. The message of a `show` reply is not shown. |
| `tone` | `good`, `info` (the default) or `bad`: the message's color. |
| `data` | By number of a pull request or an issue: JSON to keep in place of what was kept. `null` removes it. Items it leaves out keep their data. A `show` reply can have it too; gh-tui keeps it without asking for another `show`. |
| `show` | By number: what to draw. A `show` reply replaces everything the plugin drew; another reply changes only the items it names. |
| `pick` | A list to pick one item from. See [Picks](#picks). A `show` reply cannot have one. |
| `reader` | Files to read, one to a tab of the item's page. See [Files on an item's page](#files-on-an-items-page). A `show` reply cannot have one, nor can a reply with a `pick`. |
| `items` | Only in the reply to a load. See [Loading more items](#loading-more-items). |

What to draw for one item:

| Field | Meaning |
|---|---|
| `mark` | One character one cell wide, in the plugin's column. Any character will do: statuses have no glyphs, so a mark is never taken for one. |
| `fields` | The item's [live values](#live-fields), only in a reply to the `show` action. |
| `color` | The mark's color, by Catppuccin name, so that it suits both themes: `rosewater`, `pink`, `mauve`, `red`, `peach`, `yellow`, `green`, `teal`, `sky`, `blue`, `lavender`, `text`, `subtext` or `overlay`. The default is `text`. |
| `line` | The plugin's row in the details. It is cut to fit, and line breaks become spaces. |
| `rows` | Up to 12 rows under that one, each with a `text`, an optional `detail` drawn fainter at the right, and an optional `color`, one of the mark's. Each row is cut to fit. |

```json
{ "show": { "114": {
  "mark": "≡", "color": "subtext", "line": "4 files, newest 2 d ago",
  "rows": [
    { "text": "rust-review-74b430d", "detail": "2 d" },
    { "text": "fixes.patch", "detail": "3 d", "color": "overlay" } ] } } }
```

An item with no mark, no line and no rows has no row in the details. Colors do not
hold up for color-blind readers, so give each meaning its own mark, not only its own color.

A reply that breaks these rules is refused as a whole, and the key bar says why.

## Live fields

Say a test report gives the commit it tested, a result and a count. Declare the fields in
`plugin.json`. The plugin name supplies the prefix `plugin.tests.` in the config.

```json
{
  "protocol": 1, "name": "tests", "run": ["./report"], "show_every": 15,
  "fields": {
    "result":   { "type": "select", "options": ["failed", "passed", "running"] },
    "failures": { "type": "number", "name": "Failed" },
    "summary":  { "type": "text" }
  }
}
```

In `report`, compare the report's commit ID to `pr.head_oid`. Leave out the pull request
if they differ. For a matching report, the reply to `show` could be

```json
{ "show": { "101": { "fields": {
  "result": "failed", "failures": 12, "summary": "12 in the parser"
} } } }
```

This view puts the most failures first. The second view counts affected units, leaving
out those with no open pull request ready for review.

```toml
[view.failures]
filter = "is:pr plugin.tests.result:failed"
sort = "-plugin.tests.failures"
columns = ["number", "plugin.tests.failures", "plugin.tests.summary", "title"]
badge = "plugin.tests.failures:>=10"

[field.tests]
on = "unit"
options = ["broken"]
rules = [{ when = "pr.plugin.tests.result:failed pr.draft:no", then = "broken" }]

[view.triage]
filter = "is:unit tests:broken"
columns = ["refs", "title", "tests"]
tiles = "tests"
```

Keys use the same characters as plugin names. `name` gives the column heading. A
`select` takes one of the string IDs in its nonempty `options` list. A `number` takes a
signed 64-bit integer, `yes/no` a JSON boolean, `text` a string and `tags` a list of strings.
Use single-line text and tags without control characters. Empty text and empty lists count
as absent. Tiles take `select` and `yes/no` fields. `plugin.*` still expands to marks only.

Each successful `show`, including a timer refresh, replaces all the plugin's live values.
Omit an item or key to clear it. A key action can update a mark without changing the
fields. A failed call, an undeclared key or a value of the wrong type (including `null`)
leaves the last successful values in place. When gh-tui sees a new head it drops the old
report immediately and ignores late replies for that pull request. Issues work the same
way without the commit check. Use `issue.plugin.NAME.KEY` to read one from a unit.

Live fields stay in memory. A field that depends on one, even through other rules, cannot
be watched for unread changes or take values by hand. This includes `status`. Keep using
`data` for anything the plugin needs to save. `gh-tui list` runs no plugins and refuses
filters and sorts that need them, including those in `--view`. It ignores the TUI's column,
badge and tile settings. In `list --units`, a live stage or next move is blank.

## Picks

A reply can ask the person to pick one item from a list. gh-tui draws it in a popup that
works like fzf: a search bar at the top, and the items that match under it, best first.

- Typing filters. Each word typed must match, in order but not next to each other: `roc l`
  finds `rocket  lab`. A capital letter makes the search match case. Matched letters are
  marked.
- `↑` `↓`, `Ctrl+N` `Ctrl+P` or `Ctrl+J` `Ctrl+K` move; `Enter` or a click picks; `Esc`
  cancels. `Backspace`, `Ctrl+W` and `Ctrl+U` delete a letter, a word or everything.

```json
{
  "pick": {
    "title": "Workspace for #101",
    "action": "create",
    "items": [
      { "label": "ground", "detail": "local", "value": { "workspace": "w1" } }
    ],
    "load": [
      { "label": "lab", "action": "workspaces", "value": { "machine": "m1" } }
    ]
  }
}
```

| Field | Meaning |
|---|---|
| `title` | The popup's title. |
| `action` | The action gh-tui runs when an item is picked, about the same pull requests or issues as the call that asked. It cannot be `show`. |
| `items` | The items there are at once, in the order shown while nothing is typed. |
| `load` | Up to 20 sources of more items, slower to read. |

An item has a `label`, an optional `detail` and an optional `value`. The details line up
after the longest label, in a fainter gray. The `value` can be any JSON, and comes back as
`picked`: put in it what the action needs, so that the action does not have to work it out
again.

When nothing is picked, the plugin is not called again. The reply that asks can also have a
`message`, `data` and `show`, which gh-tui takes first. The reply to the action can ask for
another pick, so a plugin can ask several questions in a row.

### Loading more items

The popup opens at once with `items`. For each source in `load`, gh-tui runs its `action`
at the same time as the others, each in a process of its own beside the plugin's other
calls, with the source's `value` as `load` in the request. Until a source answers, the
bottom of the popup shows its `label` with a spinner.

A load's reply has `items` and nothing else:

```json
{ "items": [{ "label": "rocket", "detail": "lab", "value": { "workspace": "w2", "machine": "m1" } }] }
```

Its items join the list after the pick's own and those of the sources named before it,
whatever order the sources answer in. The selection stays on the item it was on. A load
that fails, takes too long or replies with anything else shows as `✗ label did not answer`.
Give a load a time limit of its own when it can hang: the herdr plugin gives each machine 2
seconds.

## Files on an item's page

`p` opens the page of a pull request, an issue or a unit of work: its conversation in the
first tab, its details beside it, and a tab for each file plugins keep for it. A plugin
gives files to the page in two ways:

- **`preview` in the manifest.** When a page opens, gh-tui sends that action the request a
  key of the plugin would send: the item, or with `whole_units` every open part of the unit
  it acts on, with the part of the open tab as `focus`. The call runs in the background,
  beside the plugin's other calls, with the same 5 seconds, and the page does not wait for
  it. Its `reader` adds tabs; its `message`, `data`, `show` and `pick` are left, since the
  page asked and not the person. A reply with no `reader` adds no tabs. A call that fails is
  told once a session, and the page works on without the plugin's files.
- **A key's reply.** A `reader` in the reply to a key or a pick opens the item's page on the
  first file of the item the key acted on, or of the part in focus. On the page, it puts its
  files in place of those the plugin gave before. A key of the plugin's `preview` action,
  pressed on the page, goes to the first file it gave for the item of the open tab without
  calling the plugin.

`gh-tui preview NUMBER`, also used by the herdr popup, runs only the `preview` action
and uses only its `reader.tabs`. It sends the single item even when it has closed or
merged. In that case `status` says how it ended, such as `Closed` or `Merged`. Keep this
action read-only. Like other plugin actions, it runs with your permissions.

```json
{ "reader": {
  "title": "Notes on #93 and #114",
  "tabs": [
    { "label": "triage", "number": 93,
      "path": "/home/you/notes/projects/acme/rocket/Issue-93/triage.md" },
    { "label": "rust-review-74b430d", "number": 114,
      "path": "/home/you/notes/projects/acme/rocket/PR-114/rust-review-74b430d.md" } ] } }
```

| Field | Meaning |
|---|---|
| `title` | Not shown: the page's header names the item. Kept for older plugins. |
| `tabs` | Up to 50 files, each with a `label` for its tab and an absolute `path`. |
| `tabs[].number` | The pull request or issue the file is kept for, which matters on a unit's page: each part's files follow its conversation. A file without one goes to the item the key acted on, or the part in focus. A file for an item that is not on the page is left out. |
| `open` | Not used: the page opens on its conversation, or for a key on the first file. |

Each plugin's files follow the item's conversation in the order the plugins load, and each
plugin's in the order it gives them. The files a plugin gives when a page is open stay until
the page is opened again.

The details beside the page mark a plugin's row whose `text` is the `label` of one of the
plugin's tabs for that item while that tab is open, and a click on the row opens the tab.
Under such rows, a last row says so. Use the file's name for both, as notes-dir does.

gh-tui reads a file when its tab first shows, and again when its modified time or size
changes, keeping its place. A path ending in `.md` is rendered as Markdown, as the
conversation is, with a picture it links to by a path read from beside the file. Any other
text shows as a code block coloured by its extension, or by its name when it has none, as a
`Makefile`. A file over 256 KB is shown without colours, and one over 1 MB shows its first
1 MB and says where it was cut. A file is text when its first 8 KB has no NUL byte and reads
as UTF-8. A file that is not text, or cannot be read, says so in its tab.

On a file's tab, `e` edits it in `$VISUAL` or `$EDITOR` (gh-tui hands the terminal to the
editor, and reads the file again when it exits), `y` copies its path, and `o` opens it with
the system's opener, unless the file could run as a program: a `.desktop` file or one
marked executable. See the [page shortcuts](guide.md#page-keys). A file does not join a page
while a note or a pick is open, and the key bar says so.

## Data from outside gh-tui

Data is kept beside the notes, in `~/.local/share/gh-tui/OWNER/NAME.json`. The `data`
command reads and writes it without the TUI, which is how a plugin's own commands, a
script or an agent can link things:

```
gh-tui data 101 --plugin herdr                          # print it
gh-tui data 101 --plugin herdr --set '{"tab": "w1:t3"}'
gh-tui data 101 --plugin herdr --clear
```

A TUI that is open notices within a few seconds and calls `show` again.

## Trust

A plugin runs as you, with everything you can reach. gh-tui loads only what is in your
plugins folder, and never fetches a plugin itself. Read a plugin before you install it.
