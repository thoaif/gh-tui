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

A read never writes the records file, so `list` and the TUI read it as they always have,
and only `gh-tui set` changes a value. An ended value stays until you clear it, and so does
a retired one. The cost: a retired value that has not ended wins again if the rules move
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

The rows are still built with no records file (0010), and the `status` field reads the
row. So the table, the details, the Inbox, `list`, `status:` in a filter and the rules of
other fields do not see a value set by hand until 7c reads the status as a field. `set`
leaves the Inbox alone for the same reason: marking the new status read would make the next
read of GitHub find it changed back. `explain` and `manual:` see it, because they work it
out with the records file.

`manual` is a select field, `yes` or `stale`, on pull requests and issues. No rule can read
it, since whether a value set by hand is in force depends on the rules.

A field on units is worked out where it is read, with the records file and the viewer, and
never as rows are built. So its rules may read what 0010 keeps from the status rules:
`stage` reads `issue.started`. A unit keeps no values of its own, so `manual` and fields you
set cannot be on units.

A field worked out by rules can give people: `type = "people"`, and each rule's `then`
names the people field it copies. With a prefix it copies from each part of that kind, each
person once. `stage` and `next` ship that way, with `is:unit` for the last rule of `stage`,
since the filter language reads `*` as a word. `stage` has an `addressed` option that no
rule gives until there is a Review Addressed status.

The cost of the copy: a unit with two open pull requests names the authors of both in
`next`, not only of the one whose stage the unit took.
