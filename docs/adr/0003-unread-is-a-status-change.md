# An item is unread when its status changes

The records file keeps an `inbox` map: for each open pull request and issue, the status
gh-tui last saw, when you read the item, and its status as you last read it. After each
read of GitHub, `Records::observe` compares each status with the one in the map. A
different status, or an item not seen before, sets `read` to `null`, and that is all
unread means. No clock is compared, so a status that changes and changes back before you
look stays unread.

Each item has a `kind`, because pull requests are read when gh-tui starts and issues only
once the Issues tab opens. A read of one kind never drops the other kind's items. The first
read of a kind, with no item of it in the map yet, reads everything, so neither the first
run nor the first visit to the Issues tab starts with everything unread.

`gh-tui list` runs the same comparison and writes the map, so a script sees what the TUI
sees and `gh-tui mark` works without the network. Since `list` may move the map on first,
the TUI's bottom-row notice compares each status with the one its own list last showed, and
with the map only for an item the list did not show. A change that `list` saw first is
still told.

Opening the details or the preview reads the item once each time they open on it, not on
every event while they stay open, so `u` on an open item sticks. A status you set in
gh-tui, by assigning yourself to an issue, is read at once, since you made the change.

The costs: `gh-tui list` now writes the records file, though only when something changed.
A change that changes back is unread although nothing differs. A comment or a commit that
leaves the status as it was does not make an item unread.
