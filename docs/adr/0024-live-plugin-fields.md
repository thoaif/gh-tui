# Plugin fields live only in the open TUI

The TUI and `gh-tui list` share the last values seen for unread tracking and the
values set by hand. Only the TUI runs plugins. If a watched field depended on a
test report, the two commands could take turns recording different answers for
the same pull request (#54).

The manifest supplies the types. A successful `show` replaces the plugin's values
in memory, alongside its marks. A failed refresh leaves the previous report on
screen. A push clears it immediately. Each queued call carries the heads it saw,
so a late reply can still update the other items.

The rule compiler follows dependencies before falling back to shipped rules.
That keeps a missing plugin from changing which fields are safe to watch or set
by hand. The CLI refuses a filter or sort that needs a live value. Caching a
report for the CLI would also require deciding when an old result expires, even
when the commit stays the same.
