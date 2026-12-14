# A unit is an item, and a filter reaches its parts by a prefix

`fields::Item::Unit` holds a `units::Parts`: a unit with the rows of its open issues, the
rows of its open pull requests, drafts included, and its merged pull requests.
`units::rows` gives a row for every open pull request by calling `rules::rows` with
`include_drafts` on and no `skip_bases`, so the tabs keep the rows they had.

`pr.draft` is a key with a dot, which the parser took already. The evaluator splits it into
the kind of part and the field, and looks the field up as it looks up any other, so an
unknown field after a prefix is an error under that field's name. This keeps to ADR 0004.
`all:` is the one change to the parser, because it goes before a whole condition, commas
included, which only the parser sees: `all:pr.label:bug,ui` asks that each pull request has
`bug` or `ui`. It takes one condition on one kind of part, and no `-`: a unit with pull
requests and none of them labelled `bug` is `has:pr -pr.label:bug`.

A pull request or an issue has no parts, so a condition on parts never holds for one, and
`-pr.draft:yes` holds for all of them. `Query::can_match` knows this, so such a condition
asks for units only.

A merged pull request is an item of its own, `Item::Merged`, of kind `pr`. A `rules::Row`
needs a status and reviews, which the read of merged pull requests does not give, and a
made-up status would let `merged.status:not_reviewed` match. GitHub gives a merged pull
request's number, title, author, target branch and merge time, so `number`, `title`,
`author`, `involves`, `base` and `updated` have values on it and other built-in fields have
none.

A unit has few fields of its own: `number` (its key), `kind`, `title`, `updated` and
`role`. A field of a pull request or an issue has no value on a unit, nor does a field of
your own or the inbox's `was` and `changed`. A unit's key is the number of one of its
parts, so a field read by the key would give that part's value as the unit's. `is:unread`
holds when one of its parts is unread, and a plain word searches the unit's fields and
each part's, so `#104` finds the unit of pull request #104.

`role` is worked out in Rust from the parts. A merged pull request you wrote makes you the
implementer, because the work is still yours while its issue is open. Only open pull
requests count for `reviewer`, because the read of merged ones has no reviews. A review
asked of a team does not count, because gh-tui does not know your teams.

`started` ships as `[field.started]` in `defaults.toml`, as the plan writes it.
`stored::defined` reads the `field` tables there, and a `[field.started]` of yours replaces
the shipped one whole, as ADR 0008b says of a repository's field. `pr`, `issue`, `merged`
and `all` cannot be keys of fields of your own, since a filter would read `has:merged` or
`all:yes` the other way.

`gh-tui list --units` is there to try filters on units until the TUI shows them. It prints
text only and leaves the inbox as it was, which `list` and the TUI keep up to date.

The costs: each `match` on `Item` needs two more arms, and most fields give nothing for
them. A closed issue is invisible to `issue.` and `has:issue`. A misspelt role, such as
`role:reviwer`, matches nothing instead of failing, because a tags field takes any tag.
