# gh-tui

**Project management for GitHub, built around your workflow and tools.**

gh-tui brings issues, pull requests, local todos and notes together in your terminal.
Choose what each view shows, define your own status rules and use plugins to connect
the tools you already use.

![Work shows a local todo and issue #88 paired with pull request #108, waiting on cy](docs/screenshots/list.png)

## Get started

gh-tui runs on Linux and uses the [GitHub CLI](https://cli.github.com/) for authentication.
Sign in with `gh auth login`, then install with Cargo (Rust 1.95 or newer).

```sh
cargo install --locked --git https://github.com/thoaif/gh-tui
```

Run `gh-tui` in a Git checkout to use its `origin`, or `gh-tui -R OWNER/NAME` to choose
a repository. With Nix, you can run gh-tui directly.

```sh
nix run github:thoaif/gh-tui -- -R OWNER/NAME
```

## Find work and read reviews

In **Work**, each issue shares a row with the pull requests that close it.
**Stage** shows progress and **Next** shows whose turn it is.

- Press `v` to pick a view. Check **Inbox** for new items and status changes, **Mine**
  for everything you’re involved in, or **My move** for work waiting on you.
- Open **Reviewing** for pull requests you’ve reviewed or been asked to review.
  **Stacks** shows which pull requests build on each other.
- Press `Ctrl+F` to [search the whole repository](docs/guide.md#repository-search)
  by title or number, including closed issues and merged or closed pull requests.
- Press `/` to [filter the current view](docs/guide.md#filters). Try `pr.requested:@me` in
  **Work** or `label:bug no:assignees` in **Issues**.
- Move with `j` and `k`. Press `Enter` to see why an item has its status or `e` to
  override it locally. Press `p` to read the conversation, including review threads,
  images and Mermaid diagrams. On a pull request, press `Tab` to see the
  [changed files](docs/guide.md#changed-files) and `d` to see changes since your review.

![A review thread shows a suggested change and the author’s reply beside passing checks and the rule for Author Responded](docs/screenshots/review.png)

<details>
<summary>More screenshots of stacks, issues, notes and plugins</summary>

![Stacks shows that pull request #108 builds on #107 and #109 builds on #108](docs/screenshots/stacks.png)

![Issues shows which bugs need a reply and which have an open fix](docs/screenshots/issues.png)

![Issue #88 with a chart, a Mermaid diagram and a separate tab for pull request #108](docs/screenshots/preview.png)

![Writing a local note on pull request #104](docs/screenshots/note.png)

![A plugin lets you search local and remote workspaces for pull request #101](docs/screenshots/picker.png)

</details>

Press `n` to write a local note or `c` in **Work** to add a [todo](docs/guide.md#todos).
Save with `Ctrl+S`. Press `?` for [all keys](docs/guide.md#keys) or `q` to quit from the list.

> The TUI asks before assigning you to an item (`a`) or creating an issue from a todo
> (`I`). **`gh-tui todo issue T1` publishes that todo’s title and note immediately.**

## From the command line

```sh
gh-tui list --view my_move
gh-tui list --filter 'is:pr requested:@me' --json
gh-tui explain 104    # Show which status rules match
gh-tui preview 104    # Open the conversation without marking it read
```

## Customize gh-tui

Use [`~/.config/gh-tui/config.toml`](docs/examples/config.toml) to add [views](docs/guide.md#views),
change [status rules](docs/fields.md#statuses) or track your own [fields](docs/fields.md).
The [herdr](plugins/herdr) plugin starts reviews with Claude Code or Codex. Its
[trigger popup](plugins/herdr#choose-pr-triggers-in-a-popup) lets you send follow-up
prompts to a conversation when a PR changes.
[notes-dir](plugins/notes-dir) opens local files alongside the conversation.

[User guide](docs/guide.md) · [Plugin API](docs/plugins.md) · [Development](docs/guide.md#development) · [MIT license](LICENSE)
