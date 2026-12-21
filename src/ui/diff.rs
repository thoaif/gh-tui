//! A pull request's Files tab. Each part keeps its own range, folds and scroll
//! position. All ranges use the same set of GitHub viewed marks.

mod changes;
mod render;

use std::collections::HashSet;
use std::sync::{Arc, mpsc::TryRecvError};

use super::page::Open;
use super::{Action, App, Tone, preview, reader};
use crate::fields::Item;
use crate::model::{ChangedFile, Diff, DiffInfo, ViewedState};
use crate::worker::diffs::{Pending, Reply, Request, Worker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    File(usize),
    StepFile(isize),
    Hunk(bool),
    Thread(bool),
    ToggleThread(usize),
    Fold,
    FoldAll,
    Viewed,
    Split,
    Changes,
    Pick(usize),
    Retry,
}

#[derive(Default)]
pub(super) struct Tab {
    pub top: usize,
    pub picking: Option<usize>,
    pending: Option<Pending>,
    choosing_commit: bool,
    dirty: bool,
    refresh: bool,
    error: Option<String>,
    data: Option<Files>,
    folded: HashSet<usize>,
    expanded: HashSet<usize>,
    built: Option<render::Rows>,
    jump: Option<Jump>,
}

#[derive(Clone, Copy)]
enum Jump {
    File(usize),
    Thread(usize),
    Line(usize),
}

struct Files {
    info: Arc<DiffInfo>,
    all: Arc<Diff>,
    since: Option<Result<Arc<Diff>, String>>,
    range: Range,
}

enum Range {
    All,
    Since,
    Commit(Arc<Diff>),
}

impl Files {
    fn current(&self) -> &Diff {
        match &self.range {
            Range::All => &self.all,
            Range::Since => self
                .since
                .as_ref()
                .and_then(|r| r.as_deref().ok())
                .unwrap_or(&self.all),
            Range::Commit(diff) => diff,
        }
    }

    fn viewed(&self, file: &ChangedFile) -> Option<ViewedState> {
        self.info.viewed.get(&file.path).copied()
    }

    fn count(&self) -> usize {
        self.current()
            .files
            .iter()
            .filter(|f| self.viewed(f) == Some(ViewedState::Viewed))
            .count()
    }
}

impl Tab {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn index(&self) -> usize {
        match (&self.jump, &self.built) {
            (Some(Jump::File(i)), _) => *i,
            (Some(Jump::Thread(index)), Some(rows)) => rows
                .threads
                .iter()
                .find(|t| t.index == *index)
                .map_or_else(|| rows.file_at(self.top), |t| t.file),
            _ => self.built.as_ref().map_or(0, |rows| rows.file_at(self.top)),
        }
    }

    fn file(&self) -> Option<&ChangedFile> {
        if matches!(self.jump, Some(Jump::Line(_))) {
            return None;
        }
        self.built.as_ref()?;
        self.data.as_ref()?.current().files.get(self.index())
    }

    fn reset(&mut self, path: Option<&str>) {
        self.top = 0;
        if !matches!(self.jump, Some(Jump::Line(_))) {
            self.jump = None;
        }
        self.built = None;
        self.folded.clear();
        let Some(data) = &self.data else { return };
        for (i, file) in data.current().files.iter().enumerate() {
            if Some(file.path.as_str()) == path {
                self.jump = Some(Jump::File(i));
            }
            if file.status == "removed"
                || file.additions.saturating_add(file.deletions) > 400
                || data.viewed(file) == Some(ViewedState::Viewed)
            {
                self.folded.insert(i);
            }
        }
    }

    fn receive(&mut self, reply: Reply, active: bool) {
        match reply {
            Reply::All(info, all) => {
                if let Some(data) = &mut self.data
                    && data.info.head == info.head
                    && data.info.base == info.base
                    && data.info.viewer == info.viewer
                    && data.info.review.as_ref().map(|r| &r.oid)
                        == info.review.as_ref().map(|r| &r.oid)
                {
                    if data.info.viewed != info.viewed {
                        self.dirty = true;
                    }
                    data.info = info;
                    return;
                }
                let path = self.file().map(|f| f.path.clone());
                self.data = Some(Files {
                    info,
                    all,
                    since: None,
                    range: Range::All,
                });
                self.expanded.clear();
                self.reset(path.as_deref());
            }
            Reply::Since(diff) => {
                if let Some(data) = &mut self.data {
                    let failed = diff.is_err();
                    data.since = Some(diff);
                    if matches!(data.range, Range::Since) {
                        if failed {
                            data.range = Range::All;
                            self.picking = Some(1);
                        }
                        self.reset(None);
                    }
                }
            }
            Reply::Commit(diff) => {
                if let Some(data) = &mut self.data {
                    data.range = Range::Commit(diff);
                    self.reset(None);
                }
            }
            Reply::Viewed(path, mark) => {
                let current = self.index();
                let Some(data) = &mut self.data else { return };
                Arc::make_mut(&mut data.info).viewed.insert(
                    path.clone(),
                    if mark {
                        ViewedState::Viewed
                    } else {
                        ViewedState::Unviewed
                    },
                );
                let files = &data.current().files;
                if let Some(i) = files.iter().position(|f| f.path == path) {
                    if mark {
                        self.folded.insert(i);
                    } else {
                        self.folded.remove(&i);
                    }
                    let to = if active && current == i && mark {
                        (i + 1..files.len())
                            .chain(0..i)
                            .find(|&n| {
                                matches!(
                                    data.viewed(&files[n]),
                                    Some(ViewedState::Dismissed | ViewedState::Unviewed)
                                )
                            })
                            .unwrap_or(i)
                    } else {
                        current
                    };
                    if current == i && self.jump.is_none() {
                        self.jump = Some(Jump::File(to));
                    }
                    self.dirty = true;
                }
            }
        }
    }

    fn step(&mut self, command: Command) {
        let Some(rows) = &self.built else {
            return;
        };
        let count = rows.files.len();
        if count == 0 {
            return;
        }
        let current = self.index();
        match command {
            Command::File(i) => self.top = rows.files.get(i).copied().unwrap_or(self.top),
            Command::StepFile(by) => {
                self.top = rows.files[current.saturating_add_signed(by).min(count - 1)]
            }
            Command::Hunk(back) => {
                let pos = rows
                    .hunks
                    .partition_point(|&r| r < self.top || (!back && r == self.top));
                let at = if back { pos.checked_sub(1) } else { Some(pos) };
                if let Some(&row) = at.and_then(|i| rows.hunks.get(i)) {
                    self.top = row
                }
            }
            Command::Thread(back) => {
                let mut threads = rows.threads.iter();
                let next = if back {
                    threads.rfind(|t| t.row < self.top).or(rows.threads.last())
                } else {
                    threads.find(|t| t.row > self.top).or(rows.threads.first())
                };
                if let Some(t) = next {
                    let expand = t.resolved && self.expanded.insert(t.index);
                    if self.folded.remove(&t.file) || expand {
                        self.jump = Some(Jump::Thread(t.index));
                    } else {
                        self.top = t.row;
                    }
                }
            }
            Command::ToggleThread(index) => {
                if !self.expanded.insert(index) {
                    self.expanded.remove(&index);
                }
                self.dirty = true;
            }
            Command::Fold | Command::FoldAll => {
                if command == Command::FoldAll {
                    if self.folded.is_empty() {
                        self.folded.extend(0..count)
                    } else {
                        self.folded.clear()
                    }
                } else if !self.folded.remove(&current) {
                    self.folded.insert(current);
                }
                self.jump = Some(Jump::File(current));
                self.dirty = true;
            }
            _ => {}
        }
    }
}

fn poll(pending: &Pending, worker: &mut Option<Worker>) -> Option<Result<Reply, String>> {
    match pending.try_recv() {
        Ok(reply) => Some(reply),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            *worker = None;
            Some(Err("The file reader stopped".into()))
        }
    }
}

impl App {
    /// Allow a headless client to opt into background reads through gh.
    pub fn start_diff_worker(&mut self) {
        self.diffs
            .get_or_insert_with(|| Worker::start(self.repo.clone()));
    }

    pub(super) fn on_diff(&self) -> bool {
        matches!(self.page.as_ref().map(|p| p.open), Some(Open::Diff(_)))
    }

    pub(super) fn invalidate_diff(&mut self, number: u64) {
        if let Some(page) = &mut self.page
            && let Some(part) = page.part_of(number)
        {
            page.diffs[part].dirty = true;
        }
    }

    pub(super) fn refresh_diffs(&mut self) {
        if self.read_only_page() {
            return;
        }
        if let Some(page) = &mut self.page {
            for tab in &mut page.diffs {
                tab.refresh = true;
            }
        }
    }

    pub(super) fn saving_viewed(&self, number: u64) -> bool {
        self.marking.as_ref().is_some_and(|(n, _)| *n == number)
    }

    fn take_viewed(&mut self) {
        let Some((number, pending)) = &self.marking else {
            return;
        };
        let Some(reply) = poll(pending, &mut self.diffs) else {
            return;
        };
        let number = *number;
        self.marking = None;
        match reply {
            Ok(reply) => {
                if let Some(page) = &mut self.page
                    && let Some(part) = page.part_of(number)
                {
                    page.diffs[part].receive(reply, page.open == Open::Diff(part));
                }
            }
            Err(why) => self.toast(format!("Viewed on #{number} failed · {why}"), Tone::Bad),
        }
    }

    pub(super) fn take_diff_events(&mut self) {
        self.take_viewed();
        let Some(page) = &mut self.page else { return };
        let mut message = None;
        for (part, tab) in page.diffs.iter_mut().enumerate() {
            let Some(reply) = tab
                .pending
                .as_ref()
                .and_then(|pending| poll(pending, &mut self.diffs))
            else {
                continue;
            };
            tab.pending = None;
            tab.choosing_commit = false;
            let active = page.open == Open::Diff(part);
            match reply {
                Ok(reply) => tab.receive(reply, active),
                Err(why) if tab.data.is_none() => tab.error = Some(why),
                Err(why) => message = Some(why),
            }
        }
        if let Some(why) = message {
            self.toast(format!("Files: {why} · r retry"), Tone::Bad);
        }
    }

    pub(super) fn open_diff_line(&mut self, index: usize) {
        let Some(page) = &mut self.page else { return };
        let Open::Talk(part) = page.open else { return };
        let tab = &mut page.diffs[part];
        if tab.choosing_commit {
            tab.pending = None;
            tab.choosing_commit = false;
        }
        if let Some(data) = &mut tab.data
            && !matches!(data.range, Range::All)
        {
            data.range = Range::All;
            tab.reset(None);
        }
        tab.jump = Some(Jump::Line(index));
        self.go_to_tab(Open::Diff(part));
    }

    pub(super) fn use_diff_path(&mut self, action: Action) {
        let Some(file) = self
            .page
            .as_ref()
            .and_then(|p| p.diff())
            .and_then(Tab::file)
        else {
            return;
        };
        let path = file.path.clone();
        if action == Action::Copy {
            self.clipboard = Some(path.clone());
            self.toast(format!("Copied {path}"), Tone::Good);
        } else {
            match reader::open_with_system(file.url.as_ref()) {
                Ok(()) => self.toast(format!("Opened {path} on GitHub"), Tone::Good),
                Err(e) => self.toast(e, Tone::Bad),
            }
        }
    }

    pub(super) fn diff_command(&mut self, command: Command) {
        let read_only = self.read_only_page();
        let Some(page) = &mut self.page else { return };
        let Open::Diff(part) = page.open else { return };
        let number = page.talks[part].number();
        let tab = &mut page.diffs[part];
        match command {
            Command::Split => self.split = !self.split,
            Command::Retry => {
                tab.refresh = true;
                tab.error = None;
                if let Some(data) = &mut tab.data
                    && matches!(data.since, Some(Err(_)))
                {
                    data.since = None;
                }
                if !read_only {
                    self.refresh();
                }
            }
            Command::Viewed if !read_only && !tab.busy() && self.marking.is_none() => {
                let Some(data) = &tab.data else { return };
                let Some(file) = tab.file() else { return };
                let Some(mark) = data.viewed(file) else {
                    self.toast(
                        "This file is outside the current pull request".into(),
                        Tone::Info,
                    );
                    return;
                };
                let current = self.rows.iter().find(|r| r.pr.number == number);
                if current.is_none_or(|r| !same_revision(&r.pr, &data.info))
                    || self.viewer != data.info.viewer
                    || tab.refresh
                {
                    self.toast("Pull request changed · r to reload files".into(), Tone::Bad);
                    return;
                }
                if let Some(worker) = &self.diffs {
                    self.marking = Some((
                        number,
                        worker.send(Request::Viewed {
                            number,
                            info: Arc::clone(&data.info),
                            path: file.path.clone(),
                            mark: mark != ViewedState::Viewed,
                        }),
                    ));
                }
            }
            Command::Changes | Command::Pick(_)
                if self.marking.as_ref().is_none_or(|(n, _)| *n != number) =>
            {
                tab.choose(command, self.diffs.as_ref())
            }
            _ => {
                tab.step(command);
                if matches!(command, Command::File(_)) {
                    page.over = false;
                }
            }
        }
    }
}

fn same_revision(pr: &crate::model::Pr, info: &DiffInfo) -> bool {
    pr.head_oid == info.head && (pr.base_oid.is_empty() || pr.base_oid == info.base)
}

#[derive(PartialEq)]
pub(super) enum Entry {
    Folder(String),
    File(usize),
}

impl Entry {
    fn grouped(files: &[ChangedFile]) -> Vec<Self> {
        let mut groups = std::collections::BTreeMap::new();
        for (i, file) in files.iter().enumerate() {
            let dir = file.path.rsplit_once('/').map_or("", |(dir, _)| dir);
            groups.entry(dir).or_insert_with(Vec::new).push(i);
        }
        let mut rows = Vec::new();
        for (dir, group) in groups {
            if !dir.is_empty() {
                rows.push(Self::Folder(format!("{dir}/")));
            }
            rows.extend(group.into_iter().map(Self::File));
        }
        rows
    }
}

pub(super) struct Panel<'a> {
    pub entries: &'a [Entry],
    pub files: &'a [ChangedFile],
    pub info: &'a DiffInfo,
    pub current: usize,
    pub count: usize,
    pub threads: &'a [usize],
}

impl Tab {
    pub fn panel(&self) -> Option<Panel<'_>> {
        let data = self.data.as_ref()?;
        let rows = self.built.as_ref()?;
        Some(Panel {
            entries: &rows.entries,
            files: &data.current().files,
            info: &data.info,
            current: self.index(),
            count: rows.viewed,
            threads: &rows.counts,
        })
    }
}
