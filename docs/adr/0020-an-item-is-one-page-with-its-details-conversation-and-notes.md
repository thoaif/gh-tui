# An item is one page, with its details, its conversation and its notes

[ADR 0026](0026-a-pull-request-shows-its-changed-files.md) adds a Files tab after each
pull request's conversation.

Reading a pull request took three places (#42): the details beside the list, the preview
popup for the conversation, and the reader popup for the notes kept for it. Only one popup
could be open, so the status and the reviews were hidden while the conversation or a note
was read. The preview and the reader become one page, and both popups go.

## The page

`p` on a pull request, an issue or a unit opens its page in place of the list, and Esc goes
back to the same row. The page has:

- a header naming the item, its title, and where Esc goes back to;
- a tab row: each part's conversation, then the files plugins keep for that part;
- the open tab;
- the details beside it from 110 columns, as beside the list, or over it on Enter below
  that.

The title is in the header only, so the conversation and the details leave it out.

The page keeps its own parts, each with a copy of its row, as the preview did. Keys act on
the part of the open tab (`App::target`), not on the list's selection. A read of GitHub can
close the item or move the selection while the page is open. Then the page stays on its
item: its details say it is no longer open, and `n` and `e` do nothing, rather than act on
another item. Only the details are read from the list, so they show what GitHub says now.

A unit's page has one conversation per open part, the issues first, and the files of each
after it. A merged pull request or a closed issue has no row to draw a conversation from, so
it has no tab. The tab of the list's focus follows the open part, so the unit's details
scroll to it, as `[` and `]` do in the list.

`gh-tui preview` (ADR 0019) shows the same page, with the details worked out from the item
alone. Since #61 it also asks for that item's files, even when it has closed or merged.
Only the plugin's `preview` runs. The page uses the built-in reader so that neither Neovim
nor an external editor can change a file. It leaves out plugin keys and actions that
would write a note, set a value or mark the item read.

Repository search (#60) keeps the results under the page so Esc returns to the same
match. The item may have no list row, or its head may have changed since the list was
read. Its conversation and details therefore use the item read by number. The page
leaves the inbox and lists alone and skips plugin files and reports.

## Files from plugins: `preview`

A manifest's `preview` names an action. When a page opens, gh-tui sends it the request the
plugin's key would send: the item, or with `whole_units` every open part of the unit with
`focus`. The reply's `reader.tabs` join the page; its message, data, show and pick are left,
since the page asked and not the person.

A plugin's calls run in order on its thread. So when a key's call of the same action, such as
notes-dir's `N`, is in flight, the two answers can only be told apart by the call they
answer. The page's call goes through `Host::call_now` with a tag of its own. It runs beside
the plugin's other calls, so a slow plugin's queue does not hold it, and its answer comes back
with the tag. An answer for a page that has since closed, or opened on another item, is
dropped. A failure is told once a session, and the page works on without the files.

A reply that a key or a pick gets with a `reader` opens the page on the first file of the
part the key acted on, or merges the files into the open page. The reader's `title` and
`open` are not used.

## Which part a file is for: `tabs[].number`

A whole unit's reply lists every part's files. To put each file after its part's
conversation, a tab can say the number of the item it is kept for. A tab without one goes to
the part in focus, and one naming an item not on the page is left out. notes-dir gives the
number and drops the `#93 ` it put in front of each label when it was sent several items.

The other way was to send the preview call once per part, with that part alone, so the call
says which part the files are for. That needs no new field, but sends a request the plugin's
key never sends, and a plugin would answer one unit with several calls. The issue asks for
the request the key sends, so the field was chosen.

The protocol stays at 1, as it did for readers in ADR 0017: a plugin without `preview` or
`number` works as before. A plugin that uses them needs a gh-tui that knows them, since the
manifest and the reply refuse fields they do not know. notes-dir's README says so.

## Rows that name a tab

A plugin row in the details whose text is the label of one of that plugin's tabs for the same
item is marked while the tab is open, and a click on it opens the tab. notes-dir already uses
the file's name for both. Such rows are drawn with a two-column gutter for the mark, in place
of the plugin's indent, followed by a row that says a tab or a click opens one.
