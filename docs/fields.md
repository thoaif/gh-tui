# Fields

A field is one thing gh-tui knows about a pull request, an issue or a
[unit of work](#units-of-work): its author, its status, whether the author responded to a
request for changes, or a value of your own such as `effort`. Each has a key, a type and a value on each item. Columns, filters and views will
read them from this one list. So far `gh-tui set` writes the fields of your own, and
`gh-tui list --json` prints their values.

| Kind | Who sets the value | Examples |
|---|---|---|
| Fact | GitHub | `author`, `decision`, `requested`, `labels` |
| Signal | gh-tui, from the order of events on GitHub | `responded`, `last_word`, `latest_words` |
| Yours | You, or a script, with `gh-tui set` | `addressed`, `effort` |

`status` is worked out by fixed rules today. The [README](../README.md#statuses) gives them.

An empty list and empty text count as no value. A field on pull requests has no value on an
issue, and the other way round.

## Built-in fields

| Field | Type | On | Value |
|---|---|---|---|
| `number` | number | both | The number. GitHub numbers pull requests and issues from one sequence. |
| `title` | text | both | |
| `status` | select | both | The status, by id: `changes_requested`, `needs_reply` and so on. |
| `notes` | select | both | `noted`, or `stale` once the item has moved on since the note. |
| `note` | text | both | The note's text. |
| `author` | people | both | |
| `assignees` | people | both | Also `assignee`. |
| `labels` | tags | both | Also `label`. |
| `updated` | time | both | When it last changed on GitHub. |
| `base` | text | pull requests | The target branch. |
| `depends_on` | refs | pull requests | The open pull request whose branch this one is based on. |
| `reviewed_by` | people | pull requests | Everyone with a standing review: their latest that approved, asked for changes or commented. The author's own and `ignore_reviewers` do not count. |
| `comment_review` | people | pull requests | Those of `reviewed_by` whose standing review only commented. |
| `requested` | people | pull requests | Logins and teams whose review is requested and still open. |
| `decision` | select | pull requests | GitHub's review decision: `approved`, `changes_requested` or `review_required`. No value when GitHub gives none. |
| `responded` | yes/no | pull requests | Since the last request for changes, the author has pushed a commit and replied, in a comment or in a review thread. `no` when nobody asked for changes. |
| `changes_by` | people | pull requests | Who made the last request for changes. It stays after they approve. |
| `checks` | select | pull requests | `passing`, `failing` or `running`. |
| `plugin.NAME` | text | pull requests | The mark the plugin NAME shows. |
| `fixes` | refs | issues | The open pull requests that will close it. Also `fix`. |
| `comments` | number | issues | How many comments it has. |
| `quiet` | yes/no | issues | No comment or change for `quiet_days`. |
| `team_commented` | yes/no | issues | Someone on the team has commented. |
| `last_word` | select | issues | `team` or `outside`: who wrote the latest comment by a person. No value until a person comments. |
| `latest_words` | number | issues | How many words the latest comment has. No value when a bot wrote it or it has no text. |

The team is anyone GitHub calls an owner, member or collaborator of the repository. Bots
count for neither side. The issue fields read an issue's latest 30 comments.

With these, today's statuses can be written as rules over fields: for example Needs Reply is
`last_word:outside team_commented:yes`, and Author Responded is
`decision:changes_requested responded:yes`.

## Units of work

A unit is an issue with the pull requests that close it, or a pull request that closes no
issue (see the [README](../README.md#units-of-work)). It has a few fields of its own:

| Field | Type | Value |
|---|---|---|
| `number` | number | Its key: the number of the issue it is saved under, or of its pull request when it has no issue. |
| `kind` | select | `unit`. |
| `title` | text | The title of that issue, open or closed, or of its pull request. |
| `updated` | time | The latest change to one of its parts. A merged pull request changed when it merged. |
| `role` | tags | What you do in it: `implementer` when you are assigned to one of its issues or wrote one of its pull requests, `reviewer` when a review is asked of you on one of its pull requests or you have a review there that stands, and `reporter` when you opened one of its issues. |

Every other field is on its parts, and has no value on the unit itself. A field of your own
has none either, because a unit's key is the number of one of its parts. A prefix reaches
the parts:

| Prefix | Reaches |
|---|---|
| `issue.` | Its open issues. A closed issue has no fields. |
| `pr.` | Its open pull requests, drafts included. |
| `merged.` | Its pull requests merged within `keep_done`. GitHub gives only `number`, `title`, `author` and `base`, and `updated` is when it merged. A field of your own set while it was open keeps its value. |

- `pr.decision:approved` holds when one of its open pull requests is approved. Each
  condition is its own "one of": `pr.decision:approved pr.draft:no` can match two different
  pull requests.
- `all:pr.draft:no` holds when it has an open pull request and none is a draft. `all:` goes
  before one condition, commas included, on one kind of part: `all:pr.label:bug,ui` asks
  that each has `bug` or `ui`.
- `has:pr`, `no:issue` and `has:merged` ask whether it has such parts. `has:issue.assignees`
  asks whether one of its open issues has assignees.
- A pull request or an issue has no parts, so `pr.draft:no` never holds for one, and
  `-pr.draft:yes` always does.
- A unit is unread when one of its parts is. A plain word searches the unit's own fields
  and those of each of its parts.

## Fields of your own

`[field.KEY]` in the config defines a field whose value you set:

```toml
[field.addressed]
on = "pr"
description = "Does the answer deal with every point of the last request for changes?"
options = [
  { id = "yes",    color = "green" },
  { id = "partly", color = "yellow" },
  { id = "no",     color = "red" },
]
until = "change"

[field.effort]
on   = "issue"
type = "scale"
min  = 1
max  = 5

[field.area]
type = "tags"
options = ["ui", "cli", "docs"]
```

| Key | What it says |
|---|---|
| `on` | `"pr"` or `"issue"`. Without it, the field is on both. |
| `type` | `select`, `tags`, `scale`, `number`, `text` or `yes/no`. A field with `options` and no `type` is a select field. |
| `name` | The heading of its column. The default is the key, with a capital and spaces for `_`. |
| `description` | The question the field answers, for whoever sets it. |
| `options` | The values of a select field, or the tags a tags field allows. Each is an id such as `"partly"`, or a table with `id`, and `name` and `color` if you like. Without `options`, a tags field takes any tag. |
| `min`, `max` | The ends of a scale. |
| `until` | How long a value lasts, unless `gh-tui set --until` says otherwise. The default is `change`. See below. |

A key is lowercase letters, digits and `_`, starting with a letter, and cannot be the key of
a built-in field, nor `pr`, `issue`, `merged` or `all`, which filters read as the parts of a
unit. An option's id is lowercase letters, digits, `_` and `-`. gh-tui checks
each `[field.KEY]` when it reads the config, and a mistake is an error that names the table.

`[repo."OWNER/NAME".field.KEY]` defines a field for one repository. It takes the place of a
`[field.KEY]` with the same key there.

gh-tui ships one field of this kind, in [`src/defaults.toml`](../src/defaults.toml):

```toml
# Work on the issue has started.
[field.started]
on = "issue"
type = "yes/no"
until = "never"
```

A `[field.started]` of yours takes its place, whole.

| Type | `set` takes | Kept as |
|---|---|---|
| `select` | One of the option ids, in any case | The id: `"partly"` |
| `tags` | Tags separated by commas: `ui,docs` | A list: `["ui", "docs"]` |
| `scale` | A whole number from `min` to `max` | `3` |
| `number` | A whole number | `-2` |
| `text` | Any text | `"Waiting on the release"` |
| `yes/no` | `yes` or `no` | `true` or `false` |

## Setting a value

```
gh-tui list --json
gh-tui set 114 addressed=partly --basis TOKEN --by NAME --why "The deadline point has no reply"
gh-tui set 81 effort=3 --basis TOKEN
gh-tui set 81 area=ui,docs --basis TOKEN --until never
gh-tui set 114 addressed=
```

- `TOKEN` is the `basis` that `list --json` or `list --issues --json` printed for the item, as
  for `gh-tui note`. It names the state of the item when you read it.
- `KEY=` clears the value. It needs no basis.
- `--by` says who set it. The default is `$USER`. `--why` keeps a reason.
- `set` does not use the network, so it tells a pull request from an issue by the basis: a
  field `on = "pr"` refuses an issue's basis, and the other way round.
- A value that is not one of the options is an error that lists them. A key that names no
  field of yours is an error that lists the fields you can set. `status` cannot be set yet.
- A TUI that is open reads the new value within a few seconds, as it reads notes.

### How long a value lasts

`--until`, or the field's `until`, is kept with the value. Nothing ends a value yet: a later
version stops counting a value once its `until` has passed, and keeps it in the file.

| `until` | It lasts until |
|---|---|
| `change` (the default) | The item changes: a new push, review or comment by a person on a pull request, a new comment by a person on an issue |
| `push` | The pull request's head commit changes. Not on issues. |
| a date, such as `2027-01-15` | That day has passed |
| `never` | You clear it |

`rules`, until the rules would give something else, is for fields worked out by rules,
which `set` cannot set yet.

## In the records file

The values are kept in the records file, `~/.local/share/gh-tui/OWNER/NAME.json`, in a
`fields` map beside the notes:

```json
"fields": { "114": { "addressed": {
  "v": "partly", "by": "NAME", "at": "2026-12-14T10:00:00Z",
  "basis": "a1b2c3d.1765706400", "until": "change",
  "why": "The deadline point has no reply"
} } }
```

`v` is the value, `by` who set it, `at` when, `basis` the basis it was set on, `until` how
long it lasts, and `why` the reason, if one was given. `gh-tui list --json` prints each
item's map as `fields`.

A value that no longer fits its field, because you took an option out, narrowed a scale or
changed the type, stays in the file and reads as no value. It comes back if the field takes
it again.
