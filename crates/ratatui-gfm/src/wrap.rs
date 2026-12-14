//! Breaking styled text into rows by display width.

use ratatui::style::Style;
use ratatui::text::Span;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// A row of styled text.
pub(crate) type Row = Vec<Span<'static>>;

/// The columns `spans` take.
pub(crate) fn width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|span| span.content.width()).sum()
}

/// `spans` as rows no wider than `width`, broken at spaces where possible. Spaces at the
/// start and end of a row are dropped, and a word longer than a row is cut.
pub(crate) fn words(spans: &[Span<'static>], width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut row: Row = Vec::new();
    let mut used = 0;
    // Spaces seen since the last word. They are written only when a word follows on the
    // same row.
    let mut spaces: Row = Vec::new();
    for token in tokens(spans) {
        match token {
            Token::Space(span) => {
                if used > 0 {
                    spaces.push(span);
                }
            }
            Token::Word(pieces) => {
                let word = self::width(&pieces);
                let gap = self::width(&spaces);
                if used + gap + word <= width {
                    used += gap + word;
                    row.append(&mut spaces);
                    row.extend(pieces);
                    continue;
                }
                spaces.clear();
                if used > 0 {
                    rows.push(join(std::mem::take(&mut row)));
                }
                if word <= width {
                    used = word;
                    row = pieces;
                    continue;
                }
                let mut cut = columns(&pieces, width);
                let last = cut.pop().unwrap_or_default();
                rows.extend(cut);
                used = self::width(&last);
                row = last;
            }
        }
    }
    if !row.is_empty() {
        rows.push(join(row));
    }
    rows
}

/// `spans` cut into rows of exactly `width` columns, except the last; nothing is dropped.
/// For code, where a space is as much a part of the text as a letter.
pub(crate) fn columns(spans: &[Span<'static>], width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut row: Row = Vec::new();
    let mut used = 0;
    for span in spans {
        let mut piece = String::new();
        for ch in span.content.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > width && used > 0 {
                if !piece.is_empty() {
                    row.push(Span::styled(std::mem::take(&mut piece), span.style));
                }
                rows.push(join(std::mem::take(&mut row)));
                used = 0;
            }
            piece.push(ch);
            used += w;
        }
        if !piece.is_empty() {
            row.push(Span::styled(piece, span.style));
        }
    }
    if !row.is_empty() {
        rows.push(join(row));
    }
    rows
}

/// `spans` padded with spaces in `style` to `width` columns.
pub(crate) fn pad(mut spans: Row, width: usize, style: Style) -> Row {
    let used = self::width(&spans);
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), style));
    }
    spans
}

enum Token {
    Space(Span<'static>),
    /// The pieces of one word, which may change style partway.
    Word(Row),
}

fn tokens(spans: &[Span<'static>]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut word: Row = Vec::new();
    for span in spans {
        let mut rest = span.content.as_ref();
        while !rest.is_empty() {
            let space = rest.starts_with(' ');
            let end = rest
                .find(|ch: char| (ch == ' ') != space)
                .unwrap_or(rest.len());
            let (part, after) = rest.split_at(end);
            let piece = Span::styled(part.to_owned(), span.style);
            if space {
                if !word.is_empty() {
                    tokens.push(Token::Word(std::mem::take(&mut word)));
                }
                tokens.push(Token::Space(piece));
            } else {
                word.push(piece);
            }
            rest = after;
        }
    }
    if !word.is_empty() {
        tokens.push(Token::Word(word));
    }
    tokens
}

/// Neighbouring spans of one style made into one, so a row stays short.
pub(crate) fn join(spans: Row) -> Row {
    let mut out: Row = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last) if last.style == span.style => {
                last.content = format!("{}{}", last.content, span.content).into();
            }
            _ => out.push(span),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Stylize};

    fn text(row: &Row) -> String {
        row.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn words_break_at_spaces_and_drop_them_at_the_edges() {
        let rows = words(&[Span::raw("the quick brown fox jumps")], 10);
        let rows: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(rows, ["the quick", "brown fox", "jumps"]);
    }

    #[test]
    fn a_word_keeps_each_style_across_a_break() {
        let spans = [
            Span::raw("plain "),
            Span::raw("bold").bold(),
            Span::raw("ed and "),
            Span::raw("red").fg(Color::Red),
        ];
        let rows = words(&spans, 8);
        assert_eq!(text(&rows[0]), "plain");
        assert_eq!(text(&rows[1]), "bolded");
        assert_eq!(rows[1][0].style, Style::new().bold());
        assert_eq!(text(&rows[2]), "and red");
        assert_eq!(rows[2].last().unwrap().style, Style::new().fg(Color::Red));
    }

    #[test]
    fn a_word_longer_than_a_row_is_cut() {
        let rows = words(&[Span::raw("ab abcdefghij")], 4);
        let rows: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(rows, ["ab", "abcd", "efgh", "ij"]);
    }

    #[test]
    fn wide_characters_count_twice() {
        let rows = words(&[Span::raw("日本語 テキスト")], 6);
        let rows: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(rows, ["日本語", "テキス", "ト"]);
    }

    #[test]
    fn columns_keep_every_space() {
        let rows = columns(&[Span::raw("    let x = 1;")], 6);
        let rows: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(rows, ["    le", "t x = ", "1;"]);
    }
}
