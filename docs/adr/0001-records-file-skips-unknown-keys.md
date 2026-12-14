# The records file skips keys it does not know

The config and plugin manifests use serde's `deny_unknown_fields`, but `Records` and `Record`
in `src/records.rs` do not: a records file outlives the binary that wrote it. Dropping
verdicts left files with a `verdict` key on each record, and later versions add keys of
their own. Refusing such a file would lock you out of your notes, so gh-tui loads it and
leaves the unknown keys out the next time it writes the file. The cost is that an older
gh-tui running beside a newer one, such as an old `note` command next to a new TUI, drops
the newer keys when it writes. The test
`a_key_this_version_does_not_know_loads_and_is_dropped_on_write` keeps this behaviour.

The `inbox` map is such a key. An older gh-tui drops it, and the next read starts it again
with everything read, so only what was unread is lost. Its `seen` and `was` hold JSON
values by field name, so a file in which a later version keeps more fields still loads.
