# A unit shows a plugin's mark, and a plugin can open files in tabs

The notes-dir plugin (#32) marks a pull request or an issue that has a folder of notes, and
opens the files in tabs. Units of work hid both: a unit's own row had no mark (ADR 0016),
and a key sent only the part in focus, so the issue's notes and the pull request's could
not be read together. Three additions to the protocol fix that. The protocol stays at 1,
since a plugin that uses none of them works as before.

## The mark of a unit

This replaces the last paragraph of ADR 0016. A unit's row shows each plugin's mark, and
Work, My move and Reviewing have `plugin.*` after `refs`. gh-tui picks the part: the pull
request that gives the unit its stage, else its issue, else another of its pull requests,
the first of these with a mark.

The pull request that gives the stage is the one the matching rule of `stage` picks out
with its conditions on `pr.` (`Query::picks`): `pr.decision:approved` picks the approved
ones, and `has:pr pr.draft:no` those that are not drafts. A rule with no condition on pull
requests, such as `issue.started:yes`, picks none, and the issue's mark is next. The field
learns the `stage` field when the registry is made, so the shipped rules and a config's
both work. Rules cannot read plugin marks (ADR 0012), so a mark that reads the stage
cannot loop.

The mark is one character, so a unit whose parts have different marks shows one of them.
The details show every part's row, under that part. The cost: the stage's rule runs again
for each plugin column of each unit row.

## Rows in the details

An item shown can have up to 12 `rows` under the plugin's row, each with a text, a fainter
detail at the right and a color. A plugin that lists things, such as files, needs more than
one line, and the plugin's row stays one line. More than 12 is refused, as any reply that
breaks the rules is, so that one plugin cannot push the rest of the details away.

## Whole units

A manifest with `whole_units` is sent every open part of a unit when one of its keys is
pressed in a view of units: the issues in `issues`, then the pull requests in `prs`, of the
kinds it acts on, with `focus`, the number of the part in focus. Such a plugin gets `focus`
in a view of single items too, so it always knows what the key acted on, and the action of
a pick that follows has it as well. Merged pull requests are not sent: plugins are only ever
sent open items. Without `whole_units`, a key sends the part in focus alone, as ADR 0016
has it, so the herdr plugin does not change.

## The reader

A reply to a key or a pick can have `reader`: a title and up to 50 tabs, each a label and
an absolute path. gh-tui reads the files, not the plugin. A reply is cut at 1 MB, and a
file named by its path can be read again when it changes and edited in place, which text in
a reply cannot. The paths are absolute because a plugin runs in the folder gh-tui started
in, which is not where its files are.

A file is text when its first 8 KB has no NUL byte, as git decides, and reads as UTF-8. A
file over 1 MB shows its first 1 MB. One ending in `.md` is rendered as the preview renders
an issue, pictures included, with a link that is not a URL read from beside the file. Any
other text is a code block coloured by its extension. Colouring takes about a second for
each megabyte and the page is made as the frame is drawn, so a file over 256 KB is shown
without colours rather than holding up the interface. #34 tracks colouring in the
background instead.

The open file is looked at before each frame, and read again when its modified time or
size changes, keeping its place. `e` hands the terminal to `$VISUAL` or `$EDITOR`, run as
git runs it, and takes it back when the editor exits. Without a terminal, as in the tests,
the editor runs at once. A reader cannot open while a note, a pick or a question is open,
and it closes the preview, since both are popups over everything.
