# The herdr plugin starts reviews from settings in the config

`S` on a pull request starts a review skill with Claude Code or Codex in a new herdr tab, on
this machine or a saved one (#49).

## Plugins get settings from the config

The review to run is set in gh-tui's config, under `[plugin.herdr.settings]`, and gh-tui
sends each plugin its settings as `settings` in every request. gh-tui does not read them;
the plugin checks them. A file of the plugin's own would have needed no change to gh-tui,
but `[plugin.herdr]` is already where the config moves the plugin's keys, and one file is
easier to keep. `settings` is part of protocol 1; what is in it is the plugin's.

The config refuses keys it does not know, so that a misspelt one is not quietly ignored. A
gh-tui from before this change therefore refuses a config that has `settings`, as it
refuses any key added later.

## The agent is typed into the tab

The plugin makes the tab with `tab create --no-focus` and types `claude '/SKILL URL'` or
`codex '$SKILL URL'` into it with `pane run`, as resuming a conversation does. Both agents
run a skill whose name starts the first prompt. This was tried with Claude Code 2.1.351
and Codex 0.177.3 in a herdr session of its own. Codex finds `$name` in any message's text,
and hands an unknown name to the model as text, so a wrong Codex skill is not caught.

The shell in the tab may be bash, zsh or fish. The skill and the link may therefore hold
only characters that need no quoting, and the prompt goes in single quotes, which all three
read as they are. `herdr agent start` would check that the agent started, but it waits for
the agent to be ready, 30 seconds by default, and a plugin's call has 5.

## How it tells that a review did not start

The review is kept in a file of the plugin's own, `OWNER%2FNAME.reviews.jsonl`, not in the
item's data. gh-tui builds a call's request when it queues the call, so a `show` queued
before the start answered would send the old data back, and its reply would replace the
new. The file is only added to, so that two gh-tui windows writing at once lose nothing.

`show` judges a review once, between 30 seconds and 10 minutes after it started, when herdr
has not seen its agent working or done and the agent is not waiting on a question. The
agent has had time to start by then. After 10 minutes, gh-tui may have been closed while the
review ran, and an agent that finished is idle, which says nothing. It reads
the end of the pane's output, and the first line that names a failure is the reason. With
no such line, a pane with no agent did not start one. A pane with the agent and nothing to
say why is "not seen running", without a red mark. A skill that ended within seconds looks
the same as an agent asking a question that herdr does not know: herdr counts no turns
(`completion_seq` is null), and `show` sees the pane only every 5 seconds.

## Costs

- `S` moves the link that `h` follows to the review's tab, as the issue asks. A tab named
  `#N` in a checkout is linked again when the review's tab closes; another tab is not.
- The reason is found by words such as `not found`, `unknown` and `error`, in text written
  for people. When an agent changes its messages, a failure shows as "not seen running".
- The reviews file is never trimmed, as the history of conversations is not.
