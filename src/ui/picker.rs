//! The popup in which someone picks one of the items a plugin offers, or a view, or what to
//! sort by. It works like fzf: what is typed in the bar at the top filters the items, best
//! match first, and the items a plugin is still loading join the list as they come.

use std::collections::BTreeMap;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, HighlightSpacing, List, ListItem, ListState};
use serde_json::Value;

use super::centered;
use super::text::{fit, width};
use super::theme::Palette;
use crate::plugins::{Item, Pick};
use crate::stored::Until;

/// What the app should do after a key or a click in the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Continue,
    /// This item's value was picked.
    Pick(Value),
    Cancel,
    Tab {
        back: bool,
    },
}

/// Where a source of more items stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Loading {
    Waiting,
    Done,
    Failed,
}

/// A source the pick loads items from.
pub(super) struct Source {
    pub label: String,
    /// What its answer is known by.
    pub tag: u64,
    pub loading: Loading,
}

/// An item that matches the query.
struct Match {
    /// The item's group and its place in it.
    group: usize,
    index: usize,
    score: i64,
    /// The characters matched, as places in the label followed by a space and the detail.
    positions: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Plugin {
        plugin: usize,
        numbers: Vec<u64>,
        action: String,
    },
    View,
    Sort,
    Fields {
        number: u64,
        until: BTreeMap<String, Until>,
    },
}

pub(super) struct Picker {
    pub purpose: Purpose,
    title: String,
    /// The items, in groups: the pick's own, then one for each source, in the order the
    /// pick named them. A source's group fills when it has loaded.
    groups: Vec<Vec<Item>>,
    pub sources: Vec<Source>,
    query: String,
    matches: Vec<Match>,
    /// A place in `matches`.
    selected: usize,
    list: ListState,
    pub note: Vec<Line<'static>>,
}

impl Picker {
    /// A picker with the pick's items, waiting for its loads, which `tags` name in order.
    pub fn new(purpose: Purpose, pick: Pick, tags: &[u64]) -> Self {
        let sources: Vec<Source> = pick
            .load
            .iter()
            .zip(tags)
            .map(|(load, &tag)| Source {
                label: load.label.clone(),
                tag,
                loading: Loading::Waiting,
            })
            .collect();
        let mut groups = vec![pick.items];
        groups.extend(sources.iter().map(|_| Vec::new()));
        let mut picker = Self {
            purpose,
            title: pick.title,
            groups,
            sources,
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            list: ListState::default(),
            note: Vec::new(),
        };
        picker.filter(false);
        picker
    }

    /// Takes what the source with `tag` loaded, or that it failed. False when the tag is
    /// not one of this picker's.
    pub fn loaded(&mut self, tag: u64, items: Option<Vec<Item>>) -> bool {
        let Some(place) = self.sources.iter().position(|source| source.tag == tag) else {
            return false;
        };
        let source = &mut self.sources[place];
        match items {
            Some(items) => {
                source.loading = Loading::Done;
                self.groups[place + 1] = items;
            }
            None => source.loading = Loading::Failed,
        }
        self.filter(true);
        true
    }

    fn loading(&self) -> bool {
        self.sources
            .iter()
            .any(|source| source.loading == Loading::Waiting)
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => return self.pick(),
            KeyCode::Tab => return Outcome::Tab { back: false },
            KeyCode::BackTab => return Outcome::Tab { back: true },
            KeyCode::Down => self.move_by(1),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Char('n' | 'j') if ctrl => self.move_by(1),
            KeyCode::Char('p' | 'k') if ctrl => self.move_by(-1),
            KeyCode::PageDown => self.move_by(10),
            KeyCode::PageUp => self.move_by(-10),
            KeyCode::Backspace => {
                self.query.pop();
                self.filter(false);
            }
            KeyCode::Char('u') if ctrl => {
                self.query.clear();
                self.filter(false);
            }
            KeyCode::Char('w') if ctrl => {
                let kept = self.query.trim_end().rfind(' ').map_or(0, |i| i + 1);
                self.query.truncate(kept);
                self.filter(false);
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                self.query.push(c);
                self.filter(false);
            }
            _ => {}
        }
        Outcome::Continue
    }

    pub fn paste(&mut self, text: &str) {
        self.query.push_str(&one_line(text));
        self.filter(false);
    }

    /// Picks the match at `place`, as a click on it does.
    pub fn click(&mut self, place: usize) -> Outcome {
        self.selected = place.min(self.matches.len().saturating_sub(1));
        self.pick()
    }

    fn pick(&self) -> Outcome {
        match self.selected_value() {
            Some(value) => Outcome::Pick(value.clone()),
            None => Outcome::Continue,
        }
    }

    pub fn selected_value(&self) -> Option<&Value> {
        let found = self.matches.get(self.selected)?;
        Some(&self.groups[found.group][found.index].value)
    }

    pub fn select_value(&mut self, value: &Value) {
        let place = self
            .matches
            .iter()
            .position(|found| self.groups[found.group][found.index].value == *value);
        if let Some(place) = place {
            self.selected = place;
        }
    }

    /// Moves the selection `by` matches, stopping at the first and the last.
    pub fn move_by(&mut self, by: isize) {
        let last = self.matches.len().saturating_sub(1) as isize;
        self.selected = (self.selected as isize).saturating_add(by).clamp(0, last) as usize;
    }

    /// Finds the items that match the query again. With `keep`, the selection stays on
    /// the item it was on, as it does when items load; otherwise it goes to the best match,
    /// as it does when the query changes.
    fn filter(&mut self, keep: bool) {
        let kept = self
            .matches
            .get(self.selected)
            .map(|found| (found.group, found.index))
            .filter(|_| keep);
        let terms: Vec<Vec<char>> = self
            .query
            .split_whitespace()
            .map(|term| term.chars().collect())
            .collect();
        // Smart case, as in fzf: a capital letter makes the search match case.
        let case = self.query.chars().any(char::is_uppercase);
        let mut matches = Vec::new();
        for (group, items) in self.groups.iter().enumerate() {
            for (index, item) in items.iter().enumerate() {
                let text: Vec<char> = item
                    .label
                    .chars()
                    .chain([' '])
                    .chain(item.detail.chars())
                    .collect();
                if let Some((score, positions)) = matches_all(&terms, &text, case) {
                    matches.push(Match {
                        group,
                        index,
                        score,
                        positions,
                    });
                }
            }
        }
        if !terms.is_empty() {
            // Stable, so that equal matches keep the order the plugin gave.
            matches.sort_by_key(|found| std::cmp::Reverse(found.score));
        }
        self.matches = matches;
        self.selected = kept
            .and_then(|(group, index)| {
                self.matches
                    .iter()
                    .position(|found| (found.group, found.index) == (group, index))
            })
            .unwrap_or(0);
    }

    /// Draws the popup in the middle of `area`, with `spinner` for the sources still
    /// loading. `hits` gets where each match shows, by its place among the matches.
    pub fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        p: &Palette,
        spinner: &str,
        hits: &mut Vec<(Rect, usize)>,
    ) {
        // A fixed size, so that the popup does not jump as items load or the query narrows.
        let below = if self.note.is_empty() {
            0
        } else {
            self.note.len() as u16 + 1
        };
        let at = centered(
            area,
            64.min(area.width.saturating_sub(4)),
            (18 + below).min(area.height.saturating_sub(2)),
        );
        frame.render_widget(Clear, at);
        let mut sources = Vec::new();
        for source in &self.sources {
            let (text, color) = match source.loading {
                Loading::Waiting => (format!("{spinner} {}", source.label), p.overlay1),
                Loading::Failed => (format!("✗ {} did not answer", source.label), p.red),
                Loading::Done => continue,
            };
            sources.push(Span::raw(if sources.is_empty() { " " } else { "  " }));
            sources.push(Span::styled(text, color));
        }
        if !sources.is_empty() {
            sources.push(Span::raw(" "));
        }
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" {} ", one_line(&self.title)),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .title_bottom(Line::from(sources))
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let [bar, rule, body, note] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(below),
        ])
        .areas(inner);
        for (line, y) in self.note.iter().zip(note.y + 1..note.bottom()) {
            let row = Rect {
                y,
                height: 1,
                ..note
            };
            frame.render_widget(Line::from(fit(line.spans.clone(), row.width as usize)), row);
        }

        // The search bar: the prompt and the query, and how many match of how many.
        let total: usize = self.groups.iter().map(Vec::len).sum();
        let mut count = format!("{}/{total}", self.matches.len());
        if self.loading() {
            count = format!("{spinner} {count}");
        }
        let room = (bar.width as usize).saturating_sub(width(&count) + 3);
        let query = fit(vec![Span::styled(self.query.clone(), p.text)], room);
        let typed = query.iter().map(|span| width(&span.content)).sum::<usize>();
        let mut line = vec![Span::styled("❯ ", Style::new().fg(p.pink).bold())];
        line.extend(query);
        frame.render_widget(Line::from(line), bar);
        frame.render_widget(Line::styled(count, p.overlay1).right_aligned(), bar);
        frame.set_cursor_position((bar.x + 2 + typed as u16, bar.y));
        frame.render_widget(
            Line::styled("─".repeat(rule.width as usize), p.surface1),
            rule,
        );

        if self.matches.is_empty() {
            let message = if self.loading() {
                "Loading…"
            } else if total == 0 {
                "Nothing to pick"
            } else {
                "No match"
            };
            frame.render_widget(Line::styled(message, p.overlay1), body);
            return;
        }
        let label_width = self
            .groups
            .iter()
            .flatten()
            .map(|item| width(&item.label))
            .max()
            .unwrap_or(0);
        let room = (body.width as usize).saturating_sub(2);
        let plain = Style::new().fg(p.text);
        let faint = Style::new().fg(p.overlay1);
        let marked = Style::new().fg(p.pink).bold().underlined();
        let rows: Vec<ListItem> = self
            .matches
            .iter()
            .map(|found| {
                let item = &self.groups[found.group][found.index];
                let label = one_line(&item.label);
                let length = item.label.chars().count();
                let in_label: Vec<usize> = found
                    .positions
                    .iter()
                    .copied()
                    .filter(|&i| i < length)
                    .collect();
                let in_detail: Vec<usize> = found
                    .positions
                    .iter()
                    .filter(|&&i| i > length)
                    .map(|&i| i - length - 1)
                    .collect();
                let mut spans = mark(&label, &in_label, plain, marked);
                if !item.detail.is_empty() {
                    let gap = label_width.saturating_sub(width(&label)) + 2;
                    spans.push(Span::raw(" ".repeat(gap)));
                    spans.extend(mark(&one_line(&item.detail), &in_detail, faint, marked));
                }
                ListItem::new(Line::from(fit(spans, room)))
            })
            .collect();
        self.list.select(Some(self.selected));
        let list = List::new(rows)
            .highlight_symbol(Line::from(Span::styled("▌ ", p.lavender)))
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_style(Style::new().bg(p.surface0));
        frame.render_stateful_widget(list, body, &mut self.list);

        let offset = self.list.offset();
        for (row, place) in (offset..self.matches.len())
            .enumerate()
            .take(body.height as usize)
        {
            let y = body.y + row as u16;
            hits.push((
                Rect {
                    y,
                    height: 1,
                    ..body
                },
                place,
            ));
        }
    }
}

/// Where every term of the query matches `text`, and how well, added up. No terms match
/// everything.
fn matches_all(terms: &[Vec<char>], text: &[char], case: bool) -> Option<(i64, Vec<usize>)> {
    let mut score = 0;
    let mut positions = Vec::new();
    for term in terms {
        let (term_score, term_positions) = fuzzy(term, text, case)?;
        score += term_score;
        positions.extend(term_positions);
    }
    positions.sort_unstable();
    positions.dedup();
    Some((score, positions))
}

/// Where `term` matches `text` as a subsequence, and how well, in the way of fzf's first
/// algorithm: the match ends where a scan forward first completes it, and starts where a
/// scan back from there does, so that it is as short as it can be with that end. Matches
/// that run on, or start a word, score more; gaps score less.
fn fuzzy(term: &[char], text: &[char], case: bool) -> Option<(i64, Vec<usize>)> {
    let same = |a: char, b: char| {
        if case {
            a == b
        } else {
            a.to_lowercase().eq(b.to_lowercase())
        }
    };
    let mut wanted = 0;
    let mut end = None;
    for (i, &c) in text.iter().enumerate() {
        if same(c, term[wanted]) {
            wanted += 1;
            if wanted == term.len() {
                end = Some(i);
                break;
            }
        }
    }
    let end = end?;
    let mut wanted = term.len();
    let mut start = end;
    for i in (0..=end).rev() {
        if same(text[i], term[wanted - 1]) {
            wanted -= 1;
            if wanted == 0 {
                start = i;
                break;
            }
        }
    }
    let mut positions = Vec::with_capacity(term.len());
    for (i, &c) in text.iter().enumerate().take(end + 1).skip(start) {
        if positions.len() < term.len() && same(c, term[positions.len()]) {
            positions.push(i);
        }
    }
    let mut score = 0;
    for (k, &i) in positions.iter().enumerate() {
        score += 16;
        if i == 0 || matches!(text[i - 1], ' ' | '-' | '_' | '/' | '.' | ':') {
            score += 8;
        }
        if k > 0 {
            let gap = (i - positions[k - 1] - 1) as i64;
            score += if gap == 0 { 8 } else { -3 - gap };
        }
    }
    Some((score, positions))
}

/// `text` as spans, with the characters at `positions` in `marked` and the rest in `base`.
fn mark(text: &str, positions: &[usize], base: Style, marked: Style) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_marked = false;
    for (i, c) in text.chars().enumerate() {
        let is_marked = positions.binary_search(&i).is_ok();
        if is_marked != run_marked && !run.is_empty() {
            let style = if run_marked { marked } else { base };
            spans.push(Span::styled(std::mem::take(&mut run), style));
        }
        run_marked = is_marked;
        run.push(c);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, if run_marked { marked } else { base }));
    }
    spans
}

/// `text` on one line.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::config::Theme;
    use crate::plugins::Load;

    fn item(label: &str, detail: &str) -> Item {
        Item {
            label: label.into(),
            detail: detail.into(),
            value: Value::from(format!("{label} {detail}")),
        }
    }

    /// A picker with local workspaces, loading two machines' with tags 7 and 8.
    fn picker() -> Picker {
        let load = |label: &str| Load {
            label: label.into(),
            action: "workspaces".into(),
            value: Value::Null,
        };
        let pick = Pick {
            title: "Workspace for #101".into(),
            action: "create".into(),
            items: vec![item("ground", "local"), item("rocket", "local")],
            load: vec![load("lab"), load("farm")],
        };
        let purpose = Purpose::Plugin {
            plugin: 0,
            numbers: vec![101],
            action: pick.action.clone(),
        };
        Picker::new(purpose, pick, &[7, 8])
    }

    fn press(picker: &mut Picker, code: KeyCode) -> Outcome {
        picker.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn typed(picker: &mut Picker, text: &str) {
        for c in text.chars() {
            press(picker, KeyCode::Char(c));
        }
    }

    fn labels(picker: &Picker) -> Vec<String> {
        picker
            .matches
            .iter()
            .map(|found| {
                let item = &picker.groups[found.group][found.index];
                format!("{} {}", item.label, item.detail)
            })
            .collect()
    }

    #[test]
    fn a_fuzzy_match_prefers_runs_and_word_starts() {
        let text = |s: &str| s.chars().collect::<Vec<_>>();
        let (_, positions) = fuzzy(&text("roc"), &text("ground rocket"), false).unwrap();
        assert_eq!(positions, [7, 8, 9]);
        let run = fuzzy(&text("roc"), &text("rocket"), false).unwrap().0;
        let spread = fuzzy(&text("roc"), &text("r-o-c"), false).unwrap().0;
        assert!(run > spread);
        assert!(fuzzy(&text("cor"), &text("rocket"), false).is_none());
        assert!(
            fuzzy(&text("Roc"), &text("rocket"), true).is_none(),
            "smart case"
        );
    }

    #[test]
    fn typing_filters_best_first_and_moves_to_the_best() {
        let mut picker = picker();
        assert_eq!(labels(&picker), ["ground local", "rocket local"]);
        press(&mut picker, KeyCode::Down);
        typed(&mut picker, "re");
        assert_eq!(labels(&picker), ["rocket local"], "ground local has no e");
        assert_eq!(picker.selected, 0, "a new query goes to the best match");
        press(&mut picker, KeyCode::Backspace);
        assert_eq!(
            labels(&picker),
            ["rocket local", "ground local"],
            "r starts rocket"
        );
        typed(&mut picker, "e");
        typed(&mut picker, " lab");
        assert!(labels(&picker).is_empty(), "lab has not loaded");
        press(&mut picker, KeyCode::Backspace);
        press(&mut picker, KeyCode::Backspace);
        press(&mut picker, KeyCode::Backspace);
        press(&mut picker, KeyCode::Backspace);
        assert_eq!(picker.query, "re");
        let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        picker.key(ctrl_u);
        assert_eq!(labels(&picker).len(), 2);
        assert_eq!(press(&mut picker, KeyCode::Esc), Outcome::Cancel);
    }

    #[test]
    fn loaded_items_join_in_source_order_and_the_selection_stays() {
        let mut picker = picker();
        press(&mut picker, KeyCode::Down);
        assert!(picker.loaded(8, None), "farm failed");
        assert!(picker.loaded(7, Some(vec![item("rocket", "lab")])));
        assert!(!picker.loaded(99, None), "not this picker's");
        assert_eq!(
            labels(&picker),
            ["ground local", "rocket local", "rocket lab"]
        );
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Outcome::Pick(Value::from("rocket local")),
            "still on the item it was on"
        );
        assert_eq!(picker.sources[1].loading, Loading::Failed);
        assert!(!picker.loading());
    }

    #[test]
    fn the_popup_has_the_bar_on_top_and_the_loading_sources_below() {
        let mut picker = picker();
        typed(&mut picker, "r");
        picker.loaded(8, None);
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        let p = Palette::new(Theme::Dark, true);
        terminal
            .draw(|frame| {
                let area = frame.area();
                picker.render(frame, area, &p, "⠋", &mut Vec::new());
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let lines: Vec<String> = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_owned())
                    .collect()
            })
            .collect();
        let text = lines.join("\n");
        assert!(
            lines[2].contains("❯ r") && lines[2].contains("⠋ 2/2"),
            "{text}"
        );
        assert!(lines[3].contains("────"), "{text}");
        assert!(lines[4].contains("▌ rocket"), "r starts rocket: {text}");
        assert!(lines[5].contains("ground"), "{text}");
        assert!(text.contains("⠋ lab"), "{text}");
        assert!(text.contains("✗ farm did not answer"), "{text}");
    }
}
