# Fields

A field is one thing gh-tui knows about a pull request, an issue or a
[unit of work](#units-of-work): its author, its status, whether the author responded to a
request for changes, or a value of your own such as `effort`. Each has a key, a type and a
value on each item. A view's columns, filter, sort and tiles read them from this one list,
so a view can show a field of your own as any other. `e` in the TUI and `gh-tui set` write
the fields of your own, and values set by hand over the rules of a field such as `status`.
`gh-tui list --json` prints their values.

| Kind | Who sets the value | Examples |
|---|---|---|
| Fact | GitHub | `author`, `decision`, `requested`, `labels` |
| Signal | gh-tui, from the order of events on GitHub | `responded`, `last_word`, `latest_words` |
| Worked out by rules | Rules over the other fields, gh-tui's or yours | `status`, `stage`, `next` |
| Yours | You, or a script, with `gh-tui set` | `addressed`, `effort` |

An empty list and empty text count as no value. A field on pull requests has no value on an
issue, and the other way round.

## Built-in fields

| Field | Type | On | Value |
|---|---|---|---|
| `number` | number | both | The number. GitHub numbers pull requests and issues from one sequence. |
| `title` | text | both | |
| `status` | select | both | The status, by id: `changes_requested`, `needs_reply` and so on. [Rules](#fields-worked-out-by-rules) work it out. |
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
| `plugin.NAME` | text | both | The mark the plugin NAME shows. |
| `plugin.NAME.KEY` | declared by NAME | both | A [live value](plugins.md#live-fields) from the last successful `show` for this head. |
| `fixes` | refs | issues | The open pull requests that will close it. Also `fix`. |
| `comments` | number | issues | How many comments it has. |
| `quiet` | yes/no | issues | No comment or change for `quiet_days`. |
| `team_commented` | yes/no | issues | Someone on the team has commented. |
| `last_word` | select | issues | `team` or `outside`: who wrote the latest comment by a person. No value until a person comments. |
| `latest_words` | number | issues | How many words the latest comment has. No value when a bot wrote it or it has no text. |
| `manual` | select | both | `yes` when a value set by hand is in force on one of its fields worked out by rules, and `stale` when none is and one has ended. See [Values set by hand](#values-set-by-hand). |

The team is anyone GitHub calls an owner, member or collaborator of the repository. Bots
count for neither side. The issue fields read an issue's latest 30 comments.

### Statuses

The first matching [rule](#fields-worked-out-by-rules) sets the status unless you
[override it](#values-set-by-hand). Press `Enter` on an item to see the matching rule
or run [`gh-tui explain NUMBER`](#why-an-item-has-its-status) to check every rule.

For pull requests, gh-tui detects when the author has pushed and replied. You decide
whether that resolves the review by setting [`addressed`](#addressed).

| Status | Rule | What it means |
|---|---|---|
| Review Addressed | `is:pr decision:changes_requested addressed:yes` | Addressed says yes: the answer deals with every point of the last request for changes. Nobody has reviewed it again yet. |
| Changes Requested | `is:pr decision:changes_requested addressed:partly,no` | A reviewer asked for changes. The author has not both pushed and replied since, or addressed says partly or no. |
| Author Responded | `is:pr decision:changes_requested responded:yes` | The author pushed and replied since the last request for changes. Nothing has said yet whether that deals with it. |
| Changes Requested | `is:pr decision:changes_requested` | A reviewer asked for changes. The author has not both pushed and replied since, or addressed says partly or no. |
| Review Requested | `is:pr has:requested` | A review is requested and still open. |
| Reviewed | `is:pr has:reviewed_by` | Reviewed, with no changes requested and no review open. |
| Not Reviewed | `is:pr` | Nobody has reviewed it and no review is requested. |

For issues, `fixes` comes from GitHub’s closing references. A mention alone doesn’t count.
The Quiet flag (`◷`) is independent of status. By default it appears after 30 days
without a change or comment.

| Issue status | Rule | What it means |
|---|---|---|
| Fix Open | `is:issue has:fixes` | An open pull request will close it when it merges. |
| Needs Reply | `is:issue last_word:outside team_commented:yes` | Someone outside the team commented after the team did. |
| Assigned | `is:issue has:assignees` | Someone is assigned, and no pull request will close it yet. |
| Answered | `is:issue team_commented:yes` | Someone on the team commented last, so the next move is the other side's. |
| New | `is:issue` | Nobody on the team has commented, and nobody is assigned. |

## Units of work

A unit can be a [local todo](guide.md#todos), an issue with the pull requests that
close it, or a pull request that closes no issue. These fields describe the unit.

| Field | Type | Value |
|---|---|---|
| `number` | number | The first issue’s number or its pull request’s number. A local todo has no GitHub number. |
| `kind` | select | `unit`. |
| `title` | text | The title of the issue, pull request or local todo. |
| `updated` | time | The latest change to one of its parts. For a local todo this is when it was added or marked done. A merged pull request changed when it merged. |
| `refs` | refs | The numbers of its parts: its issues, open then closed, then its pull requests, open then merged. Work's Issue ← PR column draws the first of each: `#93 ←#114 +1`. A standalone todo has no refs and shows its id, such as `T3`, in that column. |
| `role` | tags | What you do in it: `implementer` when you added a local todo, are assigned to one of its issues or wrote one of its pull requests, `reviewer` when a review is asked of you on one of its pull requests or you have a review there that stands, and `reporter` when you opened one of its issues. |
| `stage` | select | Where it is in the workflow: `todo`, `new`, `assigned`, `started`, `pr_open`, `reviewed`, `addressed`, `approved` or `done`. Rules work it out: see below. A column of it draws a pip for each stage up to this one: `▮▮▮▮▮▮▯▯▯ Reviewed`. |
| `next` | people | Whose move it is, from the stage: see below. |

Use a prefix to read a field on a part, including a field of your own on an issue or
pull request.

| Prefix | Reaches |
|---|---|
| `todo.` | The original todo. `todo.title` and `todo.note` are text. `todo.by` is a people field that accepts a login or `@me`. |
| `issue.` | Its open issues. A closed issue has no fields. |
| `pr.` | Its open pull requests, drafts included. |
| `merged.` | Its pull requests merged within `keep_done`. GitHub gives only `number`, `title`, `author` and `base`, and `updated` is when it merged. A field of your own set while it was open keeps its value. |

- `is:todo` matches open local todos, as does `stage:todo` with the shipped rules.
  `has:todo` includes completed todos still in Work and units with a linked todo.
  For example, `has:todo has:issue todo.by:@me` finds open issues that began as your todos.
  If you already have a field named `todo`, you can still use `todo:value`. The filters
  `is:todo` and `has:todo` now refer to the unit's todo.
  Only GitHub items can be unread.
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

### Stage and next

gh-tui ships the rules of `stage` and `next` in [`src/defaults.toml`](../src/defaults.toml).
The first rule that matches gives the stage:

| Stage | Rule |
|---|---|
| `done` | `has:merged no:pr no:issue`: something merged and nothing is left open. |
| `approved` | `pr.decision:approved` |
| `addressed` | `pr.status:review_addressed`: `addressed` says yes |
| `reviewed` | `pr.status:changes_requested,author_responded,reviewed` |
| `pr_open` | `has:pr pr.draft:no` |
| `started` | `has:pr` (a draft), `has:merged` (merged, with the issue still open), or `issue.started:yes`, set by hand with `gh-tui set 81 started=yes --basis TOKEN` |
| `assigned` | `has:issue.assignees` |
| `todo` | `is:todo` |
| `done` | `has:todo no:issue no:pr no:merged` after the open todos have matched. The unit stays for `keep_done`. |
| `new` | `is:unit`: any other. |

`pr.` reaches only open pull requests, so after the first rule the stage comes from those:
an issue with one merged and one open pull request takes the stage of the open one.

`next` copies a people field of the unit's parts:

| Stage | Next |
|---|---|
| `todo` | `todo.by` |
| `assigned`, `started` | `issue.assignees` |
| `pr_open` | `pr.requested`, or `pr.author` when no review is asked |
| `reviewed` | `pr.changes_by` when the author responded, else `pr.author` |
| `addressed` | `pr.changes_by` |
| `approved` | `pr.author` |

`next:@me` lists the units where the move is yours.

## Fields of your own

`[field.KEY]` in the config defines a field whose value you set:

```toml
[field.risk]
on = "pr"
description = "How much could this change break?"
options = [
  { id = "low",    color = "green" },
  { id = "medium", color = "yellow" },
  { id = "high",   color = "red" },
]
until = "push"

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
`[field.KEY]` with the same key there. A field of your own is on pull requests or issues,
not on units: a unit keeps no values of its own.

gh-tui ships two fields of this kind, in [`src/defaults.toml`](../src/defaults.toml):

```toml
# Whether the author's answer deals with the last request for changes.
[field.addressed]
on = "pr"
description = "Does the answer deal with every point of the last request for changes?"
options = [
  { id = "yes",    color = "green" },
  { id = "partly", color = "yellow" },
  { id = "no",     color = "red" },
]
until = "change"

# Work on the issue has started.
[field.started]
on = "issue"
type = "yes/no"
until = "never"
```

A `[field.addressed]` or `[field.started]` of yours takes its place, whole.

### Addressed

Whether the author's answer deals with a request for changes takes reading, so no rule
decides it. `addressed` is a field you set, and the first two status rules read it:

```toml
{ when = "is:pr decision:changes_requested addressed:yes",       then = "review_addressed" },
{ when = "is:pr decision:changes_requested addressed:partly,no", then = "changes_requested" },
```

- Until it is set, a pull request whose author pushed and replied stays Author Responded.
  `yes` makes it Review Addressed, and `partly` or `no` Changes Requested.
- It lasts until the next push, review or comment by a person, so a new push asks the
  question again.
- Set it with `e` on the pull request, or with `gh-tui set 114 addressed=partly --basis TOKEN`.
  Use the [basis from `gh-tui list --json`](#from-the-command-line).
  The details show it under the status, with who set it, when, and the reason.
- A unit whose pull request is Review Addressed is at the stage `addressed`, and the next
  move is whoever asked for changes.
- A `[field.addressed]` of yours that the shipped rules cannot read, one without `yes`, say,
  leaves them reading gh-tui's own, and the error row says so.

| Type | `set` takes | Kept as |
|---|---|---|
| `select` | One of the option ids, in any case | The id: `"partly"` |
| `tags` | Tags separated by commas: `ui,docs` | A list: `["ui", "docs"]` |
| `scale` | A whole number from `min` to `max` | `3` |
| `number` | A whole number | `-2` |
| `text` | Any text | `"Waiting on the release"` |
| `yes/no` | `yes` or `no` | `true` or `false` |

## Fields worked out by rules

A field worked out by rules has options and a list of rules. Each rule is a
[filter](guide.md#filters) and the option it gives, and the first rule that matches
gives the value. gh-tui ships the rules of `status` in
[`src/defaults.toml`](../src/defaults.toml):

```toml
[field.status]
options = [
  { id = "not_reviewed", name = "Not Reviewed", short = "Not reviewed",
    color = "overlay2", key = 1,
    meaning = "Nobody has reviewed it and no review is requested." },
  # …
  { id = "new", name = "New",
    color = "overlay2", key = 1, same_as = "not_reviewed",
    meaning = "Nobody on the team has commented, and nobody is assigned." },
  # …
]
rules = [
  { when = "is:pr decision:changes_requested addressed:yes",       then = "review_addressed" },
  { when = "is:pr decision:changes_requested addressed:partly,no", then = "changes_requested" },
  { when = "is:pr decision:changes_requested responded:yes",       then = "author_responded" },
  { when = "is:pr decision:changes_requested",                     then = "changes_requested" },
  { when = "is:pr has:requested",                                  then = "review_requested" },
  { when = "is:pr has:reviewed_by",                                then = "reviewed" },
  { when = "is:pr",                                                then = "not_reviewed" },
  # … and the same for issues, down to
  { when = "is:issue",                                             then = "new" },
]
```

An option has an `id`, and may have:

| Key | What it does |
|---|---|
| `name` | What the table, the tiles and the details print. The default is the id, with spaces for `_`. |
| `short` | A shorter name, for a tile or a column where the name does not fit. |
| `color` | A color of the theme's palette, which its name is printed in: `rosewater`, `pink`, `mauve`, `red`, `peach`, `yellow`, `green`, `teal`, `sky`, `sapphire`, `blue`, `lavender`, `text`, `subtext1`, `subtext0`, `overlay2`, `overlay1`, `overlay0`, `surface2`, `surface1`, `surface0`, `base`, `mantle` or `crust`. |
| `key` | The number key of its tile, from 1 to 9. The tiles go in the order of their keys. |
| `same_as` | The option whose tile it shares in a view of pull requests and issues, as an issue status shares the tile of the pull request status for the same move. |
| `meaning` | What it means, which the details print under its name. |

A view's tiles count the options that its rules can give the kinds of item it shows: a
view of pull requests has no tile for an option that only `is:issue` rules give.

The details of an item show its status, what it means, the rule that gave it, and what the
fields that rule reads hold:

```
Changes Requested
A reviewer asked for changes. The author has not both pushed and replied since, or
addressed says partly or no.
Rule 4: is:pr decision:changes_requested
decision is changes_requested
```

### Adding rules to the shipped ones

`extra` puts a rule of yours just before the first rule that gives the option `before`
names. You keep the shipped rules as they are, and get the changes a later version makes
to them.

```toml
# Failing checks keep a pull request in Changes Requested after the author responds.
[[field.status.extra]]
before = "author_responded"
when   = "is:pr decision:changes_requested responded:yes checks:failing"
then   = "changes_requested"
```

Extra rules with the same `before` keep the order you write them in.

### Replacing them

`rules` in `[field.status]` takes the place of the shipped rules, and its `extra` rules go
among yours. `[repo."OWNER/NAME".field.status]` does the same in one repository. There it
takes the place of `[field.status]` whole, the `extra` rules of `[field.status]` included,
as a field of your own for one repository does.

When no rule matches an item, it has no status: its cell stays empty, and `list --json`
gives `null`.

### Statuses of your own

`options` in `[field.status]` adds to the shipped options. An option with the id of a
shipped one changes only the keys it gives, so you keep the rest:

```toml
[field.status]
options = [
  { id = "blocked", name = "Blocked", color = "red", key = 7, meaning = "A label says it waits." },
  { id = "reviewed", color = "teal" },
]

[[field.status.extra]]
before = "review_requested"
when   = "is:pr label:blocked"
then   = "blocked"
```

`[field.status]` also takes `on`, `name` and `description`, as a field of your own does.

### Fields of your own

A `[field.KEY]` with `rules` is a field of your own that rules work out. It needs
`options`, and takes `on`, `name`, `description` and `manual` (see
[Values set by hand](#values-set-by-hand)), and `on = "unit"` too. Filters, columns and
tiles read it like any other field, and when no rule matches it has no value.

With `type = "people"` and no `options`, each rule's `then` names a people field, and the
field copies its value. On units, a prefix copies from each part of that kind, each person
once: `then = "pr.author"` gives the authors of the open pull requests.

```toml
# Who has the next move on a pull request or an issue.
[field.owner]
type = "people"
rules = [
  { when = "is:pr has:requested", then = "requested" },
  { when = "is:pr",               then = "author" },
  { when = "is:issue",            then = "assignees" },
]
```

```toml
# Whose move it is on a pull request.
[field.move]
on = "pr"
options = ["author", "reviewers"]
rules = [
  { when = "status:changes_requested",                 then = "author" },
  { when = "status:review_requested,author_responded", then = "reviewers" },
]
```

Rules can read any field, `status` and other fields worked out by rules included. gh-tui
works out each field after the fields its rules read. Rules that read each other, as when
an extra rule of `status` reads `move`, which reads `status`, are a loop, and an error.

Rules can read [live plugin fields](plugins.md#live-fields), including
`pr.plugin.tests.result` and `issue.plugin.tests.running` on a unit. A rule that reads one,
even through another field, runs only in the TUI. The config refuses such a field in
`[unread] fields` or with a `manual` setting, including `status`. Use a separate field for
what a plugin tells you.

Rules read the records file too: `notes`, `note` and the fields you set, so a value set
with `gh-tui set` can change a status, and `@me` is the login gh-tui is signed in as. Three
things they cannot read:

- The inbox: `was`, `changed` and `is:unread`. Whether an item is unread follows the values
  the rules give, so a rule that read it could change its own answer each time you read the
  item.
- A plugin's one-character mark. On a unit the stage can decide whose mark to show.
- `manual`, which says whether a value set by hand goes over the rules.

### When rules are broken

gh-tui checks the shape of each table as it reads the config, and a mistake there stops it,
as any other mistake in the config does. What the rules say is checked when gh-tui works
them out: a `when` that does not parse or reads what rules cannot, a `then` that is not one
of the options (or for a people field, not a people field), a `before` that no rule gives,
a `{ manual = true }` in a field with no `manual` setting or a second one, or a loop. Then
that field uses the shipped rules and options, or has no value if gh-tui ships none, and
the error row of the TUI says why, as do `gh-tui list` and `gh-tui explain`. This way an
extra rule that a new version's rules leave nothing to go before does not stop gh-tui.

### Why an item has its status

`gh-tui explain NUMBER` prints each rule in order, whether it matches, and the first
condition of each that fails, with what the fields it reads hold. `--field KEY` explains
another field worked out by rules.

```
$ gh-tui explain 105
Pull request #105: Rewrite the build in a new build system
status is Changes Requested, from rule 4.

    no   { manual = true }
         nothing is set by hand
 1  no   is:pr decision:changes_requested addressed:yes → review_addressed
         addressed:yes fails: addressed has no value
 2  no   is:pr decision:changes_requested addressed:partly,no → changes_requested
         addressed:partly,no fails: addressed has no value
 3  no   is:pr decision:changes_requested responded:yes → author_responded
         responded:yes fails: responded is no
 4  yes  is:pr decision:changes_requested → changes_requested
 5  no   is:pr has:requested → review_requested
         has:requested fails: requested has no value
 …
```

### Values set by hand

A field worked out by rules with a `manual` setting can be set by hand when the rules get it
wrong. `status` ships with one:

```toml
[field.status]
manual = { until = "change" }
rules = [
  { manual = true },
  { when = "is:pr decision:changes_requested addressed:yes", then = "review_addressed" },
  # …
]
```

- `{ manual = true }` is where a value set by hand goes among the rules. Rules before it win
  even over a value set by hand. Without it, a value set by hand wins over every rule.
- `until` in `manual` is how long a value set by hand lasts, unless `gh-tui set --until`
  says otherwise. The default is `change`. See
  [How long a value lasts](#how-long-a-value-lasts).
- A value set by hand is one of the options that a rule able to match that kind of item
  gives, or that no rule gives. So `status=new` fits an issue and not a pull request.
- A value whose `until` has passed has ended. It stops winning and stays in the records
  file, and `manual:stale` lists the items with one.
- A value the rules give too is retired: it tells nothing, so it does not count as set by
  hand. It stays in the file, and if the rules give something else again before it ends, it
  wins again.
- `manual:yes` lists the items with a value set by hand in force.

`gh-tui explain` shows it in its place among the rules:

```
$ gh-tui explain 105
Pull request #105: Rewrite the build in a new build system
status is Reviewed, set by hand. The rules give Changes Requested, from rule 4.

    yes  { manual = true } → reviewed
         set by NAME at 2026-12-14T10:00:00Z, until change
         why: The point about the cache was answered in the thread
 1  no   is:pr decision:changes_requested addressed:yes → review_addressed
 …
```

A status set by hand shows wherever the status does: the table, the tiles, the details,
`gh-tui list`, `status:` in a filter, and the rules of other fields that read `status`, such
as `stage`. The table marks it with `✎` after the status, and with a yellow `✎` one that has
ended. The details say who set it, when, until when, what the rules say and why:

```
Reviewed ✎
Reviewed, with no changes requested and no review open.
Set by hand by you 2 h ago, until the next push.
The rules say Changes Requested.
Why: The point about the cache was answered in the thread
R makes a rule from it.
Rule 4: is:pr decision:changes_requested
```

## Setting a value

### In the TUI

`e` on a pull request or an issue, or on the part in focus in a unit of work, opens the
values its fields can take in a popup: the options of `status` that fit that kind of item,
with "Back to the rules", then the options of each field of yours with options, `yes` and
`no`, or the steps of a scale, with "No value". The row it starts on is the status now, and
each row says which field it sets and which value the rules give. Type to narrow them.

- `Tab` changes how long the value lasts, and `Shift+Tab` goes back: any change, the next
  push on a pull request, until the rules change on a field worked out by rules, or never.
  The line under the values says when the value ends. A date is set with
  `gh-tui set --until`, and `Tab` keeps one a value has.
- `Enter` sets the value, as `gh-tui set` does, with the item's basis now and you as `by`.
- "Back to the rules" clears a value set by hand, and so does picking what the rules give.
- A text or number field, or tags, are set with `gh-tui set`.
- A change to the status you make this way is read at once.

### From the command line

```
gh-tui list --json
gh-tui set 114 addressed=partly --basis TOKEN --by NAME --why "The deadline point has no reply"
gh-tui set 81 effort=3 --basis TOKEN
gh-tui set 81 area=ui,docs --basis TOKEN --until never
gh-tui set 114 addressed=
gh-tui set 105 status=reviewed --why "The point about the cache was answered in the thread"
gh-tui set --filter "is:pr label:release" status=changes_requested --until 2027-01-15
gh-tui set --filter "manual:stale" status=
```

- `TOKEN` is the `basis` that `list --json` or `list --issues --json` printed for the item, as
  for `gh-tui note`. It names the state of the item when you read it.
- `KEY=` clears the value. It needs no basis.
- `--by` says who set it. The default is `$USER`. `--why` keeps a reason.
- On a field of your own, `set` does not use the network, so it tells a pull request from an
  issue by the basis: a field `on = "pr"` refuses an issue's basis, and the other way round.
- On a field worked out by rules, such as `status`, `set` reads the item from GitHub. It
  keeps the basis the item has now, what the rules give it (`rules_said`) and the values
  they read (`seen`). `--basis` is not needed there. When you give one and the item has
  changed since, `set` stops and says so. A change to the status that you make this way is
  read at once, as one made in the TUI is, unless the item was unread already.
- `--filter QUERY` sets or clears the value on each item that `gh-tui list --filter QUERY`
  lists, each at the basis it has now. It reads them from GitHub. When one of them cannot
  take the value, it sets none.
- A value that is not one of the options is an error that lists them. A key that names no
  field you can set is an error that lists the fields you can set.
- A TUI that is open reads the new value within a few seconds, as it reads notes.

### How long a value lasts

`--until`, or the field's `until`, is kept with the value. Once it has passed, the value
reads as no value, or for a value set by hand on a field worked out by rules, stops winning.
It stays in the file either way.

| `until` | It lasts until |
|---|---|
| `change` (the default) | The item changes: a new push, review or comment by a person on a pull request, a new comment by a person on an issue. The basis tells. |
| `push` | The pull request's head commit changes. Not on issues. |
| `rules` | The rules give something else than when you set it. Only on a field worked out by rules. |
| a date, such as `2027-01-15` | That day has passed, in your time zone |
| `never` | You clear it |

gh-tui reads no basis for a merged pull request, so there a value until `change` or `push`
lasts.

### From a script

A program can do the setting by hand: read the items as JSON, decide, and set the value with
who decided and why. `list --json` gives each item's `basis`, its `status`, the facts the
rules read and the values set already, under `fields`:

```
gh-tui list --json --filter "is:pr status:author_responded" > responded.json
# … read each pull request, and decide whether the answer deals with the request …
gh-tui set 114 addressed=partly --basis a1b2c3d.1765706400 --by review-script \
  --why "The point about the deadline has no reply"
```

- Pass the `basis` the JSON gave. If the item has changed since, a value until `change` ends
  at once on a field of your own, and on the status `set` stops and says so, so a decision
  made on an old state never sticks.
- `--by` names the program, so the details and `fields` say who decided, and `--why` keeps
  its reason, which the details print under the value.
- `gh-tui set --filter QUERY` sets one value on many items at once.
- An open TUI shows the value within a few seconds, and `addressed` changes the status
  there at once.

## From values set by hand to rules

When you keep setting the same value for the same reason, that is a rule you have not
written yet.

### Make a rule from an item

`R` on an item with a value set by hand, or on such a part in focus in a unit of work, opens
a popup with the conditions true for it: the kind of item, the conditions of the rule that
matched, ticked, then what the fields the rules read hold on it, its checks, labels, author
and target, and the values of your fields.
`Space` ticks or unticks one.

Under them it lists the open items the rule would change, split into those with a value set
by hand and the others, whose value the rule would decide for you. `Enter` adds the rule to
your config file as an `extra` rule just above the rule that matched, with a comment that
says where it came from, and leaves the rest of the file, its comments included, as it was:

```toml
# Made with R from #114 on 2026-12-08: you set Reviewed where the rules gave Author Responded.
[[field.status.extra]]
before = "author_responded"
when = "is:pr decision:changes_requested responded:yes checks:passing"
then = "reviewed"
```

When the rule that matched is an extra rule of yours, the new one goes in the file just ahead
of it, and so just above it. Otherwise `before` names what the rule that matched gives, so the
new rule goes before the first rule that gives it, which can be a rule above the one that
matched. The popup says which place it takes, and the list of changes counts that in. When `[repo."OWNER/NAME".field.status]`
replaces the status rules in the repository, the rule goes there. gh-tui reads the config
again, and clears the values set by hand that the new rule now gives.

### Suggest rules

`gh-tui rules suggest` looks for rules in what you set by hand on `status`.
`gh-tui rules suggest KEY` looks in another field worked out by rules that takes values set
by hand. Each value set by hand keeps what the fields its
rules read held when you set it, `seen`. For each change you made, from what the rules gave
to what you set, it lists the conditions on those fields that held on the items you changed,
with how many of the open items the rules give the same now they hold on. It builds a rule
from the condition that held on all of yours and on the fewest of the others, and says which
open items it would change now. It applies none of them.

```
$ gh-tui rules suggest
1 value of status set by hand. These rules are only suggestions: gh-tui applies none of them.

Changes Requested → Reviewed, on 1 pull request: #105
  Rule 4 gave Changes Requested: is:pr decision:changes_requested
  Condition                      yours    others
  no:requested                  1 of 1    0 of 1
  decision:changes_requested    1 of 1    1 of 1
  …
  A rule to try. It would change 1 open pull request now: #105

    [[field.status.extra]]
    before = "changes_requested"
    when = 'is:pr decision:changes_requested no:requested -responded:yes'
    then = "reviewed"
```

The rule goes before the first rule that gives what the rules gave, so it asks that the
rules between fail, as `-responded:yes` does here. When nothing tells your items apart from
the others, it says so: the reason takes reading, and a field of your own that rules read, as
`addressed` is, says it better than a rule.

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
long it lasts, and `why` the reason, if one was given. A value set by hand on a field worked
out by rules also keeps `rules_said`, what the rules gave then, and `seen`, the values they
read, with `null` for no value, such as
`"seen": { "decision": "changes_requested", "requested": null, "responded": false }`.
`gh-tui rules suggest` reads them. `gh-tui list --json` prints each item's map as
`fields`.

A value that no longer fits its field, because you took an option out, narrowed a scale or
changed the type, stays in the file and reads as no value. It comes back if the field takes
it again.
