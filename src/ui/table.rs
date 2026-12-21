use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, Cell, HighlightSpacing, Row as TableRow, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table,
};
use unicode_segmentation::UnicodeSegmentation;

use super::tab::Id;
use super::text::{fit, pad, spans_width, width};
use super::{App, GUTTER, Hit, UNREAD, ago, theme};
use crate::computed::{self, HandState};
use crate::fields::{Context, Field, Item, Kind, Registry, Type, Value};
use crate::model::ReviewState;
use crate::records::Records;
use crate::views::{self, View};

const SPACING: usize = 2;
const NOTES: usize = 5;
const NOTES_WIDE: usize = 32;
const ROOMY: usize = 40;
const SNUG: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Column {
    pub key: String,
    pub heading: String,
    pub width: Width,
    /// The width it grows to when there is room for it and the title still keeps
    /// [`ROOMY`] columns.
    pub wide: Option<usize>,
    pub drops: Option<Drops>,
    pub right: bool,
    pub draw: Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    Fixed(usize),
    Fit {
        least: usize,
        most: usize,
    },
    /// What the other columns leave, and at least this many: the title.
    Rest(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Drops {
    pub order: usize,
    pub title_keeps: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Draw {
    ByType,
    Title,
    Status,
    Notes,
    Target,
    ReviewedBy,
    Names,
    Updated,
    Mark,
    Refs,
    Strip,
    Next,
}

impl Column {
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
            "refs" => Width::Fit {
                least: heading,
                most: 16,
            },
            "stage" if matches!(field.ty, Type::Select(_)) => Width::Fixed(strip_width(field)),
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
            "status" | "was" => Draw::Status,
            "notes" => Draw::Notes,
            "base" => Draw::Target,
            "reviewed_by" => Draw::ReviewedBy,
            "requested" => Draw::Names,
            "updated" => Draw::Updated,
            "refs" => Draw::Refs,
            "stage" if matches!(field.ty, Type::Select(_)) => Draw::Strip,
            "next" => Draw::Next,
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

    pub fn drops(mut self, order: usize) -> Self {
        let title_keeps = match self.key.as_str() {
            "reviewed_by" | "requested" | "assignees" | "comments" => ROOMY,
            _ => SNUG,
        };
        self.drops = Some(Drops { order, title_keeps });
        self
    }
}

pub(super) fn columns(view: &View, fields: &Registry, prs_only: bool) -> Vec<Column> {
    let mut columns = Vec::new();
    for spec in &view.columns {
        if spec.field == views::PLUGINS {
            let plugins = fields
                .fields()
                .iter()
                .filter(|field| field.plugin().is_some());
            columns.extend(plugins.map(Column::new));
            continue;
        }
        let Some(field) = fields.get(&spec.field) else {
            continue;
        };
        let mut column = Column::new(field);
        if prs_only && column.key == "assignees" {
            column.width = Width::Fixed(12);
            column.draw = Draw::Names;
        }
        if let Some(order) = spec.drop {
            column = column.drops(order);
        }
        columns.push(column);
    }
    columns
}

/// The columns of `columns` that fit in `room` columns, as their places in `columns`, in
/// order, with their widths. `natural` gives, for each column, how wide its cells are, for
/// a column whose width fits them.
fn layout(columns: &[&Column], natural: &[usize], room: usize) -> Vec<(usize, usize)> {
    let size = |i: usize| match columns[i].width {
        Width::Fixed(size) => size,
        Width::Fit { least, most } => natural[i].clamp(least.min(most), most),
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
    dropping.sort_by_key(|&i| columns[i].drops.map(|drops| std::cmp::Reverse(drops.order)));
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

fn strip_width(field: &Field) -> usize {
    let Type::Select(options) = &field.ty else {
        return 0;
    };
    let longest = options.iter().map(|option| width(&option.name)).max();
    options.len() + 1 + longest.unwrap_or(0)
}

/// The width of the longest name of an option that an item of `kind` can have.
fn longest_option(field: &Field, kind: Kind, registry: &Registry) -> usize {
    let Type::Select(options) = &field.ty else {
        return 0;
    };
    let rules = match field.key.as_str() {
        "was" => registry.get("status").and_then(Field::computed),
        _ => field.computed(),
    };
    let on = |id: &str| rules.is_none_or(|rules| rules.gives(id, kind));
    options
        .iter()
        .filter(|option| on(&option.id))
        .map(|option| width(&option.name))
        .max()
        .unwrap_or(0)
}

fn option_name(field: &Field, id: &str) -> String {
    let name = match &field.ty {
        Type::Select(options) => options.iter().find(|option| option.id == id),
        _ => None,
    };
    name.map_or_else(|| id.to_owned(), |option| option.name.clone())
}

pub(super) struct Laid {
    header: TableRow<'static>,
    rows: Vec<TableRow<'static>>,
    widths: Vec<u16>,
    hits: Vec<Hit>,
    unread: Vec<bool>,
    selected: Option<usize>,
}

fn issue_label(unit: &crate::units::Unit) -> Option<(String, String, bool)> {
    if let crate::units::Key::Todo(id) = unit.key() {
        return Some((format!("T{id}"), String::new(), true));
    }
    let open = unit.issues.first().map(|&number| (number, true));
    let closed = unit
        .closed_issues
        .first()
        .map(|issue| (issue.number, false));
    let more = (unit.issues.len() + unit.closed_issues.len()).saturating_sub(1);
    let more = if more > 0 {
        format!(" +{more}")
    } else {
        String::new()
    };
    open.or(closed)
        .map(|(number, open)| (format!("#{number}"), more, open))
}

impl App {
    pub(super) fn status_field(&self) -> &computed::Field {
        let status = self.rules.computed.get("status");
        status.expect("gh-tui ships the rules of status")
    }

    pub(super) fn status_id(&self, item: Item) -> Option<&str> {
        let cx = self.context(&self.records);
        self.status_field().value(item, &cx)
    }

    /// The name of the status the rules give `item`, or nothing when they give none.
    pub(super) fn status_name(&self, item: Item) -> &str {
        let id = self.status_id(item).unwrap_or_default();
        self.status_field().name_of(id)
    }

    pub(super) fn context<'a>(&'a self, records: &'a Records) -> Context<'a> {
        Context {
            viewer: &self.viewer,
            now: self.now(),
            records,
            marks: self
                .plugins
                .iter()
                .map(|installed| (installed.plugin.name.as_str(), &installed.shown))
                .collect(),
        }
    }

    /// `width` is the inside of the table's border.
    pub(super) fn lay_table(
        &self,
        items: &[Item],
        columns: &[Column],
        width: u16,
        selected: Option<Id>,
    ) -> Laid {
        let p = self.palette;
        let records = self.view_records(self.here());
        let cx = self.context(&records);
        let (columns, fields): (Vec<&Column>, Vec<&Field>) = columns
            .iter()
            .filter_map(|column| Some((column, self.fields.get(&column.key)?)))
            .unzip();
        let issue_width = std::cell::LazyCell::new(|| {
            self.units
                .iter()
                .filter_map(issue_label)
                .map(|(number, more, _)| number.len() + more.len())
                .max()
                .unwrap_or(0)
        });
        let cell = |column: &Column, field: &Field, item, size, selected| {
            if column.draw == Draw::Refs {
                self.unit_refs(item, *issue_width)
            } else {
                self.cell(column, field, item, &cx, size, selected)
            }
        };
        let natural: Vec<usize> = columns
            .iter()
            .zip(&fields)
            .map(|(column, field)| match column.width {
                Width::Fit { most, .. } => items
                    .iter()
                    .map(|&item| {
                        let drawn = spans_width(&cell(column, field, item, most, false));
                        match &field.ty {
                            Type::Select(_) => {
                                longest_option(field, item.kind(), &self.fields).max(drawn)
                            }
                            _ => drawn,
                        }
                    })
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
                let bold = selected == Some(Id::of(item));
                TableRow::new(shown.iter().map(|&(i, size)| {
                    let spans = cell(columns[i], fields[i], item, size, bold);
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
                    Item::Unit(unit) => Hit::Unit(unit.unit.key()),
                    Item::Merged(_) | Item::Todo(..) => Hit::Nothing,
                })
                .collect(),
            unread: items
                .iter()
                .map(|&item| item.is_unread(&self.records))
                .collect(),
            selected: items
                .iter()
                .position(|&item| Some(Id::of(item)) == selected),
        }
    }

    pub(super) fn draw_table(&mut self, frame: &mut Frame, area: Rect, block: Block, laid: Laid) {
        let p = self.palette;
        let inner = block.inner(area);
        let table = Table::new(laid.rows, laid.widths.into_iter().map(Constraint::Length))
            .header(laid.header)
            .column_spacing(SPACING as u16)
            .highlight_symbol(Text::from(Span::styled(GUTTER, p.lavender)))
            .highlight_spacing(HighlightSpacing::Always)
            .row_highlight_style(Style::new().bg(p.surface0))
            .block(block);
        let state = &mut self.tabs[self.tab].table;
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
                let mut spans = vec![Span::styled(
                    option_name(field, &id),
                    self.status_color(&id),
                )];
                let rules = field.computed();
                let hand = rules.and_then(|rules| rules.hand(item, cx));
                if rules.is_some_and(|rules| rules.by_hand(item, cx).is_some()) {
                    spans.push(Span::styled(" ✎", p.subtext0));
                } else if hand.is_some_and(|hand| hand.state == HandState::Ended) {
                    spans.push(Span::styled(" ✎", p.yellow));
                }
                spans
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
            (Draw::Strip, Value::Select(id)) => self.pips(field, &id),
            (Draw::Next, Value::People(logins)) => {
                let mut spans = Vec::new();
                for (i, login) in logins.into_iter().enumerate() {
                    if i > 0 {
                        spans.push(Span::styled(", ", p.overlay1));
                    }
                    if login.eq_ignore_ascii_case(cx.viewer) {
                        spans.push(Span::styled("you", Style::new().fg(p.lavender).bold()));
                    } else {
                        spans.push(Span::styled(login, p.subtext1));
                    }
                }
                spans
            }
            (Draw::Mark, Value::Text(mark)) => {
                let shown = field.shown(item, cx);
                let color = shown.map_or(p.text, |(_, shown)| self.mark_color(shown));
                vec![Span::styled(mark, color)]
            }
            (_, value) => self.by_type(field, value, cx),
        }
    }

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
            Value::Number(0) if field.ty == Type::Number && !field.is_plugin_value() => Vec::new(),
            Value::Number(n) => vec![Span::styled(n.to_string(), p.overlay1)],
            Value::Time(at) => vec![Span::styled(ago(at, cx.now), p.overlay1)],
            Value::YesNo(yes) => vec![Span::styled(if yes { "yes" } else { "no" }, p.subtext1)],
            Value::Refs(numbers) => self.refs_spans(&numbers, cx),
        }
    }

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

    fn unit_refs(&self, item: Item, room: usize) -> Vec<Span<'static>> {
        let p = self.palette;
        let Item::Unit(unit) = item else {
            return Vec::new();
        };
        let unit = unit.unit;
        let mut spans = Vec::new();
        let used = match issue_label(unit) {
            Some((number, more, open)) => {
                let used = number.len() + more.len();
                spans.push(Span::styled(number, if open { p.text } else { p.overlay0 }));
                spans.push(Span::styled(more, p.overlay1));
                used
            }
            None => 0,
        };
        let open = unit.prs.first().map(|&number| (number, true));
        let merged = unit.merged.first().map(|&number| (number, false));
        if let Some((number, open)) = open.or(merged) {
            spans.push(Span::raw(" ".repeat(room - used)));
            if room > 0 {
                let arrow = if used > 0 { " ←" } else { "  " };
                spans.push(Span::styled(arrow, p.overlay1));
            }
            let color = if open { p.subtext1 } else { p.overlay0 };
            spans.push(Span::styled(format!("#{number}"), color));
            let more = (unit.prs.len() + unit.merged.len()).saturating_sub(1);
            if more > 0 {
                spans.push(Span::styled(format!(" +{more}"), p.overlay1));
            }
        }
        spans
    }

    pub(super) fn pips(&self, field: &Field, id: &str) -> Vec<Span<'static>> {
        let p = self.palette;
        let Type::Select(options) = &field.ty else {
            return Vec::new();
        };
        let at = options.iter().position(|option| option.id == id);
        let filled = at.map_or(0, |at| at + 1);
        let color = self.option_color(&field.key, id).unwrap_or(p.subtext1);
        vec![
            Span::styled("▮".repeat(filled), p.subtext0),
            Span::styled("▯".repeat(options.len() - filled), p.surface2),
            Span::styled(format!(" {}", option_name(field, id)), color),
        ]
    }

    pub(super) fn status_color(&self, id: &str) -> Color {
        self.option_color("status", id)
            .unwrap_or(self.palette.subtext1)
    }

    /// The color that the option `id` of the field `key` names, when rules work out the
    /// field.
    pub(super) fn option_color(&self, key: &str, id: &str) -> Option<Color> {
        let field = self.fields.get(key)?.computed()?;
        let color = field.option(id)?.color.as_deref()?;
        self.palette.named(color)
    }

    pub(super) fn title_spans(&self, title: &str, bold: bool) -> Vec<Span<'static>> {
        let p = self.palette;
        let base = if bold {
            Style::new().fg(p.text).bold()
        } else {
            Style::new().fg(p.text)
        };
        let marked = Style::new().fg(p.pink).bold().underlined();
        let mut spans = Vec::new();
        let mut at = 0;
        for (start, end) in title_matches(title, &self.here().search_words()) {
            if end <= at {
                continue;
            }
            let start = start.max(at);
            if start > at {
                spans.push(Span::styled(title[at..start].to_owned(), base));
            }
            spans.push(Span::styled(title[start..end].to_owned(), marked));
            at = end;
        }
        if at < title.len() || spans.is_empty() {
            spans.push(Span::styled(title[at..].to_owned(), base));
        }
        spans
    }
}

fn title_matches(title: &str, words: &[String]) -> Vec<(usize, usize)> {
    if words.is_empty() {
        return Vec::new();
    }
    let lower = title.to_lowercase();
    let mut found = Vec::new();
    for word in words {
        if !word.is_empty()
            && let Some(start) = lower.find(word)
        {
            found.push((start, start + word.len()));
        }
    }
    found.sort_unstable();
    // Disjoint matches can share one grapheme when İ lowercases to i and a dot.
    found.dedup_by(|next, previous| next.0 < previous.1);
    if found.is_empty() || title.is_ascii() {
        return found;
    }

    // A final Σ lowercases to ς in a word and σ on its own. Both take two bytes.
    let mut original = title.grapheme_indices(true).flat_map(|(start, grapheme)| {
        let bytes = grapheme
            .chars()
            .flat_map(char::to_lowercase)
            .map(char::len_utf8)
            .sum();
        std::iter::repeat_n(start..start + grapheme.len(), bytes)
    });
    let mut at = 0;
    found
        .into_iter()
        .filter_map(|(start, end)| {
            let mut matched = original.by_ref().skip(start - at).take(end - start);
            at = end;
            let first = matched.next()?;
            let end = matched.last().map_or(first.end, |last| last.end);
            Some((first.start, end))
        })
        .collect()
}

pub(super) fn unread_dot(frame: &mut Frame, inner: Rect, y: u16, color: Color) {
    if inner.width > 1 && y >= inner.y && y < inner.bottom() {
        frame.render_widget(Span::styled(UNREAD, color), Rect::new(inner.x + 1, y, 1, 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(columns: &[Column], kind: Kind, room: usize) -> Vec<(String, usize)> {
        let fields = Registry::new([("ci", 'c'), ("lint", 'l')]);
        let columns: Vec<&Column> = columns.iter().collect();
        let natural: Vec<usize> = columns
            .iter()
            .map(|column| longest_option(fields.get(&column.key).unwrap(), kind, &fields))
            .collect();
        layout(&columns, &natural, room)
            .into_iter()
            .map(|(i, size)| (columns[i].key.clone(), size))
            .collect()
    }

    fn default_columns(name: &str, fields: &Registry) -> Vec<Column> {
        let config: crate::config::Config = toml::from_str(
            r#"
            [view.list]
            filter = "is:pr"
            columns = [
              "number", "plugin.*", "title", "status", "notes", "author", "base", "reviewed_by",
              "requested", "assignees", "updated",
            ]
            drop = ["assignees", "requested", "reviewed_by", "author", "base", "notes"]
            "#,
        )
        .unwrap();
        let views = views::views(&config, "acme/rocket");
        let view = views.iter().find(|view| view.name == name).unwrap();
        columns(view, fields, name != "issues")
    }

    fn pull_requests(fields: &Registry) -> Vec<Column> {
        default_columns("list", fields)
    }

    fn issues(fields: &Registry) -> Vec<Column> {
        default_columns("issues", fields)
    }

    fn keys(shown: &[(String, usize)]) -> Vec<&str> {
        shown.iter().map(|(key, _)| key.as_str()).collect()
    }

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
    fn a_views_drop_list_drops_the_columns_in_its_order() {
        let fields = Registry::new([]);
        let drops = |columns: &[Column]| -> Vec<(String, usize, usize)> {
            columns
                .iter()
                .filter_map(|c| Some((c.key.clone(), c.drops?.order, c.drops?.title_keeps)))
                .collect()
        };
        let owned = |list: &[(&str, usize, usize)]| -> Vec<(String, usize, usize)> {
            list.iter().map(|&(k, o, t)| (k.to_owned(), o, t)).collect()
        };
        assert_eq!(
            drops(&pull_requests(&fields)),
            owned(&[
                ("notes", 5, SNUG),
                ("author", 3, SNUG),
                ("base", 4, SNUG),
                ("reviewed_by", 2, ROOMY),
                ("requested", 1, ROOMY),
                ("assignees", 0, ROOMY),
            ])
        );
        assert_eq!(
            drops(&issues(&fields)),
            owned(&[
                ("fixes", 5, SNUG),
                ("labels", 4, SNUG),
                ("notes", 3, SNUG),
                ("author", 2, SNUG),
                ("assignees", 1, ROOMY),
                ("comments", 0, ROOMY),
            ])
        );
        let assignees = |columns: Vec<Column>| {
            let column = columns.into_iter().find(|c| c.key == "assignees").unwrap();
            (column.width, column.draw)
        };
        assert_eq!(
            assignees(pull_requests(&fields)),
            (Width::Fixed(12), Draw::Names),
            "plain beside Requested"
        );
        assert_eq!(
            assignees(issues(&fields)),
            (Width::Fit { least: 9, most: 20 }, Draw::ByType)
        );
    }

    #[test]
    fn the_status_is_as_wide_as_its_longest_name_on_that_kind() {
        let fields = Registry::new([]);
        let status = fields.get("status").unwrap();
        assert_eq!(
            longest_option(status, Kind::Pr, &fields),
            "Changes Requested".len()
        );
        assert_eq!(
            longest_option(status, Kind::Issue, &fields),
            "Needs Reply".len()
        );
        let notes = fields.get("notes").unwrap();
        assert_eq!(longest_option(notes, Kind::Issue, &fields), "noted".len());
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
    fn work_draws_its_units_with_their_refs_stage_and_next() {
        let fields = Registry::new([]);
        let columns = default_columns("work", &fields);
        let keys: Vec<&str> = columns.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["refs", "title", "stage", "next", "updated"]);
        let draws: Vec<Draw> = columns.iter().map(|c| c.draw).collect();
        assert_eq!(
            draws,
            [
                Draw::Refs,
                Draw::Title,
                Draw::Strip,
                Draw::Next,
                Draw::Updated
            ]
        );
        assert_eq!(columns[0].heading, "Issue ← PR");
        let stage = fields.get("stage").unwrap();
        assert_eq!(
            columns[2].width,
            Width::Fixed(9 + 1 + "Addressed".len()),
            "a pip for each stage, then the longest name"
        );
        assert_eq!(strip_width(stage), 19);
        let room = |room| keys_of(&shown(&columns, Kind::Unit, room));
        assert_eq!(room(200), ["refs", "title", "stage", "next", "updated"]);
        assert_eq!(
            room(60),
            ["refs", "title", "stage"],
            "Updated, then Next, drop"
        );
    }

    fn keys_of(shown: &[(String, usize)]) -> Vec<String> {
        shown.iter().map(|(key, _)| key.clone()).collect()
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
