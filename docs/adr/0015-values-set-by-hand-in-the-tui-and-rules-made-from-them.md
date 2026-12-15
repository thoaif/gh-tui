# Values set by hand in the TUI, and rules made from them

`e` opens the values the selected item's fields can take in the picker that plugins, views
and the sort use. It lists them all in one popup, by field: the options of `status` that fit
the kind of item, with "Back to the rules", then the options of each field of yours, with
"No value". Typing narrows them, so `e` then `yes` sets `addressed`. A first pick of the field
and a second of its value would cost a key for every value set, and the status, the one set
most, would wait behind it. The popup starts on the status the item has now. In a unit of
work, `e` and `R` act on the part in focus, as the other keys for one item do (0014), and
the unit's row of keys has them for that part.

Only values that can be listed are there: options, yes or no, and a scale of up to 20 steps.
Text, numbers and tags take typing, which the picker's query already does for searching, so
`gh-tui set` sets them.

`Tab` changes how long the value lasts, for the field of the selected row: each field keeps
its own, from the value it has or from its `until`. It goes through `change`, `push` on a
pull request, `rules` on a field worked out by rules, and `never`. A date takes typing, so
`gh-tui set --until` sets one, and `Tab` keeps a date a value has among the choices. Under the
values, the line of ways and the sentence that says when the value ends always take three
lines, so the popup keeps its size as the selection moves.

Picking the value the rules give clears the value set by hand, as "Back to the rules" does.
Kept, it would be retired at once (0013) and tell nothing.

The TUI sets a value the way `gh-tui set` does: `stored::kept` and `stored::keep` moved out of
`main.rs` so both use them. The value keeps the item's basis now, `rules_said` and `seen`, and
a change it makes to a watched field is read at once unless the item was unread already.
`by` is the login gh-tui reads GitHub as.

The table marks a value set by hand with `✎` after the status, in the status column, and one
that has ended with a yellow `✎`, since it stays in the file until cleared. Stacks has no
mark: its status column has a fixed width. The details say who set it and how long ago,
until when, what the rules say, the reason, and that `R` makes a rule from it. Under the
status they show each value of a field of yours on the item, with who set it, when and why,
faint once it has ended.

`addressed` ships in `defaults.toml` as a field you set, and Review Addressed as a status with
key 5, so Reviewed moves to 6. Fix Open borrows the key of Reviewed, as an issue status does
of the pull request status for the same move, so it is 6 too. In the Issues view the tiles
still go 1 to 5, since a tile's number key is its place. The stage rule
`pr.status:review_addressed → addressed` goes after `approved` and before `reviewed`.

The shipped rules now read a field you can replace. A `[field.addressed]` of yours without
`yes` would break them, and with them every status. So when the shipped rules do not compile
against the repository's fields, they compile against gh-tui's own `addressed`, and the
error row says why. A value of yours that does not fit reads as no value there.

## Making a rule with `R`

The popup lists conditions that are true for the item, each checked against it: the kind of
item, which is always in the rule, the conditions of the rule that matched, ticked, and what
holds on the item of the fields the rules read, its checks, labels, author, target and draft,
and the fields you set. Fields that rules cannot read, the inbox, `manual` and plugins' marks,
are not offered. The kind cannot be unticked: which kinds of item an option is for comes from
the rules that give it (0012), so a rule without `is:pr` that gives Reviewed would make
Reviewed an issue's status too, with a tile in the Issues view.

The rule is written as an `extra` rule, so it keeps attaching to the shipped rules as they
change. `before` cannot name a rule, only the option one gives, and an extra rule goes before
the first rule that gives it, after the extra rules that go there already. So `before` is what
the first rule at or after the matched one that is not an extra rule gives. When the matched
rule is an extra rule itself, a rule made with `R` earlier say, the new one goes in the file
just ahead of it, and so lands just above it. Otherwise it can land above the matched rule,
as it does when the matched rule gives Changes Requested and so does the rule of
`addressed:partly,no` above it. The popup counts that in: it works out which open items would
change by placing the rule where the config will, and says which place it takes.

`toml_edit` adds the rule after the extra rules the file has for that field, in the form
they use, `[[field.KEY.extra]]` tables or an inline list, with a comment that names the item
and the change, and leaves the rest of the file as it was. When the repository's own table of
the field replaces `[field.KEY]`, the rule goes there, since the other would be ignored. gh-tui
then reads the config again and takes its rules and fields. The views stay as they are, so
the tab you are in does not move.

Saving clears the values set by hand that the new rule now gives. Left in the file they
would be retired, and would win again if the rule stopped matching before they ended. The
rule says what they said, so there is nothing left for them to say.

## `gh-tui rules suggest`

It learns only from `seen`, the values the rules read when a value was set by hand, as the
plan asks, so it can suggest conditions on those fields only. It groups the values set by
hand by kind of item, what the rules gave and what was set, and counts each condition that
`seen` makes true on the items of the group and on the others: the open items the rules give
the same now, with nothing set by hand. A condition that holds on at least half of the group
is listed, the most telling first. Values that have ended count too: they still say what you
decided when you set them.

The rule it builds starts from the rule that gave the value, the first rule giving it whose
conditions hold on the group's `seen`, and adds the best condition that held on all of them.
It goes before the first rule that gives the value, so for each rule in between that gives
something else, it asks that a condition of that rule which failed on the group fails:
`-responded:yes`. Which open items it would change is worked out on the items themselves. It
builds no rule when no open item has that value now, since nothing tells the group apart.

The costs: `e` cannot set text, numbers, tags or a date. A rule from `R` can sit higher than
the rule that matched, and the popup only says so by its place and its list of changes. A
value cleared by `R` does not come back if the rule is taken out again. `rules suggest`
cannot see what the rules do not read, such as the words of a comment, unless a rule reads
them.
