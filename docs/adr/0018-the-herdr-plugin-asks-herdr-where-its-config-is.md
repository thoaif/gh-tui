# The herdr plugin marks agents as herdr does, and asks herdr where its config is

The herdr plugin's column marks what the agent in an item's tab is doing. It used marks of
its own, so one agent looked one way in herdr and another in gh-tui. It now draws the mark
and the color that herdr 0.9.5's `status_icon` and `status_color` give, in the style
herdr's config asks for: dots, or symbols when `[ui]` has `status_indicators = "symbols"`.
`?` for a closed tab stays, as herdr has no mark for that. herdr's `●` for an agent at work
is the same character as gh-tui's blue mark for an unread item (ADR 0002); it is in the
plugin's column and never blue.

herdr's command line does not say which style is set, so the plugin reads herdr's config
file. It takes the path from the `Config:` line of `herdr --help`, and does not work it out
from `HERDR_CONFIG_PATH` and `XDG_CONFIG_HOME` as herdr does. A wrapper around herdr, as a
Nix package can be, may set `HERDR_CONFIG_PATH` for herdr's own process only, and gh-tui
need not run inside herdr, so only herdr knows the path for sure. Asking takes about 5 ms,
on each `show`.

The cost: the plugin reads text written for people. If herdr changes its help, the plugin
finds no file and draws dots, herdr's default, without saying so. It finds the setting with
`grep`, not a TOML parser, so it misses `status_indicators` written another way, such as
`ui.status_indicators` at the top of the file.
