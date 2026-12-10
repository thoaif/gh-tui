//! The preview of an issue: its text and every comment, rendered as GitHub shows them,
//! with pictures and Mermaid diagrams, in a popup over everything. It opens in the
//! config's `preview_theme`, and `t` switches between Mocha and Latte for the session.
//!
//! The issue's text is read when the preview opens. Pictures are fetched and diagrams
//! drawn in the background, and each is kept for the session. A fetched picture is also
//! kept in `~/.cache/gh-tui/pictures`, so it is fetched once.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};
use ratatui_gfm::{DynamicImage, Item, Options, Page, Picker, ProtocolType, Source};

use super::bars::Hint;
use super::text::{fit, wrap};
use super::theme::{self, Palette};
use super::{Action, App, Hit, ago};
use crate::config::Theme;
use crate::github::{self, PictureLink};
use crate::model::{Text, Thread};
use crate::rules::IssueRow;

/// The widest the popup gets. Below that it takes the whole width.
const WIDEST: u16 = 108;
/// A picture larger than this is not fetched.
const MOST_BYTES: u64 = 20 << 20;
/// How long a picture may take to come.
const FETCH_TIMEOUT: Duration = Duration::from_secs(20);

thread_local! {
    /// True while [`guarded`] runs something on this thread.
    static GUARDED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `work`, which reads what strangers wrote: Markdown, a diagram or a picture. A
/// panic in it becomes an error, so that a bad issue cannot end the session. The panic
/// hook keeps quiet meanwhile, so the screen is not torn down for it.
fn guarded<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    GUARDED.with(|guarded| guarded.set(true));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    GUARDED.with(|guarded| guarded.set(false));
    result.map_err(|_| "it broke the renderer".to_owned())
}

/// True when a panic on this thread is one [`guarded`] catches.
pub(super) fn panic_is_guarded() -> bool {
    GUARDED.with(Cell::get)
}

/// An open preview.
pub(super) struct Preview {
    /// The issue as the list had it when the preview opened.
    row: IssueRow,
    /// Latte instead of Mocha.
    light: bool,
    /// The first row shown.
    top: usize,
    /// The issue's text and comments, once read.
    thread: Option<Result<Thread, String>>,
    page: Option<Built>,
    /// How many rows the last frame showed, for paging.
    rows: usize,
}

/// A page made for one width and one flavour, and the key of each of its pictures.
struct Built {
    width: u16,
    light: bool,
    page: Page,
    keys: Vec<String>,
}

/// What the background sends back.
pub(super) enum Loaded {
    Thread(u64, Result<Thread, String>),
    Picture(String, Result<DynamicImage, String>),
}

/// A picture of the session, by key.
enum Got {
    Loading,
    Image(DynamicImage),
    Failed(String),
}

/// How one picture of a page is got.
enum Job {
    /// Fetch the picture at `src`. `written` is the link the Markdown gave, which names it
    /// in the cache, since a signed link changes with every read.
    Fetch { written: String, src: String },
    /// Draw a Mermaid diagram as a picture.
    Draw { source: String, dark: bool },
    /// Draw a Mermaid diagram as text, for a terminal that shows no pictures.
    Text { source: String },
    /// The picture cannot be got, for this reason.
    Never(String),
}

/// The preview's background work and what it has got for the session.
pub(super) struct Pictures {
    send: Sender<Loaded>,
    receive: Receiver<Loaded>,
    got: HashMap<String, Got>,
    /// Threads given by `show_thread`, for a headless render, which reads nothing itself.
    given: HashMap<u64, Thread>,
    /// How the terminal shows pictures. Without one, they are drawn in half blocks.
    pub picker: Option<Picker>,
}

impl Pictures {
    pub fn new() -> Self {
        let (send, receive) = mpsc::channel();
        Self {
            send,
            receive,
            got: HashMap::new(),
            given: HashMap::new(),
            picker: None,
        }
    }
}

impl App {
    /// Opens the selected issue's preview and starts reading its text.
    pub(super) fn open_preview(&mut self) {
        let Some(row) = self.selected_issue_row().cloned() else {
            return;
        };
        let number = row.issue.number;
        // Without a worker, as in a headless render, nothing is read in the background;
        // the text comes through `show_thread`.
        let given = self.pictures.given.get(&number).cloned().map(Ok);
        self.preview = Some(Preview {
            row,
            light: self.preview_light,
            top: 0,
            thread: given.filter(|_| self.worker.is_none()),
            page: None,
            rows: 0,
        });
        if self.worker.is_some() {
            let send = self.pictures.send.clone();
            let repo = self.repo.clone();
            std::thread::spawn(move || {
                let thread = github::fetch_thread(&repo, number).map_err(|e| format!("{e:#}"));
                let _ = send.send(Loaded::Thread(number, thread));
            });
        }
    }

    /// Gives issue `number` the text `thread`, as if it had been read: for a headless
    /// render, whose previews read nothing themselves.
    pub fn show_thread(&mut self, number: u64, thread: Thread) {
        self.pictures.given.insert(number, thread.clone());
        self.thread_read(number, Ok(thread));
    }

    /// Draws pictures for the terminal `picker` describes. The TUI asks the terminal at
    /// start; a headless render draws them in half blocks unless it is given one.
    pub fn set_picker(&mut self, picker: Picker) {
        self.pictures.picker = Some(picker);
    }

    /// Gives the preview the picture the Markdown linked as `written`, as if it had been
    /// fetched. For a headless render.
    pub fn show_picture(&mut self, written: &str, image: DynamicImage) {
        self.picture_got(image_key(written), Ok(image));
    }

    fn thread_read(&mut self, number: u64, thread: Result<Thread, String>) {
        if let Some(preview) = &mut self.preview
            && preview.row.issue.number == number
        {
            preview.thread = Some(thread);
            preview.page = None;
        }
    }

    fn picture_got(&mut self, key: String, got: Result<DynamicImage, String>) {
        let got = match got {
            Ok(image) => Got::Image(image),
            Err(why) => Got::Failed(why),
        };
        let picker = self.picker();
        if let Some(built) = self.preview.as_mut().and_then(|p| p.page.as_mut()) {
            for (index, _) in built.keys.iter().enumerate().filter(|(_, k)| **k == key) {
                match &got {
                    Got::Image(image) => built.page.show_image(index, image.clone(), &picker),
                    Got::Failed(why) => built.page.show_failure(index, why),
                    Got::Loading => {}
                }
            }
        }
        self.pictures.got.insert(key, got);
    }

    /// Takes what the preview's background work has sent.
    pub(super) fn take_preview_events(&mut self) {
        let loaded: Vec<Loaded> = self.pictures.receive.try_iter().collect();
        for loaded in loaded {
            match loaded {
                Loaded::Thread(number, thread) => self.thread_read(number, thread),
                Loaded::Picture(key, got) => self.picture_got(key, got),
            }
        }
    }

    /// True while the open preview waits for its text or a picture.
    pub(super) fn preview_busy(&self) -> bool {
        let Some(preview) = &self.preview else {
            return false;
        };
        preview.thread.is_none()
            || preview.page.as_ref().is_some_and(|built| {
                built
                    .keys
                    .iter()
                    .any(|key| matches!(self.pictures.got.get(key), Some(Got::Loading)))
            })
    }

    fn picker(&self) -> Picker {
        self.pictures
            .picker
            .clone()
            .unwrap_or_else(Picker::halfblocks)
    }

    /// Takes a key while the preview is open.
    pub(super) fn preview_key(&mut self, key: KeyEvent) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let page = preview.rows.saturating_sub(1).max(1) as isize;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.scroll_preview(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_preview(-1),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll_preview(page),
            KeyCode::PageUp => self.scroll_preview(-page),
            KeyCode::Char('g') | KeyCode::Home => preview.top = 0,
            KeyCode::Char('G') | KeyCode::End => preview.top = usize::MAX,
            KeyCode::Char('t') => self.act(Action::PreviewTheme),
            KeyCode::Char('n') => self.act(Action::Note),
            KeyCode::Char('o') => self.act(Action::Open),
            KeyCode::Char('y') => self.act(Action::Copy),
            KeyCode::Esc | KeyCode::Char('p' | 'q') => self.act(Action::ClosePreview),
            _ => {}
        }
    }

    pub(super) fn scroll_preview(&mut self, by: isize) {
        if let Some(preview) = &mut self.preview {
            preview.top = preview.top.saturating_add_signed(by);
        }
    }

    pub(super) fn toggle_preview_theme(&mut self) {
        if let Some(preview) = &mut self.preview {
            preview.light = !preview.light;
            self.preview_light = preview.light;
        }
    }

    /// The keys the key bar lists while the preview is open.
    pub(super) fn preview_hints(&self) -> Option<Vec<Hint<'static>>> {
        let preview = self.preview.as_ref()?;
        let other = if preview.light { "dark" } else { "light" };
        Some(vec![
            ("j/k", "scroll", None),
            ("space", "page", None),
            ("t", other, Some(Action::PreviewTheme)),
            ("n", "note", Some(Action::Note)),
            ("o", "open", Some(Action::Open)),
            ("y", "copy link", Some(Action::Copy)),
            ("esc", "close", Some(Action::ClosePreview)),
        ])
    }

    /// Draws the open preview over `area`.
    pub(super) fn render_preview(&mut self, frame: &mut Frame, area: Rect) {
        let Some(light) = self.preview.as_ref().map(|p| p.light) else {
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
        self.hit(area, Hit::Act(Action::ClosePreview));
        self.hit(at, Hit::Nothing);
        frame.render_widget(Clear, at);
        let number = self.preview.as_ref().map_or(0, |p| p.row.issue.number);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(
                format!(" Issue #{number} "),
                Style::new().fg(p.text).bold(),
            ))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base).fg(p.text));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        if inner.width < 4 || inner.height < 1 {
            return;
        }
        self.build_page(inner.width);
        let spinner = super::spinner(self.started);
        let Some(preview) = &mut self.preview else {
            return;
        };
        preview.rows = inner.height as usize;
        let message = match &preview.thread {
            None => Some(Line::styled(
                format!("{spinner} Reading #{number} from GitHub…"),
                p.overlay1,
            )),
            Some(Err(e)) => Some(Line::styled(
                format!("Could not read #{number}: {e}"),
                p.red,
            )),
            Some(Ok(_)) => None,
        };
        if let Some(message) = message {
            let middle = Rect {
                y: inner.y + inner.height / 2,
                height: 1,
                ..inner
            };
            frame.render_widget(message.centered(), middle);
            return;
        }
        let Some(built) = &preview.page else {
            return;
        };
        let most = built.page.height().saturating_sub(inner.height as usize);
        preview.top = preview.top.min(most);
        built.page.render(inner, frame.buffer_mut(), preview.top);
        let marker = |text: &'static str| Line::styled(text, p.overlay1);
        if preview.top > 0 {
            let up = Rect::new(at.x + 2, at.bottom() - 1, 8.min(at.width), 1).intersection(at);
            frame.render_widget(marker(" ↑ PgUp "), up);
        }
        if preview.top < most && at.width >= 24 {
            let down = Rect::new(at.right() - 12, at.bottom() - 1, 8, 1).intersection(at);
            frame.render_widget(marker(" ↓ PgDn "), down);
        }
    }

    /// Makes the page for `width` and the flavour in use, unless it is made already, and
    /// starts getting the pictures that are not got yet.
    fn build_page(&mut self, width: u16) {
        let now = self.now();
        let Some(preview) = &self.preview else {
            return;
        };
        let Some(Ok(thread)) = &preview.thread else {
            return;
        };
        if preview
            .page
            .as_ref()
            .is_some_and(|built| built.width == width && built.light == preview.light)
        {
            return;
        }
        let light = preview.light;
        let flavour = if light { Theme::Light } else { Theme::Dark };
        let p = Palette::new(flavour, self.truecolor);
        let gfm = gfm_theme(&p, !light, self.truecolor);
        let options = Options {
            width,
            theme: &gfm,
            repo: Some(&self.repo),
        };
        let picker = self.picker();
        let pictures_shown = picker.protocol_type() != ProtocolType::Halfblocks;
        let mut items = header(&preview.row, width as usize, &p, now, &self.viewer);
        let mut jobs = Vec::new();
        add_post(
            &mut items,
            &mut jobs,
            &thread.body,
            &options,
            pictures_shown,
        );
        for (comment, text) in &thread.comments {
            items.push(Item::Line(Line::default()));
            let side = if comment.is_bot {
                " · bot"
            } else if comment.on_team {
                " · team"
            } else {
                ""
            };
            let name = if comment.author == self.viewer {
                p.lavender
            } else {
                p.subtext1
            };
            let mut head = vec![
                Span::styled(comment.author.clone(), Style::new().fg(name).bold()),
                Span::styled(
                    format!("{side} · {} ago ", ago(comment.at, now)),
                    p.overlay1,
                ),
            ];
            let used: usize = head.iter().map(Span::width).sum();
            head.push(Span::styled(
                "─".repeat((width as usize).saturating_sub(used)),
                p.surface1,
            ));
            items.push(Item::Line(Line::from(fit(head, width as usize))));
            add_post(&mut items, &mut jobs, text, &options, pictures_shown);
        }
        items.push(Item::Line(Line::default()));
        items.push(Item::Line(Line::styled(
            format!(
                "End of #{}. o opens it on GitHub.",
                preview.row.issue.number
            ),
            p.overlay0,
        )));
        let mut page = Page::new(items, width, &gfm);
        let mut keys = Vec::with_capacity(jobs.len());
        let background = self.worker.is_some();
        for (index, job) in jobs.into_iter().enumerate() {
            let key = match &job {
                Job::Fetch { written, .. } => image_key(written),
                Job::Draw { source, dark } => diagram_key(source, *dark),
                Job::Text { .. } | Job::Never(_) => String::new(),
            };
            match (&job, self.pictures.got.get(&key)) {
                (Job::Never(why), _) => page.show_failure(index, why),
                (Job::Text { source }, _) => {
                    match guarded(|| ratatui_gfm::mermaid::text(source, width, &gfm))
                        .and_then(|lines| lines)
                    {
                        Ok(lines) => page.show_lines(index, lines),
                        Err(why) => page.show_failure(index, &why),
                    }
                }
                (_, Some(Got::Image(image))) => page.show_image(index, image.clone(), &picker),
                (_, Some(Got::Failed(why))) => page.show_failure(index, why),
                (_, Some(Got::Loading)) => {}
                (Job::Draw { source, dark }, None) if !background => {
                    // A headless render draws a diagram at once: it needs no network.
                    let got = guarded(|| ratatui_gfm::mermaid::image(source, *dark))
                        .and_then(|image| image);
                    match &got {
                        Ok(image) => page.show_image(index, image.clone(), &picker),
                        Err(why) => page.show_failure(index, why),
                    }
                    self.pictures.got.insert(
                        key.clone(),
                        match got {
                            Ok(image) => Got::Image(image),
                            Err(why) => Got::Failed(why),
                        },
                    );
                }
                (Job::Fetch { .. }, None) if !background => {}
                (_, None) => {
                    self.pictures.got.insert(key.clone(), Got::Loading);
                    start(job, key.clone(), self.pictures.send.clone(), &self.repo);
                }
            }
            keys.push(key);
        }
        if let Some(preview) = &mut self.preview {
            preview.page = Some(Built {
                width,
                light,
                page,
                keys,
            });
        }
    }
}

/// The lines above the issue's text: its title, who opened it, its status and its fix.
fn header(
    row: &IssueRow,
    width: usize,
    p: &Palette,
    now: jiff::Timestamp,
    viewer: &str,
) -> Vec<Item> {
    let issue = &row.issue;
    let mut lines: Vec<Line<'static>> = wrap(&issue.title, width)
        .into_iter()
        .map(|line| Line::styled(line, Style::new().fg(p.text).bold()))
        .collect();
    let comments = match issue.comment_count {
        0 => "no comments".to_owned(),
        1 => "1 comment".to_owned(),
        n => format!("{n} comments"),
    };
    let name = if issue.author == viewer {
        p.lavender
    } else {
        p.subtext1
    };
    let mut about = vec![
        Span::styled(format!("#{}  ", issue.number), p.overlay1),
        Span::styled(issue.author.clone(), name),
        Span::styled(
            format!(" opened {} ago", ago(issue.created_at, now)),
            p.overlay1,
        ),
        Span::styled("  ·  ", p.overlay0),
        Span::styled(comments, p.overlay1),
    ];
    if !issue.labels.is_empty() {
        about.push(Span::styled("  ·  ", p.overlay0));
        about.push(Span::styled(issue.labels.join(", "), p.subtext0));
    }
    lines.push(Line::from(fit(about, width)));
    let mut status = vec![Span::styled(
        format!("{} {}", theme::issue_glyph(row.status), row.status.name()),
        Style::new().fg(p.issue_status(row.status)).bold(),
    )];
    if let Some(fix) = issue.fixes.first() {
        status.push(Span::styled(format!("   #{fix} will close it"), p.overlay1));
    }
    if !issue.assignees.is_empty() {
        status.push(Span::styled(
            format!("   assigned to {}", issue.assignees.join(", ")),
            p.overlay1,
        ));
    }
    lines.push(Line::from(fit(status, width)));
    lines.push(Line::styled("━".repeat(width), p.surface1));
    lines.push(Line::default());
    lines.into_iter().map(Item::Line).collect()
}

/// Adds one text, the issue's or a comment's, to `items`, and how to get each of its
/// pictures to `jobs`.
fn add_post(
    items: &mut Vec<Item>,
    jobs: &mut Vec<Job>,
    text: &Text,
    options: &Options,
    pictures_shown: bool,
) {
    let rendered = guarded(|| ratatui_gfm::render(&text.markdown, options)).unwrap_or_else(|why| {
        // Shown as it was written, which is still readable.
        let faint = Style::new().fg(options.theme.faint);
        let mut lines = vec![Item::Line(Line::styled(format!("This text {why}:"), faint))];
        lines.extend(
            wrap(&text.markdown, options.width as usize)
                .into_iter()
                .map(|line| Item::Line(Line::raw(line))),
        );
        lines
    });
    let links = github::picture_links(&text.html);
    let mut images = 0;
    for item in &rendered {
        let Item::Picture(picture) = item else {
            continue;
        };
        jobs.push(match &picture.source {
            Source::Image(written) => {
                let job = match source_of(written, images, &links) {
                    Some(src) => Job::Fetch {
                        written: written.clone(),
                        src,
                    },
                    None => Job::Never("not in the page GitHub made of it".to_owned()),
                };
                images += 1;
                job
            }
            Source::Mermaid(source) if pictures_shown => Job::Draw {
                source: source.clone(),
                dark: options.theme.dark,
            },
            Source::Mermaid(source) => Job::Text {
                source: source.clone(),
            },
        });
    }
    if rendered.is_empty() {
        let none = Line::styled("No description.", Style::new().fg(options.theme.faint));
        items.push(Item::Line(none));
    }
    for item in rendered {
        // An image's alt text goes under it as a caption, unless it is the "Image" that
        // GitHub writes for a picture dropped in without one.
        let caption = match &item {
            Item::Picture(picture) if matches!(picture.source, Source::Image(_)) => {
                let alt = picture.alt.trim();
                (!alt.is_empty() && !alt.eq_ignore_ascii_case("image")).then(|| alt.to_owned())
            }
            _ => None,
        };
        items.push(item);
        if let Some(alt) = caption {
            let style = Style::new().fg(options.theme.faint).italic();
            items.extend(
                wrap(&alt, options.width as usize)
                    .into_iter()
                    .map(|line| Item::Line(Line::styled(line, style))),
            );
        }
    }
}

/// Where to fetch the picture the Markdown linked as `written`, the `nth` picture of its
/// text: the link GitHub's HTML gives for it. It is found by the link; else, for an
/// attachment, by its asset id, which GitHub's signed link carries in place of the link
/// the Markdown wrote; else by its place.
fn source_of(written: &str, nth: usize, links: &[PictureLink]) -> Option<String> {
    let asset = written
        .split_once("/user-attachments/assets/")
        .map(|(_, id)| id.trim_end_matches('/'))
        .filter(|id| id.len() >= 8 && !id.contains('/'));
    let found = links
        .iter()
        .find(|link| link.written.iter().any(|w| w == written))
        .or_else(|| {
            let asset = asset?;
            links.iter().find(|link| link.src.contains(asset))
        })
        .or_else(|| links.get(nth))?;
    found.src.starts_with("https://").then(|| found.src.clone())
}

fn image_key(written: &str) -> String {
    format!("image {written}")
}

fn diagram_key(source: &str, dark: bool) -> String {
    let flavour = if dark { "dark" } else { "light" };
    format!("diagram {flavour} {source}")
}

/// Starts getting one picture in the background. Its answer comes back as
/// [`Loaded::Picture`] with `key`.
fn start(job: Job, key: String, send: Sender<Loaded>, repo: &str) {
    let repo = repo.to_owned();
    std::thread::spawn(move || {
        let got = match job {
            Job::Fetch { written, src } => fetch(&repo, &written, &src),
            Job::Draw { source, dark } => {
                guarded(|| ratatui_gfm::mermaid::image(&source, dark)).and_then(|image| image)
            }
            Job::Text { .. } | Job::Never(_) => return,
        };
        let _ = send.send(Loaded::Picture(key, got));
    });
}

/// Fetches the picture at `src`, or takes it from the cache, where it is kept under the
/// link the Markdown wrote.
fn fetch(repo: &str, written: &str, src: &str) -> Result<DynamicImage, String> {
    let cached = cache_file(repo, written);
    if let Some(bytes) = cached.as_ref().and_then(|file| std::fs::read(file).ok()) {
        return guarded(|| ratatui_gfm::decode(&bytes)).and_then(|image| image);
    }
    // ureq takes rustls's process-wide cryptography, which is ring here. Installing it a
    // second time fails, and that is fine. rustls marks ring's provider deprecated only
    // because it has no post-quantum key exchange, which fetching a picture does not need;
    // the provider that has one, aws-lc, does not build under Nix without a system copy.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(FETCH_TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(src)
        .call()
        .map_err(|e| format!("could not fetch it: {e}"))?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("could not fetch it: {e}"))?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err("larger than 20 MB".to_owned());
    }
    let image = guarded(|| ratatui_gfm::decode(&bytes)).and_then(|image| image)?;
    if let Some(file) = cached
        && let Some(dir) = file.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let _ = std::fs::write(file, &bytes);
    }
    Ok(image)
}

/// Where the picture linked as `written` in `repo` is kept: a file named after a hash of
/// both, in gh-tui's folder in the cache home.
fn cache_file(repo: &str, written: &str) -> Option<PathBuf> {
    let cache = match std::env::var_os("XDG_CACHE_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".cache"),
    };
    let mut hasher = DefaultHasher::new();
    (repo.to_lowercase(), written).hash(&mut hasher);
    Some(
        cache
            .join("gh-tui")
            .join("pictures")
            .join(format!("{:016x}", hasher.finish())),
    )
}

/// The renderer's colors, from gh-tui's palette of one flavour.
fn gfm_theme(p: &Palette, dark: bool, truecolor: bool) -> ratatui_gfm::Theme {
    ratatui_gfm::Theme {
        text: p.text,
        muted: p.subtext0,
        faint: p.overlay1,
        headings: [p.red, p.peach, p.yellow, p.green, p.sapphire, p.lavender],
        link: p.blue,
        code: p.peach,
        code_background: p.mantle,
        rule: p.surface2,
        done: p.green,
        alerts: [p.blue, p.green, p.mauve, p.yellow, p.red],
        dark,
        rgb: if truecolor {
            ratatui::style::Color::Rgb
        } else {
            theme::nearest
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_guarded_work_is_an_error() {
        let caught = guarded(|| -> u8 { panic!("bad diagram") });
        assert_eq!(caught, Err("it broke the renderer".to_owned()));
        assert!(!panic_is_guarded(), "the guard is off again");
        assert_eq!(guarded(|| 7), Ok(7));
    }

    #[test]
    fn a_picture_is_fetched_from_the_link_github_gives_it() {
        let links = vec![
            PictureLink {
                written: vec!["https://example.com/a.png".into()],
                src: "https://camo.githubusercontent.com/a".into(),
            },
            PictureLink {
                written: vec!["https://example.com/b.png".into()],
                src: "https://camo.githubusercontent.com/b".into(),
            },
        ];
        assert_eq!(
            source_of("https://example.com/b.png", 0, &links).as_deref(),
            Some("https://camo.githubusercontent.com/b"),
            "by its link"
        );
        assert_eq!(
            source_of("b.png", 1, &links).as_deref(),
            Some("https://camo.githubusercontent.com/b"),
            "else by its place"
        );
        assert_eq!(source_of("c.png", 2, &links), None);
        // As GitHub gives an attachment, even in a public repository.
        let signed = vec![
            PictureLink {
                written: vec![
                    "https://private-user-images.githubusercontent.com/7/1-aaaa1111-bb.png?jwt=x"
                        .into(),
                ],
                src: "https://private-user-images.githubusercontent.com/7/1-aaaa1111-bb.png?jwt=x"
                    .into(),
            },
            PictureLink {
                written: vec![
                    "https://private-user-images.githubusercontent.com/7/2-cccc2222-dd.png?jwt=y"
                        .into(),
                ],
                src: "https://private-user-images.githubusercontent.com/7/2-cccc2222-dd.png?jwt=y"
                    .into(),
            },
        ];
        assert_eq!(
            source_of(
                "https://github.com/user-attachments/assets/cccc2222-dd",
                0,
                &signed
            )
            .as_deref(),
            Some("https://private-user-images.githubusercontent.com/7/2-cccc2222-dd.png?jwt=y"),
            "by the asset id, though it is the first picture written"
        );
        let plain = vec![PictureLink {
            written: vec!["http://example.com/c.png".into()],
            src: "http://example.com/c.png".into(),
        }];
        assert_eq!(
            source_of("http://example.com/c.png", 0, &plain),
            None,
            "only over https"
        );
    }
}
