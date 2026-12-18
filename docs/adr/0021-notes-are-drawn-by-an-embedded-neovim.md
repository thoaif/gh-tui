# Notes are drawn by an embedded Neovim

The notes on an item's page (ADR 0020) are read and fixed in Neovim: its keys, a config of
one's own, tree-sitter colours and pictures (#44). gh-tui's own renderer gives none of that.
With `neovim = [...]` in the config, an embedded Neovim draws the note tabs, and gh-tui's
renderer stays for the conversation and for when Neovim is not there.

## Attached as a UI, as Neovide is

gh-tui starts the command with `--embed` and attaches with `ext_linegrid`, `rgb` and
`stdout_tty`. Neovim sends its screen as a grid of cells with colours, and gh-tui copies the
grid into the note's area, cell by cell (`src/nvim.rs`). A thread reads the msgpack-RPC
with `rmpv` and sends it over a channel, as plugins' answers come; there is no async
runtime.

The other ways were refused:

- No crate gives Neovim's keys or runs a Neovim config, which is Lua against Neovim's own
  API. edtui copies a fixed set of Vim keys over raw text.
- Neovim in a pseudo-terminal, read with vt100 and drawn with tui-term, would work. But
  gh-tui would emulate a terminal, and kitty's pictures would not come through.

## One Neovim per page

Neovim starts when the page opens, on a thread, since a config can take a second; the page
draws the notes itself until it is up. Each note is a buffer, and going to another takes
about 20 ms, so tabs do not start Neovim again. A note opens as a normal buffer, so `:w`
saves it and the page reads it again, as it does after `$EDITOR`. Leaving the page quits
Neovim, dropping changes that were not written, and kills its process group after 300 ms.

## Keys

On a note's tab Neovim has every key, so `1` to `9`, `J`, `/` and the rest are Neovim's
there. gh-tui maps three keys inside Neovim that call back with `rpcnotify`: `Tab` and
`Shift+Tab` change tab, and `Esc` in normal mode goes back to the list. An autocmd sends the
cursor line, which the contents (#43) follow. A heading's line comes from ratatui-gfm's
outline, so a click on it puts Neovim's cursor there. Before it shows another file, gh-tui
sends `<C-\><C-n>`, since Neovim holds requests while a count or an operator waits for a key.

## Pictures and the terminal

snacks.image writes kitty's picture commands through `nvim_ui_send`. They reach a UI attached
with `stdout_tty` as `ui_send` events. The grid holds kitty's placeholder cells, with the
image in the foreground colour and the placement in the underline colour, which ratatui's
`underline-color` feature keeps. gh-tui writes the bytes to its terminal after each frame.

Neovim and its plugins ask the terminal things through the same path (XTVERSION, the
background colour, device status). gh-tui answers them through `nvim_ui_term_event` rather
than letting the terminal answer, since the answer would come back as keys in gh-tui's
input. So pictures do not wait 1.5 s for an answer. The loop looks for input every 16 ms
while Neovim runs, since it draws on a thread that nothing waits on.

Only kitty's placeholders land in place. Other picture protocols place themselves by the
whole terminal, not the page.

## Without Neovim

With no setting, a command that is not there, a Neovim older than 0.12, or a Neovim that
ends, gh-tui draws the notes with its own renderer and #43's keys, and the bottom row says
why. Neovim draws the notes only when `neovim` names a command, not whenever `nvim` is on
the `PATH`, as the issue proposed.
