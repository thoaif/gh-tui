# A unit of work keeps its issue after GitHub closes it

`units::units` joins a pull request to an issue through the closing references on both
sides: the issue's (`Issue::fixes`) and the pull request's own (`Pr::closes`,
`MergedPr::closes`). An issue that closes stays in its unit, in `closed_issues` with its
title, while one of its pull requests is open or merged within `keep_done`. The unit's key
stays the first issue's number, open or closed. An issue linked by hand stays too. No other
read gives such an issue, so `units::links_to_read` names the issues to read and
`github::fetch_issue_refs` reads them by number.

When one of two pull requests that close #95 merges, GitHub closes #95 and it leaves the
open issues. Joined only through `Issue::fixes`, the other pull request became a unit of its
own, and #95 looked finished while work on it was still open. The open pull request's own
closing references still name #95, so the unit stays whole and the data saved under 95 does
not move.

The open pull request query asks for up to five closing references each. A page still costs
about 29 points (measured on ratatui/ratatui and cli/cli). A closed issue has only its
number and title, and no fields, so a unit keeps it apart from its open issues. A link to a
closed issue costs one more read, about 1 point, and that read has to parse what gh prints
even when gh fails, because GitHub answers a number that names nothing with an error beside
the data. A closed issue leaves its unit once none of its pull requests is open or merged
lately.
