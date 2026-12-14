//! The list view: a table of the pull requests that pass the filters.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType};

use super::{App, View, table};
use crate::fields::Item;
use crate::rules::Row;

impl App {
    pub(super) fn list(&mut self, frame: &mut Frame, area: Rect, focus: bool) {
        let p = self.palette;
        let visible: Vec<&Row> = self.rows.iter().filter(|row| self.shown(row)).collect();
        let in_scope = self.rows.iter().filter(|row| self.in_scope(row)).count();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focus { p.lavender } else { p.surface1 }))
            .title(Line::styled(
                " Pull requests ",
                Style::new().fg(p.text).bold(),
            ))
            .title_top(
                Line::styled(format!(" {} of {} ", visible.len(), in_scope), p.overlay1)
                    .right_aligned(),
            );
        let inner = block.inner(area);
        if visible.is_empty() {
            frame.render_widget(block, area);
            let message = if self.filtered() {
                "No pull request matches. Esc clears the filters."
            } else {
                "No open pull requests."
            };
            let at = Rect {
                y: inner.y + inner.height / 2,
                height: 1.min(inner.height),
                ..inner
            };
            frame.render_widget(Line::styled(message, p.overlay1).centered(), at);
            return;
        }

        let items: Vec<Item> = visible.into_iter().map(Item::Pr).collect();
        let columns = table::pull_requests(&self.fields);
        let laid = self.lay_table(&items, &columns, inner.width, self.selected);
        self.draw_table(frame, area, block, laid, View::List);
    }
}
