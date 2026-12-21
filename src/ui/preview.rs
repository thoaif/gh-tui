//! The conversation of an issue or a pull request, the first tab of its page: its text and
//! its comments, rendered as GitHub shows them, with pictures and Mermaid diagrams. The page
//! opens in the config's `preview_theme`, and `t` switches between Mocha and Latte for the
//! session.
//!
//! An issue shows every comment. A pull request shows its comments, its reviews with the
//! threads each started, and its runs of commits. A thread links to its line in Files. Resolved
//! threads and what bots wrote fold to one line each, and `z` unfolds them. A note on the
//! pull request sits where its basis puts it in the timeline.
//!
//! The text is read when the page opens. Pictures are fetched and diagrams drawn in the
//! background, and each is kept for the session. A fetched picture is also kept in
//! `~/.cache/gh-tui/pictures`, so it is fetched once.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui_gfm::{DynamicImage, Item, Options, Page, Picker, ProtocolType, Source};

use super::tab::Id;
use super::text::{fit, truncate, wrap};
use super::theme::{self, Palette};
use super::{Action, App, Hit, ItemKind, ago, day};
use crate::github::{self, PictureLink};
use crate::model::{
    Checks, Commit, Conversation, Found, FoundItem, IssueComment, ReviewPost, ReviewState,
    ReviewThread, Snapshot, State, Text, Thread, TimelineItem,
};
use crate::records::{Record, basis};
use crate::rules::{self, IssueRow, Row};
use crate::units;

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
pub(super) fn guarded<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    GUARDED.with(|guarded| guarded.set(true));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    GUARDED.with(|guarded| guarded.set(false));
    result.map_err(|_| "it broke the renderer".to_owned())
}

/// True when a panic on this thread is one [`guarded`] catches.
pub(super) fn panic_is_guarded() -> bool {
    GUARDED.with(Cell::get)
}

/// The conversation of one item of a page.
pub(super) struct Preview {
    subject: Subject,
    /// A push or reopening the page starts a new read with its own tag.
    tag: u64,
    /// Open in the TUI, which lists only open items. A page of one item read by its
    /// number can be of one that is closed or merged.
    state: State,
    /// Resolved threads and what bots wrote are shown in full.
    pub(super) unfolded: bool,
    /// The first row shown.
    pub(super) top: usize,
    page: Option<Built>,
}

impl Preview {
    /// Its page, when it is made, with the keys of its pictures.
    pub(super) fn page(&mut self) -> Option<(&mut Page, &[String])> {
        let built = self.page.as_mut()?;
        Some((&mut built.page, built.keys.as_slice()))
    }

    /// Its page, when it is made.
    pub(super) fn built(&self) -> Option<&Page> {
        self.page.as_ref().map(|built| &built.page)
    }

    /// The keys of the pictures of its page.
    pub(super) fn picture_keys(&self) -> &[String] {
        self.page
            .as_ref()
            .map_or(&[], |built| built.keys.as_slice())
    }

    /// True while its text is being read.
    pub(super) fn reading(&self) -> bool {
        self.subject.read().is_none()
    }

    pub(super) fn is_pull(&self) -> bool {
        self.subject.is_pull()
    }

    pub(super) fn conversation(&self) -> Option<&Conversation> {
        match &self.subject {
            Subject::Pull {
                conversation: Some(Ok(talk)),
                ..
            } => Some(talk),
            _ => None,
        }
    }

    /// How the item ended, as GitHub names and colours it: `None` while it is open.
    pub(super) fn ended(&self) -> Option<(&'static str, &'static str)> {
        how_it_ended(self.state, self.subject.is_pull())
    }

    pub(super) fn number(&self) -> u64 {
        self.subject.number()
    }

    pub(super) fn id(&self) -> Id {
        match self.subject {
            Subject::Issue { .. } => Id::issue(self.number()),
            Subject::Pull { .. } => Id::pr(self.number()),
        }
    }

    pub(super) fn item(&self) -> crate::fields::Item<'_> {
        match &self.subject {
            Subject::Pull { row, .. } => crate::fields::Item::Pr(row),
            Subject::Issue { row, .. } => crate::fields::Item::Issue(row),
        }
    }

    /// The item's link on GitHub.
    pub(super) fn url(&self) -> &str {
        match &self.subject {
            Subject::Issue { row, .. } => &row.issue.url,
            Subject::Pull { row, .. } => &row.pr.url,
        }
    }

    /// The item's title.
    pub(super) fn title(&self) -> &str {
        match &self.subject {
            Subject::Issue { row, .. } => &row.issue.title,
            Subject::Pull { row, .. } => &row.pr.title,
        }
    }
}

/// What a preview shows, as the list had it when the preview opened, and its text once
/// read.
enum Subject {
    Issue {
        row: Box<IssueRow>,
        thread: Option<Result<Thread, String>>,
    },
    Pull {
        row: Box<Row>,
        conversation: Option<Result<Conversation, String>>,
    },
}

impl Subject {
    fn number(&self) -> u64 {
        match self {
            Self::Issue { row, .. } => row.issue.number,
            Self::Pull { row, .. } => row.pr.number,
        }
    }

    fn is_pull(&self) -> bool {
        matches!(self, Self::Pull { .. })
    }

    /// `None` while the text is being read, then why it could not be, if it could not.
    fn read(&self) -> Option<Result<(), &str>> {
        let read = match self {
            Self::Issue { thread, .. } => thread.as_ref().map(|t| t.as_ref().map(|_| ())),
            Self::Pull { conversation, .. } => {
                conversation.as_ref().map(|c| c.as_ref().map(|_| ()))
            }
        };
        read.map(|read| read.map_err(String::as_str))
    }
}

/// A page made for one width, one flavour, folded or not and one state of the note, and
/// the key of each of its pictures.
struct Built {
    width: u16,
    light: bool,
    unfolded: bool,
    note: Option<Record>,
    status: Option<String>,
    page: Page,
    keys: Vec<String>,
    /// One per thread, including a gap for one hidden by a folded bot review.
    thread_links: Vec<Option<ThreadLink>>,
}

/// The path and line of a thread. Keep the item because pictures above it can grow.
struct ThreadLink {
    item: usize,
    width: u16,
}

/// The order used both for conversation links and for threads in Files.
pub(super) fn threads(talk: &Conversation) -> impl Iterator<Item = &ReviewThread> {
    talk.timeline
        .iter()
        .flat_map(|item| match item {
            TimelineItem::Review(review) => review.threads.as_slice(),
            _ => &[],
        })
        .chain(&talk.loose_threads)
}

/// What the background sends back.
pub(super) enum Loaded {
    Thread(u64, Result<Thread, String>),
    Conversation(u64, Result<Conversation, String>),
    Picture(String, Result<DynamicImage, String>),
}

/// A picture of the session, by key.
pub(super) enum Got {
    Loading,
    Image(DynamicImage),
    Failed(String),
}

/// How one picture of a page is got.
pub(super) enum Job {
    /// Fetch the picture at `src`. `written` is the link the Markdown gave, which names it
    /// in the cache, since a signed link changes with every read.
    Fetch { written: String, src: String },
    /// Read the picture in a file on this machine.
    File { path: PathBuf, key: String },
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
    pub(super) got: HashMap<String, Got>,
    /// Threads given by `show_thread`, for a headless render, which reads nothing itself.
    given: HashMap<u64, Thread>,
    /// Conversations given by `show_conversation`, likewise.
    given_conversations: HashMap<u64, Conversation>,
    /// How the terminal shows pictures. Without one, they are drawn in half blocks.
    pub picker: Option<Picker>,
}

impl Pictures {
    fn ask(&self, repo: &str, subject: &Subject, tag: u64) {
        let (number, pull) = (subject.number(), subject.is_pull());
        let send = self.send.clone();
        let repo = repo.to_owned();
        std::thread::spawn(move || {
            let why = |e: anyhow::Error| format!("{e:#}");
            let loaded = if pull {
                Loaded::Conversation(tag, github::fetch_conversation(&repo, number).map_err(why))
            } else {
                Loaded::Thread(number, github::fetch_thread(&repo, number).map_err(why))
            };
            let _ = send.send(loaded);
        });
    }

    pub fn new() -> Self {
        let (send, receive) = mpsc::channel();
        Self {
            send,
            receive,
            got: HashMap::new(),
            given: HashMap::new(),
            given_conversations: HashMap::new(),
            picker: None,
        }
    }
}

impl App {
    /// The conversation of item `id`, as the list has it, with its text being read.
    pub(super) fn talk_of(&mut self, id: Id) -> Option<Preview> {
        let subject = match id.kind {
            ItemKind::Issue => Subject::Issue {
                row: Box::new(self.issue_row(id.key.number()?)?.clone()),
                thread: None,
            },
            ItemKind::Pr => Subject::Pull {
                row: Box::new(self.row(id.key.number()?)?.clone()),
                conversation: None,
            },
            ItemKind::Unit => return None,
        };
        Some(self.talk(subject, State::Open))
    }

    /// Opens the page of `found` alone, without the list: for `gh-tui preview`. The item
    /// is drawn as the list would draw it, with its status worked out from it alone, or how
    /// it ended when it is not open. Closing the page ends the app, and nothing it does
    /// writes the records file.
    pub fn preview_alone(&mut self, found: Found) {
        self.alone = true;
        self.read_on_open = false;
        self.show_found(found);
    }

    pub(super) fn show_found(&mut self, found: Found) {
        if self.alone || self.viewer.is_empty() {
            self.viewer.clone_from(&found.viewer);
        }
        let subject = match found.item {
            FoundItem::Pr(pr) => {
                let snapshot = Snapshot {
                    repo: self.repo.clone(),
                    viewer: found.viewer,
                    fetched_at: found.fetched_at,
                    rate_remaining: None,
                    prs: vec![pr],
                };
                // As the list's rows are made, which keeps drafts and every base.
                let row = units::rows(&snapshot, &self.rules).into_iter().next();
                let row = row.expect("units::rows keeps every pull request");
                if self.alone {
                    self.rows = vec![row.clone()];
                }
                Subject::Pull {
                    row: Box::new(row),
                    conversation: None,
                }
            }
            FoundItem::Issue(issue) => {
                let row = rules::issue_row(&issue, self.now(), self.quiet_days);
                if self.alone {
                    self.issue_rows = vec![row.clone()];
                }
                Subject::Issue {
                    row: Box::new(row),
                    thread: None,
                }
            }
        };
        let talk = self.talk(subject, found.state);
        self.show_page(talk.id(), vec![talk], None);
    }

    /// The conversation of `subject`, with its text being read.
    fn talk(&mut self, mut subject: Subject, state: State) -> Preview {
        // Outside a terminal, as in a headless render, nothing is read in the background;
        // the text comes through `show_thread` or `show_conversation`.
        let headless = !self.live;
        match &mut subject {
            Subject::Issue { row, thread } if headless => {
                *thread = self.pictures.given.get(&row.issue.number).cloned().map(Ok);
            }
            Subject::Pull { row, conversation } if headless => {
                let given = self.pictures.given_conversations.get(&row.pr.number);
                *conversation = given.cloned().map(Ok);
            }
            _ => {}
        }
        self.last_tag += 1;
        let tag = self.last_tag;
        if !headless {
            self.pictures.ask(&self.repo, &subject, tag);
        }
        Preview {
            subject,
            tag,
            state,
            unfolded: false,
            top: 0,
            page: None,
        }
    }

    /// A push or a new base can move the lines of a review thread. Keep the tab and its
    /// scroll position, but discard its old text and any reply still on the way.
    pub(super) fn refresh_talks(&mut self) {
        if self.read_only_page() {
            return;
        }
        let Some(page) = &mut self.page else { return };
        for talk in &mut page.talks {
            let Subject::Pull { row, conversation } = &mut talk.subject else {
                continue;
            };
            let Some(latest) = self.rows.iter().find(|r| r.pr.number == row.pr.number) else {
                continue;
            };
            if latest.pr.head_oid == row.pr.head_oid && latest.pr.base_oid == row.pr.base_oid {
                continue;
            }
            row.as_mut().clone_from(latest);
            *conversation = None;
            talk.page = None;
            self.last_tag += 1;
            talk.tag = self.last_tag;
            if self.live {
                self.pictures.ask(&self.repo, &talk.subject, talk.tag);
            } else {
                self.pictures.given_conversations.remove(&row.pr.number);
            }
        }
    }

    /// Gives issue `number` the text `thread`, as if it had been read: for a headless
    /// render, whose pages read nothing themselves.
    pub fn show_thread(&mut self, number: u64, thread: Thread) {
        self.pictures.given.insert(number, thread.clone());
        self.thread_read(number, Ok(thread));
    }

    /// Gives pull request `number` its `conversation`, as if it had been read: for a
    /// headless render.
    pub fn show_conversation(&mut self, number: u64, conversation: Conversation) {
        self.pictures
            .given_conversations
            .insert(number, conversation.clone());
        if let Some(page) = &self.page
            && let Some(part) = page.part_of(number)
        {
            self.conversation_read(page.talks[part].tag, Ok(conversation));
        }
    }

    /// Draws pictures for the terminal `picker` describes. The TUI asks the terminal at
    /// start; a headless render draws them in half blocks unless it is given one.
    pub fn set_picker(&mut self, picker: Picker) {
        self.pictures.picker = Some(picker);
    }

    /// Gives the page the picture the Markdown linked as `written`, as if it had been
    /// fetched. For a headless render.
    pub fn show_picture(&mut self, written: &str, image: DynamicImage) {
        self.picture_got(image_key(written), Ok(image));
    }

    fn talks_mut(&mut self) -> impl Iterator<Item = &mut Preview> {
        self.page.iter_mut().flat_map(|page| page.talks.iter_mut())
    }

    fn thread_read(&mut self, number: u64, read: Result<Thread, String>) {
        for talk in self.talks_mut() {
            if let Subject::Issue { row, thread } = &mut talk.subject
                && row.issue.number == number
            {
                *thread = Some(read.clone());
                talk.page = None;
            }
        }
    }

    fn conversation_read(&mut self, tag: u64, read: Result<Conversation, String>) {
        if let Some(page) = &mut self.page
            && let Some(talk) = page.talks.iter_mut().find(|talk| talk.tag == tag)
            && let Subject::Pull { row, conversation } = &mut talk.subject
        {
            let number = row.pr.number;
            *conversation = Some(read);
            talk.page = None;
            self.invalidate_diff(number);
        }
    }

    fn picture_got(&mut self, key: String, got: Result<DynamicImage, String>) {
        let got = match got {
            Ok(image) => Got::Image(image),
            Err(why) => Got::Failed(why),
        };
        let picker = self.picker();
        if let Some(page) = &mut self.page {
            for (page, keys) in page.pages() {
                for (index, _) in keys.iter().enumerate().filter(|(_, k)| **k == key) {
                    match &got {
                        Got::Image(image) => page.show_image(index, image.clone(), &picker),
                        Got::Failed(why) => page.show_failure(index, why),
                        Got::Loading => {}
                    }
                }
            }
        }
        self.pictures.got.insert(key, got);
    }

    /// Takes what the page's background work has sent.
    pub(super) fn take_preview_events(&mut self) {
        let loaded: Vec<Loaded> = self.pictures.receive.try_iter().collect();
        for loaded in loaded {
            match loaded {
                Loaded::Thread(number, thread) => self.thread_read(number, thread),
                Loaded::Conversation(tag, read) => self.conversation_read(tag, read),
                Loaded::Picture(key, got) => self.picture_got(key, got),
            }
        }
    }

    pub(super) fn picker(&self) -> Picker {
        self.pictures
            .picker
            .clone()
            .unwrap_or_else(Picker::halfblocks)
    }

    /// Draws conversation `part` of the page in `area`, or that its text is being read or
    /// could not be. Gives its place and the last place it can scroll to.
    pub(super) fn render_talk(
        &mut self,
        frame: &mut Frame,
        part: usize,
        area: Rect,
        p: &Palette,
        light: bool,
    ) -> (usize, usize) {
        self.build_talk(part, area.width, light);
        let spinner = super::spinner(self.started);
        let Some(talk) = self.page.as_mut().map(|page| &mut page.talks[part]) else {
            return (0, 0);
        };
        let number = talk.number();
        let message = match talk.subject.read() {
            None => Some(Line::styled(
                format!("{spinner} Reading #{number} from GitHub…"),
                p.overlay1,
            )),
            Some(Err(e)) => Some(Line::styled(
                format!("Could not read #{number}: {e}"),
                p.red,
            )),
            Some(Ok(())) => None,
        };
        if let Some(message) = message {
            let middle = Rect {
                y: area.y + area.height / 2,
                height: 1,
                ..area
            };
            frame.render_widget(message.centered(), middle);
            return (0, 0);
        }
        let Some(built) = &talk.page else {
            return (0, 0);
        };
        let most = built.page.height().saturating_sub(area.height as usize);
        talk.top = talk.top.min(most);
        built.page.render(area, frame.buffer_mut(), talk.top);
        let mut items = built.page.item_rows().enumerate();
        for (index, link) in built.thread_links.iter().enumerate() {
            let Some(link) = link else { continue };
            let Some((_, row)) = items.find(|(i, _)| *i == link.item) else {
                break;
            };
            if row >= talk.top + usize::from(area.height) {
                break;
            }
            if row >= talk.top {
                let y = area.y + (row - talk.top) as u16;
                let at = Rect::new(area.x + BAR as u16, y, link.width, 1);
                self.hits.push((at, Hit::Act(Action::DiffLine(index))));
            }
        }
        (talk.top, most)
    }

    /// Makes conversation `part`'s page for `width` and the flavour in use, unless it is
    /// made already, and starts getting the pictures that are not got yet.
    fn build_talk(&mut self, part: usize, width: u16, light: bool) {
        let now = self.now();
        let Some(talk) = self.page.as_ref().map(|page| &page.talks[part]) else {
            return;
        };
        if talk.subject.read() != Some(Ok(())) {
            return;
        }
        // A pull request's page shows its note, which can change while it is open.
        let note = match &talk.subject {
            Subject::Pull { row, .. } => self.records.records.get(&row.pr.number).cloned(),
            Subject::Issue { .. } => None,
        };
        // So can its status, when the rules read the records file. An item that is not
        // open shows how it ended instead.
        let item = talk.item();
        let ended = how_it_ended(talk.state, talk.subject.is_pull());
        let status = if ended.is_none() {
            self.status_id(item)
        } else {
            None
        };
        if talk.page.as_ref().is_some_and(|built| {
            built.width == width
                && built.light == light
                && built.unfolded == talk.unfolded
                && built.note == note
                && built.status.as_deref() == status
        }) {
            return;
        }
        let unfolded = talk.unfolded;
        let flavour = if light {
            crate::config::Theme::Light
        } else {
            crate::config::Theme::Dark
        };
        let p = Palette::new(flavour, self.truecolor);
        let gfm = gfm_theme(&p, !light, self.truecolor);
        let picker = self.picker();
        let pen = Pen {
            options: Options {
                width,
                theme: &gfm,
                repo: Some(&self.repo),
            },
            p,
            now,
            viewer: &self.viewer,
            pictures_shown: picker.protocol_type() != ProtocolType::Halfblocks,
            status: ended.map_or_else(
                || {
                    let color = status
                        .and_then(|id| self.status_field().option(id))
                        .and_then(|option| option.color.as_deref());
                    (self.status_name(item), color)
                },
                |(name, color)| (name, Some(color)),
            ),
            open: ended.is_none(),
        };
        let status = status.map(str::to_owned);
        let mut jobs = Vec::new();
        let mut thread_links = Vec::new();
        let items = match &talk.subject {
            Subject::Issue {
                row,
                thread: Some(Ok(thread)),
            } => issue_items(&pen, row, thread, &mut jobs),
            Subject::Pull {
                row,
                conversation: Some(Ok(conversation)),
            } => self.pull_items(
                &pen,
                row,
                conversation,
                unfolded,
                &mut jobs,
                &mut thread_links,
            ),
            _ => return,
        };
        let mut page = Page::new(items, width, &gfm);
        let keys = self.get_pictures(&mut page, jobs, width, &gfm);
        if let Some(talk) = self.page.as_mut().map(|page| &mut page.talks[part]) {
            talk.page = Some(Built {
                width,
                light,
                unfolded,
                note,
                status,
                page,
                keys,
                thread_links,
            });
        }
    }
}

impl App {
    /// Shows on `page` each picture of `jobs` that is got already, and starts getting the
    /// others. Gives the key of each, by which the picture comes back.
    pub(super) fn get_pictures(
        &mut self,
        page: &mut Page,
        jobs: Vec<Job>,
        width: u16,
        gfm: &ratatui_gfm::Theme,
    ) -> Vec<String> {
        let picker = self.picker();
        let mut keys = Vec::with_capacity(jobs.len());
        let background = self.live;
        for (index, job) in jobs.into_iter().enumerate() {
            let key = match &job {
                Job::Fetch { written, .. } => image_key(written),
                Job::File { key, .. } => key.clone(),
                Job::Draw { source, dark } => diagram_key(source, *dark),
                Job::Text { .. } | Job::Never(_) => String::new(),
            };
            match (&job, self.pictures.got.get(&key)) {
                (Job::Never(why), _) => page.show_failure(index, why),
                (Job::Text { source }, _) => {
                    match guarded(|| ratatui_gfm::mermaid::text(source, width, gfm))
                        .and_then(|lines| lines)
                    {
                        Ok(lines) => page.show_lines(index, lines),
                        Err(why) => page.show_failure(index, &why),
                    }
                }
                (_, Some(Got::Image(image))) => page.show_image(index, image.clone(), &picker),
                (_, Some(Got::Failed(why))) => page.show_failure(index, why),
                (_, Some(Got::Loading)) => {}
                (Job::Draw { .. } | Job::File { .. }, None) if !background => {
                    // A headless render draws a diagram, or reads a picture on this
                    // machine, at once: neither needs the network.
                    let got = get(job, &self.repo);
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
        keys
    }
}

/// The columns of the bar in front of a review thread's lines.
const BAR: usize = 3;
/// The most lines of a thread's diff shown: its first line, which says where it is, and
/// the lines down to the one the thread is on.
const HUNK_LINES: usize = 4;

/// What drawing a page needs besides what it shows.
struct Pen<'a> {
    options: Options<'a>,
    p: Palette,
    now: Timestamp,
    viewer: &'a str,
    /// The terminal shows pictures, so a Mermaid diagram is drawn as one.
    pictures_shown: bool,
    /// The name of the item's status, and the color its option names.
    status: (&'a str, Option<&'a str>),
    /// The item is open. A closed or merged one says nothing of the issues it closes or
    /// the pull request that will close it.
    open: bool,
}

/// How an item that is not open ended, as GitHub names and colours it: `None` while it is
/// open.
fn how_it_ended(state: State, pull: bool) -> Option<(&'static str, &'static str)> {
    match state {
        State::Open => None,
        State::Merged => Some(("Merged", "mauve")),
        State::Closed if pull => Some(("Closed", "red")),
        State::Closed => Some(("Closed", "mauve")),
        State::NotPlanned => Some(("Closed as not planned", "overlay1")),
        State::Duplicate => Some(("Closed as duplicate", "overlay1")),
    }
}

impl Pen<'_> {
    fn width(&self) -> usize {
        self.options.width as usize
    }

    fn status(&self) -> Span<'static> {
        let (name, color) = self.status;
        let color = color.and_then(|color| self.p.named(color));
        let style = Style::new().fg(color.unwrap_or(self.p.subtext1)).bold();
        Span::styled(name.to_owned(), style)
    }

    /// The color of a login: lavender for the viewer.
    fn name(&self, login: &str) -> Style {
        Style::new().fg(if login == self.viewer {
            self.p.lavender
        } else {
            self.p.subtext1
        })
    }
}

/// An issue's page: its header, its text and every comment.
fn issue_items(pen: &Pen, row: &IssueRow, thread: &Thread, jobs: &mut Vec<Job>) -> Vec<Item> {
    let mut items = header(row, pen);
    let empty = Some("No description.");
    add_post(&mut items, jobs, &thread.body, pen, pen.width(), empty);
    for (comment, text) in &thread.comments {
        items.push(blank());
        items.push(Item::Line(byline(pen, comment, None, false, pen.width())));
        add_post(&mut items, jobs, text, pen, pen.width(), empty);
    }
    items.push(blank());
    items.push(Item::Line(Line::styled(
        format!("End of #{}. o opens it on GitHub.", row.issue.number),
        pen.p.overlay0,
    )));
    items
}

impl App {
    /// A pull request's page: its header and description, then its timeline, with a note
    /// on it where it belongs, and the threads of reviews not in the timeline.
    fn pull_items(
        &self,
        pen: &Pen,
        row: &Row,
        talk: &Conversation,
        unfolded: bool,
        jobs: &mut Vec<Job>,
        thread_links: &mut Vec<Option<ThreadLink>>,
    ) -> Vec<Item> {
        let (p, width) = (&pen.p, pen.width());
        let number = row.pr.number;
        // Alone, no issues are read: its own closing references say which it closes.
        let closes: Vec<u64> = if self.read_only_page() {
            row.pr.closes.iter().map(|issue| issue.number).collect()
        } else {
            self.issue_rows
                .iter()
                .filter(|issue| issue.issue.fixes.contains(&number))
                .map(|issue| issue.issue.number)
                .collect()
        };
        let mut items = pull_header(pen, row, talk, &closes);
        add_post(
            &mut items,
            jobs,
            &talk.body,
            pen,
            width,
            Some("No description."),
        );
        if talk.earlier > 0 {
            items.push(blank());
            items.push(Item::Line(Line::styled(
                format!(
                    "⋯ {} earlier comments, reviews and commits are only on GitHub.",
                    talk.earlier
                ),
                p.overlay1,
            )));
        }
        let record = self.records.records.get(&number);
        // A stale note goes after what it read, and what came since is marked.
        let stale = record.filter(|record| record.basis != basis(&row.pr));
        let place = stale.map(|record| note_place(&talk.timeline, record));
        let since = stale.map(read_until);
        if place == Some(0) {
            items.push(blank());
            add_note(
                &mut items,
                pen,
                record.expect("a stale note is a note"),
                true,
            );
        }
        for (index, item) in talk.timeline.iter().enumerate() {
            items.push(blank());
            match item {
                TimelineItem::Commits(run) => items.push(commits_line(pen, run)),
                TimelineItem::Comment(by, text) if by.is_bot && !unfolded => {
                    items.push(folded(pen, by, None, &first_words(&text.markdown)));
                }
                TimelineItem::Comment(by, text) => {
                    items.push(Item::Line(byline(pen, by, None, false, width)));
                    add_post(&mut items, jobs, text, pen, width, None);
                }
                TimelineItem::Review(review) => {
                    add_review(&mut items, jobs, pen, review, unfolded, since, thread_links);
                }
            }
            if place == Some(index + 1) {
                items.push(blank());
                add_note(
                    &mut items,
                    pen,
                    record.expect("a stale note is a note"),
                    true,
                );
            }
        }
        if !talk.loose_threads.is_empty() {
            items.push(blank());
            let head = vec![Span::styled(
                "Other review threads ",
                Style::new().fg(p.text).bold(),
            )];
            items.push(Item::Line(Line::from(rule(head, width, p.surface1))));
            for thread in &talk.loose_threads {
                items.push(blank());
                thread_links.push(add_thread(
                    &mut items,
                    jobs,
                    pen,
                    thread,
                    unfolded,
                    ThreadIn::Talk(since),
                ));
            }
        }
        if let Some(record) = record
            && stale.is_none()
        {
            items.push(blank());
            add_note(&mut items, pen, record, false);
        }
        items.push(blank());
        items.push(Item::Line(Line::styled(
            format!("End of #{number}. Tab shows the changed files."),
            p.overlay0,
        )));
        items
    }
}

fn blank() -> Item {
    Item::Line(Line::default())
}

/// `spans`, then a rule to the end of `width` in `color`, cut to `width`.
fn rule(mut spans: Vec<Span<'static>>, width: usize, color: Color) -> Vec<Span<'static>> {
    let used: usize = spans.iter().map(Span::width).sum();
    spans.push(Span::styled("─".repeat(width.saturating_sub(used)), color));
    fit(spans, width)
}

/// The line over a text: who wrote it, on which side, what `doing` says, when, and `new`
/// when it came after a stale note, then a rule to the end of `width`.
fn byline(
    pen: &Pen,
    by: &IssueComment,
    doing: Option<Span<'static>>,
    new: bool,
    width: usize,
) -> Line<'static> {
    let p = &pen.p;
    let side = if by.is_bot {
        " · bot"
    } else if by.on_team {
        " · team"
    } else {
        ""
    };
    let mut head = vec![
        Span::styled(by.author.clone(), pen.name(&by.author).bold()),
        Span::styled(side, p.overlay1),
    ];
    if let Some(doing) = doing {
        head.push(Span::styled(" · ", p.overlay1));
        head.push(doing);
    }
    head.push(Span::styled(
        format!(" · {} ago", ago(by.at, pen.now)),
        p.overlay1,
    ));
    if new {
        head.push(Span::styled(" · new", p.yellow));
    }
    head.push(Span::raw(" "));
    Line::from(rule(head, width, p.surface1))
}

/// What a bot wrote, folded to one line: who, what `doing` says, when, and `hint`.
fn folded(pen: &Pen, by: &IssueComment, doing: Option<&str>, hint: &str) -> Item {
    let p = &pen.p;
    let mut line = vec![
        Span::styled(" ⋯ ", p.overlay1),
        Span::styled(by.author.clone(), p.overlay1),
        Span::styled(" · bot", p.overlay0),
    ];
    if let Some(doing) = doing {
        line.push(Span::styled(format!(" · {doing}"), p.overlay0));
    }
    line.push(Span::styled(
        format!(" · {} ago  ", ago(by.at, pen.now)),
        p.overlay0,
    ));
    line.push(Span::styled(
        hint.to_owned(),
        Style::new().fg(p.overlay0).italic(),
    ));
    Item::Line(Line::from(fit(line, pen.width())))
}

/// The lines above a pull request's description: who opened it, its branches and its size;
/// its status, checks and the issues it closes. The page's header has its title.
fn pull_header(pen: &Pen, row: &Row, talk: &Conversation, closes: &[u64]) -> Vec<Item> {
    let (p, width, pr) = (&pen.p, pen.width(), &row.pr);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let head = if pr.is_fork {
        format!("{}:{}", pr.author, pr.head)
    } else {
        pr.head.clone()
    };
    let files = if talk.changed_files == 1 {
        "file"
    } else {
        "files"
    };
    let about = vec![
        Span::styled(format!("#{}  ", pr.number), p.overlay1),
        Span::styled(pr.author.clone(), pen.name(&pr.author)),
        Span::styled(
            format!(" opened {} ago", ago(talk.created_at, pen.now)),
            p.overlay1,
        ),
        Span::styled("  ·  ", p.overlay0),
        Span::styled(head, p.teal),
        Span::styled(" → ", p.overlay1),
        Span::styled(
            pr.base.clone(),
            if row.depends_on.is_some() {
                p.teal
            } else {
                p.subtext1
            },
        ),
        Span::styled("  ·  ", p.overlay0),
        Span::styled(format!("+{}", talk.additions), p.green),
        Span::styled(format!(" −{}", talk.deletions), p.red),
        Span::styled(format!(" in {} {files}", talk.changed_files), p.overlay1),
    ];
    lines.push(Line::from(fit(about, width)));
    let mut status = vec![pen.status()];
    if pr.is_draft {
        status.push(Span::styled("   draft", p.overlay1));
    }
    if let Some(checks) = pr.checks {
        let (glyph, color) = match checks {
            Checks::Success => ("✓", p.green),
            Checks::Failure => ("✗", p.red),
            Checks::Pending => ("◌", p.yellow),
        };
        status.push(Span::styled(
            format!("   {glyph} checks {}", checks.words()),
            color,
        ));
    }
    if pen.open && !closes.is_empty() {
        let numbers: Vec<String> = closes.iter().map(|n| format!("#{n}")).collect();
        status.push(Span::styled(
            format!("   closes {}", numbers.join(", ")),
            p.overlay1,
        ));
    }
    lines.push(Line::from(fit(status, width)));
    lines.push(Line::styled("━".repeat(width), p.surface1));
    lines.push(Line::default());
    lines.into_iter().map(Item::Line).collect()
}

/// A run of commits as one line: who pushed how many, when, and the newest one.
fn commits_line(pen: &Pen, run: &[Commit]) -> Item {
    let p = &pen.p;
    let Some(last) = run.last() else {
        return blank();
    };
    let commits = if run.len() == 1 { "commit" } else { "commits" };
    let line = vec![
        Span::styled(" ↑ ", p.overlay1),
        Span::styled(last.author.clone(), pen.name(&last.author)),
        Span::styled(format!(" pushed {} {commits}", run.len()), p.overlay1),
        Span::styled(format!(" · {} ago  ", ago(last.at, pen.now)), p.overlay1),
        Span::styled(last.oid.chars().take(7).collect::<String>(), p.subtext0),
        Span::styled(format!(" {}", last.headline), p.subtext0),
    ];
    Item::Line(Line::from(fit(line, pen.width())))
}

/// Adds a review: who gave it, approving or asking for changes, its text, and the threads
/// it started.
/// A bot's review folds to one line unless `unfolded`.
fn add_review(
    items: &mut Vec<Item>,
    jobs: &mut Vec<Job>,
    pen: &Pen,
    review: &ReviewPost,
    unfolded: bool,
    since: Option<Timestamp>,
    thread_links: &mut Vec<Option<ThreadLink>>,
) {
    let p = &pen.p;
    let (words, style) = match review.state {
        ReviewState::Approved => ("✓ approved", Style::new().fg(p.green).bold()),
        ReviewState::ChangesRequested => ("▲ changes requested", Style::new().fg(p.peach).bold()),
        ReviewState::Dismissed => ("dismissed", Style::new().fg(p.overlay0)),
        ReviewState::Commented | ReviewState::Pending => ("reviewed", Style::new().fg(p.subtext0)),
    };
    if review.by.is_bot && !unfolded {
        let mut hint = first_words(&review.text.markdown);
        if hint.is_empty() && !review.threads.is_empty() {
            let n = review.threads.len();
            hint = format!("{n} {}", if n == 1 { "thread" } else { "threads" });
        }
        items.push(folded(pen, &review.by, Some(words), &hint));
        thread_links.extend(review.threads.iter().map(|_| None));
        return;
    }
    let new = since.is_some_and(|since| review.by.at > since);
    let doing = Span::styled(words, style);
    items.push(Item::Line(byline(
        pen,
        &review.by,
        Some(doing),
        new,
        pen.width(),
    )));
    if !review.text.markdown.trim().is_empty() {
        add_post(items, jobs, &review.text, pen, pen.width(), None);
    }
    for thread in &review.threads {
        items.push(blank());
        thread_links.push(add_thread(
            items,
            jobs,
            pen,
            thread,
            unfolded,
            ThreadIn::Talk(since),
        ));
    }
}

enum ThreadIn {
    /// Show the last few lines of code and mark comments after a stale note.
    Talk(Option<Timestamp>),
    /// The code is already above the thread.
    Files,
}

impl App {
    /// The conversation's frame under the code in Files. A picture keeps its caption.
    pub(super) fn diff_thread(
        &self,
        thread: &ReviewThread,
        width: u16,
        p: &Palette,
        theme: &ratatui_gfm::Theme,
        unfolded: bool,
    ) -> Vec<Line<'static>> {
        let pen = Pen {
            options: Options {
                width,
                theme,
                repo: Some(&self.repo),
            },
            p: *p,
            now: self.now(),
            viewer: &self.viewer,
            pictures_shown: false,
            status: ("", None),
            open: true,
        };
        let mut items = Vec::new();
        add_thread(
            &mut items,
            &mut Vec::new(),
            &pen,
            thread,
            unfolded,
            ThreadIn::Files,
        );
        items
            .into_iter()
            .map(|item| match item {
                Item::Line(line) => line,
                Item::Picture(_) => Line::from(vec![
                    Span::styled(" │ ", p.surface2),
                    Span::styled("[picture]", p.overlay1),
                ]),
            })
            .collect()
    }
}

/// A resolved thread folds to one line. The conversation links its path to Files
/// when GitHub still knows which line it belongs to.
fn add_thread(
    items: &mut Vec<Item>,
    jobs: &mut Vec<Job>,
    pen: &Pen,
    thread: &ReviewThread,
    unfolded: bool,
    location: ThreadIn,
) -> Option<ThreadLink> {
    let (p, width) = (&pen.p, pen.width());
    let place = match thread.line {
        Some(line) => format!("{}:{line}", thread.path),
        None => thread.path.clone(),
    };
    let link = (thread.line.is_some() && !thread.outdated && width > BAR).then(|| ThreadLink {
        item: items.len(),
        width: super::text::width(&place).min(width - BAR) as u16,
    });
    if thread.resolved && !unfolded {
        let n = thread.comments.len();
        let line = vec![
            Span::styled(" ✓ ", p.green),
            Span::styled(place, p.overlay1),
            Span::styled(
                format!(
                    "  resolved · {n} {}",
                    if n == 1 { "comment" } else { "comments" }
                ),
                p.overlay0,
            ),
        ];
        items.push(Item::Line(Line::from(fit(line, width))));
        return link;
    }
    let mut top = vec![
        Span::styled(" ┌ ", p.surface2),
        Span::styled(place, p.sapphire),
    ];
    if thread.resolved {
        top.push(Span::styled("  resolved", p.green));
    }
    if thread.outdated {
        top.push(Span::styled("  outdated", p.yellow));
    }
    items.push(Item::Line(Line::from(fit(top, width))));
    let bar = || Span::styled(" │ ", p.surface2);
    let inner = width.saturating_sub(BAR).max(1);
    let since = match location {
        ThreadIn::Talk(since) => {
            add_hunk(items, &thread.hunk, inner, p);
            since
        }
        ThreadIn::Files => None,
    };
    let replaced = replaced_lines(&thread.hunk, thread.lines);
    for (index, (by, text)) in thread.comments.iter().enumerate() {
        if index > 0 || matches!(location, ThreadIn::Talk(_)) {
            items.push(Item::Line(Line::from(vec![bar()])));
        }
        let new = since.is_some_and(|since| by.at > since);
        let head = byline(pen, by, None, new, inner);
        items.push(Item::Line(Line::from([vec![bar()], head.spans].concat())));
        let text = Text {
            markdown: with_suggestions(&text.markdown, &replaced),
            html: text.html.clone(),
        };
        let mut post = Vec::new();
        add_post(&mut post, jobs, &text, pen, inner, None);
        items.extend(post.into_iter().map(|item| match item {
            Item::Line(line) => {
                let style = line.style;
                Item::Line(Line::from([vec![bar()], line.spans].concat()).style(style))
            }
            picture => picture,
        }));
    }
    let bottom = "─".repeat(12.min(width.saturating_sub(2)));
    items.push(Item::Line(Line::styled(format!(" └{bottom}"), p.surface2)));
    link
}

fn add_hunk(items: &mut Vec<Item>, hunk: &str, inner: usize, p: &Palette) {
    let hunk: Vec<&str> = hunk.lines().collect();
    let shown: Vec<&str> = if hunk.len() > HUNK_LINES {
        let mut shown = vec![hunk[0]];
        shown.extend(&hunk[hunk.len() - (HUNK_LINES - 1)..]);
        shown
    } else {
        hunk
    };
    for line in shown {
        let color = if line.starts_with("@@") {
            p.overlay1
        } else if line.starts_with('+') {
            p.green
        } else if line.starts_with('-') {
            p.red
        } else {
            p.subtext0
        };
        let text = truncate(&format!(" {}", line.replace('\t', "    ")), inner);
        let text = format!("{text:inner$}");
        items.push(Item::Line(Line::from(vec![
            Span::styled(" │ ", p.surface2),
            Span::styled(text, Style::new().fg(color).bg(p.mantle)),
        ])));
    }
}

/// Adds a note on the pull request: who wrote it when, its text, and whether anything came
/// after what it read.
fn add_note(items: &mut Vec<Item>, pen: &Pen, record: &Record, stale: bool) {
    let (p, width) = (&pen.p, pen.width());
    let color = if stale { p.yellow } else { p.subtext0 };
    let mark = || Span::styled("▌ ", color);
    let head = vec![
        mark(),
        Span::styled(
            format!("Note by {}, {}", record.by, day(record.at)),
            Style::new().fg(color).bold(),
        ),
        Span::raw(" "),
    ];
    items.push(Item::Line(Line::from(rule(head, width, color))));
    for line in wrap(&record.note, width.saturating_sub(2)) {
        let text = Span::styled(line, Style::new().fg(p.subtext0).italic());
        items.push(Item::Line(Line::from(vec![mark(), text])));
    }
    let (last, last_color) = if stale {
        ("Stale: what came after it is below.", p.yellow)
    } else {
        ("Nothing has changed since.", p.overlay1)
    };
    items.push(Item::Line(Line::from(vec![
        mark(),
        Span::styled(last, last_color),
    ])));
}

/// Up to when a note read the pull request: the time in its basis, which is
/// `<commit>.<seconds of the latest review or comment>`, or when it was written if the
/// basis says no time.
fn read_until(record: &Record) -> Timestamp {
    record
        .basis
        .split_once('.')
        .and_then(|(_, seconds)| seconds.parse().ok())
        .and_then(|seconds| Timestamp::from_second(seconds).ok())
        .unwrap_or(record.at)
}

/// How many items of `timeline` a stale note had read: those up to the time in its basis,
/// and the run of commits with the head commit it names. When no run has that commit, a
/// run counts by its newest commit's time.
fn note_place(timeline: &[TimelineItem], record: &Record) -> usize {
    let until = read_until(record);
    let head = record
        .basis
        .split_once('.')
        .map(|(commit, _)| commit)
        .filter(|commit| !commit.is_empty());
    let has_head =
        |run: &[Commit]| head.is_some_and(|head| run.iter().any(|c| c.oid.starts_with(head)));
    let head_run = timeline
        .iter()
        .position(|item| matches!(item, TimelineItem::Commits(run) if has_head(run)));
    let mut place = head_run.map_or(0, |index| index + 1);
    for (index, item) in timeline.iter().enumerate() {
        let read = match item {
            TimelineItem::Comment(by, _) => by.at <= until,
            TimelineItem::Review(review) => review.by.at <= until,
            TimelineItem::Commits(run) => {
                head_run.is_none() && run.last().is_some_and(|last| last.at <= until)
            }
        };
        if read {
            place = place.max(index + 1);
        }
    }
    place
}

/// The last `lines` lines of `hunk` on the changed side, without their `+` or space: the
/// lines a suggestion in the thread replaces.
fn replaced_lines(hunk: &str, lines: u32) -> Vec<String> {
    let new: Vec<&str> = hunk
        .lines()
        .filter(|line| line.starts_with('+') || line.starts_with(' '))
        .collect();
    new[new.len().saturating_sub(lines as usize)..]
        .iter()
        .map(|line| line[1..].to_owned())
        .collect()
}

/// `markdown` with each ```` ```suggestion ```` block made a change: the lines it replaces
/// with `-`, then its own with `+`. ratatui-gfm colors such a block as a diff.
fn with_suggestions(markdown: &str, replaced: &[String]) -> String {
    if !markdown.contains("```suggestion") {
        return markdown.to_owned();
    }
    let mut out = String::with_capacity(markdown.len());
    let mut inside = false;
    for line in markdown.lines() {
        let fence = line.trim_start();
        if !inside && fence.starts_with("```suggestion") {
            inside = true;
            out.push_str(line);
            out.push('\n');
            for old in replaced {
                out.push('-');
                out.push_str(old);
                out.push('\n');
            }
            continue;
        }
        if inside && fence.starts_with("```") {
            inside = false;
        } else if inside {
            out.push('+');
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The first line of `markdown` that says something, without its Markdown: a hint at what
/// a folded text says. HTML comments, tags, fences and table rules are skipped.
fn first_words(markdown: &str) -> String {
    let mut in_comment = false;
    for line in markdown.lines() {
        let line = line.trim();
        if in_comment {
            in_comment = !line.contains("-->");
            continue;
        }
        if line.starts_with("<!--") {
            in_comment = !line.contains("-->");
            continue;
        }
        if line.is_empty()
            || line.starts_with('<')
            || line.starts_with("```")
            || (line.starts_with('|') && line.contains("--"))
        {
            continue;
        }
        let words = plain(line);
        if !words.is_empty() {
            return words;
        }
    }
    String::new()
}

/// `line` without links' targets, emphasis, code marks and a leading heading, quote or
/// list mark.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("](")
            && let Some(end) = rest.find(')')
        {
            rest = &rest[end + 1..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if !matches!(c, '[' | '`' | '*' | '!') {
            out.push(c);
        }
    }
    out.trim_start_matches(['#', '>', '-', '|', ' '])
        .trim()
        .to_owned()
}

/// The lines above the issue's text: who opened it, its status and its fix. The page's
/// header has its title.
fn header(row: &IssueRow, pen: &Pen) -> Vec<Item> {
    let (width, p, now, viewer) = (pen.width(), &pen.p, pen.now, pen.viewer);
    let issue = &row.issue;
    let mut lines: Vec<Line<'static>> = Vec::new();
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
    let mut status = vec![pen.status()];
    if let Some(fix) = issue.fixes.first().filter(|_| pen.open) {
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

/// Adds one text, a description or a comment, rendered `width` wide, to `items`, and how
/// to get each of its pictures to `jobs`. A text with nothing to show says `empty`.
fn add_post(
    items: &mut Vec<Item>,
    jobs: &mut Vec<Job>,
    text: &Text,
    pen: &Pen,
    width: usize,
    empty: Option<&str>,
) {
    let options = Options {
        width: width as u16,
        ..pen.options
    };
    let options = &options;
    let pictures_shown = pen.pictures_shown;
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
    if rendered.is_empty()
        && let Some(empty) = empty
    {
        let none = Line::styled(empty.to_owned(), Style::new().fg(options.theme.faint));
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
    if matches!(job, Job::Text { .. } | Job::Never(_)) {
        return;
    }
    let repo = repo.to_owned();
    std::thread::spawn(move || {
        let _ = send.send(Loaded::Picture(key, get(job, &repo)));
    });
}

fn get(job: Job, repo: &str) -> Result<DynamicImage, String> {
    match job {
        Job::Fetch { written, src } => fetch(repo, &written, &src),
        Job::File { path, .. } => {
            let file = std::fs::File::open(&path).map_err(|e| format!("could not read it: {e}"))?;
            let mut bytes = Vec::new();
            file.take(MOST_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("could not read it: {e}"))?;
            if bytes.len() as u64 > MOST_BYTES {
                return Err("larger than 20 MB".to_owned());
            }
            guarded(|| ratatui_gfm::decode(&bytes)).and_then(|image| image)
        }
        Job::Draw { source, dark } => {
            guarded(|| ratatui_gfm::mermaid::image(&source, dark)).and_then(|image| image)
        }
        Job::Text { .. } | Job::Never(_) => Err("nothing to get".to_owned()),
    }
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
pub(super) fn gfm_theme(p: &Palette, dark: bool, truecolor: bool) -> ratatui_gfm::Theme {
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
impl Preview {
    /// The conversation of an issue numbered `number`, not read yet.
    pub(super) fn for_test(number: u64, state: State) -> Self {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../../tests/fixtures/issues.json");
        let issues = github::parse_issues("acme/rocket", pages, now).unwrap();
        let mut row = rules::issue_row(&issues.issues[0], now, 30);
        row.issue.number = number;
        Self {
            tag: 0,
            subject: Subject::Issue {
                row: Box::new(row),
                thread: None,
            },
            state,
            unfolded: false,
            top: 0,
            page: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Conversation {
        let json = include_str!("../../tests/fixtures/pull-104.json");
        github::parse_conversation("acme/rocket", 104, json).unwrap()
    }

    fn app(name: &str) -> App {
        let path = std::env::temp_dir().join(format!("gh-tui-{name}-{}.json", std::process::id()));
        let mut app = App::new(
            "acme/rocket".to_owned(),
            &crate::config::Config::default(),
            path,
        )
        .unwrap();
        app.set_headless("2026-12-08T09:00:00Z".parse().unwrap());
        let json = include_str!("../../tests/fixtures/rocket.json");
        let snapshot = github::parse("acme/rocket", json, app.now()).unwrap();
        app.rows = units::rows(&snapshot, &app.rules);
        let talk = app.talk_of(Id::pr(104)).unwrap();
        app.show_page(talk.id(), vec![talk], None);
        app
    }

    #[test]
    fn a_push_replaces_the_conversation_even_if_the_previous_read_finishes_last() {
        let mut app = app("thread-after-push");
        let old = app.page.as_ref().unwrap().talks[0].tag;
        let row = app
            .rows
            .iter_mut()
            .find(|row| row.pr.number == 104)
            .unwrap();
        row.pr.head_oid.push('a');
        app.refresh_talks();
        app.show_conversation(104, conversation());
        app.conversation_read(old, Err("late".to_owned()));
        let talk = &app.page.as_ref().unwrap().talks[0];
        assert_eq!(threads(talk.conversation().unwrap()).count(), 3);
    }

    #[test]
    fn only_a_current_threads_header_links_to_files_even_after_a_folded_review() {
        let mut app = app("thread-links");
        let mut talk = conversation();
        talk.body.markdown = "src/tracker/cache.rs:31".to_owned();
        for item in &mut talk.timeline {
            if let TimelineItem::Review(review) = item {
                review.by.is_bot = true;
            }
        }
        let mut loose = threads(&talk).nth(1).unwrap().clone();
        talk.loose_threads.push(loose.clone());
        loose.line = None;
        talk.loose_threads.push(loose);
        app.show_conversation(104, talk);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 80)).unwrap();
        let p = app.palette;
        term.draw(|frame| {
            app.render_talk(frame, 0, frame.area(), &p, false);
        })
        .unwrap();
        let [(at, Hit::Act(Action::DiffLine(3)))] = app.hits.as_slice() else {
            panic!("only the loose thread on line 31 has a link");
        };
        let row: String = (0..at.right())
            .map(|x| term.backend().buffer()[(x, at.y)].symbol())
            .collect();
        assert_eq!(row, " ┌ src/tracker/cache.rs:31");
        assert_eq!(at.x, BAR as u16);
    }

    #[test]
    fn files_draws_the_suggestion_and_caption_without_repeating_the_hunk() {
        let app = app("thread-in-files");
        let p = app.palette;
        let theme = gfm_theme(&p, true, true);
        let talk = conversation();
        let mut thread = threads(&talk).next().unwrap().clone();
        assert_eq!(app.diff_thread(&thread, 80, &p, &theme, false).len(), 1);
        thread.comments[0].1.markdown =
            "Try:\n\n```suggestion\n    frames: VecDeque<Frame>,\n```\n\n![Frame times](plot.png)"
                .to_owned();
        let lines = app.diff_thread(&thread, 80, &p, &theme, true);
        let text = lines
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("-    frames: Vec<Frame>,"), "{text}");
        assert!(text.contains("+    frames: VecDeque<Frame>,"), "{text}");
        assert!(text.contains("Frame times"), "{text}");
        assert!(!text.contains("@@"), "{text}");
    }

    #[test]
    fn a_panic_in_guarded_work_is_an_error() {
        let caught = guarded(|| -> u8 { panic!("bad diagram") });
        assert_eq!(caught, Err("it broke the renderer".to_owned()));
        assert!(!panic_is_guarded(), "the guard is off again");
        assert_eq!(guarded(|| 7), Ok(7));
    }

    fn person(at: &str) -> IssueComment {
        IssueComment {
            author: "bob".to_owned(),
            on_team: true,
            is_bot: false,
            at: at.parse().unwrap(),
        }
    }

    fn run(oid: &str, at: &str) -> TimelineItem {
        TimelineItem::Commits(vec![Commit {
            oid: oid.to_owned(),
            headline: "Change".to_owned(),
            author: "ann".to_owned(),
            at: at.parse().unwrap(),
        }])
    }

    fn note(basis: &str) -> Record {
        Record {
            note: String::new(),
            by: "ann".to_owned(),
            at: "2026-12-04T00:00:00Z".parse().unwrap(),
            basis: basis.to_owned(),
        }
    }

    #[test]
    fn a_stale_note_goes_after_what_its_basis_had_read() {
        let comment = |at: &str| TimelineItem::Comment(person(at), Text::default());
        let timeline = [
            run("1111111aa", "2026-12-01T09:00:00Z"),
            comment("2026-12-02T09:00:00Z"),
            // Committed before the comment above, but pushed after the note.
            run("3333333aa", "2026-12-01T10:00:00Z"),
            comment("2026-12-05T09:00:00Z"),
        ];
        let second = "2026-12-02T09:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            note_place(&timeline, &note(&format!("1111111.{second}"))),
            2,
            "the head commit is in the first run, so the second is unread"
        );
        assert_eq!(
            note_place(&timeline, &note(&format!("3333333.{second}"))),
            3
        );
        assert_eq!(
            note_place(&timeline, &note(&format!("9999999.{second}"))),
            3,
            "a head that is gone: runs count by time"
        );
        assert_eq!(
            note_place(&timeline, &note("1111111.0")),
            1,
            "no comment read"
        );
        assert_eq!(
            read_until(&note("not a basis")),
            "2026-12-04T00:00:00Z".parse().unwrap(),
            "else when it was written"
        );
    }

    #[test]
    fn a_suggestion_becomes_a_change_of_the_lines_it_replaces() {
        let hunk = "@@ -1,4 +1,4 @@\n a\n-b\n+c\n d";
        assert_eq!(replaced_lines(hunk, 1), ["d"]);
        assert_eq!(
            replaced_lines(hunk, 2),
            ["c", "d"],
            "removed lines are not replaced"
        );
        let markdown = "Try:\r\n\r\n```suggestion\r\nD\r\n```\r\nThanks.";
        assert_eq!(
            with_suggestions(markdown, &replaced_lines(hunk, 1)),
            "Try:\n\n```suggestion\n-d\n+D\n```\nThanks.\n"
        );
        assert_eq!(with_suggestions("No change.", &[]), "No change.");
    }

    #[test]
    fn a_folded_text_hints_with_its_first_words() {
        let codecov = "<!-- codecov -->\n## [Codecov](https://codecov.io/x) Report\nMore.";
        assert_eq!(first_words(codecov), "Codecov Report");
        let codex = "<!--\nreview\n-->\n\n### 💡 **Codex** Review\n";
        assert_eq!(first_words(codex), "💡 Codex Review");
        assert_eq!(
            first_words("<details>\n\n> `cargo test` failed"),
            "cargo test failed"
        );
        assert_eq!(first_words(""), "");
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
