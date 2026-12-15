# Values set by hand are weighed each time they are read

A field worked out by rules takes a value set by hand when its table has `manual`, as
`status` does: `manual = { until = "change" }`. `{ manual = true }` in its rules is where
the value goes. Rules before it win even over a value set by hand, and without it the value
wins over every rule. `computed::Field` keeps the place as `Manual::after`, the number of
rules before it, and not as a rule of its own, so the rules keep their numbers and code
that reads `Field::rules` reads only rules. A value set by hand is kept in the records file
like a value of your own, under the field's key.

How a value set by hand stands is worked out each time it is read, against the item as it
is then. `Field::hand` gives one of three:

- In force (`Live`): it wins over the rules after the step. When a rule before the step
  matches, that rule wins, and the value waits.
- Ended: its `until` has passed. It stops winning and stays in the file. `manual:stale`
  lists the items with one.
- Retired: the rules give it too. It tells nothing, so it is neither in force nor ended.

Reading a value never writes it back, so only `gh-tui set` changes one, and `list` and the
TUI cannot undo what it writes. An ended value stays until you clear it, and so does a
retired one. The cost: a retired value that has not ended wins again if the rules move
away from it. For `change` and `push` that takes a change GitHub makes without touching the
basis, such as a label or a review request.

`until` reads the same for every value, of your own or set by hand, through
`stored::ended`. `change` compares the item's basis now with the one the value was set on.
`push` compares the commit at the start of the basis, so a comment does not end it. A date
ends once that day has passed in your time zone. `rules` compares what the rules give now
with `rules_said`, and only a field worked out by rules takes it. gh-tui reads no basis for
a merged pull request, so there `change` and `push` cannot tell, and a value of yours lasts.

A value set by hand is an option that a rule able to match that kind of item gives, or
that no rule gives. `status=new` fits an issue and not a pull request, so a pull request
never gets an issue's status, and an option only you give, such as an `on_hold`, fits both.
A kept value that does not fit reads as nothing set.

`gh-tui set` on a field worked out by rules reads the item from GitHub, unlike a field of
your own. It needs what the rules give and the values they read, to keep as `rules_said`
and `seen`, and the basis the item has now. `--basis` is not needed there. When it is given
and the item has changed since, `set` stops: the value was decided on what the item was.
`set --filter QUERY` reads the items `list --filter QUERY` lists and sets each at its own
basis, and sets nothing when one of them cannot take the value. A value set by hand is
`assign`ed like a value of your own, through `stored::settable`, which makes a field that
takes one look like a select field of your own. `Field::set_by_hand` then adds `rules_said`
and `seen`, for the TUI to use too.

The status is a field read in context (0012), so a value set by hand shows wherever the
status does: the table, the tiles, the details, `list`, `status:` in a filter and the rules
of other fields, such as `stage` through `pr.status`. `set` marks the change it makes to an
item's watched fields read, as a change made in the TUI is, so the next read of GitHub does
not find it new. It leaves an item that was unread already as it was.

`manual` is a select field, `yes` or `stale`, on pull requests and issues. No rule can read
it, since whether a value set by hand is in force depends on the rules.

A rule of a field on units reads the unit's parts through a prefix, and what rules cannot
read stays out of reach that way too. `pr.was` reads `was` on each open pull request of the
unit, so it fails as `was` does, and so do `pr.plugin.NAME` and `pr.manual`.

`stage` reads `issue.started` and `pr.status`, which rules may read since 0012. A unit
keeps no values of its own, so `manual` and fields you set cannot be on units.

A unit takes its stage from its open pull requests when it has any. After the first rule,
the rules of `stage` read pull requests through `pr.`, which reaches only open ones, and
`has:merged` comes after `has:pr`. So a unit with one merged and one open pull request
takes the stage of the open one. Merged work counts only when no pull request is open:
with its issue still open the unit is `started`, and with nothing open it is `done`.

A field worked out by rules can give people: `type = "people"`, and each rule's `then`
names the people field it copies. With a prefix it copies from each part of that kind, each
person once. `stage` and `next` ship that way, with `is:unit` for the last rule of `stage`,
since the filter language reads `*` as a word. `stage` has an `addressed` option that no
rule gives until there is a Review Addressed status.

The cost of the copy: a unit with two open pull requests names the authors of both in
`next`, not only of the one whose stage the unit took.
