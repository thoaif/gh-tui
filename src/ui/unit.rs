//! A unit of work in the details panel: where it is in the workflow, whose move it is and the
//! rule that says so, then a section for each of its parts, as the details of a pull request
//! or an issue show it. `[` and `]` move the focus from part to part, and the keys that act on
//! one item act on the part in focus. The focus starts on the part where the next move is.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::detail::PanelAction;
use super::tab::Id;
use super::text::{self, fit, wrap};
use super::theme::Palette;
use super::{Action, App, ItemKind, ago};
use crate::computed::Compiled;
use crate::fields::{Item, Value};
use crate::units::Parts;

/// The parts of `unit` that the keys can act on, in the order `]` goes through them: its open
/// issues, its open pull requests and those merged lately.
pub(super) fn focusable(unit: &Parts) -> Vec<Id> {
    let issues = unit.issues.iter().map(|row| Id::issue(row.issue.number));
    let prs = unit.prs.iter().map(|row| Id::pr(row.pr.number));
    let merged = unit.merged.iter().map(|pr| Id::pr(pr.number));
    issues.chain(prs).chain(merged).collect()
}

impl App {
    /// The part of `unit` in focus: the one `[` or `]` moved to, or else the one where the
    /// next move is.
    pub(super) fn focus(&self, unit: &Parts) -> Option<Id> {
        let parts = focusable(unit);
        let moved = self.here().focus.filter(|id| parts.contains(id));
        moved
            .or_else(|| self.next_part(unit))
            .or(parts.first().copied())
    }

    /// The part where the next move is: of the parts the rule of `next` copies people from,
    /// the first that names one of them, or else the first.
    fn next_part(&self, unit: &Parts) -> Option<Id> {
        let field = self.rules.computed.get("next")?;
        let cx = self.context(&self.records);
        let item = Item::Unit(unit);
        let (_, rule) = field.rule(item, &cx)?;
        let (part, copied) = rule.copies()?;
        let next = match field.read(item, &cx) {
            Some(Value::People(logins)) => logins,
            _ => Vec::new(),
        };
        let parts = item.parts(part?);
        let names = |part: &Item| match copied.value(*part, &cx) {
            Some(Value::People(logins)) => logins.iter().any(|login| next.contains(login)),
            _ => false,
        };
        let found = parts.iter().find(|part| names(part)).or(parts.first())?;
        Some(Id::of(*found))
    }

    /// `[` and `]`: moves the focus `by` parts of the selected unit, round, and shows it.
    pub(super) fn move_focus(&mut self, by: isize) {
        let Some(id) = self.here().selected.filter(|id| id.kind == ItemKind::Unit) else {
            return;
        };
        let next = {
            let all = self.parts();
            let Some(unit) = all.iter().find(|parts| parts.unit.key() == id.number) else {
                return;
            };
            let parts = focusable(unit);
            let now = self.focus(unit);
            let Some(at) = now.and_then(|now| parts.iter().position(|&part| part == now)) else {
                return;
            };
            parts[(at as isize + by).rem_euclid(parts.len() as isize) as usize]
        };
        self.here_mut().focus = Some(next);
        self.detail_open = true;
        self.focus_moved = true;
    }

    /// Draws the details of the selected unit. `over` is true when they cover the list on a
    /// narrow screen.
    pub(super) fn unit_detail(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        let Some(id) = self.here().selected else {
            return;
        };
        let actions = {
            let all = self.parts();
            let Some(unit) = all.iter().find(|parts| parts.unit.key() == id.number) else {
                return;
            };
            let parts = focusable(unit);
            let focus = self.focus(unit);
            let mut actions: Vec<PanelAction> = Vec::new();
            if parts.len() > 1 {
                let at = focus.and_then(|focus| parts.iter().position(|&part| part == focus));
                let next = parts[(at.unwrap_or(0) + 1) % parts.len()];
                let label = match next.kind {
                    ItemKind::Issue => "issue",
                    _ => "pull request",
                };
                actions.push(("[ ]".into(), label.into(), Action::Focus(1)));
            }
            if let Some(focus) = focus {
                actions.extend(self.actions(focus, true));
            }
            actions
        };
        self.detail_panel(frame, area, over, "Unit", actions, |app, width| {
            let all = app.parts();
            match all.iter().find(|parts| parts.unit.key() == id.number) {
                Some(unit) => app.unit_lines(unit, width),
                None => (Vec::new(), None),
            }
        });
    }

    /// The lines of a unit's details, and the line where the part in focus starts.
    fn unit_lines(&self, unit: &Parts, width: usize) -> (Vec<Line<'static>>, Option<usize>) {
        let p = self.palette;
        let item = Item::Unit(unit);
        let mut lines: Vec<Line<'static>> = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            let wrapped = wrap(text, width).into_iter();
            lines.extend(wrapped.map(|line| Line::styled(line, style)));
        };
        para(&mut lines, unit.title(), Style::new().fg(p.text).bold());
        para(&mut lines, &in_words(unit), Style::new().fg(p.overlay1));
        lines.push(Line::default());
        lines.extend(self.stage_lines(item, width));
        lines.push(Line::default());
        lines.extend(self.next_lines(item, width));

        let focus = self.focus(unit);
        let mut sections: Vec<(Option<Id>, String, Vec<Line<'static>>)> = Vec::new();
        for row in &unit.issues {
            let number = row.issue.number;
            let lines = self.issue_section(row, width);
            sections.push((Some(Id::issue(number)), format!("Issue #{number}"), lines));
        }
        for issue in &unit.unit.closed_issues {
            let mut lines = Vec::new();
            para(&mut lines, &issue.title, Style::new().fg(p.text).bold());
            para(&mut lines, "Closed on GitHub.", Style::new().fg(p.overlay1));
            sections.push((None, format!("Issue #{}", issue.number), lines));
        }
        for row in &unit.prs {
            let number = row.pr.number;
            let draft = if row.pr.is_draft { ", a draft" } else { "" };
            let title = format!("Pull request #{number}{draft}");
            sections.push((Some(Id::pr(number)), title, self.pr_section(row, width)));
        }
        for pr in &unit.merged {
            let mut lines = Vec::new();
            para(&mut lines, &pr.title, Style::new().fg(p.text).bold());
            let merged = Line::from(fit(
                vec![
                    Span::styled(format!("#{} by ", pr.number), p.overlay1),
                    Span::styled(pr.author.clone(), self.login_color(&pr.author)),
                    Span::styled(
                        format!(
                            ", merged {} ago into {}",
                            ago(pr.merged_at, self.now()),
                            pr.base
                        ),
                        p.overlay1,
                    ),
                ],
                width,
            ));
            lines.push(merged);
            let title = format!("Pull request #{}, merged", pr.number);
            sections.push((Some(Id::pr(pr.number)), title, lines));
        }
        let mut focus_line = None;
        for (id, title, section) in sections {
            lines.push(Line::default());
            let on = id.is_some() && id == focus;
            if on {
                focus_line = Some(lines.len());
            }
            lines.push(heading(&title, on, width, &p));
            lines.extend(section);
        }
        (lines, focus_line)
    }

    /// The stages of the workflow, one to a line, the one the unit is at marked, then the
    /// rule that gave it.
    fn stage_lines(&self, item: Item, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let Some(field) = self.rules.computed.get("stage") else {
            return Vec::new();
        };
        let cx = self.context(&self.records);
        let at = field
            .value(item, &cx)
            .and_then(|id| field.choices.iter().position(|choice| choice.id == id));
        let mut lines = Vec::new();
        for (place, choice) in field.choices.iter().enumerate() {
            let color = self.option_color("stage", &choice.id).unwrap_or(p.subtext1);
            let (pip, name) = match at {
                Some(at) if at == place => (
                    Span::styled("▮ ", color),
                    Span::styled(choice.name.clone(), Style::new().fg(p.text).bold()),
                ),
                Some(at) if place < at => (
                    Span::styled("▮ ", p.subtext0),
                    Span::styled(choice.name.clone(), p.subtext0),
                ),
                _ => (
                    Span::styled("▯ ", p.surface2),
                    Span::styled(choice.name.clone(), p.overlay0),
                ),
            };
            let bar = if at == Some(place) { "▌" } else { " " };
            lines.push(Line::from(vec![Span::styled(bar, p.lavender), pip, name]));
        }
        if let Some((place, rule)) = field.rule(item, &cx) {
            lines.extend(self.rule_lines(place, rule, false, item, width));
        }
        lines
    }

    /// Whose move it is, `you` first among them when it is yours, then the rule that says
    /// so.
    fn next_lines(&self, item: Item, width: usize) -> Vec<Line<'static>> {
        let p = self.palette;
        let Some(field) = self.rules.computed.get("next") else {
            return Vec::new();
        };
        let cx = self.context(&self.records);
        let people = match field.read(item, &cx) {
            Some(Value::People(logins)) => logins,
            _ => Vec::new(),
        };
        let mut spans = vec![Span::styled("Next  ", p.overlay1)];
        if people.is_empty() {
            spans.push(Span::styled("nobody", p.overlay1));
        }
        for (i, login) in people.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(", ", p.overlay1));
            }
            let (name, color) = if login.eq_ignore_ascii_case(&self.viewer) {
                ("you".to_owned(), p.lavender)
            } else {
                (login.clone(), p.text)
            };
            spans.push(Span::styled(name, Style::new().fg(color).bold()));
        }
        let mut lines = vec![Line::from(fit(spans, width))];
        match field.rule(item, &cx) {
            Some((place, rule)) => lines.extend(self.rule_lines(place, rule, true, item, width)),
            None => {
                let none = "No rule of next matches at this stage.";
                let wrapped = wrap(none, width).into_iter();
                lines.extend(wrapped.map(|line| Line::styled(line, p.overlay1)));
            }
        }
        lines
    }

    /// The rule at `place` that gave a unit's field its value, with the field it copies when
    /// `copies`, and what the fields it reads hold on `item`.
    fn rule_lines(
        &self,
        place: usize,
        rule: &Compiled,
        copies: bool,
        item: Item,
        width: usize,
    ) -> Vec<Line<'static>> {
        let p = self.palette;
        let cx = self.context(&self.records);
        let from = rule.from.as_ref().map(|from| format!(", {from}"));
        let then = if copies {
            format!(" → {}", rule.then)
        } else {
            String::new()
        };
        let text = format!(
            "Rule {place}{}: {}{then}",
            from.unwrap_or_default(),
            rule.when
        );
        let mut lines: Vec<Line<'static>> = wrap(&text, width)
            .into_iter()
            .map(|line| Line::styled(line, p.overlay1))
            .collect();
        let values = rule.values(item, &cx);
        if !values.is_empty() {
            let wrapped = wrap(&values.join(", "), width).into_iter();
            lines.extend(wrapped.map(|line| Line::styled(line, p.subtext0)));
        }
        lines
    }
}

/// The parts of a unit in words: `Issue #95 and pull request #104`.
fn in_words(unit: &Parts) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(
        unit.issues
            .iter()
            .map(|row| format!("issue #{}", row.issue.number)),
    );
    let closed = unit.unit.closed_issues.iter();
    parts.extend(closed.map(|issue| format!("issue #{} (closed)", issue.number)));
    parts.extend(unit.prs.iter().map(|row| {
        let draft = if row.pr.is_draft { "draft " } else { "" };
        format!("{draft}pull request #{}", row.pr.number)
    }));
    let merged = unit.merged.iter();
    parts.extend(merged.map(|pr| format!("pull request #{} (merged)", pr.number)));
    let text = match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// The heading of a part's section, marked when the part is in focus.
fn heading(title: &str, on: bool, width: usize, p: &Palette) -> Line<'static> {
    let rule = width.saturating_sub(text::width(title) + 3);
    let name = if on { p.text } else { p.subtext1 };
    Line::from(vec![
        Span::styled(if on { "▌ " } else { "  " }, p.lavender),
        Span::styled(format!("{title} "), Style::new().fg(name).bold()),
        Span::styled("─".repeat(rule), if on { p.lavender } else { p.surface1 }),
    ])
}
