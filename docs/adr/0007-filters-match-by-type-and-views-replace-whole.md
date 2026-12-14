# Filters match by type, and a view replaces the default of its name whole

`filter::Query` looks up each field of a parsed filter in `fields::Registry`, and reads each
value for the field's type, before it sees an item. Every error, from a field that does not
exist to a value its type cannot take, so comes with its place in the query, and testing an
item cannot fail. The config is checked the same way when it loads: a view with an unknown
field or a broken filter stops gh-tui, rather than drawing an empty tab later.

Text matches a part of the value, ignoring case, except `base` and a plugin's mark, which
match whole. `t` picks one target branch and `skip_bases` names branches exactly, so a part
would let `base:main` take `maintenance`. Labels and logins match whole too, as GitHub's
`label:` and `author:` do. `Field::is_whole` says which text fields name one thing; a flag
on each field would change how every field is built while other work adds fields. A time
needs `<` or `>`, since `updated:7d` could mean less or more than 7 days. A number in quotes
is text, as ADR 0004 says of `"7d"`.

A plain word searches the title, the author, the number and the labels through those
fields, so it will search a kind of item that a later version adds. On pull requests it
reaches the labels, which `/` does not today. The number matches when `#12` contains the
word, as `/` does, so `10` finds #101.

`involves` holds the people `m` counts today, so that `involves:@me` passes what `m` shows:
on a pull request its author, the reviewers asked, those with a standing review and its
assignees, and on an issue its author, its assignees and whoever wrote one of its latest
comments.

A view in the config with the name of a default view replaces all of it, not key by key. To
change the columns of List you copy its filter too, but what a view does is written in one
place. `include_drafts` and `skip_bases` add `-is:draft` and `-base:"NAME"` to the default
views that can show pull requests, Inbox and Mine included, because no draft reaches the
rows today. They add nothing to a view you wrote, whose filter says what it means.

`drop` lists the columns in the order they drop on a narrow terminal, rather than marking
columns to drop first. The List table drops Author before Target, though Target shows to the
right of Author, so no mark read in column order gives today's order. How wide a column is,
and how much room the title keeps before one drops, belong to the table's column specs.

`tiles` takes one field or a list, so that Issues counts its statuses and Quiet, a yes/no
field, as its tiles do today. The tabs follow the order of `defaults.toml`, then of the
config, which needs the toml crate's `preserve_order` feature: without it a table's keys
come sorted. A plugin's field, `plugin.NAME`, passes the check, because the plugins load
after the config. `gh-tui list` runs no plugins, so its filters cannot read one.

`gh-tui list --filter` reads only the kinds of item its query can pass, which
`Query::can_match` works out from `is:pr` and `is:issue`, so `is:pr` costs no read of the
issues. A query that names `@me` reads the pull requests even for issues alone, because
only that read gives the viewer. A query that no item can pass, such as `is:pr is:issue`,
still reads the pull requests, so `list` prints none of them rather than nothing at all.
