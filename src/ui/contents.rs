//! A note's contents, beside it on the item's page in place of the details: its headings,
//! indented by level, the section the open tab is in, and how much of its checklist is
//! ticked. A patch's contents are its files, each with the lines it adds and takes away.

use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};
use ratatui_gfm::{Outline, Page};

use super::page::Open;
use super::tab::Id;
use super::text::{truncate, width as text_width};
use super::{Action, App, Hit};
use crate::fields::Item;
use crate::model::Checks;

/// A file's contents.
pub(super) struct Contents {
    pub(super) entries: Vec<Entry>,
    /// How many items of the whole checklist are ticked, and how many there are.
    pub(super) ticked: usize,
    pub(super) tasks: usize,
}

/// A heading, or a file of a patch.
pub(super) struct Entry {
    pub(super) level: u8,
    pub(super) text: String,
    /// Where it starts: an item of the file's page.
    pub(super) item: usize,
    /// The line of the file it starts on, from 1.
    pub(super) line: usize,
    pub(super) count: Count,
}

/// What an entry counts, at its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Count {
    None,
    /// The checklist items under a heading, before the next heading.
    Tasks {
        ticked: usize,
        of: usize,
    },
    /// The lines a patch adds to a file and takes away from it.
    Lines {
        added: usize,
        removed: usize,
    },
}

impl Contents {
    /// A Markdown note's headings, each with the checklist items under it.
    pub(super) fn of_outline(outline: &Outline) -> Self {
        let mut entries: Vec<Entry> = outline
            .headings
            .iter()
            .map(|heading| Entry {
                level: heading.level,
                text: heading.text.clone(),
                item: heading.item,
                line: heading.line,
                count: Count::None,
            })
            .collect();
        for task in &outline.tasks {
            let Some(entry) = entries.iter_mut().rev().find(|e| e.item <= task.item) else {
                continue;
            };
            let (ticked, of) = match entry.count {
                Count::Tasks { ticked, of } => (ticked, of),
                _ => (0, 0),
            };
            entry.count = Count::Tasks {
                ticked: ticked + usize::from(task.done),
                of: of + 1,
            };
        }
        Self {
            entries,
            ticked: outline.tasks.iter().filter(|task| task.done).count(),
            tasks: outline.tasks.len(),
        }
    }

    /// A patch's files, each at the row of `page` its `+++` line is on.
    pub(super) fn of_patch(text: &str, page: &Page) -> Self {
        let lines: Vec<&str> = text.lines().collect();
        let mut entries: Vec<Entry> = Vec::new();
        let mut row = 0;
        let mut i = 0;
        while i < lines.len() {
            let (line, next) = (lines[i], lines.get(i + 1).copied().unwrap_or_default());
            if line.starts_with("--- ") && next.starts_with("+++ ") {
                // Up to a tab, which the page draws as spaces.
                let shown = next.split('\t').next().unwrap_or(next);
                row = page
                    .find(shown)
                    .into_iter()
                    .find(|&found| found >= row)
                    .unwrap_or(row);
                entries.push(Entry {
                    level: 1,
                    text: file_name(&next[4..], &line[4..]),
                    item: row,
                    line: i + 1,
                    count: Count::Lines {
                        added: 0,
                        removed: 0,
                    },
                });
                i += 2;
                continue;
            }
            if let Some(Entry {
                count: Count::Lines { added, removed },
                ..
            }) = entries.last_mut()
            {
                if line.starts_with('+') {
                    *added += 1;
                } else if line.starts_with('-') {
                    *removed += 1;
                }
            }
            i += 1;
        }
        Self {
            entries,
            ticked: 0,
            tasks: 0,
        }
    }

    /// The entry the tab is in when its first row is `top`: the last one that starts at or
    /// above it, else the first.
    pub(super) fn at(&self, page: &Page, top: usize) -> Option<usize> {
        let above = self
            .entries
            .iter()
            .rposition(|entry| page.row_of(entry.item) <= top);
        above.or((!self.entries.is_empty()).then_some(0))
    }
}

impl Contents {
    /// The entry that line `line` of the file, from 1, is in: the last one that starts at
    /// or above it, else the first.
    pub(super) fn at_line(&self, line: usize) -> Option<usize> {
        let above = self.entries.iter().rposition(|entry| entry.line <= line);
        above.or((!self.entries.is_empty()).then_some(0))
    }
}

/// The file a patch's `+++` line names, or its `---` line when it was taken away, without
/// git's `a/` or `b/` and any time after a tab.
fn file_name(new: &str, old: &str) -> String {
    let path = |side: &str| {
        side.split('\t')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let (new, old) = (path(new), path(old));
    let name = if new == "/dev/null" { old } else { new };
    match name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")) {
        Some(rest) => rest.to_owned(),
        None => name,
    }
}

impl App {
    /// The contents of file tab `index` of the page, beside the open tab or, when `over`,
    /// over it: a line with the item's status, the entries with the one the tab is in
    /// marked, and a foot that counts the checklist.
    pub(super) fn page_contents(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        over: bool,
        index: usize,
    ) {
        let p = self.palette;
        let Some(page) = &self.page else {
            return;
        };
        let file = &page.files[index];
        let part = file.part;
        let id = page.talks[part].id();
        frame.render_widget(Clear, area);
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if over { p.lavender } else { p.surface2 }))
            .title(Line::styled(" Contents ", Style::new().fg(p.text).bold()))
            .style(Style::new().bg(p.base));
        if over {
            block = block.title_top(Line::styled(" esc ", p.overlay1).right_aligned());
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height < 3 || inner.width < 8 {
            return;
        }
        let text = inner.inner(Margin::new(1, 0));
        let width = text.width as usize;
        let row = |y: u16| Rect {
            y,
            height: 1,
            ..text
        };
        let status = row(text.y);
        frame.render_widget(Line::from(self.status_spans(id, width)), status);
        self.hit(status, Hit::Act(Action::PageTab(Open::Talk(part))));
        let rule = Line::styled("─".repeat(width), p.surface1);
        frame.render_widget(rule.clone(), row(text.y + 1));

        let Some(page) = &self.page else {
            return;
        };
        let file = &page.files[index];
        let Some(contents) = file.contents() else {
            return;
        };
        let foot = if contents.tasks > 0 { 2 } else { 0 };
        let list = Rect {
            y: text.y + 2,
            height: text.height.saturating_sub(2 + foot),
            ..text
        };
        if contents.tasks > 0 && text.height > 4 {
            frame.render_widget(rule, row(text.bottom() - 2));
            frame.render_widget(checklist(contents, width, &p), row(text.bottom() - 1));
        }
        if contents.entries.is_empty() {
            let none = Line::styled("No headings.", p.overlay1);
            frame.render_widget(none, row(list.y));
            return;
        }
        let marked = file.section();
        let height = list.height as usize;
        let first = marked
            .unwrap_or(0)
            .saturating_sub(height / 2)
            .min(contents.entries.len().saturating_sub(height));
        let least = contents.entries.iter().map(|e| e.level).min().unwrap_or(1);
        let mut hits = Vec::new();
        for (place, entry) in contents.entries.iter().enumerate().skip(first).take(height) {
            let at = row(list.y + (place - first) as u16);
            let on = marked == Some(place);
            if on {
                let bar = Rect {
                    x: inner.x,
                    width: 1,
                    ..at
                };
                frame.render_widget(Line::styled("▌", p.lavender), bar);
            }
            let count = match entry.count {
                Count::None => Vec::new(),
                Count::Tasks { ticked, of } => {
                    let color = if ticked == of { p.green } else { p.overlay1 };
                    vec![Span::styled(format!("{ticked}/{of}"), color)]
                }
                Count::Lines { added, removed } => vec![
                    Span::styled(format!("+{added}"), p.green),
                    Span::styled(format!(" −{removed}"), p.red),
                ],
            };
            let count_width: usize = count.iter().map(Span::width).sum();
            let indent = 2 * usize::from(entry.level.saturating_sub(least));
            let room = width.saturating_sub(indent + count_width + usize::from(count_width > 0));
            let name = truncate(&entry.text, room);
            let style = if on {
                Style::new().fg(p.lavender).bold()
            } else {
                Style::new().fg(p.subtext1)
            };
            let pad = width.saturating_sub(indent + text_width(&name) + count_width);
            let mut spans = vec![
                Span::raw(" ".repeat(indent)),
                Span::styled(name, style),
                Span::raw(" ".repeat(pad)),
            ];
            spans.extend(count);
            frame.render_widget(Line::from(spans), at);
            hits.push((at, Hit::Act(Action::PageSection(place))));
        }
        for (at, hit) in hits {
            self.hit(at, hit);
        }
    }

    /// The item's number, its status in its colour and, for a pull request, its checks.
    fn status_spans(&self, id: Id, width: usize) -> Vec<Span<'static>> {
        let p = self.palette;
        let mut spans = vec![Span::styled(format!("{}  ", id.key), p.overlay1)];
        let Some(item) = self.item(id) else {
            spans.push(Span::styled("no longer open", p.overlay1));
            return spans;
        };
        if let Some((name, color)) = self.ended(item) {
            spans.push(Span::styled(name, Style::new().fg(color).bold()));
        } else if let Some(status) = self.status_id(item) {
            let name = self.status_field().name_of(status).to_owned();
            let color = self.status_color(status);
            spans.push(Span::styled(name, Style::new().fg(color).bold()));
        }
        if let Item::Pr(row) = item
            && let Some(checks) = row.pr.checks
        {
            let (glyph, color) = match checks {
                Checks::Success => ("✓", p.green),
                Checks::Failure => ("✗", p.red),
                Checks::Pending => ("◌", p.yellow),
            };
            spans.push(Span::styled(format!("   {glyph} checks"), color));
        }
        super::text::fit(spans, width)
    }
}

/// `Checklist ━━━━━━── 3 of 5`: how much of the whole checklist is ticked, in `width`.
fn checklist(contents: &Contents, width: usize, p: &super::theme::Palette) -> Line<'static> {
    progress("Checklist", contents.ticked, contents.tasks, width, p)
}

fn progress(
    label: &str,
    ticked: usize,
    tasks: usize,
    width: usize,
    p: &super::theme::Palette,
) -> Line<'static> {
    let said = format!(" {ticked} of {tasks}");
    let bar = width.saturating_sub(label.len() + 1 + said.len());
    let done = bar * ticked / tasks.max(1);
    let color = if ticked == tasks { p.green } else { p.text };
    Line::from(vec![
        Span::styled(format!("{label} "), p.overlay1),
        Span::styled("━".repeat(done), p.green),
        Span::styled("─".repeat(bar - done), p.surface2),
        Span::styled(said, color),
    ])
}

impl App {
    pub(super) fn files_panel(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        use super::diff::{Command, Entry};
        use crate::model::ViewedState;
        let p = self.palette;
        let Some(page) = &self.page else { return };
        let Some(super::diff::Panel {
            entries,
            files,
            info,
            current,
            count,
            threads,
        }) = page.diff().and_then(|tab| tab.panel())
        else {
            return;
        };
        let id = page.open_id();
        let part = page.open_part();
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if over { p.lavender } else { p.surface2 }))
            .title(Line::styled(" Files ", Style::new().fg(p.text).bold()))
            .style(Style::new().bg(p.base));
        if over {
            block = block.title_top(Line::styled(" esc ", p.overlay1).right_aligned());
            self.hits.push((area, Hit::Nothing));
        }
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        if inner.height < 5 || inner.width < 10 {
            return;
        }
        let width = inner.width as usize;
        let row = |y| Rect {
            y,
            height: 1,
            ..inner
        };
        let status = row(inner.y);
        frame.render_widget(Line::from(self.status_spans(id, width)), status);
        self.hits
            .push((status, Hit::Act(Action::PageTab(Open::Talk(part)))));
        let rule = Line::styled("─".repeat(width), p.surface1);
        frame.render_widget(rule.clone(), row(inner.y + 1));
        frame.render_widget(rule, row(inner.bottom() - 2));
        frame.render_widget(
            progress("Viewed", count, files.len(), width, &p),
            row(inner.bottom() - 1),
        );

        let selected = entries
            .iter()
            .position(|e| *e == Entry::File(current))
            .unwrap_or(0);
        let height = inner.height as usize - 4;
        let first = selected
            .saturating_sub(height / 2)
            .min(entries.len().saturating_sub(height));
        for (y, entry) in (inner.y + 2..inner.bottom() - 2).zip(entries.iter().skip(first)) {
            let at = row(y);
            let i = match entry {
                Entry::Folder(dir) => {
                    frame.render_widget(Line::styled(truncate(dir, width), p.overlay1), at);
                    continue;
                }
                Entry::File(i) => *i,
            };
            let file = &files[i];
            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
            let (letter, color) = match file.status.as_str() {
                "added" => ("A", p.green),
                "removed" => ("D", p.red),
                "renamed" => ("R", p.blue),
                _ => ("M", p.yellow),
            };
            let (mark, mark_color) = match info.viewed.get(&file.path) {
                Some(ViewedState::Viewed) => (" ✓", p.green),
                Some(ViewedState::Dismissed) => (" ◐", p.yellow),
                _ => ("  ", p.overlay1),
            };
            let mut end = vec![
                Span::styled(format!(" +{}", file.additions), p.green),
                Span::styled(format!(" −{}", file.deletions), p.red),
                Span::styled(mark, mark_color),
            ];
            if let Some(&n) = threads.get(i).filter(|&&n| n > 0) {
                end.insert(
                    0,
                    Span::styled(
                        format!(" {n} thread{}", if n == 1 { "" } else { "s" }),
                        p.subtext0,
                    ),
                );
            }
            let on = i == current;
            if on {
                frame.render_widget(Line::styled("▌", p.lavender), Rect::new(at.x - 1, y, 1, 1));
            }
            let style = if on {
                Style::new().fg(p.lavender).bold()
            } else {
                Style::new().fg(p.text)
            };
            let mut spans = super::text::pad(
                vec![
                    Span::styled(format!(" {letter} "), color),
                    Span::styled(name.to_owned(), style),
                ],
                width.saturating_sub(super::text::spans_width(&end)),
            );
            spans.extend(end);
            frame.render_widget(Line::from(spans), at);
            self.hits
                .push((at, Hit::Act(Action::Diff(Command::File(i)))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui_gfm::{Options, Theme};

    #[test]
    fn each_heading_counts_the_checklist_under_it_until_the_next() {
        let theme = Theme::mocha();
        let options = Options {
            width: 60,
            theme: &theme,
            repo: None,
        };
        let note = "# Review\n\n- [x] early\n\n## Blockers\n\n### One\n\n- [x] a\n- [ ] b\n\n## Minor\n\n- [x] c\n- [x] d\n";
        let (_, outline) = ratatui_gfm::render_outlined(note, &options);
        let contents = Contents::of_outline(&outline);
        let counts: Vec<(&str, Count)> = contents
            .entries
            .iter()
            .map(|entry| (entry.text.as_str(), entry.count))
            .collect();
        assert_eq!(
            counts,
            [
                ("Review", Count::Tasks { ticked: 1, of: 1 }),
                ("Blockers", Count::None),
                ("One", Count::Tasks { ticked: 1, of: 2 }),
                ("Minor", Count::Tasks { ticked: 2, of: 2 }),
            ]
        );
        assert_eq!((contents.ticked, contents.tasks), (4, 5));
    }

    #[test]
    fn a_patch_lists_its_files_with_the_lines_each_adds_and_takes_away() {
        let theme = Theme::mocha();
        let options = Options {
            width: 60,
            theme: &theme,
            repo: None,
        };
        let patch = "diff --git a/src/pid.rs b/src/pid.rs\n--- a/src/pid.rs\n+++ b/src/pid.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n context\ndiff --git a/tests/gimbal.rs b/tests/gimbal.rs\n--- a/tests/gimbal.rs\t2026-12-01\n+++ b/tests/gimbal.rs\t2026-12-02\n@@ -3 +3,2 @@\n-a\n+b\n+c\n--- a/gone.rs\n+++ /dev/null\n-x\n";
        let page = Page::new(ratatui_gfm::code(patch, "patch", &options), 60, &theme);
        let contents = Contents::of_patch(patch, &page);
        let files: Vec<(&str, Count)> = contents
            .entries
            .iter()
            .map(|entry| (entry.text.as_str(), entry.count))
            .collect();
        let lines = |added, removed| Count::Lines { added, removed };
        assert_eq!(
            files,
            [
                ("src/pid.rs", lines(1, 1)),
                ("tests/gimbal.rs", lines(2, 1)),
                ("gone.rs", lines(0, 1)),
            ]
        );
        let rows: Vec<usize> = contents.entries.iter().map(|entry| entry.item).collect();
        assert!(rows[0] < rows[1] && rows[1] < rows[2], "{rows:?}");
        assert_eq!(page.find("+++ b/tests/gimbal.rs"), [rows[1]]);
    }
}
