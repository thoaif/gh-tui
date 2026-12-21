//! The files a plugin names, one to a tab of an item's page. Markdown is rendered as the
//! conversation is, with the pictures it links to beside it read from its folder. Any other
//! text shows as code coloured by its extension, and a file that is not text says so.
//!
//! A file is read when its tab first shows, and again when its modified time or size
//! changes, keeping its place. Each tab keeps its own place while the page is open.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui_gfm::{Item, Options, Outline, Page, ProtocolType, Source};

use super::contents::Contents;
use super::preview::{Job, gfm_theme, guarded};
use super::text::{fit, wrap};
use super::theme::Palette;
use super::{App, Tone};
use crate::plugins;

/// How much of a file decides whether it is text, as git decides.
const SNIFF: usize = 8 << 10;
/// The most of a file that is shown.
const MOST: u64 = 1 << 20;
/// The most of a file that is not Markdown that is coloured.
const COLOURED: usize = 256 << 10;

/// A file a plugin named, in a tab of an item's page.
pub(super) struct FileTab {
    pub(super) label: String,
    pub(super) path: PathBuf,
    /// The part of the page it is kept for, by place.
    pub(super) part: usize,
    /// The plugin that named it, by place.
    pub(super) plugin: usize,
    /// The first row shown.
    pub(super) top: usize,
    /// The entry of its contents that `J`, `K` or a click went to, marked until it
    /// scrolls, so that a short last section, which cannot reach the top, can be marked.
    pub(super) pinned: Option<usize>,
    /// The line Neovim's cursor is on, from 1, while Neovim draws it.
    pub(super) cursor: Option<usize>,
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

/// A page made for one width and one flavour, the key of each of its pictures, and its
/// contents.
struct Built {
    width: u16,
    light: bool,
    page: Page,
    keys: Vec<String>,
    contents: Contents,
}

impl FileTab {
    pub(super) fn new(tab: plugins::ReaderTab, part: usize, plugin: usize) -> Self {
        Self {
            label: tab.label,
            path: tab.path,
            part,
            plugin,
            top: 0,
            pinned: None,
            cursor: None,
            file: None,
            page: None,
        }
    }

    /// Its page, when it is made.
    pub(super) fn built(&self) -> Option<&Page> {
        self.page.as_ref().map(|built| &built.page)
    }

    /// Its contents, when its page is made.
    pub(super) fn contents(&self) -> Option<&Contents> {
        self.page.as_ref().map(|built| &built.contents)
    }

    /// The entry of its contents it is in: the one it went to, else the last that starts
    /// at or above its first row.
    pub(super) fn section(&self) -> Option<usize> {
        let built = self.page.as_ref()?;
        if let Some(line) = self.cursor {
            return built.contents.at_line(line);
        }
        self.pinned
            .or_else(|| built.contents.at(&built.page, self.top))
    }

    /// Goes to entry `index` of its contents, with it at the top, and marks it.
    pub(super) fn go_to_section(&mut self, index: usize) {
        let Some(built) = &self.page else {
            return;
        };
        if let Some(entry) = built.contents.entries.get(index) {
            self.top = built.page.row_of(entry.item);
            self.pinned = Some(index);
        }
    }

    /// Its page, when it is made, with the keys of its pictures.
    pub(super) fn page(&mut self) -> Option<(&mut Page, &[String])> {
        let built = self.page.as_mut()?;
        Some((&mut built.page, built.keys.as_slice()))
    }

    /// The keys of the pictures of its page.
    pub(super) fn picture_keys(&self) -> &[String] {
        self.page
            .as_ref()
            .map_or(&[], |built| built.keys.as_slice())
    }

    /// Reads it again when it next shows, keeping its place.
    pub(super) fn reread(&mut self) {
        self.file = None;
        self.page = None;
    }

    /// Reads it when it has not been read, or has changed since.
    fn refresh(&mut self, read_only: bool) {
        let now = stamp(&self.path);
        if self.file.as_ref().is_some_and(|file| file.stamp == now) {
            return;
        }
        self.file = Some(read(&self.path, now, read_only));
        self.pinned = None;
        self.page = None;
    }

    /// The line over its page: the folder it is in, its size and when it was written.
    fn about(&self, now: jiff::Timestamp, width: usize, p: &Palette) -> Line<'static> {
        let folder = self.path.parent().map(pretty).unwrap_or_default();
        let mut spans = vec![Span::styled(format!("{folder}/"), p.subtext0)];
        if let Some(stamp) = self.file.as_ref().and_then(|file| file.stamp) {
            let mut said = size(stamp.len);
            if let Some(at) = stamp
                .modified
                .and_then(|at| jiff::Timestamp::try_from(at).ok())
            {
                said.push_str(&format!(", written {} ago", super::ago(at, now)));
            }
            spans.push(Span::styled(format!("  ·  {said}"), p.overlay1));
        }
        Line::from(fit(spans, width))
    }
}

/// Whether the system's opener could run the file at `path` as a program rather than show
/// it: a desktop entry, or a file marked executable. Notes are written by agents that read
/// what strangers wrote.
fn runs(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    let entry = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("desktop"));
    let executable = std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0);
    entry || executable
}

/// `path` with the home folder as `~`.
fn pretty(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        Some(_) => "~".to_owned(),
        None => path.display().to_string(),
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
fn read(path: &Path, stamp: Option<Stamp>, read_only: bool) -> File {
    let text = (|| {
        let file = std::fs::File::open(path).map_err(|e| format!("Could not read it: {e}."))?;
        let mut bytes = Vec::new();
        file.take(MOST)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Could not read it: {e}."))?;
        let whole = stamp.map_or(bytes.len() as u64, |stamp| stamp.len);
        let head = &bytes[..bytes.len().min(SNIFF)];
        if !is_text(head, whole > head.len() as u64) {
            let hint = if read_only { "" } else { " o opens it." };
            return Err(format!("It is not text, so it has no page here.{hint}"));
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

/// The page of `text`, the file at `path`, `options.width` wide, how to get each of its
/// pictures, and for Markdown, its outline, by the items of the page.
fn items(
    text: &Text,
    path: &Path,
    options: &Options,
    pictures_shown: bool,
    read_only: bool,
    jobs: &mut Vec<Job>,
) -> (Vec<Item>, Option<Outline>) {
    let faint = Style::new().fg(options.theme.faint);
    let mut plain = None;
    let mut outline = None;
    let rendered = if is_markdown(path) {
        guarded(|| ratatui_gfm::render_outlined(&text.text, options)).map(|(items, found)| {
            outline = Some(found);
            items
        })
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
    // Where each item went, as captions go in after pictures.
    let mut moved = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        moved.push(out.len());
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
        let hint = if read_only { "" } else { " e opens all of it." };
        out.push(Item::Line(Line::default()));
        out.push(Item::Line(Line::styled(
            format!("Cut here, at {} of {}.{hint}", size(MOST), size(whole)),
            Style::new().fg(options.theme.alerts[3]),
        )));
    }
    if let Some(outline) = &mut outline {
        let place = |item: &mut usize| *item = moved.get(*item).copied().unwrap_or(out.len());
        outline.headings.iter_mut().for_each(|h| place(&mut h.item));
        outline.tasks.iter_mut().for_each(|t| place(&mut t.item));
    }
    (out, outline)
}

/// Whether the file at `path` is a patch, whose contents are its files.
fn is_patch(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("patch") || extension.eq_ignore_ascii_case("diff")
    })
}

impl App {
    /// The open tab's file, when the open tab of the page is a file.
    pub(super) fn open_file_tab(&self) -> Option<&FileTab> {
        self.page.as_ref()?.open_file()
    }

    pub(super) fn copy_path(&mut self) {
        let Some(tab) = self.open_file_tab() else {
            return;
        };
        let label = tab.label.clone();
        self.clipboard = Some(tab.path.to_string_lossy().into_owned());
        self.toast(format!("Copied the path of {label}"), Tone::Good);
    }

    pub(super) fn open_file(&mut self) {
        let Some(tab) = self.open_file_tab() else {
            return;
        };
        let (label, path) = (tab.label.clone(), tab.path.clone());
        if runs(&path) {
            let why = format!("{label} could run as a program, so o leaves it. e edits it.");
            self.toast(why, Tone::Bad);
            return;
        }
        match open_with_system(path.as_os_str()) {
            Ok(()) => self.toast(format!("Opened {label}"), Tone::Info),
            Err(e) => self.toast(e, Tone::Bad),
        }
    }

    /// Edits the open file in `$VISUAL` or `$EDITOR`. The TUI hands the terminal over to the
    /// editor and takes it back when the editor exits. Without a terminal, as in a headless
    /// render, the editor runs at once.
    pub(super) fn edit_file(&mut self) {
        let Some(tab) = self.open_file_tab() else {
            return;
        };
        self.edit_external(super::ExternalEdit::File(tab.path.clone()));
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
        if let Some(page) = &mut self.page {
            for tab in page.files.iter_mut().filter(|tab| tab.path == path) {
                tab.reread();
            }
        }
        if let Err(e) = edited {
            self.toast(e, Tone::Bad);
        }
    }

    /// Draws file tab `index` in `area`: the line about it, a rule, and its page from its
    /// place. Gives its place and the last place it can scroll to.
    pub(super) fn render_file(
        &mut self,
        frame: &mut Frame,
        index: usize,
        area: Rect,
        p: &Palette,
        light: bool,
    ) -> (usize, usize) {
        let now = self.now();
        let Some(tab) = self.page.as_mut().map(|page| &mut page.files[index]) else {
            return (0, 0);
        };
        tab.refresh(self.alone);
        let width = area.width as usize;
        let about = tab.about(now, width, p);
        frame.render_widget(about, Rect { height: 1, ..area });
        if area.height < 3 {
            return (0, 0);
        }
        let rule = Rect {
            y: area.y + 1,
            height: 1,
            ..area
        };
        frame.render_widget(Line::styled("━".repeat(width), p.surface1), rule);
        let body = Rect {
            y: area.y + 2,
            height: area.height - 2,
            ..area
        };
        self.build_file(index, body.width, p, light);
        let Some(tab) = self.page.as_mut().map(|page| &mut page.files[index]) else {
            return (0, 0);
        };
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
            return (0, 0);
        }
        let Some(built) = &tab.page else {
            return (0, 0);
        };
        let most = built.page.height().saturating_sub(body.height as usize);
        tab.top = tab.top.min(most);
        built.page.render(body, frame.buffer_mut(), tab.top);
        (tab.top, most)
    }

    /// Reads file tab `index` when it has changed, and makes its page, for its contents,
    /// while Neovim draws it.
    pub(super) fn build_file_for(&mut self, index: usize, width: u16, p: &Palette, light: bool) {
        if let Some(page) = &mut self.page {
            page.files[index].refresh(self.alone);
        }
        self.build_file(index, width, p, light);
    }

    /// Makes file tab `index`'s page for `width` and the flavour in use, unless it is made
    /// already, and starts getting the pictures that are not got yet.
    fn build_file(&mut self, index: usize, width: u16, p: &Palette, light: bool) {
        let Some(tab) = self.page.as_ref().map(|page| &page.files[index]) else {
            return;
        };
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
        let (items, outline) = items(
            text,
            &tab.path,
            &options,
            pictures_shown,
            self.alone,
            &mut jobs,
        );
        let mut page = Page::new(items, width, &gfm);
        let contents = match outline {
            Some(outline) => Contents::of_outline(&outline),
            None if is_patch(&tab.path) => Contents::of_patch(&text.text, &page),
            None => Contents::of_outline(&Outline::default()),
        };
        let keys = self.get_pictures(&mut page, jobs, width, &gfm);
        if let Some(page_of_item) = &mut self.page {
            page_of_item.files[index].page = Some(Built {
                width,
                light,
                page,
                keys,
                contents,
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
        let file = read(&path, stamp(&path), false);
        let text = file.text.unwrap();
        assert_eq!(
            text.text.len(),
            MOST as usize - 1,
            "the é is left out whole"
        );
        assert_eq!(text.cut, Some(bytes.len() as u64));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        assert!(read(&path, stamp(&path), false).text.is_err(), "a picture");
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
    fn sizes_use_the_largest_unit_that_fits() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(12 * 1024), "12 KB");
        assert_eq!(size(3_565_158), "3.4 MB");
    }
}
