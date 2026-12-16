# notes-dir plugin

Reads the notes kept for a pull request or an issue in a folder outside gh-tui, such as the
reviews, drafted comments, patches and logs an agent writes there:

| Item | Folder |
|---|---|
| Pull request #114 of `Acme/rocket` | `~/notes/projects/acme/rocket/PR-114/` |
| Issue #93 of `Acme/rocket` | `~/notes/projects/acme/rocket/Issue-93/` |

The owner's folder is in lowercase. The repository's folder is matched ignoring case, so
`Rocket/` works too. `GH_TUI_NOTES_ROOT` moves the root from `~/notes/projects`; set it in
the environment gh-tui starts in.

- **The `≡` column** marks each pull request and issue whose folder has files. It is one
  mark in one colour, and says only that there are notes.
- **The details** have a row with how many files there are and when the newest was written.
  Under it come the files in the reader's order, up to 8, each with its age, and a last row
  counts the files that are not text, such as pictures.
- **`N`** opens the folder's text files in a reader over everything, one file to a tab.
  On an item with no folder, the key bar names the folder it looked in.

## Install

It needs bash, [jq](https://jqlang.org), and GNU `find` or bfs.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/notes-dir" ~/.config/gh-tui/plugins/notes-dir
```

Without it, gh-tui has no `N` and no `≡` column. Work, My move and Reviewing show the
column, as do the views whose `columns` have `"plugin.*"`.

## The reader

- Every text file in the folder is a tab, hidden files left out. The files at the top of
  the folder come before those in subfolders, Markdown before other text in each, then
  newest first. A file in a subfolder is named with its folder, as `lanes/soundness`.
- Markdown is rendered as the preview renders it, with the pictures it links to read from
  beside it. Any other text, such as a `.patch`, a `.rs` or a `.log`, shows as code coloured
  by its extension.
- A file is text when its first 8 KB holds no NUL byte and reads as UTF-8. A file over 1 MB
  shows its first 1 MB and says where it was cut.

| Key | Action |
|---|---|
| `Tab` `Shift+Tab` | The next file, or the one before, round the ends |
| `1` to `9` | That file |
| `j` `k` `Space` `PgUp` `PgDn` `g` `G` | Scroll. Each file keeps its place while the reader is open |
| `t` | Light or dark |
| `e` | Edit the file in `$VISUAL` or `$EDITOR`. gh-tui reads it again when the editor exits |
| `n` | Write a note on the item |
| `y` | Copy the file's path |
| `o` | Open the file with the system's opener |
| `Esc` `q` `N` | Close the reader |

When the tabs do not all fit, the tab row slides to keep the open one on screen and counts
the ones cut off at each end. A file that changes on disk while the reader is open is read
again and keeps its place. A new file shows the next time the reader opens.

## Units of work

In Work, My move and Reviewing, an issue and its pull request are one line. The plugin asks
for whole units, so:

- The line shows one mark, chosen by gh-tui: the pull request's that gives the unit its
  stage, else the issue's, else another pull request's. So `≡` shows when either folder has
  notes.
- The unit's details list each part's files under that part.
- `N` opens one reader with the files of every part: the issue's first, then each pull
  request's. Each tab is named with its item's number, as `#93 triage`, and the reader
  opens on the first file of the part in focus.

## What it does

It reads the files on disk and never uses the network. `show`, every 10 seconds and when
gh-tui reads GitHub, looks in the folder of each open pull request and issue. `open` replies
with the text files of the item, or of every part of the unit, sorted as above, up to 50.
