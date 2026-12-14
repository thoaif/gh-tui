# Broken rules give way to the shipped ones, and the status stays an enum for now

`computed::Computed` works out the fields that rules decide, `status` first. The shipped
rules are `[field.status]` in `src/defaults.toml`. `Config::rules` builds the fields of a
repository into `RepoRules`, and `rules::rows` and `rules::issue_rows` ask them for each
row's status, so the TUI and `gh-tui list` use the config's rules without a change to how
they get their rows.

A `[field.KEY]` is worked out by rules when it has `rules` or `extra`, or when gh-tui ships
rules for its key, as 0008b planned. Its shape is checked as the config loads, and a mistake
there stops gh-tui, as in the rest of the config. What the rules say is checked when they
are worked out: a `when` that does not parse or names no field, a `then` that is not an
option, a `before` that no rule gives, a loop, and the limits below. A field whose rules
break there uses the shipped rules, or has no value when gh-tui ships none, and
`Computed::problems` says why: the TUI shows it in the error row, and `list` and `explain`
print it. `extra` rules attach to the shipped ones by an option's id, which a later version
can change. Stopping gh-tui then would punish a config that was right when it was written.
A field of your own whose rules break stays a field with no value, so a view that names it
still loads.

The rest of gh-tui reads the status as the `Status` and `IssueStatus` enums until 7c. So
for now:

- `[field.status]` takes only `rules` and `extra`. Options, a name or anything else are an
  error at load: a status the enums cannot hold has nowhere to go, and options of your own
  come with 7c. The shipped options match the enums' ids and names, which a test checks.
- Each rule's `then` must be a status of every kind its `when` can match, so one that gives
  a pull request status needs `is:pr`. And for each kind some rule must match every item,
  as `is:pr` does. Then every row gets a status its enum holds. `Query::passes_every` tells
  such a rule.
- The status is worked out as the rows are built, and kept on the row as today. The other
  fields worked out by rules are read through the registry like any field, and work out
  their value each time.

Rules read only what GitHub says about the item for now: not the records file (`notes`,
`note`, `was`, `changed`, `is:unread`, fields you set), not `@me`, and not a plugin's marks.
The rows are built before `list` reads the records file, an issue's row without the viewer,
and `list` runs no plugins. A status that read them would differ between `list` and the TUI,
or not change when you set a value until the next read of GitHub. 7c reads the status as a
field, with what the TUI knows, and 5A needs `addressed`, so this limit goes then. Rules
are worked out in a context with no viewer and an empty records file, so nothing reads them
by accident.

`[repo."OWNER/NAME".field.status]` replaces `[field.status]` whole in that repository, its
`extra` rules included, as 0008b has it for fields you set. Its own `extra` rules attach to
the rules it uses: its `rules`, or else the shipped ones.

An `extra` rule goes just before the first rule that gives its `before`. Several with the
same `before` keep the order the config writes them in. `before` is needed: an extra rule at
the end, after a rule that matches everything, could never match.

Each field is worked out after those its rules read. In a loop, every field whose rules come
from the config gives way, not one of them, since no choice between them is better. The
shipped rules read each other in no loop, so a loop always has a field of yours in it.

A field of your own worked out by rules is a select field. It takes `on`, `name`,
`description`, `options`, `rules` and `extra`, and not `type`, `until`, `min` or `max`: a
`then` that copies people and values set by hand come later (9c, 8b). `key` and `same_as`
are read and checked on any option, `same_as` naming another option and `key` from 1 to 9,
and nothing draws from them yet.

`gh-tui explain NUMBER` prints every rule, those after the one that matched and those for
the other kind of item too, so its numbers are the rules' places. It reads drafts and pull
requests into skipped branches as well, because the rules give them a status. It changes
nothing in the records file.

The cost: a broken rule does not stop gh-tui, so a mistake can go unnoticed if the error row
is missed. `list` prints it on every run.
