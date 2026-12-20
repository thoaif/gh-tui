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
  Under it come the files in the order of the page's tabs, up to 8, each with its age, and
  a last row counts the files that are not text, such as pictures.
- **The item's page** (`p`) has a tab for each of the folder's text files, after the tab of
  the item's conversation. Beside it, the details mark the row of the file that is open,
  and a click on a row opens its tab.
- **`N`** opens the page on the first file. On an item with no folder, the key bar names
  the folder it looked in.

## Install

It needs bash, [jq](https://jqlang.org), and GNU `find` or bfs.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/notes-dir" ~/.config/gh-tui/plugins/notes-dir
```

It needs a gh-tui that knows the manifest's `preview` field, from #42 on: an older one
leaves the plugin out and says why. Without it, gh-tui has no `N` and no `≡` column. Work, My move and Reviewing show the
column, as do the views whose `columns` have `"plugin.*"`.

## The tabs

- Every text file in the folder is a tab, hidden files left out. The files at the top of
  the folder come before those in subfolders, Markdown before other text in each, then
  newest first. A file in a subfolder is named with its folder, as `lanes/soundness`.
- Markdown is rendered as the conversation is, with the pictures it links to read from
  beside it. Any other text, such as a `.patch`, a `.rs` or a `.log`, shows as code coloured
  by its extension.
- A file is text when its first 8 KB holds no NUL byte and reads as UTF-8. A file over 1 MB
  shows its first 1 MB and says where it was cut.

On a file's tab:

| Key | Action |
|---|---|
| `e` | Edit the file in `$VISUAL` or `$EDITOR`. gh-tui reads it again when the editor exits |
| `y` | Copy the file's path |
| `o` | Open the file with the system's opener, unless it could run as a program |
| `N` | The first file of the item whose tab is open |

See the [page shortcuts](../../docs/guide.md#page-keys). A file that changes on disk while the page is
open is read again and keeps its place. A new file shows the next time the page opens.

## Units of work

In Work, My move and Reviewing, an issue and its pull request are one line. The plugin asks
for whole units, so:

- The line shows one mark, chosen by gh-tui: the pull request's that gives the unit its
  stage, else the issue's, else another pull request's. So `≡` shows when either folder has
  notes.
- The unit's details list each part's files under that part.
- The unit's page has the files of every part: the issue's conversation and files first,
  then each pull request's. `N` opens it on the first file of the part in focus.

## What it does

It reads the files on disk and never uses the network. `show`, every 10 seconds and when
gh-tui reads GitHub, looks in the folder of each open pull request and issue. `open`, when
the page opens or `N` is pressed, replies with the text files of the item, or of every part
of the unit, sorted as above, up to 50, each with the number of the item it is kept for.
