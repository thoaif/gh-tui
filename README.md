# gh-tui

Review status of a GitHub repository's open pull requests, in the terminal: which have no
review, which are waiting on a reviewer or on the author, and which are stacked on which.

It is a [ratatui](https://ratatui.rs) app in [Catppuccin](https://catppuccin.com) colors:
Mocha in the dark theme, Latte in the light one.

> **Status: early.** It reads GitHub. The one change it makes there is to assign you to a
> pull request, and it asks first.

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

`gh-tui list` prints the same pull requests as text or JSON.

## What it shows

**List** is a table of the open pull requests that are not drafts. Above it, a strip splits
them by status, and the tiles count each status and filter the table. On a narrow terminal
the tiles fold into one line, and the table drops the columns about people first.
**Stacks** draws, for each base branch, the chains of pull requests based on each other as a
tree, then the ones with nothing stacked on them. A pull request the filters leave out is
drawn faint there, so a chain stays whole.

Selecting a pull request opens a panel with the facts its status rests on, its reviews,
review threads, checks and place in its stack, and the note someone wrote about it. From
110 columns the panel sits beside the list; on a narrower terminal it covers the list.

![Stacks: a chain of three pull requests on main drawn as a tree, then the ones with nothing stacked on them](docs/screenshots/stacks.png)

### Statuses

The first rule that matches gives the status:

| Status | Glyph | Rule |
|---|---|---|
| Review Addressed | `◆` | GitHub's review decision is "changes requested", and since the last request for changes the author has both pushed a commit and replied. |
| Changes Requested | `▲` | GitHub's review decision is "changes requested", and the author has not done both. |
| Review Requested | `●` | A review is requested and still open. |
| Reviewed | `✓` | Someone other than the author has a standing review. |
| Not Reviewed | `○` | None of the above. |

Each status has its own color and its own glyph, and its name is always printed. The colors
alone do not hold up for color-blind readers. Needs reading is `◐`.

### What the rules cannot know

gh-tui keeps three kinds of content apart:

| Kind | Examples | Where it comes from |
|---|---|---|
| Facts | title, reviews, requested reviewers, head commit, threads | GitHub (`src/github.rs`) |
| Derived | the statuses, the stacks, the counts | pure rules (`src/rules.rs`) |
| Read | a note, and a verdict on what is still outstanding | a person or an agent (`src/records.rs`) |

Two statuses rest on a rule that stands in for a judgment. Review Addressed cannot tell a
reply that fixes the points from one that disagrees. Reviewed says nothing about what a
comment review asks for, because a comment review carries no verdict. Pull requests with
one of these and no verdict yet are counted under **Needs reading**. An approval is the
reviewer's own verdict, so an approved pull request does not need reading.

## Notes and verdicts

Press `n` on a pull request to write a note and a verdict: what is still outstanding is
`none`, `some` or `blocking`.

![Writing a note on #104, with the verdict Nothing picked](docs/screenshots/note.png)

The same record can be written from the command line, so an agent or a script can do the
reading:

```
gh-tui list --json --needs-reading
gh-tui note 123 --basis TOKEN --verdict some --text "Two of three threads are fixed." --by NAME
gh-tui note 123 --clear
```

`TOKEN` is the `basis` that `list --json` printed for the pull request. It names the commit
and the latest review or comment that were read. When the pull request moves on, the record
is shown as stale and the pull request needs reading again. A record is never dropped by
itself. [docs/reading-prs.md](docs/reading-prs.md) is the procedure for an agent.

Records are kept in `~/.local/share/gh-tui/OWNER/NAME.json`. A TUI that is open shows a
record written from the command line within a few seconds.

## Plugins

A plugin is a program that adds keys, asks you to pick from a list (a popup that you
search as in fzf, and that fills in as slower sources answer), draws one character in each
pull request's row and one row in its details, and keeps a little JSON about each pull
request. It is a folder in
`~/.config/gh-tui/plugins/` with a `plugin.json`, in any language.
[docs/plugins.md](docs/plugins.md) is the protocol.

![A plugin asking which workspace to use, searched with "ro", while one machine did not answer](docs/screenshots/picker.png)

[`plugins/herdr`](plugins/herdr) links a pull request to a [herdr](https://herdr.dev) tab:
`h` goes to the tab, or asks which workspace to make one in, on any machine saved in herdr.
Its column shows what the agent there is doing.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/herdr" ~/.config/gh-tui/plugins/herdr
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
| `o` | Open the pull request in the browser |
| `y` | Copy its link, with OSC 52 |
| `n` | Write a note and a verdict (`←` `→` pick the verdict, `Tab` goes to the note, `Ctrl+S` saves, `Esc` drops it) |
| `a` | Assign yourself on GitHub, after you say yes (`y` or `Enter` assigns, `n` or `Esc` does not) |
| `1` to `5` | Show one status |
| `6` | Show what needs reading |
| `0` | Show all |
| `m` | Only pull requests that involve you |
| `t` | Next target branch |
| `/` | Search title, author or number as you type (`Enter` keeps it, `Esc` clears it) |
| `Tab` | Switch between List and Stacks |
| `r` | Read GitHub again |
| `?` | The list of keys |
| `q` or `Ctrl+C` | Quit |

A plugin's keys come after `n` in the key bar, under the plugin's name, and in the `?`
list. A plugin cannot take one of the keys above.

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

[repo."OWNER/NAME"]
# Pull requests into these branches are left out.
skip_bases = ["release/1.x"]
# List drafts too.
include_drafts = false
# Reviews by these logins do not count.
ignore_reviewers = ["some-review-bot"]

[plugin.herdr]
# Leave the plugin out.
enabled = false
# Move a key, by the name of its action.
keys = { go = "H" }
```

One read of a repository with 60 open pull requests costs about 60 of GitHub's 5,000 API
points an hour.

## Limitations

- Apart from assigning you, it cannot change a pull request: it cannot request a review,
  assign someone else, comment or close. GitHub assigns you only if you have write access
  to the repository.
- One repository per session.
- A pull request is stacked on another only through its base branch. A dependency stated
  in prose is not seen.
- Linux only: a link opens with `xdg-open`.
- `y` puts the link on the clipboard with OSC 52, which most terminals take. Inside tmux
  it needs `set -g set-clipboard on`.
- With more than 50 review threads on a pull request, the thread counts cover the first 50.

## Development

```
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

`tests/fixtures/rocket.json` is a made-up GitHub answer with a pull request for every
status and one stack. `tests/ui.rs` drives the TUI with keys and clicks through ratatui's
`TestBackend` and reads the screen it draws. The `render` example draws it the same way and
prints the frame, as text or, with `--ansi`, in color for a terminal:

```
cargo run --example render -- --keys "j j Enter"
cargo run --example render -- --size 80x24 --ansi --keys "Tab"
cargo run --example render -- --light --ansi --keys "n Right Tab text:Fixed. Ctrl+s"
cargo run --example render -- --plugins tests/fixtures/plugins --keys "Enter"
```

`tests/fixtures/plugins/fake` is a plugin in `sh` for the tests, with no dependencies.

## License

[MIT](LICENSE)
