# Reading pull requests for gh-tui

This is the procedure for an agent, or a person at the command line, that fills in what
gh-tui's rules cannot work out. You read a pull request's review and record what is still
outstanding. You do not change anything on GitHub.

## 1. Get the queue

```
gh-tui list -R OWNER/NAME --json --needs-reading
```

Each entry in `prs` has a `number`, a `status`, a `url` and a `basis`. Keep the `basis` of
each pull request from this output. It names the commit and the latest review or comment
you are about to read.

## 2. Read each pull request

What to find out depends on the status:

| Status | Question |
|---|---|
| Review Addressed | Did the author's commits and replies deal with every point the reviewer raised? |
| Reviewed | Does a comment review ask for something that is still open? |

Read the review bodies, every review thread and the author's replies, then check the diff
for the changes the replies claim:

```
gh pr view NUMBER -R OWNER/NAME --json reviews,comments,commits
gh api graphql -f query='query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    reviewThreads(first: 100) { nodes { isResolved path comments(first: 50) {
      nodes { author { login } body createdAt } } } } } } }' \
  -f owner=OWNER -f name=NAME -F number=NUMBER
gh pr diff NUMBER -R OWNER/NAME
```

## 3. Record what you found

```
gh-tui note NUMBER -R OWNER/NAME --basis BASIS --verdict VERDICT --text "…" --by YOUR-NAME
```

| Verdict | Meaning |
|---|---|
| `none` | Nothing is outstanding. Every point was dealt with, or the review asked for nothing. |
| `some` | Some points are open, or were moved to another pull request. |
| `blocking` | A point the reviewer called blocking is open, or the author disagrees with the request. |

Rules:

- Pass the `basis` from step 1, not one from a later `list`. If the pull request changed
  while you were reading, the record is then shown as stale, which is correct.
- Write one or two sentences in `--text`: what is open, and where it went if it moved.
- Say what you did not check. Reading replies and diffs is not running the code.
- If you could not read a pull request, write no verdict for it.
- `note` replaces the pull request's record. `gh-tui note NUMBER --clear` removes it.

`note` does not use the network. A TUI that is open shows the record within a few seconds.
