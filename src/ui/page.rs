//! The page of a pull request, an issue or a unit of work: `p` opens it in place of the
//! list, and Esc goes back to the same row.
//!
//! Each part has a conversation, a Files tab for a pull request, then its plugin files.
//! The side panel shows details, changed files or a note's contents. On narrow screens
//! Enter opens it over the page. Plugins supply their files in the background.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType};

use super::bars::{Hint, put_line};
use super::detail::PanelAction;
use super::diff::{self, Command};
use super::neovim::Drawer;
use super::preview::{Got, Preview};
use super::reader::FileTab;
use super::tab::Id;
use super::text::{truncate, width as text_width};
use super::theme::Palette;
use super::unit;
use super::{Action, App, Hit, ItemKind, SIDE_DETAIL_FROM, Tone};
use crate::config::Theme;
use crate::fields::Item;
use crate::plugins::{self, About};
use crate::records::Kind;

/// The room the count of the tabs cut off at one end of the tab row takes.
const CUT_OFF: usize = 5;
/// Between two tabs of the tab row.
const BETWEEN: &str = " │ ";
/// Before the first tab of each part after the first.
const NEXT_PART: &str = " ┃ ";

/// An open page.
pub(super) struct Page {
    /// What it was opened on: an item, or a unit.
    pub(super) on: Id,
    /// The conversation of each part, the issues first: one for an item alone.
    pub(super) talks: Vec<Preview>,
    pub(super) diffs: Vec<diff::Tab>,
    /// The files plugins named, each kept for a part, in the order the tab row shows them.
    pub(super) files: Vec<FileTab>,
    pub(super) open: Open,
    /// The first tab the tab row shows.
    first: usize,
    /// Latte instead of Mocha.
    pub(super) light: bool,
    /// Enter hid the details beside the open tab.
    hidden: bool,
    /// Enter showed the details over the page, on a narrow terminal.
    pub(super) over: bool,
    /// The last frame had room for the details beside the open tab.
    wide: bool,
    /// How many rows of the open tab the last frame showed, for paging.
    rows: usize,
    /// The list's details' place, to go back to.
    list_scroll: u16,
    /// A search of the open tab, from `/`.
    search: Option<Search>,
    /// The Neovim that draws the notes, when the config names one.
    pub(super) drawer: Option<Drawer>,
}

/// A search of the open tab.
struct Search {
    query: String,
    /// The query is being typed in the key bar.
    typing: bool,
    /// The rows of the open tab that hold the query.
    found: Vec<usize>,
    /// The place in `found` of the row gone to.
    at: usize,
}

/// A tab of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Open {
    /// A part's conversation, by its place.
    Talk(usize),
    /// The changed files of a pull request.
    Diff(usize),
    /// A file, by its place in [`Page::files`].
    File(usize),
}

impl Page {
    pub(super) fn clear_matches(&mut self) {
        if self.search.as_ref().is_some_and(|s| !s.typing) {
            self.search = None;
        }
    }

    pub(super) fn diff(&self) -> Option<&diff::Tab> {
        let Open::Diff(part) = self.open else {
            return None;
        };
        self.diffs.get(part)
    }

    pub(super) fn diff_mut(&mut self) -> Option<&mut diff::Tab> {
        let Open::Diff(part) = self.open else {
            return None;
        };
        self.diffs.get_mut(part)
    }

    /// The tabs in display order.
    pub(super) fn tabs(&self) -> Vec<Open> {
        let mut tabs = Vec::with_capacity(self.talks.len() * 2 + self.files.len());
        for part in 0..self.talks.len() {
            tabs.push(Open::Talk(part));
            if self.talks[part].is_pull() {
                tabs.push(Open::Diff(part));
            }
            let files = self.files.iter().enumerate();
            tabs.extend(
                files
                    .filter(|(_, file)| file.part == part)
                    .map(|(i, _)| Open::File(i)),
            );
        }
        tabs
    }

    /// The part the open tab is kept for.
    pub(super) fn open_part(&self) -> usize {
        match self.open {
            Open::Talk(part) | Open::Diff(part) => part,
            Open::File(index) => self.files[index].part,
        }
    }

    /// The item the open tab is kept for.
    pub(super) fn open_id(&self) -> Id {
        self.talks[self.open_part()].id()
    }

    pub(super) fn open_file_mut(&mut self) -> Option<&mut FileTab> {
        match self.open {
            Open::File(index) => self.files.get_mut(index),
            Open::Talk(_) | Open::Diff(_) => None,
        }
    }

    pub(super) fn open_file(&self) -> Option<&FileTab> {
        match self.open {
            Open::File(index) => self.files.get(index),
            Open::Talk(_) | Open::Diff(_) => None,
        }
    }

    fn open_talk_mut(&mut self) -> Option<&mut Preview> {
        match self.open {
            Open::Talk(part) => self.talks.get_mut(part),
            Open::Diff(_) | Open::File(_) => None,
        }
    }

    /// The numbers of the parts, in their order.
    pub(super) fn numbers(&self) -> Vec<u64> {
        self.talks.iter().map(Preview::number).collect()
    }

    /// The place of the part that is item `number`.
    pub(super) fn part_of(&self, number: u64) -> Option<usize> {
        self.talks.iter().position(|talk| talk.number() == number)
    }

    /// Every page of the page's tabs that is made, with the keys of its pictures.
    pub(super) fn pages(&mut self) -> impl Iterator<Item = (&mut ratatui_gfm::Page, &[String])> {
        let talks = self.talks.iter_mut().filter_map(Preview::page);
        talks.chain(self.files.iter_mut().filter_map(FileTab::page))
    }

    pub(super) fn go(&mut self, to: Open) {
        let exists = match to {
            Open::Talk(part) => part < self.talks.len(),
            Open::Diff(part) => self.talks.get(part).is_some_and(Preview::is_pull),
            Open::File(index) => index < self.files.len(),
        };
        if exists {
            self.open = to;
        }
    }

    /// Goes to tab `place` of the tab row.
    fn go_to_place(&mut self, place: usize) {
        if let Some(&tab) = self.tabs().get(place) {
            self.open = tab;
        }
    }

    fn step(&mut self, by: isize) {
        let tabs = self.tabs();
        let at = tabs.iter().position(|&tab| tab == self.open).unwrap_or(0);
        let next = (at as isize + by).rem_euclid(tabs.len() as isize) as usize;
        self.open = tabs[next];
    }

    /// Goes to the conversation of the part `by` parts on.
    fn step_part(&mut self, by: isize) {
        let count = self.talks.len() as isize;
        let next = (self.open_part() as isize + by).rem_euclid(count) as usize;
        self.open = Open::Talk(next);
    }

    fn top(&self) -> usize {
        match self.open {
            Open::Talk(part) => self.talks[part].top,
            Open::Diff(part) => self.diffs[part].top,
            Open::File(index) => self.files[index].top,
        }
    }

    fn scroll(&mut self, by: isize) {
        self.scroll_to(self.top().saturating_add_signed(by));
    }

    /// Scrolls the open tab to row `to`. A section a file went to is no longer marked.
    fn scroll_to(&mut self, to: usize) {
        match self.open {
            Open::Talk(part) => self.talks[part].top = to,
            Open::Diff(part) => self.diffs[part].top = to,
            Open::File(index) => {
                let file = &mut self.files[index];
                file.top = to;
                file.pinned = None;
            }
        }
    }

    /// The open tab's page, when it is made.
    fn open_page(&self) -> Option<&ratatui_gfm::Page> {
        match self.open {
            Open::Talk(part) => self.talks[part].built(),
            Open::Diff(_) => None,
            Open::File(index) => self.files[index].built(),
        }
    }

    /// Goes to the next section of the open file, or `back` to the one it is in, unless it
    /// is at its start, else the one before.
    fn step_section(&mut self, back: bool) {
        let Open::File(index) = self.open else {
            return;
        };
        let file = &mut self.files[index];
        let (Some(page), Some(contents)) = (file.built(), file.contents()) else {
            return;
        };
        let count = contents.entries.len();
        let Some(now) = file.section() else {
            return;
        };
        let start = page.row_of(contents.entries[now].item);
        let next = if !back {
            (now + 1).min(count - 1)
        } else if file.pinned.is_none() && file.top > start {
            now
        } else {
            now.saturating_sub(1)
        };
        file.go_to_section(next);
    }

    /// Goes to the next match of the search, or the one before.
    fn step_match(&mut self, by: isize) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.found.is_empty() {
            return;
        }
        let count = search.found.len() as isize;
        search.at = (search.at as isize + by).rem_euclid(count) as usize;
        let row = search.found[search.at];
        self.scroll_to(row);
    }

    /// Searches the open tab for the query typed, from its first row down.
    fn run_search(&mut self) {
        let top = self.top();
        let found = match (&self.search, self.open_page()) {
            (Some(search), Some(page)) => page.find(&search.query),
            (Some(search), None) => self
                .diff()
                .map_or_else(Vec::new, |tab| tab.find(&search.query)),
            _ => Vec::new(),
        };
        let Some(search) = &mut self.search else {
            return;
        };
        search.typing = false;
        search.at = found.iter().position(|&row| row >= top).unwrap_or(0);
        search.found = found;
        if let Some(&row) = search.found.get(search.at) {
            self.scroll_to(row);
        }
    }

    /// The first file of `part` that `plugin` named, or of any plugin.
    fn first_file(&self, part: usize, plugin: Option<usize>) -> Option<usize> {
        self.files
            .iter()
            .position(|file| file.part == part && plugin.is_none_or(|p| file.plugin == p))
    }

    /// Puts `tabs`, from plugin `plugin`, in place of the files it named before. A tab goes
    /// to the part its `number` names, else to part `fallback`; a tab naming an item that
    /// is not on the page is left out. A file that stays keeps its place.
    pub(super) fn merge(&mut self, plugin: usize, tabs: Vec<plugins::ReaderTab>, fallback: usize) {
        let open = self.open_file().map(|file| (file.path.clone(), file.part));
        let (mut old, kept): (Vec<FileTab>, Vec<FileTab>) = std::mem::take(&mut self.files)
            .into_iter()
            .partition(|file| file.plugin == plugin);
        self.files = kept;
        for tab in tabs {
            let part = match tab.number {
                Some(number) => match self.part_of(number) {
                    Some(part) => part,
                    None => continue,
                },
                None => fallback,
            };
            let same = old
                .iter()
                .position(|file| file.path == tab.path && file.part == part);
            let file = match same {
                Some(at) => {
                    let mut file = old.remove(at);
                    file.label = tab.label;
                    file
                }
                None => FileTab::new(tab, part, plugin),
            };
            self.files.push(file);
        }
        // Each part's files, in the order the plugins load, each plugin's in its order.
        self.files.sort_by_key(|file| (file.part, file.plugin));
        if let Some((path, part)) = open {
            let found = self
                .files
                .iter()
                .position(|file| file.path == path && file.part == part);
            self.open = found.map_or(Open::Talk(part), Open::File);
        }
    }

    /// What tab `tab` is called in the tab row, without its key.
    fn label(&self, tab: Open) -> String {
        match tab {
            Open::Talk(part) => format!("#{}", self.talks[part].number()),
            Open::Diff(part) => self.talks[part].conversation().map_or_else(
                || "Files".to_owned(),
                |talk| format!("Files {}", talk.changed_files),
            ),
            Open::File(index) => self.files[index].label.clone(),
        }
    }

    /// What the tab at `place` is called in the tab row: its key, when it has one, and its
    /// label.
    fn name(&self, place: usize, tab: Open) -> String {
        let label = self.label(tab);
        if place < 9 {
            format!("{} {label}", place + 1)
        } else {
            label
        }
    }

    /// The tabs the tab row shows, from the first to the one before the last, in `width`
    /// columns, with the open one among them. It slides only as far as it must.
    fn shown_tabs(&mut self, width: usize) -> (usize, usize) {
        let tabs = self.tabs();
        let count = tabs.len();
        let gap = text_width(BETWEEN);
        let widths: Vec<usize> = tabs
            .iter()
            .enumerate()
            .map(|(place, &tab)| text_width(&self.name(place, tab)) + gap)
            .collect();
        let open = tabs.iter().position(|&tab| tab == self.open).unwrap_or(0);
        if widths.iter().sum::<usize>() <= width + gap {
            self.first = 0;
            return (0, count);
        }
        let end_from = |first: usize| {
            let room = width.saturating_sub(if first > 0 { CUT_OFF } else { 0 });
            let mut used = 0;
            let mut end = first;
            while end < count {
                let cut = if end + 1 < count { CUT_OFF } else { 0 };
                if used + widths[end] > room.saturating_sub(cut) + gap {
                    break;
                }
                used += widths[end];
                end += 1;
            }
            end.max(first + 1)
        };
        let mut first = self.first.min(open);
        while end_from(first) <= open {
            first += 1;
        }
        self.first = first;
        (first, end_from(first))
    }
}

impl App {
    /// Opens the page of the selected item, or of the selected unit, on the conversation of
    /// the part in focus.
    pub(super) fn open_page(&mut self) {
        let Some(selected) = self.here().selected.filter(|&id| self.exists(id)) else {
            return;
        };
        let Some((parts, focus)) = self.parts_of(selected) else {
            return;
        };
        let talks: Vec<Preview> = parts.iter().filter_map(|&id| self.talk_of(id)).collect();
        if talks.is_empty() {
            self.toast(
                format!("Nothing of {} is open to show", selected.key),
                Tone::Info,
            );
            return;
        }
        self.show_page(selected, talks, None);
        if let Some(page) = &mut self.page
            && let Some(part) = focus.and_then(|focus| page.part_of(focus.key.number()?))
        {
            page.open = Open::Talk(part);
        }
        self.page_moved();
    }

    /// The parts a page of `id` has, the issues first, and the part in focus.
    fn parts_of(&self, id: Id) -> Option<(Vec<Id>, Option<Id>)> {
        if id.kind != ItemKind::Unit {
            return Some((vec![id], None));
        }
        let all = self.parts();
        let unit = all.iter().find(|parts| parts.unit.key() == id.key)?;
        let issues = unit.issues.iter().map(|row| Id::issue(row.issue.number));
        let prs = unit.prs.iter().map(|row| Id::pr(row.pr.number));
        Some((issues.chain(prs).collect(), self.focus(unit)))
    }

    pub(super) fn read_only_page(&self) -> bool {
        self.alone || self.repo_search.is_some()
    }

    /// Shows the page on `on`, with the conversations `talks`, and asks each plugin with a
    /// `preview` for its files, but for plugin `asked`, whose files are here already.
    pub(super) fn show_page(&mut self, on: Id, talks: Vec<Preview>, asked: Option<usize>) {
        self.help_open = false;
        self.searching = false;
        let list_scroll = std::mem::take(&mut self.detail_scroll);
        self.page = Some(Page {
            on,
            diffs: talks.iter().map(|_| diff::Tab::default()).collect(),
            talks,
            files: Vec::new(),
            open: Open::Talk(0),
            first: 0,
            light: self.preview_light,
            hidden: false,
            over: false,
            wide: true,
            rows: 0,
            list_scroll,
            search: None,
            drawer: None,
        });
        if self.repo_search.is_some() {
            return;
        }
        self.start_neovim();
        for index in 0..self.plugins.len() {
            if Some(index) != asked && self.plugins[index].plugin.preview.is_some() {
                self.ask_for_files(index);
            }
        }
    }

    /// Asks plugin `index` for the files of the page, with its `preview` action, in the
    /// background and beside its other calls. Its answer comes back with a tag of its own,
    /// so that it is told from the same action run by a key.
    fn ask_for_files(&mut self, index: usize) {
        let Some(action) = self.plugins[index].plugin.preview.clone() else {
            return;
        };
        let (Some(about), Some(on)) = (self.page_about(index), self.page.as_ref().map(|p| p.on))
        else {
            return;
        };
        self.last_tag += 1;
        let tag = self.last_tag;
        self.preview_calls.push((tag, index, on));
        let mut items = self.sent(index, &about.numbers);
        items.focus = about.focus;
        let input = plugins::request(&self.repo, &action, &items, None, None);
        match &self.host {
            Some(host) => host.call_now(index, &action, about, input, tag),
            None => {
                let reply = plugins::run(&self.plugins[index].plugin, &action, &input)
                    .map_err(|e| format!("{e:#}"));
                self.answer(plugins::Answer {
                    plugin: index,
                    action,
                    about,
                    tag,
                    reply,
                });
            }
        }
    }

    /// Takes plugin `index`'s answer to the call that asked for the files of a page on
    /// `on`: its files join that page while it is open. Its message, its data and anything
    /// else it says are left: the page asked, not the person. A failure is told once a
    /// session, and the page works on without the plugin's files.
    pub(super) fn preview_answered(
        &mut self,
        index: usize,
        on: Id,
        about: &About,
        reply: Result<plugins::Reply, String>,
    ) {
        let reader = match reply {
            Ok(reply) => reply.reader,
            Err(e) => {
                let installed = &mut self.plugins[index];
                if !installed.preview_failed {
                    installed.preview_failed = true;
                    let name = installed.plugin.name.clone();
                    self.toast(format!("Plugin {name}: {e}"), Tone::Bad);
                }
                return;
            }
        };
        if self.repo_search.is_some() {
            return;
        }
        let Some(page) = self.page.as_mut().filter(|page| page.on == on) else {
            return;
        };
        if let Some(reader) = reader {
            let focus = about.focus.or(about.numbers.first().copied());
            let fallback = focus.and_then(|focus| page.part_of(focus)).unwrap_or(0);
            page.merge(index, reader.tabs, fallback);
        }
    }

    pub(super) fn step_page(&mut self, by: isize) {
        if let Some(page) = &mut self.page {
            page.step(by);
        }
        self.page_moved();
    }

    pub(super) fn step_page_part(&mut self, by: isize) {
        if let Some(page) = &mut self.page {
            page.step_part(by);
        }
        self.page_moved();
    }

    /// What plugin `index` is sent about the page, as its key would send it: every part it
    /// acts on, with the part of the open tab, when it asks for whole units, else the part
    /// of the open tab alone. `None` when it acts on none of them.
    fn page_about(&self, index: usize) -> Option<About> {
        let page = self.page.as_ref()?;
        let plugin = &self.plugins[index].plugin;
        let acts_on = |id: Id| match id.kind {
            ItemKind::Issue => plugin.acts_on(Kind::Issue),
            _ => plugin.acts_on(Kind::Pr),
        };
        let open = page.open_id();
        if plugin.whole_units {
            let ids = page.talks.iter().map(Preview::id);
            let numbers: Vec<u64> = ids
                .filter(|&id| acts_on(id))
                .filter_map(|id| id.key.number())
                .collect();
            let focus = open.key.number().filter(|focus| numbers.contains(focus));
            let focus = focus.or(numbers.first().copied());
            return (!numbers.is_empty()).then_some(About {
                focus,
                ..About::from(numbers)
            });
        }
        let number = open.key.number()?;
        acts_on(open).then(|| About::from(vec![number]))
    }

    /// Takes the files a plugin answered with: the files of the open page, when it is
    /// about the page, else a page of its own on the item they are about. A key's answer
    /// goes to the first file of the part in focus.
    pub(super) fn take_files(&mut self, index: usize, about: &About, reader: plugins::Reader) {
        let on_page = self.page.as_ref().is_some_and(|page| {
            let numbers = page.numbers();
            !about.numbers.is_empty() && about.numbers.iter().all(|n| numbers.contains(n))
        });
        if !on_page {
            let Some(on) = self.page_on(about) else {
                return;
            };
            let Some((parts, _)) = self.parts_of(on) else {
                return;
            };
            let talks: Vec<Preview> = parts.iter().filter_map(|&id| self.talk_of(id)).collect();
            if talks.is_empty() {
                return;
            }
            self.page = None;
            self.show_page(on, talks, Some(index));
        }
        let Some(page) = &mut self.page else {
            return;
        };
        let focus = about.focus.or(about.numbers.first().copied());
        let focus = focus.and_then(|focus| page.part_of(focus));
        let fallback = focus.unwrap_or_else(|| page.open_part());
        page.merge(index, reader.tabs, fallback);
        let first = page
            .first_file(fallback, Some(index))
            .or_else(|| page.files.iter().position(|file| file.plugin == index));
        match first {
            Some(first) => page.open = Open::File(first),
            None if !on_page => page.open = Open::Talk(fallback),
            None => {}
        }
        self.page_moved();
    }

    /// The item, or the unit, a page for an answer about `about` goes on.
    fn page_on(&self, about: &About) -> Option<Id> {
        let focus = about.focus.or(about.numbers.first().copied())?;
        let id = if self.row(focus).is_some() {
            Id::pr(focus)
        } else {
            self.issue_row(focus).map(|_| Id::issue(focus))?
        };
        match self.here().selected {
            Some(unit) if unit.kind == ItemKind::Unit => {
                let all = self.parts();
                let has = all.iter().any(|parts| {
                    parts.unit.key() == unit.key && unit::focusable(parts).contains(&id)
                });
                Some(if has { unit } else { id })
            }
            _ => Some(id),
        }
    }

    /// After the open tab changed: a search ends, and the details follow the part it is
    /// kept for.
    fn page_moved(&mut self) {
        let Some(page) = &mut self.page else {
            return;
        };
        page.search = None;
        page.over = false;
        if page.on.kind != ItemKind::Unit {
            return;
        }
        let part = page.open_id();
        if self.here().focus != Some(part) {
            self.here_mut().focus = Some(part);
            self.focus_moved = true;
        }
    }

    pub(super) fn close_page(&mut self) {
        if let Some(page) = self.page.take() {
            self.detail_scroll = page.list_scroll;
        }
        self.quit |= self.alone;
    }

    pub(super) fn go_to_tab(&mut self, to: Open) {
        if let Some(page) = &mut self.page {
            page.go(to);
        }
        self.page_moved();
    }

    /// Goes to entry `index` of the open file's contents. Over a narrow page, the contents
    /// close, so that the note shows.
    pub(super) fn go_to_section(&mut self, index: usize) {
        let line = self.page.as_ref().and_then(|page| {
            let contents = page.open_file()?.contents()?;
            Some(contents.entries.get(index)?.line)
        });
        if let Some(line) = line
            && self.neovim_go_to(line)
        {
            return;
        }
        if let Some(page) = &mut self.page
            && let Open::File(file) = page.open
        {
            page.files[file].go_to_section(index);
            page.over &= page.wide;
        }
    }

    pub(super) fn toggle_page_details(&mut self) {
        if let Some(page) = &mut self.page {
            if page.wide {
                page.hidden = !page.hidden;
            } else {
                page.over = !page.over;
            }
        }
    }

    pub(super) fn toggle_page_theme(&mut self) {
        if let Some(page) = &mut self.page {
            page.light = !page.light;
            self.preview_light = page.light;
            self.neovim_background(self.preview_light);
        }
    }

    /// Unfolds a pull request's resolved threads and what bots wrote, or folds them again.
    pub(super) fn toggle_unfolded(&mut self) {
        if let Some(talk) = self.page.as_mut().and_then(Page::open_talk_mut)
            && talk.is_pull()
        {
            talk.unfolded = !talk.unfolded;
        }
    }

    pub(super) fn scroll_page(&mut self, by: isize) {
        if let Some(page) = &mut self.page {
            page.scroll(by);
        }
    }

    /// Takes a key while the page is open.
    pub(super) fn page_key(&mut self, key: KeyEvent) {
        let read_only = self.read_only_page();
        if self.changes_key(key.code) || self.neovim_key(key) {
            return;
        }
        let Some(page) = &mut self.page else {
            return;
        };
        if page.search.as_ref().is_some_and(|search| search.typing) {
            search_key(page, key);
            return;
        }
        let rows = page.rows.saturating_sub(1).max(1) as isize;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => page.scroll((rows / 2).max(1)),
                KeyCode::Char('u') => page.scroll(-(rows / 2).max(1)),
                _ => {}
            }
            return;
        }
        let searching = page.search.is_some();
        let on_file = page.open_file().is_some();
        if matches!(page.open, Open::Diff(_)) {
            let command = match key.code {
                KeyCode::Char('J') => Some(Command::StepFile(1)),
                KeyCode::Char('K') => Some(Command::StepFile(-1)),
                KeyCode::Char('}') => Some(Command::Hunk(false)),
                KeyCode::Char('{') => Some(Command::Hunk(true)),
                KeyCode::Char('c') => Some(Command::Thread(false)),
                KeyCode::Char('C') => Some(Command::Thread(true)),
                KeyCode::Char('v') => Some(Command::Viewed),
                KeyCode::Char('z') => Some(Command::Fold),
                KeyCode::Char('Z') => Some(Command::FoldAll),
                KeyCode::Char('s') => Some(Command::Split),
                KeyCode::Char('d') => Some(Command::Changes),
                KeyCode::Char('r') => Some(Command::Retry),
                _ => None,
            };
            if let Some(command) = command {
                self.diff_command(command);
                return;
            }
        }
        match key.code {
            KeyCode::Char('n') if searching => page.step_match(1),
            KeyCode::Char('N') if searching => page.step_match(-1),
            KeyCode::Esc if searching => page.search = None,
            KeyCode::Char('/') => {
                page.search = Some(Search {
                    query: String::new(),
                    typing: true,
                    found: Vec::new(),
                    at: 0,
                });
            }
            KeyCode::Char('J') if on_file => page.step_section(false),
            KeyCode::Char('K') if on_file => page.step_section(true),
            KeyCode::Char('j') | KeyCode::Down => page.scroll(1),
            KeyCode::Char('k') | KeyCode::Up => page.scroll(-1),
            KeyCode::Char(' ') | KeyCode::PageDown => page.scroll(rows),
            KeyCode::PageUp => page.scroll(-rows),
            KeyCode::Char('g') | KeyCode::Home => page.scroll_to(0),
            KeyCode::Char('G') | KeyCode::End => page.scroll_to(usize::MAX),
            KeyCode::Tab => self.step_page(1),
            KeyCode::BackTab => self.step_page(-1),
            KeyCode::Char(c @ '1'..='9') => {
                page.go_to_place(c as usize - '1' as usize);
                self.page_moved();
            }
            KeyCode::Char('[') => self.step_page_part(-1),
            KeyCode::Char(']') => self.step_page_part(1),
            KeyCode::Enter => self.toggle_page_details(),
            KeyCode::Char('J') => self.act(Action::ScrollDetail(3)),
            KeyCode::Char('K') => self.act(Action::ScrollDetail(-3)),
            KeyCode::Esc if page.over && !page.wide => page.over = false,
            KeyCode::Esc | KeyCode::Char('q' | 'p') => self.close_page(),
            KeyCode::Char('t') => self.act(Action::PreviewTheme),
            KeyCode::Char('n') => self.act(Action::Note),
            KeyCode::Char('u') => self.act(Action::ToggleRead),
            KeyCode::Char('z') => self.act(Action::Unfold),
            KeyCode::Char('e') => self.act(Action::Edit),
            KeyCode::Char('o') => self.act(Action::Open),
            KeyCode::Char('y') => self.act(Action::Copy),
            KeyCode::Char('?') => self.act(Action::Help),
            KeyCode::Char(c) if !read_only => {
                if let Some(key) = self.page_plugin_key(c) {
                    self.press_on_page(key);
                }
            }
            _ => {}
        }
    }

    /// The plugin key `c`, by its place in [`App::plugin_keys`], when its plugin acts on
    /// the part of the open tab.
    fn page_plugin_key(&self, c: char) -> Option<usize> {
        let open = self.page.as_ref()?.open_id();
        let kind = match open.kind {
            ItemKind::Issue => Kind::Issue,
            _ => Kind::Pr,
        };
        self.plugin_keys
            .iter()
            .position(|(index, key)| key.key == c && self.plugins[*index].plugin.acts_on(kind))
    }

    /// Runs plugin key `key` on the part of the open tab. The key of a plugin's `preview`
    /// action goes to the first of its files kept for that part, when it named any.
    fn press_on_page(&mut self, key: usize) {
        let (index, key) = &self.plugin_keys[key];
        let (index, action) = (*index, key.action.clone());
        let plugin = &self.plugins[index].plugin;
        if let Some(page) = &mut self.page
            && plugin.preview.as_deref() == Some(action.as_str())
            && let Some(first) = page.first_file(page.open_part(), Some(index))
        {
            page.open = Open::File(first);
            self.page_moved();
            return;
        }
        if let Some(about) = self.page_about(index) {
            self.call_plugin(index, &action, about, None);
        }
    }

    /// True while the page waits for a conversation's text or a picture of the open tab.
    pub(super) fn page_busy(&self) -> bool {
        let Some(page) = &self.page else {
            return false;
        };
        let keys = match page.open {
            Open::Talk(part) => {
                let talk = &page.talks[part];
                if talk.reading() {
                    return true;
                }
                talk.picture_keys()
            }
            Open::Diff(part) => {
                return page.diffs[part].busy() || self.saving_viewed(page.talks[part].number());
            }
            Open::File(index) => page.files[index].picture_keys(),
        };
        keys.iter()
            .any(|key| matches!(self.pictures.got.get(key), Some(Got::Loading)))
    }

    /// The keys the key bar lists while the page is open.
    pub(super) fn page_hints(&self) -> Option<(Vec<Hint<'static>>, Vec<Hint<'static>>)> {
        let page = self.page.as_ref()?;
        if self.neovim_draws() {
            let hints = vec![
                ("tab", "next tab", Some(Action::PageStep(1))),
                ("shift+tab", "tab before", Some(Action::PageStep(-1))),
                ("esc", "back", Some(Action::ClosePage)),
                (
                    "j k ]] [[ / n N :w",
                    "and every other key go to Neovim",
                    None,
                ),
            ];
            return Some((hints, Vec::new()));
        }
        if let Some(tab) = page.diff() {
            if tab.picking.is_some() {
                return Some((
                    vec![
                        ("↑/↓", "move", None),
                        ("enter", "show", None),
                        ("esc", "close", None),
                    ],
                    Vec::new(),
                ));
            }
            let mut keys = vec![
                ("tab", "next", Some(Action::PageStep(1))),
                ("j/k", "scroll", None),
                ("J/K", "file", Some(Action::Diff(Command::StepFile(1)))),
                ("c", "thread", Some(Action::Diff(Command::Thread(false)))),
            ];
            if !self.read_only_page() {
                keys.push(("v", "viewed", Some(Action::Diff(Command::Viewed))));
            }
            keys.extend([
                ("z", "fold", Some(Action::Diff(Command::Fold))),
                (
                    "s",
                    if self.split { "unified" } else { "split" },
                    Some(Action::Diff(Command::Split)),
                ),
                ("d", "changes", Some(Action::Diff(Command::Changes))),
                ("enter", "files", Some(Action::PageDetails)),
                ("esc", "back", Some(Action::ClosePage)),
                ("o", "open", Some(Action::Open)),
            ]);
            if !self.read_only_page() {
                keys.push(("n", "note", Some(Action::Note)));
            }
            return Some((keys, vec![("?", "keys", Some(Action::Help))]));
        }
        let tabs = page.tabs().len();
        let other = if page.light { "dark" } else { "light" };
        let mut hints: Vec<Hint<'static>> = Vec::new();
        if tabs > 1 {
            hints.push(("tab", "next", Some(Action::PageStep(1))));
            hints.push((tab_keys(tabs), "tab", None));
        }
        hints.push(("j/k", "scroll", None));
        hints.push(("enter", "details", Some(Action::PageDetails)));
        let read_only = self.read_only_page();
        let close = if self.alone { "close" } else { "back" };
        hints.push(("esc", close, Some(Action::ClosePage)));
        match page.open {
            Open::Talk(part) => {
                if !read_only {
                    hints.push(("e", "fields", Some(Action::Edit)));
                }
                hints.push(("o", "open", Some(Action::Open)));
                if page.talks[part].is_pull() {
                    let fold = if page.talks[part].unfolded {
                        "fold"
                    } else {
                        "unfold"
                    };
                    hints.push(("z", fold, Some(Action::Unfold)));
                }
            }
            Open::File(_) if !read_only => {
                hints.push(("e", "edit", Some(Action::Edit)));
                hints.push(("o", "open", Some(Action::Open)));
            }
            Open::Diff(_) | Open::File(_) => {}
        }
        if !read_only {
            hints.push(("n", "note", Some(Action::Note)));
        }
        hints.push(("t", other, Some(Action::PreviewTheme)));
        if page.talks.len() > 1 {
            hints.push(("[ ]", "part", Some(Action::PagePart(1))));
        }
        let sections = matches!(page.open, Open::File(_));
        hints.push(("J/K", if sections { "section" } else { "details" }, None));
        hints.push(("y", "copy", Some(Action::Copy)));
        hints.push(("/", "search", None));
        Some((hints, vec![("?", "keys", Some(Action::Help))]))
    }

    /// Draws the search of the open tab in the key bar, while there is one: the query as it
    /// is typed, then which match the tab is on. False when there is none.
    pub(super) fn page_search_bar(&mut self, frame: &mut Frame, area: Rect) -> bool {
        let p = self.palette;
        let Some(search) = self.page.as_ref().and_then(|page| page.search.as_ref()) else {
            return false;
        };
        let mut spans = vec![
            Span::styled("/", Style::new().fg(p.pink).bold()),
            Span::styled(search.query.clone(), p.text),
        ];
        let hints: &[(&str, &str)] = if search.typing {
            let cursor = area.x + 1 + text_width(&search.query) as u16;
            frame.set_cursor_position((cursor.min(area.right()), area.y));
            &[("enter", "search"), ("esc", "drop")]
        } else {
            let at = match search.found.len() {
                0 => "  no match".to_owned(),
                count => format!("  {} of {count}", search.at + 1),
            };
            spans.push(Span::styled(at, p.overlay1));
            &[("n", "next"), ("N", "back"), ("esc", "end")]
        };
        for (key, label) in hints {
            spans.push(Span::raw("   "));
            spans.push(Span::styled(*key, Style::new().fg(p.lavender).bold()));
            spans.push(Span::styled(format!(" {label}"), p.overlay1));
        }
        frame.render_widget(Line::from(spans), area);
        true
    }

    /// The keys the list of keys gives while the page is open.
    pub(super) fn page_help_keys(&self) -> Vec<(String, String)> {
        let mut keys = vec![
            ("tab", "The next tab"),
            ("shift+tab", "The tab before"),
            ("1 to 9", "A tab, by its number"),
            ("j k ↑ ↓", "Scroll"),
            ("space PgDn", "A page down"),
            ("g G", "Top and bottom"),
            ("ctrl+d u", "Half a page down or up"),
            ("/", "Search the open tab"),
            ("n N", "Next and last match, in a search"),
            ("t", "Light or dark"),
        ];
        if self.on_diff() {
            keys.extend([
                ("J K", "Next or previous file"),
                ("} {", "Next or previous hunk"),
                ("c C", "Next or previous thread"),
                ("z Z", "Fold this file or all files"),
                ("s", "Split or unified (120 columns)"),
                ("d", "Choose commits"),
                ("enter", "Show or hide the files panel"),
                ("o", "Open this file on GitHub"),
                ("y", "Copy this path"),
                ("r", "Reload files"),
            ]);
            if !self.read_only_page() {
                keys.push(("v", "Toggle Viewed on GitHub"));
            }
        } else {
            keys.extend([
                ("enter", "Show or hide the details"),
                ("J K", "Move by section or scroll panel"),
                ("z", "Unfold or fold the conversation"),
                ("y", "Copy its path, or the link"),
            ]);
            if self.read_only_page() {
                keys.push(("o", "Open on GitHub"));
            } else {
                keys.extend([
                    ("e", "Edit the note file, or the fields"),
                    ("o", "Open the note file, or on GitHub"),
                ]);
            }
        }
        if self.alone {
            keys.push(("esc q p", "Close the preview"));
        } else if self.repo_search.is_some() {
            keys.push(("esc q p", "Back to results"));
        } else {
            keys.extend([
                ("[ ]", "The other part's conversation"),
                ("n", "Note"),
                ("u", "Mark read, or unread again"),
                ("esc q p", "Back to the list"),
            ]);
        }
        let mut keys: Vec<_> = keys
            .into_iter()
            .map(|(k, h)| (k.to_owned(), h.to_owned()))
            .collect();
        if !self.read_only_page() {
            for (_, key) in &self.plugin_keys {
                keys.push((key.key.to_string(), key.help.clone()));
            }
        }
        keys
    }

    /// Draws the open page over all of `area`.
    pub(super) fn render_page(&mut self, frame: &mut Frame, area: Rect) {
        let Some(page) = &self.page else {
            return;
        };
        let tabs = page.tabs().len();
        let [title, head, tab_row, main, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(u16::from(tabs > 1)),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.title_bar(frame, title);
        self.page_head(frame, head);
        if tabs > 1 {
            self.page_tab_row(frame, tab_row.inner(Margin::new(1, 0)));
        }
        let diff = self.on_diff();
        let files_width = (main.width.saturating_mul(29) / 100).clamp(36, 46);
        let full =
            diff && self.split && main.width >= 120 && main.width.saturating_sub(files_width) < 120;
        let wide = area.width >= SIDE_DETAIL_FROM && !full;
        let (side, over) = match &mut self.page {
            Some(page) => {
                page.wide = wide;
                (wide && !page.hidden, !wide && page.over)
            }
            None => return,
        };
        let side_width = if side {
            if diff {
                files_width
            } else {
                (main.width * 36 / 100).clamp(40, 56)
            }
        } else {
            0
        };
        let [open, detail] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side_width)]).areas(main);
        self.page_tab(frame, open);
        let file = self.page.as_ref().and_then(|page| match page.open {
            Open::File(index) => Some(index),
            Open::Talk(_) | Open::Diff(_) => None,
        });
        let below_title = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(2),
            ..area
        };
        match (side, over, file) {
            (true, _, _) if diff => self.files_panel(frame, detail, false),
            (_, true, _) if diff => self.files_panel(frame, below_title, true),
            (true, _, Some(index)) => self.page_contents(frame, detail, false, index),
            (true, _, None) => self.page_details(frame, detail, false),
            (_, true, Some(index)) => self.page_contents(frame, below_title, true, index),
            (_, true, None) => self.page_details(frame, below_title, true),
            _ => {}
        }
        self.key_bar(frame, keys);
        self.changes_popup(frame, area);
    }

    /// The line under the title bar: what the page is of, its title, and where Esc goes.
    fn page_head(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        let Some(page) = &self.page else {
            return;
        };
        let first = &page.talks[0];
        let what = if first.is_pull() {
            "Pull request"
        } else {
            "Issue"
        };
        let mut name = format!("{what} #{}", first.number());
        for talk in &page.talks[1..] {
            let sep = if name.contains('←') { ", " } else { " ← " };
            name.push_str(&format!("{sep}#{}", talk.number()));
        }
        let back = if self.alone {
            "esc close".to_owned()
        } else if self.repo_search.is_some() {
            "esc back to results".to_owned()
        } else {
            format!("esc back to {}", self.here().view.title())
        };
        let room = area.width.saturating_sub(2) as usize;
        let back_width = text_width(&back);
        let left_room = room.saturating_sub(back_width + 3);
        let name_width = text_width(&name);
        let title = truncate(first.title(), left_room.saturating_sub(name_width + 2));
        let left = Line::from(vec![
            Span::styled(name, Style::new().fg(p.text).bold()),
            Span::raw("  "),
            Span::styled(title, p.subtext1),
        ]);
        let inner = area.inner(Margin::new(1, 0));
        frame.render_widget(left, inner);
        if back_width + 3 <= room {
            let at = Rect {
                x: inner.right().saturating_sub(back_width as u16),
                width: back_width as u16,
                ..inner
            };
            let (key, rest) = back.split_at(3);
            frame.render_widget(
                Line::from(vec![
                    Span::styled(key, Style::new().fg(p.lavender).bold()),
                    Span::styled(rest, p.overlay1),
                ]),
                at,
            );
            self.hit(at, Hit::Act(Action::ClosePage));
        }
    }

    /// The row of tabs, the open one marked, a heavier bar before each part after the
    /// first, with how many are cut off at each end.
    fn page_tab_row(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        let Some(page) = &mut self.page else {
            return;
        };
        let (first, end) = page.shown_tabs(area.width as usize);
        let tabs = page.tabs();
        let count = tabs.len();
        let names: Vec<(Open, String)> = (first..end)
            .map(|place| (tabs[place], page.name(place, tabs[place])))
            .collect();
        let open = page.open;
        let mut x = area.x;
        if first > 0 {
            let at = put_line(
                frame,
                area,
                x,
                Line::styled(format!("‹{first}"), p.overlay1),
            );
            x = at.right() + 1;
        }
        let mut hits = Vec::new();
        for (i, (tab, name)) in names.into_iter().enumerate() {
            if i > 0 {
                let between = match tab {
                    Open::Talk(_) => Span::styled(NEXT_PART, p.overlay1),
                    Open::File(_) | Open::Diff(_) => Span::styled(BETWEEN, p.surface2),
                };
                let at = put_line(frame, area, x, Line::from(between));
                x = at.right();
            }
            let style = if tab == open {
                Style::new().fg(p.lavender).bg(p.surface0).bold()
            } else {
                Style::new().fg(p.subtext0)
            };
            let room = area.right().saturating_sub(x) as usize;
            let cut = if end < count { CUT_OFF } else { 0 };
            let name = truncate(&name, room.saturating_sub(cut).max(1));
            let at = put_line(frame, area, x, Line::from(Span::styled(name, style)));
            hits.push((at, Hit::Act(Action::PageTab(tab))));
            x = at.right();
        }
        if end < count {
            let more = format!("{}›", count - end);
            let line = Line::styled(more, p.overlay1).right_aligned();
            frame.render_widget(line, area);
        }
        for (at, hit) in hits {
            self.hit(at, hit);
        }
    }

    /// The open tab in its frame, with marks for what is above and below it.
    fn page_tab(&mut self, frame: &mut Frame, area: Rect) {
        let Some(page) = &self.page else {
            return;
        };
        let light = page.light;
        let flavour = if light { Theme::Light } else { Theme::Dark };
        let p = Palette::new(flavour, self.truecolor);
        let (title, folder) = match page.open {
            Open::Talk(_) => ("Conversation".to_owned(), None),
            Open::Diff(part) => (
                "Files changed".to_owned(),
                page.diffs[part].title(&page.talks[part]),
            ),
            Open::File(index) => {
                let path = &page.files[index].path;
                let name = path.file_name().map(|name| name.to_string_lossy());
                let folder = path.parent().and_then(|folder| folder.file_name());
                (
                    name.unwrap_or_default().into_owned(),
                    folder.map(|folder| format!(" {}/ ", folder.to_string_lossy())),
                )
            }
        };
        let room = area.width.saturating_sub(6) as usize;
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" {} ", truncate(&title, room.saturating_sub(16))),
                Style::new().fg(p.text).bold(),
            ))
            .style(Style::new().bg(p.base).fg(p.text));
        // Neovim draws the whole of a note, and its frame says the mode.
        let neovim = self.neovim_draws();
        let folder = if neovim {
            Some(" Neovim ".to_owned())
        } else {
            folder
        };
        if let Some(folder) = folder.filter(|folder| text_width(folder) + text_width(&title) < room)
        {
            block = block.title_top(Line::styled(folder, p.overlay1).right_aligned());
        }
        if let Some(mode) = self.neovim_mode().filter(|_| neovim) {
            block = block.title_bottom(Line::styled(format!(" {mode} "), p.lavender));
        }
        let inner = block.inner(area).inner(Margin::new(1, 0));
        frame.render_widget(block, area);
        if inner.width < 4 || inner.height < 1 {
            return;
        }
        let open = page.open;
        if let (true, Open::File(index)) = (neovim, open) {
            // Its contents still come from gh-tui's reading of the file.
            self.build_file_for(index, inner.width, &p, light);
            self.render_neovim(frame, index, inner);
            return;
        }
        let (top, most) = match open {
            Open::Talk(part) => self.render_talk(frame, part, inner, &p, light),
            Open::Diff(part) => self.render_diff(frame, part, inner, &p, light),
            Open::File(index) => self.render_file(frame, index, inner, &p, light),
        };
        let shown = match open {
            Open::Talk(_) => inner.height,
            Open::File(_) => inner.height.saturating_sub(2),
            Open::Diff(_) => {
                let sticky = self
                    .page
                    .as_ref()
                    .and_then(Page::diff)
                    .is_some_and(diff::Tab::sticky);
                inner.height.saturating_sub(2 + u16::from(sticky))
            }
        };
        if let Some(page) = &mut self.page {
            page.rows = shown as usize;
        }
        // The row of the match gone to, marked in the margin.
        let found = self.page.as_ref().and_then(|page| {
            let search = page.search.as_ref().filter(|search| !search.typing)?;
            search.found.get(search.at).copied()
        });
        if let Some(row) = found.filter(|&row| row >= top && row < top + shown as usize) {
            let y = inner.bottom() - shown + (row - top) as u16;
            let mark = Rect::new(inner.x - 1, y, 1, 1);
            frame.render_widget(Line::styled("▌", p.yellow), mark);
        }
        let marker = |text: &'static str| Line::styled(text, p.overlay1);
        if top > 0 {
            let up = Rect::new(area.x + 2, area.bottom() - 1, 8.min(area.width), 1);
            frame.render_widget(marker(" ↑ PgUp "), up.intersection(area));
        }
        if top < most && area.width >= 24 {
            let down = Rect::new(area.right() - 12, area.bottom() - 1, 8, 1);
            frame.render_widget(marker(" ↓ PgDn "), down.intersection(area));
        }
    }

    /// The details of what the page is on, beside the open tab or, when `over`, over it.
    fn page_details(&mut self, frame: &mut Frame, area: Rect, over: bool) {
        let Some(on) = self.page.as_ref().map(|page| page.on) else {
            return;
        };
        let Some(number) = on.key.number() else {
            return;
        };
        let target = self.page.as_ref().map(Page::open_id);
        let mut actions: Vec<PanelAction> = Vec::new();
        if !self.read_only_page() {
            let note = match target.and_then(|id| id.key.number()) {
                Some(n) if self.records.records.contains_key(&n) => "edit note",
                _ => "write note",
            };
            let unread = self.is_unread(on);
            let mark = if unread { "read" } else { "unread" };
            actions.push(("n".into(), note.into(), Action::Note));
            actions.push(("u".into(), mark.into(), Action::ToggleRead));
        }
        if !over {
            actions.push(("enter".into(), "hide".into(), Action::PageDetails));
        }
        if self.repo_search.is_some() {
            // A lookup can find a closed item with no row in the lists.
            self.detail_panel(frame, area, over, "Details", actions, |app, width| {
                let page = app.page.as_ref().expect("the page is open");
                let lines = match page.talks[0].item() {
                    Item::Pr(row) => app.pr_section(row, width),
                    Item::Issue(row) => app.issue_section(row, width),
                    _ => unreachable!("a conversation belongs to a PR or issue"),
                };
                (lines, None)
            });
            return;
        }
        match on.kind {
            ItemKind::Pr => match self.row(number).cloned() {
                Some(row) => {
                    self.detail_panel(frame, area, over, "Details", actions, |app, width| {
                        (app.pr_section(&row, width), None)
                    });
                }
                None => self.gone_panel(frame, area, over, number, actions),
            },
            ItemKind::Issue => match self.issue_row(number).cloned() {
                Some(row) => {
                    self.detail_panel(frame, area, over, "Details", actions, |app, width| {
                        (app.issue_section(&row, width), None)
                    });
                }
                None => self.gone_panel(frame, area, over, number, actions),
            },
            ItemKind::Unit => {
                if !self.units.iter().any(|unit| unit.key() == on.key) {
                    self.gone_panel(frame, area, over, number, actions);
                    return;
                }
                self.detail_panel(frame, area, over, "Unit", actions, |app, width| {
                    let all = app.parts();
                    match all.iter().find(|parts| parts.unit.key() == on.key) {
                        Some(unit) => app.unit_lines(unit, width),
                        None => (Vec::new(), None),
                    }
                });
            }
        }
    }

    /// The details of an item the list no longer has.
    fn gone_panel(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        over: bool,
        number: u64,
        actions: Vec<PanelAction>,
    ) {
        let p = self.palette;
        self.detail_panel(frame, area, over, "Details", actions, |_, width| {
            let text = format!("#{number} is no longer open, so it has no details here.");
            let lines = super::text::wrap(&text, width).into_iter();
            (
                lines.map(|line| Line::styled(line, p.overlay1)).collect(),
                None,
            )
        });
    }

    /// A plugin row of the details beside the page that names a file tab of part
    /// `number`: marked while that tab is open, and opening it when clicked.
    pub(super) fn tab_of_row(
        &self,
        plugin: usize,
        number: u64,
        text: &str,
    ) -> Option<(Open, bool)> {
        let page = self.page.as_ref()?;
        let part = page.part_of(number)?;
        let index = page
            .files
            .iter()
            .position(|file| file.part == part && file.plugin == plugin && file.label == text)?;
        Some((Open::File(index), page.open == Open::File(index)))
    }

    /// Whether plugin `plugin` named any file of part `number` of the open page.
    pub(super) fn has_tabs(&self, plugin: usize, number: u64) -> bool {
        self.page.as_ref().is_some_and(|page| {
            page.part_of(number).is_some_and(|part| {
                page.files
                    .iter()
                    .any(|file| file.part == part && file.plugin == plugin)
            })
        })
    }
}

/// Takes a key while the query of a search is typed: `Enter` searches, `Esc` drops it.
fn search_key(page: &mut Page, key: KeyEvent) {
    let Some(search) = &mut page.search else {
        return;
    };
    match key.code {
        KeyCode::Enter if search.query.is_empty() => page.search = None,
        KeyCode::Enter => page.run_search(),
        KeyCode::Esc => page.search = None,
        KeyCode::Backspace if search.query.pop().is_none() => page.search = None,
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            search.query.push(c);
        }
        _ => {}
    }
}

/// The keys of the first `count` tabs: `1-5`, or `1-9` when there are more.
fn tab_keys(count: usize) -> &'static str {
    const KEYS: [&str; 8] = ["1-2", "1-3", "1-4", "1-5", "1-6", "1-7", "1-8", "1-9"];
    KEYS[count.clamp(2, 9) - 2]
}

#[cfg(test)]
impl Page {
    fn for_test(talks: Vec<Preview>) -> Self {
        Self {
            on: talks[0].id(),
            diffs: talks.iter().map(|_| diff::Tab::default()).collect(),
            talks,
            files: Vec::new(),
            open: Open::Talk(0),
            first: 0,
            light: false,
            hidden: false,
            over: false,
            wide: true,
            rows: 0,
            list_scroll: 0,
            search: None,
            drawer: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::State;
    use std::path::PathBuf;

    #[test]
    fn the_tab_row_slides_to_keep_the_open_tab_and_counts_the_rest() {
        let tabs = (0..12)
            .map(|i| plugins::ReaderTab {
                label: format!("file-{i:02}"),
                path: PathBuf::from(format!("/n/file-{i:02}.md")),
                number: None,
            })
            .collect();
        let mut page = Page::for_test(vec![Preview::for_test(7, State::Open)]);
        page.merge(0, tabs, 0);
        // "1 #7" is 4 wide and "2 file-00" 9, each with a gap of 3, and 5 is kept for "8›".
        assert_eq!(page.shown_tabs(60), (0, 5));
        page.go_to_place(5);
        assert_eq!(page.shown_tabs(60), (2, 6), "far enough for it and \"‹2\"");
        page.go_to_place(3);
        assert_eq!(page.shown_tabs(60), (2, 6), "it stays while the tab shows");
        page.go_to_place(1);
        assert_eq!(page.shown_tabs(60), (1, 5));
        page.step(-2);
        assert_eq!(page.open, Open::File(11), "round the start");
        assert_eq!(page.shown_tabs(60), (8, 13), "past 9, a tab has no key");
        assert_eq!(page.shown_tabs(400), (0, 13), "all fit");
    }

    #[test]
    fn files_go_to_the_part_they_name_and_keep_their_place_when_named_again() {
        let tab = |label: &str, number: Option<u64>| plugins::ReaderTab {
            label: label.to_owned(),
            path: PathBuf::from(format!("/n/{label}.md")),
            number,
        };
        let talks = vec![
            Preview::for_test(93, State::Open),
            Preview::for_test(114, State::Open),
        ];
        let mut page = Page::for_test(talks);
        page.merge(
            1,
            vec![
                tab("review", Some(114)),
                tab("triage", Some(93)),
                tab("x", Some(7)),
            ],
            0,
        );
        page.merge(0, vec![tab("plan", None)], 1);
        let names: Vec<String> = page.tabs().into_iter().map(|t| page.label(t)).collect();
        assert_eq!(
            names,
            ["#93", "triage", "#114", "plan", "review"],
            "each part's own, in the order the plugins load; #7 is not on the page"
        );
        page.go(Open::File(2));
        page.scroll(4);
        page.merge(1, vec![tab("new", Some(114)), tab("review", Some(114))], 0);
        let open = page.open_file().unwrap();
        assert_eq!(
            (open.label.as_str(), open.top),
            ("review", 4),
            "kept its place"
        );
        page.merge(1, Vec::new(), 0);
        assert_eq!(page.open, Open::Talk(1), "gone, so its part's conversation");
    }
}
