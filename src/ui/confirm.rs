//! The popup that asks before gh-tui makes a change on GitHub.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::centered;
use super::text::{fit, truncate, wrap_ranges};
use super::theme::Palette;
use crate::records::Todo;

/// A part of the popup a click acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Yes,
    No,
}

/// What the app should do after a key in the popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Continue,
    Yes,
    No,
}

pub(super) enum Confirm {
    Assign {
        number: u64,
        issue: bool,
    },
    Issue {
        id: u64,
        expected: Todo,
        title: String,
        body: String,
        scroll: usize,
    },
}

impl Confirm {
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Assign { .. } => "assign",
            Self::Issue { .. } => "create",
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => return Outcome::Yes,
            KeyCode::Char('n' | 'q') | KeyCode::Esc => return Outcome::No,
            _ => {}
        }
        if let Self::Issue { scroll, .. } = self {
            *scroll = match key.code {
                KeyCode::Down | KeyCode::Char('j') => scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => scroll.saturating_sub(1),
                KeyCode::Home => 0,
                KeyCode::End => usize::MAX,
                _ => *scroll,
            };
        }
        Outcome::Continue
    }

    /// Draws the popup in the middle of `area`, returns where, and adds what clicks on it
    /// do to `hits`. `title` and `assignees` are those of what it asks about.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        p: &Palette,
        title: &str,
        assignees: &[String],
        viewer: &str,
        repo: &str,
        hits: &mut Vec<(Rect, Hit)>,
    ) -> Rect {
        let (heading, width, height) = match self {
            Self::Assign { number, .. } => (format!(" Assign #{number} "), 60, 9),
            Self::Issue { id, .. } => (format!(" Create issue from T{id} "), 76, 20),
        };
        let at = centered(area, width.min(area.width.saturating_sub(4)), height);
        frame.render_widget(Clear, at);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(heading, Style::new().fg(p.text).bold()))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        let actions = match self {
            Self::Issue {
                title,
                body,
                scroll,
                ..
            } => issue(frame, inner, p, repo, title, body, scroll),
            Self::Assign { number, .. } => {
                assignment(frame, inner, p, *number, title, assignees, viewer)
            }
        };
        let keys = [("y", self.verb(), Hit::Yes), ("n", "cancel", Hit::No)];
        let width: u16 = keys
            .iter()
            .map(|(k, l, _)| (k.len() + 1 + l.len() + 3) as u16)
            .sum::<u16>()
            - 3;
        let mut x = actions.right().saturating_sub(width).max(actions.x);
        for (key, name, hit) in keys {
            let line = Line::from(vec![
                Span::styled(key, Style::new().fg(p.lavender).bold()),
                Span::styled(format!(" {name}"), p.overlay1),
            ]);
            let cell = Rect {
                x,
                width: line.width() as u16,
                ..actions
            }
            .intersection(actions);
            frame.render_widget(line, cell);
            hits.push((cell, hit));
            x = cell.right() + 3;
        }
        at
    }
}

fn assignment(
    frame: &mut Frame,
    inner: Rect,
    p: &Palette,
    number: u64,
    title: &str,
    assignees: &[String],
    viewer: &str,
) -> Rect {
    let [_, question, title_area, _, now, _, actions] =
        Layout::vertical([Constraint::Length(1); 7]).areas(inner);
    let room = inner.width as usize;

    let bold = Style::new().fg(p.text).bold();
    let spans = vec![
        Span::styled("Assign ", p.text),
        Span::styled(viewer.to_owned(), Style::new().fg(p.lavender).bold()),
        Span::styled(" to ", p.text),
        Span::styled(format!("#{number}"), bold),
        Span::styled(" on GitHub?", p.text),
    ];
    frame.render_widget(Line::from(fit(spans, room)), question);
    frame.render_widget(Line::styled(truncate(title, room), p.subtext0), title_area);
    let assignees = if assignees.is_empty() {
        "nobody".to_owned()
    } else {
        assignees.join(", ")
    };
    let spans = vec![
        Span::styled("Assigned now: ", p.overlay1),
        Span::styled(assignees, p.subtext1),
    ];
    frame.render_widget(Line::from(fit(spans, room)), now);

    actions
}

fn issue(
    frame: &mut Frame,
    inner: Rect,
    p: &Palette,
    repo: &str,
    title: &str,
    body: &str,
    scroll: &mut usize,
) -> Rect {
    let [preview, hint, actions] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let question = format!("Share on GitHub in {repo}?");
    let mut lines = Vec::new();
    for (text, style) in [
        (question.as_str(), Style::new().fg(p.lavender)),
        (title, Style::new().fg(p.text).bold()),
        (body, Style::new().fg(p.subtext1)),
    ] {
        if !lines.is_empty() {
            lines.push(("", Style::default()));
        }
        for range in wrap_ranges(text, preview.width as usize) {
            lines.push((&text[range], style));
        }
    }
    let height = preview.height as usize;
    let last = lines.len().saturating_sub(height);
    *scroll = (*scroll).min(last);
    if last > 0 {
        let progress = format!(
            "↑/↓ scroll   {}–{} of {}",
            *scroll + 1,
            *scroll + height,
            lines.len()
        );
        frame.render_widget(Line::styled(progress, p.overlay1), hint);
    }
    for ((line, style), row) in lines.into_iter().skip(*scroll).zip(preview.rows()) {
        frame.render_widget(Line::styled(line, style), row);
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Theme;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;

    #[test]
    fn the_question_shows_what_will_be_shared_and_scrolls_to_the_last_line() {
        let mut confirm = Confirm::Issue {
            id: 3,
            expected: Todo {
                title: "Private title".into(),
                note: "Private note".into(),
                by: "me".into(),
                at: jiff::Timestamp::UNIX_EPOCH,
                done: None,
                issue: None,
            },
            title: "Edited title".into(),
            body: format!("First line\n{}Last line", "more\n".repeat(25)),
            scroll: 0,
        };
        let mut terminal = Terminal::new(TestBackend::new(72, 14)).unwrap();
        let mut draw = |confirm: &mut Confirm| {
            let p = Palette::new(Theme::Dark, true);
            terminal
                .draw(|frame| {
                    confirm.render(
                        frame,
                        frame.area(),
                        &p,
                        "",
                        &[],
                        "me",
                        "acme/rocket",
                        &mut Vec::new(),
                    );
                })
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let text = draw(&mut confirm);
        for shown in [
            "T3",
            "GitHub",
            "acme/rocket",
            "Edited title",
            "First line",
            "scroll",
        ] {
            assert!(text.contains(shown), "{text}");
        }
        assert!(!text.contains("Private"));
        assert!(!text.contains("Last line"));
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(confirm.key(key(KeyCode::End)), Outcome::Continue);
        assert!(draw(&mut confirm).contains("Last line"));
        assert_eq!(confirm.key(key(KeyCode::Home)), Outcome::Continue);
        assert_eq!(draw(&mut confirm), text);
        assert_eq!(confirm.key(key(KeyCode::Esc)), Outcome::No);
        assert_eq!(confirm.key(key(KeyCode::Enter)), Outcome::Yes);
    }
}
