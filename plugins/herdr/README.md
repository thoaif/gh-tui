# herdr plugin

Links a pull request or an issue to a [herdr](https://herdr.dev) tab, on this machine or on
a machine saved in herdr. `h` goes to the item's tab. When it has none, `h` asks which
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

`h` works in every view: on the selected pull request or issue, and in a view of units of
work, on the part in focus.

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

## One tab for an issue and its pull request

An issue and a pull request that closes it are one piece of work. Say issue #12 has a tab,
and the agent in it opens pull request #130, which closes #12. `h` on #130 then asks with
"Use the tab of #12" first, above the workspaces. Picking it links #130 to that tab too.
This needs `gh-tui` on your `PATH`. It works the other way round as well, from an issue to
the tab of a pull request that closes it.

## The tab knows what it is for

A tab that `h` makes has these environment variables:

| Variable | Example |
|---|---|
| `GH_TUI_REPO` | `acme/rocket` |
| `GH_TUI_KIND` | `issue` or `pr` |
| `GH_TUI_NUMBER` | `12` |
| `GH_TUI_URL` | `https://github.com/acme/rocket/issues/12` |
| `GH_TUI_CONTEXT` | A few lines that say what the tab is for, below. |

```
This terminal tab was opened from gh-tui for issue #12 in acme/rocket (https://github.com/acme/rocket/issues/12).
Unless you are told otherwise, the work in this tab is about that issue.
Read it with: gh issue view 12 -R acme/rocket --comments
```

The text leaves out the title on purpose. Anyone who can open an issue writes its title,
and an agent may read this text as an instruction. The agent reads the title through `gh`
instead.

Only the shell that herdr starts in the new tab has the variables. A pane split in the tab
later does not, nor does a tab linked with `gh-tui-herdr link`. Whether herdr passes them to
a tab made on another machine has not been tried.

### Tell an agent

Neither Claude Code nor Codex reads a prompt from an environment variable, but both run a
hook when a session starts and add what it prints to the context. This command prints
nothing outside a tab that `h` made, so it is safe to run everywhere:

```sh
jq -n --arg c "${GH_TUI_CONTEXT:-}" 'if $c == "" then empty
  else {hookSpecificOutput: {hookEventName: "SessionStart", additionalContext: $c}} end'
```

- **Claude Code:** add it to `~/.claude/settings.json` as a `SessionStart` hook with the
  matcher `startup|resume|clear|compact`, so the context comes back after `/clear` and
  after compacting.
- **Codex:** add it to `~/.codex/hooks.json` as a `SessionStart` hook.

Another way is a wrapper that passes the text as a flag:
`claude --append-system-prompt "$GH_TUI_CONTEXT"`, or
`codex -c developer_instructions="$GH_TUI_CONTEXT"`. Codex's flag replaces any
`developer_instructions` in your config.

## What it does in herdr

- `h` focuses the linked tab, on the machine it is on. When there is none, or it was
  closed, it opens a picker with this machine's workspaces at once. The workspaces of every
  enabled machine in `herdr machine list` join as each machine answers; until then, the
  picker shows the machine with a spinner. Type to search, as in fzf. The tab is made in
  the workspace picked, in that workspace's folder.
- Each machine has 2 seconds to answer. One that does not shows as `✗ farm did not
  answer` at the bottom of the picker.
- Every 5 seconds it reads the tabs and workspaces of this machine and of each machine an
  item has a tab on. It changes nothing.
- A tab is matched by its ID only. After herdr restarts, an ID can name another tab; the
  details show the tab's name, so a wrong match is easy to see.
- Focusing a tab on another machine focuses it in that machine's herdr. Whether your herdr
  window then shows that machine depends on herdr.
