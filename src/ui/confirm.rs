//! The popup that asks before gh-tui assigns the viewer to a pull request or an issue on
//! GitHub.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::centered;
use super::text::{fit, truncate};
use super::theme::Palette;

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

/// An assignment waiting for a yes.
pub(super) struct Confirm {
    pub number: u64,
    /// The number is an issue's.
    pub issue: bool,
}

impl Confirm {
    pub fn key(&self, key: KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => Outcome::Yes,
            KeyCode::Char('n' | 'q') | KeyCode::Esc => Outcome::No,
            _ => Outcome::Continue,
        }
    }

    /// Draws the popup in the middle of `area`, returns where, and adds what clicks on it
    /// do to `hits`. `title` and `assignees` are those of what it asks about.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        frame: &mut Frame,
        area: Rect,
        p: &Palette,
        title: &str,
        assignees: &[String],
        viewer: &str,
        hits: &mut Vec<(Rect, Hit)>,
    ) -> Rect {
        let at = centered(area, 60.min(area.width.saturating_sub(4)), 9);
        frame.render_widget(Clear, at);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" Assign #{} ", self.number),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        let [_, question, title_area, _, now, _, actions] =
            Layout::vertical([Constraint::Length(1); 7]).areas(inner);
        let room = inner.width as usize;

        let bold = Style::new().fg(p.text).bold();
        let spans = vec![
            Span::styled("Assign ", p.text),
            Span::styled(viewer.to_owned(), Style::new().fg(p.lavender).bold()),
            Span::styled(" to ", p.text),
            Span::styled(format!("#{}", self.number), bold),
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

        let keys = [("y", "assign", Hit::Yes), ("n", "cancel", Hit::No)];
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
