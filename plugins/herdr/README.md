# herdr plugin

Links a pull request or an issue to a [herdr](https://herdr.dev) tab, on this machine or on
a machine saved in herdr. `h` goes to the item's tab. When it has none, `h` asks which
workspace to make it in, on any machine, and makes a tab named `#123` there. A tab you name
`#123` yourself, in a checkout of the repository, is linked too. The `⌂` column shows what
the agent in the tab is doing. `A` lists the item's agent conversations. `S` starts a
review of a pull request with Claude Code or Codex in a new tab, on any machine. Herdr
popups let you [choose PR triggers](#choose-pr-triggers-in-a-popup) for a conversation
or [preview the tab's item](#preview-the-tabs-item-in-a-popup).

| Mark | Symbols | Meaning |
|---|---|---|
| `●` yellow | `◐` | The agent is working. |
| `●` red | `×` | The agent is waiting on you. |
| `●` teal | `✓` | The agent is done. |
| `○` green | `○` | The agent is idle. |
| `·` | `·` | There is a tab with no agent in it. |
| `?` | `?` | The tab was closed. `h` makes a new one. |
| `!` red | `!` | A review did not start in the tab. The details say why. |
| none | none | No tab is linked, or its machine did not answer. |

The marks and colors are herdr's own. herdr draws dots unless its config has
`status_indicators = "symbols"` under `[ui]`, and then the plugin draws the symbols too. It
reads the config file that `herdr --help` names.

The details have a row with the agent's state, the machine when it is not this one, the
workspace and the tab's name.

`h`, `A` and `S` work in every list view. They act on the selected pull request or issue,
or on the part in focus in a unit of work. `S` works on pull requests only.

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

## Start a review

Press `S` on a pull request to run your review skill on it with Claude Code or Codex, in a
new herdr tab on this machine or on a saved one. Set the review in gh-tui's config:

```toml
[plugin.herdr.settings]
review = { agent = "claude", skill = "rust-review" }
```

`agent` is `claude` or `codex`. `skill` is the skill's name without `/` or `$`, in letters,
digits and `: _ . -`, such as `rust-review`, or `review:pr` for a Claude Code plugin's.

1. `S` asks which workspace to start the review in, as `h` does: this machine's workspaces
   at once, and each saved machine's as it answers.
2. It makes a tab named `#123 review` in that workspace's folder, on its machine, and you
   stay in gh-tui. The tab has the [variables](#the-tab-knows-what-it-is-for) of a tab that
   `h` makes.
3. It types the command into the tab's shell, and the skill gets the pull request's link:
   - Claude Code: `claude '/rust-review https://github.com/acme/rocket/pull/123'`
   - Codex: `codex '$rust-review https://github.com/acme/rocket/pull/123'`
4. The pull request is linked to the new tab, so `h` goes there. Its tab from before, when
   it is named `#123` in a checkout, is linked again once the review's tab is closed.

The agent, the skill and the login are that machine's. The first time an agent starts in a
folder, Claude Code and Codex ask whether to trust it, and the review waits for you in its
tab. `⌂` then shows the agent waiting on you.

`h` never starts a review. It goes to the review's tab, or makes a plain tab when that was
closed. `S` refuses to start a second review of a pull request while the first one's tab is
open, so that a key pressed twice does not post two reviews.

An agent started this way works on its own, on text the pull request's author wrote, with
your login on the machine you pick. Give it the permissions you would give it at your desk.

### When a review does not start

| What failed | What you see |
|---|---|
| No review is set, the agent is not `claude` or `codex`, or the skill is not a name | The key bar says what to set. Nothing is started. |
| A saved machine does not answer | The picker shows `✗ lab did not answer`. |
| herdr makes no tab | The key bar says `herdr on lab made no tab:` and why. If herdr did not answer at all, it says so: herdr may have made an empty tab. |
| herdr does not confirm that it took the command | The key bar names the tab. Look in it before you press `S` again: the review may be running. |
| The agent or the skill does not start | Within about 35 seconds of the start, `⌂` shows a red `!`, the details say `claude /rust-review did not start · lab: rocket › #123 review`, and the row under them is the line in the tab that says why, such as `bash: claude: command not found` or `Unknown command: /rust-reveiw`. |

How it tells: while gh-tui is open, it looks at the review's pane every 5 seconds. Once
herdr sees the agent working or done, the review has begun. When it has not begun 30
seconds after the start, and the agent is not waiting on a question, the plugin reads the
end of the pane's output once.

- A line that names a failure, such as `not found`, `unknown` or `error`, is the reason.
- With no such line and no agent in the pane, the reason is that no agent appeared.
- With the agent there and nothing that says why, the details say `claude was not seen
  running /rust-review`, with no red mark. The tab may be asking a question that herdr does
  not know, such as Codex's hooks to review. Or the skill ended within seconds: herdr
  cannot tell the two apart.

A review is judged only between 30 seconds and 10 minutes after it started. One that ran
while gh-tui was closed is not called a failure. A wrong Codex skill name is not caught:
Codex hands an unknown `$name` to the model as plain text.

The plugin keeps each review in `$XDG_DATA_HOME/gh-tui/herdr/acme%2Frocket.reviews.jsonl`
for `acme/rocket`, beside the history of conversations: a line when a review starts, and a
line when it learns how it went.

## Choose PR triggers in a popup

When an author pushes a fix, you can have the agent that reviewed the PR look at
the new commits. **Each conversation starts with all triggers off.** Enabling a
trigger lets Herdr submit the prompt as you, with the permissions of that conversation.

Use the gh-tui binary and plugin from the same revision. Triggers need Python 3.9 or
newer on the machine running both gh-tui and the agent. Other plugin features work
without Python.

### Set up triggers

Define the prompts in `~/.config/gh-tui/config.toml`. Use one prompt per `when`.
The plugin replaces `{url}` with the PR link.

```toml
[[plugin.herdr.settings.triggers]]
when = "head_changed"
prompt = "Review the new commits on {url}."

[[plugin.herdr.settings.triggers]]
when = "status:changes_requested"
prompt = "Read the requested changes on {url} and suggest a plan."

[[plugin.herdr.settings.triggers]]
when = "status:author_responded"
prompt = "Check the author's reply on {url}."
```

| `when` | What sends the prompt |
|---|---|
| `head_changed` | The head commit changes, including a force push. |
| `updated` | GitHub changes the PR's update timestamp. This can include comments and the agent's own activity. |
| `status_changed` | The gh-tui status changes, including a manual override. |
| `status:ID` | The PR enters that status. Use the [status option ID](../../docs/fields.md#statuses), including your own. |

Bind a key in Herdr's config. This example uses `prefix+t`.

```toml
[[keys.command]]
key = "prefix+t"
type = "popup"
command = "~/.config/gh-tui/plugins/herdr/gh-tui-herdr triggers"
description = "Choose PR triggers for this conversation"
width = 68
height = 16
```

### Enable a trigger

Start gh-tui for the repository and let it load the open PRs. In a tab named
`#123` or `#123 review`, focus the agent pane in the checkout and press `prefix+t`.
The popup uses that pane's `origin` remote and [agent session ID](#if-a-conversation-is-missing).

```text
  PR triggers    acme/rocket #123
  codex · session …a81c64ef   ·   1 enabled

  > [x] New commits
    [ ] Status becomes Changes Requested
    [ ] Status becomes Author Responded

  Prompt   ·   head_changed
  Review the new commits on {url}.

  ↑↓ Move   Space Toggle   Enter Save   Esc Cancel
```

Move with the arrows or `j` and `k`. Read a long prompt with `[` and `]`. Press
`Space` to toggle a trigger, then `Enter` to save. `Esc` or `q` discards edits.
Reopen the popup to turn a trigger off and cancel its pending prompt.

Keep gh-tui open. It refreshes GitHub every five minutes by default, or when you
press `r`. The first observation establishes a baseline. Only changes visible between
observations count. Reading the PR in Inbox has no effect on triggers.

While the agent is busy, blocked or absent, the plugin keeps one pending prompt per
matching trigger. It checks every five seconds for that session to be idle or done,
even if the session moved to another pane. It submits matching prompts together
using `herdr agent prompt`. It never starts an agent for a trigger. If Herdr does not
confirm submission, check the conversation before sending the prompt yourself.

The plugin stores the prompt templates, PR snapshots, session choices and pending
triggers in `$XDG_DATA_HOME/gh-tui/herdr/acme%2Frocket.triggers.json`. Restart gh-tui
after editing its config. Changing a prompt turns that trigger off until you enable
it again. A PR leaving the open list clears its triggers.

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
- The popup opens on the conversation. When a plugin such as [notes-dir](../notes-dir)
  provides files, press `Tab` or `Shift+Tab` to move between them and the conversation,
  just as on the page you open with `p` in gh-tui.
- The keys are the page's: `j`, `k`, `Space`, `g` and `G` scroll, `Enter` hides or shows the
  details, `J` and `K` scroll them, `t` switches light and dark, `z` unfolds, `o` opens the
  item on GitHub and `y` copies its link. On a file, `J` and `K` move between sections and
  `y` copies the path. `q` or `Esc` closes the popup.
- The popup is read-only. It leaves files, notes, field values and read marks unchanged.
  Plugin keys, external file openers and embedded Neovim are off.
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
- `S` makes a tab in the workspace picked, without going to it, and types the review's
  command into it with `pane run`. It does not use `herdr agent start`, whose wait for the
  agent to be ready does not fit in the 5 seconds gh-tui gives a plugin.
- Every 5 seconds it reads the tabs, panes and workspaces of this machine and of every
  enabled saved machine, and the output of a review's pane once, when the review has not
  begun. It also checks for pending prompts when you enable PR triggers.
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
