# gh-tui

Review status of a GitHub repository's open pull requests, in the terminal: which have no
review, which are waiting on a reviewer or on the author, and which are stacked on which.
And for its open issues, whose move each one waits for. An issue and the pull requests that
close it show as one line, a unit of work, with where it is in the workflow and whose move
it is. An item's page renders a pull request or an issue as GitHub shows it, pictures and
Mermaid diagrams included, and a pull request's reviews and review threads with it, beside
its details and in tabs with the notes kept for it.

It is a [ratatui](https://ratatui.rs) app in [Catppuccin](https://catppuccin.com) colors:
Mocha in the dark theme, Latte in the light one.

> **Early release.** gh-tui can assign you to a pull request or issue and open an issue
> from a todo. The TUI asks first. `gh-tui todo issue` creates the issue immediately.

![The list of pull requests, with the status tiles above it and the details of #103 beside it](docs/screenshots/list.png)

## Install

You need Linux, Rust 1.95 or newer, and the [GitHub CLI](https://cli.github.com/) signed
in (`gh auth login`). gh-tui holds no token of its own: it asks `gh`.

```
cargo install --locked --git https://github.com/thoaif/gh-tui
```

This puts `gh-tui` in `~/.cargo/bin`. In a checkout, `cargo install --locked --path .` does
the same.

With Nix, the flake builds it without a Rust toolchain of your own, and brings `gh` and
`git` in case you have none on your `PATH`. You still sign in to `gh`.

```
nix run github:thoaif/gh-tui -- -R OWNER/NAME
```

To keep it, add the flake as an input and put `packages.${system}.default` in your
packages.

## Run it

```
gh-tui -R OWNER/NAME
```

Any terminal works, tmux too. With 24-bit color the palette is exact; a terminal that does
not say it has it (`COLORTERM=truecolor`) gets the nearest of its 256 colors.

Without `-R` it shows the repository the current folder's `origin` remote points at. Quit
with `q`.

gh-tui keeps the lists it reads of a repository in `~/.cache/gh-tui/snapshots`, for each
account. When it starts, it shows the last ones at once, with how long ago they were read,
while it reads GitHub again. Then the rows change where they are, and the selection stays
while its item is listed. Until GitHub answers, opening an item does not mark it read and
plugins are not asked about the items, since `gh-tui list` may have seen newer ones. gh-tui
finds the account without the network, so it keeps no lists when `gh` reads as a token in
`GH_TOKEN` or `GITHUB_TOKEN`. With GitHub Enterprise, set `GH_HOST`.

`gh-tui list` prints the same pull requests as text or JSON, and `gh-tui list --issues`
the issues. `gh-tui list --filter QUERY` prints those that pass a [filter](#filters), and
`gh-tui list --view NAME` those a [view](#views) shows, in its order: the units of work, for
a view of units such as `work`.
`gh-tui explain NUMBER` says why a pull request or an issue has its status, and
`gh-tui rules suggest` suggests rules from the statuses you set by hand.
`gh-tui preview NUMBER` shows one pull request or issue on its [page](#the-page), alone,
whether it is open, closed or merged, and ends when you close it. A
[herdr key](plugins/herdr/README.md#preview-the-tabs-item-in-a-popup) uses it to show the
item a tab is named after in a popup.

## What it shows

Each tab is a [view](#views). gh-tui opens on the first: **Work**, with local [todos](#todos), each issue with the pull
requests that close it on one line, and each pull request that closes no issue. Its stage
in the workflow is drawn as a strip, `▮▮▮▮▮▮▯▯▯ Reviewed`, and Next says whose move it is,
you as `you`. Above the table, a strip splits the units by stage, and the tiles count each
stage and filter the table. On a narrow terminal the tiles fold into one line, and the table
drops Updated, then Next. **My move** is the units whose next move is yours, and
**Reviewing** those with a pull request you review. See [Units of work](#units-of-work).

**Inbox** is what changed since you last read it. **Mine** is what is yours in this
repository, pull requests and issues. **Stacks** draws, for each base branch, the chains of
pull requests based on each other as a tree, then the ones with nothing stacked on them. A
pull request the filters leave out is drawn faint there, so a chain stays whole.

Selecting a pull request opens a panel with its status, the rule that gave it and what the
fields that rule reads hold, its reviews, review threads, checks and place in its stack, and
your note on it. From 110 columns the
panel sits beside the list; on a narrower terminal it covers the list.

![Stacks: a chain of three pull requests on main drawn as a tree, then the ones with nothing stacked on them](docs/screenshots/stacks.png)

**Issues** is a table of the open issues, with its own tiles: whose move each issue waits
for, the pull request that will close it (its number in the color of that pull request's
status), its labels and your note. The issues are read the first time a view that can show
them opens, then with every read. Units are made of issues, so gh-tui reads them at start.
The details
give the rule that gave the status, the latest comment and who wrote it, and how many
comments came from the team and how many from others.

![The Issues tab: status tiles, the table of open issues with the pull request that will fix each, and the details of #81](docs/screenshots/issues.png)

### Statuses

The first rule that matches gives the status. These are the rules of
[`src/defaults.toml`](src/defaults.toml), in their order, over the
[fields](docs/fields.md#built-in-fields) they read:

| Status | Rule | What it means |
|---|---|---|
| Review Addressed | `is:pr decision:changes_requested addressed:yes` | Addressed says yes: the answer deals with every point of the last request for changes. Nobody has reviewed it again yet. |
| Changes Requested | `is:pr decision:changes_requested addressed:partly,no` | A reviewer asked for changes. The author has not both pushed and replied since, or addressed says partly or no. |
| Author Responded | `is:pr decision:changes_requested responded:yes` | The author pushed and replied since the last request for changes. Nothing has said yet whether that deals with it. |
| Changes Requested | `is:pr decision:changes_requested` | A reviewer asked for changes. The author has not both pushed and replied since, or addressed says partly or no. |
| Review Requested | `is:pr has:requested` | A review is requested and still open. |
| Reviewed | `is:pr has:reviewed_by` | Reviewed, with no changes requested and no review open. |
| Not Reviewed | `is:pr` | Nobody has reviewed it and no review is requested. |

`decision` is GitHub's review decision, and `responded` says that since the last request for
changes the author has both pushed a commit and replied. `reviewed_by` is everyone but the
author with a standing review.

Whether the author's answer deals with the request takes reading, so no rule decides it.
`addressed` is a field you set, with `e` or `gh-tui set 114 addressed=yes`, and the first two
rules read it: `yes` gives Review Addressed, and `partly` or `no` Changes Requested. Until it
is set, a pull request whose author pushed and replied stays Author Responded. A new push,
review or comment ends it, so the question comes back.

Each status has its own color, and its name is always printed in it. The colors alone do
not hold up for color-blind readers, so the name carries the status. Where a name does not
fit, a short one takes its place, such as Changes for Changes Requested.

An issue status borrows the color and number key of the pull request status that means the
same move, so gray still means nobody has acted and peach that the other side has the next
move. The team is anyone GitHub calls an owner, member or collaborator of the repository.
Bots count for neither side, and labels do not count as acting.

| Issue status | Rule | What it means |
|---|---|---|
| Fix Open | `is:issue has:fixes` | An open pull request will close it when it merges. |
| Needs Reply | `is:issue last_word:outside team_commented:yes` | Someone outside the team commented after the team did. |
| Assigned | `is:issue has:assignees` | Someone is assigned, and no pull request will close it yet. |
| Answered | `is:issue team_commented:yes` | Someone on the team commented last, so the next move is the other side's. |
| New | `is:issue` | Nobody on the team has commented, and nobody is assigned. |

`fixes` holds the open pull requests here that will close it: `Closes #95`, or the link in
GitHub's sidebar. An issue the team filed itself is New until someone comments or is
assigned.

**Quiet** (`◷`) is a flag on top of the status: no comment or change in 30 days
(`quiet_days`). Answered cannot tell a question to the reporter from "thanks, we will look
at it", and Needs Reply cannot tell new information from a "+1".

Your config can add rules of its own among these, replace them, add statuses of its own or
change how these look: see
[Fields worked out by rules](docs/fields.md#fields-worked-out-by-rules). The details of an
item show the rule that gave its status and what the fields it reads hold.
`gh-tui explain NUMBER` prints each rule in order, whether it matches, and the condition
that fails.

When the rules get a status wrong, set it by hand: `e` on the item, or
`gh-tui set 105 status=reviewed`. It wins over the rules until the item changes, or as
`Tab` in that popup or `--until` says. It shows wherever the status does, with `✎` in the
table, and the details and `gh-tui explain` say who set it, until when and what the rules
give. When you keep setting the same status for the same reason, `R` on the item makes a
rule of it, and `gh-tui rules suggest` looks for one in what you set. See
[Values set by hand](docs/fields.md#values-set-by-hand) and
[From values set by hand to rules](docs/fields.md#from-values-set-by-hand-to-rules).

## The page

`p` on a pull request or an issue, in any view, opens its page in place of the list. `Esc`,
`q` or `p` go back to the list, on the same row. Under a header with its number and title:

- **The tabs.** The first is its conversation. After it comes a tab for each file a plugin
  keeps for it, such as [notes-dir](plugins/notes-dir)'s notes. `Tab`, `Shift+Tab` and `1`
  to `9` go between them, and each keeps its place. With no files there is no tab row.
- **The details**, as beside the list, but without the title, stay beside the open tab from
  110 columns, so the status, the checks and the reviews are in view while a note is read.
  A plugin's row that names a file's tab is marked while that tab is open, and a click on
  it opens the tab. `J` and `K`, or the wheel over them, scroll them. `Enter` hides them to
  read at full width. Below 110 columns they are hidden, and `Enter` shows them over the
  page; `Esc` hides them before it leaves the page.
- **Units.** In Work, My move and Reviewing, `p` on a unit opens one page for the whole unit.
  Each open part has a tab for its conversation, followed by its files, the issue first, and
  a heavier bar `┃` starts each part. The details are the unit's, and they follow the part
  whose tab is open. `[` and `]` go to the other part's conversation.
- **A note's contents.** On a file's tab, the side panel is the file's contents in place of
  the details: a line with the item's status and checks, which a click turns back to the
  conversation and its details, then the note's headings, indented by level. A bar marks
  the section at the top of the tab, and a section with checklist items counts the ticked
  ones at its right, in green when all are. A foot counts the whole checklist. A patch's
  contents are its files, each with the lines it adds and takes away. A click on an entry
  goes to it, and `J` and `K` go to the next and the last; it stays marked until the tab
  scrolls, so a short last section can be marked too. The counts follow the file as it
  changes on disk.
- **Keys follow the tab.** On the conversation, `z` unfolds, `e` sets a field by hand, `o`
  opens the item on GitHub and `y` copies its link. On a file, `e` edits it in `$VISUAL` or
  `$EDITOR`, `o` opens it with the system's opener and `y` copies its path. `n`, `u` and `t`
  work on every tab, and act on the item of the open tab.

The conversation of an issue is its text, then every comment, as rendered Markdown, with
headings, tables, task lists, alerts, colored code, and its pictures and Mermaid diagrams
drawn as pictures. It opens in Catppuccin Mocha; `t` switches to Latte and back for the
session, and `preview_theme` sets where it starts.

A pull request's conversation is its description, its branches and size, then its
conversation in GitHub's order.

- A review shows whether it approved, asked for changes or commented, its text, and under
  it each thread it started: the file and line, the last lines of the diff the thread is
  on, then the comments. A suggested change shows the line it replaces in red and the
  suggestion in green. A thread on code that has changed since says `outdated`.
- Resolved threads and what bots wrote, such as coverage reports, fold to one line each. `z`
  unfolds them all, and folds them again.
- Each run of commits is one line: who pushed how many, and the newest one.
- Your note sits where it was written. A stale one is yellow, what came after it is below,
  and a reply in an older thread is marked `new`. A current note comes last.
- The changed files are not on the page: `o` opens the pull request on GitHub.

`gh-tui preview NUMBER` opens the page of one pull request or issue on its own, and ends
when it closes. The item can be closed or merged, and then says how it ended where the
status goes. An open one's status and details are worked out from that item alone. It loads
no plugins, so it has no files. It writes nothing: no note, no value set by hand, and it
does not read the item.

![The page of issue #88 in kitty: its title in the header, its conversation with a heading, an attached chart and a Mermaid flowchart drawn as pictures, and its details beside it](docs/screenshots/preview.png)

- Pictures use the terminal's graphics protocol: kitty's in kitty and Ghostty, Sixel in foot
  and others, iTerm2's in iTerm2 and WezTerm. Elsewhere they are drawn in half blocks, and a
  Mermaid diagram as box-drawing text. Inside tmux, pictures need
  `set -g allow-passthrough on`.
- Picture links come from the HTML GitHub makes of the issue, so a picture from another site
  comes through GitHub's image proxy and does not tell that site your address. An attached
  picture comes as a short-lived signed link, which needs no token. Fetched pictures are
  kept in `~/.cache/gh-tui/pictures`.
- Mermaid is drawn in Rust by [merman](https://crates.io/crates/merman), which follows
  mermaid.js 12, the version GitHub runs. No Node or browser is needed.
- The Markdown renderer is its own crate, [`crates/ratatui-gfm`](crates/ratatui-gfm).

### Notes drawn by Neovim

With `neovim = ["nvim"]` in the config file, Neovim draws the note tabs of an item's page,
with its keys, your config, tree-sitter colours and, in kitty and Ghostty, pictures. The
conversation tab stays gh-tui's. gh-tui runs whatever command the setting names, so a
wrapper that starts Neovim with a reading config of its own (`NVIM_APPNAME`) works too.

- One Neovim runs per page, started when the page opens, with a buffer for each note. Going
  between note tabs keeps it, and each note keeps its place; leaving the page stops it,
  dropping changes that were not written. `:w` saves a note, and gh-tui reads it again.
- On a note's tab Neovim has every key: motions, search, folds, visual select and yank, `:w`
  and your mappings. gh-tui maps three keys inside it: `Tab` and `Shift+Tab` change tab, and
  `Esc` in normal mode goes back to the list. The frame shows Neovim's mode, and the
  contents beside the note follow its cursor; a click on a heading moves the cursor there.
  `]]` and `[[` go between headings, as Neovim's Markdown plugin maps them.
- gh-tui starts Neovim with `--embed`, sets `g:gh_tui` before your config loads, and sets
  `background` from the page's flavour; `t` on the conversation changes it. A config can
  test `vim.g.gh_tui` to draw Markdown as gh-tui does, or to leave out what a reader does not
  need, such as plugins that open popups at start. gh-tui also turns off Neovim's status
  line, command line and line numbers, and sets `linebreak`.
- It needs Neovim 0.12 or later; an older one leaves the notes to gh-tui. Pictures need a
  plugin that draws them with kitty's Unicode placeholders, such as snacks.image. gh-tui writes what Neovim sends for the terminal after
  each frame, and answers the terminal queries itself, so pictures do not wait for them.
- With no setting, a command that is not there, or a Neovim that ends, gh-tui draws the
  notes, with the keys above, and the bottom row says why.

### Facts, rules and notes

gh-tui keeps three kinds of content apart:

| Kind | Examples | Where it comes from |
|---|---|---|
| Facts | title, reviews, requested reviewers, head commit, threads | GitHub (`src/github.rs`) |
| Derived | the statuses, the stacks, the counts | pure rules (`src/rules.rs`, and the status rules in `src/defaults.toml`) |
| Notes | what you want to remember about a pull request or an issue | you, or a script (`src/records.rs`) |

Every status says what happened on GitHub, and no rule stands in for a judgment. Author
Responded says that the author pushed and replied after the last request for changes.
Whether that deals with the request takes reading the review, so the status does not claim
it: `addressed`, which you set, says it, and Review Addressed reads it.

## Notes

Press `n` on a pull request or an issue to write a note of a sentence or two. The Notes
column says `noted`, or `stale` once the pull request or issue has moved on since, and on a
wide terminal the start of the note follows. The details show all of it, under Notes.

![Writing a note on #104](docs/screenshots/note.png)

A note can be written from the command line too, so a script can write one:

```
gh-tui list --json
gh-tui note 123 --basis TOKEN --text "Two of three threads are fixed." --by NAME
gh-tui note 123 --clear
```

`TOKEN` is the `basis` that `list --json` printed for the pull request. It names the commit
and the latest review or comment that were read. When the pull request moves on, the note
is shown as stale. A note is never dropped by itself.

On an issue, `n` works where the issue is selected or in focus, or on its page, and a new
comment makes the note stale. `list --issues --json` gives each issue's basis:

```
gh-tui list --issues --json
gh-tui note 88 --basis TOKEN --text "Waiting on #108."
```

Records are kept in `~/.local/share/gh-tui/OWNER/NAME.json`. GitHub numbers issues and pull
requests from one sequence, so a number never names both. A TUI that is open shows a
note written from the command line within a few seconds.

## Fields of your own

A field of your own holds what you, or a script, decide about a pull request or an issue,
such as whether a review was addressed or how much work an issue is. `[field.KEY]` in the
config defines one (see [Config](#config)). `e` in the TUI sets its value, and so does
`gh-tui set`:

```
gh-tui list --json
gh-tui set 114 addressed=partly --basis TOKEN --by NAME --why "The deadline point has no reply"
gh-tui set 81 effort=3 --basis TOKEN
gh-tui set 114 addressed=
```

`TOKEN` is the `basis` that `list --json` or `list --issues --json` printed, as for a note.
`KEY=` clears the value. A value that is not one of the field's options is an error that
lists them, and a key that names no field of yours lists the fields you can set. `--until`
says how long the value lasts: `change` (the default), `push`, `never` or a date such as
`2027-01-15`. Once it has passed, the value reads as no value and stays in the file. `set`
does not use the network for a field of your own. `--filter QUERY` in place of the number
sets or clears the value on each item that `gh-tui list --filter QUERY` lists, which it reads
from GitHub.

gh-tui ships two such fields. `addressed`, on pull requests, says whether the author's answer
deals with the last request for changes: `yes`, `partly` or `no`, until the next push,
review or comment. The status rules read it. `started`, a yes/no on issues, says that work
has started, and lasts until you clear it. A `[field.addressed]` or `[field.started]` of
yours replaces the shipped one.

`e` on a pull request or an issue lists the values its fields can take: the statuses, then
the options of each field of yours with options, yes or no, or a scale. Type to narrow
them, `Tab` changes how long the value lasts, and `Enter` sets it. A text or number field,
or tags, are set with `gh-tui set`. The details show each value under the status, with who
set it, when and why.

The values are kept in the records file under `fields`, with who set them, when, the basis
and the reason, and `list --json` prints them. A [view](#views) can show them as columns,
filter by them and sort by them. A TUI that is open reads a new value within a few seconds.
[docs/fields.md](docs/fields.md) lists every field, the built-in ones too, and the types a
field of your own can have.

## Unread

Every change of status makes a pull request or an issue unread, so you can see at a glance
what moved since you last looked. An unread one has a blue `●` in a cell of its own at the
left of its row, in every view. The Inbox lists them, with the status each had when you
last read it, the latest change first, and its tab says how many there are.

- A change counts even if it changes back before you look. Every change on GitHub counts,
  yours included. A status you set in gh-tui, by assigning yourself to an issue with `a`,
  is read at once.
- A new pull request or issue is unread. While the inbox has no pull request yet, as on the
  first run, a read of GitHub reads them all, so nothing starts unread. The same goes for
  issues.
- Opening the details or the page reads the item it shows, once each time they open on
  it. `u` marks the selected one read, or unread again, and that sticks while the details
  stay open on it. `gh-tui preview` reads nothing.
- In the Inbox, a row you read stays, without its dot, until you leave the view, so the
  list does not move under you.
- After a read of GitHub that changed a status, the bottom row says so for 10 seconds or
  until you press a key: `● #105 Changes Requested → Author Responded`, or
  `● 3 status changes` followed by each one. gh-tui stays on the view you are in.
- `[unread] fields` names the fields whose change makes an item unread: any field, such as
  `labels`, or a field of your own. The default is `["status"]`. The bottom row gives the
  name of another field before its values: `● #106 Labels none → urgent`. A field added to
  the list starts as read. Fields that come from the inbox itself, `was` and `changed`, and
  plugin marks, live plugin fields and rules that depend on them cannot be in it.

`gh-tui list` reads GitHub too, and marks what changed in the same way, so a script sees
what the TUI sees. A TUI that is open still tells of a change that `list` saw first.

```
gh-tui list --unread
gh-tui list --json
gh-tui mark 105 --read
gh-tui mark 105 --unread
```

In the JSON, `unread` says whether the status, or another field `[unread] fields` names,
changed, or the item is new, since you last read it. `was` is the status an unread one had when you last read it, and `null` for a new
one or one that is read. `mark` does not use the network.

The records file keeps what gh-tui saw in an `inbox` map, beside the notes:

```json
"inbox": { "114": {
  "kind": "pr",
  "seen": { "status": "changes_requested" },
  "changed": "2026-12-14T10:02:00Z",
  "read": null,
  "was": { "status": "author_responded" }
} }
```

`seen` holds the values gh-tui last saw of the fields that make an item unread, `null` for
none, `changed` when it last saw one change, `read` when you read it (`null` while it is
unread), and `was` the values as you last read them. `kind` says
whether the number is a pull request or an issue, since each read of GitHub reads one kind.
A pull request or an issue that closes leaves the map.

## Todos

Press `c` in Work to add a private todo. Type a title on the first line. Press `Enter` to
add a note, or `Ctrl+S` to save right away. `Esc` cancels. Your todo appears in Work and
My move, with Next set to `you`. It never appears in the Inbox. In views of units, the built-in keys take precedence
over plugin shortcuts.

- `Enter` shows the note, who added the todo and when. Use `n` to edit the note and `e` to
  change the title.
- `x` marks it Done. Press `x` again to reopen it. After [`keep_done`](#config) it leaves
  Work. You can still find it with `todo list --all` and reopen it with `todo done T3 --undo`.
- `I` opens a draft in `$VISUAL` or `$EDITOR`. The first line is the issue title and the
  rest is the body, starting with your note. **Remove anything private before sharing.**
  Save and quit the editor, check the repository and text, then press `y` or `Enter` to
  create the issue on GitHub. `n` or `Esc` cancels. The original note stays local as the
  issue’s note. The details show where the issue came from, for example `from T3`.

Scripts can use the same todos. Only `todo issue` contacts GitHub. It sends the saved title
and note as written, without an editor or confirmation, and prints the issue number.

```sh
gh-tui todo add "Ask cy which gimbal limits are safe" --note "Before #93 merges." --by ann
gh-tui todo list                 # open todos
gh-tui todo list --all --json    # include done and linked todos
gh-tui todo edit T3 --title "Check the gimbal limits" --note "Ask cy"
gh-tui todo done T3
gh-tui todo done T3 --undo
gh-tui todo issue T3
gh-tui todo link T4 95           # an issue you opened another way
gh-tui todo link T4 --remove
gh-tui todo remove T4
```

`add` prints the new id. Without `--by`, it uses the login available from gh’s local
configuration. If the login is unknown, `@me` keeps the todo in My move even after you sign in.
An open TUI checks for edits every two seconds. When a new link points to an issue
missing from its list, the TUI refreshes its open issues.
`list --json` returns an array with `id`, `title`, `note`, `by`, `at`, `done` and `issue`.

Linking copies the todo’s note after any existing issue note. Use an issue number from
this repository. The command works offline, so it cannot check the number on GitHub.
Once linked, the todo follows the issue and its pull requests. Removing the link or
the todo leaves the issue and its note alone. If GitHub’s reply was lost, check for the
issue and link it before trying to create it again.

Todos live under `todos` in `~/.local/share/gh-tui/OWNER/NAME.json`. Each repository has
its own `next_todo` counter. T3 is separate from #3, and removing it never frees its id.
Upgrade every copy of gh-tui that writes these records before adding todos. Older versions
drop fields they don’t recognize when they save.

## Units of work

An issue and the open pull requests that will close it are one unit of work, and Work, My
move and Reviewing list units, one line each:

```
  Issue ← PR  Title                                Stage               Next
  T3          Ask cy which gimbal limits are safe    ▮▯▯▯▯▯▯▯▯ Todo       you
  #81         Star tracker loses lock near the moon ▮▮▮▯▯▯▯▯▯ Assigned   you
  #93  ←#114  Gimbal overshoots on cold starts      ▮▮▮▮▮▮▯▯▯ Reviewed   cy
        #101  Parse launch windows from the sch…    ▮▮▮▮▮▯▯▯▯ PR open    you
```

A pull request joins an issue through GitHub's closing references: `Closes #95` in its
description, or the link in GitHub's sidebar. An issue with two pull requests is one unit,
`+1` in its Issue ← PR column, and so is a pull request with the two issues it closes, under
the first of them. Drafts count, and so do pull requests into the branches `skip_bases`
leaves out. When one pull request merges and GitHub closes the issue, the unit keeps the
issue while another of its pull requests is open, at the stage of the open one, or for
`keep_done` after the merge, as Done. A Done unit leaves once `keep_done` has passed.

The details of a unit show the stages of the workflow with the one it is at marked, and the
rule that gave it; then whose move it is and the rule that says so; then a section for each
of its parts, as the details of an issue or a pull request alone show it. The keys that act
on one item, `n`, `a`, `o`, `y`, `p`, `e`, `R` and a plugin's, act on the part in focus,
which is marked. The focus starts on the part where the next move is, and `[` and `]` move it. `u`,
and opening the details, read or mark the whole unit. In a view of units, `m` keeps the
units you have a part in.

When a view lists units, gh-tui reads the issues at start, and after them the pull requests
merged within `keep_done`, which costs about one more API point a read.

A pull request that only mentions an issue can be linked to it by hand:

```
gh-tui link 104 95            # #104 works on #95
gh-tui link 104               # print the issues #104 is linked to
gh-tui link 104 95 --remove   # remove that link
gh-tui link 104 --remove      # remove every link of #104
```

Links are kept in the records file, beside the notes. `link` does not use the network, so
it does not check the numbers, and a link to a number that names no issue does nothing. A
linked issue that closes stays in the unit while its pull request is open or merged lately.

In a stack of pull requests, often only one of them says `Closes`. With
`join_stacks = true` in `[units]`, the rest of the stack joins that one's unit. A stack
that closes issues of more than one unit stays as it is.

`gh-tui list --units` prints each unit with its stage, whose move it is and its parts, and
`--filter` picks units. `--view` with a view of units does the same:

```
gh-tui list --units
gh-tui list --units --filter "role:reviewer pr.requested:@me"
gh-tui list --units --filter "has:merged no:pr no:issue"
gh-tui list --units --filter "is:todo todo.by:@me"
gh-tui list --units --filter "has:todo todo.note:gimbal"
gh-tui list --view my_move
```

A prefix on a field reaches the parts of a unit.

- `todo.` reaches the original `todo.title`, `todo.note` and `todo.by`, even after linking.
  `is:todo` and `stage:todo` select open local todos. `has:todo` also finds units that
  started as todos and have since become issues or reached Done.
- `issue.` reaches its open issues. A closed issue has no fields.
- `pr.` reaches its open pull requests, drafts included.
- `merged.` reaches its pull requests merged within `keep_done`. GitHub gives only their
  number, title, author, target branch and when they merged (`merged.updated`).

A condition on parts holds when one of them passes it: `pr.decision:approved` holds when
one open pull request is approved. `all:` in front asks that each part of that kind passes
it, and that there is one: `all:pr.draft:no`. `has:pr`, `no:issue` and `has:merged` ask
whether the unit has such parts, and `has:issue.assignees` whether one of its issues has
assignees.

A unit’s `title` comes from its issue, its pull request or its local todo. Only GitHub
items contribute to `number` and `refs`. The `updated` field gives the latest change and
`role` says what you do in the unit.

| Role | You are |
|---|---|
| `implementer` | The creator of a local todo, an issue assignee or a pull request author |
| `reviewer` | Asked for a review on one of its pull requests, or with a review there that stands |
| `reporter` | The author of one of its issues |

`stage` says where a unit is in the workflow: `todo`, `new`, `assigned`, `started`, `pr_open`,
`reviewed`, `addressed`, `approved` or `done`. `next` says whose move it is: those asked to
review, the author, or whoever asked for changes. Rules in
[`src/defaults.toml`](src/defaults.toml) work both out: see
[Stage and next](docs/fields.md#stage-and-next). `next:@me` lists the units where the move
is yours.

Mark that work on an issue has started with `gh-tui set 81 started=yes --basis TOKEN`, and
find it with `issue.started:yes`. `started` ships with gh-tui as a field of your own on
issues that lasts until you clear it. A unit is unread when one of its parts is, and a word
searches the unit and each of its parts. `list --units` leaves what is read or unread as
it was, and has no JSON yet.

## Filters

A filter picks pull requests and issues with a query close to GitHub's search. `gh-tui list
--filter` takes one, and so does each [view](#views).

```
gh-tui list --filter "is:pr status:changes_requested"
gh-tui list --filter "is:issue label:bug,ui no:assignees"
gh-tui list --filter "involves:@me updated:<7d"
gh-tui list --filter "is:pr base:main -author:@me \"flaky test\""
gh-tui list --json --filter "is:unread was:author_responded"
```

- Spaces mean "and". A `-` in front of a term leaves out what it matches. Commas mean "or"
  within one condition: `label:bug,ui`.
- `FIELD:VALUE` compares a field with a value, in the way of the field's type:

  | Type | Fields | Matches | Example |
  |---|---|---|---|
  | Text | `title`, `note`, `base` | A part, ignoring case. `base` is a branch, so it matches whole. | `title:login` |
  | People | `author`, `assignees`, `requested`, `reviewed_by`, `involves` | A login, or `@me` for you | `assignee:@me` |
  | Select | `status`, `was`, `notes`, `kind` | An option, by its id or its name | `status:"Changes Requested"` |
  | Tags | `labels`, `role` | One of the labels, whole | `label:bug` |
  | Number | `number`, `comments` | That number, or with `>`, `>=`, `<` or `<=` | `comments:>=3` |
  | Time | `updated`, `changed` | How long ago, with `<` or `>`, in `min`, `h`, `d` or `w` | `updated:<7d` |
  | Yes/no | `draft`, `quiet`, `started` | `yes` or `no` | `draft:no` |
  | Refs | `fixes`, `depends_on` | A number | `fixes:108` |

  `label` and `assignee` work for `labels` and `assignees`, and `fix` for `fixes`.
  [Fields of your own](#fields-of-your-own) compare in the way of their type too:
  `effort:>=3`.
- `is:pr`, `is:issue` and `is:unit` ask for a kind of item, and `is:unread` and `is:read`
  whether you read it since it last changed. `is:draft` and `is:quiet` ask whether a yes/no field
  says yes.
- `has:FIELD` and `no:FIELD` ask whether a field has a value: `no:assignees`.
- On a [unit of work](#units-of-work), `issue.`, `pr.` and `merged.` reach its parts:
  `pr.draft:no`, `all:pr.draft:no`, `has:merged`.
- `involves` is everyone `m` counts: on a pull request its author, the reviewers asked,
  those with a standing review and its assignees, and on an issue its author, its
  assignees and those who wrote one of its latest comments.
- `was` is the status an unread item had when you last read it, and `changed` when gh-tui
  last saw a field change that makes it unread.
- Any other word searches the title, the author, the number (`#12`) and the labels,
  ignoring case. Each word has to match. Quotes make a phrase: `"login fails"`.
- A value with spaces goes in quotes: `label:"good first issue"`. In quotes, `@me` and `7d`
  are plain text.

Without `--issues`, `list --filter` reads the kinds of item its query can pass: only the
pull requests for `is:pr`, only the issues for `is:issue`, and both for any other query. It
prints the pull requests, then the issues, each as `list` and `list --issues` print them,
and the JSON has `prs`, `issues` or both. Drafts and pull requests into `skip_bases` stay
out, as they do from `list`. A field that does not exist, or a value its field cannot take,
is an error that points at it:

```
$ gh-tui list --filter "is:pr status:reviewd"
Error: status has no option reviewd. Its options are not_reviewed, review_requested, …
  is:pr status:reviewd
               ^^^^^^^
```

`list` runs no plugins. A filter or sort that needs a plugin, even through a rule, gives
an error before `list` reads GitHub or changes the inbox. A plugin used only for the TUI's
columns, badges or tiles does not stop `list --view` from listing the same items.

## Views

A view is what a tab shows: which pull requests and issues, or which units of work, which
columns, in which order, and what the tiles count. Seven ship with gh-tui, in
[`src/defaults.toml`](src/defaults.toml), and your config can change them, hide them and
add more. The tabs are the views, in order, and gh-tui opens on the first. When they do not
all fit, the tab bar ends with how many are left out, and `v` picks any view.

| View | Filter | What it shows |
|---|---|---|
| Work | `is:unit` | Each issue with the pull requests that close it, and each pull request that closes none |
| Inbox | `is:unread` | What changed since you read it, the latest change first, with the status it had. Its tab says how many are unread. |
| My move | `is:unit next:@me` | The units whose next move is yours, whether you implement or review |
| Reviewing | `is:unit role:reviewer` | The units with a pull request you are asked to review, or have reviewed |
| Mine | `involves:@me` | What is yours in this repository, the latest update first |
| Stacks | `is:pr` | The pull requests based on each other's branches, as trees |
| Issues | `is:issue` | The open issues |

```toml
[view.waiting]
# Which items: a filter.
filter = "is:pr requested:@me"
# Fields, in the order the columns show. "plugin.*" is the column of each plugin.
columns = ["number", "title", "status", "author", "updated"]
# The columns that may drop on a narrow terminal, the first to drop first.
drop = ["author", "status"]
# A field to sort by. "-updated" puts the latest first.
sort = "updated"
# The select or yes/no fields whose values the tiles count.
tiles = "status"
# Beside the tab's name, how many of its items pass this filter.
badge = "is:unread"
# "table", or "stacks" for the trees of the Stacks tab, which need is:pr in the filter.
layout = "table"
# Leave the tab out.
hidden = false
```

- A view with the name of a default view replaces all of it. `hidden = true` alone hides
  a default view.
- `[repo."OWNER/NAME".view.NAME]` is a view of one repository. It replaces a view of the
  same name there.
- `[views] order` names the tabs that come first. The others follow: the default views in
  the order above, then yours, in the order the file writes them.
- gh-tui adds to the filter of each default view that can show pull requests: `-is:draft`,
  unless `include_drafts` is true, and `-base:"NAME"` for each branch in `skip_bases`. It
  adds nothing to a view you wrote, so yours shows drafts unless its filter says
  `-is:draft`, and nothing to a view of units.
- A view lists units when its filter passes nothing else, as `is:unit` does. A filter that
  names no kind lists pull requests and issues.
- A field that does not exist, in `filter`, `columns`, `sort`, `tiles` or `badge`, stops
  gh-tui with the list of the fields, and a filter that does not parse with a pointer to
  the problem. The TUI checks filters on plugin marks (`plugin.NAME`) and
  [live fields](docs/plugins.md#live-fields) (`plugin.NAME.KEY`) when it loads the plugins.
  A view whose filter names a plugin that is not there says so in place of its
  list. Hiding every view is an error too.

The keys and the tiles add conditions on top of a view's filter, for as long as you want
them: a tile, `m`, `t`, `l` and `/`, which takes a filter as well as plain words. `Esc`
clears them, and never the view's own filter. A tile counts what passes the filter and
every condition but the tile's own. In a view of pull requests and issues, an issue status
shares the tile of the pull request status for the same move: New with Not Reviewed,
Assigned with Review Requested, Answered with Changes Requested, Needs Reply with Author
Responded, and Fix Open with Reviewed. Each view keeps its own conditions, selection,
scroll and sort, and `s` sorts it by any of its columns, either way.

```
gh-tui list --view mine
gh-tui list --view issues --filter "label:bug" --json
```

[`docs/examples/config.toml`](docs/examples/config.toml) has more examples.

## Plugins

A plugin is a program that adds keys, asks you to pick from a list (a popup that you
search as in fzf, and that fills in as slower sources answer), draws one character in each
pull request's row and a few rows in its details, adds files to an item's page with a tab for
each, and keeps a little JSON about each pull request. A plugin can ask for issues too, and
then does the same for them, and for the whole of a unit of work. It is a folder in
`~/.config/gh-tui/plugins/` with a `plugin.json`, in any language.
[docs/plugins.md](docs/plugins.md) is the protocol.

![A plugin asking which workspace to use, searched with "ro", while one machine did not answer](docs/screenshots/picker.png)

[`plugins/herdr`](plugins/herdr) links a pull request or an issue to a
[herdr](https://herdr.dev) tab: `h` goes to the tab, or asks which workspace to make one in,
on any machine saved in herdr. A tab you name `#123` in a checkout of the repository is
linked to #123 too. Its column shows what the agent there is doing. Press `A` to
[find an agent conversation](plugins/herdr/README.md#find-an-agent-conversation)
for the item, even after its tab closes. Press `S` on a pull request to
[start a review](plugins/herdr/README.md#start-a-review) with Claude Code or Codex in a new
tab, on any machine. A tab the plugin makes says in environment variables which item it is
for, so an agent started there can be told.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/herdr" ~/.config/gh-tui/plugins/herdr
```

[`plugins/notes-dir`](plugins/notes-dir) reads the notes kept for a pull request or an issue
in `~/notes/projects/OWNER/NAME/PR-NUMBER/` or `Issue-NUMBER/`, such as an agent's reviews,
patches and logs. Its `≡` column marks the items that have notes, their details list the
files, and the item's page has a tab for each: Markdown rendered as the conversation is,
and any other text coloured as code. `N` opens the page on the first note. On a unit of work,
the page has the notes of every part, the issue's first.

```
ln -s "$PWD/plugins/notes-dir" ~/.config/gh-tui/plugins/notes-dir
```

A plugin runs as you. Read one before you install it.

## Keys

| Key | Action |
|---|---|
| `j` `k` or arrows | Move the selection |
| `g` `G` | First and last |
| `Enter` | Open or close the detail panel |
| `PgUp` `PgDn` | Scroll the detail panel |
| `Esc` | Close what is open, then clear the search, then the filters |
| `[` `]` | Move the focus to the previous or next part of a unit, in its details |
| `o` | Open the pull request or issue in the browser |
| `y` | Copy its link, with OSC 52 |
| `c` | Add a todo in a view of units |
| `x` | Mark a todo done or reopen it |
| `I` | Edit and confirm a new GitHub issue from a todo |
| `n` | Write a note (`Ctrl+S` saves it, `Esc` drops it) |
| `e` | Change a todo’s title. On a GitHub item, set the status or a field of yours by hand: type to narrow the values, `Tab` changes how long it lasts, `Enter` sets it. "Back to the rules" clears a status set by hand |
| `R` | Make a rule from the value set by hand on the pull request or issue: `Space` ticks a condition, `Enter` adds the rule to the config file |
| `a` | Assign yourself on GitHub, after you say yes (`y` or `Enter` assigns, `n` or `Esc` does not) |
| `u` | Mark the pull request or issue read, or unread again |
| `1` to `9` | Show one tile: a status, a stage in a view of units, or Quiet in Issues |
| `0` | Show all |
| `m` | Only the pull requests or issues that involve you, or the units you have a part in |
| `t` | Next target branch (views with pull requests) |
| `l` | Next label, most used first (views with issues) |
| `/` | Search as you type: plain words look in the title, author, number and labels, and a filter such as `label:bug -status:new` works too (`Enter` keeps it, `Esc` clears it) |
| `Tab` | The next view (`Shift+Tab` goes back) |
| `v` | Pick a view |
| `s` | Sort the view by one of its columns |
| `i` | Go to the issue the pull request will close |
| `f` | Go to the pull request that will close the issue |
| `p` | Open the [page](#the-page) of the pull request, the issue or the unit |
| `r` | Read GitHub again |
| `?` | The list of keys |
| `q` or `Ctrl+C` | Quit |

In a view of units, `n`, `a`, `o`, `y` and `p` act on the part of the selected unit in
focus, and `t`, `l`, `i` and `f` do nothing.

A plugin's keys come after `n` in the key bar, under the plugin's name, and in the `?`
list. A plugin cannot take a key that gh-tui uses in a view where the plugin's keys work,
such as `l` or a tile's number. A plugin acts on pull requests, and on issues too when it
asks for them. Its keys work in each view that shows a kind of item it acts on, and act on
the selected item, or in a unit on the part in focus, or on every part when the plugin asks
for whole units. On an item of another kind, the key bar says the plugin does not act on it.

On an item's page:

| Key | Action |
|---|---|
| `Tab` `Shift+Tab` | The next tab, or the one before, round the ends |
| `1` to `9` | That tab |
| `j` `k` `Space` `PgUp` `PgDn` `g` `G` | Scroll the open tab |
| `Ctrl+D` `Ctrl+U` | Half a page down or up |
| `/` | Search the open tab: type, then `Enter`. `n` and `N` go to the next and the last match, and `Esc` ends the search |
| `Enter` | Hide or show the details, or a file's contents |
| `J` `K` | On a file, the next and the last section; on the conversation, scroll the details |
| `[` `]` | The conversation of the other part of a unit |
| `z` | Unfold a pull request's resolved threads and bots' comments, or fold them |
| `e` | On a file, edit it in `$VISUAL` or `$EDITOR`; on the conversation, set a field by hand |
| `o` | On a file, open it with the system's opener; on the conversation, open it on GitHub |
| `y` | On a file, copy its path; on the conversation, copy its link |
| `n` `u` `t` | Note, read or unread, light or dark |
| `Esc` `q` `p` | Back to the list |

A plugin's keys work on the page too, on the item of the open tab, unless the page uses the
key. The key of a plugin's `preview` action, such as notes-dir's `N`, goes to the first of
its files kept for that item.

`Ctrl+Enter` saves a note too in terminals with the kitty keyboard protocol, such as kitty,
WezTerm, foot and Ghostty. Elsewhere a terminal sends it as a plain `Enter`.

The mouse works too: click a tile, the strip, a tab, a filter, a row or a key in the bottom
bar, double-click a row to open it in the browser, and scroll the list or the panel.

## Config

`~/.config/gh-tui/config.toml` is optional. `--config FILE` uses another file.

```toml
# How often the TUI reads GitHub again by itself. 0 turns that off. The default is 5.
refresh_minutes = 5
# "dark" (the default, Catppuccin Mocha) or "light" (Catppuccin Latte).
theme = "dark"
# The theme an item's page opens in. "dark" is the default.
preview_theme = "dark"
# An issue with no comment or change for this many days is quiet. 0 turns that off.
quiet_days = 30
# The command whose Neovim draws the note tabs of an item's page. Without it, gh-tui draws
# them. See "Notes drawn by Neovim".
# neovim = ["nvim"]

[repo."OWNER/NAME"]
# Pull requests into these branches are left out of the default views of pull requests.
skip_bases = ["release/1.x"]
# Show drafts in the default views of pull requests too. Units always have them.
include_drafts = false
# Reviews by these logins do not count.
ignore_reviewers = ["some-review-bot"]

[plugin.herdr]
# Leave the plugin out.
enabled = false
# Move a key, by the name of its action.
keys = { go = "H" }

# Settings of the plugin's own, which gh-tui hands it. The herdr plugin's S starts this review.
[plugin.herdr.settings]
review = { agent = "claude", skill = "rust-review" }

[unread]
# The fields whose change makes an item unread. The default is ["status"].
fields = ["status", "labels"]
# What reads an item: "details" (the default), opening its details or its page, or
# "key", only u.
read_when = "details"
# Say in the bottom row what a read of GitHub changed. true is the default.
notify = true

# A view of your own, or one that replaces the default view of its name. See Views.
[view.waiting]
filter = "is:pr requested:@me"
columns = ["number", "title", "author", "updated"]

[views]
# These tabs come first, in this order. The others follow.
order = ["inbox", "waiting"]

[units]
# Merged work stays as Done this long, such as "36h" or "7d". "0d" turns that off. The
# default is "3d".
keep_done = "3d"
# Pull requests in a stack that close no issue join the stack's unit, when only one
# unit in the stack has an issue. The default is false.
join_stacks = false

# A field of your own, which `e` and `gh-tui set` set. On "pr" or "issue"; without `on`,
# both.
[field.risk]
on = "pr"
description = "How much could this change break?"
# A field with options and no type is a select field.
options = [
  { id = "low",    color = "green" },
  { id = "medium", color = "yellow" },
  { id = "high",   color = "red" },
]
# How long a value lasts: "change" (the default), "push", "never" or a date.
until = "push"

# The types are select, tags, scale, number, text and yes/no.
[field.effort]
on   = "issue"
type = "scale"
min  = 1
max  = 5

# A field for one repository, in place of the one with the same key.
[repo."OWNER/NAME".field.effort]
on   = "issue"
type = "number"

# A status rule of your own, just before the first shipped rule that gives
# author_responded. See docs/fields.md.
[[field.status.extra]]
before = "author_responded"
when   = "is:pr decision:changes_requested responded:yes checks:failing"
then   = "changes_requested"
```

One read of a repository with 60 open pull requests costs about 60 of GitHub's 5,000 API
points an hour. Once a view that can show issues has opened, each read costs about 3 more
per 50 open issues, and opening a page about 1 for each pull request or issue on it. Work shows units, which are made of
issues, so gh-tui reads them from the start, and the pull requests merged within
`keep_done`, for about 1 point more.

## Limitations

- gh-tui can open an issue and assign you to an issue or pull request. It cannot request a
  review, assign someone else, comment or close. GitHub assigns you only if you have write
  access to the repository.
- One repository per session.
- A pull request is stacked on another only through its base branch. A dependency stated
  in prose is not seen.
- Linux only: a link opens with `xdg-open`.
- `y` puts the link on the clipboard with OSC 52, which most terminals take. Inside tmux
  it needs `set -g set-clipboard on`.
- With more than 50 review threads on a pull request, the thread counts cover the first 50.
- The issue rules see an issue's latest 30 comments, and an issue's page its first 100.
- A pull request's page reads the latest 100 of its comments, reviews and commits, its
  first 50 review threads and the first 20 comments of each. It says how many earlier ones
  are only on GitHub.
- Fix Open trusts GitHub's closing references. A pull request that only mentions the issue
  does not count, and one in another repository is not listed.
- The page does not show SVG pictures, `:emoji:` shortcodes or videos, and its links
  cannot be clicked.

## Development

```
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

`tests/fixtures/rocket.json` is a made-up GitHub answer with a pull request for every
status and one stack, `tests/fixtures/issues.json` one with an issue for every issue status,
`tests/fixtures/merged.json` one with pull requests merged lately,
`tests/fixtures/issue-88.json` the text and comments of one issue, and
`tests/fixtures/pull-104.json` the conversation of one pull request, for their pages.
`tests/ui.rs` drives the TUI with keys and clicks through ratatui's `TestBackend` and reads
the screen it draws. The `render` example draws it the same way and prints the frame, as
text or, with `--ansi`, in color for a terminal. Its records file has notes, and an inbox
from which #105, #113 and issue #97 come out unread. It opens on Work, and `v` with
`text:NAME` and `Enter` picks another view. `--config FILE` reads a config file, for its
views:

```
cargo run --example render -- --keys "Enter"
cargo run --example render -- --size 132x60 --keys "j j j j j j j Enter ]"
cargo run --example render -- --size 80x24 --ansi --keys "v text:stacks Enter"
cargo run --example render -- --light --ansi --keys "v text:mine Enter n text:Fixed. Ctrl+s"
cargo run --example render -- --plugins tests/fixtures/plugins --keys "v text:mine Enter Enter"
cargo run --example render -- --size 132x50 --keys "v text:issues Enter j j j j j p"
cargo run --example render -- --size 132x50 --keys "v text:stacks Enter / text:frames Enter p z"
cargo run --example render -- --keys "j j j j j j j j Enter e Down Down Tab Enter R"
```

The README's screenshots are such frames printed with `--ansi` in kitty, JetBrains Mono at
16 pt. `--pictures` asks the terminal how it shows pictures, so that the page's are drawn
as kitty graphics rather than in half blocks:

```
cargo run --example render -- --ansi --pictures --size 132x48 --keys "v text:issues Enter j j j j j p"
```

`tests/fixtures/plugins/fake` is a plugin in `sh` for the tests, with no dependencies.

## License

[MIT](LICENSE)
