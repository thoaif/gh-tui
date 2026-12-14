# Views are the tabs, and the keys add conditions on top of their filters

Each view of `views::views` is a tab, in its order, and gh-tui opens on the first. A tab is
`ui::tab::Tab`: the view, its saved filter as a `Query`, and what you did in it. The tiles,
`m`, `t`, `l` and `/` add temporary conditions, each a `Query` of its own. An item shows
when it passes the saved filter and every condition. `Esc` clears the conditions and never
the saved filter. There is one condition of each sort at a time: one tile, one target, one
label and one search. Picking a tile replaces the tile picked before, as Status and Quiet
did on the Issues tab.

## Tiles

A select field gives a tile for each option on the kinds of item the view can show, which
`Query::can_match` works out from its filter. A status option belongs to pull requests or to
issues by its id. In a view that can show both, an issue status joins the tile of the pull
request status for the same move, `theme::same_move`, so Mine and the Inbox have five tiles,
not ten. Such a tile is named after both, as "Changes Requested / Answered", or by both
short names when the box is too narrow. A yes/no field gives one tile, for yes. A yes/no
tile after the first field's tiles draws as a chip in the tab row while the tiles have no
room for it, as Quiet's did. The strip splits by the first field only, since only a select
field splits every item. Tiles take the number keys in order, 1 to 9.

A tile counts what passes the saved filter and every condition but the tile's own.

## What each view keeps

Each tab keeps its own conditions, search, sort, selection and scroll. The selection is a
kind and a number, since a view can list both kinds, and the fixtures give a draft pull
request and an issue the same number. List and Stacks shared one selection before. So that
going from List to Stacks still lands on the same pull request, a tab that has no selection
yet takes the one of the tab you came from, if it lists it. With the defaults, List so opens
on the item the Inbox had selected.

## The Inbox keeps what you read

A row read in the Inbox stays until you leave it, and its Was column keeps the status from
before. A tab keeps the numbers read while it listed them, and reads the records as if those
were still unread. So they pass `is:unread`, and `was` still reads the status you read last.
The unread dot reads the real records, so it goes at once, and so does the tab's badge.
Leaving the tab forgets them. Any view gets this, not only the Inbox, but it changes nothing
in a view whose filter does not read whether an item is read.

The badge counts the items of the view's own filter that pass `badge`, without the
conditions. It shows only when it is more than 0.

## Search

`/` takes the filter language, so plain words now each have to match, as GitHub's search
does: `stage 2` no longer means the phrase. Quotes make a phrase. The search is applied as
it is typed. A query that does not parse, or names a field that does not exist, leaves the
last one that worked in place, the key bar says why, and `Enter` does not close the search
until it works.

## Sort

`views::Sort::compare` orders two items by a field. An item without a value comes last,
either way, and items with the same value go by number. `gh-tui list --view` sorts with it
too. List and Issues sort by number, which is the order GitHub gives them, by creation, for
all but issues moved from another repository. `s` lists each of the view's columns, either
way, and the pick lasts for the session. Stacks keep the order of their trees.

## Keys

A key works by what the view's filter can pass: `t` and `i` where pull requests can show,
`l` and `f` where issues can. Plugin keys work where pull requests can show, on a selected
pull request. Whether a plugin's key clashes with gh-tui's is checked against a view of pull
requests only with five tiles, as it was against List. So a plugin keeps `l`, `f` and `6` to
`9` there, and loses them in a view where gh-tui uses them. `v` and `s` are new keys. They
are in the `?` list but not the key bar, which is full at 132 columns. When the tabs do not
fit, the tab bar ends with how many are left out and `v`.

`f` and `i` go to the item in this view if its saved filter passes it, and else to the first
view whose does. Its conditions go only if they hide the item.

## Columns

`table::columns` builds a view's columns from its keys. The view's `drop` list is the order
the columns drop in, and `Drops::order` keeps each column's place in it. How much room the
title keeps before a column joins comes from the key: 40 beside the people and the comments,
24 beside the rest. In a view that cannot show issues, Assignees is 12 wide and plain, as
List drew it. A table's border says what it lists by kind, "Pull requests", "Issues" or
"Pull requests and issues", so that List and Issues draw as they did.

## What stays as it was

`rules::rows` still leaves out drafts and pull requests into `skip_bases`, and the default
views' `-is:draft` adds nothing yet. Moving that into the views is phase 6, which needs the
drafts. Until then a view of your own cannot show drafts unless `include_drafts` is true.

The issues are read the first time a view that can show them opens. The Inbox can, and it is
first, so gh-tui now reads the issues at start, for about 3 more API points per 50 issues on
each read.

A view whose filter names a plugin that is not there says so in place of its list, since the
config check lets plugin fields pass. Hiding every view is an error when the config loads.
