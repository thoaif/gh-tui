//! The list view: a table of the pull requests that pass the filters.

use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Cell, HighlightSpacing, Row as TableRow, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table,
};

use super::text::{fit, pad, spans_width, width};
use super::theme::Palette;
use super::{App, GUTTER, Hit, ago, unread_dot};
use crate::model::ReviewState;
use crate::records::Standing;
use crate::rules::Row;

/// Columns between two columns.
const SPACING: usize = 2;
/// The columns of the selection mark and the unread dot.
const MARK: usize = 3;
/// The width of the Notes column when it says only `noted` or `stale`.
pub(super) const NOTES: usize = 5;
/// The width of the Notes column when the start of the note follows.
pub(super) const NOTES_WIDE: usize = 32;
/// The width of the Status column: the longest name, Changes Requested.
const STATUS: usize = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Number,
    Title,
    Status,
    Notes,
    Author,
    Target,
    ReviewedBy,
    Requested,
    Assignees,
    Updated,
    /// A plugin's column of marks, by the plugin's place in [`App::plugins`].
    Plugin(usize),
}

impl Column {
    const ORDER: [Self; 10] = [
        Self::Number,
        Self::Title,
        Self::Status,
        Self::Notes,
        Self::Author,
        Self::Target,
        Self::ReviewedBy,
        Self::Requested,
        Self::Assignees,
        Self::Updated,
    ];

    fn heading(self) -> &'static str {
        match self {
            Self::Number => "#",
            Self::Title => "Title",
            Self::Status => "Status",
            Self::Notes => "Notes",
            Self::Author => "Author",
            Self::Target => "Target",
            Self::ReviewedBy => "Reviewed by",
            Self::Requested => "Requested",
            Self::Assignees => "Assignees",
            Self::Updated => "Updated",
            Self::Plugin(_) => "",
        }
    }
}

/// The columns that fit in `room` columns, with their widths. Number, title, status and
/// age always show, and so do the `plugins` one-character columns, after the number. The
/// others join, most useful first, while the title keeps 24 columns, and 40 for the
/// people and the start of the note.
fn columns(rows: &[&Row], room: usize, plugins: usize) -> Vec<(Column, usize)> {
    let widest = |of: &dyn Fn(&Row) -> usize, least: usize, most: usize| {
        rows.iter()
            .map(|row| of(row))
            .max()
            .unwrap_or(0)
            .clamp(least, most)
    };
    let number = widest(&|row| row.pr.number.to_string().len(), 1, 8);
    let author = widest(&|row| width(&row.pr.author), 6, 14);
    let target = widest(&|row| width(&row.pr.base), 6, 20);
    let mut picked = vec![
        (Column::Number, number),
        (Column::Status, STATUS),
        (Column::Updated, 7),
    ];
    let mut used = number + STATUS + 7 + 3 * SPACING + plugins * (1 + SPACING);
    for (column, size, title_keeps) in [
        (Column::Notes, NOTES, 24),
        (Column::Target, target, 24),
        (Column::Author, author, 24),
        (Column::ReviewedBy, 18, 40),
        (Column::Requested, 16, 40),
        (Column::Assignees, 12, 40),
    ] {
        if room.saturating_sub(used + size + SPACING) >= title_keeps {
            picked.push((column, size));
            used += size + SPACING;
        }
    }
    used += widen_notes(&mut picked, Column::Notes, room.saturating_sub(used));
    picked.push((Column::Title, room.saturating_sub(used).max(8)));
    let mut ordered = Vec::new();
    for column in Column::ORDER {
        if let Some(&picked) = picked.iter().find(|(c, _)| *c == column) {
            ordered.push(picked);
        }
        if column == Column::Number {
            ordered.extend((0..plugins).map(|i| (Column::Plugin(i), 1)));
        }
    }
    ordered
}

impl App {
    pub(super) fn list(&mut self, frame: &mut Frame, area: Rect, focus: bool) {
        let p = self.palette;
        let visible: Vec<&Row> = self.rows.iter().filter(|row| self.shown(row)).collect();
        let in_scope = self.rows.iter().filter(|row| self.in_scope(row)).count();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focus { p.lavender } else { p.surface1 }))
            .title(Line::styled(
                " Pull requests ",
                Style::new().fg(p.text).bold(),
            ))
            .title_top(
                Line::styled(format!(" {} of {} ", visible.len(), in_scope), p.overlay1)
                    .right_aligned(),
            );
        let inner = block.inner(area);
        if visible.is_empty() {
            frame.render_widget(block, area);
            let message = if self.filtered() {
                "No pull request matches. Esc clears the filters."
            } else {
                "No open pull requests."
            };
            let at = Rect {
                y: inner.y + inner.height / 2,
                height: 1.min(inner.height),
                ..inner
            };
            frame.render_widget(Line::styled(message, p.overlay1).centered(), at);
            return;
        }

        let room = (inner.width as usize).saturating_sub(MARK);
        let columns = columns(&visible, room, self.plugins.len());
        let header = TableRow::new(columns.iter().map(|&(column, size)| {
            let heading = column.heading();
            let text = match column {
                Column::Updated => format!("{heading:>size$}"),
                Column::Plugin(i) => self.plugins[i].plugin.heading.to_string(),
                _ => heading.to_owned(),
            };
            Cell::from(Span::raw(text))
        }))
        .style(Style::new().fg(p.subtext1).bold());
        let now = self.now();
        let rows: Vec<TableRow> = visible
            .iter()
            .map(|row| {
                let selected = self.selected == Some(row.pr.number);
                TableRow::new(columns.iter().map(|&(column, size)| {
                    let spans = self.cell(row, (column, size), selected, now);
                    let spans = if column == Column::Updated {
                        let used = spans_width(&spans).min(size);
                        let mut padded = vec![Span::raw(" ".repeat(size - used))];
                        padded.extend(spans);
                        padded
                    } else {
                        pad(spans, size)
                    };
                    Cell::from(Line::from(fit(spans, size)))
                }))
            })
            .collect();
        let selected = visible
            .iter()
            .position(|row| Some(row.pr.number) == self.selected);
        self.table.select(selected);
        let table = Table::new(
            rows,
            columns
                .iter()
                .map(|&(_, size)| Constraint::Length(size as u16)),
        )
        .header(header)
        .column_spacing(SPACING as u16)
        .highlight_symbol(Text::from(Span::styled(GUTTER, p.lavender)))
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().bg(p.surface0))
        .block(block);
        frame.render_stateful_widget(table, area, &mut self.table);

        let body = inner.height.saturating_sub(1) as usize;
        let offset = self.table.offset();
        let numbers: Vec<u64> = visible.iter().map(|row| row.pr.number).collect();
        for (i, number) in numbers.iter().enumerate().skip(offset).take(body) {
            let y = inner.y + 1 + (i - offset) as u16;
            self.hit(
                Rect {
                    y,
                    height: 1,
                    ..inner
                },
                Hit::Row(*number),
            );
            if self.records.is_unread(*number) {
                unread_dot(frame, inner, y, p.blue);
            }
        }
        if numbers.len() > body {
            let mut state = ScrollbarState::new(numbers.len().saturating_sub(body))
                .position(offset)
                .viewport_content_length(body);
            let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(None)
                .thumb_symbol("┃")
                .thumb_style(Style::new().fg(p.overlay1));
            let track = area.inner(Margin::new(0, 2));
            frame.render_stateful_widget(bar, track, &mut state);
        }
    }

    fn cell(
        &self,
        row: &Row,
        (column, size): (Column, usize),
        selected: bool,
        now: jiff::Timestamp,
    ) -> Vec<Span<'static>> {
        let p = self.palette;
        let pr = &row.pr;
        let people = |names: &[String]| vec![Span::styled(names.join(", "), p.subtext1)];
        match column {
            Column::Number => vec![Span::styled(pr.number.to_string(), p.overlay1)],
            Column::Title => self.title_spans(&pr.title, selected),
            Column::Status => vec![Span::styled(row.status.name(), p.status(row.status))],
            Column::Notes => notes_spans(self.records.standing(pr), size, &p),
            Column::Author => {
                let color = if pr.author == self.viewer {
                    p.lavender
                } else {
                    p.subtext1
                };
                vec![Span::styled(pr.author.clone(), color)]
            }
            Column::Target => {
                let color = if row.depends_on.is_some() {
                    p.teal
                } else {
                    p.overlay1
                };
                vec![Span::styled(pr.base.clone(), color)]
            }
            Column::ReviewedBy => {
                let mut spans = Vec::new();
                for (i, (login, state)) in row.standing.iter().enumerate() {
                    if i > 0 {
                        spans.push(Span::styled(", ", p.overlay1));
                    }
                    spans.push(Span::styled(login.clone(), p.subtext1));
                    match state {
                        ReviewState::Approved => spans.push(Span::styled(" ✓", p.green)),
                        ReviewState::ChangesRequested => spans.push(Span::styled(" ▲", p.peach)),
                        _ => {}
                    }
                }
                spans
            }
            Column::Requested => people(&pr.requested),
            Column::Assignees => people(&pr.assignees),
            Column::Updated => vec![Span::styled(ago(pr.updated_at, now), p.overlay1)],
            Column::Plugin(i) => match self.plugin_shown(i, pr.number) {
                Some(shown) => match shown.mark {
                    Some(mark) => vec![Span::styled(mark.to_string(), self.mark_color(shown))],
                    None => Vec::new(),
                },
                None => Vec::new(),
            },
        }
    }

    /// A title, with the search marked in it.
    pub(super) fn title_spans(&self, title: &str, bold: bool) -> Vec<Span<'static>> {
        let p = self.palette;
        let base = if bold {
            Style::new().fg(p.text).bold()
        } else {
            Style::new().fg(p.text)
        };
        let search = self.search.trim().to_lowercase();
        let lower = title.to_lowercase();
        // Lower-casing can change byte lengths, and then the match is not marked.
        let found = (!search.is_empty() && lower.len() == title.len())
            .then(|| lower.find(&search))
            .flatten();
        match found {
            Some(start) if title.is_char_boundary(start + search.len()) => {
                let end = start + search.len();
                vec![
                    Span::styled(title[..start].to_owned(), base),
                    Span::styled(
                        title[start..end].to_owned(),
                        Style::new().fg(p.pink).bold().underlined(),
                    ),
                    Span::styled(title[end..].to_owned(), base),
                ]
            }
            _ => vec![Span::styled(title.to_owned(), base)],
        }
    }
}

/// Widens the `notes` column among `picked` so that the start of the note shows, when
/// `left` columns are free and the title keeps 40 of them. Gives the columns it took.
pub(super) fn widen_notes<C: PartialEq>(picked: &mut [(C, usize)], notes: C, left: usize) -> usize {
    let more = NOTES_WIDE - NOTES;
    match picked.iter_mut().find(|(column, _)| *column == notes) {
        Some((_, size)) if left.saturating_sub(more) >= 40 => {
            *size = NOTES_WIDE;
            more
        }
        _ => 0,
    }
}

pub(super) fn notes_spans(
    standing: Option<Standing>,
    size: usize,
    p: &Palette,
) -> Vec<Span<'static>> {
    let Some(standing) = standing else {
        return Vec::new();
    };
    let (word, color, text) = match standing {
        Standing::Current(_) => ("noted", p.subtext0, p.subtext0),
        Standing::Stale(_) => ("stale", p.yellow, p.overlay0),
    };
    let mut spans = vec![Span::styled(word, color)];
    let note = standing
        .record()
        .note
        .split_whitespace()
        .collect::<Vec<_>>();
    if size > NOTES && !note.is_empty() {
        spans.push(Span::styled(
            format!(" {}", note.join(" ")),
            Style::new().fg(text).italic(),
        ));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_gives_up_optional_columns_first() {
        let wide = columns(&[], 200, 0);
        assert!(wide.contains(&(Column::Notes, NOTES_WIDE)), "{wide:?}");
        let middle = columns(&[], 132, 0);
        assert!(middle.contains(&(Column::Notes, NOTES)), "{middle:?}");
        let narrow = columns(&[], 60, 0);
        let names: Vec<Column> = narrow.iter().map(|(c, _)| *c).collect();
        assert_eq!(
            names,
            [
                Column::Number,
                Column::Title,
                Column::Status,
                Column::Updated
            ]
        );
        let total: usize = narrow.iter().map(|(_, w)| w).sum::<usize>() + 3 * SPACING;
        assert_eq!(total, 60);
    }

    #[test]
    fn plugin_columns_follow_the_number_and_stay_when_room_is_short() {
        let narrow = columns(&[], 60, 2);
        let names: Vec<Column> = narrow.iter().map(|(c, _)| *c).collect();
        assert_eq!(
            names,
            [
                Column::Number,
                Column::Plugin(0),
                Column::Plugin(1),
                Column::Title,
                Column::Status,
                Column::Updated
            ]
        );
        let total: usize = narrow.iter().map(|(_, w)| w).sum::<usize>() + 5 * SPACING;
        assert_eq!(total, 60);
    }
}
