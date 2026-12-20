use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::detail::PanelAction;
use super::tab::Id;
use super::text::{self, fit, wrap};
use super::theme::Palette;
use super::{Action, App, ItemKind, ago, day};
use crate::computed::Compiled;
use crate::fields::{Item, Value};
use crate::units::Parts;

pub(super) fn focusable(unit: &Parts) -> Vec<Id> {
    let issues = unit.issues.iter().map(|row| Id::issue(row.issue.number));
    let prs = unit.prs.iter().map(|row| Id::pr(row.pr.number));
    let merged = unit.merged.iter().map(|pr| Id::pr(pr.number));
    issues.chain(prs).chain(merged).collect()
}

impl App {
    pub(super) fn focus(&self, unit: &Parts) -> Option<Id> {
        let parts = focusable(unit);
        parts.first()?;
        let moved = self.here().focus.filter(|id| parts.contains(id));
        moved
            .or_else(|| self.next_part(unit))
            .or(parts.first().copied())
    }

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
        Some(Id::of(*found)).filter(|id| id.key.number().is_some())
    }

    pub(super) fn move_focus(&mut self, by: isize) {
        let Some(id) = self.here().selected.filter(|id| id.kind == ItemKind::Unit) else {
            return;
        };
        let next = {
            let all = self.parts();
            let Some(unit) = all.iter().find(|parts| parts.unit.key() == id.key) else {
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

    pub(super) fn unit_detail(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        let Some(id) = self.here().selected else {
            return;
        };
        let actions = {
            let all = self.parts();
            let Some(unit) = all.iter().find(|parts| parts.unit.key() == id.key) else {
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
            if let Some(todo) = unit.todo() {
                if todo.done.is_none() {
                    actions.push(("I".into(), "issue".into(), Action::TodoIssue));
                }
                let verb = if todo.done.is_some() { "undo" } else { "done" };
                actions.push(("x".into(), verb.into(), Action::ToggleTodo));
                actions.push(("n".into(), "note".into(), Action::Note));
                actions.push(("e".into(), "title".into(), Action::Edit));
            }
            if let Some(focus) = focus {
                actions.extend(self.actions(focus, true));
            }
            actions
        };
        self.detail_panel(frame, area, over, "Unit", actions, |app, width| {
            let all = app.parts();
            match all.iter().find(|parts| parts.unit.key() == id.key) {
                Some(unit) => app.unit_lines(unit, width),
                None => (Vec::new(), None),
            }
        });
    }

    pub(super) fn unit_lines(
        &self,
        unit: &Parts,
        width: usize,
    ) -> (Vec<Line<'static>>, Option<usize>) {
        let p = self.palette;
        let item = Item::Unit(unit);
        let mut lines: Vec<Line<'static>> = Vec::new();
        let para = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            let wrapped = wrap(text, width).into_iter();
            lines.extend(wrapped.map(|line| Line::styled(line, style)));
        };
        // The page's header has the title.
        if self.page.is_none() {
            para(&mut lines, unit.title(), Style::new().fg(p.text).bold());
        }
        if let Some(todo) = unit.todo() {
            para(
                &mut lines,
                &format!(
                    "{} added by {} on {}",
                    unit.unit.key(),
                    todo.author(if self.viewer.is_empty() {
                        "you"
                    } else {
                        &self.viewer
                    }),
                    day(todo.at)
                ),
                Style::new().fg(p.overlay1),
            );
            lines.push(Line::default());
            if todo.note.is_empty() {
                lines.push(Line::styled("No note yet.", p.overlay1));
            } else {
                para(&mut lines, &todo.note, Style::new().fg(p.text));
            }
        } else {
            para(&mut lines, &in_words(unit), Style::new().fg(p.overlay1));
            for (id, todo) in &unit.todos {
                if let Some(issue) = todo.issue {
                    para(
                        &mut lines,
                        &format!("#{issue} from T{id}"),
                        Style::new().fg(p.subtext0),
                    );
                }
            }
        }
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

fn heading(title: &str, on: bool, width: usize, p: &Palette) -> Line<'static> {
    let rule = width.saturating_sub(text::width(title) + 3);
    let name = if on { p.text } else { p.subtext1 };
    Line::from(vec![
        Span::styled(if on { "▌ " } else { "  " }, p.lavender),
        Span::styled(format!("{title} "), Style::new().fg(name).bold()),
        Span::styled("─".repeat(rule), if on { p.lavender } else { p.surface1 }),
    ])
}
