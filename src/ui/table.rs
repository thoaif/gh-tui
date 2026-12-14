//! One table drawn from a list of columns. Each column shows one field of the
//! [`Registry`]: it reads the field's value on each row and draws it by the field's type,
//! or in a way of its own for the few columns that need one, such as the status in its
//! color. The List and Issues tabs are this table, with the columns of [`pull_requests`]
//! and [`issues`].
//!
//! A column can drop on a narrow terminal. Columns that never drop show first, then those
//! that can join one by one while the title keeps enough room beside them, and the title
//! takes what is left.

use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, Cell, HighlightSpacing, Row as TableRow, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table,
};

use super::text::{fit, pad, spans_width, width};
use super::{App, GUTTER, Hit, UNREAD, View, ago, theme};
use crate::fields::{Context, Field, Item, Kind, Registry, Type, Value};
use crate::model::ReviewState;
use crate::rules::{IssueStatus, Status};

/// Columns between two columns.
const SPACING: usize = 2;
/// The width of the Notes column when it says only `noted` or `stale`.
const NOTES: usize = 5;
/// The width of the Notes column when the start of the note follows.
const NOTES_WIDE: usize = 32;
/// What the title keeps beside a column that drops early, and beside a widened column.
const ROOMY: usize = 40;
/// What the title keeps beside a column that drops late.
const SNUG: usize = 24;

/// One column of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Column {
    /// The key of the field it shows.
    pub key: String,
    pub heading: String,
    pub width: Width,
    /// The width it grows to when there is room for it and the title still keeps
    /// [`ROOMY`] columns.
    pub wide: Option<usize>,
    /// When it gives way to the title, or `None` when it always shows.
    pub drops: Option<Drops>,
    /// Its cells line up on the right, as counts and ages do.
    pub right: bool,
    pub draw: Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    /// Always this many columns.
    Fixed(usize),
    /// As wide as its widest cell on the rows shown, from `least` to `most`. A select
    /// field's cell counts as wide as its longest option on that kind of item, so the
    /// column does not move when a value changes.
    Fit { least: usize, most: usize },
    /// What the other columns leave, and at least this many: the title.
    Rest(usize),
}

/// When a column that can drop shows. Such columns are tried in order of `rank`, lowest
/// first, and each joins if the title still keeps `title_keeps` columns beside it. So the
/// highest rank drops first as the terminal narrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Drops {
    pub rank: u8,
    pub title_keeps: usize,
}

/// How a column draws its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Draw {
    /// By the type of its field.
    ByType,
    /// The title, bold on the selected row, with the search marked in it.
    Title,
    /// The status by name, in the color of the status.
    Status,
    /// `noted` or `stale`, then the start of the note when the column is wide.
    Notes,
    /// The branch, in teal when it is another open pull request's.
    Target,
    /// Reviewers, `✓` after one who approved and `▲` after one who asked for changes.
    ReviewedBy,
    /// People as one plain run of names, with nobody marked.
    Names,
    /// The age, with a clock when the issue is quiet.
    Updated,
    /// A plugin's mark, in the color it asks for.
    Mark,
}

impl Column {
    /// A column of `field`, as wide and drawn as the field's key or, for a field without
    /// a column of its own, its type has it.
    pub fn new(field: &Field) -> Self {
        let key = field.key.as_str();
        let heading = width(&field.name);
        let mark = field.plugin().is_some();
        let width = match key {
            "title" => Width::Rest(8),
            "notes" => Width::Fixed(NOTES),
            "author" => Width::Fit {
                least: heading,
                most: 14,
            },
            "reviewed_by" => Width::Fixed(18),
            "requested" => Width::Fixed(16),
            "labels" => Width::Fixed(14),
            _ if mark => Width::Fixed(1),
            _ => match field.ty {
                Type::Text | Type::People | Type::Tags => Width::Fit {
                    least: heading,
                    most: 20,
                },
                Type::Select(_) => Width::Fit {
                    least: heading,
                    most: 24,
                },
                Type::Number | Type::Scale { .. } => Width::Fit {
                    least: heading,
                    most: 8,
                },
                Type::Refs => Width::Fit {
                    least: heading,
                    most: 12,
                },
                Type::Time => Width::Fixed(heading.max(6)),
                Type::YesNo => Width::Fixed(heading.max(3)),
            },
        };
        let draw = match key {
            "title" => Draw::Title,
            "status" => Draw::Status,
            "notes" => Draw::Notes,
            "base" => Draw::Target,
            "reviewed_by" => Draw::ReviewedBy,
            "requested" => Draw::Names,
            "updated" => Draw::Updated,
            _ if mark => Draw::Mark,
            _ => Draw::ByType,
        };
        let number = matches!(field.ty, Type::Number | Type::Scale { .. } | Type::Time);
        Self {
            key: field.key.clone(),
            heading: field.name.clone(),
            width,
            wide: (key == "notes").then_some(NOTES_WIDE),
            drops: None,
            // The item's own number reads as a name, not as a count.
            right: number && key != "number",
            draw,
        }
    }

    /// The column, made to drop: see [`Drops`].
    pub fn drops(mut self, rank: u8, title_keeps: usize) -> Self {
        self.drops = Some(Drops { rank, title_keeps });
        self
    }
}

/// The List tab's columns. Number, title, status and age always show, and so does each
/// plugin's column of marks, after the number. The others join, most useful first, while
/// the title keeps 24 columns, and 40 for the people and the start of the note.
pub(super) fn pull_requests(fields: &Registry) -> Vec<Column> {
    let column = |key: &str| fields.get(key).map(Column::new);
    let plugins = fields
        .fields()
        .iter()
        .filter(|field| field.plugin().is_some())
        .map(|field| Some(Column::new(field)));
    let assignees = column("assignees").map(|column| Column {
        // Narrower than on issues, and plain like Requested beside it.
        width: Width::Fixed(12),
        draw: Draw::Names,
        ..column
    });
    [column("number")]
        .into_iter()
        .chain(plugins)
        .chain([
            column("title"),
            column("status"),
            column("notes").map(|c| c.drops(0, SNUG)),
            column("author").map(|c| c.drops(2, SNUG)),
            column("base").map(|c| c.drops(1, SNUG)),
            column("reviewed_by").map(|c| c.drops(3, ROOMY)),
            column("requested").map(|c| c.drops(4, ROOMY)),
            assignees.map(|c| c.drops(5, ROOMY)),
            column("updated"),
        ])
        .flatten()
        .collect()
}

/// The Issues tab's columns. Number, title, status and age always show. Fix, labels, notes
/// and author join while the title keeps 24 columns; assignees, comments and the start of
/// the note need 40 for it.
pub(super) fn issues(fields: &Registry) -> Vec<Column> {
    let column = |key: &str| fields.get(key).map(Column::new);
    [
        column("number"),
        column("title"),
        column("status"),
        column("fixes").map(|c| c.drops(0, SNUG)),
        column("labels").map(|c| c.drops(1, SNUG)),
        column("notes").map(|c| c.drops(2, SNUG)),
        column("author").map(|c| c.drops(3, SNUG)),
        column("assignees").map(|c| c.drops(4, ROOMY)),
        column("comments").map(|c| c.drops(5, ROOMY)),
        column("updated"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The columns of `columns` that fit in `room` columns, as their places in `columns`, in
/// order, with their widths. `natural` gives, for each column, how wide its cells are, for
/// a column whose width fits them.
fn layout(columns: &[&Column], natural: &[usize], room: usize) -> Vec<(usize, usize)> {
    let size = |i: usize| match columns[i].width {
        Width::Fixed(size) => size,
        Width::Fit { least, most } => natural[i].clamp(least, most),
        Width::Rest(least) => least,
    };
    let rest = |i: usize| matches!(columns[i].width, Width::Rest(_));
    let mut sizes: Vec<Option<usize>> = vec![None; columns.len()];
    let mut used = 0;
    for i in 0..columns.len() {
        if columns[i].drops.is_none() && !rest(i) {
            sizes[i] = Some(size(i));
            used += size(i) + SPACING;
        }
    }
    let mut dropping: Vec<usize> = (0..columns.len())
        .filter(|&i| !rest(i) && columns[i].drops.is_some())
        .collect();
    dropping.sort_by_key(|&i| columns[i].drops.map(|drops| drops.rank));
    for i in dropping {
        let title_keeps = columns[i].drops.map_or(0, |drops| drops.title_keeps);
        if room.saturating_sub(used + size(i) + SPACING) >= title_keeps {
            sizes[i] = Some(size(i));
            used += size(i) + SPACING;
        }
    }
    for i in 0..columns.len() {
        if let (Some(size), Some(wide)) = (sizes[i], columns[i].wide) {
            let more = wide.saturating_sub(size);
            if room.saturating_sub(used).saturating_sub(more) >= ROOMY {
                sizes[i] = Some(wide);
                used += more;
            }
        }
    }
    for i in 0..columns.len() {
        if let Width::Rest(least) = columns[i].width {
            sizes[i] = Some(room.saturating_sub(used).max(least));
        }
    }
    sizes
        .into_iter()
        .enumerate()
        .filter_map(|(i, size)| Some((i, size?)))
        .collect()
}

/// The width of the longest name among the options of `field` that an item of `kind` can
/// have.
fn longest_option(field: &Field, kind: Kind) -> usize {
    let Type::Select(options) = &field.ty else {
        return 0;
    };
    options
        .iter()
        .filter(|option| option_on(kind, &option.id))
        .map(|option| width(&option.name))
        .max()
        .unwrap_or(0)
}

/// Whether an item of `kind` can have the option `id`. The statuses of pull requests and
/// of issues are options of one field; any other option can be on every kind.
fn option_on(kind: Kind, id: &str) -> bool {
    if Status::from_id(id).is_some() {
        kind == Kind::Pr
    } else if IssueStatus::from_id(id).is_some() {
        kind == Kind::Issue
    } else {
        true
    }
}

/// The name of the option `id` of a select field.
fn option_name(field: &Field, id: &str) -> String {
    let name = match &field.ty {
        Type::Select(options) => options.iter().find(|option| option.id == id),
        _ => None,
    };
    name.map_or_else(|| id.to_owned(), |option| option.name.clone())
}

/// A table laid out for one frame, for [`App::draw_table`] to draw.
pub(super) struct Laid {
    header: TableRow<'static>,
    rows: Vec<TableRow<'static>>,
    widths: Vec<u16>,
    /// What a click on each row does.
    hits: Vec<Hit>,
    unread: Vec<bool>,
    selected: Option<usize>,
}

impl App {
    /// What the fields read besides the item.
    pub(super) fn context(&self) -> Context<'_> {
        Context {
            viewer: &self.viewer,
            now: self.now(),
            records: &self.records,
            marks: self
                .plugins
                .iter()
                .map(|installed| (installed.plugin.name.as_str(), &installed.shown))
                .collect(),
        }
    }

    /// Lays out `items` in the `columns` that fit in `width`, the inside of the table's
    /// border. `selected` is the number of the selected item.
    pub(super) fn lay_table(
        &self,
        items: &[Item],
        columns: &[Column],
        width: u16,
        selected: Option<u64>,
    ) -> Laid {
        let p = self.palette;
        let cx = self.context();
        let (columns, fields): (Vec<&Column>, Vec<&Field>) = columns
            .iter()
            .filter_map(|column| Some((column, self.fields.get(&column.key)?)))
            .unzip();
        let natural: Vec<usize> = columns
            .iter()
            .zip(&fields)
            .map(|(column, field)| match column.width {
                Width::Fit { most, .. } => items
                    .iter()
                    .map(|&item| self.natural(column, field, item, &cx, most))
                    .max()
                    .unwrap_or(0),
                Width::Fixed(_) | Width::Rest(_) => 0,
            })
            .collect();
        let room = (width as usize).saturating_sub(GUTTER.chars().count());
        let shown = layout(&columns, &natural, room);

        let header = TableRow::new(shown.iter().map(|&(i, size)| {
            let heading = &columns[i].heading;
            let text = if columns[i].right {
                format!("{heading:>size$}")
            } else {
                heading.clone()
            };
            Cell::from(Span::raw(text))
        }))
        .style(Style::new().fg(p.subtext1).bold());
        let rows = items
            .iter()
            .map(|&item| {
                let bold = selected == Some(item.number());
                TableRow::new(shown.iter().map(|&(i, size)| {
                    let spans = self.cell(columns[i], fields[i], item, &cx, size, bold);
                    let spans = if columns[i].right {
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
        Laid {
            header,
            rows,
            widths: shown.iter().map(|&(_, size)| size as u16).collect(),
            hits: items
                .iter()
                .map(|item| match item {
                    Item::Pr(row) => Hit::Row(row.pr.number),
                    Item::Issue(row) => Hit::Issue(row.issue.number),
                })
                .collect(),
            unread: items
                .iter()
                .map(|item| cx.records.is_unread(item.number()))
                .collect(),
            selected: items
                .iter()
                .position(|item| Some(item.number()) == selected),
        }
    }

    /// Draws a table laid out by [`App::lay_table`] in `block`, keeping its scroll and
    /// selection in the state of `view`.
    pub(super) fn draw_table(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        block: Block,
        laid: Laid,
        view: View,
    ) {
        let p = self.palette;
        let inner = block.inner(area);
        let table = Table::new(laid.rows, laid.widths.into_iter().map(Constraint::Length))
            .header(laid.header)
            .column_spacing(SPACING as u16)
            .highlight_symbol(Text::from(Span::styled(GUTTER, p.lavender)))
            .highlight_spacing(HighlightSpacing::Always)
            .row_highlight_style(Style::new().bg(p.surface0))
            .block(block);
        let state = match view {
            View::Issues => &mut self.issue_table,
            View::List | View::Stacks => &mut self.table,
        };
        state.select(laid.selected);
        frame.render_stateful_widget(table, area, state);
        let offset = state.offset();

        let body = inner.height.saturating_sub(1) as usize;
        for (i, &hit) in laid.hits.iter().enumerate().skip(offset).take(body) {
            let y = inner.y + 1 + (i - offset) as u16;
            self.hit(
                Rect {
                    y,
                    height: 1,
                    ..inner
                },
                hit,
            );
            if laid.unread[i] {
                unread_dot(frame, inner, y, p.blue);
            }
        }
        if laid.hits.len() > body {
            let mut state = ScrollbarState::new(laid.hits.len().saturating_sub(body))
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

    /// How wide the cell of `column` on `item` is, before it is cut to `most`.
    fn natural(
        &self,
        column: &Column,
        field: &Field,
        item: Item,
        cx: &Context,
        most: usize,
    ) -> usize {
        match &field.ty {
            Type::Select(_) => longest_option(field, item.kind()),
            _ => spans_width(&self.cell(column, field, item, cx, most, false)),
        }
    }

    /// The cell of `column`, which shows `field`, on `item`, for a column `size` wide.
    /// `selected` is true on the selected row.
    fn cell(
        &self,
        column: &Column,
        field: &Field,
        item: Item,
        cx: &Context,
        size: usize,
        selected: bool,
    ) -> Vec<Span<'static>> {
        let p = self.palette;
        let Some(value) = field.value(item, cx) else {
            return Vec::new();
        };
        let has = |key: &str| self.fields.get(key).and_then(|field| field.value(item, cx));
        match (column.draw, value) {
            (Draw::Title, Value::Text(title)) => self.title_spans(&title, selected),
            (Draw::Status, Value::Select(id)) => {
                vec![Span::styled(
                    option_name(field, &id),
                    self.status_color(&id),
                )]
            }
            (Draw::Notes, Value::Select(id)) => {
                let (color, text) = match id.as_str() {
                    "stale" => (p.yellow, p.overlay0),
                    _ => (p.subtext0, p.subtext0),
                };
                let mut spans = vec![Span::styled(option_name(field, &id), color)];
                if size > NOTES
                    && let Some(Value::Text(note)) = has("note")
                {
                    let note = note.split_whitespace().collect::<Vec<_>>();
                    if !note.is_empty() {
                        spans.push(Span::styled(
                            format!(" {}", note.join(" ")),
                            Style::new().fg(text).italic(),
                        ));
                    }
                }
                spans
            }
            (Draw::Target, Value::Text(branch)) => {
                let color = if has("depends_on").is_some() {
                    p.teal
                } else {
                    p.overlay1
                };
                vec![Span::styled(branch, color)]
            }
            (Draw::ReviewedBy, Value::People(logins)) => {
                let standing = item.pr().map_or(&[][..], |row| &row.standing);
                let mut spans = Vec::new();
                for (i, login) in logins.into_iter().enumerate() {
                    if i > 0 {
                        spans.push(Span::styled(", ", p.overlay1));
                    }
                    let state = standing
                        .iter()
                        .find(|(reviewer, _)| *reviewer == login)
                        .map(|(_, state)| state);
                    spans.push(Span::styled(login, p.subtext1));
                    match state {
                        Some(ReviewState::Approved) => spans.push(Span::styled(" ✓", p.green)),
                        Some(ReviewState::ChangesRequested) => {
                            spans.push(Span::styled(" ▲", p.peach));
                        }
                        _ => {}
                    }
                }
                spans
            }
            (Draw::Names, Value::People(logins)) => {
                vec![Span::styled(logins.join(", "), p.subtext1)]
            }
            (Draw::Updated, Value::Time(at)) => {
                let age = ago(at, cx.now);
                if has("quiet") == Some(Value::YesNo(true)) {
                    vec![Span::styled(
                        format!("{} {age}", theme::QUIET_GLYPH),
                        p.yellow,
                    )]
                } else {
                    vec![Span::styled(age, p.overlay1)]
                }
            }
            (Draw::Mark, Value::Text(mark)) => {
                let shown = cx
                    .marks
                    .iter()
                    .find(|(plugin, _)| Some(*plugin) == field.plugin())
                    .and_then(|(_, shown)| shown.get(&item.number()));
                let color = shown.map_or(p.text, |shown| self.mark_color(shown));
                vec![Span::styled(mark, color)]
            }
            (_, value) => self.by_type(field, value, cx),
        }
    }

    /// A cell drawn by the type of its field.
    fn by_type(&self, field: &Field, value: Value, cx: &Context) -> Vec<Span<'static>> {
        let p = self.palette;
        match value {
            Value::Text(text) => vec![Span::styled(text, p.subtext1)],
            Value::People(logins) => {
                let mut spans = Vec::new();
                for (i, login) in logins.into_iter().enumerate() {
                    if i > 0 {
                        spans.push(Span::styled(", ", p.overlay1));
                    }
                    let color = if login == cx.viewer {
                        p.lavender
                    } else {
                        p.subtext1
                    };
                    spans.push(Span::styled(login, color));
                }
                spans
            }
            Value::Select(id) => vec![Span::styled(option_name(field, &id), p.subtext1)],
            Value::Tags(tags) => vec![Span::styled(tags.join(", "), p.subtext0)],
            // A count of nothing leaves its cell empty, so the counts stand out.
            Value::Number(0) if field.ty == Type::Number => Vec::new(),
            Value::Number(n) => vec![Span::styled(n.to_string(), p.overlay1)],
            Value::Time(at) => vec![Span::styled(ago(at, cx.now), p.overlay1)],
            Value::YesNo(yes) => vec![Span::styled(if yes { "yes" } else { "no" }, p.subtext1)],
            Value::Refs(numbers) => self.refs_spans(&numbers, cx),
        }
    }

    /// The first of `numbers` in the color of its status, which is how `#102` in blue says
    /// a fix waits on review, and `+1` for each further one.
    fn refs_spans(&self, numbers: &[u64], cx: &Context) -> Vec<Span<'static>> {
        let p = self.palette;
        let Some((&first, rest)) = numbers.split_first() else {
            return Vec::new();
        };
        let status = self
            .row(first)
            .zip(self.fields.get("status"))
            .and_then(|(row, field)| field.value(Item::Pr(row), cx));
        let color = match status {
            Some(Value::Select(id)) => self.status_color(&id),
            // A draft, or one the config leaves out.
            _ => p.overlay0,
        };
        let mut spans = vec![Span::styled(format!("#{first}"), color)];
        if !rest.is_empty() {
            spans.push(Span::styled(format!(" +{}", rest.len()), p.overlay1));
        }
        spans
    }

    /// The color of the status whose option is `id`.
    fn status_color(&self, id: &str) -> Color {
        let p = self.palette;
        match (Status::from_id(id), IssueStatus::from_id(id)) {
            (Some(status), _) => p.status(status),
            (None, Some(status)) => p.issue_status(status),
            (None, None) => p.subtext1,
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

/// Draws the dot of an unread item in its cell after the selection bar, on the row at `y`
/// of `inner`, the inside of a list's border.
pub(super) fn unread_dot(frame: &mut Frame, inner: Rect, y: u16, color: Color) {
    if inner.width > 1 && y >= inner.y && y < inner.bottom() {
        frame.render_widget(Span::styled(UNREAD, color), Rect::new(inner.x + 1, y, 1, 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `columns` show in `room`, by key, as the rows of `kind` would size them.
    fn shown(columns: &[Column], kind: Kind, room: usize) -> Vec<(String, usize)> {
        let fields = Registry::new([("ci", 'c'), ("lint", 'l')]);
        let columns: Vec<&Column> = columns.iter().collect();
        let natural: Vec<usize> = columns
            .iter()
            .map(|column| longest_option(fields.get(&column.key).unwrap(), kind))
            .collect();
        layout(&columns, &natural, room)
            .into_iter()
            .map(|(i, size)| (columns[i].key.clone(), size))
            .collect()
    }

    fn keys(shown: &[(String, usize)]) -> Vec<&str> {
        shown.iter().map(|(key, _)| key.as_str()).collect()
    }

    /// The columns' widths and the spaces between them.
    fn total(shown: &[(String, usize)]) -> usize {
        let widths: usize = shown.iter().map(|(_, size)| size).sum();
        widths + (shown.len() - 1) * SPACING
    }

    #[test]
    fn every_column_of_the_two_tables_has_a_field() {
        let fields = Registry::new([("ci", 'c')]);
        assert_eq!(pull_requests(&fields).len(), 11);
        assert_eq!(issues(&fields).len(), 10);
    }

    #[test]
    fn the_status_is_as_wide_as_its_longest_name_on_that_kind() {
        let fields = Registry::new([]);
        let status = fields.get("status").unwrap();
        assert_eq!(longest_option(status, Kind::Pr), "Changes Requested".len());
        assert_eq!(longest_option(status, Kind::Issue), "Needs Reply".len());
        let notes = fields.get("notes").unwrap();
        assert_eq!(longest_option(notes, Kind::Issue), "noted".len());
    }

    #[test]
    fn the_title_gives_up_optional_pull_request_columns_first() {
        let columns = pull_requests(&Registry::new([]));
        let wide = shown(&columns, Kind::Pr, 200);
        assert!(wide.contains(&("notes".into(), NOTES_WIDE)), "{wide:?}");
        let middle = shown(&columns, Kind::Pr, 132);
        assert!(middle.contains(&("notes".into(), NOTES)), "{middle:?}");
        let narrow = shown(&columns, Kind::Pr, 60);
        assert_eq!(keys(&narrow), ["number", "title", "status", "updated"]);
        assert_eq!(total(&narrow), 60);
    }

    #[test]
    fn the_target_joins_before_the_author_and_shows_after_it() {
        let columns = pull_requests(&Registry::new([]));
        let room = 1 + 17 + 7 + 5 + 6 + 5 * SPACING + SNUG;
        assert_eq!(
            keys(&shown(&columns, Kind::Pr, room)),
            ["number", "title", "status", "notes", "base", "updated"]
        );
        let room = room + 6 + SPACING;
        assert_eq!(
            keys(&shown(&columns, Kind::Pr, room)),
            [
                "number", "title", "status", "notes", "author", "base", "updated"
            ]
        );
    }

    #[test]
    fn plugin_columns_follow_the_number_and_stay_when_room_is_short() {
        let columns = pull_requests(&Registry::new([("ci", 'c'), ("lint", 'l')]));
        let narrow = shown(&columns, Kind::Pr, 60);
        assert_eq!(
            keys(&narrow),
            [
                "number",
                "plugin.ci",
                "plugin.lint",
                "title",
                "status",
                "updated"
            ]
        );
        assert_eq!(total(&narrow), 60);
    }

    #[test]
    fn the_title_gives_up_optional_issue_columns_first() {
        let columns = issues(&Registry::new([]));
        let narrow = shown(&columns, Kind::Issue, 50);
        assert_eq!(keys(&narrow), ["number", "title", "status", "updated"]);
        assert_eq!(total(&narrow), 50);
        let wide = keys(&shown(&columns, Kind::Issue, 200)).join(" ");
        assert!(wide.contains("assignees comments"), "{wide}");
        let fix = shown(&columns, Kind::Issue, 60);
        assert!(
            keys(&fix).contains(&"fixes"),
            "the title keeps 24 beside it"
        );
    }

    #[test]
    fn a_column_of_any_field_has_a_width_and_a_way_to_draw() {
        let fields = Registry::new([("ci", 'c')]);
        let column = |key: &str| Column::new(fields.get(key).unwrap());
        assert_eq!(column("title").width, Width::Rest(8));
        assert_eq!(column("plugin.ci").width, Width::Fixed(1));
        assert_eq!(column("plugin.ci").draw, Draw::Mark);
        let comments = column("comments");
        assert_eq!(comments.width, Width::Fit { least: 8, most: 8 });
        assert!(comments.right && !column("number").right);
        // Fields with no column in either tab yet.
        assert_eq!(column("quiet").width, Width::Fixed(5));
        let depends_on = column("depends_on");
        assert_eq!(
            depends_on.width,
            Width::Fit {
                least: 10,
                most: 12
            }
        );
        assert_eq!(depends_on.draw, Draw::ByType);
        assert_eq!(depends_on.drops, None);
    }
}
