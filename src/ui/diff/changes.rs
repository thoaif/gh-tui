//! The two ranges and the individual commits, newest first.

use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear};

use super::{
    Action, App, Command, Files, Range, Request, Tab, Worker,
    render::{commits, stats},
};
use crate::ui::{
    Hit, ago, centered,
    text::{truncate, width},
};

impl Files {
    fn choice(&self) -> usize {
        match &self.range {
            Range::All => 0,
            Range::Since => 1,
            Range::Commit(diff) => self
                .info
                .commits
                .iter()
                .rev()
                .position(|c| c.oid == diff.head)
                .map_or(0, |i| i + 2),
        }
    }

    fn reason(&self) -> Option<&str> {
        match &self.info.review {
            None => Some("No review yet"),
            Some(review) if review.oid.is_empty() => Some("Reviewed commit no longer available"),
            _ => self
                .since
                .as_ref()
                .and_then(|result| result.as_ref().err())
                .map(String::as_str),
        }
    }
}

impl Tab {
    pub(super) fn choose(&mut self, command: Command, worker: Option<&Worker>) {
        let Some(data) = &mut self.data else { return };
        match command {
            Command::Changes if self.pending.is_none() => {
                self.picking = Some(data.choice());
                if data.since.is_none()
                    && data.reason().is_none()
                    && let (Some(review), Some(worker)) = (&data.info.review, worker)
                {
                    self.pending = Some(
                        worker.send(Request::Since(review.oid.clone(), data.info.head.clone())),
                    );
                }
            }
            Command::Pick(index) => {
                match index {
                    0 => data.range = Range::All,
                    1 if data.reason().is_some() => return,
                    1 => data.range = Range::Since,
                    i => {
                        let Some(commit) = data.info.commits.iter().rev().nth(i - 2) else {
                            return;
                        };
                        if let Some(worker) = worker {
                            self.choosing_commit = true;
                            self.pending = Some(worker.send(Request::Commit(commit.oid.clone())));
                        }
                        self.picking = None;
                        return;
                    }
                }
                self.picking = None;
                self.reset(None);
            }
            _ => {}
        }
    }
}

impl App {
    pub(in crate::ui) fn changes_key(&mut self, key: KeyCode) -> bool {
        let Some(tab) = self.page.as_mut().and_then(|p| p.diff_mut()) else {
            return false;
        };
        let (Some(index), Some(data)) = (tab.picking, &tab.data) else {
            return false;
        };
        let last = data.info.commits.len() + 1;
        match key {
            KeyCode::Esc | KeyCode::Char('q' | 'd') => tab.picking = None,
            KeyCode::Up | KeyCode::Char('k') => tab.picking = Some(index.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => tab.picking = Some((index + 1).min(last)),
            KeyCode::Home | KeyCode::Char('g') => tab.picking = Some(0),
            KeyCode::End | KeyCode::Char('G') => tab.picking = Some(last),
            KeyCode::Enter => self.diff_command(Command::Pick(index)),
            _ => {}
        }
        true
    }

    pub(in crate::ui) fn changes_popup(&mut self, frame: &mut Frame, area: Rect) {
        let Some(tab) = self.page.as_ref().and_then(|p| p.diff()) else {
            return;
        };
        let (Some(index), Some(data)) = (tab.picking, &tab.data) else {
            return;
        };
        let p = self.palette;
        let height =
            (data.info.commits.len() + 10).min(area.height.saturating_sub(4) as usize) as u16;
        let at = centered(area, 76, height);
        self.hits.push((area, Hit::Nothing));
        frame.render_widget(Clear, at);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                " Which changes ",
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 1));
        frame.render_widget(block, at);
        let w = inner.width as usize;
        let mut lines = Vec::new();
        let choice = data.choice();
        let now = self.now();
        let summary =
            |diff: &crate::model::Diff| format!("{}   {}", commits(diff.commits), stats(diff));
        let since = match (&data.since, data.reason()) {
            (_, Some(why)) => format!("Off · {why}"),
            (Some(Ok(diff)), _) => summary(diff),
            _ => "Reading comparison…".into(),
        };
        for (i, (name, stat)) in [
            ("All commits", summary(&data.all)),
            ("Since your review", since),
        ]
        .into_iter()
        .enumerate()
        {
            let shown = if i == choice { "   shown now" } else { "" };
            lines.push((Some(i), format!("{name:<20}{stat}{shown}")));
        }
        lines.push((None, String::new()));
        lines.push((None, "One commit".to_owned()));
        for (i, c) in data.info.commits.iter().rev().enumerate() {
            if let Some(review) = &data.info.review
                && review.oid == c.oid
            {
                let author = if review.author == data.info.viewer {
                    "you"
                } else {
                    &review.author
                };
                let action = if review.state == crate::model::ReviewState::ChangesRequested {
                    "asked for changes"
                } else {
                    review.state.words()
                };
                lines.push((
                    None,
                    format!("▲ {author} {action} here, {} ago", ago(review.at, now)),
                ));
            }
            lines.push((Some(i + 2), String::new()));
        }
        let selected = lines
            .iter()
            .position(|(i, _)| *i == Some(index))
            .unwrap_or(0);
        let first = selected
            .saturating_sub(inner.height as usize / 2)
            .min(lines.len().saturating_sub(inner.height as usize));
        for (y, (i, line)) in (inner.y..inner.bottom()).zip(lines.into_iter().skip(first)) {
            let row = Rect {
                y,
                height: 1,
                ..inner
            };
            let line = if let Some(i @ 2..) = i {
                let c = &data.info.commits[data.info.commits.len() + 1 - i];
                let right = format!("  {}   {}", c.author, ago(c.at, now));
                let label = format!("{:.7}  {}", c.oid, c.headline);
                let room = w.saturating_sub(width(&right) + 3);
                let start = truncate(&label, room);
                let pad = " ".repeat(room.saturating_sub(width(&start)));
                format!("{start}{pad}{right}")
            } else {
                line
            };
            let on = i == Some(index);
            let style = if on {
                Style::new().fg(p.lavender).bg(p.surface0).bold()
            } else if i.is_none() || (i == Some(1) && data.reason().is_some()) {
                Style::new().fg(p.overlay1)
            } else {
                Style::new().fg(p.text)
            };
            let mark = if on { "▌ " } else { "  " };
            frame.render_widget(
                Line::styled(truncate(&format!("{mark}{line}"), w), style),
                row,
            );
            if let Some(i) = i {
                self.hits
                    .push((row, Hit::Act(Action::Diff(Command::Pick(i)))));
            }
        }
    }
}
