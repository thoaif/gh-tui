# A pull request shows its changed files

Reading the code behind a review used to mean leaving the page for GitHub.
After a push, the reviewer also had to find the commit they reviewed and compare
it with the new head. The conversation already has the threads and the local
notes the reviewer needs alongside the code.

## One Files tab per pull request

Keep the conversation first. Opening Files starts a background read, so opening
an issue or reading a conversation costs no patch requests. The page owns the
selected range, folds and scroll position for each pull request. Its side panel
lists the files in that range. A plugin's patch note can list files too, but
lacks the GitHub revision and thread coordinates a review needs.

GitHub's REST API supplies paginated patches. GraphQL supplies commits, submitted
reviews and personal Viewed marks. The latest review by the viewer names the
starting commit for a comparison. On the viewer's own pull request, use the
latest review by someone else. If the reviewed commit is no longer an ancestor,
explain why the comparison is unavailable. Comparing from the merge base would
include unrelated changes.

## Keep revisions together

Cache patches for the session by pull request and base and head commits, by
comparison endpoints or by single commit. The REST files endpoint takes a pull
number, so check the revision again after pagination before caching the result.
After a push, find the previous file by path. Keep a thread on a removed line
in the full patch. Show a thread on the new side only when the displayed patch
ends at the current head. Outdated threads stay in the conversation.

Highlight each side from the start of its hunk. A multiline string or comment
that began outside the hunk can have the wrong colours. Fetching entire files
would cost a request per file.

## Viewed belongs to the viewer

Share GitHub's marks across ranges. Check the viewer and revision before writing
and wait for GitHub to accept the change before folding the file. The mutation
accepts a pull request ID and path, so a push can still race the final write.
The next read reconciles the marks. The standalone preview and repository
search keep their read-only behaviour. Submitting reviews remains on GitHub.
