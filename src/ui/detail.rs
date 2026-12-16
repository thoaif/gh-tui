use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use super::tab::Id;
use super::text::{self, fit, truncate, wrap};
use super::{Action, App, Hit, ItemKind, day, put_line};
use crate::fields::Item;
use crate::model::{Checks, Decision};
use crate::records::Kind;
use crate::rules::Row;

/// The width of the names in front of the facts.
const LABEL: usize = 12;

/// A key in the panel's row of actions: the key, its label and what a click does.
pub(super) type PanelAction = (String, String, Action);

impl App {
    pub(super) fn details(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        let Some(id) = self.here().selected else {
            return;
        };
        match id.kind {
            ItemKind::Pr => {
                let Some(row) = self.row(id.number).cloned() else {
                    return;
                };
                let actions = self.actions(id, false);
                self.detail_panel(frame, area, over, "Details", actions, |app, width| {
                    (app.pr_section(&row, width), None)
                });
            }
            ItemKind::Issue => {
                let Some(row) = self.issue_row(id.number).cloned() else {
                    return;
                };
                let actions = self.actions(id, false);
                self.detail_panel(frame, area, over, "Details", actions, |app, width| {
                    (app.issue_section(&row, width), None)
                });
            }
            ItemKind::Unit => self.unit_detail(frame, area, over),
        }
    }

    pub(super) fn actions(&self, id: Id, in_unit: bool) -> Vec<PanelAction> {
        let note = if self.records.records.contains_key(&id.number) {
            "edit note"
        } else {
            "write note"
        };
        let note: PanelAction = ("n".into(), note.into(), Action::Note);
        let open: PanelAction = ("o".into(), "open".into(), Action::Open);
        let copy: PanelAction = ("y".into(), "copy link".into(), Action::Copy);
        let preview: PanelAction = ("p".into(), "preview".into(), Action::Preview);
        let mut by_hand: Vec<PanelAction> = vec![("e".into(), "edit".into(), Action::Edit)];
        if self.item(id).is_some_and(|item| self.has_hand(item)) {
            by_hand.push(("R".into(), "rule".into(), Action::MakeRule));
        }
        match id.kind {
            ItemKind::Issue => {
                let mut actions = vec![preview, note];
                actions.extend(by_hand);
                actions.extend(self.plugin_actions(Kind::Issue));
                let fixes = self
                    .issue_row(id.number)
                    .is_some_and(|row| !row.issue.fixes.is_empty());
                if fixes && !in_unit {
                    actions.push(("f".into(), "fix".into(), Action::GoToFix));
                }
                actions.push(open);
                actions.push(("a".into(), "assign".into(), Action::Assign));
                actions
            }
            _ if self.merged.iter().any(|pr| pr.number == id.number) => vec![open, copy],
            _ => {
                let mut actions = if in_unit {
                    vec![preview, note]
                } else {
                    vec![preview, open.clone(), copy.clone(), note]
                };
                actions.extend(by_hand);
                if in_unit {
                    actions.extend([open, copy]);
                }
                actions.extend(self.plugin_actions(Kind::Pr));
                actions
            }
        }
    }

    /// The keys of the plugins that act on items of `kind`, named after their plugin.
    fn plugin_actions(&self, kind: Kind) -> Vec<PanelAction> {
        let keys = self.plugin_keys.iter().enumerate();
        keys.filter(|(_, (index, _))| self.plugins[*index].plugin.acts_on(kind))
            .map(|(i, (index, key))| {
                let name = self.plugins[*index].plugin.name.clone();
                (key.key.to_string(), name, Action::Plugin(i))
            })
            .collect()
    }

    /// A row for each plugin that draws something about item `number`: its mark, then its
    /// line, cut to fit, and under it the rows it draws, each with its detail at the right.
    pub(super) fn plugin_lines(&self, number: u64, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let mut lines = Vec::new();
        let plain = |text: &str| text.replace(['\n', '\r', '\t'], " ").trim().to_owned();
        for (index, installed) in self.plugins.iter().enumerate() {
            let Some(shown) = self.plugin_shown(index, number) else {
                continue;
            };
            let name = truncate(&installed.plugin.name, LABEL - 1);
            let mut spans = vec![Span::styled(format!("{name:<LABEL$}"), p.overlay1)];
            if let Some(mark) = shown.mark {
                spans.push(Span::styled(format!("{mark} "), self.mark_color(shown)));
            }
            spans.push(Span::styled(plain(&shown.line), p.text));
            lines.push(Line::from(fit(spans, width)));
            let room = width.saturating_sub(LABEL);
            for row in &shown.rows {
                let detail = truncate(&plain(&row.detail), room / 2);
                let gap = if detail.is_empty() { 0 } else { 2 };
                let text = room.saturating_sub(text::width(&detail) + gap);
                let text = truncate(&plain(&row.text), text);
                let pad = room.saturating_sub(text::width(&text) + text::width(&detail));
                let color = row.color.map_or(p.text, |hue| self.palette.hue(hue));
                lines.push(Line::from(vec![
                    Span::raw(" ".repeat(LABEL)),
                    Span::styled(text, color),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(detail, p.overlay1),
                ]));
            }
        }
        lines
    }

    pub(super) fn detail_panel(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        over: bool,
        title: &str,
        mut actions: Vec<PanelAction>,
        lines: impl FnOnce(&Self, usize) -> (Vec<Line<'static>>, Option<usize>),
    ) {
        let p = self.palette;
        self.detail_area = Some(area);
        frame.render_widget(Clear, area);
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if over { p.lavender } else { p.surface2 }))
            .title(Line::styled(
                format!(" {title} "),
                Style::new().fg(p.text).bold(),
            ))
            .style(Style::new().bg(p.base));
        if over {
            block = block.title_top(Line::styled(" esc ", p.overlay1).right_aligned());
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height < 3 || inner.width < 8 {
            return;
        }
        // Room for the text, then a blank row and the row of actions.
        let content = Rect {
            height: inner.height - 2,
            ..inner.inner(Margin::new(1, 0))
        };
        let (lines, focus) = lines(self, content.width as usize);
        let most = lines.len().saturating_sub(content.height as usize) as u16;
        if std::mem::take(&mut self.focus_moved)
            && let Some(line) = focus
        {
            self.detail_scroll = line as u16;
        }
        self.detail_scroll = self.detail_scroll.min(most);
        frame.render_widget(
            Paragraph::new(lines).scroll((self.detail_scroll, 0)),
            content,
        );
        let more = |text: &'static str| Line::styled(text, p.overlay1).right_aligned();
        if self.detail_scroll > 0 {
            let top = Rect {
                y: area.y,
                height: 1,
                ..area.inner(Margin::new(2, 0))
            };
            frame.render_widget(more(" ↑ PgUp ").left_aligned(), top);
        }
        if self.detail_scroll < most {
            let bottom = Rect {
                y: area.bottom() - 1,
                height: 1,
                ..area.inner(Margin::new(2, 0))
            };
            frame.render_widget(more(" ↓ PgDn "), bottom);
        }

        if over {
            actions.push(("esc".into(), "back".into(), Action::Back));
        }
        let bar = Rect {
            y: inner.bottom() - 1,
            height: 1,
            ..inner.inner(Margin::new(1, 0))
        };
        let mut x = bar.x;
        for (key, label, action) in actions {
            let line = Line::from(vec![
                Span::styled(key, Style::new().fg(p.lavender).bold()),
                Span::styled(format!(" {label}"), p.overlay1),
            ]);
            if x + line.width() as u16 > bar.right() {
                break;
            }
            let at = put_line(frame, bar, x, line);
            self.hit(at, Hit::Act(action));
            x = at.right() + 3;
        }
    }

    pub(super) fn pr_section(&self, row: &Row, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let pr = &row.pr;
        let mut lines: Vec<Line<'static>> = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            lines.extend(
                wrap(text, width)
                    .into_iter()
                    .map(|line| Line::styled(line, style)),
            );
        };

        para(&mut lines, &pr.title, Style::new().fg(p.text).bold());
        let author_color = if pr.author == self.viewer {
            p.lavender
        } else {
            p.subtext1
        };
        lines.push(Line::from(vec![
            Span::styled(format!("#{} by ", pr.number), p.overlay1),
            Span::styled(pr.author.clone(), author_color),
            Span::styled(format!(", updated {}", day(pr.updated_at)), p.overlay1),
        ]));
        let head = if pr.is_fork {
            format!("{}:{}", pr.author, pr.head)
        } else {
            pr.head.clone()
        };
        let base_color = if row.depends_on.is_some() {
            p.teal
        } else {
            p.subtext1
        };
        let mut branches = vec![
            Span::styled(head, p.teal),
            Span::styled(" → ", p.overlay1),
            Span::styled(pr.base.clone(), base_color),
        ];
        if pr.is_fork {
            branches.push(Span::styled(", from a fork", p.overlay1));
        }
        lines.push(Line::from(super::text::fit(branches, width)));

        lines.push(Line::default());
        lines.extend(self.status_lines(Item::Pr(row), width));
        lines.extend(self.field_lines(Item::Pr(row), width));
        if let Some(asked) = changes_asked(row) {
            para(&mut lines, &asked, Style::new().fg(p.subtext0));
        }

        lines.push(Line::default());
        let mut fact = |name: &str, value: String, style: Style| {
            if value.is_empty() {
                return;
            }
            let wrapped = wrap(&value, width.saturating_sub(LABEL).max(8));
            for (i, text) in wrapped.into_iter().enumerate() {
                let label = if i == 0 { name } else { "" };
                lines.push(Line::from(vec![
                    Span::styled(format!("{label:<LABEL$}"), p.overlay1),
                    Span::styled(text, style),
                ]));
            }
        };
        let reviewed_by: Vec<String> = row
            .standing
            .iter()
            .map(|(login, state)| format!("{login} ({})", state.words()))
            .collect();
        let plain = Style::new().fg(p.text);
        fact("Reviewed by", reviewed_by.join(", "), plain);
        fact("Requested", pr.requested.join(", "), plain);
        fact("Assignees", pr.assignees.join(", "), plain);
        fact("Threads", threads(row), plain);
        if let Some(checks) = pr.checks {
            let (mark, color) = match checks {
                Checks::Success => ("✓", p.green),
                Checks::Failure => ("✗", p.red),
                Checks::Pending => ("◌", p.yellow),
            };
            fact(
                "Checks",
                format!("{mark} {}", checks.words()),
                Style::new().fg(color),
            );
        }
        fact("Labels", pr.labels.join(", "), Style::new().fg(p.subtext1));
        fact("Stack", self.stack_position(row), Style::new().fg(p.teal));
        lines.extend(self.plugin_lines(pr.number, width));

        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled("Notes ", Style::new().fg(p.text).bold()),
            Span::styled("─".repeat(width.saturating_sub(6)), p.surface1),
        ]));
        match self.records.standing(pr) {
            Some(standing) => {
                let record = standing.record();
                if !record.note.is_empty() {
                    para(&mut lines, &record.note, Style::new().fg(p.text));
                }
                lines.push(Line::styled(
                    format!("{} on {}", record.by, day(record.at)),
                    p.overlay1,
                ));
                if standing.is_stale() {
                    let warning = "Stale: written before the latest push, review or comment.";
                    para(&mut lines, warning, Style::new().fg(p.yellow));
                }
            }
            None => lines.push(Line::styled("No note yet.", p.overlay1)),
        }
        lines
    }

    /// The status of `item`: its name in its color, what it means, who set it by hand if
    /// someone did, the rule that the rules go by, and what the fields that rule reads hold.
    pub(super) fn status_lines(&self, item: Item, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let field = self.status_field();
        let cx = self.context(&self.records);
        let mut lines = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            let wrapped = wrap(text, width).into_iter();
            lines.extend(wrapped.map(|line| Line::styled(line, style)));
        };
        let by_hand = field.by_hand(item, &cx);
        let rule = field.rule(item, &cx);
        let id = match (by_hand.and_then(|kept| kept.v.as_str()), &rule) {
            (Some(id), _) => id,
            (None, Some((_, rule))) => rule.then.as_str(),
            (None, None) => {
                let none = "No status: no rule matches.";
                para(&mut lines, none, Style::new().fg(p.overlay1));
                lines.extend(self.hand_lines(field, item, &cx, width));
                return lines;
            }
        };
        let color = self.status_color(id);
        let mut name = vec![Span::styled(
            field.name_of(id).to_owned(),
            Style::new().fg(color).bold(),
        )];
        if by_hand.is_some() {
            name.push(Span::styled(" ✎", p.subtext0));
        }
        lines.push(Line::from(fit(name, width)));
        if let Some(meaning) = field
            .option(id)
            .and_then(|option| option.meaning.as_deref())
        {
            para(&mut lines, meaning, Style::new().fg(p.text));
        }
        lines.extend(self.hand_lines(field, item, &cx, width));
        let Some((place, rule)) = rule else {
            return lines;
        };
        let from = rule.from.as_ref().map(|from| format!(", {from}"));
        let rule_text = format!("Rule {place}{}: {}", from.unwrap_or_default(), rule.when);
        para(&mut lines, &rule_text, Style::new().fg(p.overlay1));
        let values = rule.values(item, &cx);
        if !values.is_empty() {
            para(&mut lines, &values.join(", "), Style::new().fg(p.subtext0));
        }
        lines
    }

    /// Where `row` sits in its stack, in words.
    fn stack_position(&self, row: &Row) -> String {
        let mut parts = Vec::new();
        if let Some(parent) = row.depends_on {
            parts.push(format!("based on #{parent}"));
        }
        let children: Vec<String> = self
            .rows
            .iter()
            .filter(|other| other.depends_on == Some(row.pr.number))
            .map(|other| format!("#{}", other.pr.number))
            .collect();
        if !children.is_empty() {
            parts.push(format!("{} based on it", children.join(", ")));
        }
        parts.join("; ")
    }
}

fn threads(row: &Row) -> String {
    let threads = row.pr.threads;
    if threads.total == 0 {
        return String::new();
    }
    let among = if threads.seen < threads.total {
        format!(" among the first {}", threads.seen)
    } else {
        String::new()
    };
    let are = if threads.resolved == 1 { "is" } else { "are" };
    format!(
        "{}: the author spoke last in {}, and {} {are} resolved{among}",
        threads.total, threads.answered, threads.resolved
    )
}

/// The last request for changes, and what the author has done since, while GitHub's review
/// decision still asks for changes.
fn changes_asked(row: &Row) -> Option<String> {
    let asked = row.changes_asked.as_ref()?;
    if row.pr.decision != Some(Decision::ChangesRequested) {
        return None;
    }
    let did = |done: bool, verb: &str| {
        if done {
            verb.to_owned()
        } else {
            format!("not {verb}")
        }
    };
    Some(format!(
        "{} asked for changes on {}. Since then the author has {} and {}.",
        asked.by,
        day(asked.at),
        did(asked.pushed, "pushed"),
        did(asked.replied, "replied"),
    ))
}
