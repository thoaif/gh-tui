//! The reader: files a plugin names, one to a tab, in a popup over everything, as the
//! preview shows an item. Markdown is rendered as the preview renders it, with the pictures
//! it links to beside it read from its folder. Any other text shows as code coloured by its
//! extension, and a file that is not text says so.
//!
//! A file is read when its tab first shows, and again when its modified time or size
//! changes, keeping its place. Each tab keeps its own place while the reader is open.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};
use ratatui_gfm::{Item, Options, Page, ProtocolType, Source};

use super::bars::{Hint, put_line};
use super::preview::{Got, Job, gfm_theme, guarded};
use super::text::{truncate, width as text_width, wrap};
use super::theme::Palette;
use super::{Action, App, Hit, Tone};
use crate::config::Theme;
use crate::plugins;

/// The widest the popup gets, as the preview's.
const WIDEST: u16 = 108;
/// How much of a file decides whether it is text, as git decides.
const SNIFF: usize = 8 << 10;
/// The most of a file that is shown.
const MOST: u64 = 1 << 20;
/// The most of a file that is not Markdown that is coloured.
const COLOURED: usize = 256 << 10;
/// The room the count of the tabs cut off at one end of the tab row takes.
const CUT_OFF: usize = 5;
/// The gap between two tabs in the tab row.
const GAP: usize = 2;

pub(super) struct Reader {
    title: String,
    tabs: Vec<Tab>,
    open: usize,
    /// Latte instead of Mocha.
    light: bool,
    /// The plugin that opened it, whose keys close it.
    plugin: usize,
    /// The first tab the tab row shows.
    first: usize,
    /// How many rows of the page the last frame showed, for paging.
    rows: usize,
}

struct Tab {
    label: String,
    path: PathBuf,
    /// The first row shown.
    top: usize,
    /// `None` until the tab first shows.
    file: Option<File>,
    page: Option<Built>,
}

struct File {
    /// What it was when it was read, so that a change shows. `None` when it is gone.
    stamp: Option<Stamp>,
    text: Result<Text, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

struct Text {
    text: String,
    /// The size of the whole file, when only the first [`MOST`] bytes are shown.
    cut: Option<u64>,
}

/// A page made for one width and one flavour, and the key of each of its pictures.
struct Built {
    width: u16,
    light: bool,
    page: Page,
    keys: Vec<String>,
}

impl Reader {
    pub(super) fn new(plugin: usize, reader: plugins::Reader, light: bool) -> Self {
        let tabs: Vec<Tab> = reader
            .tabs
            .into_iter()
            .map(|tab| Tab {
                label: tab.label,
                path: tab.path,
                top: 0,
                file: None,
                page: None,
            })
            .collect();
        Self {
            title: reader.title,
            open: reader.open.min(tabs.len().saturating_sub(1)),
            tabs,
            light,
            plugin,
            first: 0,
            rows: 0,
        }
    }

    /// Each page that is made, with the keys of its pictures.
    pub(super) fn pages(&mut self) -> impl Iterator<Item = (&mut Page, &[String])> {
        let built = self.tabs.iter_mut().filter_map(|tab| tab.page.as_mut());
        built.map(|built| (&mut built.page, built.keys.as_slice()))
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.open]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.open]
    }

    fn path(&self) -> &Path {
        &self.tab().path
    }

    pub(super) fn go(&mut self, to: usize) {
        if to < self.tabs.len() {
            self.open = to;
        }
    }

    fn step(&mut self, by: isize) {
        let count = self.tabs.len() as isize;
        self.open = (self.open as isize + by).rem_euclid(count) as usize;
    }

    pub(super) fn scroll(&mut self, by: isize) {
        let tab = self.tab_mut();
        tab.top = tab.top.saturating_add_signed(by);
    }

    /// Reads the file at `path` again when it next shows, keeping its place.
    fn reread(&mut self, path: &Path) {
        for tab in self.tabs.iter_mut().filter(|tab| tab.path == path) {
            tab.file = None;
            tab.page = None;
        }
    }

    /// Reads the open file when it has not been read, or has changed since.
    fn refresh(&mut self) {
        let tab = self.tab_mut();
        let now = stamp(&tab.path);
        if tab.file.as_ref().is_some_and(|file| file.stamp == now) {
            return;
        }
        tab.file = Some(read(&tab.path, now));
        tab.page = None;
    }

    /// The tabs the tab row shows, from the first to the one before the last, in `width`
    /// columns, with the open one among them. It slides only as far as it must.
    fn shown_tabs(&mut self, width: usize) -> (usize, usize) {
        let count = self.tabs.len();
        let widths: Vec<usize> = (0..count)
            .map(|i| text_width(&self.name(i)) + GAP)
            .collect();
        if widths.iter().sum::<usize>() <= width + GAP {
            self.first = 0;
            return (0, count);
        }
        let end_from = |first: usize| {
            let room = width.saturating_sub(if first > 0 { CUT_OFF } else { 0 });
            let mut used = 0;
            let mut end = first;
            while end < count {
                let cut = if end + 1 < count { CUT_OFF } else { 0 };
                if used + widths[end] > room.saturating_sub(cut) + GAP {
                    break;
                }
                used += widths[end];
                end += 1;
            }
            end.max(first + 1)
        };
        let mut first = self.first.min(self.open);
        while end_from(first) <= self.open {
            first += 1;
        }
        self.first = first;
        (first, end_from(first))
    }

    /// What tab `index` is called in the tab row: its key, when it has one, and its label.
    fn name(&self, index: usize) -> String {
        let label = &self.tabs[index].label;
        if index < 9 {
            format!("{} {label}", index + 1)
        } else {
            label.clone()
        }
    }
}

/// What a file is now, or `None` when it cannot be looked at.
fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

/// Reads the first [`MOST`] bytes of the file at `path`, when they are text.
fn read(path: &Path, stamp: Option<Stamp>) -> File {
    let text = (|| {
        let file = std::fs::File::open(path).map_err(|e| format!("Could not read it: {e}."))?;
        let mut bytes = Vec::new();
        file.take(MOST)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Could not read it: {e}."))?;
        let whole = stamp.map_or(bytes.len() as u64, |stamp| stamp.len);
        let head = &bytes[..bytes.len().min(SNIFF)];
        if !is_text(head, whole > head.len() as u64) {
            return Err("It is not text, so it has no page here. o opens it.".to_owned());
        }
        let cut = (whole > bytes.len() as u64).then_some(whole);
        if cut.is_some()
            && let Err(e) = std::str::from_utf8(&bytes)
            && e.error_len().is_none()
        {
            // The cut fell inside a character.
            bytes.truncate(e.valid_up_to());
        }
        Ok(Text {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            cut,
        })
    })();
    File { stamp, text }
}

/// Whether `head`, the start of a file, is text: it holds no NUL byte, as git decides, and
/// reads as UTF-8. When the file goes on after `head`, a character cut off at its end
/// counts.
fn is_text(head: &[u8], more: bool) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => more && e.error_len().is_none(),
    }
}

/// `bytes` in the largest unit that fits: `512 B`, `12 KB`, `3.4 MB`.
fn size(bytes: u64) -> String {
    match bytes {
        ..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// What colours a file that is not Markdown: its extension, or its name when it has none,
/// as for a `Makefile`.
fn language(path: &Path) -> String {
    let name = path.extension().or_else(|| path.file_name());
    name.map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// How to get the picture a Markdown file at `path` links to as `written`.
fn picture_job(written: &str, path: &Path) -> Job {
    if written.starts_with("https://") {
        return Job::Fetch {
            written: written.to_owned(),
            src: written.to_owned(),
        };
    }
    if written.contains("://") || written.starts_with("data:") {
        return Job::Never("only a picture in a file, or over https, is shown".to_owned());
    }
    let written = percent_decoded(written.strip_prefix("file://").unwrap_or(written));
    let file = match path.parent() {
        Some(folder) => folder.join(&written),
        None => PathBuf::from(&written),
    };
    let modified = stamp(&file).and_then(|stamp| stamp.modified);
    Job::File {
        key: format!("file {} {modified:?}", file.display()),
        path: file,
    }
}

/// `text` with each `%XX` made the byte it stands for, as a link to a file with a space in
/// its name writes it.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The page of `text`, the file at `path`, `options.width` wide, and how to get each of
/// its pictures.
fn items(
    text: &Text,
    path: &Path,
    options: &Options,
    pictures_shown: bool,
    jobs: &mut Vec<Job>,
) -> Vec<Item> {
    let faint = Style::new().fg(options.theme.faint);
    let mut plain = None;
    let rendered = if is_markdown(path) {
        guarded(|| ratatui_gfm::render(&text.text, options))
    } else if text.text.len() > COLOURED {
        let why = format!(
            "Over {}, so it is shown without colours.",
            size(COLOURED as u64)
        );
        plain = Some(Item::Line(Line::styled(why, faint)));
        guarded(|| ratatui_gfm::code(&text.text, "", options))
    } else {
        guarded(|| ratatui_gfm::code(&text.text, &language(path), options))
    };
    let mut items = rendered.unwrap_or_else(|why| {
        // Shown as it is written, which is still readable.
        let mut lines = vec![Item::Line(Line::styled(format!("This file {why}:"), faint))];
        let wrapped = wrap(&text.text, options.width as usize).into_iter();
        lines.extend(wrapped.map(|line| Item::Line(Line::raw(line))));
        lines
    });
    let mut out = Vec::with_capacity(items.len() + 1);
    out.extend(plain);
    for item in items.drain(..) {
        let Item::Picture(picture) = &item else {
            out.push(item);
            continue;
        };
        let caption = match &picture.source {
            Source::Image(written) => {
                jobs.push(picture_job(written, path));
                let alt = picture.alt.trim();
                (!alt.is_empty()).then(|| alt.to_owned())
            }
            Source::Mermaid(source) if pictures_shown => {
                jobs.push(Job::Draw {
                    source: source.clone(),
                    dark: options.theme.dark,
                });
                None
            }
            Source::Mermaid(source) => {
                jobs.push(Job::Text {
                    source: source.clone(),
                });
                None
            }
        };
        out.push(item);
        if let Some(alt) = caption {
            let style = faint.italic();
            let wrapped = wrap(&alt, options.width as usize).into_iter();
            out.extend(wrapped.map(|line| Item::Line(Line::styled(line, style))));
        }
    }
    if text.text.trim().is_empty() {
        out.push(Item::Line(Line::styled("The file is empty.", faint)));
    }
    if let Some(whole) = text.cut {
        out.push(Item::Line(Line::default()));
        out.push(Item::Line(Line::styled(
            format!(
                "Cut here, at {} of {}. e opens all of it.",
                size(MOST),
                size(whole)
            ),
            Style::new().fg(options.theme.alerts[3]),
        )));
    }
    out
}

impl App {
    pub(super) fn open_reader(&mut self, plugin: usize, reader: plugins::Reader) {
        self.preview = None;
        self.help_open = false;
        self.searching = false;
        self.reader = Some(Reader::new(plugin, reader, self.preview_light));
    }

    pub(super) fn reader_key(&mut self, key: KeyEvent) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let page = reader.rows.saturating_sub(1).max(1) as isize;
        let closes = |c: char| {
            self.plugin_keys
                .iter()
                .any(|(index, key)| *index == reader.plugin && key.key == c)
        };
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => reader.scroll(1),
            KeyCode::Char('k') | KeyCode::Up => reader.scroll(-1),
            KeyCode::Char(' ') | KeyCode::PageDown => reader.scroll(page),
            KeyCode::PageUp => reader.scroll(-page),
            KeyCode::Char('g') | KeyCode::Home => reader.tab_mut().top = 0,
            KeyCode::Char('G') | KeyCode::End => reader.tab_mut().top = usize::MAX,
            KeyCode::Tab => reader.step(1),
            KeyCode::BackTab => reader.step(-1),
            KeyCode::Char(c @ '1'..='9') => reader.go(c as usize - '1' as usize),
            KeyCode::Char('t') => self.act(Action::PreviewTheme),
            KeyCode::Char('n') => self.act(Action::Note),
            KeyCode::Char('e') => self.edit_file(),
            KeyCode::Char('y') => self.copy_path(),
            KeyCode::Char('o') => self.open_file(),
            KeyCode::Esc | KeyCode::Char('q') => self.reader = None,
            KeyCode::Char(c) if closes(c) => self.reader = None,
            _ => {}
        }
    }

    pub(super) fn toggle_reader_theme(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.light = !reader.light;
            self.preview_light = reader.light;
        }
    }

    fn copy_path(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        let label = reader.tab().label.clone();
        self.clipboard = Some(reader.path().to_string_lossy().into_owned());
        self.toast(format!("Copied the path of {label}"), Tone::Good);
    }

    fn open_file(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        let (label, path) = (reader.tab().label.clone(), reader.path().to_owned());
        match open_with_system(path.as_os_str()) {
            Ok(()) => self.toast(format!("Opened {label}"), Tone::Info),
            Err(e) => self.toast(e, Tone::Bad),
        }
    }

    /// Edits the open file in `$VISUAL` or `$EDITOR`. The TUI hands the terminal over to the
    /// editor and takes it back when the editor exits. Without a terminal, as in a headless
    /// render, the editor runs at once.
    fn edit_file(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        let path = reader.path().to_owned();
        if self.worker.is_some() {
            self.editing = Some(path);
        } else {
            let edited = self.run_editor(&path);
            self.edited(&path, edited);
        }
    }

    pub(super) fn run_editor(&self, path: &Path) -> Result<(), String> {
        let editor = self.editor_command.clone().unwrap_or_else(|| {
            ["VISUAL", "EDITOR"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|editor| editor.to_string_lossy().trim().to_owned())
                .find(|editor| !editor.is_empty())
                .unwrap_or_else(|| "vi".to_owned())
        });
        // As git runs it, so that an editor with arguments, such as `code --wait`, works.
        let status = Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$@\""))
            .arg(&editor)
            .arg(path)
            .status();
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("{editor} ended with {status}")),
            Err(e) => Err(format!("Could not run {editor}: {e}")),
        }
    }

    /// Takes the end of an edit of `path`: reads the file again, or says why the editor
    /// failed.
    pub(super) fn edited(&mut self, path: &Path, edited: Result<(), String>) {
        if let Some(reader) = &mut self.reader {
            reader.reread(path);
        }
        if let Err(e) = edited {
            self.toast(e, Tone::Bad);
        }
    }

    /// True while the open file waits for a picture.
    pub(super) fn reader_busy(&self) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        reader.tab().page.as_ref().is_some_and(|built| {
            built
                .keys
                .iter()
                .any(|key| matches!(self.pictures.got.get(key), Some(Got::Loading)))
        })
    }

    pub(super) fn reader_hints(&self) -> Option<Vec<Hint<'static>>> {
        let reader = self.reader.as_ref()?;
        let other = if reader.light { "dark" } else { "light" };
        Some(vec![
            ("j/k", "scroll", None),
            ("tab", "next file", None),
            ("1-9", "file", None),
            ("t", other, Some(Action::PreviewTheme)),
            ("e", "edit", None),
            ("n", "note", Some(Action::Note)),
            ("y", "copy path", None),
            ("o", "open", None),
            ("esc", "close", Some(Action::CloseReader)),
        ])
    }

    pub(super) fn render_reader(&mut self, frame: &mut Frame, area: Rect) {
        let Some(light) = self.reader.as_ref().map(|reader| reader.light) else {
            return;
        };
        let flavour = if light { Theme::Light } else { Theme::Dark };
        let p = Palette::new(flavour, self.truecolor);
        let width = if area.width >= WIDEST + 4 {
            WIDEST
        } else {
            area.width
        };
        // From below the title bar to above the key bar.
        let at = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + 1.min(area.height),
            width,
            height: area.height.saturating_sub(2),
        };
        // A click beside the popup closes it.
        self.hit(area, Hit::Act(Action::CloseReader));
        self.hit(at, Hit::Nothing);
        frame.render_widget(Clear, at);
        let title = self
            .reader
            .as_ref()
            .map_or_else(String::new, |r| r.title.clone());
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" {} ", truncate(&title, width.saturating_sub(10) as usize)),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base).fg(p.text));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        if inner.width < 4 || inner.height < 3 {
            return;
        }
        let tabs = Rect { height: 1, ..inner };
        self.tab_row(frame, tabs, &p);
        let rule = Rect {
            y: inner.y + 1,
            height: 1,
            ..inner
        };
        frame.render_widget(
            Line::styled("─".repeat(rule.width as usize), p.surface1),
            rule,
        );
        let body = Rect {
            y: inner.y + 2,
            height: inner.height - 2,
            ..inner
        };
        if let Some(reader) = &mut self.reader {
            reader.refresh();
            reader.rows = body.height as usize;
        }
        self.build_reader_page(body.width, &p, light);
        let Some(reader) = &mut self.reader else {
            return;
        };
        let tab = &mut reader.tabs[reader.open];
        let why = match tab.file.as_ref().map(|file| (&file.text, file.stamp)) {
            Some((_, None)) => Some("The file is gone.".to_owned()),
            Some((Err(why), _)) => Some(why.clone()),
            _ => None,
        };
        if let Some(why) = why {
            let middle = Rect {
                y: body.y + body.height / 2,
                height: 1,
                ..body
            };
            frame.render_widget(Line::styled(why, p.overlay1).centered(), middle);
            return;
        }
        let Some(built) = &tab.page else {
            return;
        };
        let most = built.page.height().saturating_sub(body.height as usize);
        tab.top = tab.top.min(most);
        built.page.render(body, frame.buffer_mut(), tab.top);
        let marker = |text: &'static str| Line::styled(text, p.overlay1);
        if tab.top > 0 {
            let up = Rect::new(at.x + 2, at.bottom() - 1, 8.min(at.width), 1).intersection(at);
            frame.render_widget(marker(" ↑ PgUp "), up);
        }
        if tab.top < most && at.width >= 24 {
            let down = Rect::new(at.right() - 12, at.bottom() - 1, 8, 1).intersection(at);
            frame.render_widget(marker(" ↓ PgDn "), down);
        }
    }

    /// The row of tabs, the open one marked, with how many are cut off at each end.
    fn tab_row(&mut self, frame: &mut Frame, area: Rect, p: &Palette) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let (first, end) = reader.shown_tabs(area.width as usize);
        let count = reader.tabs.len();
        let names: Vec<(usize, String)> = (first..end).map(|i| (i, reader.name(i))).collect();
        let open = reader.open;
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
        for (i, name) in names {
            let style = if i == open {
                Style::new().fg(p.lavender).bg(p.surface0).bold()
            } else {
                Style::new().fg(p.subtext0)
            };
            let room = area.right().saturating_sub(x) as usize;
            let cut = if end < count { CUT_OFF } else { 0 };
            let name = truncate(&name, room.saturating_sub(cut).max(1));
            let at = put_line(frame, area, x, Line::from(Span::styled(name, style)));
            hits.push((at, Hit::Act(Action::ReadTab(i))));
            x = at.right() + GAP as u16;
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

    /// Makes the open tab's page for `width` and the flavour in use, unless it is made
    /// already, and starts getting the pictures that are not got yet.
    fn build_reader_page(&mut self, width: u16, p: &Palette, light: bool) {
        let Some(reader) = &self.reader else {
            return;
        };
        let tab = reader.tab();
        let Some(Ok(text)) = tab.file.as_ref().map(|file| &file.text) else {
            return;
        };
        if tab
            .page
            .as_ref()
            .is_some_and(|built| built.width == width && built.light == light)
        {
            return;
        }
        let gfm = gfm_theme(p, !light, self.truecolor);
        let options = Options {
            width,
            theme: &gfm,
            repo: Some(&self.repo),
        };
        let pictures_shown = self.picker().protocol_type() != ProtocolType::Halfblocks;
        let mut jobs = Vec::new();
        let items = items(text, &tab.path, &options, pictures_shown, &mut jobs);
        let mut page = Page::new(items, width, &gfm);
        let keys = self.get_pictures(&mut page, jobs, width, &gfm);
        if let Some(reader) = &mut self.reader {
            reader.tab_mut().page = Some(Built {
                width,
                light,
                page,
                keys,
            });
        }
    }
}

/// Opens `target`, a link or a file, with the system's opener, without waiting for it.
pub(super) fn open_with_system(target: &std::ffi::OsStr) -> Result<(), String> {
    let spawned = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            Ok(())
        }
        Err(e) => Err(format!("Could not run xdg-open: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_has_no_nul_and_reads_as_utf8_but_for_a_character_cut_off() {
        assert!(is_text(b"plain\n", false));
        assert!(is_text("café".as_bytes(), false));
        assert!(!is_text(b"a\0b", false), "a NUL byte, as in a picture");
        assert!(!is_text(b"caf\xe9", false), "Latin-1");
        let cut = &"é".as_bytes()[..1];
        assert!(is_text(cut, true), "cut off where the sniff ends");
        assert!(!is_text(cut, false), "but not where the file ends");
    }

    #[test]
    fn a_file_over_a_megabyte_is_cut_at_a_character() {
        let dir = std::env::temp_dir().join(format!("gh-tui-reader-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.log");
        // A two-byte character across the cut.
        let mut bytes = vec![b'a'; MOST as usize - 1];
        bytes.extend("é and more".as_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let file = read(&path, stamp(&path));
        let text = file.text.unwrap();
        assert_eq!(
            text.text.len(),
            MOST as usize - 1,
            "the é is left out whole"
        );
        assert_eq!(text.cut, Some(bytes.len() as u64));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        assert!(read(&path, stamp(&path)).text.is_err(), "a picture");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_picture_link_is_read_from_the_folder_of_the_file() {
        let path = Path::new("/notes/PR-7/review.md");
        match picture_job("shots/a%20b.png", path) {
            Job::File { path, .. } => assert_eq!(path, Path::new("/notes/PR-7/shots/a b.png")),
            _ => panic!("not a file"),
        }
        match picture_job("/elsewhere/c.png", path) {
            Job::File { path, .. } => assert_eq!(path, Path::new("/elsewhere/c.png")),
            _ => panic!("not a file"),
        }
        assert!(matches!(
            picture_job("https://example.com/d.png", path),
            Job::Fetch { .. }
        ));
        assert!(matches!(
            picture_job("http://example.com/d.png", path),
            Job::Never(_)
        ));
    }

    #[test]
    fn the_tab_row_slides_to_keep_the_open_tab_and_counts_the_rest() {
        let tabs = (0..12)
            .map(|i| plugins::ReaderTab {
                label: format!("file-{i:02}"),
                path: PathBuf::from(format!("/n/file-{i:02}.md")),
            })
            .collect();
        let reply = plugins::Reader {
            title: "Notes".to_owned(),
            tabs,
            open: 0,
        };
        let mut reader = Reader::new(0, reply, false);
        // "1 file-00" is 9 wide, with a gap of 2, and 5 is kept for "7›".
        assert_eq!(reader.shown_tabs(60), (0, 5));
        reader.go(5);
        assert_eq!(
            reader.shown_tabs(60),
            (2, 6),
            "far enough for it and \"‹2\""
        );
        reader.go(3);
        assert_eq!(
            reader.shown_tabs(60),
            (2, 6),
            "it stays while the tab shows"
        );
        reader.go(1);
        assert_eq!(reader.shown_tabs(60), (1, 5));
        reader.step(-2);
        assert_eq!(reader.open, 11, "round the start");
        assert_eq!(reader.shown_tabs(60), (7, 12), "past 9, a tab has no key");
        assert_eq!(reader.shown_tabs(400), (0, 12), "all fit");
    }

    #[test]
    fn sizes_use_the_largest_unit_that_fits() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(12 * 1024), "12 KB");
        assert_eq!(size(3_565_158), "3.4 MB");
    }
}
