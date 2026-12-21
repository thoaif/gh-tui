# A preview alone writes nothing, and says how its item ended

`gh-tui preview NUMBER` shows one pull request or issue in the preview, without the list, so
that a herdr key can show the item a tab is named after in a popup (#39). Two things work
differently from the preview in the TUI.

It writes nothing. Opening it does not read the item (ADR 0003), and `n` and `u` do
nothing, because the popup is a glance from a tab, often while the TUI is open on the same
records file, and the inbox should say what changed until you read it there. gh-tui reads
no list, so it does not observe either: observing one item would take every other item out
of the inbox. Since #61 the page asks plugins for files (ADR 0020) and ignores any data
they return for the records file.

It reads the item by its number, so the item can be closed or merged. Where the status
goes, a closed or merged item shows how it ended, as GitHub names and colours it: `Merged`,
`Closed`, `Closed as not planned` or `Closed as duplicate`. The rules are written for open
items (ADR 0012), and their status means nothing for one that ended. An open item asks the
status field as the TUI does, with the item alone in the context, so a rule that reads other
items could give it another status than the list does; the shipped rules read only the
item and the records file.

The cost: a preview alone never clears an unread dot, and a closed item's header leaves out
the issues it closes and the pull request that will close it.
