//! Laying a table out in a given width.

use pulldown_cmark::Alignment;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::wrap::{self, Row};

/// A table as read: the first row is the header, and each cell is its styled text.
pub(crate) struct Table {
    pub alignments: Vec<Alignment>,
    pub rows: Vec<Vec<Row>>,
}

/// Between two columns; it takes three columns.
const SEPARATOR: &str = " │ ";

/// The rows that draw `table` in `width` columns: a space, then the cells with ` │ `
/// between them, and a `─┼─` rule under the header. Columns take the width their content
/// needs; when that is too much, the widest give way first and their cells wrap.
pub(crate) fn lay_out(table: &Table, width: usize, rule: Style) -> Vec<Row> {
    let count = table
        .rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(table.alignments.len());
    if count == 0 {
        return Vec::new();
    }
    let natural: Vec<usize> = (0..count)
        .map(|column| {
            table
                .rows
                .iter()
                .filter_map(|row| row.get(column))
                .map(|cell| wrap::width(cell))
                .max()
                .unwrap_or(0)
                .max(1)
        })
        .collect();
    let room = width.saturating_sub(1 + 3 * (count - 1));
    let widths = share(&natural, room);

    let mut out = Vec::new();
    for (index, cells) in table.rows.iter().enumerate() {
        let header = index == 0;
        let wrapped: Vec<Vec<Row>> = (0..count)
            .map(|column| {
                let mut cell = cells.get(column).cloned().unwrap_or_default();
                if header {
                    for span in &mut cell {
                        span.style = span.style.add_modifier(Modifier::BOLD);
                    }
                }
                wrap::words(&cell, widths[column])
            })
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(0).max(1);
        for line in 0..height {
            let mut row = vec![Span::raw(" ")];
            for (column, cell) in wrapped.iter().enumerate() {
                if column > 0 {
                    row.push(Span::styled(SEPARATOR, rule));
                }
                let part = cell.get(line).cloned().unwrap_or_default();
                let alignment = table.alignments.get(column).copied();
                row.extend(align(part, widths[column], alignment));
            }
            out.push(wrap::join(row));
        }
        if header {
            let rules: Vec<String> = widths.iter().map(|&w| "─".repeat(w)).collect();
            let line = format!("─{}", rules.join("─┼─"));
            out.push(vec![Span::styled(line, rule)]);
        }
    }
    out
}

/// Column widths that fit `room`: a column that needs less than an equal share keeps what
/// it needs, and the rest split what is left.
fn share(natural: &[usize], room: usize) -> Vec<usize> {
    if natural.iter().sum::<usize>() <= room {
        return natural.to_vec();
    }
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&column| natural[column]);
    let mut widths = vec![1; natural.len()];
    let mut left = room;
    for (done, &column) in order.iter().enumerate() {
        let fair = left / (natural.len() - done);
        let width = natural[column].min(fair).max(1);
        widths[column] = width;
        left = left.saturating_sub(width);
    }
    widths
}

fn align(part: Row, width: usize, alignment: Option<Alignment>) -> Row {
    let spare = width.saturating_sub(wrap::width(&part));
    let (before, after) = match alignment {
        Some(Alignment::Right) => (spare, 0),
        Some(Alignment::Center) => (spare / 2, spare - spare / 2),
        _ => (0, spare),
    };
    let mut row = Vec::with_capacity(part.len() + 2);
    if before > 0 {
        row.push(Span::raw(" ".repeat(before)));
    }
    row.extend(part);
    if after > 0 {
        row.push(Span::raw(" ".repeat(after)));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(text: &str) -> Row {
        vec![Span::raw(text.to_owned())]
    }

    fn text(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| row.iter().map(|span| span.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn columns_line_up_and_honour_alignment() {
        let table = Table {
            alignments: vec![Alignment::Left, Alignment::Right, Alignment::Center],
            rows: vec![
                vec![cell("Start"), cell("Overshoot"), cell("Settles in")],
                vec![cell("Warm"), cell("3.1%"), cell("0.8 s")],
            ],
        };
        let rows = lay_out(&table, 80, Style::new());
        assert_eq!(
            text(&rows),
            [
                " Start │ Overshoot │ Settles in",
                "───────┼───────────┼───────────",
                " Warm  │      3.1% │   0.8 s   ",
            ]
        );
        assert!(rows[0][1].style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_table_too_wide_wraps_its_widest_cells() {
        let table = Table {
            alignments: vec![Alignment::None, Alignment::None],
            rows: vec![
                vec![cell("Run"), cell("Notes")],
                vec![cell("b-14"), cell("drift grows after twenty minutes")],
            ],
        };
        let rows = text(&lay_out(&table, 24, Style::new()));
        assert!(
            rows.iter()
                .all(|row| unicode_width::UnicodeWidthStr::width(row.as_str()) <= 24),
            "{rows:#?}"
        );
        assert_eq!(
            rows[2..],
            [
                " b-14 │ drift grows     ",
                "      │ after twenty    ",
                "      │ minutes         ",
            ]
        );
    }
}
