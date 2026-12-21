use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::{collections::HashMap, rc::Rc};

use super::{
    Action, App, ChangedFile, Command, Item, Jump, Range, Request, Tab, ViewedState, preview,
    same_revision,
};
use crate::ui::{
    Hit, hunk,
    text::{pad, spans_width},
    theme::Palette,
};

pub(super) struct Rows {
    width: u16,
    light: bool,
    split: bool,
    lines: Vec<Rc<Line<'static>>>,
    // Folding a file or expanding a thread keeps the other hunks' syntax colours.
    code: HashMap<(usize, usize), Vec<hunk::CodeRow>>,
    pub viewed: usize,
    summary: String,
    pub files: Vec<usize>,
    pub hunks: Vec<usize>,
    pub threads: Vec<ThreadRow>,
    pub counts: Vec<usize>,
    pub entries: Vec<super::Entry>,
}

pub(super) struct ThreadRow {
    pub row: usize,
    pub index: usize,
    pub file: usize,
    pub resolved: bool,
}

impl Rows {
    pub fn file_at(&self, top: usize) -> usize {
        self.files
            .partition_point(|&row| row <= top)
            .saturating_sub(1)
    }
}

impl Tab {
    pub fn sticky(&self) -> bool {
        self.built
            .as_ref()
            .and_then(|r| r.files.get(self.index()))
            .is_some_and(|&row| row < self.top)
    }

    pub fn find(&self, query: &str) -> Vec<usize> {
        let Some(rows) = &self.built else {
            return Vec::new();
        };
        let query = query.to_lowercase();
        rows.lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                line.to_string()
                    .to_lowercase()
                    .contains(&query)
                    .then_some(i)
            })
            .collect()
    }

    pub fn title(&self, talk: &preview::Preview) -> Option<String> {
        let Item::Pr(row) = talk.item() else {
            return None;
        };
        let label = match &self.data {
            Some(data) if !matches!(data.range, Range::All) => {
                let diff = data.current();
                format!("{:.7}..{:.7}", diff.base, diff.head)
            }
            _ => format!("{}...{}", row.pr.base, row.pr.head),
        };
        Some(format!(" {label} "))
    }

    fn build(
        &mut self,
        app: &App,
        talk: &preview::Preview,
        width: u16,
        p: &Palette,
        light: bool,
        split: bool,
    ) -> bool {
        let Some(data) = &self.data else { return false };
        let same_layout = self
            .built
            .as_ref()
            .is_some_and(|r| r.width == width && r.light == light && r.split == split);
        if same_layout && !self.dirty && self.jump.is_none() {
            return false;
        }
        self.dirty = false;
        let diff = data.current();
        let code = if same_layout {
            std::mem::take(&mut self.built.as_mut().unwrap().code)
        } else {
            HashMap::new()
        };
        let same = matches!(talk.item(),Item::Pr(row) if same_revision(&row.pr,&data.info));
        let threads: Vec<_> = talk
            .conversation()
            .into_iter()
            .flat_map(preview::threads)
            .enumerate()
            .filter(|(_, t)| {
                same && !t.outdated
                    && t.line.is_some()
                    && if t.left {
                        matches!(data.range, Range::All)
                    } else {
                        diff.head == data.info.head
                    }
            })
            .collect();
        if let Some(Jump::Line(index)) = self.jump
            && let Some((_, t)) = threads.iter().find(|(i, _)| *i == index)
            && let Some(file) = diff.files.iter().position(|f| f.path == t.path)
        {
            self.folded.remove(&file);
            self.expanded.insert(index);
        }
        let theme = preview::gfm_theme(p, !light, app.truecolor);
        let mut rows = Rows {
            width,
            light,
            split,
            lines: Vec::new(),
            code,
            viewed: data.count(),
            summary: stats(diff),
            files: Vec::new(),
            hunks: Vec::new(),
            threads: Vec::new(),
            counts: Vec::new(),
            entries: super::Entry::grouped(&diff.files),
        };
        for (i, file) in diff.files.iter().enumerate() {
            let at = rows.lines.len();
            rows.files.push(at);
            let folded = self.folded.contains(&i);
            rows.lines
                .push(file_bar(file, folded, data.viewed(file), width as usize, p).into());
            let here: Vec<_> = threads
                .iter()
                .copied()
                .filter(|(_, t)| t.path == file.path)
                .collect();
            let first_thread = rows.threads.len();
            let two = split && !matches!(file.status.as_str(), "added" | "removed");
            for (j, h) in file.hunks.iter().enumerate() {
                if folded {
                    for (index, t) in &here {
                        if h.lines
                            .iter()
                            .any(|line| t.line == if t.left { line.old } else { line.new })
                        {
                            rows.threads.push(ThreadRow {
                                row: at,
                                index: *index,
                                file: i,
                                resolved: t.resolved,
                            });
                        }
                    }
                    continue;
                }
                rows.hunks.push(rows.lines.len());
                let lines = rows
                    .code
                    .entry((i, j))
                    .or_insert_with(|| hunk::rows(h, &file.path, width as usize, two, p, &theme));
                for code in lines.iter() {
                    rows.lines.push(Rc::clone(&code.line));
                    for &(index, t) in &here {
                        if t.line != if t.left { code.old } else { code.new } {
                            continue;
                        }
                        rows.threads.push(ThreadRow {
                            row: rows.lines.len(),
                            index,
                            file: i,
                            resolved: t.resolved,
                        });
                        let indent = (if two { 6 } else { 10 }).min(width / 4);
                        let lines = app.diff_thread(
                            t,
                            width - indent,
                            p,
                            &theme,
                            self.expanded.contains(&index),
                        );
                        for mut line in lines {
                            line.spans.insert(0, Span::raw(" ".repeat(indent as usize)));
                            rows.lines.push(line.into());
                        }
                    }
                }
            }
            rows.counts.push(
                rows.threads[first_thread..]
                    .iter()
                    .filter(|t| !t.resolved)
                    .count(),
            );
        }
        match self.jump.take() {
            Some(Jump::File(index)) => self.top = rows.files.get(index).copied().unwrap_or(0),
            Some(jump @ (Jump::Thread(index) | Jump::Line(index))) => {
                if let Some(t) = rows.threads.iter().find(|t| t.index == index) {
                    self.top = if matches!(jump, Jump::Line(_)) {
                        t.row.saturating_sub(1)
                    } else {
                        t.row
                    };
                }
            }
            None => {
                if let Some(previous) = &self.built {
                    let i = previous.file_at(self.top);
                    if let Some(start) = rows.files.get(i)
                        && self.top != usize::MAX
                    {
                        let end = rows.files.get(i + 1).copied().unwrap_or(rows.lines.len());
                        self.top = start
                            .saturating_add(self.top - previous.files[i])
                            .min(end - 1);
                    }
                }
            }
        }
        self.built = Some(rows);
        true
    }
}

impl App {
    pub(in crate::ui) fn render_diff(
        &mut self,
        frame: &mut Frame,
        part: usize,
        area: Rect,
        p: &Palette,
        light: bool,
    ) -> (usize, usize) {
        if self.live {
            self.start_diff_worker()
        }
        let page = self.page.as_mut().unwrap();
        let number = page.talks[part].number();
        let mut tab = std::mem::take(&mut page.diffs[part]);
        if (tab.data.is_none() || tab.refresh)
            && !tab.busy()
            && tab.error.is_none()
            && let Some(worker) = &self.diffs
        {
            tab.pending = Some(worker.send(Request::All(number)));
            tab.refresh = false;
        }
        let split = self.split && area.width.saturating_add(4) >= 120;
        let result = if tab
            .data
            .as_ref()
            .is_some_and(|d| matches!(d.range, Range::Since) && d.since.is_none())
        {
            frame.render_widget(Line::styled("Reading comparison…", p.overlay1), area);
            (0, 0)
        } else if tab.data.is_none() {
            let line = if let Some(why) = &tab.error {
                Line::styled(
                    format!("r retry · Could not read files of #{number} · {why}"),
                    p.red,
                )
            } else {
                Line::styled(format!("Reading files of #{number}…"), p.overlay1)
            };
            frame.render_widget(line, area);
            (0, 0)
        } else {
            let talk = &self.page.as_ref().unwrap().talks[part];
            if tab.build(self, talk, area.width, p, light, split) {
                self.page.as_mut().unwrap().clear_matches();
            }
            self.paint_diff(frame, &mut tab, area, p, number)
        };
        self.page.as_mut().unwrap().diffs[part] = tab;
        result
    }

    fn paint_diff(
        &mut self,
        frame: &mut Frame,
        tab: &mut Tab,
        area: Rect,
        p: &Palette,
        number: u64,
    ) -> (usize, usize) {
        let (Some(data), Some(rows)) = (&tab.data, &tab.built) else {
            return (0, 0);
        };
        let line = |y| Rect {
            y,
            height: 1,
            ..area
        };
        let w = area.width as usize;
        let diff = data.current();
        let name = match data.range {
            Range::All => format!("All {}", commits(diff.commits)),
            Range::Since => format!("Since your review  ·  {}", commits(diff.commits)),
            Range::Commit(_) => format!("Commit {:.7}", diff.head),
        };
        let stats = if self.saving_viewed(number) {
            "Saving Viewed on GitHub…".into()
        } else if tab.choosing_commit {
            "Reading commit…".into()
        } else {
            format!("{name}  ·  {}", rows.summary)
        };
        let view = if rows.split { "split" } else { "unified" };
        let right = format!("{view}  ·  {} of {} viewed", rows.viewed, diff.files.len());
        let left = pad(
            vec![Span::styled(stats, p.text)],
            w.saturating_sub(right.len() + 1),
        );
        let mut head = Line::from(left);
        head.push_span(Span::styled(format!(" {right}"), p.subtext0));
        frame.render_widget(head, line(area.y));
        if area.height < 2 {
            return (0, 0);
        }
        frame.render_widget(Line::styled("━".repeat(w), p.surface1), line(area.y + 1));
        if area.height < 3 {
            return (0, 0);
        }
        if rows.lines.is_empty() {
            frame.render_widget(
                Line::styled("No files changed in this range.", p.overlay1),
                line(area.y + 2),
            );
            return (0, 0);
        }
        let height = usize::from(area.height - 2);
        let mut bottom = rows.lines.len().saturating_sub(height);
        if bottom > rows.files[rows.file_at(bottom)] {
            bottom = (bottom + 1).min(rows.lines.len() - 1);
        }
        // File and thread jumps can put the last bar at the top. End shows a full page.
        tab.top = if tab.top == usize::MAX {
            bottom
        } else {
            tab.top.min(rows.lines.len() - 1)
        };
        let sticky = rows.files[tab.index()];
        let visible = (sticky < tab.top)
            .then_some(sticky)
            .into_iter()
            .chain(tab.top..rows.lines.len());
        for (y, r) in (area.y + 2..area.bottom()).zip(visible) {
            let at = line(y);
            frame.render_widget(rows.lines[r].as_ref(), at);
            if let Some(t) = rows
                .threads
                .iter()
                .find(|t| t.row == r && t.resolved && rows.files[t.file] != r)
            {
                self.hit(at, Hit::Act(Action::Diff(Command::ToggleThread(t.index))));
            }
        }
        (tab.top, bottom)
    }
}

pub(super) fn commits(n: usize) -> String {
    format!("{n} commit{}", if n == 1 { "" } else { "s" })
}

pub(super) fn stats(diff: &crate::model::Diff) -> String {
    let count = diff.files.len();
    let added: u64 = diff.files.iter().map(|f| u64::from(f.additions)).sum();
    let removed: u64 = diff.files.iter().map(|f| u64::from(f.deletions)).sum();
    let partial = if diff.truncated { "first " } else { "" };
    format!(
        "+{added} −{removed} in {partial}{count} file{}",
        if count == 1 { "" } else { "s" }
    )
}

fn file_bar(
    file: &ChangedFile,
    folded: bool,
    viewed: Option<ViewedState>,
    width: usize,
    p: &Palette,
) -> Line<'static> {
    let mut name = match &file.old_path {
        Some(old) => format!("{old} → {}", file.path),
        None => file.path.clone(),
    };
    match file.status.as_str() {
        "added" => name.push_str("  new file"),
        "removed" => name.push_str("  deleted"),
        _ => {}
    }
    let missing = file.hunks.is_empty();
    let mut left = vec![
        Span::styled(
            if missing {
                "  "
            } else if folded {
                "▸ "
            } else {
                "▾ "
            },
            p.lavender,
        ),
        Span::styled(name, Style::new().fg(p.text).bold()),
    ];
    if missing {
        left.push(Span::styled("  Binary or no patch", p.peach));
    }
    if viewed == Some(ViewedState::Dismissed) {
        left.push(Span::styled("  changed since last view", p.yellow));
    }
    let mut right = vec![
        Span::styled(format!(" +{}", file.additions), p.green),
        Span::styled(format!(" −{} ", file.deletions), p.red),
    ];
    let n = u64::from(file.additions);
    let total = n + u64::from(file.deletions);
    let squares = (n * 5 + total / 2) / total.max(1);
    if width > 50 {
        right.push(Span::styled("▮".repeat(squares as usize), p.green));
        right.push(Span::styled(
            "▮".repeat((5 - squares) as usize),
            if total == 0 { p.surface2 } else { p.red },
        ));
    }
    if let Some(mark) = viewed {
        right.push(if mark == ViewedState::Viewed {
            Span::styled("  [✓] Viewed", p.green)
        } else {
            Span::styled("  [ ] Viewed", p.subtext0)
        });
    }
    let mut spans = pad(left, width.saturating_sub(spans_width(&right)));
    spans.extend(right);
    Line::from(spans).style(Style::new().bg(p.surface0))
}
