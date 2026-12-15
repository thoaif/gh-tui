//! A view's table: the pull requests and issues, or the units of work, that pass its filter
//! and the conditions on top, in its columns.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType};

use super::{App, table};

impl App {
    pub(super) fn table_view(&mut self, frame: &mut Frame, area: Rect, focus: bool) {
        let p = self.palette;
        let tab = self.here();
        let parts = self.parts();
        let visible = self.passing(self.tab, true, &parts);
        let in_scope = self.passing(self.tab, false, &parts).len();
        let (title, one, open) = match (tab.prs, tab.issues) {
            _ if tab.units => ("Units of work", "unit", "units of work"),
            (true, false) => ("Pull requests", "pull request", "open pull requests"),
            (false, true) => ("Issues", "issue", "open issues"),
            _ => (
                "Pull requests and issues",
                "pull request or issue",
                "open pull requests or issues",
            ),
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focus { p.lavender } else { p.surface1 }))
            .title(Line::styled(
                format!(" {title} "),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(
                Line::styled(format!(" {} of {} ", visible.len(), in_scope), p.overlay1)
                    .right_aligned(),
            );
        let inner = block.inner(area);
        if visible.is_empty() {
            frame.render_widget(block, area);
            let message = if !tab.temps.is_empty() {
                format!("No {one} matches. Esc clears the filters.")
            } else if self.items_of(tab, &parts).is_empty() {
                format!("No {open}.")
            } else {
                format!("No {one} passes this view's filter.")
            };
            let at = Rect {
                y: inner.y + inner.height / 2,
                height: 1.min(inner.height),
                ..inner
            };
            frame.render_widget(Line::styled(message, p.overlay1).centered(), at);
            return;
        }

        let columns = table::columns(&tab.view, &self.fields, !tab.issues);
        let laid = self.lay_table(&visible, &columns, inner.width, tab.selected);
        self.draw_table(frame, area, block, laid);
    }
}
