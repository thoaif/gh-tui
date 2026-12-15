//! The stacks view: for each base branch, the chains of pull requests built on each other
//! as a tree, then the pull requests with nothing stacked on them.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, HighlightSpacing, List, ListItem};

use super::tab::Id;
use super::table::unread_dot;
use super::text::{fit, spans_width, width};
use super::{App, GUTTER, Hit, ago};
use crate::fields::Item;
use crate::rules::Node;

/// One line of the stacks view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StackLine {
    /// A base branch that no listed pull request owns, and what is based on it.
    Base {
        base: String,
        summary: String,
    },
    /// A pull request, after the tree lines that place it. One the filters leave out is
    /// drawn faint, so a chain stays whole, and cannot be selected.
    Pr {
        number: u64,
        prefix: String,
        faint: bool,
    },
    Heading(&'static str),
    Blank,
}

impl StackLine {
    pub(super) fn selectable(&self) -> Option<u64> {
        match self {
            Self::Pr {
                number,
                faint: false,
                ..
            } => Some(*number),
            _ => None,
        }
    }
}

/// The lines of the stacks view as the filters leave it. A stack shows when any of its
/// pull requests passes the filters.
pub(super) fn lines(app: &App) -> Vec<StackLine> {
    // Stacks are of pull requests, and never of units.
    let listed: Vec<u64> = app
        .passing(app.tab, true, &[])
        .iter()
        .map(|item| item.number())
        .collect();
    let shown = |number: u64| listed.contains(&number);
    let mut lines = Vec::new();
    for stack in &app.stacks {
        let mut trees = Vec::new();
        for tree in &stack.trees {
            let mut placed = Vec::new();
            walk(tree, "", true, true, &shown, &mut placed);
            if placed.iter().any(|line| line.selectable().is_some()) {
                trees.extend(placed);
            }
        }
        let singles: Vec<u64> = stack
            .singles
            .iter()
            .copied()
            .filter(|&n| shown(n))
            .collect();
        if trees.is_empty() && singles.is_empty() {
            continue;
        }
        let mut summary = Vec::new();
        if !trees.is_empty() {
            summary.push(format!("{} in stacks", trees.len()));
        }
        if !singles.is_empty() {
            let them = if singles.len() == 1 { "it" } else { "them" };
            summary.push(format!("{} with nothing stacked on {them}", singles.len()));
        }
        lines.push(StackLine::Base {
            base: stack.base.clone(),
            summary: summary.join(", "),
        });
        let had_trees = !trees.is_empty();
        lines.extend(trees);
        if !singles.is_empty() {
            if had_trees {
                lines.push(StackLine::Heading("Nothing stacked on them"));
            }
            lines.extend(singles.into_iter().map(|number| StackLine::Pr {
                number,
                prefix: String::new(),
                faint: false,
            }));
        }
        lines.push(StackLine::Blank);
    }
    if lines.last() == Some(&StackLine::Blank) {
        lines.pop();
    }
    lines
}

/// Places `node` under the tree lines `prefix` holds, then its children below it.
fn walk(
    node: &Node,
    prefix: &str,
    root: bool,
    last: bool,
    shown: &dyn Fn(u64) -> bool,
    out: &mut Vec<StackLine>,
) {
    let (own, below) = match (root, last) {
        (true, _) => (String::new(), String::new()),
        (false, true) => (format!("{prefix}└─"), format!("{prefix}  ")),
        (false, false) => (format!("{prefix}├─"), format!("{prefix}│ ")),
    };
    out.push(StackLine::Pr {
        number: node.number,
        prefix: own,
        faint: !shown(node.number),
    });
    for (i, child) in node.children.iter().enumerate() {
        let last = i + 1 == node.children.len();
        walk(child, &below, false, last, shown, out);
    }
}

impl App {
    pub(super) fn stacks(&mut self, frame: &mut Frame, area: Rect, focus: bool) {
        let p = self.palette;
        let lines = lines(self);
        let faint = lines
            .iter()
            .any(|line| matches!(line, StackLine::Pr { faint: true, .. }));
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if focus { p.lavender } else { p.surface1 }))
            .title(Line::styled(" Stacks ", Style::new().fg(p.text).bold()));
        if faint {
            block = block.title_top(
                Line::styled(" faint: left out by the filters ", p.overlay1).right_aligned(),
            );
        }
        let inner = block.inner(area);
        if lines.is_empty() {
            frame.render_widget(block, area);
            let at = Rect {
                y: inner.y + inner.height / 2,
                height: 1.min(inner.height),
                ..inner
            };
            let message = "No pull request matches. Esc clears the filters.";
            frame.render_widget(Line::styled(message, p.overlay1).centered(), at);
            return;
        }

        let room = (inner.width as usize).saturating_sub(GUTTER.chars().count());
        let author_width = self
            .rows
            .iter()
            .map(|row| width(&row.pr.author))
            .max()
            .unwrap_or(0)
            .clamp(4, 14);
        let full_status = room >= 84;
        let with_author = room >= 66;
        let now = self.now();
        let items: Vec<ListItem> = lines
            .iter()
            .map(|line| {
                let spans = match line {
                    StackLine::Base { base, summary } => vec![
                        Span::styled(base.clone(), Style::new().fg(p.teal).bold()),
                        Span::styled(format!("  {summary}"), p.overlay1),
                    ],
                    StackLine::Heading(text) => {
                        vec![Span::styled(
                            format!("  {text}"),
                            Style::new().fg(p.subtext0).italic(),
                        )]
                    }
                    StackLine::Blank => Vec::new(),
                    StackLine::Pr {
                        number,
                        prefix,
                        faint,
                    } => {
                        let Some(row) = self.row(*number) else {
                            return ListItem::new(Line::default());
                        };
                        let dim = |color| if *faint { p.overlay0 } else { color };
                        let selected = self.here().selected == Some(Id::pr(*number)) && !faint;
                        let mut right = Vec::new();
                        let id = self.status_id(Item::Pr(row)).unwrap_or_default();
                        let name = self.status_field().name_of(id);
                        let status = match self.status_field().option(id) {
                            _ if full_status => format!("{name:<17}  "),
                            Some(option) => {
                                let short = option.short.as_deref().unwrap_or(name);
                                format!("{short:<12}  ")
                            }
                            None => format!("{name:<12}  "),
                        };
                        right.push(Span::styled(status, dim(self.status_color(id))));
                        if with_author {
                            let author = format!("{:<author_width$}  ", row.pr.author);
                            right.push(Span::styled(author, dim(p.subtext1)));
                        }
                        right.push(Span::styled(
                            format!("{:>6}", ago(row.pr.updated_at, now)),
                            p.overlay1,
                        ));
                        let mut left = vec![Span::styled(format!("  {prefix}"), p.surface2)];
                        // Each plugin's mark, or a space, so that the numbers line up.
                        if !self.plugins.is_empty() {
                            for index in 0..self.plugins.len() {
                                let shown = self.plugin_shown(index, row.pr.number);
                                left.push(match shown.and_then(|s| Some((s.mark?, s))) {
                                    Some((mark, shown)) => {
                                        Span::styled(mark.to_string(), dim(self.mark_color(shown)))
                                    }
                                    None => Span::raw(" "),
                                });
                            }
                            left.push(Span::raw(" "));
                        }
                        left.push(Span::styled(
                            format!("#{} ", row.pr.number),
                            Style::new().fg(dim(p.text)).bold(),
                        ));
                        if *faint {
                            left.push(Span::styled(row.pr.title.clone(), p.overlay0));
                        } else {
                            left.extend(self.title_spans(&row.pr.title, selected));
                        }
                        let left_room = room.saturating_sub(spans_width(&right) + 1);
                        let mut spans = fit(left, left_room);
                        let gap = room.saturating_sub(spans_width(&spans) + spans_width(&right));
                        spans.push(Span::raw(" ".repeat(gap)));
                        spans.extend(right);
                        spans
                    }
                };
                ListItem::new(Line::from(spans))
            })
            .collect();
        let chosen = self.here().selected.map(|id| id.number);
        let selected = lines
            .iter()
            .position(|line| line.selectable().is_some() && line.selectable() == chosen);
        let state = &mut self.tabs[self.tab].list;
        state.select(selected);
        let list = List::new(items)
            .block(block)
            .highlight_symbol(Line::from(Span::styled(GUTTER, p.lavender)))
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_style(Style::new().bg(p.surface0))
            .scroll_padding(1);
        frame.render_stateful_widget(list, area, state);

        let offset = state.offset();
        for (i, line) in lines
            .iter()
            .enumerate()
            .skip(offset)
            .take(inner.height as usize)
        {
            let y = inner.y + (i - offset) as u16;
            if let StackLine::Pr { number, faint, .. } = line
                && self.records.is_unread(*number)
            {
                unread_dot(frame, inner, y, if *faint { p.overlay0 } else { p.blue });
            }
            if let Some(number) = line.selectable() {
                self.hit(
                    Rect {
                        y,
                        height: 1,
                        ..inner
                    },
                    Hit::Row(number),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(number: u64) -> Node {
        Node {
            number,
            children: Vec::new(),
        }
    }

    #[test]
    fn a_tree_is_drawn_with_branch_lines_under_its_root() {
        // 1 <- 2 <- 3, with 4 also on 1.
        let tree = Node {
            number: 1,
            children: vec![
                Node {
                    number: 2,
                    children: vec![leaf(3)],
                },
                leaf(4),
            ],
        };
        let mut out = Vec::new();
        walk(&tree, "", true, true, &|n| n != 3, &mut out);
        let placed: Vec<(u64, &str, bool)> = out
            .iter()
            .map(|line| match line {
                StackLine::Pr {
                    number,
                    prefix,
                    faint,
                } => (*number, prefix.as_str(), *faint),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            placed,
            [
                (1, "", false),
                (2, "├─", false),
                (3, "│ └─", true),
                (4, "└─", false),
            ]
        );
    }
}
