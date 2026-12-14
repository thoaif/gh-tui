# A column is a field key, sized by its key or its type

`table::Column::new` makes a column from a field of `fields::Registry` and nothing else.
The built-in fields that the List and Issues tabs show get the width they always had, by
key: Author fits its names from 6 to 14 columns, Reviewed by is 18 wide, Labels 14, and so
on. Any other field gets a width from its type, starting at the width of its heading, so a
view in a later phase can list any field, a custom one included, as a bare key. The key
also picks the few columns that draw in a way of their own: the title, the status, the
notes, the target, who reviewed, Requested, the age with the quiet clock, and plugin marks.
Fix is the type's own drawing for numbers of other items.

The two tabs agree on every column they share but two. The status is 17 columns wide on
pull requests and 11 on issues, because those are the longest names of each. Rather than
give it a width per tab, a select column is as wide as its longest option on the kinds of
the rows shown, which gives both numbers and keeps the column still while values change.
Assignees fits its names from 9 to 20 columns on issues, with you marked, but is 12 wide
and plain on pull requests, like Requested beside it. That is the one place where the List's
columns change a column away from what the key gives. A view built from keys alone draws
Assignees on pull requests the issue way. Phase 3 has to keep the List's override or let a
view set a column's width, to draw the List exactly as before.

A column that can drop has a rank and the room the title keeps beside it. Columns are
tried in rank order and each joins while the title keeps that room, as the tabs' own
column lists did. A single "drops first" flag would not reproduce their order: Target
joins before Author but shows after it, and the people need 40 columns of title where the
others need 24.

The unread dot is not a column. It sits in the gutter after the selection bar in every
table and in Stacks, and reads the records in `fields::Context` directly, since no field
holds read or unread yet.
