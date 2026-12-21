# The status is a field, worked out where it is read

`rules::Row` and `rules::IssueRow` no longer hold a status. They hold what GitHub says and
the signals worked out from it. The status is the field `status` that the rules of
`[field.status]` work out, and everything that shows it asks that field with a
`fields::Context`: the table, the tiles, Stacks, the details, the preview, the bottom row,
the inbox, `list --json`, `explain` and the plugins. A row is built before its status, so
before this it held a made-up status until the rules ran (#24). Now there is nothing to
make up.

The context is the real one: the records file, the login gh-tui is signed in as, and in the
TUI the plugins' marks. `list` and `explain` load the records file before they work out a
status. When a rule names `@me`, `list --issues` gets the login with the issues (#27)
and leaves the pull request inbox alone. This lifts the limit of ADR 0010. Rules now read `notes`,
`note`, the fields you set and `@me`. Two limits stay:

- The inbox: `was`, `changed` and `is:unread`. Whether an item is unread follows the values
  the rules give, so a rule that read it could change its answer each time you read the
  item.
- A plugin's marks. `list` runs no plugins, so it and the TUI would give different
  statuses and mark each other's items unread on every read.

`Registry::new` holds the status that the shipped rules work out, so every registry has
one. `Registry::with_computed` puts a repository's field in place of a field that rules work
out with the same key, and gives `was` the options of the status it gets. The rules are
compiled against `Registry::builtin`, which has no field worked out by rules, since the
shipped rules cannot be compiled against themselves.

An option has a `name`, a `short` name, a `color`, a `key`, `same_as` and a `meaning`, and
the TUI draws from all of them. The meaning text that `Status::meaning` held is on the
option now. `options` in `[field.status]` adds to the shipped options, and an option with
the id of a shipped one changes only the keys it gives. Replacing them whole would leave a
config without the options a later version ships, and that version's rules would then be
broken for it. `[field.status]` also takes `on`, `name` and `description`, as a field of
your own does.

The rules no longer have to give every item a status. When none matches, the item has
none: the cell stays empty, and the JSON and the plugins get `null`. A merged pull request
has no value of a field that rules work out, as ADR 0011 has it for the status: GitHub gives
few of its facts, so `is:pr` alone would call it Not Reviewed. Which kinds of item an
option is for comes from the rules: an option is on pull requests when a rule that gives it
can match one. The tiles of a view count the options its kinds can have, in the order of
their keys, and in a view of both kinds an option shares the tile of the option it names in
`same_as`. A tile's number key is still its place, which is its `key` when the keys run
from 1 without a gap, as the shipped ones do.

The details show the option's name and meaning, then the rule that gave it and what each
field that rule reads holds, such as `decision is changes_requested`. This replaces the
sentences that `evidence` and `issue_evidence` wrote for each status, which only fit the
shipped rules. One stays, as a fact about the pull request rather than its status: who
asked for changes and when, and whether the author has pushed and replied since, while
GitHub's review decision asks for changes.

`[unread] fields` names the fields whose change makes an item unread, `["status"]` by
default. The inbox keeps each one's value as JSON in `seen`, with `null` for no value, and
compares them one by one. A field added to the list starts as read, as a new kind did in ADR
0003, and one taken out leaves `seen`. `was` still reads the status from `was`. `was`,
`changed` and a plugin's field cannot be in the list, for the reasons above. The bottom row
names a field other than the status before its values.

The inbox still moves only when gh-tui reads GitHub. A value you set with `gh-tui set` that
changes a status shows in an open TUI at once, and counts as a change at the next read,
whether `list` or the TUI makes it.

`defaults.toml` writes each option over three lines, which TOML 1.1 allows in an inline
table and the `toml` crate reads. Tools that know only TOML 1.0 do not.

The costs: the status is worked out each time it is drawn or counted, not once per read of
GitHub. At the hundreds of items gh-tui shows, that is well under a frame. Code can no
longer read `row.status`, and has to ask the field with a context.
