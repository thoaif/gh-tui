//! Hunk rows in the Files tab. The same line numbers anchor review threads in both views.

use std::path::Path;
use std::rc::Rc;

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui_gfm::Theme;
use unicode_segmentation::UnicodeSegmentation;

use super::text::{truncate, width as columns};
use super::theme::Palette;
use crate::diff::{DiffLine, Hunk};

pub(super) struct CodeRow {
    pub line: Rc<Line<'static>>,
    /// Only the last row of a wrapped line can have a thread below it.
    pub old: Option<u32>,
    pub new: Option<u32>,
}

enum Column {
    Left,
    Right,
    Both,
}

type Cell = Vec<Span<'static>>;

pub(super) fn rows(
    hunk: &Hunk,
    path: &str,
    width: usize,
    split: bool,
    p: &Palette,
    theme: &Theme,
) -> Vec<CodeRow> {
    let digits = hunk
        .lines
        .iter()
        .filter_map(|line| line.old.max(line.new))
        .max()
        .unwrap_or(1)
        .to_string()
        .len()
        .max(3);
    let split = split && width >= 5;
    let gutter = if split { digits + 3 } else { digits * 2 + 4 };
    let header = format!(
        "{}{}",
        " ".repeat(gutter.min(width.saturating_sub(columns(&hunk.header)))),
        hunk.header
    );
    let mut out = vec![CodeRow {
        line: Line::styled(truncate(&header, width), Style::new().fg(p.blue).bg(p.hunk)).into(),
        old: None,
        new: None,
    }];

    let extension = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or(path);
    let mut before = highlight(hunk, extension, theme, true);
    let mut after = highlight(hunk, extension, theme, false);
    if split {
        let left = width.saturating_sub(1) / 2;
        let right = width.saturating_sub(left + 1);
        for &(a, b) in &hunk.split {
            let old = a.map(|i| &hunk.lines[i]);
            let new = b.map(|i| &hunk.lines[i]);
            let mut l = old
                .map(|line| cell(line, before.next(), left, digits, Column::Left, p))
                .unwrap_or_default()
                .into_iter();
            let mut r = new
                .map(|line| cell(line, after.next(), right, digits, Column::Right, p))
                .unwrap_or_default()
                .into_iter();
            while l.len() + r.len() > 0 {
                let mut spans = l
                    .next()
                    .unwrap_or_else(|| vec![Span::raw(" ".repeat(left))]);
                spans.push(Span::styled("│", p.surface2));
                spans.extend(r.next().unwrap_or_default());
                out.push(CodeRow {
                    line: Line::from(spans).into(),
                    old: None,
                    new: None,
                });
            }
            anchor(&mut out, old, new, width, p);
        }
    } else {
        for line in &hunk.lines {
            let old = line.old.and_then(|_| before.next());
            let new = line.new.and_then(|_| after.next());
            for spans in cell(line, new.or(old), width, digits, Column::Both, p) {
                out.push(CodeRow {
                    line: Line::from(spans).into(),
                    old: None,
                    new: None,
                });
            }
            anchor(&mut out, Some(line), Some(line), width, p);
        }
    }
    out
}

fn anchor(
    out: &mut Vec<CodeRow>,
    old: Option<&DiffLine>,
    new: Option<&DiffLine>,
    width: usize,
    p: &Palette,
) {
    if let Some(last) = out.last_mut() {
        last.old = old.and_then(|line| line.old);
        last.new = new.and_then(|line| line.new);
    }
    if old.is_some_and(|l| l.no_newline) || new.is_some_and(|l| l.no_newline) {
        out.push(CodeRow {
            line: Line::styled(
                truncate(r"  \ No newline at end of file", width),
                p.overlay1,
            )
            .into(),
            old: None,
            new: None,
        });
    }
}

// Each side has its own syntax state. A removed block comment must not colour the
// lines added in its place. Skip syntax parsing on very long generated lines.
fn highlight(hunk: &Hunk, extension: &str, theme: &Theme, old: bool) -> impl Iterator<Item = Cell> {
    let mut code = String::new();
    for line in &hunk.lines {
        let number = if old { line.old } else { line.new };
        if number.is_some() {
            if line.text.len() > 4096 || code.len() > 512 * 1024 {
                return Vec::new().into_iter();
            }
            code.push_str(&line.text);
            code.push('\n');
        }
    }
    super::preview::guarded(|| ratatui_gfm::highlight(&code, extension, theme))
        .unwrap_or_default()
        .into_iter()
}

fn cell(
    line: &DiffLine,
    code: Option<Cell>,
    width: usize,
    digits: usize,
    column: Column,
    p: &Palette,
) -> Vec<Cell> {
    if width < 2 {
        return vec![vec![Span::raw(truncate(&line.text, width))]];
    }
    let (mark, ink, bg, strong) = match (line.old, line.new) {
        (None, _) => (" + ", p.green, p.added, p.added_word),
        (_, None) => (" - ", p.red, p.removed, p.removed_word),
        _ => ("   ", p.overlay1, p.base, p.base),
    };
    let number = |n: Option<u32>| n.map_or_else(|| " ".repeat(digits), |n| format!("{n:digits$}"));
    let numbers = match column {
        Column::Left => number(line.old),
        Column::Right => number(line.new),
        Column::Both => format!("{} {}", number(line.old), number(line.new)),
    };
    let mut gutter = numbers.len() + 3;
    let mut row = vec![
        Span::styled(numbers, Style::new().fg(p.subtext0).bg(bg)),
        Span::styled(mark, Style::new().fg(ink).bg(bg)),
    ];
    if gutter + 2 > width {
        row.clear();
        gutter = 0;
    }
    let mut used = gutter;
    let mut out = Vec::new();
    let mut changes = line.changed.iter().peekable();
    let mut offset = 0;
    let spans = match code {
        Some(spans) => spans,
        None => vec![Span::styled(line.text.as_str(), p.text)],
    };
    for span in spans {
        for s in span.content.graphemes(true) {
            let w = columns(s);
            if used + w > width && used > gutter {
                out.push(pad(row, width.saturating_sub(used), bg));
                row = vec![Span::styled(" ".repeat(gutter), Style::new().bg(bg))];
                used = gutter;
            }
            while changes.next_if(|range| range.end <= offset).is_some() {}
            let changed = changes.peek().is_some_and(|range| range.start <= offset);
            let style = span.style.bg(if changed { strong } else { bg });
            if let Some(last) = row.last_mut().filter(|last| last.style == style) {
                last.content.to_mut().push_str(s);
            } else {
                row.push(Span::styled(s.to_owned(), style));
            }
            used += w;
            offset += s.len();
        }
    }
    out.push(pad(row, width.saturating_sub(used), bg));
    out
}

fn pad(mut row: Cell, count: usize, bg: Color) -> Cell {
    if count > 0 {
        row.push(Span::styled(" ".repeat(count), Style::new().bg(bg)));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, diff::parse};

    fn draw(patch: &str, width: usize, split: bool) -> Vec<CodeRow> {
        let p = Palette::new(Theme::Dark, true);
        let h = &parse(patch)[0];
        let lines = rows(
            h,
            "src/pid.rs",
            width,
            split,
            &p,
            &ratatui_gfm::Theme::mocha(),
        );
        assert!(lines.iter().all(|l| l.line.width() <= width));
        lines
    }

    #[test]
    fn unified_keeps_syntax_colour_and_marks_only_the_changed_word() {
        let h = draw(
            "@@ -44,2 +45,2 @@ impl Pid {\n context\n-fn old() {}\n+fn new() {}",
            80,
            false,
        );
        assert!(
            h[0].line
                .to_string()
                .contains("@@ -44,2 +45,2 @@ impl Pid {")
        );
        assert!(h[1].line.to_string().contains("44  45   context"));
        assert!(h[2].line.to_string().contains("- fn old() {}"));
        assert!(h[3].line.to_string().contains("+ fn new() {}"));
        let p = Palette::new(Theme::Dark, true);
        let style = |text| {
            h[3].line
                .spans
                .iter()
                .find(|s| s.content == text)
                .unwrap()
                .style
        };
        assert_eq!(style("fn").fg, Some(p.mauve));
        assert_eq!(style("fn").bg, Some(p.added));
        assert_eq!(style("new").bg, Some(p.added_word));
        assert_eq!((h[2].old, h[2].new), (Some(45), None));
        assert_eq!((h[3].old, h[3].new), (None, Some(46)));
    }

    #[test]
    fn split_anchors_a_pair_below_both_wrapped_lines() {
        let h = draw(
            "@@ -7 +8,2 @@\n-let x = 1;\n+let x = 2;  // longer than this column can hold\n+more",
            56,
            true,
        );
        assert!(h[1].line.to_string().contains("7 - let x = 1;"));
        assert!(h[1].line.to_string().contains("8 + let x = 2;"));
        assert_eq!((h[1].old, h[1].new), (None, None));
        assert!(!h[2].line.to_string().contains("8 +"));
        let pair = &h[h.len() - 2];
        assert_eq!((pair.old, pair.new), (Some(7), Some(8)));
        let extra = h.last().unwrap();
        assert_eq!((extra.old, extra.new), (None, Some(9)));
        assert!(extra.line.to_string().contains("9 + more"));
    }

    #[test]
    fn wide_characters_wrap_without_splitting_an_emoji_or_losing_the_number() {
        let patch = "@@ -0,0 +1 @@\n+\t日本👩‍🔬語\x1b\n\\ No newline at end of file";
        let h = draw(patch, 15, false);
        assert!(h.iter().any(|r| r.line.to_string().contains("👩‍🔬")));
        assert!(!h.iter().any(|r| r.line.to_string().contains('\x1b')));
        assert_eq!(h[h.len() - 2].new, Some(1));
        assert_eq!(h.last().unwrap().new, None);
        draw("@@ -0,0 +1 @@\n+日本", 1, false);
    }

    #[test]
    fn a_generated_line_can_still_be_read_when_syntax_is_too_expensive() {
        let patch = format!("@@ -1 +1 @@\n-{}\n+updated", "x".repeat(4200));
        let h = draw(&patch, 52, false);
        assert_eq!(h.iter().filter(|r| r.old.is_some()).count(), 1);
        assert_eq!(
            h.iter()
                .map(|r| r.line.to_string().matches('x').count())
                .sum::<usize>(),
            4200
        );
        assert!(h.last().unwrap().line.to_string().contains("updated"));
    }
}
