# Writing a gh-tui plugin

A plugin is a program that gh-tui runs. It can:

- add keys that act on the selected pull request,
- ask which of a list of items to use, in a searchable popup gh-tui draws, which can open
  at once and fill in as slower sources answer,
- draw one character in each pull request's row of a table, and in Stacks,
- draw one row in each pull request's details,
- keep a little JSON about each pull request, which gh-tui stores and hands back.

It can be written in any language. [`plugins/herdr`](../plugins/herdr) is a complete one in
bash.

## Install

A plugin is a folder in `~/.config/gh-tui/plugins/` that holds a `plugin.json`. gh-tui loads
each folder there when it starts, in the order of their names, and skips the ones whose
names start with a dot. A symlink to a folder works.

```
~/.config/gh-tui/plugins/herdr/
  plugin.json
  gh-tui-herdr
```

A plugin that cannot be loaded is left out, and why is shown in red under the tabs.

## The manifest

```json
{
  "protocol": 1,
  "name": "herdr",
  "run": ["./gh-tui-herdr"],
  "heading": "⌂",
  "show_every": 5,
  "keys": [{ "key": "h", "action": "go", "help": "Go to the pull request's herdr tab" }]
}
```

| Field | Meaning |
|---|---|
| `protocol` | Always `1`. A later gh-tui that changes the protocol refuses a plugin for another one, rather than misreading it. |
| `name` | Lowercase letters, digits, `-` and `_`. It names the plugin in the config, in the details and in the key bar, and it is where its data is kept. |
| `run` | The command. Parts that start with `./` or `../` are paths in the plugin's folder; a first part without a `/` is found on `PATH`. |
| `heading` | One character over the plugin's column in the list. The default is the first letter of the name. |
| `show_every` | Seconds between `show` calls, besides the ones gh-tui makes when something changes. Leave it out unless what you show changes without gh-tui knowing. |
| `keys` | Each key is one character and runs one action. `help` is its line in the `?` list. |

A key that gh-tui uses in a view of pull requests, or that an earlier plugin has, is left
out, with a message. A later gh-tui can take a key for itself, as it took `u` to mark a pull
request read or unread, `v` and `s` for views and sorting, `[` and `]` for the parts of a
unit of work, and `e` and `R` to set a value by hand and make a rule from it: a plugin that
had the key loses it in the same way. Plugins act on pull requests, so their keys and columns
are not in a view of issues only. In a view of units of work, their keys act on the pull
request in focus, and a unit has no mark of theirs. A view shows the plugins' columns where
its `columns` has `"plugin.*"`, as Waiting does in
[`docs/examples/config.toml`](examples/config.toml). Unknown fields are an error, so that a
misspelt one is not quietly ignored.

The config file can turn a plugin off or move its keys:

```toml
[plugin.herdr]
enabled = false
keys = { go = "H" }
```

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

- A key's action, such as `go`, about the selected pull request.
- The action a pick names, such as `create`, about the same pull requests, with the item
  picked. See [Picks](#picks).
- The action of a pick's load, such as `workspaces`, with the source to load. See
  [Loading more items](#loading-more-items).
- `show`, about every open pull request: when gh-tui starts, after each read of GitHub,
  when the plugin's data changes, and every `show_every` seconds. Several `show` calls that
  are waiting become one. A plugin cannot use `show` as a key's action.

### The request

```json
{
  "protocol": 1,
  "repo": "acme/rocket",
  "action": "go",
  "prs": [
    {
      "pr": {
        "number": 101,
        "title": "Parse launch windows from the schedule file",
        "url": "https://github.com/acme/rocket/pull/101",
        "author": "ann",
        "base": "main",
        "head": "feature/101",
        "draft": false,
        "status": "Not Reviewed",
        "updated_at": "2026-12-07T16:20:00Z"
      },
      "data": { "tab": "w1:t3" }
    }
  ]
}
```

`data` is what the plugin keeps about that pull request, or `null`. `status` is the name of
its status, such as `Not Reviewed`, or `null` when no rule gives it one. After a pick, the request also has `picked`: the `value` of the item
picked. For a load, it has `load`: the `value` of the source.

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
| `data` | By pull request number: JSON to keep in place of what was kept. `null` removes it. Pull requests it leaves out keep their data. |
| `show` | By pull request number: what to draw. A `show` reply replaces everything the plugin drew; another reply changes only the pull requests it names. |
| `pick` | A list to pick one item from. See [Picks](#picks). A `show` reply cannot have one. |
| `items` | Only in the reply to a load. See [Loading more items](#loading-more-items). |

What to draw for one pull request:

| Field | Meaning |
|---|---|
| `mark` | One character one cell wide, in the plugin's column. Any character will do: statuses have no glyphs, so a mark is never taken for one. |
| `color` | The mark's color, by Catppuccin name, so that it suits both themes: `rosewater`, `pink`, `mauve`, `red`, `peach`, `yellow`, `green`, `teal`, `sky`, `blue`, `lavender`, `text`, `subtext` or `overlay`. The default is `text`. |
| `line` | The plugin's row in the details. It is cut to fit, and line breaks become spaces. |

A pull request with neither a mark nor a line has no row in the details. Colors do not
hold up for color-blind readers, so give each meaning its own mark, not only its own color.

A reply that breaks these rules is refused as a whole, and the key bar says why.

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
| `action` | The action gh-tui runs when an item is picked, about the same pull requests as the call that asked. It cannot be `show`. |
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
