# Plugins ask for issues, and keep their data by number

A plugin acts on pull requests unless its manifest says otherwise. `"kinds": ["pr",
"issue"]` asks for issues too. Sending issues to every plugin would break the ones written
for pull requests: a plugin that reads `.prs[0].pr.head` finds nothing on an issue. A plugin
that asks gets a second list, `issues`, beside `prs`, so the protocol stays at 1. Nothing a
plugin reads today changes, except that a pull request also has `closes`. An unknown kind is
an error, as any unknown field is.

Data stays keyed by number. GitHub numbers issues and pull requests from one sequence in each
repository, so `Records::plugins`, a reply's `data` and `show`, and `gh-tui data NUMBER` need
no kind beside the number. A key of `kind:number` would have changed the records file and
every plugin for no case that can happen.

A key acts on the item in focus: the selected row, or the part in focus of a unit (0014). On
an item of a kind the plugin does not act on, the key bar says so and the plugin is not
called. The key would otherwise look broken. A plugin's keys work in each view that shows a
kind it acts on. A view of units counts as showing both kinds, since its parts are both.

Keys are checked against `Tab::keys()` of every view where the plugin's keys work, not
against one made-up view of pull requests. That made-up view missed `l` and `f`, which views
showing issues take, and a tile's number in a view with more tiles (#28). A key that only
some of those views take is still left out, with the first such view named. A key that
works in one view and not in the next would look broken.

An issue sends `closed_by`, the open pull requests that will close it, and a pull request
sends `closes`. With them a plugin can find the other parts of a unit of work without
reading GitHub. The herdr plugin uses them to offer an issue's tab to the pull request that
closes it.

A unit's own row still has no mark. A unit has few fields of its own (0011). The details of a
unit are its parts' sections, which now have a plugin row each.
