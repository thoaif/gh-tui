# Statuses have no glyphs

Each status of a pull request or an issue is printed by name, in its own color, wherever it
shows: the list, the tiles, Stacks, the details and the previews. It has no glyph. Quiet
keeps its clock `◷`, because quiet is a flag on top of an issue's status, not a status.

The colors alone do not hold up for color-blind readers (no five hues do), so the name has
to be printed anyway, and once it is, a glyph beside it says nothing more. Dropping the
glyphs frees `●` to mark an unread item, and lets a plugin use any one-cell character as
its mark. Before, gh-tui refused a plugin's mark that was a status glyph, so that a mark
was never taken for a status.

The cost is room on narrow screens. Where the names do not fit, the folded tile line used
to fall back to glyphs and counts. Now it shows each count with a short name
(`Status::short_name`) and cuts what does not fit at the right edge. Stacks used to show
only a glyph when it was narrow, and now shows the short name, which takes 14 columns where
the glyph took 2.
