//! The Issues tab: a table of the open issues that pass the filters, and the details of
//! the selected one.

use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Cell, HighlightSpacing, Row as TableRow, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table,
};

use super::detail::PanelAction;
use super::text::{fit, pad, spans_width, width, wrap};
use super::{Action, App, Hit, ago, theme};
use crate::records::Standing;
use crate::rules::{IssueRow, IssueStatus};

/// Columns between two columns.
const SPACING: usize = 2;
/// The columns of the selection mark.
const MARK: usize = 2;
/// The width of the names in front of the facts in the details.
const LABEL: usize = 12;
/// The most rows of the latest comment the details show.
const LATEST_ROWS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Number,
    Title,
    Status,
    Fix,
    Labels,
    Note,
    Author,
    Assignees,
    Comments,
    Updated,
}

impl Column {
    const ORDER: [Self; 10] = [
        Self::Number,
        Self::Title,
        Self::Status,
        Self::Fix,
        Self::Labels,
        Self::Note,
        Self::Author,
        Self::Assignees,
        Self::Comments,
        Self::Updated,
    ];

    fn heading(self) -> &'static str {
        match self {
            Self::Number => "#",
            Self::Title => "Title",
            Self::Status => "Status",
            Self::Fix => "Fix",
            Self::Labels => "Labels",
            Self::Note => "Note",
            Self::Author => "Author",
            Self::Assignees => "Assignees",
            Self::Comments => "Comments",
            Self::Updated => "Updated",
        }
    }

    /// Counts and ages line up on the right.
    fn right(self) -> bool {
        matches!(self, Self::Comments | Self::Updated)
    }
}

/// The columns that fit in `room` columns, with their widths. Number, title, status and
/// age always show. Fix, labels, note and author join while the title keeps 24 columns;
/// assignees and comments need 40 for it.
fn columns(rows: &[&IssueRow], room: usize) -> Vec<(Column, usize)> {
    let widest = |of: &dyn Fn(&IssueRow) -> usize, least: usize, most: usize| {
        rows.iter()
            .map(|row| of(row))
            .max()
            .unwrap_or(0)
            .clamp(least, most)
    };
    let number = widest(&|row| row.issue.number.to_string().len(), 1, 8);
    let fix = widest(&|row| fix_width(row), 3, 12);
    let author = widest(&|row| width(&row.issue.author), 6, 14);
    let assignees = widest(&|row| width(&row.issue.assignees.join(", ")), 9, 20);
    let mut picked = vec![
        (Column::Number, number),
        (Column::Status, 13),
        (Column::Updated, 7),
    ];
    let mut used = number + 13 + 7 + 3 * SPACING;
    for (column, size, title_keeps) in [
        (Column::Fix, fix, 24),
        (Column::Labels, 14, 24),
        (Column::Note, 6, 24),
        (Column::Author, author, 24),
        (Column::Assignees, assignees, 40),
        (Column::Comments, 8, 40),
    ] {
        if room.saturating_sub(used + size + SPACING) >= title_keeps {
            picked.push((column, size));
            used += size + SPACING;
        }
    }
    picked.push((Column::Title, room.saturating_sub(used).max(8)));
    Column::ORDER
        .into_iter()
        .filter_map(|column| picked.iter().find(|(c, _)| *c == column).copied())
        .collect()
}

/// The width of the Fix cell: `#108 ○`, and `+1` for each further pull request.
fn fix_width(row: &IssueRow) -> usize {
    match row.issue.fixes.as_slice() {
        [] => 0,
        [first, rest @ ..] => {
            let more = if rest.is_empty() {
                0
            } else {
                3 + rest.len().to_string().len()
            };
            first.to_string().len() + 3 + more
        }
    }
}

impl App {
    pub(super) fn issue_list(&mut self, frame: &mut Frame, area: Rect, focus: bool) {
        let p = self.palette;
        let visible: Vec<&IssueRow> = self
            .issue_rows
            .iter()
            .filter(|row| self.issue_shown(row))
            .collect();
        let in_scope = self
            .issue_rows
            .iter()
            .filter(|row| self.issue_in_scope(row))
            .count();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focus { p.lavender } else { p.surface1 }))
            .title(Line::styled(" Issues ", Style::new().fg(p.text).bold()))
            .title_top(
                Line::styled(format!(" {} of {} ", visible.len(), in_scope), p.overlay1)
                    .right_aligned(),
            );
        let inner = block.inner(area);
        if visible.is_empty() {
            frame.render_widget(block, area);
            let message = if self.filtered() {
                "No issue matches. Esc clears the filters."
            } else {
                "No open issues."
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
        let columns = columns(&visible, room);
        let header = TableRow::new(columns.iter().map(|&(column, size)| {
            let heading = column.heading();
            let text = if column.right() {
                format!("{heading:>size$}")
            } else {
                heading.to_owned()
            };
            Cell::from(Span::raw(text))
        }))
        .style(Style::new().fg(p.subtext1).bold());
        let now = self.now();
        let rows: Vec<TableRow> = visible
            .iter()
            .map(|row| {
                let selected = self.selected_issue == Some(row.issue.number);
                TableRow::new(columns.iter().map(|&(column, size)| {
                    let spans = self.issue_cell(row, column, selected, now);
                    let spans = if column.right() {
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
            .position(|row| Some(row.issue.number) == self.selected_issue);
        self.issue_table.select(selected);
        let table = Table::new(
            rows,
            columns
                .iter()
                .map(|&(_, size)| Constraint::Length(size as u16)),
        )
        .header(header)
        .column_spacing(SPACING as u16)
        .highlight_symbol(Text::from(Span::styled("▌ ", p.lavender)))
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().bg(p.surface0))
        .block(block);
        frame.render_stateful_widget(table, area, &mut self.issue_table);

        let body = inner.height.saturating_sub(1) as usize;
        let offset = self.issue_table.offset();
        let numbers: Vec<u64> = visible.iter().map(|row| row.issue.number).collect();
        for (i, number) in numbers.iter().enumerate().skip(offset).take(body) {
            let y = inner.y + 1 + (i - offset) as u16;
            self.hit(
                Rect {
                    y,
                    height: 1,
                    ..inner
                },
                Hit::Issue(*number),
            );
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

    /// The color of a login: lavender for the viewer.
    fn login_color(&self, login: &str) -> ratatui::style::Color {
        if login == self.viewer {
            self.palette.lavender
        } else {
            self.palette.subtext1
        }
    }

    /// What one cell of the issue table shows.
    fn issue_cell(
        &self,
        row: &IssueRow,
        column: Column,
        selected: bool,
        now: jiff::Timestamp,
    ) -> Vec<Span<'static>> {
        let p = self.palette;
        let issue = &row.issue;
        match column {
            Column::Number => vec![Span::styled(issue.number.to_string(), p.overlay1)],
            Column::Title => self.title_spans(&issue.title, selected),
            Column::Status => {
                let color = p.issue_status(row.status);
                vec![
                    Span::styled(format!("{} ", theme::issue_glyph(row.status)), color),
                    Span::styled(row.status.name(), color),
                ]
            }
            Column::Fix => self.fix_spans(row),
            Column::Labels => vec![Span::styled(issue.labels.join(", "), p.subtext0)],
            Column::Note => match self.records.issue_standing(issue) {
                Some(Standing::Current(_)) => vec![Span::styled("noted", p.subtext0)],
                Some(Standing::Stale(_)) => vec![Span::styled("stale", p.yellow)],
                None => Vec::new(),
            },
            Column::Author => vec![Span::styled(
                issue.author.clone(),
                self.login_color(&issue.author),
            )],
            Column::Assignees => {
                let mut spans = Vec::new();
                for (i, login) in issue.assignees.iter().enumerate() {
                    if i > 0 {
                        spans.push(Span::styled(", ", p.overlay1));
                    }
                    spans.push(Span::styled(login.clone(), self.login_color(login)));
                }
                spans
            }
            Column::Comments => match issue.comment_count {
                0 => Vec::new(),
                n => vec![Span::styled(n.to_string(), p.overlay1)],
            },
            Column::Updated => {
                let age = ago(issue.updated_at, now);
                if row.quiet {
                    vec![Span::styled(
                        format!("{} {age}", theme::QUIET_GLYPH),
                        p.yellow,
                    )]
                } else {
                    vec![Span::styled(age, p.overlay1)]
                }
            }
        }
    }

    /// The pull request that will close the issue, with its own status glyph: `#102 ●` is
    /// a fix waiting on review. `+1` counts any further one.
    fn fix_spans(&self, row: &IssueRow) -> Vec<Span<'static>> {
        let p = self.palette;
        let Some((&first, rest)) = row.issue.fixes.split_first() else {
            return Vec::new();
        };
        let mut spans = vec![Span::styled(format!("#{first} "), p.subtext1)];
        match self.row(first) {
            Some(pr) => spans.push(Span::styled(theme::glyph(pr.status), p.status(pr.status))),
            // A draft, or one the config leaves out.
            None => spans.push(Span::styled("·", p.overlay0)),
        }
        if !rest.is_empty() {
            spans.push(Span::styled(format!(" +{}", rest.len()), p.overlay1));
        }
        spans
    }

    /// Draws the details of the selected issue. `over` is true when they cover the list
    /// on a narrow screen.
    pub(super) fn issue_detail(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        let Some(row) = self.selected_issue_row().cloned() else {
            return;
        };
        let edit = if self.records.records.contains_key(&row.issue.number) {
            "edit note"
        } else {
            "write note"
        };
        let mut actions: Vec<PanelAction> = vec![
            ("p".into(), "preview".into(), Action::Preview),
            ("n".into(), edit.into(), Action::Note),
        ];
        if !row.issue.fixes.is_empty() {
            actions.push(("f".into(), "fix".into(), Action::GoToFix));
        }
        actions.push(("o".into(), "open".into(), Action::Open));
        actions.push(("a".into(), "assign".into(), Action::Assign));
        self.detail_panel(frame, area, over, actions, |app, width| {
            app.issue_detail_lines(&row, width)
        });
    }

    fn issue_detail_lines(&self, row: &IssueRow, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let issue = &row.issue;
        let now = self.now();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            lines.extend(
                wrap(text, width)
                    .into_iter()
                    .map(|line| Line::styled(line, style)),
            );
        };

        para(&mut lines, &issue.title, Style::new().fg(p.text).bold());
        lines.push(Line::from(fit(
            vec![
                Span::styled(format!("#{} by ", issue.number), p.overlay1),
                Span::styled(issue.author.clone(), self.login_color(&issue.author)),
                Span::styled(
                    format!(", opened {} ago", ago(issue.created_at, now)),
                    p.overlay1,
                ),
            ],
            width,
        )));

        lines.push(Line::default());
        lines.push(Line::styled(
            format!("{} {}", theme::issue_glyph(row.status), row.status.name()),
            Style::new().fg(p.issue_status(row.status)).bold(),
        ));
        para(&mut lines, row.status.meaning(), Style::new().fg(p.text));
        for line in issue_evidence(row, now) {
            para(&mut lines, &line, Style::new().fg(p.subtext0));
        }
        if row.quiet {
            let days = now.duration_since(issue.updated_at).as_secs() / 86_400;
            let quiet = format!(
                "{} Quiet: no comment or change in {days} days.",
                theme::QUIET_GLYPH
            );
            para(&mut lines, &quiet, Style::new().fg(p.yellow));
        }

        lines.push(Line::default());
        let label = |name: &str| Span::styled(format!("{name:<LABEL$}"), p.overlay1);
        for (i, &number) in issue.fixes.iter().enumerate() {
            let name = if i == 0 { "Fixed by" } else { "" };
            let mut spans = vec![
                label(name),
                Span::styled(format!("#{number} "), Style::new().fg(p.text).bold()),
            ];
            match self.row(number) {
                Some(pr) => {
                    spans.push(Span::styled(
                        format!("{} {}", theme::glyph(pr.status), pr.status.name()),
                        p.status(pr.status),
                    ));
                    lines.push(Line::from(fit(spans, width)));
                    for text in wrap(&pr.pr.title, width.saturating_sub(LABEL).max(8)) {
                        lines.push(Line::from(vec![label(""), Span::styled(text, p.subtext0)]));
                    }
                }
                None => {
                    spans.push(Span::styled("a draft, or left out of the list", p.overlay1));
                    lines.push(Line::from(fit(spans, width)));
                }
            }
        }
        let mut fact = |name: &str, value: String, style: Style| {
            if value.is_empty() {
                return;
            }
            let wrapped = wrap(&value, width.saturating_sub(LABEL).max(8));
            for (i, text) in wrapped.into_iter().enumerate() {
                lines.push(Line::from(vec![
                    label(if i == 0 { name } else { "" }),
                    Span::styled(text, style),
                ]));
            }
        };
        let plain = Style::new().fg(p.text);
        fact("Assignees", issue.assignees.join(", "), plain);
        fact("Comments", comment_counts(row), plain);
        if issue.thumbs_up > 0 {
            fact("Thumbs up", issue.thumbs_up.to_string(), plain);
        }
        fact(
            "Milestone",
            issue.milestone.clone().unwrap_or_default(),
            plain,
        );
        fact(
            "Labels",
            issue.labels.join(", "),
            Style::new().fg(p.subtext1),
        );

        if let Some(last) = issue.comments.last() {
            lines.push(Line::default());
            lines.push(heading("Latest comment", width, &p));
            let side = if last.is_bot {
                ", a bot, "
            } else if last.on_team {
                ", on the team, "
            } else {
                ", outside the team, "
            };
            lines.push(Line::from(fit(
                vec![
                    Span::styled(last.author.clone(), self.login_color(&last.author)),
                    Span::styled(format!("{side}{} ago", ago(last.at, now)), p.overlay1),
                ],
                width,
            )));
            if let Some(text) = &issue.latest {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut wrapped = wrap(&text, width);
                if wrapped.len() > LATEST_ROWS {
                    wrapped.truncate(LATEST_ROWS);
                    if let Some(last) = wrapped.last_mut() {
                        last.push('…');
                    }
                }
                let style = Style::new().fg(p.subtext0).italic();
                lines.extend(wrapped.into_iter().map(|line| Line::styled(line, style)));
            }
        }

        lines.push(Line::default());
        lines.push(heading("Note", width, &p));
        match self.records.issue_standing(issue) {
            Some(standing) => {
                let record = standing.record();
                if !record.note.is_empty() {
                    para(&mut lines, &record.note, Style::new().fg(p.text));
                }
                lines.push(Line::styled(
                    format!("{} on {}", record.by, super::day(record.at)),
                    p.overlay1,
                ));
                if standing.is_stale() {
                    let warning = "Stale: written before the latest comment.";
                    para(&mut lines, warning, Style::new().fg(p.yellow));
                }
            }
            None => lines.push(Line::styled("No note yet.", p.overlay1)),
        }
        lines
    }
}

/// A bold name followed by a rule to the edge.
fn heading(name: &str, width: usize, p: &theme::Palette) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{name} "), Style::new().fg(p.text).bold()),
        Span::styled("─".repeat(width.saturating_sub(name.len() + 1)), p.surface1),
    ])
}

/// How many comments the issue has, and from which side, in words.
fn comment_counts(row: &IssueRow) -> String {
    let total = row.issue.comment_count;
    if total == 0 {
        return "none".to_owned();
    }
    let team = row.people().filter(|c| c.on_team).count();
    let others = row.people().filter(|c| !c.on_team).count();
    let bots = row.issue.comments.iter().filter(|c| c.is_bot).count();
    let mut text = match (team, others) {
        (0, 0) => total.to_string(),
        (_, 0) if total == 1 => "1, from the team".to_owned(),
        (_, 0) => format!("{total}, all from the team"),
        (0, _) if total == 1 => "1, from outside the team".to_owned(),
        (0, _) => format!("{total}, none from the team"),
        _ => format!("{total}: {team} from the team, {others} from others"),
    };
    if bots > 0 {
        let s = if bots == 1 { "" } else { "s" };
        text.push_str(&format!(", {bots} bot{s}"));
    }
    let seen = row.issue.comments.len();
    if (seen as u32) < total {
        text.push_str(&format!(", among the latest {seen}"));
    }
    text
}

/// The facts the status rests on: who spoke last, and when.
fn issue_evidence(row: &IssueRow, now: jiff::Timestamp) -> Vec<String> {
    let issue = &row.issue;
    let last = row.people().next_back();
    let last_team = row.last_from_team();
    let when = |at| ago(at, now);
    let line = match row.status {
        IssueStatus::FixOpen => match issue.fixes.as_slice() {
            [one] => format!("#{one} says it closes this issue, so its review is the next step."),
            many => format!(
                "{} say they close this issue, so their review is the next step.",
                many.iter()
                    .map(|n| format!("#{n}"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
        },
        IssueStatus::NeedsReply => match (last, last_team) {
            (Some(last), Some(team)) => format!(
                "{}, outside the team, commented {} ago, after {} commented {} ago.",
                last.author,
                when(last.at),
                team.author,
                when(team.at)
            ),
            _ => return Vec::new(),
        },
        IssueStatus::Assigned => {
            let are = if issue.assignees.len() > 1 {
                "are"
            } else {
                "is"
            };
            let since = match (last_team, last) {
                (Some(team), _) => format!("The team last commented {} ago.", when(team.at)),
                (None, Some(_)) => "Nobody on the team has commented.".to_owned(),
                (None, None) => "Nobody has commented.".to_owned(),
            };
            format!("{} {are} assigned. {since}", issue.assignees.join(" and "))
        }
        IssueStatus::Answered => match last {
            Some(last) => format!(
                "{} commented {} ago. Nobody has commented since.",
                last.author,
                when(last.at)
            ),
            None => return Vec::new(),
        },
        IssueStatus::New => {
            let people = row.people().count();
            if people > 0 {
                let comments = if people == 1 { "comment" } else { "comments" };
                format!(
                    "{people} {comments}, none from the team. Opened {} ago.",
                    when(issue.created_at)
                )
            } else if issue.author_on_team {
                format!(
                    "{}, on the team, opened it {} ago. Nobody has commented or been assigned \
                     since.",
                    issue.author,
                    when(issue.created_at)
                )
            } else {
                format!("Opened {} ago. No comments yet.", when(issue.created_at))
            }
        }
    };
    vec![line]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_gives_up_optional_columns_first() {
        let names = |room| -> Vec<Column> { columns(&[], room).iter().map(|(c, _)| *c).collect() };
        assert_eq!(
            names(50),
            [
                Column::Number,
                Column::Title,
                Column::Status,
                Column::Updated
            ]
        );
        let wide = names(200);
        assert!(wide.contains(&Column::Comments) && wide.contains(&Column::Assignees));
        assert!(
            names(60).contains(&Column::Fix),
            "the title keeps 24 beside it"
        );
        let total: usize = columns(&[], 50).iter().map(|(_, w)| w).sum::<usize>() + 3 * SPACING;
        assert_eq!(total, 50);
    }
}
