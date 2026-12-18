# The TUI starts on the lists it read last

gh-tui showed nothing until `gh` answered, even when it had just been closed (#48). Now the
worker keeps each list it reads in the cache: the open pull requests, the open issues, and
the pull requests merged lately with the issues their units name. When the TUI starts, it
shows the last lists at once, then reads GitHub as before and puts GitHub's rows in their
place. The selection stays when its item is still listed.

## Whose lists

The lists are kept in `~/.cache/gh-tui/snapshots/HOST/LOGIN/OWNER/NAME.json`, one file for
each repository and account. Only the owner can read the file or list the folders, since a
private repository's titles are in it.

The TUI has to know the account before it reads GitHub. It asks `gh config get -h HOST
user`, which reads gh's own config and uses no network; `HOST` is `GH_HOST`, or github.com.
It asks before it sets up the terminal, so Ctrl-C still stops a `gh` that hangs.
`gh auth status` was not used, because it asks GitHub. When a token in `GH_TOKEN`,
`GITHUB_TOKEN` or the Enterprise variables decides, only GitHub can say whose it is, so no
lists are read or kept. A file is used only when it names the same host, login, repository
and format version; anything else, or a file that cannot be read, is the usual first start.
A read whose viewer is not the login stops the lists being kept for the rest of the session.

The file holds the model's types as JSON. `VERSION` in `src/cache.rs` changes when they
change shape, and a test lists every key so that a change of shape cannot pass unseen.

## Rows from the cache change nothing

The records file's inbox can be newer than the cache: `gh-tui list` reads GitHub and marks
what changed, and keeps no lists. So rows from the cache are shown and nothing more:

- They are not observed: nothing becomes unread, and nothing is told as changed.
- Opening an item does not mark it read until its kind has been read from GitHub. Then what
  is open is read, on GitHub's row. `u` on a cached row holds while its details stay open.
- Plugins are not asked about them. `show` is about every open item, and a cached item can
  be closed by now.
- The issues wait until a view asks for issues, so that they are read as often as before.

A read can close the item whose note is being written. The note stays open, says the item
is no longer open, and can still be saved: dropping it would lose the text and send the next
keys to the list.

A read moves the selection when its item closed or no longer passes the view. Then the
details close, for pull requests, issues and units alike, rather than open on the row after
it: the user did not choose that row, and opening it would mark it read. The first read
after a start is the likeliest to do this, since the cached rows can be days old.

The title bar says how long ago the oldest list the tab shows was read, beside the spinner
while GitHub is read again. Lists can come from different reads when one of them fails.

The cost: plugin marks come with the first read; with a token in the environment, gh-tui
waits as it always did; the lists stay on disk after `gh auth logout` until the cache is
cleared; and the bottom row's first notice after a start tells changes against the cached
rows shown.
