//! Ctrl+F searches GitHub independently of the current view. The results stay
//! under the conversation so Esc can return to the same selection.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};
use unicode_segmentation::UnicodeSegmentation;

use super::bars::{Hint, centered};
use super::text::{fit, truncate, width};
use super::{App, Hit, Palette};
use crate::github::{self, search};
use crate::model::{Found, FoundItem, State};

pub(super) enum Query {
    Titles(String, Option<String>),
    Number(u64),
}

pub(super) enum Reply {
    Titles(search::Page),
    Number(Option<Box<Found>>),
}

type Answer = Result<Reply, String>;
pub(super) type Lookups = Sender<(Query, Sender<Answer>)>;

// A long search must not hold up the worker that refreshes the lists and writes
// to GitHub. Only the latest waiting request still has a reader.
fn start(repo: String) -> Lookups {
    let (send, requests) = mpsc::channel::<(Query, Sender<Answer>)>();
    std::thread::spawn(move || {
        while let Ok(first) = requests.recv() {
            let (query, reply) = requests.try_iter().last().unwrap_or(first);
            let result = match query {
                Query::Titles(text, after) => {
                    search::titles(&repo, &text, after.as_deref()).map(Reply::Titles)
                }
                Query::Number(n) => {
                    github::fetch_found(&repo, n).map(|found| Reply::Number(found.map(Box::new)))
                }
            };
            let _ = reply.send(result.map_err(|e| format!("{e:#}")));
        }
    });
    send
}

#[derive(Default)]
pub(super) struct Search {
    query: String,
    results: search::Page,
    seen: HashSet<u64>,
    selected: usize,
    // A number lookup already read the full item.
    found: Option<Box<Found>>,
    pending: Option<Receiver<Answer>>,
    error: Option<String>,
    empty: bool,
}

impl Search {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn edited(&mut self) {
        // Dropping the receiver also discards a late answer to the old query.
        *self = Self {
            query: std::mem::take(&mut self.query),
            ..Self::default()
        };
    }

    pub fn paste(&mut self, text: &str) {
        self.query.push_str(&text.replace(char::is_control, " "));
        self.edited();
    }

    fn len(&self) -> usize {
        self.results.items.len() + usize::from(self.results.next.is_some())
    }

    pub fn move_by(&mut self, by: isize) {
        if self.len() > 0 && !self.busy() {
            self.selected = self.selected.saturating_add_signed(by).min(self.len() - 1);
            self.error = None;
        }
    }

    fn request(&self) -> Result<Query, &'static str> {
        if let Some(number) = self.selected_number() {
            return Ok(Query::Number(number));
        }
        let text = self.query.trim();
        let digits = text.strip_prefix('#').unwrap_or(text);
        if digits.bytes().all(|c| c.is_ascii_digit()) {
            return digits
                .parse::<u64>()
                .ok()
                .filter(|&n| n > 0 && n <= i32::MAX as u64)
                .map(Query::Number)
                .ok_or("Enter a positive issue or pull request number.");
        }
        if text.chars().count() > 256 {
            return Err("Use at most 256 characters from the title.");
        }
        Ok(Query::Titles(text.to_owned(), self.results.next.clone()))
    }

    fn answered(&mut self, answer: Answer) -> Option<Found> {
        self.pending = None;
        match answer {
            Err(why) => self.error = Some(why),
            Ok(Reply::Titles(page)) => {
                self.results.items.extend(
                    page.items
                        .into_iter()
                        .filter(|r| self.seen.insert(r.number)),
                );
                self.results.next = page.next;
                self.results.total = page.total;
                self.empty = self.len() == 0;
                self.selected = self.selected.min(self.len().saturating_sub(1));
            }
            Ok(Reply::Number(None)) if self.selected_number().is_some() => {
                self.error = Some("This item is no longer available.".into());
            }
            Ok(Reply::Number(None)) => self.empty = true,
            Ok(Reply::Number(Some(found))) if self.selected_number().is_some() => {
                return Some(*found);
            }
            Ok(Reply::Number(Some(found))) => {
                let (number, title, pull) = match &found.item {
                    FoundItem::Pr(pr) => (pr.number, &pr.title, true),
                    FoundItem::Issue(issue) => (issue.number, &issue.title, false),
                };
                self.results.items.push(search::Hit {
                    number,
                    title: title.clone(),
                    pull,
                    state: found.state,
                });
                self.results.total = 1;
                self.found = Some(found);
            }
        }
        None
    }
}

impl App {
    pub(super) fn repo_search_key(&mut self, key: KeyEvent) {
        let Some(search) = &mut self.repo_search else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.repo_search = None,
            KeyCode::Enter => self.submit_search(),
            KeyCode::Down => search.move_by(1),
            KeyCode::Up => search.move_by(-1),
            KeyCode::PageDown => search.move_by(10),
            KeyCode::PageUp => search.move_by(-10),
            KeyCode::Home => search.move_by(isize::MIN),
            KeyCode::End => search.move_by(isize::MAX),
            KeyCode::Backspace => {
                search.query.pop();
                search.edited();
            }
            KeyCode::Char('u') if ctrl => *search = Search::default(),
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                search.query.push(c);
                search.edited();
            }
            _ => {}
        }
    }

    pub(super) fn pick_result(&mut self, index: usize) {
        if let Some(search) = &mut self.repo_search
            && !search.busy()
            && index < search.len()
        {
            search.selected = index;
            self.submit_search();
        }
    }

    fn submit_search(&mut self) {
        let Some(search) = &mut self.repo_search else {
            return;
        };
        if search.busy() || search.query.trim().is_empty() {
            return;
        }
        if let Some(found) = search.found.as_deref().cloned() {
            self.show_found(found);
            return;
        }
        let query = match search.request() {
            Ok(query) => query,
            Err(why) => {
                search.error = Some(why.into());
                return;
            }
        };
        search.error = None;
        search.empty = false;
        let (send, receive) = mpsc::channel();
        if self.live && self.lookups.is_none() {
            self.lookups = Some(start(self.repo.clone()));
        }
        if let Some(worker) = &self.lookups {
            let _ = worker.send((query, send));
        }
        search.pending = Some(receive);
    }

    pub(super) fn take_lookup(&mut self) {
        let Some(search) = &mut self.repo_search else {
            return;
        };
        let Some(pending) = &search.pending else {
            return;
        };
        let answer = match pending.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.lookups = None;
                Err("Search stopped. Press Enter to retry.".into())
            }
        };
        if let Some(found) = search.answered(answer) {
            self.show_found(found);
        }
    }
}

impl Search {
    fn selected_number(&self) -> Option<u64> {
        self.results.items.get(self.selected).map(|hit| hit.number)
    }

    pub fn hints(&self) -> Vec<Hint<'static>> {
        let mut hints = Vec::new();
        if !self.busy() {
            let enter = if self.error.is_some() {
                "retry"
            } else if self.selected_number().is_some() {
                "open"
            } else if self.results.next.is_some() {
                "load more"
            } else {
                "search"
            };
            hints.push(("enter", enter, None));
            if self.len() > 0 {
                hints.push(("↑/↓", "move", None));
            }
            if self.results.next.is_some() {
                hints.push(("end", "more results", None));
            }
        }
        hints.push(("ctrl+u", "clear", None));
        hints
    }

    fn visible_query(&self, room: usize) -> String {
        if width(&self.query) <= room {
            return self.query.clone();
        }
        let mut left = room.saturating_sub(1);
        let mut start = self.query.len();
        for (i, grapheme) in self.query.grapheme_indices(true).rev() {
            let Some(rest) = left.checked_sub(width(grapheme)) else {
                break;
            };
            start = i;
            left = rest;
        }
        format!("…{}", &self.query[start..])
    }

    pub fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        repo: &str,
        p: &Palette,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let at = centered(
            area,
            92.min(area.width.saturating_sub(4)),
            20.min(area.height.saturating_sub(2)),
        );
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(p.lavender)
            .title(Line::styled(
                format!(
                    " Search {} ",
                    truncate(repo, at.width.saturating_sub(16) as usize)
                ),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(Clear, at);
        frame.render_widget(block, at);
        if inner.width < 4 || inner.height < 3 {
            return;
        }
        let [bar, rule, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let count = self.results.items.len();
        let total = self.results.total;
        let summary = if total > count {
            format!("{count} of {total}")
        } else if count > 0 {
            format!("{count} found")
        } else {
            String::new()
        };
        let room = (bar.width as usize).saturating_sub(summary.len() + 4);
        let shown = self.visible_query(room);
        let cursor = bar.x + 2 + width(&shown) as u16;
        frame.render_widget(
            Line::from(vec![
                Span::styled("❯ ", Style::new().fg(p.pink).bold()),
                Span::styled(shown, p.text),
            ]),
            bar,
        );
        frame.render_widget(Line::styled(summary, p.overlay1).right_aligned(), bar);
        frame.set_cursor_position((cursor, bar.y));
        frame.render_widget(
            Line::styled("─".repeat(rule.width as usize), p.surface1),
            rule,
        );
        if self.busy() {
            let text = if self.selected_number().is_some() {
                "Opening conversation…"
            } else {
                "Searching GitHub…"
            };
            frame.render_widget(Line::styled(text, p.yellow), foot);
        } else if let Some(error) = &self.error {
            let error = error.replace(char::is_control, " ");
            frame.render_widget(
                Line::styled(truncate(&error, foot.width as usize), p.red),
                foot,
            );
        }
        if self.len() == 0 {
            let message = if self.empty {
                "No matches. Try other words or a number."
            } else {
                "Enter words from a title or a number like #123."
            };
            frame.render_widget(
                Paragraph::new(message)
                    .style(p.subtext0)
                    .wrap(Wrap { trim: true }),
                body,
            );
            return;
        }

        let height = body.height as usize;
        let first = self
            .selected
            .saturating_sub(height / 2)
            .min(self.len().saturating_sub(height));
        let digits = self
            .results
            .items
            .iter()
            .map(|r| r.number)
            .max()
            .unwrap_or(0)
            .to_string()
            .len();
        for (y, index) in (body.y..body.bottom()).zip(first..self.len()) {
            let at = Rect {
                y,
                height: 1,
                ..body
            };
            let selected = index == self.selected;
            let mut spans = vec![Span::styled(if selected { "▌ " } else { "  " }, p.lavender)];
            if let Some(hit) = self.results.items.get(index) {
                let kind = if hit.pull { "PR" } else { "Issue" };
                let (state, color) = match hit.state {
                    State::Open => ("Open", p.green),
                    State::Merged => ("Merged", p.mauve),
                    State::Closed if hit.pull => ("Closed", p.red),
                    _ => ("Closed", p.mauve),
                };
                spans.extend([
                    Span::styled(format!("#{:<digits$}  ", hit.number), p.subtext0),
                    Span::styled(format!("{kind:<7}"), p.subtext1),
                    Span::styled(format!("{state:<8}"), Style::new().fg(color).bold()),
                    Span::styled(hit.title.replace(char::is_control, " "), p.text),
                ]);
            } else {
                spans.push(Span::styled("More results…", p.lavender));
            }
            let mut line = Line::from(fit(spans, at.width as usize));
            if selected {
                line = line.style(Style::new().bg(p.surface0));
            }
            frame.render_widget(line, at);
            hits.push((at, Hit::SearchResult(index)));
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::Event;

    use super::*;
    use crate::config::Config;

    const REPO: &str = "acme/rocket";

    fn app() -> (App, Receiver<(Query, Sender<Answer>)>) {
        let path = std::env::temp_dir().join(format!("gh-tui-search-{}.json", std::process::id()));
        let mut app = App::new(REPO.into(), &Config::default(), path).unwrap();
        app.set_headless("2026-12-08T09:00:00Z".parse().unwrap());
        let (send, receive) = mpsc::channel();
        app.lookups = Some(send);
        app.handle(&Event::Key(KeyEvent::new(
            KeyCode::Char('f'),
            KeyModifiers::CONTROL,
        )));
        (app, receive)
    }

    fn key(app: &mut App, code: KeyCode) {
        app.handle(&Event::Key(code.into()));
    }

    fn screen(app: &mut App) -> String {
        app.take_events();
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        terminal.draw(|frame| app.render(frame)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    fn page(numbers: &[u64], next: Option<&str>) -> Answer {
        Ok(Reply::Titles(search::Page {
            items: numbers
                .iter()
                .map(|&number| search::Hit {
                    number,
                    pull: number != 88,
                    state: if number == 104 {
                        State::Merged
                    } else {
                        State::Closed
                    },
                    title: format!("Star tracker {number}"),
                })
                .collect(),
            total: 3,
            next: next.map(str::to_owned),
        }))
    }

    #[test]
    fn search_pages_keep_the_selection_across_errors_and_open_an_unlisted_pull_request() {
        let (mut app, requests) = app();
        app.handle(&Event::Paste("star tracker".into()));
        key(&mut app, KeyCode::Enter);
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Titles(text, None) if text == "star tracker"));
        reply.send(page(&[88, 102], Some("more"))).unwrap();
        let first = screen(&mut app);
        assert!(first.contains("2 of 3"));
        assert!(first.contains("#88   Issue  Closed"));
        assert!(first.contains("#102  PR     Closed"));

        key(&mut app, KeyCode::End);
        key(&mut app, KeyCode::Enter);
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Titles(_, Some(after)) if after == "more"));
        reply.send(Err("gh: rate limited".into())).unwrap();
        let error = screen(&mut app);
        assert!(error.contains("rate limited") && error.contains("Star tracker 88"));
        key(&mut app, KeyCode::Enter);
        requests
            .try_recv()
            .unwrap()
            .1
            .send(page(&[102, 104], None))
            .unwrap();
        let results = screen(&mut app);
        assert_eq!(results.matches("Star tracker 102").count(), 1);
        assert!(results.contains("▌ #104  PR     Merged"));
        key(&mut app, KeyCode::Enter);
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Number(104)));
        assert!(screen(&mut app).contains("Opening conversation"));
        let mut snapshot = github::parse(
            REPO,
            include_str!("../../tests/fixtures/rocket.json"),
            app.now(),
        )
        .unwrap();
        let pr = snapshot
            .prs
            .remove(snapshot.prs.iter().position(|pr| pr.number == 104).unwrap());
        let conversation = github::parse_conversation(
            REPO,
            104,
            include_str!("../../tests/fixtures/pull-104.json"),
        )
        .unwrap();
        app.show_conversation(104, conversation);
        reply
            .send(Ok(Reply::Number(Some(Box::new(Found {
                viewer: snapshot.viewer,
                fetched_at: app.now(),
                state: State::Merged,
                item: FoundItem::Pr(pr),
            })))))
            .unwrap();
        let opened = screen(&mut app);
        assert!(opened.contains("Pull request #104") && opened.contains("esc back to results"));
        assert!(opened.contains("The star tracker decodes"));
        assert!(opened.contains("Merged") && !opened.contains("no longer open"));
        for c in ['n', 'e', 'u'] {
            key(&mut app, KeyCode::Char(c));
        }
        key(&mut app, KeyCode::Esc);
        assert_eq!(screen(&mut app), results);
        assert!(!app.records_path.exists());
        key(&mut app, KeyCode::Esc);
        assert!(!app.quit_requested() && !screen(&mut app).contains("Star tracker 104"));
    }

    #[test]
    fn a_missing_result_or_failed_lookup_leaves_the_search_usable() {
        let (mut app, requests) = app();
        app.handle(&Event::Paste("tracker".into()));
        key(&mut app, KeyCode::Enter);
        let (_, reply) = requests.try_recv().unwrap();
        reply.send(page(&[88, 102, 104], None)).unwrap();
        let _ = screen(&mut app);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Number(102)));
        reply.send(Ok(Reply::Number(None))).unwrap();
        assert!(screen(&mut app).contains("no longer available"));
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Enter);
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Number(88)));
        drop(reply);
        assert!(screen(&mut app).contains("Search stopped"));
        key(&mut app, KeyCode::Esc);
        assert!(!screen(&mut app).contains("Search stopped"));
    }

    #[test]
    fn long_queries_keep_the_end_visible_and_bad_numbers_do_not_reach_github() {
        let (mut app, requests) = app();
        app.handle(&Event::Paste(format!("{}flight", "x".repeat(120))));
        assert!(screen(&mut app).contains("flight"));
        app.handle(&Event::Key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        )));
        app.handle(&Event::Paste("#9999999999999999999999".into()));
        key(&mut app, KeyCode::Enter);
        assert!(screen(&mut app).contains("positive"));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn numbers_bypass_the_title_index_and_an_edited_search_ignores_old_answers() {
        let (mut app, requests) = app();
        key(&mut app, KeyCode::Enter);
        assert!(requests.try_recv().is_err());
        app.handle(&Event::Paste("88".into()));
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        let (query, stale) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Number(88)));
        assert!(requests.try_recv().is_err());
        app.handle(&Event::Key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        )));
        app.handle(&Event::Paste("#88".into()));
        key(&mut app, KeyCode::Enter);
        assert!(stale.send(Err("late".into())).is_err());
        let (query, reply) = requests.try_recv().unwrap();
        assert!(matches!(query, Query::Number(88)));
        reply.send(Ok(Reply::Number(None))).unwrap();
        assert!(screen(&mut app).contains("No matches"));
        key(&mut app, KeyCode::Enter);
        let (_, reply) = requests.try_recv().unwrap();
        let issues = github::parse_issues(
            REPO,
            include_str!("../../tests/fixtures/issues.json"),
            app.now(),
        )
        .unwrap();
        let issue = issues.issues.into_iter().find(|i| i.number == 88).unwrap();
        reply
            .send(Ok(Reply::Number(Some(Box::new(Found {
                viewer: issues.viewer,
                fetched_at: app.now(),
                state: State::NotPlanned,
                item: FoundItem::Issue(issue),
            })))))
            .unwrap();
        assert!(screen(&mut app).contains("#88  Issue  Closed"));
        let thread =
            github::parse_thread(REPO, 88, include_str!("../../tests/fixtures/issue-88.json"))
                .unwrap();
        app.show_thread(88, thread);
        key(&mut app, KeyCode::Enter);
        let opened = screen(&mut app);
        assert!(opened.contains("Issue #88") && opened.contains("Closed as not planned"));
        assert!(opened.contains("After about 20 minutes"));
        assert!(requests.try_recv().is_err());
    }
}
