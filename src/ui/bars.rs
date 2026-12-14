//! The bars around the list: the title bar, the tabs and filter chips, the status strip,
//! the status tiles and the key bar, and the popup that lists the keys.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::text::{self, fit, spans_width, truncate};
use super::theme::{self, Palette};
use super::{Action, App, Hit, IssueShow, Moved, Notice, Show, Tone, UNREAD, View, ago};
use crate::rules::{IssueStatus, Status};

/// A key, what it does in words, and the action a click on it takes.
pub(super) type Hint<'a> = (&'a str, &'a str, Option<Action>);

/// How many pull requests or issues in scope have each status, and how many issues are
/// quiet.
pub(super) struct Counts {
    status: [usize; 5],
    quiet: usize,
}

/// One filter tile, or one item of the folded tile line.
struct Tile {
    action: Action,
    key: &'static str,
    /// Quiet's clock. A status has no glyph: its name says it.
    glyph: Option<&'static str>,
    name: &'static str,
    short: &'static str,
    color: Color,
    count: usize,
}

impl App {
    pub(super) fn counts(&self) -> Counts {
        let mut counts = Counts {
            status: [0; 5],
            quiet: 0,
        };
        if self.view == View::Issues {
            for row in self
                .issue_rows
                .iter()
                .filter(|row| self.issue_in_scope(row))
            {
                counts.status[issue_status_index(row.status)] += 1;
                counts.quiet += usize::from(row.quiet);
            }
            return counts;
        }
        for row in self.rows.iter().filter(|row| self.in_scope(row)) {
            counts.status[status_index(row.status)] += 1;
        }
        counts
    }

    /// True when the tile for `action` is the filter in use.
    fn tile_on(&self, action: Action) -> bool {
        match action {
            Action::Show(show) => self.show == show,
            Action::ShowIssues(show) => self.issue_show == show,
            _ => false,
        }
    }

    /// True when a status filter of the current tab is in use.
    fn status_filtered(&self) -> bool {
        match self.view {
            View::Issues => self.issue_show != IssueShow::All,
            View::List | View::Stacks => self.show != Show::All,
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
        let open = match self.view {
            View::Issues => self.issues_read.map(|_| self.issue_rows.len()),
            View::List | View::Stacks => self.fetched_at.map(|_| self.rows.len()),
        };
        if let Some(open) = open {
            left.push(Span::styled(format!("  {open} open"), p.subtext0));
        }
        let left_width = spans_width(&left);
        frame.render_widget(Line::from(left), area);

        let mut right = Vec::new();
        if self.fetching {
            let text = format!("{} reading GitHub", super::spinner(self.started));
            right.push(Span::styled(text, p.yellow));
        } else if let Some(at) = self.fetched_at {
            right.push(Span::styled(
                format!("read {} ago", ago(at, self.now())),
                p.overlay1,
            ));
            if let Some(left) = self.rate_remaining.filter(|_| area.width >= 96) {
                right.push(Span::styled(
                    format!("   {left} API points left"),
                    p.overlay0,
                ));
            }
        }
        let width = spans_width(&right) as u16;
        if width > 0 && left_width as u16 + width + 3 <= area.width {
            let at = Rect {
                x: area.right() - width - 1,
                width,
                ..area
            };
            frame.render_widget(Line::from(right), at);
        }
    }

    /// The tabs, then filter chips from the right edge. `quiet_chip` is true when the tiles
    /// leave out Quiet's tile, so on the Issues tab a chip counts it instead.
    pub(super) fn tabs_row(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        quiet_chip: bool,
        counts: &Counts,
    ) {
        let p = self.palette;
        let mut x = area.x + 1;
        for (i, view) in View::ALL.into_iter().enumerate() {
            if i > 0 {
                put(frame, area, x, " │ ", Style::new().fg(p.surface2));
                x += 3;
            }
            let style = if self.view == view {
                Style::new().fg(p.lavender).bold().underlined()
            } else {
                Style::new().fg(p.overlay1)
            };
            let tab = put(frame, area, x, view.name(), style);
            self.hit(tab, Hit::Act(Action::View(view)));
            x += view.name().len() as u16;
        }
        let issues = self.view == View::Issues;

        // The chips go from the right edge leftwards, the most useful first, as long as
        // there is room.
        let pill = |text: String, bg: Color| {
            vec![Span::styled(
                format!(" {text} "),
                Style::new().fg(p.crust).bg(bg).bold(),
            )]
        };
        let mut chips: Vec<(&str, Vec<Span<'static>>, Action)> = Vec::new();
        if quiet_chip && issues {
            let text = format!("{} {} quiet", theme::QUIET_GLYPH, counts.quiet);
            let action = Action::ShowIssues(IssueShow::Quiet);
            let spans = if self.tile_on(action) {
                pill(text, p.yellow)
            } else {
                vec![Span::styled(text, p.yellow)]
            };
            chips.push(("6", spans, action));
        }
        if !self.search.is_empty() && !self.searching {
            let spans = vec![Span::styled(
                self.search.clone(),
                Style::new().fg(p.pink).bold(),
            )];
            chips.push(("/", spans, Action::Search));
        }
        let mine = if self.mine {
            pill("mine".to_owned(), p.lavender)
        } else {
            vec![Span::styled("mine", p.overlay1)]
        };
        chips.push(("m", mine, Action::Mine));
        if issues {
            let label = match &self.label {
                Some(label) => pill(label.clone(), p.teal),
                None => vec![Span::styled("any label", p.overlay1)],
            };
            chips.push(("l", label, Action::Label));
        } else {
            let target = match &self.target {
                Some(target) => pill(target.clone(), p.teal),
                None => vec![Span::styled("any target", p.overlay1)],
            };
            chips.push(("t", target, Action::Target));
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

    /// One bar across the screen, split by status: each run of `━` is as wide as the share
    /// of pull requests with that status.
    pub(super) fn strip(&mut self, frame: &mut Frame, area: Rect, counts: &Counts) {
        let p = self.palette;
        let segments: Vec<Tile> = self
            .tile_items(counts, false)
            .into_iter()
            .filter(|tile| tile.count > 0)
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

    /// The tiles of the current tab: one per status, then on the Issues tab Quiet's when
    /// `with_quiet`.
    fn tile_items(&self, counts: &Counts, with_quiet: bool) -> Vec<Tile> {
        let p = self.palette;
        const KEYS: [&str; 5] = ["1", "2", "3", "4", "5"];
        let mut tiles: Vec<Tile> = if self.view == View::Issues {
            IssueStatus::ALL
                .into_iter()
                .enumerate()
                .map(|(i, status)| Tile {
                    action: Action::ShowIssues(IssueShow::Status(status)),
                    key: KEYS[i],
                    glyph: None,
                    name: status.name(),
                    short: status.short_name(),
                    color: p.issue_status(status),
                    count: counts.status[i],
                })
                .collect()
        } else {
            Status::ALL
                .into_iter()
                .enumerate()
                .map(|(i, status)| Tile {
                    action: Action::Show(Show::Status(status)),
                    key: KEYS[i],
                    glyph: None,
                    name: status.name(),
                    short: status.short_name(),
                    color: p.status(status),
                    count: counts.status[i],
                })
                .collect()
        };
        if with_quiet && self.view == View::Issues {
            tiles.push(Tile {
                action: Action::ShowIssues(IssueShow::Quiet),
                key: "6",
                glyph: Some(theme::QUIET_GLYPH),
                name: "Quiet",
                short: "Quiet",
                color: p.yellow,
                count: counts.quiet,
            });
        }
        tiles
    }

    /// The tiles as bordered boxes: count, key and name, in the tile's color. Quiet's has
    /// its clock before the count.
    pub(super) fn tiles(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        counts: &Counts,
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
            let name = Line::styled(truncate(tile.name, name_area.width as usize), name_style);
            frame.render_widget(name, name_area);
            self.hit(at, Hit::Act(tile.action));
        }
    }

    /// The tiles folded into one line: the count and a short name of each, in its color.
    /// What does not fit is cut at the right edge.
    pub(super) fn tile_line(&mut self, frame: &mut Frame, area: Rect, counts: &Counts) {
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
        let gap = ((room.saturating_sub(used)) / (labels.len() - 1)).clamp(1, 3) as u16;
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
        if let Some(notice) = self.notice.as_ref().filter(|_| !self.searching) {
            let line = notice_spans(notice, &p);
            frame.render_widget(Line::from(fit(line, inner.width as usize)), inner);
            return;
        }
        if self.searching {
            let room = inner.width.saturating_sub(24) as usize;
            let shown = truncate(&self.search, room);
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
            if inner.width > width + 4 {
                let at = Rect {
                    x: inner.right() - width + 2,
                    width: width - 2,
                    ..inner
                };
                frame.render_widget(Line::from(hint_spans(&p, &hints)), at);
            }
            return;
        }
        let detail = self.detail_open && self.selected_number().is_some();
        let issues = self.view == View::Issues;
        // What `u` would make the selected item.
        let unread = self
            .selected_number()
            .is_some_and(|number| self.records.is_unread(number));
        let mark = if unread { "read" } else { "unread" };
        // A plugin's keys are named after the plugin. They come after the note's key,
        // as actions on the selected pull request that someone installed to use.
        let plugin_keys: Vec<(String, String, Action)> = self
            .plugin_keys
            .iter()
            .enumerate()
            .filter(|_| !issues)
            .map(|(i, (index, key))| {
                let name = self.plugins[*index].plugin.name.clone();
                (key.key.to_string(), name, Action::Plugin(i))
            })
            .collect();
        let (hints, tail): (Vec<Hint>, Vec<Hint>) = if self.picker.is_some() {
            (
                vec![
                    ("type", "to search", None),
                    ("↑/↓", "move", None),
                    ("enter", "pick", None),
                    ("esc", "cancel", None),
                ],
                Vec::new(),
            )
        } else if self.confirm.is_some() {
            (
                vec![("y/enter", "assign", None), ("n/esc", "cancel", None)],
                Vec::new(),
            )
        } else if self.help_open {
            (vec![("esc", "close", Some(Action::Help))], Vec::new())
        } else if self.editor.is_some() {
            (
                vec![("ctrl+s", "save", None), ("esc", "drop", None)],
                Vec::new(),
            )
        } else if let Some(hints) = self.preview_hints() {
            (hints, Vec::new())
        } else {
            // The tab that Tab goes to, in lower case.
            let next = match self.view.step(1) {
                View::List => "list",
                View::Stacks => "stacks",
                View::Issues => "issues",
            };
            let enter = (
                "enter",
                if detail { "close" } else { "details" },
                Some(Action::ToggleDetail),
            );
            let mut hints: Vec<Hint> = if issues {
                vec![
                    ("j/k", "move", None),
                    enter,
                    ("p", "preview", Some(Action::Preview)),
                    ("n", "note", Some(Action::Note)),
                    ("a", "assign", Some(Action::Assign)),
                    ("u", mark, Some(Action::ToggleRead)),
                    ("/", "search", Some(Action::Search)),
                    ("1-6", "status", None),
                    ("l", "label", Some(Action::Label)),
                    ("m", "mine", Some(Action::Mine)),
                    ("tab", next, Some(Action::StepView(1))),
                    ("f", "fix", Some(Action::GoToFix)),
                    ("o", "open", Some(Action::Open)),
                    ("y", "copy link", Some(Action::Copy)),
                    ("r", "reload", Some(Action::Refresh)),
                ]
            } else {
                vec![
                    ("j/k", "move", None),
                    enter,
                    ("p", "preview", Some(Action::Preview)),
                    ("n", "note", Some(Action::Note)),
                    ("a", "assign", Some(Action::Assign)),
                    ("u", mark, Some(Action::ToggleRead)),
                    ("/", "search", Some(Action::Search)),
                    ("1-5", "status", None),
                    ("t", "target", Some(Action::Target)),
                    ("m", "mine", Some(Action::Mine)),
                    ("tab", next, Some(Action::StepView(1))),
                    ("i", "issue", Some(Action::GoToIssue)),
                    ("o", "open", Some(Action::Open)),
                    ("y", "copy link", Some(Action::Copy)),
                    ("r", "reload", Some(Action::Refresh)),
                ]
            };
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
        let mut x = inner.x;
        let end = inner.right().saturating_sub(tail_width);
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
        const KEYS: [(&str, &str); 21] = [
            ("j k ↑ ↓", "Move the selection"),
            ("g G", "First and last"),
            ("enter", "Open or close details"),
            ("tab", "List, Stacks or Issues"),
            ("esc", "Close; then clear search, filters"),
            ("PgUp PgDn", "Scroll details"),
            ("1 to 5", "Show one status"),
            ("0", "Show all"),
            ("m", "Only pull requests involving you"),
            ("t", "Next target branch"),
            ("/", "Search title, author or number"),
            ("p", "Preview the pull request, rendered"),
            ("o", "Open in the browser"),
            ("y", "Copy the link"),
            ("n", "Note"),
            ("a", "Assign yourself, after a yes"),
            ("u", "Mark read, or unread again"),
            ("i", "Go to the issue it will close"),
            ("r", "Read GitHub again"),
            ("?", "This list"),
            ("q", "Quit"),
        ];
        const ISSUE_KEYS: [(&str, &str); 22] = [
            ("j k ↑ ↓", "Move the selection"),
            ("g G", "First and last"),
            ("enter", "Open or close details"),
            ("tab", "List, Stacks or Issues"),
            ("esc", "Close; then clear search, filters"),
            ("PgUp PgDn", "Scroll details"),
            ("1 to 5", "Show one status"),
            ("6", "Show quiet issues"),
            ("0", "Show all"),
            ("m", "Only issues involving you"),
            ("l", "Next label, most used first"),
            ("/", "Search, labels included"),
            ("p", "Preview the issue, rendered"),
            ("n", "Note"),
            ("o", "Open in the browser"),
            ("y", "Copy the link"),
            ("a", "Assign yourself, after a yes"),
            ("u", "Mark read, or unread again"),
            ("f", "Go to the pull request fixing it"),
            ("r", "Read GitHub again"),
            ("?", "This list"),
            ("q", "Quit"),
        ];
        let issues = self.view == View::Issues;
        // Plugins act on pull requests, so their keys are listed on those tabs only.
        let plugin_keys: Vec<(String, String)> = self
            .plugin_keys
            .iter()
            .filter(|_| !issues)
            .map(|(_, key)| (key.key.to_string(), key.help.clone()))
            .collect();
        let builtin: &[(&str, &str)] = if issues { &ISSUE_KEYS } else { &KEYS };
        let keys: Vec<(&str, &str)> = builtin
            .iter()
            .copied()
            .chain(plugin_keys.iter().map(|(k, h)| (k.as_str(), h.as_str())))
            .collect();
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

/// The bottom row's notice: `● #105 Changes Requested → Author Responded`, or
/// `● 3 status changes` followed by each one.
fn notice_spans(notice: &Notice, p: &Palette) -> Vec<Span<'static>> {
    let mut spans = vec![Span::styled(format!("{UNREAD} "), p.blue)];
    let several = notice.moves.len() > 1;
    if several {
        spans.push(Span::styled(
            format!("{} status changes", notice.moves.len()),
            Style::new().fg(p.text).bold(),
        ));
    }
    for moved in &notice.moves {
        let (number, (from, from_color), (to, to_color)) = match *moved {
            Moved::Pr(number, from, to) => (
                number,
                (from.name(), p.status(from)),
                (to.name(), p.status(to)),
            ),
            Moved::Issue(number, from, to) => (
                number,
                (from.name(), p.issue_status(from)),
                (to.name(), p.issue_status(to)),
            ),
        };
        if several {
            spans.push(Span::raw("   "));
        }
        spans.extend([
            Span::styled(format!("#{number} "), Style::new().fg(p.text).bold()),
            Span::styled(from, from_color),
            Span::styled(" → ", p.overlay1),
            Span::styled(to, to_color),
        ]);
    }
    spans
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

fn status_index(status: Status) -> usize {
    Status::ALL
        .iter()
        .position(|&other| other == status)
        .unwrap_or(0)
}

fn issue_status_index(status: IssueStatus) -> usize {
    IssueStatus::ALL
        .iter()
        .position(|&other| other == status)
        .unwrap_or(0)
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
