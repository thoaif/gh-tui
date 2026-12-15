# Views of units, and the part in focus

Work, My move and Reviewing are views of units of work, and they come first. List is gone,
so gh-tui opens on Work. A view's filter decides whether it lists units, and the keys that
act on one item act on one part of the selected unit.

## Which views list units

A view lists units when its filter can pass a unit and no pull request or issue, as
`is:unit` does (`Query::only_units`). A filter that names no kind, such as the Inbox's
`is:unread` or Mine's `involves:@me`, lists pull requests and issues as it did. A view never
mixes units with pull requests or issues, so the keys, the columns and the details each
deal with one sort of item. `layout = "stacks"` needs pull requests, so a filter of units
there is an error. `gh-tui list --view work`, or any filter of units only, lists units as
`list --units` does.

## Every open pull request reaches the views

The TUI keeps a row for every open pull request: drafts, and pull requests into
`skip_bases`, as `units::rows` gives them. Units need them. The default views that show pull
requests leave them out with the `-is:draft` and `-base:"NAME"` that gh-tui adds to their
filters, so they show what they did. This is the move into the views that ADR 0009 left for
this phase.

The costs: a view of your own now shows drafts unless its filter says `-is:draft`. Plugins
are asked about every open pull request. The inbox watches drafts too, so the first run of
this version finds the drafts new, and they come out unread once.

The fixture `rocket.json` gave a draft the number of an issue, #111, which GitHub never
does. With drafts in the rows, the two shared one inbox item, so the draft is #117 now and
closes #97.

## When units are read and grouped

Units are made of issues as well as pull requests, so when any view lists units, gh-tui
reads the issues at start, then the pull requests merged within `keep_done`, and the closed
issues that links name, as `list --units` does. The worker reads the merged ones after the
issues, on every read. No unit forms until the issues are read, and a view of units waits
for them, so a pull request never stands alone for a moment before its issue comes.

The TUI groups the units again after each read, after a change to the records file (a new
link), and before each frame. A merged pull request counts while it merged within
`keep_done` of now, so a Done unit leaves once that has passed, between reads too.

## The part in focus

The keys that act on one item, `n`, `a`, `o`, `y`, `p`, `e`, `R` and a plugin's, act on the
part of the selected unit in focus. `u`, and opening the details, read or mark every open part of
the unit together, as the plan says. A unit read in a view stays there until you leave it,
as a row read in the Inbox does (ADR 0009): reading it, or one of its parts, keeps its open
parts unread to the view's filter.

The parts that can be in focus are its open issues, its open pull requests and its pull
requests merged lately, in that order. A closed issue cannot: gh-tui has only its number
and title. On a merged pull request only `o` and `y` do anything.

The focus starts on the part where the next move is: of the parts that the matching rule
of `next` copies people from, as `pr.` in `pr.author`, the first that names one of the
people `next` gives, or else the first of them. Without such a rule, as for a new or a done
unit, it is the first part. `[` and `]` move it round the parts, open the details and scroll
them to that part. Each tab keeps the part it moved to until another item is selected.

The cost: in a unit with two open pull requests, `next` names the authors of both, so the
focus can start on the first while the unit took its stage from the second.

## The details of a unit

The panel shows the stages one to a line, the current one marked, and the rule that gave
it; then `Next`, with you as `you`, and the rule of `next` that gave it, with the field it
copies. The reason is the rule, as the status shows the rule that gave it, rather than a
sentence written for each stage. Then comes a section for each part: an issue and a pull
request each have a section renderer, the details of an issue or a pull request alone are
one section, and the unit stacks them under a heading that marks the one in focus.

The row of keys at the bottom is for the part in focus, after `[ ]`. With less room left,
the note comes before `o` and `y` there, since the key bar has those. `f` is not in it,
since the unit holds the fix.

## Other keys in a view of units

`m` adds `has:role`, the units you have a part in, since `involves` has no value on a unit.
`t`, `l`, `i` and `f` do nothing there, since a unit has no target branch, labels or fix of
its own. `[` and `]` are gh-tui's in every view, so a plugin that uses one loses it.

## Tests

The tests that read a table of pull requests, as most of `tests/ui.rs` and `tests/filter.rs`
do, use the List tab that Work replaced, written as a view of the config. They keep checking
what they checked, and the tests of the default views check Work and the other new tabs.
