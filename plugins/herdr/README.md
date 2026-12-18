# herdr plugin

Links a pull request or an issue to a [herdr](https://herdr.dev) tab, on this machine or on
a machine saved in herdr. `h` goes to the item's tab. When it has none, `h` asks which
workspace to make it in, on any machine, and makes a tab named `#123` there. A tab you name
`#123` yourself, in a checkout of the repository, is linked too. The `⌂` column shows what
the agent in the tab is doing. `A` lists the item's agent conversations. A herdr key can
show the item a tab is named after in a popup over the tab.

| Mark | Symbols | Meaning |
|---|---|---|
| `●` yellow | `◐` | The agent is working. |
| `●` red | `×` | The agent is waiting on you. |
| `●` teal | `✓` | The agent is done. |
| `○` green | `○` | The agent is idle. |
| `·` | `·` | There is a tab with no agent in it. |
| `?` | `?` | The tab was closed. `h` makes a new one. |
| none | none | No tab is linked, or its machine did not answer. |

The marks and colors are herdr's own. herdr draws dots unless its config has
`status_indicators = "symbols"` under `[ui]`, and then the plugin draws the symbols too. It
reads the config file that `herdr --help` names.

The details have a row with the agent's state, the machine when it is not this one, the
workspace and the tab's name.

`h` and `A` work in every list view. They act on the selected pull request or issue,
or on the part in focus in a unit of work.

## Install

It needs bash, [jq](https://jqlang.org), `timeout` and herdr, and git to link the tabs you
name. For tabs you name on a saved machine, `ssh TARGET` must reach the machine without a
prompt, where `TARGET` is the machine's SSH target in herdr.

```
mkdir -p ~/.config/gh-tui/plugins
ln -s "$PWD/plugins/herdr" ~/.config/gh-tui/plugins/herdr
```

## Link a tab you already have

Rename it to `#123`, or to `#123` and anything after a space, such as `#123 parser`.
Within 5 seconds, gh-tui links it to #123 and shows it in the details. This works when:

- one of the tab's panes is in a checkout of the repository gh-tui shows, or in a folder
  inside one. A checkout is of `acme/rocket` when one of its remotes ends in `acme/rocket`,
  with or without `.git`, on any host, in any case;
- the tab is on this machine, or on an enabled machine saved in herdr. For a saved
  machine, the plugin runs `git remote -v` there over `ssh`;
- #123 has no open tab yet. A linked tab that is still open stays linked;
- only one such tab is named `#123`. With two, the details say so, and `h` offers each of
  those on this machine.

`h` right after a rename links a tab on this machine at once. A tab on a saved machine is
linked by the next refresh, within 5 seconds, so that a slow machine never holds up `h`.

The link stays when you rename the tab again. An agent in the tab can name it too:

```
herdr tab rename "$HERDR_TAB_ID" "#123"
```

For a tab outside a checkout, run this inside the tab, with `gh-tui` on your `PATH`. `-R`
is needed only outside a checkout of the repository. It links tabs on this machine only.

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

## Find an agent conversation

Name a tab `#12` or `#12 parser` and run an agent in a checkout of the repository.
While gh-tui is open, it checks every 5 seconds for agents that report a session ID
to herdr. It checks each agent's own folder, so a split pane working in a different
repository stays out of #12's history. Several panes or tabs can contribute
conversations, even though `h` goes to just one tab.

Press `A` on #12 to search its conversations. If #130 closes #12, you can find
them from #130 too. The issue also lists conversations from its open pull requests.
The details show the three most recently discovered conversations, marked `live` or
dated when first seen. The picker lists up to 1,000, newest first. Type to filter,
press `Enter` to choose or `Esc` to cancel.

- If the agent is running, gh-tui focuses its current pane on the original machine.
- Otherwise, for Claude Code, Codex and OpenCode, it opens a new tab in the original
  folder and sends `claude --resume ID`, `codex resume ID` or `opencode --session ID`.
  The agent must still have the conversation. Check the new tab for any startup errors.
- If gh-tui cannot check the running agents, the saved machine changed, or the
  checkout is gone, it leaves the conversation alone.

### If a conversation is missing

Run `herdr agent list` on the agent's machine. Look for an `agent_session` with
`kind` set to `id`. An agent can show as working without reporting an ID.
Check `herdr integration status` and install the integration for the agent you use,
for example `herdr integration install codex`. Start or resume the agent afterward.

If you manage Codex hooks yourself, keep your existing hooks and add Herdr's command
to `SessionStart`. With herdr 0.9.5 the entry in the `hooks.SessionStart` array of
`~/.codex/hooks.json` looks like this.

```json
{
  "hooks": [
    { "type": "command", "command": "\"$HOME/.codex/herdr-agent-state.sh\" session" }
  ]
}
```

Review and trust the hook in Codex. The helper must be installed on that machine.
gh-tui can only remember sessions it sees during a refresh.

### Where the history lives

The plugin stores the item number, agent, session ID, machine and SSH target, folder,
tab label and discovery time locally in
`$XDG_DATA_HOME/gh-tui/herdr/acme%2Frocket.jsonl` for `acme/rocket`.
`XDG_DATA_HOME` defaults to `~/.local/share`. It never reads transcripts or sends
the history to GitHub. Closing, renaming or unlinking a tab keeps the history.
To forget a repository's history, close gh-tui and remove its file. A running
agent in a matching tab can be discovered again.

## Preview the tab's item in a popup

Add a key to herdr's config, and in a tab named `#123` or `#123 parser` it shows #123's
page in gh-tui, in a popup over the tab:

```toml
[[keys.command]]
key = "prefix+i"
type = "popup"
command = "~/.config/gh-tui/plugins/herdr/gh-tui-herdr preview"
description = "Preview this tab's issue or pull request"
width = "90%"
height = "90%"
```

- It reads the item from the repository of the folder the tab's pane is in, the one its
  `origin` remote points at, as `gh-tui` run there would. The item can be open, closed or
  merged. A closed or merged one says how it ended where the status goes.
- The page shows the item's conversation and its details, worked out from the item alone.
  It loads no plugins, so it has no notes.
- The keys are the page's: `j`, `k`, `Space`, `g` and `G` scroll, `Enter` hides or shows the
  details, `J` and `K` scroll them, `t` switches light and dark, `z` unfolds, `o` opens it on
  GitHub and `y` copies its link. `q` or `Esc` closes the popup.
- It writes nothing: it takes no note, sets no value and does not mark the item read.
- When it has nothing to show, it says why and waits for a key: the tab is not named after
  an item, the pane's folder is gone, herdr did not answer, or gh-tui failed, as it does
  outside a checkout or for a number that names nothing.
- It needs a gh-tui with the `preview` command on your `PATH`, and the plugin folder from a
  checkout that has it. When the gh-tui on your `PATH` is older, it says so.
- Run in a tab's shell, `gh-tui-herdr preview` shows that tab's item.

`prefix+i` is free in herdr's default keys; any key works. herdr runs the command through a
shell, so `~` works in it.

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
  closed, it links and focuses the one tab on this machine named after the item, as
  above. Otherwise it opens a picker, with the tabs on this machine named after the item
  first and this machine's workspaces at once. The workspaces of every enabled machine in
  `herdr machine list` join as each machine answers; until then, the picker shows the
  machine with a spinner. Type to search, as in fzf. The tab is made in the workspace
  picked, in that workspace's folder.
- Each machine has 2 seconds to answer. One that does not shows as `✗ farm did not
  answer` at the bottom of the picker.
- Every 5 seconds it reads the tabs, panes and workspaces of this machine and of every
  enabled saved machine. It changes nothing in herdr.
  - A saved machine that no item has a tab on is read only to find tabs named after an
    item. It has 1 second to answer, not 2. One that does not answer is left alone for a
    minute. gh-tui runs a plugin's calls one at a time, so this keeps a machine that is
    asleep from holding up `h`.
  - For a tab named after an item, it runs `git remote -v` in the folders
    of the tab's panes, over `ssh` on a saved machine. All folders are checked at the same
    time. What a saved machine answers is kept in `~/.cache/gh-tui/herdr` for 10 minutes.
- A tab is matched by its ID only. After herdr restarts, an ID can name another tab; the
  details show the tab's name, so a wrong match is easy to see.
- Focusing a tab on another machine focuses it in that machine's herdr. Whether your herdr
  window then shows that machine depends on herdr.
