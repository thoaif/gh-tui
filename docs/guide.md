# gh-tui user guide

- [Get started](../README.md#get-started) · [Keys](#keys) · [Views](#views) · [Filters](#filters)
- [Units of work](#units-of-work) · [Todos](#todos) · [Inbox](#inbox) · [Item pages](#item-pages) · [Notes](#notes)
- [Config](#config) · [Plugins](#plugins) · [Limitations](#limitations) · [Development](#development)

## Running gh-tui

Run `gh-tui` in a checkout with a GitHub `origin` remote or pass `-R OWNER/NAME` to
choose a repository. Use `gh auth login` to sign in and set `GH_HOST` for GitHub
Enterprise. For a local build, run `cargo install --locked --path .` from the gh-tui
checkout. The Nix flake includes `gh` and `git` and exposes `packages.${system}.default`.

The TUI shows the last snapshot for this repository and account while it refreshes
from GitHub. It keeps your selection if the item is still listed. Until GitHub answers,
opening an item leaves its read state alone and plugins wait for fresh data. Snapshots
live in `~/.cache/gh-tui/snapshots`. gh-tui skips them when `gh` uses `GH_TOKEN` or
`GITHUB_TOKEN` because it can’t identify the account offline.

Press `r` to refresh. The default interval is five minutes. Set `refresh_minutes = 0`
in [config](#config) to refresh manually. The header shows your remaining API points.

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
| `e` | Rename a todo or [set a field or status](fields.md#in-the-tui) on an issue or pull request |
| `R` | [Make a rule](fields.md#make-a-rule-from-an-item) from a manual value. Use `Space` to select conditions and `Enter` to save |
| `a` | Assign yourself on GitHub, after you say yes (`y` or `Enter` assigns, `n` or `Esc` does not) |
| `u` | Mark the pull request or issue read, or unread again |
| `1` to `9` | Filter by the corresponding tile (stage, status or Quiet) |
| `0` | Show all |
| `m` | Only the pull requests or issues that involve you, or the units you have a part in |
| `t` | Next target branch (views with pull requests) |
| `l` | Next label, most used first (views with issues) |
| `Ctrl+F` | [Search the repository](#repository-search) for issues and pull requests in any state |
| `/` | Search or [filter](#filters) the current view as you type. `Enter` keeps the search and `Esc` clears it |
| `Tab` | The next view (`Shift+Tab` goes back) |
| `v` | Pick a view |
| `s` | Sort the view by one of its columns |
| `i` | Go to the issue the pull request will close |
| `f` | Go to the pull request that will close the issue |
| `p` | Open the [page](#item-pages) for the selected GitHub item or unit |
| `r` | Read GitHub again |
| `?` | The list of keys |
| `q` or `Ctrl+C` | Quit |

In a view of units, `n`, `a`, `o`, `y` and `p` act on the part of the selected unit in
focus, and `t`, `l`, `i` and `f` do nothing.

Click a tab, tile, filter, row or shortcut to use it. Double-click a GitHub item to open
it in the browser. The mouse wheel scrolls the list or panel under the pointer.

### Repository search

Press `Ctrl+F` in any list. Type words from the title, such as `star tracker`, or a
number like `88` or `#88`, then press `Enter`. gh-tui asks GitHub directly, so the
current view, its filters and the age of an item don’t limit the search.

Each result shows its number, type, state and title. For a pull request, **Closed**
means it was closed without merging. Use `↑` and `↓` to select a result and `Enter` to
open its conversation. GitHub returns up to 100 matches at a time. When there are
more, press `End` and `Enter` to load the next page. If the count shows only part of
the results and there’s no next page, try more specific words.

Like `gh-tui preview`, the conversation is read-only and leaves the inbox unchanged.
Press `Esc` to return to the results, `Ctrl+U` to clear the query, or `Esc` again to
return to the list.

### Page keys

| Key | Action |
|---|---|
| `Tab` `Shift+Tab` | Switch to the next or previous tab |
| `1` to `9` | Open a tab by number |
| `j` `k` `Space` `PgUp` `PgDn` `g` `G` | Scroll the open tab |
| `Ctrl+D` `Ctrl+U` | Half a page down or up |
| `/` | Type a search and press `Enter`. `n` and `N` jump to the next and previous matches. `Esc` ends the search |
| `Enter` | Hide or show the details, or a file's contents |
| `J` `K` | Jump between sections in a file or scroll the details in a conversation |
| `[` `]` | The conversation of the other part of a unit |
| `z` | Unfold a pull request's resolved threads and bots' comments, or fold them |
| `e` | On a file, edit it in `$VISUAL` or `$EDITOR`. On the conversation, set a field by hand |
| `o` | On a file, open it with the system's opener. On the conversation, open it on GitHub |
| `y` | On a file, copy its path. On the conversation, copy its link |
| `n` | Write a local note |
| `u` | Toggle read state |
| `t` | Switch between light and dark themes |
| `Esc` `q` `p` | Back to the list |

A plugin's keys work on the page too, on the item of the open tab, unless the page uses the
key. The key of a plugin's `preview` action, such as notes-dir's `N`, goes to the first of
its files kept for that item.

On a pull request's [Files tab](#changed-files), the usual scrolling, search and
tab keys work. The following keys act on the diff. Editing with `e` is disabled.

| Key | Action |
|---|---|
| `J` `K` | Jump to the next or previous file |
| `}` `{` | Jump to the next or previous hunk |
| `c` `C` | Jump to the next or previous thread, wrapping around and unfolding resolved threads |
| `v` | Mark the file viewed on GitHub or clear the mark |
| `z` `Z` | Fold or unfold the current file or all files |
| `s` | Switch between unified and split views for the session |
| `d` | Choose all commits, changes since review or a single commit |
| `Enter` | Show or hide the files panel |
| `o` `y` | Open the file on GitHub or copy its path |
| `r` | Reload files from GitHub |

## Views

Use `v` to pick any view, including tabs that don’t fit on screen. Each view keeps its
own filters, selection, scroll position and sort order. The first tab opens at startup.

| View | Filter | What it shows |
|---|---|---|
| Work | `is:unit` | Local todos, issues with their pull requests, and standalone pull requests |
| Inbox | `is:unread` | New items and status changes, most recent first |
| My move | `is:unit next:@me` | The units whose next move is yours, whether you implement or review |
| Reviewing | `is:unit role:reviewer` | Work you’ve reviewed or been asked to review |
| Mine | `involves:@me` | Pull requests and issues involving you, most recently updated first |
| Stacks | `is:pr` | Pull requests grouped by base branch, with dependencies shown as trees |
| Issues | `is:issue` | The open issues |

Select a numbered tile to narrow the list. Its count reflects the other filters.
In mixed views, issue statuses share tiles with the pull request statuses for the
same next action. For example, Needs Reply shares a tile with Author Responded.
In Stacks, filtered ancestors stay dimmed so you can trace the whole chain.
`Esc` clears the filters you added and leaves the view’s own filter in place.

### Custom views

Define a tab in [config](#config). This example lists requests for your review, oldest
first, with a count of unread items.

```toml
[view.waiting]
filter = "is:pr requested:@me"
# Fields, in the order the columns show. "plugin.*" is the column of each plugin.
columns = ["number", "title", "status", "author", "updated"]
# Hide these columns in order on narrow terminals.
drop = ["author", "status"]
# A field to sort by. "-updated" puts the latest first.
sort = "updated"
# The select or yes/no fields whose values the tiles count.
tiles = "status"
# Count matching items beside the tab name.
badge = "is:unread"
# "table", or "stacks" for the trees of the Stacks tab, which need is:pr in the filter.
layout = "table"
# Set this to true to hide the tab.
hidden = false
```

- A custom view replaces a default view with the same name. To hide it, set just
  `hidden = true`. Leave at least one view visible.
- `[repo."OWNER/NAME".view.NAME]` replaces the view for one repository.
- Set `order` under `[views]` to put tabs first. The remaining defaults follow in the
  order above, then any additional views in file order.
- Default views of pull requests exclude drafts and branches in `skip_bases` unless
  configured otherwise. Views of units keep drafts and skipped branches. Custom
  views use exactly the filter you write. Use `-is:draft` to exclude drafts.
- Use `is:unit` for a view of units. Without a kind restriction a view can include both
  pull requests and issues. See [field names](fields.md) and [more examples](examples/config.toml).

## Filters

Press `/` in a list or use `gh-tui list --filter`. Plain words match the title, author,
number or labels, ignoring case. Quote phrases and values with spaces. Separate
conditions with spaces to require all of them. A leading `-` excludes matches and
commas give alternatives within a condition.

```sh
gh-tui list --filter 'is:pr status:changes_requested'
gh-tui list --filter 'is:issue label:bug,ui no:assignees'
gh-tui list --filter 'involves:@me updated:<7d'
gh-tui list --filter 'is:pr base:main -author:@me "flaky test"'
gh-tui list --view issues --filter 'label:bug' --json
gh-tui list --json --filter 'is:unread was:author_responded'
```

| Type | Fields | Matches | Example |
|---|---|---|---|
| Text | `title`, `note`, `base` | A case-insensitive substring, or the full branch name for `base` | `title:login` |
| People | `author`, `assignees`, `requested`, `reviewed_by`, `involves` | A login, or `@me` for you | `assignee:@me` |
| Select | `status`, `was`, `notes`, `kind` | An option, by its id or its name | `status:"Changes Requested"` |
| Tags | `labels`, `role` | One of the labels, whole | `label:bug` |
| Number | `number`, `comments` | That number, or with `>`, `>=`, `<` or `<=` | `comments:>=3` |
| Time | `updated`, `changed` | How long ago, with `<` or `>`, in `min`, `h`, `d` or `w` | `updated:<7d` |
| Yes/no | `draft`, `quiet`, `started` | `yes` or `no` | `draft:no` |
| Refs | `fixes`, `depends_on` | A number | `fixes:108` |

- `label`, `assignee` and `fix` are aliases for `labels`, `assignees` and `fixes`.
  [Custom fields](fields.md#fields-of-your-own) compare by type too, as in `effort:>=3`.
- Use `is:pr`, `is:issue` or `is:unit` for the item kind, `is:unread` or `is:read` for
  read state, and `is:draft` or `is:quiet` for yes/no fields. `has:FIELD` and `no:FIELD`
  test whether a field has a value.
- `@me` means the signed-in user. Quoted values such as `"@me"` and `"7d"` are literal.
  `involves` includes the author and assignees, plus requested and standing reviewers
  on pull requests or recent commenters on issues.
- `was` is the status an unread item had when you last read it. `changed` is when gh-tui
  last saw a change that made it unread.

By default, `list` prints pull requests. `--issues` prints issues. With a filter, the
command lists the kinds of items the query can match. JSON output has `prs`, `issues`
or both. A view or query that selects only units uses [unit output](#units-of-work).

`gh-tui list` runs no plugins. A filter or sort that needs a live plugin gives an error before
`list` reads GitHub or changes the inbox. Plugin columns, badges and tiles alone are fine.

## Units of work

Work, My move and Reviewing group each issue with the pull requests that close it.
GitHub supplies closing references such as `Closes #95` in the description or a link
in the sidebar. A pull request that closes two issues joins them in one row. A
`+1` in the Issue ← PR column means the row has another item.

A standalone pull request or local todo gets its own row. A closed issue stays in the
row while another pull request is open. Merged work and completed todos stay visible
as Done for three days by default. Change `keep_done` in [config](#config) to adjust this.

Press `Enter` to see the [rules for Stage and Next](fields.md#stage-and-next) and
the details of each part. Focus starts on the part with the next move. Use `[` and
`]` to switch parts before acting on one. Opening details or pressing `u` affects
the read state of the whole unit.

### Link a pull request locally

If a pull request works on an issue without closing it, link them in your local records.
`link` works offline, so check both numbers yourself.

```sh
gh-tui link 104 95            # #104 works on #95
gh-tui link 104               # print the issues #104 is linked to
gh-tui link 104 95 --remove   # remove that link
gh-tui link 104 --remove      # remove every link of #104
```

Set `join_stacks = true` in `[units]` to group the rest of a stack with its issue.
Stacks that span multiple units with issues stay separate.

### List units

Use [prefixes](fields.md#units-of-work) to filter by a unit’s parts. For example,
`pr.requested:@me` checks the open pull requests and `todo.by:@me` checks who added
the original todo. `is:todo` selects open local todos. `has:todo` also finds linked
or completed todos still in the view.

```sh
gh-tui list --units
gh-tui list --units --filter "role:reviewer pr.requested:@me"
gh-tui list --units --filter "has:merged no:pr no:issue"
gh-tui list --units --filter "is:todo todo.by:@me"
gh-tui list --units --filter "has:todo todo.note:gimbal"
gh-tui list --view my_move
```

Unit listings leave the inbox unchanged and support text output only. To find unread
units, filter by `is:unread`.

## Todos

Press `c` in Work to add a private todo. Type a title on the first line. Press `Enter` to
add a note, or `Ctrl+S` to save right away. `Esc` cancels. Your todo appears in Work and
My move, with Next set to `you`. It never appears in the Inbox.

- `Enter` shows the note, who added the todo and when. Use `n` to edit the note and `e` to
  change the title.
- `x` marks it Done. Press `x` again to reopen it. After [`keep_done`](#config) it leaves
  Work. You can still find it with `gh-tui todo list --all` and reopen it with `gh-tui todo done T3 --undo`.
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
gh-tui todo issue T3             # publishes the title and note immediately
gh-tui todo link T4 95           # an issue you opened another way
gh-tui todo link T4 --remove
gh-tui todo remove T4
```

`add` prints the new id. Without `--by`, it uses the login available from gh’s local
configuration. If the login is unknown, `@me` keeps the todo in My move even after you sign in.
An open TUI checks for edits every two seconds. When a new link points to an issue
missing from its list, the TUI refreshes its open issues.
`gh-tui todo list --json` returns an array with `id`, `title`, `note`, `by`, `at`, `done` and `issue`.

Linking copies the todo’s note after any existing issue note. Use an issue number from
this repository. The command works offline, so it cannot check the number on GitHub.
Once linked, the todo follows the issue and its pull requests. Removing the link or
the todo leaves the issue and its note alone. If GitHub’s reply was lost, check for the
issue and link it before trying to create it again.

Todos live under `todos` in `~/.local/share/gh-tui/OWNER/NAME.json`. Each repository has
its own `next_todo` counter. T3 is separate from #3, and removing it never frees its id.
Upgrade every copy of gh-tui that writes these records before adding todos. Older versions
drop fields they don’t recognize when they save.

## Inbox

The first refresh starts with everything read. After that, new items and changes to
[status](fields.md#statuses) appear in Inbox with a blue dot. A change counts even if
the status changes back. The bottom row reports changes for ten seconds or until you
press a key. Each item shows its previous status and when gh-tui detected the change.

Opening the details or page marks an item read by default. Use `u` to toggle it.
In Inbox, a row you read stays in place without its dot until you leave the view.
`gh-tui preview` leaves read state alone. Listing pull requests or issues from the
CLI updates the inbox just like refreshing in the TUI.

```sh
gh-tui list --unread
gh-tui list --json
gh-tui mark 105 --read
gh-tui mark 105 --unread
```

`mark` works offline. In JSON, `unread` indicates a new or changed item. `was` holds
its previous status, or `null` for new or read items. The local records file keeps
each item’s kind, last observed values (`seen`), previous values (`was`), and
`changed` and `read` timestamps in `inbox`. Closed items leave this map.

To watch other fields, change `[unread]` in [config](#config). A newly watched field
starts as read. You can’t watch `was`, `changed`, plugin marks, live plugin fields or
rules that depend on them.

## Item pages

Press `p` on a GitHub item to open its conversation. A unit has a conversation for
each open issue and pull request. Each pull request has its own **Files** tab
immediately after its conversation. Files from [plugins](#plugins) come last for each item.
Each tab remembers its scroll position. `[` and `]` move between conversations.
At 110 columns or wider, details appear alongside the conversation. Press `Enter`
to toggle the panel. See [page keys](#page-keys) for search and navigation.

- Issue pages render Markdown, including task lists, tables, highlighted code,
  alerts, images and Mermaid diagrams.
- Pull requests show the description, branches, checks and review history. Each
  review thread includes the relevant lines of code, suggestions and replies.
  Press `z` to unfold resolved threads and bot activity. Click a thread's
  `path:line` to jump to the line in **Files**.
- A [local note](#notes) appears where you wrote it in the timeline. New replies
  to earlier threads are marked `new`.
- On a file tab, the side panel lists sections and checklist progress, or files and
  line counts for a patch. Click a heading or use `J` and `K` to move between sections.

Run `gh-tui preview NUMBER` for a single item, including a closed issue or merged
pull request. Press `Tab` or `Shift+Tab` to move between the conversation, changed files and files
from plugins such as [notes-dir](../plugins/notes-dir). The preview calculates status
from the item alone and leaves its read mark unchanged. It uses the built-in reader
with editing and plugin keys disabled.
Press `q` or `Esc` to exit.

### Changed files

Press `Tab` from a pull request's conversation to load its diff. Each file's bar stays
at the top while you scroll. Review threads appear under their lines. Click a
resolved thread to expand it. Outdated threads stay in the conversation.

Press `d` and choose **Since your review** to see what the author changed after
your last submitted review. On your own pull request, this starts at the latest
review by someone else. The picker explains when no review is available or a
force push has separated the two histories. You can also pick a single commit.
Threads appear only where their line numbers still apply.

`v` changes your personal **Viewed** mark on GitHub immediately, in every range.
Marking a file folds it and moves to the next unviewed file. A check mark means
viewed and `◐` means the file changed since you viewed it. The standalone preview
and repository search pages are read-only.

Viewed files, deletions and files with more than 400 changed lines start folded.
Press `z` to unfold one. For a binary file or a missing patch, press `o` to open
the file on GitHub. GitHub returns up to 3,000 files for a pull request and 300
for a comparison. The summary flags results that reach those limits.

Click a file in the right panel to jump to it. Below 110 columns, press `Enter`
to show the panel over the diff. Split view hides the panel when it needs the
space and uses unified view below 120 columns. New and deleted files always use
one column. See [page keys](#page-keys) for navigation.

### Pictures and diagrams

The [Markdown renderer](../crates/ratatui-gfm) supports kitty graphics, Sixel and
iTerm2 images. Other terminals display images in half blocks and Mermaid diagrams
as text. For graphics inside tmux, set `set -g allow-passthrough on`.

gh-tui uses image URLs from GitHub’s HTML and caches downloads under
`~/.cache/gh-tui/pictures`. [merman](https://crates.io/crates/merman) renders
Mermaid diagrams locally in Rust.

### Notes drawn by Neovim

Set `neovim = ["nvim"]` in [config](#config) to open plugin files in an embedded
Neovim 0.12 or newer. The conversation still uses gh-tui’s renderer. If Neovim is
unavailable or exits, gh-tui displays the files itself.

- Each page runs one Neovim instance with a buffer per file. Use `:w` to save
  before leaving the page. Closing the page discards unsaved changes.
- Neovim handles editing, navigation and your mappings. `Tab` and `Shift+Tab` switch
  tabs. `Esc` in normal mode returns to the list. The outline tracks the cursor.
- gh-tui passes `--embed` and sets `vim.g.gh_tui` before your config loads. You can
  supply a wrapper with its own `NVIM_APPNAME`. The background follows the page
  theme. Use `t` on the conversation tab to toggle it.
- Pictures in Neovim require a plugin that supports kitty Unicode placeholders,
  such as snacks.image, and a compatible terminal.

## Notes

Press `n` to write a private note on an issue or pull request. Save with `Ctrl+S`
or cancel with `Esc`. Terminals with the kitty keyboard protocol also accept
`Ctrl+Enter`. The Notes column changes from `noted` to `stale` after a new commit,
review or comment on a pull request or a new comment on an issue. The note stays
available in the details.

For scripts, replace `TOKEN` with that item’s `basis` from the JSON listing. This
records the state you read so gh-tui can tell when a note is stale.

```sh
gh-tui list --json
gh-tui note 123 --basis TOKEN --text "Two of three threads are fixed." --by NAME
gh-tui note 123 --clear
gh-tui list --issues --json
gh-tui note 88 --basis TOKEN --text "Waiting on #108."
```

Notes, todos, links and field values live in `~/.local/share/gh-tui/OWNER/NAME.json`.
An open TUI picks up changes within a few seconds. To track structured information
such as effort or whether a review was addressed, [set a field](fields.md#setting-a-value).

## Config

Create `~/.config/gh-tui/config.toml`, or pass `--config FILE` to use another file.
All settings are optional. Start with the [example config](examples/config.toml)
or compare the [built-in views and rules](../src/defaults.toml).

```toml
refresh_minutes = 5      # 0 disables automatic refresh
theme = "dark"           # Catppuccin Mocha, or "light" for Latte
preview_theme = "dark"   # initial theme for item pages
diff_view = "unified"    # or "split" for side-by-side changes
quiet_days = 30          # 0 disables the Quiet flag
# neovim = ["nvim"]      # optional editor for file tabs

[repo."OWNER/NAME"]
skip_bases = ["release/1.x"]
include_drafts = false
ignore_reviewers = ["some-review-bot"]

[unread]
fields = ["status", "labels"]  # default is ["status"]
read_when = "details"          # "key" to mark read only with u
notify = true

[units]
keep_done = "3d"         # also accepts "36h" or "0d" to hide completed work
join_stacks = false

[views]
order = ["inbox", "my_move"]

[plugin.herdr]
enabled = true
keys = { go = "H" }

[plugin.herdr.settings]
review = { agent = "claude", skill = "rust-review" }
```

See [custom views](#custom-views), [custom fields](fields.md#fields-of-your-own)
and [adding rules](fields.md#adding-rules-to-the-shipped-ones). To try a change
locally, press `e` to override a status. Use `Tab` to choose how long it lasts.
Press `R` to turn a manual value into a rule, or run `gh-tui rules suggest` to
look for patterns across your overrides.

## Plugins

Plugins run as your user. Review the code before installing one. Each plugin lives in
its own folder under `~/.config/gh-tui/plugins/`. Its shortcuts appear in `?` alongside
the built-in keys, which take priority.

- [herdr](../plugins/herdr) links issues and pull requests to workspace tabs.
  Press `h` to open a tab, `A` to find an agent conversation or `S` to start a
  review with Claude Code or Codex.
- [notes-dir](../plugins/notes-dir) adds tabs for files in
  `~/notes/projects/OWNER/NAME/PR-NUMBER/` or `Issue-NUMBER/`. Press `N` to open the
  first file. A unit shows files from all its parts, starting with the issue.

The plugin READMEs include installation instructions. See the [plugin API](plugins.md)
to add commands, pickers, files or [live fields](plugins.md#live-fields).

## Limitations

- Each session follows one repository. A stack depends on base branches. Prose
  references don’t establish dependencies.
- The TUI can assign you to an item and create an issue from a todo after confirmation.
  It can’t submit comments, request reviews, assign someone else or close items.
- The issue rules use the latest 30 comments. The issue page shows the first 100.
- The pull request page reads the latest 100 timeline items (comments, reviews and
  commits), the first 50 review threads and the first 20 comments per thread. Thread
  counts cover those first 50 threads.
- Pages omit SVG images, emoji shortcodes and videos. Press `o` from the conversation
  to open links or view the full discussion on GitHub.
- Linux uses `xdg-open` to open links. Copying with `y` uses OSC 52. Inside tmux,
  enable `set -g set-clipboard on`.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

[`tests/ui.rs`](../tests/ui.rs) and the [render example](../examples/render.rs) drive
ratatui’s test backend with [sample data](../tests/fixtures) for `acme/rocket`.
Run the example without `--ansi` for plain text. Add `--light` to switch themes or
`--config FILE` to try custom views.

### Screenshots

The README uses dark kitty windows with JetBrainsMono Nerd Font Mono at 16 pt and
8 pt padding. Match the terminal width to `--size` and allow one extra row for
the trailing newline. Capture the frame without that extra row or the shell prompt.
For pictures, run the command directly in the terminal so it can detect the graphics
protocol.

```sh
# Work
cargo run --example render -- --ansi --size 120x24 --keys 'c text:Check_gimbal_limits_before_launch Ctrl+s j j j j j j'

# Review thread and local note
cargo run --example render -- --ansi --size 124x29 --keys 'v text:stacks Enter / text:frames Enter p G'
cargo run --example render -- --ansi --size 112x22 --keys 'v text:stacks Enter / text:frames Enter p n text:Check_that_a_mode_switch_clears_the_cache. Enter text:Ask_Bob_to_verify_the_gain_change.'

# Stack, issue list and issue page
cargo run --example render -- --ansi --size 132x27 --keys 'v text:stacks Enter j Enter'
cargo run --example render -- --ansi --size 124x26 --keys 'v text:issues Enter j j j j j'
cargo run --example render -- --ansi --pictures --size 120x50 --keys 'j j j j j p ['

# Workspace picker from the test plugin
cargo run --example render -- --ansi --size 114x23 --plugins tests/fixtures/plugins --keys 'v text:stacks Enter j j j j w text:rocket'
```
