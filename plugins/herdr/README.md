# herdr plugin

Links a pull request to a [herdr](https://herdr.dev) tab, on this machine or on a machine
saved in herdr. `h` goes to the pull request's tab. When it has none, `h` asks which
workspace to make it in, on any machine, and makes a tab named `#123` there. The `⌂` column
shows what the agent in the tab is doing.

| Mark | Meaning |
|---|---|
| `»` yellow | The agent is working. |
| `!` red | The agent is waiting on you. |
| `·` | There is a tab, and nothing in it needs you. |
| `?` | The tab was closed. `h` makes a new one. |
| none | No tab is linked, or its machine did not answer. |

The details have a row with the agent's state, the machine when it is not this one, the
workspace and the tab's name.

## Install

It needs bash, [jq](https://jqlang.org), `timeout` and herdr.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/herdr" ~/.config/gh-tui/plugins/herdr
```

## Link a tab you already have

Run this inside the tab, with `gh-tui` on your `PATH`. `-R` is needed only outside a
checkout of the repository. It links tabs on this machine only.

```
plugins/herdr/gh-tui-herdr link 123 [-R OWNER/NAME]
plugins/herdr/gh-tui-herdr unlink 123 [-R OWNER/NAME]
```

## What it does in herdr

- `h` focuses the linked tab, on the machine it is on. When there is none, or it was
  closed, it opens a picker with this machine's workspaces at once. The workspaces of every
  enabled machine in `herdr machine list` join as each machine answers; until then, the
  picker shows the machine with a spinner. Type to search, as in fzf. The tab is made in
  the workspace picked, in that workspace's folder.
- Each machine has 2 seconds to answer. One that does not shows as `✗ farm did not
  answer` at the bottom of the picker.
- Every 5 seconds it reads the tabs and workspaces of this machine and of each machine a
  pull request has a tab on. It changes nothing.
- A tab is matched by its ID only. After herdr restarts, an ID can name another tab; the
  details show the tab's name, so a wrong match is easy to see.
- Focusing a tab on another machine focuses it in that machine's herdr. Whether your herdr
  window then shows that machine depends on herdr.
