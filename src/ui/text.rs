//! Measuring, cutting and wrapping text in terminal columns.

use std::ops::Range;

use ratatui::style::Style;
use ratatui::text::Span;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The columns `text` takes.
pub fn width(text: &str) -> usize {
    text.width()
}

/// `text` cut to `max` columns, ending in an ellipsis where it was cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = head(text, max - 1).to_owned();
    out.push('…');
    out
}

/// The longest start of `text` that fits in `max` columns.
fn head(text: &str, max: usize) -> &str {
    let mut used = 0;
    for (i, ch) in text.char_indices() {
        used += ch.width().unwrap_or(0);
        if used > max {
            return &text[..i];
        }
    }
    text
}

/// `spans` cut to `max` columns in all, ending in an ellipsis where anything was cut.
pub fn fit(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    if spans_width(&spans) <= max {
        return spans;
    }
    if max == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(spans.len());
    // One column is kept for the ellipsis, in the style of the span it cuts.
    let mut left = max - 1;
    let mut cut_style = Style::new();
    for span in spans {
        let w = span.width();
        cut_style = span.style;
        if w <= left {
            left -= w;
            out.push(span);
            continue;
        }
        let part = head(&span.content, left);
        if !part.is_empty() {
            out.push(Span::styled(part.to_owned(), span.style));
        }
        break;
    }
    out.push(Span::styled("…", cut_style));
    out
}

/// The columns `spans` take.
pub fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(Span::width).sum()
}

/// `spans` cut or padded with spaces to exactly `columns` columns.
pub fn pad(spans: Vec<Span<'static>>, columns: usize) -> Vec<Span<'static>> {
    let mut out = fit(spans, columns);
    let used = spans_width(&out);
    if used < columns {
        out.push(Span::styled(" ".repeat(columns - used), Style::new()));
    }
    out
}

/// The lines `text` wraps to at `max` columns, as byte ranges into it. A line breaks at
/// the last space that fits, or mid-word when a word is longer than a line. A newline
/// always breaks. The space a line breaks at belongs to no line.
pub fn wrap_ranges(text: &str, max: usize) -> Vec<Range<usize>> {
    let max = max.max(1);
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in text.split('\n') {
        let mut start = offset;
        let mut used = 0;
        // The byte index just after the last space on the line so far.
        let mut space: Option<usize> = None;
        for (i, ch) in paragraph.char_indices() {
            let at = offset + i;
            let w = ch.width().unwrap_or(0);
            if used + w > max && at > start {
                if ch == ' ' {
                    lines.push(start..at);
                    start = at + 1;
                    used = 0;
                    space = None;
                    continue;
                }
                match space.filter(|&s| s > start) {
                    Some(after) => {
                        lines.push(start..after - 1);
                        start = after;
                    }
                    None => {
                        lines.push(start..at);
                        start = at;
                    }
                }
                used = text[start..at].width();
                space = None;
            }
            used += w;
            if ch == ' ' {
                space = Some(at + 1);
            }
        }
        lines.push(start..offset + paragraph.len());
        offset += paragraph.len() + 1;
    }
    lines
}

/// `text` wrapped to lines of at most `max` columns.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    wrap_ranges(text, max)
        .into_iter()
        .map(|range| text[range].to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncating_ends_in_an_ellipsis_only_when_it_cuts() {
        assert_eq!(truncate("Stage 2: fuse", 13), "Stage 2: fuse");
        assert_eq!(truncate("Stage 2: fuse", 8), "Stage 2…");
        assert_eq!(truncate("日本語", 4), "日…");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn fitting_spans_cuts_the_one_that_overflows_and_drops_the_rest() {
        let spans = vec![Span::raw("ab"), Span::raw("cdef"), Span::raw("gh")];
        let fitted: Vec<String> = fit(spans, 4)
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert_eq!(fitted, ["ab", "c", "…"]);
        let at_a_boundary = vec![Span::raw("ab, "), Span::raw("cd")];
        let fitted: String = fit(at_a_boundary, 5)
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert_eq!(fitted, "ab, …", "a cut between spans still shows");
        assert_eq!(spans_width(&pad(vec![Span::raw("ab")], 5)), 5);
    }

    #[test]
    fn wrapping_breaks_at_spaces_and_newlines() {
        assert_eq!(
            wrap("The author answered the requested changes.", 20),
            ["The author answered", "the requested", "changes."]
        );
        assert_eq!(wrap("one\ntwo", 20), ["one", "two"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("", 5), [""]);
        assert_eq!(wrap("ab cd", 2), ["ab", "cd"]);
    }

    #[test]
    fn wrapped_ranges_point_into_the_text() {
        let text = "fixed two\nthreads";
        let ranges = wrap_ranges(text, 7);
        assert_eq!(ranges, [0..5, 6..9, 10..17]);
    }
}
