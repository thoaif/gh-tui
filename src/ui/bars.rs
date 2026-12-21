//! The bars around the list: the title bar, the tabs and filter chips, the status strip,
//! the status tiles and the key bar, and the popup that lists the keys.

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::tab::Paint;
use super::text::{self, fit, spans_width, truncate};
use super::theme::Palette;
use super::{Action, App, Hit, Moved, Notice, Tone, UNREAD, ago};
use crate::fields::{Kind, Type};
use crate::records::STATUS;

/// A key, what it does in words, and the action a click on it takes.
pub(super) type Hint<'a> = (&'a str, &'a str, Option<Action>);

const TILE_KEYS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// One filter tile, or one item of the folded tile line.
struct Tile {
    action: Action,
    key: &'static str,
    glyph: Option<&'static str>,
    name: String,
    short: String,
    color: Color,
    count: usize,
    first: bool,
}

impl App {
    pub(super) fn counts(&self) -> Vec<usize> {
        let tab = self.here();
        let parts = self.parts();
        let items = self.passing(self.tab, false, &parts);
        let records = self.view_records(tab);
        let cx = self.context(&records);
        let count = |tile: &super::tab::Tile| {
            items
                .iter()
                .filter(|&&item| tile.query.matches(item, &cx))
                .count()
        };
        tab.tiles.iter().map(count).collect()
    }

    /// True when the tile for `action` is the filter in use.
    fn tile_on(&self, action: Action) -> bool {
        matches!(action, Action::Tile(place) if self.here().tile() == Some(place))
    }

    fn status_filtered(&self) -> bool {
        self.here().tile().is_some()
    }

    fn paint(&self, paint: Paint) -> Color {
        let p = self.palette;
        match paint {
            Paint::Named(name) => p.named(name).unwrap_or(p.text),
            Paint::Yellow => p.yellow,
            Paint::Other(place) => {
                let colors = [p.blue, p.peach, p.mauve, p.green, p.teal, p.pink, p.sky];
                colors[place % colors.len()]
            }
        }
    }

    pub(super) fn title_bar(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        frame.render_widget(Block::new().style(Style::new().bg(p.mantle)), area);
        let mut left = vec![
            Span::styled(" gh-tui ", Style::new().fg(p.crust).bg(p.lavender).bold()),
            Span::raw(" "),
            Span::styled(self.repo.clone(), Style::new().fg(p.text).bold()),
        ];
        let tab = self.here();
        let prs = self
            .fetched_at
            .filter(|_| tab.prs || tab.units)
            .map(|_| self.rows.len());
        let issues = self
            .issues_read
            .filter(|_| tab.issues || tab.units)
            .map(|_| self.issue_rows.len());
        let open = match (prs, issues) {
            (None, None) => None,
            (prs, issues) => Some(prs.unwrap_or(0) + issues.unwrap_or(0)),
        };
        if let Some(open) = open {
            left.push(Span::styled(format!("  {open} open"), p.subtext0));
        }
        let left_width = spans_width(&left);
        frame.render_widget(Line::from(left), area);

        // A narrower terminal drops the spinner's words, then the spinner, and keeps the age.
        let age = self.read_at().map(|at| {
            let text = format!("read {} ago", ago(at, self.now()));
            Span::styled(text, p.overlay1)
        });
        let spinner = super::spinner(self.started);
        let gap = if age.is_some() { "   " } else { "" };
        let (more, less) = if self.fetching {
            let reading = format!("{gap}{spinner} reading GitHub");
            let short = if age.is_some() {
                format!(" {spinner}")
            } else {
                reading.clone()
            };
            (
                Some(Span::styled(reading, p.yellow)),
                Some(Span::styled(short, p.yellow)),
            )
        } else {
            let points = self
                .rate_remaining
                .filter(|_| area.width >= 96 && age.is_some());
            let points = points.map(|left| format!("   {left} API points left"));
            (points.map(|text| Span::styled(text, p.overlay0)), None)
        };
        let fits = |spans: &[Span]| {
            let width = spans_width(spans) as u16;
            width > 0 && left_width as u16 + width + 3 <= area.width
        };
        let long: Vec<Span> = age.iter().cloned().chain(more).collect();
        let short: Vec<Span> = age.iter().cloned().chain(less).collect();
        let alone: Vec<Span> = age.into_iter().collect();
        let right = [long, short, alone]
            .into_iter()
            .find(|spans| fits(spans.as_slice()));
        if let Some(right) = right {
            let width = spans_width(&right) as u16;
            let at = Rect {
                x: area.right() - width - 1,
                width,
                ..area
            };
            frame.render_widget(Line::from(right), at);
        }
    }

    /// When the oldest of the lists the tab shows was read, by this session or by one whose
    /// reads the cache kept.
    fn read_at(&self) -> Option<Timestamp> {
        let tab = self.here();
        let prs = self.fetched_at.filter(|_| tab.prs || tab.units);
        let issues = self.issues_read.filter(|_| tab.issues || tab.units);
        let merged = self.merged_read.filter(|_| tab.units);
        [prs, issues, merged].into_iter().flatten().min()
    }

    pub(super) fn tabs_row(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        extra_chips: bool,
        counts: &[usize],
    ) {
        let p = self.palette;
        let mut x = area.x + 1;
        let (start, end) = self.tabs_shown(area.width.saturating_sub(2) as usize);
        for at in start..end {
            if at > start {
                put(frame, area, x, " │ ", Style::new().fg(p.surface2));
                x += 3;
            }
            let style = if self.tab == at {
                Style::new().fg(p.lavender).bold().underlined()
            } else {
                Style::new().fg(p.overlay1)
            };
            let name = self.tabs[at].view.title();
            let mut spans = vec![Span::styled(name, style)];
            if let Some(badge) = self.badge(at) {
                spans.push(Span::styled(
                    format!(" {badge}"),
                    Style::new().fg(p.blue).bold(),
                ));
            }
            let tab = put_line(frame, area, x, Line::from(spans));
            self.hit(tab, Hit::Act(Action::View(at)));
            x += tab.width;
        }
        let hidden = self.tabs.len() - (end - start);
        if hidden > 0 {
            put(frame, area, x, " │ ", Style::new().fg(p.surface2));
            let more = put(
                frame,
                area,
                x + 3,
                &format!("+{hidden} v"),
                Style::new().fg(p.overlay1),
            );
            self.hit(more, Hit::Act(Action::Views));
            x = more.right();
        }
        let tab = self.here();

        // The chips go from the right edge leftwards, the most useful first, as long as
        // there is room.
        let pill = |text: String, bg: Color| {
            vec![Span::styled(
                format!(" {text} "),
                Style::new().fg(p.crust).bg(bg).bold(),
            )]
        };
        let mut chips: Vec<(&str, Vec<Span<'static>>, Action)> = Vec::new();
        if extra_chips {
            for (place, tile) in tab.tiles.iter().enumerate().filter(|(_, t)| t.extra) {
                let glyph = tile
                    .glyph
                    .map(|glyph| format!("{glyph} "))
                    .unwrap_or_default();
                let text = format!("{glyph}{} {}", counts[place], tile.name.to_lowercase());
                let action = Action::Tile(place);
                let color = self.paint(tile.paint);
                let spans = if self.tile_on(action) {
                    pill(text, color)
                } else {
                    vec![Span::styled(text, color)]
                };
                chips.push((TILE_KEYS.get(place).copied().unwrap_or(""), spans, action));
            }
        }
        if !tab.search.is_empty() && !self.searching {
            let spans = vec![Span::styled(
                tab.search.clone(),
                Style::new().fg(p.pink).bold(),
            )];
            chips.push(("/", spans, Action::Search));
        }
        let mine = if tab.has(&super::Temp::Mine) {
            pill("mine".to_owned(), p.lavender)
        } else {
            vec![Span::styled("mine", p.overlay1)]
        };
        chips.push(("m", mine, Action::Mine));
        if tab.prs {
            let target = match tab.target() {
                Some(target) => pill(target.to_owned(), p.teal),
                None => vec![Span::styled("any target", p.overlay1)],
            };
            chips.push(("t", target, Action::Target));
        }
        if tab.issues {
            let label = match tab.label() {
                Some(label) => pill(label.to_owned(), p.teal),
                None => vec![Span::styled("any label", p.overlay1)],
            };
            chips.push(("l", label, Action::Label));
        }

        if !self.searching {
            chips.push((
                "ctrl+f",
                vec![Span::styled("search repo", p.subtext1)],
                Action::SearchRepo,
            ));
        }

        let mut right = area.right().saturating_sub(1);
        for (key, spans, action) in chips {
            let width = (key.len() + 1 + spans_width(&spans)) as u16;
            if right < x + 3 + width {
                break;
            }
            let at = Rect {
                x: right - width,
                width,
                ..area
            };
            let mut line = vec![Span::styled(key, p.overlay0), Span::raw(" ")];
            line.extend(spans);
            frame.render_widget(Line::from(line), at);
            self.hit(at, Hit::Act(action));
            right = at.x.saturating_sub(3);
        }
    }

    fn badge(&self, at: usize) -> Option<usize> {
        let tab = &self.tabs[at];
        let (Ok(saved), Some(badge)) = (&tab.saved, &tab.badge) else {
            return None;
        };
        let cx = self.context(&self.records);
        let parts = self.parts();
        let count = self
            .items_of(tab, &parts)
            .into_iter()
            .filter(|&item| saved.matches(item, &cx) && badge.matches(item, &cx))
            .count();
        (count > 0).then_some(count)
    }

    fn tabs_shown(&self, room: usize) -> (usize, usize) {
        let widths: Vec<usize> = (0..self.tabs.len())
            .map(|at| {
                let badge = self.badge(at).map_or(0, |n| n.to_string().len() + 1);
                text::width(&self.tabs[at].view.title()) + badge
            })
            .collect();
        let fits = |start: usize, end: usize| {
            let hidden = widths.len() - (end - start);
            let more = if hidden > 0 {
                3 + format!("+{hidden} v").len()
            } else {
                0
            };
            let tabs: usize = widths[start..end].iter().sum();
            tabs + 3 * (end - start - 1) + more <= room
        };
        let mut end = 1;
        while end < widths.len() && fits(0, end + 1) {
            end += 1;
        }
        if self.tab < end {
            return (0, end);
        }
        let end = self.tab + 1;
        let mut start = self.tab;
        while start > 0 && fits(start - 1, end) {
            start -= 1;
        }
        (start, end)
    }

    /// One bar across the screen, split by status: each run of `━` is as wide as the share
    /// of pull requests with that status.
    pub(super) fn strip(&mut self, frame: &mut Frame, area: Rect, counts: &[usize]) {
        let p = self.palette;
        let segments: Vec<Tile> = self
            .tile_items(counts, false)
            .into_iter()
            .filter(|tile| tile.first && tile.count > 0)
            .collect();
        let inner = area.inner(Margin::new(1, 0));
        let gaps = segments.len().saturating_sub(1);
        if segments.is_empty() || (inner.width as usize) < gaps + 2 * segments.len() {
            return;
        }
        let widths = shares(
            &segments.iter().map(|tile| tile.count).collect::<Vec<_>>(),
            inner.width as usize - gaps,
        );
        let filtered = self.status_filtered();
        let mut x = inner.x;
        for (tile, width) in segments.into_iter().zip(widths) {
            let dim = filtered && !self.tile_on(tile.action);
            let color = if dim { p.surface1 } else { tile.color };
            let at = put(frame, inner, x, &"━".repeat(width), Style::new().fg(color));
            self.hit(at, Hit::Act(tile.action));
            x += width as u16 + 1;
        }
    }

    fn tile_items(&self, counts: &[usize], with_extra: bool) -> Vec<Tile> {
        self.here()
            .tiles
            .iter()
            .enumerate()
            .filter(|(_, tile)| with_extra || !tile.extra)
            .map(|(place, tile)| Tile {
                action: Action::Tile(place),
                key: TILE_KEYS.get(place).copied().unwrap_or(""),
                glyph: tile.glyph,
                name: tile.name.clone(),
                short: tile.short.clone(),
                color: self.paint(tile.paint),
                count: counts[place],
                first: tile.first,
            })
            .collect()
    }

    /// The tiles as bordered boxes: count, key and name, in the tile's color.
    pub(super) fn tiles(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        counts: &[usize],
        quiet_tile: bool,
    ) {
        let p = self.palette;
        let tiles = self.tile_items(counts, quiet_tile);
        let inner = area.inner(Margin::new(1, 0));
        let areas = Layout::horizontal(vec![Constraint::Fill(1); tiles.len()])
            .spacing(1)
            .split(inner);
        for (tile, &at) in tiles.iter().zip(areas.iter()) {
            let on = self.tile_on(tile.action);
            let block = Block::bordered()
                .border_type(if on {
                    BorderType::Thick
                } else {
                    BorderType::Rounded
                })
                .border_style(Style::new().fg(if on { tile.color } else { p.surface1 }));
            let inside = block.inner(at);
            frame.render_widget(block, at);
            if on {
                frame.render_widget(Block::new().style(Style::new().bg(p.surface0)), inside);
            }
            let content = inside.inner(Margin::new(1, 0));
            let count = match tile.glyph {
                Some(glyph) => format!("{glyph} {}", tile.count),
                None => tile.count.to_string(),
            };
            let count = Line::from(Span::styled(count, Style::new().fg(tile.color).bold()));
            frame.render_widget(
                count,
                Rect {
                    height: 1,
                    ..content
                },
            );
            // A styled span, not a styled line, which would color the count too.
            frame.render_widget(
                Line::from(Span::styled(tile.key, p.overlay0)).right_aligned(),
                Rect {
                    height: 1,
                    ..content
                },
            );
            let name_style = if on {
                Style::new().fg(tile.color).bold()
            } else {
                Style::new().fg(tile.color)
            };
            // The name may run up to the border: "Changes Requested" just fits a tile of
            // the narrowest width.
            let name_area = Rect {
                y: content.y + 1,
                height: 1,
                width: inside.width.saturating_sub(1),
                ..content
            }
            .intersection(inside);
            let room = name_area.width as usize;
            let name = if text::width(&tile.name) > room && text::width(&tile.short) <= room {
                &tile.short
            } else {
                &tile.name
            };
            let name = Line::styled(truncate(name, room), name_style);
            frame.render_widget(name, name_area);
            self.hit(at, Hit::Act(tile.action));
        }
    }

    /// The tiles folded into one line: the count and a short name of each, in its color.
    /// What does not fit is cut at the right edge.
    pub(super) fn tile_line(&mut self, frame: &mut Frame, area: Rect, counts: &[usize]) {
        let p = self.palette;
        let tiles = self.tile_items(counts, true);
        let labels: Vec<String> = tiles
            .iter()
            .map(|t| match t.glyph {
                Some(glyph) => format!("{glyph} {} {}", t.count, t.short),
                None => format!("{} {}", t.count, t.short),
            })
            .collect();
        let room = area.width.saturating_sub(2) as usize;
        let used: usize = labels.iter().map(|l| text::width(l) + 1).sum();
        let gaps = labels.len().saturating_sub(1).max(1);
        let gap = ((room.saturating_sub(used)) / gaps).clamp(1, 3) as u16;
        let mut x = area.x + 1;
        for (tile, label) in tiles.iter().zip(labels) {
            let on = self.tile_on(tile.action);
            let width = text::width(&label) as u16 + 2;
            let bg = if on { Some(p.surface0) } else { None };
            let style = |s: Style| match bg {
                Some(bg) => s.bg(bg),
                None => s,
            };
            let label_style = if on {
                Style::new().fg(tile.color).bold()
            } else {
                Style::new().fg(tile.color)
            };
            let line = Line::from(vec![
                Span::styled(" ", style(Style::new())),
                Span::styled(format!("{label} "), style(label_style)),
            ]);
            let at = Rect { x, width, ..area }.intersection(area);
            frame.render_widget(line, at);
            self.hit(at, Hit::Act(tile.action));
            x = x.saturating_add(width - 1 + gap);
        }
    }

    /// The keys for what is open, or a message, or the search being typed.
    pub(super) fn key_bar(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        frame.render_widget(Block::new().style(Style::new().bg(p.mantle)), area);
        let inner = area.inner(Margin::new(1, 0));
        if let Some(toast) = &self.toast {
            let color = match toast.tone {
                Tone::Good => p.green,
                Tone::Info => p.sky,
                Tone::Bad => p.red,
            };
            let text = truncate(&toast.text, inner.width as usize);
            frame.render_widget(Line::styled(text, color), inner);
            return;
        }
        if self.page_search_bar(frame, inner) {
            return;
        }
        if let Some(notice) = self.notice.as_ref().filter(|_| !self.searching) {
            let line = self.notice_spans(notice);
            frame.render_widget(Line::from(fit(line, inner.width as usize)), inner);
            return;
        }
        if self.searching {
            let room = inner.width.saturating_sub(24) as usize;
            let shown = truncate(&self.here().search, room);
            let line = Line::from(vec![
                Span::styled("/", Style::new().fg(p.pink).bold()),
                Span::styled(shown.clone(), p.text),
            ]);
            frame.render_widget(line, inner);
            let cursor = inner.x + 1 + text::width(&shown) as u16;
            frame.set_cursor_position((cursor.min(inner.right()), inner.y));
            let hints = [("enter", "keep"), ("esc", "clear")];
            let width = hints
                .iter()
                .map(|(k, l)| k.len() + l.len() + 3)
                .sum::<usize>() as u16;
            if let Some(error) = &self.search_error {
                let x = cursor + 3;
                let room = inner.right().saturating_sub(x) as usize;
                let line = Line::from(Span::styled(truncate(error, room), p.red));
                put_line(frame, inner, x, line);
            } else if inner.width > width + 4 {
                let at = Rect {
                    x: inner.right() - width + 2,
                    width: width - 2,
                    ..inner
                };
                frame.render_widget(Line::from(hint_spans(&p, &hints)), at);
            }
            return;
        }
        let detail = self.detail_open && self.selected().is_some();
        let tab = self.here();
        let selected = tab.selected.map(|id| id.kind);
        // What `u` would make the selected item.
        let unread = self.selected().is_some_and(|id| self.is_unread(id));
        let mark = if unread { "read" } else { "unread" };
        // A plugin's keys are named after the plugin. They come after the note's key,
        // as actions on the selected item that someone installed to use.
        let todo = self.selected_todo();
        let plugin_keys: Vec<(String, String, Action)> = self
            .plugin_keys
            .iter()
            .enumerate()
            .filter(|(_, (index, _))| todo.is_none() && self.plugin_works_in(*index, tab))
            .map(|(i, (index, key))| {
                let name = self.plugins[*index].plugin.name.clone();
                (key.key.to_string(), name, Action::Plugin(i))
            })
            .collect();
        let next = self.tabs[(self.tab + 1) % self.tabs.len()]
            .view
            .title()
            .to_lowercase();
        let tile_keys = format!("1-{}", tab.tiles.len().min(TILE_KEYS.len()));
        let tile_field = tab
            .tiles
            .first()
            .map(|tile| tile.field.to_lowercase())
            .unwrap_or_default();
        let setting = self
            .picker
            .as_ref()
            .is_some_and(|picker| matches!(picker.purpose, super::picker::Purpose::Fields { .. }));
        let (hints, tail): (Vec<Hint>, Vec<Hint>) = if setting {
            (
                vec![
                    ("type", "to search", None),
                    ("↑/↓", "move", None),
                    ("tab", "until", None),
                    ("enter", "set", None),
                    ("esc", "cancel", None),
                ],
                Vec::new(),
            )
        } else if self.page.is_none()
            && let Some(search) = &self.repo_search
        {
            (search.hints(), vec![("esc", "back", None)])
        } else if self.picker.is_some() {
            (
                vec![
                    ("type", "to search", None),
                    ("↑/↓", "move", None),
                    ("enter", "pick", None),
                    ("esc", "cancel", None),
                ],
                Vec::new(),
            )
        } else if self.rule.is_some() {
            (
                vec![
                    ("↑/↓", "move", None),
                    ("space", "tick", None),
                    ("enter", "save", None),
                    ("esc", "drop", None),
                ],
                Vec::new(),
            )
        } else if let Some(confirm) = &self.confirm {
            (
                vec![("y/enter", confirm.verb(), None), ("n/esc", "cancel", None)],
                Vec::new(),
            )
        } else if self.help_open {
            (vec![("esc", "close", Some(Action::Help))], Vec::new())
        } else if self.editor.is_some() {
            (
                vec![("ctrl+s", "save", None), ("esc", "drop", None)],
                Vec::new(),
            )
        } else if let Some(hints) = self.page_hints() {
            hints
        } else {
            let enter = (
                "enter",
                if detail { "close" } else { "details" },
                Some(Action::ToggleDetail),
            );
            let mut hints: Vec<Hint> = vec![("j/k", "move", None), enter];
            if tab.units {
                hints.push(("c", "todo", Some(Action::AddTodo)));
            }
            if let Some((_, todo)) = todo {
                hints.extend([
                    (
                        "x",
                        if todo.done.is_some() { "undo" } else { "done" },
                        Some(Action::ToggleTodo),
                    ),
                    ("n", "note", Some(Action::Note)),
                    ("e", "title", Some(Action::Edit)),
                ]);
                if todo.done.is_none() {
                    hints.push(("I", "issue", Some(Action::TodoIssue)));
                }
            } else {
                hints.extend([
                    ("p", "page", Some(Action::Preview)),
                    ("n", "note", Some(Action::Note)),
                    ("e", "edit", Some(Action::Edit)),
                    ("a", "assign", Some(Action::Assign)),
                    ("u", mark, Some(Action::ToggleRead)),
                ]);
                if tab.units {
                    hints.push(("[ ]", "part", Some(Action::Focus(1))));
                }
            }
            if !tab.tiles.is_empty() {
                hints.push((tile_keys.as_str(), tile_field.as_str(), None));
            }
            hints.push(("/", "filter", Some(Action::Search)));
            if tab.prs {
                hints.push(("t", "target", Some(Action::Target)));
            }
            if tab.issues {
                hints.push(("l", "label", Some(Action::Label)));
            }
            hints.push(("m", "mine", Some(Action::Mine)));
            hints.push(("tab", next.as_str(), Some(Action::StepView(1))));
            if tab.prs && (selected == Some(Kind::Pr) || !tab.issues) {
                hints.push(("i", "issue", Some(Action::GoToIssue)));
            }
            if tab.issues && (selected == Some(Kind::Issue) || !tab.prs) {
                hints.push(("f", "fix", Some(Action::GoToFix)));
            }
            if todo.is_none() {
                hints.extend([
                    ("o", "open", Some(Action::Open)),
                    ("y", "copy link", Some(Action::Copy)),
                ]);
            }
            hints.push(("r", "reload", Some(Action::Refresh)));
            let after_note = hints
                .iter()
                .position(|h| h.0 == "n")
                .map_or(hints.len(), |i| i + 1);
            for (i, (key, name, action)) in plugin_keys.iter().enumerate() {
                hints.insert(after_note + i, (key.as_str(), name.as_str(), Some(*action)));
            }
            (
                hints,
                vec![
                    ("?", "keys", Some(Action::Help)),
                    ("q", "quit", Some(Action::Quit)),
                ],
            )
        };
        let size = |(k, l, _): &Hint| (text::width(k) + 1 + l.len()) as u16;
        let tail_width: u16 = tail.iter().map(|h| size(h) + 3).sum();
        // On a note that the config's Neovim would draw, why gh-tui draws it.
        let why = self
            .neovim_gone()
            .filter(|_| self.open_file_tab().is_some())
            .map(|why| format!("gh-tui draws the notes. Neovim: {why}"));
        let why_width = why.as_ref().map_or(0, |why| {
            (text::width(why) as u16 + 3).min(inner.width.saturating_sub(tail_width) / 2)
        });
        if let Some(why) = &why {
            let at = Rect {
                x: inner.right().saturating_sub(tail_width + why_width) + 3,
                width: why_width.saturating_sub(3),
                ..inner
            };
            let line = Line::styled(truncate(why, at.width as usize), p.peach);
            frame.render_widget(line, at);
        }
        let mut x = inner.x;
        let end = inner.right().saturating_sub(tail_width + why_width);
        for hint in &hints {
            let width = size(hint);
            if x + width > end {
                break;
            }
            self.hint(frame, inner, x, hint);
            x += width + 3;
        }
        let mut x = inner.right().saturating_sub(tail_width) + 3;
        for hint in &tail {
            self.hint(frame, inner, x, hint);
            x += size(hint) + 3;
        }
    }

    fn hint(&mut self, frame: &mut Frame, area: Rect, x: u16, hint: &Hint<'_>) {
        let p = self.palette;
        let (key, label, action) = *hint;
        let at = put_line(
            frame,
            area,
            x,
            Line::from(vec![
                Span::styled(key.to_owned(), Style::new().fg(p.lavender).bold()),
                Span::styled(format!(" {label}"), p.overlay1),
            ]),
        );
        if let Some(action) = action {
            self.hit(at, Hit::Act(action));
        }
    }

    pub(super) fn help(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        let keys = self.help_keys();
        let keys: Vec<(&str, &str)> = keys.iter().map(|(k, h)| (k.as_str(), h.as_str())).collect();
        let two = area.width >= 96;
        let per = if two {
            keys.len().div_ceil(2)
        } else {
            keys.len()
        };
        let column = 44u16;
        let width = (if two { column * 2 + 4 } else { column + 2 }).min(area.width);
        let height = (per as u16 + 4).min(area.height.saturating_sub(2));
        let at = centered(area, width, height);
        self.hits.push((area, Hit::Act(Action::Help)));
        self.hit(at, Hit::Nothing);
        frame.render_widget(Clear, at);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(" Keys ", Style::new().fg(p.text).bold()))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at);
        frame.render_widget(block, at);
        for (i, (keys, what)) in keys.iter().enumerate() {
            let (col, row) = if two { (i / per, i % per) } else { (0, i) };
            let y = inner.y + 1 + row as u16;
            if y >= inner.bottom() {
                continue;
            }
            let x = inner.x + 1 + col as u16 * (column + 1);
            let cell = Rect::new(x, y, column.min(inner.right().saturating_sub(x)), 1);
            let line = Line::from(vec![
                Span::styled(format!("{keys:<11}"), Style::new().fg(p.lavender).bold()),
                Span::styled(truncate(what, column as usize - 11), p.text),
            ]);
            frame.render_widget(line, cell);
        }
    }
}

impl App {
    fn help_keys(&self) -> Vec<(String, String)> {
        if self.page.is_some() {
            return self.page_help_keys();
        }
        let tab = self.here();
        let things = match (tab.prs, tab.issues) {
            _ if tab.units => "units",
            (true, false) => "pull requests",
            (false, true) => "issues",
            _ => "items",
        };
        let one = match (tab.prs, tab.issues) {
            _ if tab.units => "the part in focus",
            (true, false) => "the pull request",
            (false, true) => "the issue",
            _ => "it",
        };
        let mut keys: Vec<(String, String)> = [
            ("j k ↑ ↓", "Move the selection"),
            ("g G", "First and last"),
            ("enter", "Open or close details"),
            ("tab", "The next view"),
            ("v", "Pick a view"),
            ("ctrl+f", "Search all issues and PRs"),
            ("s", "Sort by a column"),
            ("esc", "Close; then clear search, filters"),
            ("PgUp PgDn", "Scroll details"),
        ]
        .map(|(k, h)| (k.to_owned(), h.to_owned()))
        .into();
        let first = tab
            .tiles
            .iter()
            .filter(|tile| tile.first && !tile.extra)
            .count();
        if first > 0 {
            let field = tab.tiles[0].field.to_lowercase();
            let range = if first == 1 {
                "1".to_owned()
            } else {
                format!("1 to {first}")
            };
            keys.push((range, format!("Show one {field}")));
        }
        for (place, tile) in tab
            .tiles
            .iter()
            .enumerate()
            .skip(first)
            .take(9 - first.min(9))
        {
            let name = tile.name.to_lowercase();
            keys.push(((place + 1).to_string(), format!("Show {name} {things}")));
        }
        keys.push(("0".into(), "Show all".into()));
        let mine = if tab.units {
            "Only units you have a part in".to_owned()
        } else {
            format!("Only {things} involving you")
        };
        keys.push(("m".into(), mine));
        if tab.prs {
            keys.push(("t".into(), "Next target branch".into()));
        }
        if tab.issues {
            keys.push(("l".into(), "Next label, most used first".into()));
        }
        keys.push(("/".into(), "Search, or a filter: label:bug".into()));
        if tab.units {
            keys.push(("[ ]".into(), "Focus the previous or next part".into()));
            keys.push(("c".into(), "Add a local todo".into()));
            keys.push(("x".into(), "Finish or reopen a todo".into()));
            keys.push(("n e".into(), "Edit a todo’s note or title".into()));
            keys.push(("I".into(), "Turn a todo into a GitHub issue".into()));
        }
        keys.push(("p".into(), format!("The page of {one}")));
        for (k, h) in [
            ("o", "Open in the browser"),
            ("y", "Copy the link"),
            ("n", "Note"),
            ("e", "Set the status or a field by hand"),
            ("R", "Make a rule from a value by hand"),
            ("a", "Assign yourself, after a yes"),
            ("u", "Mark read, or unread again"),
        ] {
            keys.push((k.into(), h.into()));
        }
        if tab.prs {
            keys.push(("i".into(), "Go to the issue it will close".into()));
        }
        if tab.issues {
            keys.push(("f".into(), "Go to the pull request fixing it".into()));
        }
        for (k, h) in [
            ("r", "Read GitHub again"),
            ("?", "This list"),
            ("q", "Quit"),
        ] {
            keys.push((k.into(), h.into()));
        }
        for (index, key) in &self.plugin_keys {
            if self.plugin_works_in(*index, tab) {
                keys.push((key.key.to_string(), key.help.clone()));
            }
        }
        keys
    }
}

/// Writes `text` at column `x` of the one-row `area`, cut at its right edge, and returns
/// where it went.
fn put(frame: &mut Frame, area: Rect, x: u16, text: &str, style: Style) -> Rect {
    put_line(frame, area, x, Line::styled(text.to_owned(), style))
}

pub(super) fn put_line(frame: &mut Frame, area: Rect, x: u16, line: Line<'static>) -> Rect {
    let at = Rect {
        x,
        width: line.width() as u16,
        height: 1,
        ..area
    }
    .intersection(area);
    frame.render_widget(line, at);
    at
}

impl App {
    /// The bottom row's notice: `● #105 Changes Requested → Author Responded`, or
    /// `● 3 status changes` followed by each one. A field other than the status says its
    /// name first: `● #114 Addressed none → yes`.
    fn notice_spans(&self, notice: &Notice) -> Vec<Span<'static>> {
        let p = &self.palette;
        let mut spans = vec![Span::styled(format!("{UNREAD} "), p.blue)];
        let several = notice.moves.len() > 1;
        if several {
            let statuses = notice.moves.iter().all(|moved| moved.key == STATUS);
            let what = if statuses {
                "status changes"
            } else {
                "changes"
            };
            spans.push(Span::styled(
                format!("{} {what}", notice.moves.len()),
                Style::new().fg(p.text).bold(),
            ));
        }
        for moved in &notice.moves {
            if several {
                spans.push(Span::raw("   "));
            }
            let Moved {
                number,
                key,
                from,
                to,
            } = moved;
            spans.push(Span::styled(
                format!("#{number} "),
                Style::new().fg(p.text).bold(),
            ));
            if key != STATUS {
                let field = self.fields.get(key);
                let name = field.map_or(key.as_str(), |field| field.name.as_str());
                spans.push(Span::styled(format!("{name} "), p.subtext0));
            }
            spans.extend([
                self.seen_span(key, from),
                Span::styled(" → ", p.overlay1),
                self.seen_span(key, to),
            ]);
        }
        spans
    }

    /// A value the inbox keeps, as the notice says it: an option by its name, in its color.
    fn seen_span(&self, key: &str, value: &serde_json::Value) -> Span<'static> {
        let p = &self.palette;
        let word = |value: &serde_json::Value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let text = match value {
            serde_json::Value::Null => "none".to_owned(),
            serde_json::Value::Bool(yes) => if *yes { "yes" } else { "no" }.to_owned(),
            serde_json::Value::Array(values) => {
                values.iter().map(word).collect::<Vec<_>>().join(", ")
            }
            other => word(other),
        };
        let Some(id) = value.as_str() else {
            return Span::styled(text, p.text);
        };
        let name = match self.fields.get(key).map(|field| &field.ty) {
            Some(Type::Select(options)) => options.iter().find(|option| option.id == id),
            _ => None,
        };
        let name = name.map_or(text, |option| option.name.clone());
        Span::styled(name, self.option_color(key, id).unwrap_or(p.text))
    }
}

fn hint_spans(p: &Palette, hints: &[(&str, &str)]) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (i, (key, label)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("   "));
        }
        spans.push(Span::styled(
            key.to_string(),
            Style::new().fg(p.lavender).bold(),
        ));
        spans.push(Span::styled(format!(" {label}"), p.overlay1));
    }
    spans
}

/// A `width` × `height` area in the middle of `area`.
pub(super) fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// Splits `total` columns among `counts` in proportion, at least one each, by largest
/// remainder.
fn shares(counts: &[usize], total: usize) -> Vec<usize> {
    let sum: usize = counts.iter().sum();
    if sum == 0 || counts.is_empty() {
        return vec![0; counts.len()];
    }
    let exact: Vec<f64> = counts
        .iter()
        .map(|&n| n as f64 * total as f64 / sum as f64)
        .collect();
    let mut widths: Vec<usize> = exact.iter().map(|&e| (e.floor() as usize).max(1)).collect();
    let mut order: Vec<usize> = (0..counts.len()).collect();
    order.sort_by(|&a, &b| {
        let fraction = |i: usize| exact[i] - exact[i].floor();
        fraction(b).total_cmp(&fraction(a))
    });
    while widths.iter().sum::<usize>() < total {
        for &i in &order {
            if widths.iter().sum::<usize>() >= total {
                break;
            }
            widths[i] += 1;
        }
    }
    while widths.iter().sum::<usize>() > total {
        let Some((i, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, w)| **w > 1)
            .max_by_key(|(_, w)| **w)
        else {
            break;
        };
        widths[i] -= 1;
    }
    widths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_proportional_whole_and_at_least_one() {
        assert_eq!(shares(&[1, 1], 10), [5, 5]);
        assert_eq!(shares(&[4, 3, 1, 2, 1, 2], 120).iter().sum::<usize>(), 120);
        assert_eq!(shares(&[100, 1], 10), [9, 1]);
    }
}
