//! The TUI: a ratatui app drawn in the terminal with crossterm, in Catppuccin colors.
//!
//! [`App::render`] draws one frame and records which part of the screen a click acts on.
//! [`App::handle`] takes one key, click or paste. Both work without a terminal, which is
//! how the tests and `examples/render.rs` drive the app.

mod bars;
mod confirm;
mod contents;
mod detail;
mod diff;
mod editor;
mod hand;
mod hunk;
mod issues;
mod list;
mod neovim;
mod page;
mod picker;
mod preview;
mod reader;
mod repo_search;
mod rule;
mod stacks;
mod tab;
mod table;
mod text;
mod theme;
mod todos;
mod unit;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use jiff::Timestamp;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags, MouseButton,
    MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;
use ratatui::{DefaultTerminal, Frame};

use crate::cache::Cached;
use crate::config::{Config, ReadWhen};
use crate::fields::{Item, Kind as ItemKind, Registry};
use crate::model::{Found, IssueRef, Issues, Merged, MergedPr, Snapshot};
use crate::plugins::{self, About, Answer, Host, Plugin, Reply, Shown};
use crate::records::{self, Change, Kind, Record, Records, Seen, basis, issue_basis};
use crate::rules::{self, IssueRow, RepoRules, Row, Stack};
use crate::stored::{self, StoredField};
use crate::units::{self, Key, Parts, Unit, UnitSettings};
use crate::views::{self, Sort};
use crate::worker::{self, Worker};
use bars::{centered, put_line};
use confirm::Confirm;
use editor::{Edit, Editor};
use picker::{Picker, Purpose};
use tab::{Id, Keys, Tab, Temp};
use text::truncate;
use theme::Palette;

struct Creating {
    id: u64,
    asked_to_quit: bool,
}

enum ExternalEdit {
    File(PathBuf),
    Issue(u64, records::Todo),
}

/// Runs the TUI in the controlling terminal until the user quits.
pub fn run(repo: String, config: &Config, config_path: Option<PathBuf>) -> Result<()> {
    let records_path = records::path(&repo)?;
    // Before the terminal is set up, so that Ctrl-C still stops a `gh` that hangs.
    let account = crate::github::account();
    let mut app = App::new(repo.clone(), config, records_path)?;
    app.viewer = account
        .as_ref()
        .map(|account| account.login().to_owned())
        .unwrap_or_default();
    let cache = crate::cache::dir()
        .zip(account)
        .map(|(dir, account)| Cached::open(&dir, account, &repo));
    app.set_config_path(config_path);
    if let Some(dir) = crate::config::dir() {
        let (plugins, problems) = plugins::load(&dir.join("plugins"), &config.plugin);
        app.use_plugins(plugins, problems);
    }
    in_terminal(&mut app, |app| app.start(cache))
}

/// Shows `found` and its files in the terminal until the user closes the page.
pub fn run_preview(repo: String, config: &Config, found: Found) -> Result<()> {
    let records_path = records::path(&repo)?;
    let mut app = App::new(repo, config, records_path)?;
    if let Some(dir) = crate::config::dir() {
        app.start_preview_plugins(&dir.join("plugins"));
    }
    // Before the page opens, so that its text is read in the background while the
    // terminal is asked how it shows pictures.
    app.live = true;
    app.preview_alone(found);
    in_terminal(&mut app, |_| {})
}

/// Sets up the terminal, runs `start`, then the app until it quits, and puts the terminal
/// back as it was.
fn in_terminal(app: &mut App, start: impl FnOnce(&mut App)) -> Result<()> {
    let mut terminal = ratatui::try_init().context("could not set up the terminal")?;
    // Asks the terminal how it shows pictures, before anything else reads its answers.
    app.pictures.picker = ratatui_gfm::Picker::from_query_stdio().ok();
    let enhanced = setup_input();
    start(app);
    let result = app.run_loop(&mut terminal, enhanced);
    teardown_input(enhanced);
    ratatui::restore();
    result
}

/// Turns on the mouse, bracketed paste and, where the terminal has it, the kitty keyboard
/// protocol, which tells Ctrl+Enter from Enter. A panic turns them off again.
fn setup_input() -> bool {
    let enhanced = matches!(terminal::supports_keyboard_enhancement(), Ok(true));
    enable_input(enhanced);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // The page catches a panic in what it renders and shows it as an error.
        if preview::panic_is_guarded() {
            return;
        }
        teardown_input(enhanced);
        previous(info);
    }));
    enhanced
}

fn enable_input(enhanced: bool) {
    let mut out = std::io::stdout();
    let _ = execute!(out, EnableMouseCapture, EnableBracketedPaste);
    if enhanced {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = execute!(out, PushKeyboardEnhancementFlags(flags));
    }
}

fn teardown_input(enhanced: bool) {
    let mut out = std::io::stdout();
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableBracketedPaste, DisableMouseCapture);
}

/// Two clicks on the same thing within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How long a message in the key bar stays.
const TOAST: Duration = Duration::from_millis(2800);
/// How long the bottom row tells of status changes, unless a key comes first.
const NOTICE: Duration = Duration::from_secs(10);
const UNREAD: &str = "●";
/// The selection bar, then the cell for the unread dot, then a space: the left of every
/// row of a list.
const GUTTER: &str = "▌  ";
const TILES_FROM: u16 = 106;
/// From this many columns, Quiet, and any yes/no tile after the first field's, is a tile of
/// its own rather than a chip.
const QUIET_TILE_FROM: u16 = 127;
/// From this many columns, the details sit beside the list instead of over it.
const SIDE_DETAIL_FROM: u16 = 110;

/// Something a key or a click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Move(isize),
    First,
    Last,
    ToggleDetail,
    ScrollDetail(i16),
    View(usize),
    /// Tab and Shift+Tab: the next or the previous tab.
    StepView(isize),
    Views,
    Sort,
    Tile(usize),
    ShowAll,
    Mine,
    Target,
    /// The next label of the issues, most used first.
    Label,
    Search,
    SearchRepo,
    /// Opens the item in the browser, or on the page, the open file.
    Open,
    /// Copies the item's link, or on the page, the open file's path.
    Copy,
    Refresh,
    Note,
    AddTodo,
    ToggleTodo,
    TodoIssue,
    /// Asks whether to assign the viewer to the selected pull request or issue.
    Assign,
    /// Opens the page of the selected pull request, issue or unit.
    Preview,
    /// Switches the page between Mocha and Latte.
    PreviewTheme,
    /// Unfolds a pull request's resolved threads and what bots wrote, or folds them.
    Unfold,
    ClosePage,
    /// Shows a tab of the page.
    PageTab(page::Open),
    /// The next or the previous tab of the page.
    PageStep(isize),
    /// The conversation of the next or the previous part of the page.
    PagePart(isize),
    /// Shows or hides the details on the page.
    PageDetails,
    /// Goes to an entry of the open file's contents, by its place.
    PageSection(usize),
    DiffLine(usize),
    Diff(diff::Command),
    /// Goes from an issue to the pull request that will close it.
    GoToFix,
    /// Goes from a pull request to the issue it will close.
    GoToIssue,
    Focus(isize),
    ToggleRead,
    Edit,
    MakeRule,
    Help,
    Quit,
    /// Esc: closes what is open, then clears the search, then the filters.
    Back,
    /// A plugin's key, by its place in [`App::plugin_keys`].
    Plugin(usize),
}

/// A plugin, and what it last drew.
struct Installed {
    plugin: Plugin,
    /// What it draws for each pull request, from its last answers.
    shown: BTreeMap<u64, Shown>,
    /// When it was last asked to fill its column.
    shown_at: Option<Instant>,
    /// Why its last `show` failed, so that a failure that repeats is reported once.
    failing: Option<String>,
    /// Its `preview` failed once, which is reported once a session.
    preview_failed: bool,
}

impl Installed {
    fn new(plugin: Plugin) -> Self {
        Self {
            plugin,
            shown: BTreeMap::new(),
            shown_at: None,
            failing: None,
            preview_failed: false,
        }
    }
}

/// What a click on one part of the screen does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Act(Action),
    Row(u64),
    Issue(u64),
    Unit(Key),
    Editor(editor::Hit),
    Confirm(confirm::Hit),
    /// An item of a plugin's pick, by its place.
    Pick(usize),
    SearchResult(usize),
    Rule(rule::RuleHit),
    /// A popup's backdrop, which keeps the click from what is under it.
    Nothing,
}

/// Where lists of pull requests and issues come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// A read of GitHub in this session.
    GitHub,
    /// The cache, which an earlier session's reads filled.
    Cache,
}

#[derive(Clone, Copy, Debug)]
enum Tone {
    Good,
    Info,
    Bad,
}

struct Toast {
    text: String,
    tone: Tone,
    until: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Moved {
    number: u64,
    key: String,
    from: serde_json::Value,
    to: serde_json::Value,
}

/// The changes the bottom row tells of, until a key or `until`.
struct Notice {
    moves: Vec<Moved>,
    until: Instant,
}

pub struct App {
    repo: String,
    rules: RepoRules,
    theme: crate::config::Theme,
    palette: Palette,
    refresh_every: Option<Duration>,
    records_path: PathBuf,
    /// Started by `run`, so an `App` drawn without a terminal has none.
    worker: Option<Worker>,
    diffs: Option<worker::diffs::Worker>,
    // A GitHub write can finish after the user has left the page.
    marking: Option<(u64, worker::diffs::Pending)>,
    split: bool,
    /// Runs in a terminal, so the page reads its text and pictures in the background and
    /// hands the terminal to the editor. Without it, as in a headless render, nothing is
    /// read and the editor runs at once.
    live: bool,
    /// Shows one item's page and nothing else, writes nothing, and ends when the page
    /// closes: `gh-tui preview`.
    alone: bool,
    plugins: Vec<Installed>,
    /// The plugin keys that work, with the plugin each belongs to.
    plugin_keys: Vec<(usize, plugins::Key)>,
    /// Runs plugin calls in the background. Started by `run`; without it, a plugin call
    /// is made at once, which is how a headless render shows plugins.
    host: Option<Host>,
    /// What kept a plugin or a key out. They show in the error row.
    problems: Vec<String>,
    fields: Registry,
    stored: Vec<StoredField>,
    config: Config,
    config_path: Option<PathBuf>,

    viewer: String,
    fetched_at: Option<Timestamp>,
    /// The pull requests shown were read from GitHub in this session, not from the cache.
    prs_live: bool,
    rate_remaining: Option<u32>,
    rows: Vec<Row>,
    stacks: Vec<Stack>,
    fetching: bool,
    error: Option<String>,
    records: Records,

    /// The open issues, once read.
    issue_rows: Vec<IssueRow>,
    issues_read: Option<Timestamp>,
    /// The issues shown were read from GitHub in this session, not from the cache.
    issues_live: bool,
    /// The issues from the cache, until a view asks for issues.
    cached_issues: Option<Issues>,
    /// False when the repository has issues turned off.
    issues_enabled: bool,
    /// The worker has been asked to read issues.
    issues_asked: bool,
    quiet_days: u32,
    /// A pull request whose issue `i` asked for before the issues were read.
    issue_wanted_for: Option<u64>,

    unit_settings: UnitSettings,
    merged: Vec<MergedPr>,
    merged_read: Option<Timestamp>,
    linked: Vec<IssueRef>,
    units_asked: bool,
    units: Vec<Unit>,
    focus_moved: bool,

    tabs: Vec<Tab>,
    tab: usize,
    /// The search is being typed in the key bar.
    searching: bool,
    search_error: Option<String>,
    repo_search: Option<repo_search::Search>,
    lookups: Option<repo_search::Lookups>,
    detail_open: bool,
    detail_scroll: u16,
    editor: Option<Editor>,
    /// A pick a plugin asked for.
    picker: Option<Picker>,
    /// An assignment waiting for a yes.
    confirm: Option<Confirm>,
    rule: Option<rule::MakeRule>,
    /// The page of a pull request, an issue or a unit, in place of the list.
    page: Option<page::Page>,
    /// The page shows Latte, for the rest of the session.
    preview_light: bool,
    /// The calls asking plugins for a page's files that are not answered yet: the tag each
    /// answer comes back with, the plugin, and what the page was on.
    preview_calls: Vec<(u64, usize, Id)>,
    /// The rows of the details beside the page that name a tab, as the last frame drew
    /// them, so that a click on one opens it.
    tab_rows: RefCell<Vec<(Line<'static>, page::Open)>>,
    /// Hand the terminal to the external editor before processing more input.
    editing: Option<ExternalEdit>,
    creating: Option<Creating>,
    /// The editor `e` runs on a note, in place of `$VISUAL` or `$EDITOR`.
    editor_command: Option<String>,
    /// The command whose Neovim draws the notes on a page.
    neovim: Option<Vec<String>>,
    /// The part of a unit in focus that the open pick's plugin was sent with the unit.
    pick_focus: Option<u64>,
    /// What the pages fetch and draw in the background, kept for the session.
    pictures: preview::Pictures,
    /// The terminal shows 24-bit color.
    truecolor: bool,
    /// The last tag given to a load, which its answer comes back with.
    last_tag: u64,
    help_open: bool,
    toast: Option<Toast>,
    unread_fields: Vec<String>,
    /// Opening the details or the page reads the item it shows.
    read_on_open: bool,
    /// The bottom row tells what a read of GitHub changed.
    notify: bool,
    notice: Option<Notice>,
    /// What the details or the page showed after the last event.
    opened: Option<Id>,
    quit: bool,
    /// Text to put on the clipboard with OSC 52 after the next frame.
    clipboard: Option<String>,
    /// The time ages are measured from, when it is not the clock's.
    now: Option<Timestamp>,
    started: Instant,

    /// What a click does, by area of the last frame. A later entry covers an earlier one.
    hits: Vec<(Rect, Hit)>,
    detail_area: Option<Rect>,
    last_click: Option<(Instant, Hit)>,
}

impl App {
    /// An app for `repo` that keeps its records in the file `records_path`.
    pub fn new(repo: String, config: &Config, records_path: PathBuf) -> Result<Self> {
        let stored = stored::fields(config, &repo)?;
        let rules = config.rules(&repo);
        let fields = Registry::new([])
            .with_stored(&stored)
            .with_computed(rules.computed.fields());
        let mut views = views::views(config, &repo);
        if views.is_empty() {
            views = views::views(&Config::default(), &repo);
        }
        let tabs = views
            .into_iter()
            .map(|view| Tab::new(view, &fields))
            .collect();
        Ok(Self {
            rules,
            theme: config.theme,
            palette: Palette::new(config.theme, theme::truecolor()),
            refresh_every: (config.refresh_minutes > 0)
                .then(|| Duration::from_secs(config.refresh_minutes * 60)),
            records: Records::load(&records_path)?,
            records_path,
            repo,
            worker: None,
            diffs: None,
            marking: None,
            split: config.diff_view == crate::config::DiffView::Split,
            live: false,
            alone: false,
            plugins: Vec::new(),
            plugin_keys: Vec::new(),
            host: None,
            problems: Vec::new(),
            fields,
            stored,
            config: config.clone(),
            config_path: None,
            viewer: String::new(),
            fetched_at: None,
            prs_live: false,
            rate_remaining: None,
            rows: Vec::new(),
            stacks: Vec::new(),
            fetching: false,
            error: None,
            issue_rows: Vec::new(),
            issues_read: None,
            issues_live: false,
            cached_issues: None,
            issues_enabled: true,
            issues_asked: false,
            quiet_days: config.quiet_days,
            issue_wanted_for: None,
            unit_settings: config.units,
            merged: Vec::new(),
            merged_read: None,
            linked: Vec::new(),
            units_asked: false,
            units: Vec::new(),
            focus_moved: false,
            tabs,
            tab: 0,
            searching: false,
            search_error: None,
            repo_search: None,
            lookups: None,
            detail_open: false,
            detail_scroll: 0,
            editor: None,
            picker: None,
            confirm: None,
            rule: None,
            page: None,
            preview_light: config.preview_theme == crate::config::Theme::Light,
            preview_calls: Vec::new(),
            tab_rows: RefCell::new(Vec::new()),
            editing: None,
            creating: None,
            editor_command: None,
            neovim: config.neovim.clone().filter(|command| !command.is_empty()),
            pick_focus: None,
            pictures: preview::Pictures::new(),
            truecolor: theme::truecolor(),
            last_tag: 0,
            help_open: false,
            toast: None,
            unread_fields: config.unread.fields.clone(),
            read_on_open: config.unread.read_when == ReadWhen::Details,
            notify: config.unread.notify,
            notice: None,
            opened: None,
            quit: false,
            clipboard: None,
            now: None,
            started: Instant::now(),
            hits: Vec::new(),
            detail_area: None,
            last_click: None,
        })
    }

    pub fn set_config_path(&mut self, path: Option<PathBuf>) {
        self.config_path = path;
    }

    /// Runs `command` to edit a note file, in place of `$VISUAL` or `$EDITOR`.
    pub fn set_editor(&mut self, command: &str) {
        self.editor_command = Some(command.to_owned());
    }

    /// For drawing without a terminal: measures ages from `now` and draws in 24-bit color,
    /// so that a frame is the same on every machine.
    pub fn set_headless(&mut self, now: Timestamp) {
        self.now = Some(now);
        self.truecolor = true;
        self.palette = Palette::new(self.theme, true);
    }

    /// Shows the lists `cached` holds, before any read only, until this session's reads of
    /// GitHub replace them. The issues wait until a view asks for issues.
    /// `docs/adr/0022-the-tui-starts-on-the-lists-it-read-last.md` says what rows from the
    /// cache leave alone.
    pub fn load_cached(&mut self, cached: Cached) {
        if self.fetched_at.is_some() || self.issues_read.is_some() {
            return;
        }
        if let Some(snapshot) = cached.prs {
            self.show_prs(snapshot, Origin::Cache);
        }
        if let Some((merged, linked)) = cached.merged {
            self.show_merged(merged, linked, Origin::Cache);
        }
        self.cached_issues = cached.issues;
        if self.issues_asked {
            self.ask_for_issues();
        }
    }

    /// Shows `snapshot`. The worker calls this through an event, and a headless render
    /// calls it directly.
    pub fn load(&mut self, snapshot: Snapshot) {
        self.show_prs(snapshot, Origin::GitHub);
    }

    fn show_prs(&mut self, snapshot: Snapshot, origin: Origin) {
        let chosen = self.here().selected;
        let shown: HashMap<u64, Seen> = self.watched(ItemKind::Pr).into_iter().collect();
        self.viewer.clone_from(&snapshot.viewer);
        let rows = units::rows(&snapshot, &self.rules);
        if self.plugins.iter().any(|p| !p.plugin.fields.is_empty()) {
            let heads: HashMap<_, _> = rows
                .iter()
                .map(|row| (row.pr.number, &row.pr.head_oid))
                .collect();
            for row in &self.rows {
                if heads.get(&row.pr.number).copied() == Some(&row.pr.head_oid) {
                    continue;
                }
                for plugin in self
                    .plugins
                    .iter_mut()
                    .filter(|p| !p.plugin.fields.is_empty())
                {
                    plugin.shown.remove(&row.pr.number);
                }
            }
        }
        self.rows = rows;
        self.refresh_talks();
        self.refresh_diffs();
        self.stacks = rules::stacks(&self.rows);
        if origin == Origin::GitHub {
            let open: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
            let current = self.watched(ItemKind::Pr);
            let changes = self.observe(Kind::Pr, &open, &current);
            self.tell(moved(&shown, &current, &changes, &self.records));
            self.rate_remaining = snapshot.rate_remaining;
            self.prs_live = true;
        }
        self.fetched_at = Some(snapshot.fetched_at);
        self.forget_closed(ItemKind::Pr);
        if let Some(Confirm::Assign {
            number,
            issue: false,
        }) = self.confirm
            && self.row(number).is_none()
        {
            self.confirm = None;
            self.toast("The pull request is no longer open".to_owned(), Tone::Bad);
        }
        self.regroup();
        self.keep_chosen_listed(chosen);
        for index in 0..self.plugins.len() {
            self.show_plugin(index);
        }
    }

    /// Shows the open `issues`. The worker calls this through an event, and a headless
    /// render calls it directly.
    pub fn load_issues(&mut self, issues: Issues) {
        self.issues_asked = true;
        self.cached_issues = None;
        self.show_issues(issues, Origin::GitHub);
    }

    fn show_issues(&mut self, issues: Issues, origin: Origin) {
        let mut chosen = self.here().selected;
        let shown: HashMap<u64, Seen> = self.watched(ItemKind::Issue).into_iter().collect();
        self.issue_rows = rules::issue_rows(&issues, self.now(), self.quiet_days);
        if origin == Origin::GitHub {
            let current = self.watched(ItemKind::Issue);
            let open: Vec<u64> = current.iter().map(|(number, _)| *number).collect();
            let changes = self.observe(Kind::Issue, &open, &current);
            self.tell(moved(&shown, &current, &changes, &self.records));
            if issues.rate_remaining.is_some() {
                self.rate_remaining = issues.rate_remaining;
            }
            self.issues_live = true;
        }
        self.issues_read = Some(issues.fetched_at);
        self.issues_enabled = issues.enabled;
        self.forget_closed(ItemKind::Issue);
        if let Some(Confirm::Assign {
            number,
            issue: true,
        }) = self.confirm
            && self.issue_row(number).is_none()
        {
            self.confirm = None;
            self.toast("The issue is no longer open".to_owned(), Tone::Bad);
        }
        self.regroup();
        if let Some(number) = self.issue_wanted_for.take() {
            self.go_to_issue(number);
            chosen = self.here().selected;
        }
        self.keep_chosen_listed(chosen);
        for index in 0..self.plugins.len() {
            if self.plugins[index].plugin.acts_on(Kind::Issue) {
                self.show_plugin(index);
            }
        }
    }

    pub fn load_merged(&mut self, merged: Merged, linked: Vec<IssueRef>) {
        self.units_asked = true;
        self.show_merged(merged, linked, Origin::GitHub);
    }

    fn show_merged(&mut self, merged: Merged, linked: Vec<IssueRef>, origin: Origin) {
        let chosen = self.here().selected;
        self.merged = merged.prs;
        self.merged_read = Some(merged.fetched_at);
        if origin == Origin::GitHub && merged.rate_remaining.is_some() {
            self.rate_remaining = merged.rate_remaining;
        }
        self.linked = linked;
        self.regroup();
        self.keep_chosen_listed(chosen);
    }

    fn regroup(&mut self) {
        self.units.clear();
        if !self.tabs.iter().any(|tab| tab.units) {
            return;
        }
        let since = self.unit_settings.done_since(self.now());
        // A newly created issue can arrive before we know which issues the PRs close.
        let ready = self.issues_read.is_some();
        let merged: Vec<&MergedPr> = self
            .merged
            .iter()
            .filter(|pr| ready && since.is_some_and(|since| pr.merged_at >= since))
            .collect();
        let prs: Vec<&crate::model::Pr> = self
            .rows
            .iter()
            .filter(|_| ready)
            .map(|row| &row.pr)
            .collect();
        let issues: Vec<&crate::model::Issue> =
            self.issue_rows.iter().map(|row| &row.issue).collect();
        self.units = units::group(
            &prs,
            &issues,
            &merged,
            &self.records.links,
            &self.linked,
            self.unit_settings.join_stacks,
        );
        units::add_todos(&mut self.units, &self.records.todos, since);
    }

    fn parts(&self) -> Vec<Parts<'_>> {
        units::parts(
            &self.units,
            &self.rows,
            &self.issue_rows,
            &self.merged,
            &self.records.todos,
        )
    }

    fn forget_closed(&mut self, kind: ItemKind) -> bool {
        let gone: Vec<bool> = self
            .tabs
            .iter()
            .map(|tab| {
                tab.selected
                    .is_some_and(|id| id.kind == kind && !self.exists(id))
            })
            .collect();
        for (tab, gone) in self.tabs.iter_mut().zip(&gone) {
            if *gone {
                tab.selected = None;
            }
        }
        gone[self.tab]
    }

    fn update_records(&mut self, change: impl FnOnce(&mut Records)) {
        if self.alone {
            return;
        }
        match Records::update(&self.records_path, change) {
            Ok(records) => self.records = records,
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    fn observe(&mut self, kind: Kind, open: &[u64], seen: &[(u64, Seen)]) -> Vec<Change> {
        let now = self.now();
        let mut changes = Vec::new();
        self.update_records(|records| changes = records.observe(kind, open, seen, now));
        changes
    }

    fn watched(&self, kind: ItemKind) -> Vec<(u64, Seen)> {
        let cx = self.context(&self.records);
        let seen = |item: Item| {
            let values = self.fields.seen(&self.unread_fields, item, &cx);
            (
                item.number().expect("only open GitHub items are watched"),
                values,
            )
        };
        match kind {
            ItemKind::Pr => self.rows.iter().map(|row| seen(Item::Pr(row))).collect(),
            ItemKind::Issue => self
                .issue_rows
                .iter()
                .map(|row| seen(Item::Issue(row)))
                .collect(),
            ItemKind::Unit => Vec::new(),
        }
    }

    fn watched_one(&self, number: u64) -> Option<(Kind, Seen)> {
        let (kind, item) = match self.row(number) {
            Some(row) => (Kind::Pr, Item::Pr(row)),
            None => (Kind::Issue, Item::Issue(self.issue_row(number)?)),
        };
        let cx = self.context(&self.records);
        Some((kind, self.fields.seen(&self.unread_fields, item, &cx)))
    }

    /// Tells of `moves` in the bottom row, after those it tells of already.
    fn tell(&mut self, moves: Vec<Moved>) {
        if !self.notify || moves.is_empty() {
            return;
        }
        let mut all = match self.notice.take() {
            Some(notice) if notice.until > Instant::now() => notice.moves,
            _ => Vec::new(),
        };
        all.extend(moves);
        self.notice = Some(Notice {
            moves: all,
            until: Instant::now() + NOTICE,
        });
    }

    /// Keeps the selection on a listed row after a read, then reads what is open. The
    /// details close when the read moved the selection off `chosen`.
    fn keep_chosen_listed(&mut self, chosen: Option<Id>) {
        self.keep_selection_listed();
        if self.here().selected != chosen {
            self.detail_open = false;
        }
        self.read_what_is_open();
    }

    /// The item whose page or details are open.
    fn open_item(&self) -> Option<Id> {
        match &self.page {
            Some(page) => Some(page.on),
            None if self.detail_open => self.here().selected.filter(|&id| self.exists(id)),
            None => None,
        }
    }

    fn read_what_is_open(&mut self) {
        if self.repo_search.is_some() {
            return;
        }
        let open = self.open_item();
        if open == self.opened {
            return;
        }
        // What is open on rows from the cache is read once GitHub's rows come.
        if open.is_some_and(|id| !self.is_live(id)) {
            return;
        }
        self.opened = open;
        if let Some(id) = open
            && self.read_on_open
            && self.is_unread(id)
        {
            self.mark(id, true);
        }
    }

    /// The rows `id` is shown from were read from GitHub in this session.
    fn is_live(&self, id: Id) -> bool {
        match id.kind {
            ItemKind::Pr => self.prs_live,
            ItemKind::Issue => self.issues_live,
            ItemKind::Unit => self.prs_live && self.issues_live,
        }
    }

    fn inbox_numbers(&self, id: Id) -> Vec<u64> {
        if matches!(id.key, Key::Todo(_)) {
            return Vec::new();
        }
        if id.kind != ItemKind::Unit {
            return id.key.number().into_iter().collect();
        }
        let unit = self.units.iter().find(|unit| unit.key() == id.key);
        let open = unit.map(|unit| unit.issues.iter().chain(&unit.prs).copied().collect());
        open.unwrap_or_default()
    }

    fn is_unread(&self, id: Id) -> bool {
        let numbers = self.inbox_numbers(id);
        numbers.iter().any(|&number| self.records.is_unread(number))
    }

    fn mark(&mut self, id: Id, read: bool) -> bool {
        let numbers = self.inbox_numbers(id);
        let listed = read && {
            let order = self.order();
            let unit = self.here().selected.filter(|&unit| {
                unit.kind == ItemKind::Unit
                    && id
                        .key
                        .number()
                        .is_some_and(|number| self.inbox_numbers(unit).contains(&number))
            });
            order.iter().any(|other| other.key == id.key)
                || unit.is_some_and(|unit| order.contains(&unit))
        };
        if listed {
            let tab = self.here_mut();
            for number in &numbers {
                if !tab.kept.contains(number) {
                    tab.kept.push(*number);
                }
            }
        }
        let now = self.now();
        let mut found = false;
        self.update_records(|records| {
            for &number in &numbers {
                found |= records.mark(number, read, now);
            }
        });
        found
    }

    fn toggle_read(&mut self) {
        let shown = self.page.as_ref().map(|page| page.on);
        let selected = self.here().selected.filter(|&id| self.exists(id));
        let Some(id) = shown.or(selected) else {
            return;
        };
        let read = self.is_unread(id);
        let Some(number) = id.key.number() else {
            return;
        };
        if self.inbox_numbers(id).is_empty() {
            self.toast(format!("Nothing of #{number} is open"), Tone::Info);
        } else if self.mark(id, read) {
            // What is open stays as marked, also when GitHub's rows replace cached ones.
            if self.open_item() == Some(id) {
                self.opened = Some(id);
            }
            let now = if read { "read" } else { "unread" };
            self.toast(format!("Marked #{number} {now}"), Tone::Info);
        } else {
            self.toast(format!("gh-tui has not seen #{number} yet"), Tone::Bad);
        }
    }

    /// Starts file providers for [`App::preview_alone`] without registering keys or live fields.
    pub fn start_preview_plugins(&mut self, dir: &Path) {
        let (mut plugins, _) = plugins::load(dir, &self.config.plugin);
        plugins.retain(|plugin| plugin.preview.is_some());
        self.host = (!plugins.is_empty()).then(|| Host::spawn(&plugins));
        self.plugins = plugins.into_iter().map(Installed::new).collect();
    }

    /// Adds `plugins`. A key that gh-tui or an earlier plugin has already is left out.
    /// `problems` are what kept other plugins out. All of them show in the error row.
    pub fn use_plugins(&mut self, plugins: Vec<Plugin>, problems: Vec<String>) {
        self.problems.extend(problems);
        let first = self.plugins.len();
        self.plugins.extend(plugins.into_iter().map(Installed::new));
        self.compile_fields();
        for index in first..self.plugins.len() {
            let plugin = &self.plugins[index].plugin;
            let views: Vec<&Tab> = self
                .tabs
                .iter()
                .filter(|tab| works_in(plugin, tab))
                .collect();
            for key in &plugin.keys {
                let code = KeyCode::Char(key.key);
                let taken: Vec<&Tab> = views
                    .iter()
                    .copied()
                    .filter(|tab| Self::builtin_action(tab.keys(), code, false).is_some())
                    .collect();
                let owner = if let Some(tab) = taken.first() {
                    Some(if taken.len() == views.len() {
                        "gh-tui's".to_owned()
                    } else {
                        format!("gh-tui's in {}", tab.view.title())
                    })
                } else {
                    self.plugin_keys
                        .iter()
                        .find(|(_, other)| other.key == key.key)
                        .map(|&(other, _)| format!("plugin {}'s", self.plugins[other].plugin.name))
                };
                match owner {
                    Some(owner) => self.problems.push(format!(
                        "plugin {}: the key {} is {owner}",
                        plugin.name, key.key
                    )),
                    None => self.plugin_keys.push((index, key.clone())),
                }
            }
            if self.prs_live || self.issues_live {
                self.show_plugin(index);
            }
        }
    }

    fn compile_fields(&mut self) {
        let plugins = || self.plugins.iter().map(|installed| &installed.plugin);
        self.rules.computed = crate::computed::Computed::compile(
            &self.config,
            Some(&self.repo),
            Some(Registry::builtin([]).with_plugins(plugins())),
        );
        self.fields = Registry::new(plugins().map(|plugin| (plugin.name.as_str(), plugin.heading)))
            .with_plugins(plugins())
            .with_stored(&self.stored)
            .with_computed(self.rules.computed.fields());
        for tab in &mut self.tabs {
            tab.compile(&self.fields);
        }
    }

    /// True once the user has asked to quit.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    fn start(&mut self, cache: Option<Cached>) {
        self.live = true;
        if let Some(cache) = &cache {
            self.load_cached(cache.clone());
        }
        self.worker = Some(Worker::spawn(
            self.repo.clone(),
            self.records_path.clone(),
            self.refresh_every,
            self.unit_settings,
            cache,
            || {},
        ));
        self.fetching = true;
        self.want_issues();
        if self.tabs.iter().any(|tab| tab.units) {
            self.ask_for_issues();
            self.ask_for_units();
        }
        self.start_plugins();
    }

    /// Runs plugin calls in the background from now on, as the TUI does; their answers
    /// come in through [`App::take_events`]. Without this, a call is made at once and the
    /// interface waits for it, which is how a headless render shows plugins.
    pub fn start_plugins(&mut self) {
        if !self.plugins.is_empty() && self.host.is_none() {
            let plugins: Vec<Plugin> = self.plugins.iter().map(|p| p.plugin.clone()).collect();
            self.host = Some(Host::spawn(&plugins));
        }
    }

    fn edit_external(&mut self, edit: ExternalEdit) {
        if self.live {
            self.editing = Some(edit);
        } else {
            self.run_external(edit);
        }
    }

    fn run_external(&mut self, edit: ExternalEdit) {
        match edit {
            ExternalEdit::File(path) => {
                let result = self.run_editor(&path);
                self.edited(&path, result);
            }
            ExternalEdit::Issue(id, todo) => self.edit_issue(id, todo),
        }
    }

    fn run_loop(&mut self, terminal: &mut DefaultTerminal, enhanced: bool) -> Result<()> {
        loop {
            self.take_events();
            terminal.draw(|frame| self.render(frame))?;
            if let Some(text) = self.clipboard.take() {
                copy_to_clipboard(&text);
            }
            // After the frame, so that a picture Neovim placed lands on the cells drawn.
            let sent = self.neovim_sent();
            if !sent.is_empty() {
                let mut out = std::io::stdout();
                for bytes in sent {
                    let _ = out.write_all(&bytes);
                }
                let _ = out.flush();
            }
            if self.quit {
                return Ok(());
            }
            if let Some(edit) = self.editing.take() {
                teardown_input(enhanced);
                ratatui::restore();
                self.run_external(edit);
                terminal::enable_raw_mode()?;
                execute!(std::io::stdout(), terminal::EnterAlternateScreen)?;
                enable_input(enhanced);
                terminal.clear()?;
                continue;
            }
            // Often enough for the spinner and for "read 3 min ago", and to take a
            // plugin's answer soon after it comes.
            let plugins_busy = self.host.as_ref().is_some_and(Host::busy);
            let busy = self.fetching
                || self.toast.is_some()
                || plugins_busy
                || self
                    .repo_search
                    .as_ref()
                    .is_some_and(repo_search::Search::busy);
            // Neovim draws on a thread of its own, which nothing here waits on.
            let wait = if self.neovim_busy() {
                Duration::from_millis(16)
            } else if busy || self.page_busy() {
                Duration::from_millis(90)
            } else {
                Duration::from_millis(500)
            };
            if event::poll(wait)? {
                // Every event that is waiting, then one frame for all of them.
                loop {
                    let event = event::read()?;
                    self.handle(&event);
                    if self.quit || self.editing.is_some() || !event::poll(Duration::ZERO)? {
                        break;
                    }
                }
            }
        }
    }

    /// Takes what the background has sent since the last call: plugins' answers, reads of
    /// GitHub and changes to the records file. The TUI does this before each frame.
    pub fn take_events(&mut self) {
        self.take_lookup();
        self.take_preview_events();
        self.take_diff_events();
        self.take_neovim_events();
        let answers: Vec<Answer> = self
            .host
            .as_ref()
            .map(|host| host.answers().collect())
            .unwrap_or_default();
        for answer in answers {
            self.answer(answer);
        }
        if self.prs_live || self.issues_live {
            for index in 0..self.plugins.len() {
                let installed = &self.plugins[index];
                let due = installed
                    .plugin
                    .show_every
                    .is_some_and(|every| installed.shown_at.is_none_or(|at| at.elapsed() >= every));
                if due {
                    self.show_plugin(index);
                }
            }
        }
        let Some(worker) = &mut self.worker else {
            return;
        };
        let events: Vec<worker::Event> = worker.events().collect();
        for event in events {
            self.take_event(event);
        }
    }

    /// Takes one event from the worker. [`App::take_events`] calls this, and a headless
    /// render can call it with the events the worker would send.
    pub fn take_event(&mut self, event: worker::Event) {
        match event {
            worker::Event::Fetching => self.fetching = true,
            worker::Event::Loaded(loaded) => {
                self.fetching = false;
                match loaded {
                    Ok(snapshot) => {
                        self.error = None;
                        self.load(snapshot);
                    }
                    Err(e) => self.error = Some(format!("Could not read GitHub: {e}")),
                }
            }
            worker::Event::Records(Ok(records)) => {
                // A plugin whose data was written from outside draws again.
                let changed: Vec<usize> = (0..self.plugins.len())
                    .filter(|&index| {
                        let name = &self.plugins[index].plugin.name;
                        records.plugins.get(name) != self.records.plugins.get(name)
                    })
                    .collect();
                self.follow_todo_links(&records);
                self.records = records;
                self.regroup();
                self.keep_chosen_listed(self.here().selected);
                for index in changed {
                    self.show_plugin(index);
                }
            }
            worker::Event::Issues(loaded) => {
                self.fetching = false;
                match loaded {
                    Ok(issues) => {
                        self.error = None;
                        self.load_issues(issues);
                    }
                    Err(e) => self.error = Some(format!("Could not read the issues: {e}")),
                }
            }
            worker::Event::Merged(loaded) => {
                self.fetching = false;
                match loaded {
                    Ok((merged, linked)) => self.load_merged(merged, linked),
                    Err(e) => {
                        self.error = Some(format!("Could not read what merged lately: {e}"));
                    }
                }
            }
            worker::Event::Records(Err(e)) => self.error = Some(e),
            worker::Event::Assigned(number, assigned) => self.assigned(number, assigned),
            worker::Event::Created(id, result) => self.created(id, *result),
        }
    }

    fn now(&self) -> Timestamp {
        self.now.unwrap_or_else(Timestamp::now)
    }

    fn toast(&mut self, text: String, tone: Tone) {
        self.toast = Some(Toast {
            text,
            tone,
            until: Instant::now() + TOAST,
        });
    }

    fn here(&self) -> &Tab {
        &self.tabs[self.tab]
    }

    fn here_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.tab]
    }

    fn item(&self, id: Id) -> Option<Item<'_>> {
        match id.kind {
            ItemKind::Pr => self.row(id.key.number()?).map(Item::Pr),
            ItemKind::Issue => self.issue_row(id.key.number()?).map(Item::Issue),
            ItemKind::Unit => None,
        }
    }

    fn exists(&self, id: Id) -> bool {
        match id.kind {
            ItemKind::Unit => self.units.iter().any(|unit| unit.key() == id.key),
            _ => self.item(id).is_some(),
        }
    }

    /// The item keys act on: the part of the page's open tab, else the selected item, or
    /// the part in focus of the selected unit.
    fn target(&self) -> Option<Id> {
        if let Some(page) = &self.page {
            return Some(page.open_id());
        }
        let id = self.here().selected?;
        if id.kind != ItemKind::Unit {
            return Some(id);
        }
        let parts = self.parts();
        let unit = parts.iter().find(|parts| parts.unit.key() == id.key)?;
        self.focus(unit)
    }

    fn selected_row(&self) -> Option<&Row> {
        let id = self.target().filter(|id| id.kind == ItemKind::Pr)?;
        self.row(id.key.number()?)
    }

    fn row(&self, number: u64) -> Option<&Row> {
        self.rows.iter().find(|row| row.pr.number == number)
    }

    fn issue_row(&self, number: u64) -> Option<&IssueRow> {
        self.issue_rows
            .iter()
            .find(|row| row.issue.number == number)
    }

    fn selected_issue_row(&self) -> Option<&IssueRow> {
        let id = self.target().filter(|id| id.kind == ItemKind::Issue)?;
        self.issue_row(id.key.number()?)
    }

    fn selected(&self) -> Option<Id> {
        self.here().selected.filter(|&id| self.exists(id))
    }

    fn view_records(&self, tab: &Tab) -> Cow<'_, Records> {
        if tab.kept.is_empty() {
            return Cow::Borrowed(&self.records);
        }
        // Unit parts already borrow the todo text. Copy only what filters read.
        let mut records = Records {
            records: self.records.records.clone(),
            fields: self.records.fields.clone(),
            inbox: self.records.inbox.clone(),
            ..Records::default()
        };
        for &number in &tab.kept {
            records.mark(number, false, self.now());
        }
        Cow::Owned(records)
    }

    fn items_of<'a>(&'a self, tab: &Tab, parts: &'a [Parts<'a>]) -> Vec<Item<'a>> {
        if tab.units {
            return parts.iter().map(Item::Unit).collect();
        }
        let prs = self.rows.iter().filter(|_| tab.prs).map(Item::Pr);
        let issues = self
            .issue_rows
            .iter()
            .filter(|_| tab.issues)
            .map(Item::Issue);
        prs.chain(issues).collect()
    }

    fn passing<'a>(&'a self, at: usize, tiles: bool, parts: &'a [Parts<'a>]) -> Vec<Item<'a>> {
        let tab = &self.tabs[at];
        let Ok(saved) = &tab.saved else {
            return Vec::new();
        };
        let records = self.view_records(tab);
        let cx = self.context(&records);
        let mut items: Vec<Item> = self
            .items_of(tab, parts)
            .into_iter()
            .filter(|&item| {
                saved.matches(item, &cx)
                    && tab.temps.iter().all(|(temp, query)| {
                        (!tiles && matches!(temp, Temp::Tile(_))) || query.matches(item, &cx)
                    })
            })
            .collect();
        if let Some(sort) = self.sort_of(tab) {
            items.sort_by(|&a, &b| sort.compare(a, b, &self.fields, &cx));
        }
        items
    }

    fn sort_of<'t>(&self, tab: &'t Tab) -> Option<&'t Sort> {
        tab.sort
            .as_ref()
            .filter(|_| tab.view.layout == views::Layout::Table)
    }

    fn order(&self) -> Vec<Id> {
        match self.here().view.layout {
            views::Layout::Stacks => stacks::lines(self)
                .iter()
                .filter_map(stacks::StackLine::selectable)
                .map(Id::pr)
                .collect(),
            views::Layout::Table => {
                let parts = self.parts();
                let passing = self.passing(self.tab, true, &parts);
                passing.into_iter().map(Id::of).collect()
            }
        }
    }

    fn select(&mut self, id: Id) {
        if self.here().selected != Some(id) {
            let tab = self.here_mut();
            tab.selected = Some(id);
            tab.focus = None;
            self.detail_scroll = 0;
            self.editor = None;
        }
    }

    fn move_selection(&mut self, by: isize) {
        let order = self.order();
        if order.is_empty() {
            return;
        }
        let last = order.len() as isize - 1;
        let current = self
            .here()
            .selected
            .and_then(|id| order.iter().position(|&other| other == id));
        let next = match current {
            Some(position) => (position as isize).saturating_add(by).clamp(0, last),
            None if by >= 0 => 0,
            None => last,
        };
        self.select(order[next as usize]);
    }

    fn keep_selection_listed(&mut self) {
        if self.editor.is_some() {
            return;
        }
        let order = self.order();
        let next = match self.here().selected {
            Some(id) if order.contains(&id) => Some(id),
            Some(id) => self.after(id, &order).or(order.last().copied()),
            None => order.first().copied(),
        };
        match next {
            Some(id) => self.select(id),
            None => {
                self.here_mut().selected = None;
                self.detail_open = false;
            }
        }
    }

    fn after(&self, id: Id, order: &[Id]) -> Option<Id> {
        let tab = self.here();
        match (self.sort_of(tab), self.item(id)) {
            (Some(sort), Some(item)) => {
                let records = self.view_records(tab);
                let cx = self.context(&records);
                order.iter().copied().find(|&other| {
                    self.item(other)
                        .is_some_and(|other| sort.compare(other, item, &self.fields, &cx).is_gt())
                })
            }
            _ => order.iter().copied().find(|other| other.key > id.key),
        }
    }

    fn in_view(&self) -> Vec<Item<'_>> {
        let tab = self.here();
        let Ok(saved) = &tab.saved else {
            return Vec::new();
        };
        let records = self.view_records(tab);
        let cx = self.context(&records);
        let items = self.items_of(tab, &[]).into_iter();
        items.filter(|&item| saved.matches(item, &cx)).collect()
    }

    fn labels(&self) -> Vec<String> {
        let mut counts: Vec<(&String, usize)> = Vec::new();
        let items = self.in_view();
        let labels = items.iter().flat_map(|item| match item {
            Item::Pr(row) => row.pr.labels.as_slice(),
            Item::Issue(row) => row.issue.labels.as_slice(),
            Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => &[],
        });
        for label in labels {
            match counts.iter_mut().find(|(other, _)| *other == label) {
                Some((_, count)) => *count += 1,
                None => counts.push((label, 1)),
            }
        }
        counts.sort_by(|(a, m), (b, n)| n.cmp(m).then(a.cmp(b)));
        counts.into_iter().map(|(label, _)| label.clone()).collect()
    }

    fn cycle_label(&mut self) {
        let labels = self.labels();
        let position = self
            .here()
            .label()
            .and_then(|label| labels.iter().position(|other| other == label));
        let next = match position {
            None => labels.first().cloned(),
            Some(position) => labels.get(position + 1).cloned(),
        };
        match next {
            Some(label) => self.add(Temp::Label(label)),
            None => self
                .here_mut()
                .remove(|temp| !matches!(temp, Temp::Label(_))),
        }
    }

    fn add(&mut self, temp: Temp) {
        let fields = &self.fields;
        if let Err(e) = self.tabs[self.tab].add(temp, fields) {
            self.toast(e.message, Tone::Bad);
        }
    }

    fn toggle(&mut self, temp: Temp) {
        if self.here().has(&temp) {
            self.here_mut().remove(|other| *other != temp);
        } else {
            self.add(temp);
        }
    }

    fn set_search(&mut self, text: String) {
        let fields = &self.fields;
        let tab = &mut self.tabs[self.tab];
        tab.search = text;
        self.search_error = None;
        if tab.search.trim().is_empty() {
            tab.remove(|temp| !matches!(temp, Temp::Search(_)));
        } else if let Err(e) = tab.add(Temp::Search(tab.search.clone()), fields) {
            self.search_error = Some(e.message);
        }
    }

    fn show_view(&mut self, at: usize) {
        if at != self.tab && at < self.tabs.len() {
            let carried = self.here().selected;
            self.here_mut().kept.clear();
            self.tab = at;
            if self.here().selected.is_none()
                && let Some(id) = carried
                && self.order().contains(&id)
            {
                self.here_mut().selected = Some(id);
            }
        }
        self.detail_scroll = 0;
        self.want_issues();
    }

    fn want_issues(&mut self) {
        if self.here().issues || self.here().units {
            self.ask_for_issues();
        }
    }

    fn ask_for_issues(&mut self) {
        if let Some(issues) = self.cached_issues.take() {
            self.show_issues(issues, Origin::Cache);
        }
        if !self.issues_asked
            && let Some(worker) = &self.worker
        {
            worker.want_issues();
            self.issues_asked = true;
            self.fetching = true;
        }
    }

    fn ask_for_units(&mut self) {
        if !self.units_asked
            && let Some(worker) = &self.worker
        {
            worker.want_units();
            self.units_asked = true;
            self.fetching = true;
        }
    }

    fn step_view(&mut self, by: isize) {
        let count = self.tabs.len() as isize;
        self.show_view((self.tab as isize + by).rem_euclid(count) as usize);
    }

    fn go_to(&mut self, id: Id) -> bool {
        let target = {
            let Some(item) = self.item(id) else {
                return false;
            };
            let cx = self.context(&self.records);
            let passes = |tab: &Tab| tab.saved.as_ref().is_ok_and(|q| q.matches(item, &cx));
            if passes(self.here()) {
                Some(self.tab)
            } else {
                self.tabs.iter().position(passes)
            }
        };
        let Some(target) = target else {
            return false;
        };
        self.show_view(target);
        if !self.order().contains(&id) {
            let tab = self.here_mut();
            tab.temps.clear();
            tab.search.clear();
        }
        self.select(id);
        self.detail_open = true;
        true
    }

    /// Goes from the selected issue to the first listed pull request that will close it.
    fn go_to_fix(&mut self) {
        let Some(row) = self.selected_issue_row() else {
            return;
        };
        let number = row.issue.number;
        let fixes = row.issue.fixes.clone();
        let Some(&fix) = fixes.iter().find(|&&fix| self.row(fix).is_some()) else {
            let message = match fixes.first() {
                Some(fix) => format!("#{fix} will close #{number}, but the list leaves it out"),
                None => format!("No open pull request will close #{number}"),
            };
            self.toast(message, Tone::Info);
            return;
        };
        if !self.go_to(Id::pr(fix)) {
            self.toast(format!("No view lists #{fix}"), Tone::Info);
        }
    }

    /// Goes from pull request `number` to the first issue it will close. Before the issues
    /// are read, it asks for them and goes there once they come.
    fn go_to_issue(&mut self, number: u64) {
        if self.issues_read.is_none() {
            self.issue_wanted_for = Some(number);
            match self.tabs.iter().position(|tab| tab.issues && !tab.prs) {
                Some(at) => self.show_view(at),
                None => self.ask_for_issues(),
            }
            return;
        }
        let closes = self
            .issue_rows
            .iter()
            .find(|row| row.issue.fixes.contains(&number))
            .map(|row| row.issue.number);
        let Some(issue) = closes else {
            self.toast(format!("#{number} closes no open issue"), Tone::Info);
            return;
        };
        if !self.go_to(Id::issue(issue)) {
            self.toast(format!("No view lists #{issue}"), Tone::Info);
        }
    }

    fn targets(&self) -> Vec<String> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for row in self.in_view().into_iter().filter_map(Item::pr) {
            match counts.iter_mut().find(|(base, _)| *base == row.pr.base) {
                Some((_, count)) => *count += 1,
                None => counts.push((row.pr.base.clone(), 1)),
            }
        }
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        counts.into_iter().map(|(base, _)| base).collect()
    }

    fn cycle_target(&mut self) {
        let targets = self.targets();
        let position = self
            .here()
            .target()
            .and_then(|target| targets.iter().position(|base| base == target));
        let next = match position {
            None => targets.first().cloned(),
            Some(position) => targets.get(position + 1).cloned(),
        };
        match next {
            Some(target) => self.add(Temp::Target(target)),
            None => self
                .here_mut()
                .remove(|temp| !matches!(temp, Temp::Target(_))),
        }
    }

    fn pick_view(&mut self) {
        let items = self
            .tabs
            .iter()
            .enumerate()
            .map(|(place, tab)| plugins::Item {
                label: tab.view.title(),
                detail: tab.view.filter.clone(),
                value: place.into(),
            })
            .collect();
        self.open_picker(Purpose::View, "Views", items);
    }

    fn pick_sort(&mut self) {
        let tab = self.here();
        if tab.view.layout == views::Layout::Stacks {
            self.toast(
                "Stacks keep the order of their trees".to_owned(),
                Tone::Info,
            );
            return;
        }
        let mut keys: Vec<&str> = tab
            .view
            .columns
            .iter()
            .map(|column| column.field.as_str())
            .filter(|key| *key != views::PLUGINS)
            .collect();
        if let Some(sort) = &tab.view.sort
            && !keys.contains(&sort.field.as_str())
        {
            keys.push(&sort.field);
        }
        let now = tab.sort.as_ref().map(Sort::text);
        let mut items = Vec::new();
        for field in keys.iter().filter_map(|key| self.fields.get(key)) {
            let label = match field.key.as_str() {
                "number" => "Number".to_owned(),
                _ if text::width(&field.name) > 1 => field.name.clone(),
                key => key.to_owned(),
            };
            let (up, down) = match field.ty {
                crate::fields::Type::Time => ("oldest first", "newest first"),
                crate::fields::Type::Text
                | crate::fields::Type::People
                | crate::fields::Type::Tags => ("A to Z", "Z to A"),
                crate::fields::Type::Select(_) => ("first option first", "last option first"),
                crate::fields::Type::YesNo => ("no first", "yes first"),
                _ => ("lowest first", "highest first"),
            };
            for (descending, words) in [(false, up), (true, down)] {
                let sort = Sort {
                    field: field.key.clone(),
                    descending,
                };
                let mut detail = words.to_owned();
                if now.as_deref() == Some(sort.text().as_str()) {
                    detail.push_str(", now");
                }
                items.push(plugins::Item {
                    label: label.clone(),
                    detail,
                    value: sort.text().into(),
                });
            }
        }
        self.open_picker(Purpose::Sort, "Sort by", items);
    }

    fn open_picker(&mut self, purpose: Purpose, title: &str, items: Vec<plugins::Item>) {
        let pick = plugins::Pick {
            title: title.to_owned(),
            action: String::new(),
            items,
            load: Vec::new(),
        };
        self.help_open = false;
        self.picker = Some(Picker::new(purpose, pick, &[]));
    }

    fn refresh(&mut self) {
        if let Some(worker) = &self.worker {
            worker.refresh();
        }
    }

    /// The number and link of the item of the page's open tab, or else of the selected
    /// item. A read of GitHub can close the item while its page stays.
    fn selected_link(&self) -> Option<(u64, String)> {
        if let Some(page) = &self.page {
            let talk = &page.talks[page.open_part()];
            return Some((talk.number(), talk.url().to_owned()));
        }
        let id = self.target()?;
        let number = id.key.number()?;
        let url = match self.item(id) {
            Some(Item::Pr(row)) => &row.pr.url,
            Some(Item::Issue(row)) => &row.issue.url,
            _ => {
                let merged = self.merged.iter().find(|pr| pr.number == number);
                &merged.filter(|_| id.kind == ItemKind::Pr)?.url
            }
        };
        Some((number, url.clone()))
    }

    fn open_in_browser(&mut self) {
        let Some((number, url)) = self.selected_link() else {
            return;
        };
        match reader::open_with_system(url.as_ref()) {
            Ok(()) => self.toast(format!("Opened #{number} in the browser"), Tone::Info),
            Err(e) => self.toast(e, Tone::Bad),
        }
    }

    fn copy_link(&mut self) {
        let Some((number, url)) = self.selected_link() else {
            return;
        };
        self.clipboard = Some(url);
        self.toast(format!("Copied the link to #{number}"), Tone::Good);
    }

    /// Asks whether to assign the viewer to the selected pull request or issue, unless
    /// they are already.
    fn ask_to_assign(&mut self) {
        let Some(item) = self.target().and_then(|id| self.item(id)) else {
            return;
        };
        let (number, assignees, issue) = match item {
            Item::Issue(row) => (row.issue.number, &row.issue.assignees, true),
            Item::Pr(row) => (row.pr.number, &row.pr.assignees, false),
            Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => return,
        };
        if self.viewer.is_empty() {
            self.toast("Waiting for your GitHub login".into(), Tone::Info);
            return;
        }
        if assignees.contains(&self.viewer) {
            self.toast(format!("You are already assigned to #{number}"), Tone::Info);
            return;
        }
        self.confirm = Some(Confirm::Assign { number, issue });
    }

    fn confirmed(&mut self) {
        match self.confirm.take() {
            Some(Confirm::Assign { number, .. }) => {
                if let Some(worker) = &self.worker {
                    worker.assign(number, self.viewer.clone());
                }
                self.toast(format!("Assigning you to #{number}…"), Tone::Info);
            }
            Some(Confirm::Issue {
                id,
                expected,
                title,
                body,
                ..
            }) => self.create_issue(id, expected, title, body),
            None => {}
        }
    }

    /// Takes GitHub's answer to an assignment. The pull request or issue shows its new
    /// assignees at once, without a read of GitHub, and so its new status. You made that
    /// change, so it is read.
    fn assigned(&mut self, number: u64, assigned: Result<Vec<String>, String>) {
        match assigned {
            Ok(assignees) => {
                let before = self.watched_one(number);
                if let Some(row) = self.rows.iter_mut().find(|row| row.pr.number == number) {
                    row.pr.assignees = assignees;
                } else if let Some(row) = self
                    .issue_rows
                    .iter_mut()
                    .find(|row| row.issue.number == number)
                {
                    row.issue.assignees = assignees;
                }
                if let Some((kind, before)) = before
                    && let Some((_, after)) = self.watched_one(number)
                    && after != before
                {
                    let now = self.now();
                    self.update_records(|records| records.set_here(number, kind, after, now));
                }
                self.toast(format!("Assigned you to #{number}"), Tone::Good);
            }
            Err(e) => self.toast(format!("Could not assign you to #{number}: {e}"), Tone::Bad),
        }
    }

    /// The requested items with their statuses, the plugin's data and its settings.
    fn sent(&self, index: usize, numbers: &[u64]) -> plugins::Items<'_> {
        let plugin = &self.plugins[index].plugin;
        let status = |item: Item| {
            if self.alone
                && let Some((name, _)) = self.ended(item)
            {
                return plugins::Status {
                    name: Some(name),
                    id: None,
                };
            }
            let id = self.status_id(item);
            plugins::Status {
                id,
                name: id.map(|id| self.status_field().name_of(id)),
            }
        };
        let data = |number: u64| self.records.plugin_data(&plugin.name, number);
        let mut items = plugins::Items {
            prs_fetched_at: self.fetched_at.filter(|_| self.prs_live),
            prs: Vec::new(),
            issues: plugin.acts_on(Kind::Issue).then(Vec::new),
            focus: None,
            settings: plugin.settings.as_ref(),
        };
        for &number in numbers {
            if let Some(row) = self.row(number).filter(|_| plugin.acts_on(Kind::Pr)) {
                items.prs.push((row, status(Item::Pr(row)), data(number)));
            } else if let (Some(issues), Some(row)) = (&mut items.issues, self.issue_row(number)) {
                issues.push((row, status(Item::Issue(row)), data(number)));
            }
        }
        items
    }

    /// Sends plugin `index` the action about the items of `about`, with the value of the
    /// item `picked` when the action is the one a pick named.
    fn call_plugin(
        &mut self,
        index: usize,
        action: &str,
        mut about: About,
        picked: Option<&serde_json::Value>,
    ) {
        let mut items = self.sent(index, &about.numbers);
        items.focus = about.focus;
        if action == plugins::SHOW && !self.plugins[index].plugin.fields.is_empty() {
            about.heads = items
                .prs
                .iter()
                .map(|(row, _, _)| (row.pr.number, row.pr.head_oid.clone()))
                .collect();
        }
        let input = plugins::request(&self.repo, action, &items, picked, None);
        if action != plugins::SHOW {
            let asking = asking(&self.plugins[index].plugin.name);
            self.toast(asking, Tone::Info);
        }
        match &self.host {
            Some(host) => host.call(index, action, about, input),
            None => {
                let reply = plugins::run(&self.plugins[index].plugin, action, &input)
                    .map_err(|e| format!("{e:#}"));
                self.answer(Answer {
                    plugin: index,
                    action: action.to_owned(),
                    about,
                    tag: 0,
                    reply,
                });
            }
        }
    }

    /// Starts loading the items of a pick's source, at once and beside any other call, so
    /// that the picker can show the items it has meanwhile.
    fn start_load(&mut self, index: usize, about: About, load: &plugins::Load, tag: u64) {
        let mut items = self.sent(index, &about.numbers);
        items.focus = about.focus;
        let input = plugins::request(&self.repo, &load.action, &items, None, Some(&load.value));
        match &self.host {
            Some(host) => host.call_now(index, &load.action, about, input, tag),
            None => {
                let reply = plugins::run(&self.plugins[index].plugin, &load.action, &input)
                    .map_err(|e| format!("{e:#}"));
                self.loaded(tag, reply);
            }
        }
    }

    /// Gives the open picker what a load found. A load's reply has only items; a load
    /// that failed, or replied with anything else, shows as failed.
    fn loaded(&mut self, tag: u64, reply: Result<Reply, String>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let items = reply.ok().filter(|reply| {
            reply.message.is_none()
                && reply.data.is_empty()
                && reply.show.is_empty()
                && reply.pick.is_none()
        });
        picker.loaded(tag, items.map(|reply| reply.items));
    }

    /// Asks plugin `index` what to draw for every open item it acts on, of those GitHub gave
    /// in this session.
    fn show_plugin(&mut self, index: usize) {
        if !self.prs_live && !self.issues_live {
            return;
        }
        self.plugins[index].shown_at = Some(Instant::now());
        let plugin = &self.plugins[index].plugin;
        let with_prs = self.prs_live && plugin.acts_on(Kind::Pr);
        let with_issues = self.issues_live && plugin.acts_on(Kind::Issue);
        let prs = self.rows.iter().filter(|_| with_prs);
        let issues = self.issue_rows.iter().filter(|_| with_issues);
        let numbers: Vec<u64> = prs
            .map(|row| row.pr.number)
            .chain(issues.map(|row| row.issue.number))
            .collect();
        self.call_plugin(index, plugins::SHOW, About::from(numbers), None);
    }

    /// Runs a plugin's key on the item in focus, when the plugin acts on its kind. A
    /// plugin that asks for whole units is sent every open part of a unit that it acts
    /// on, with the part in focus.
    fn press_plugin_key(&mut self, key: usize) {
        let (index, key) = &self.plugin_keys[key];
        let (index, action) = (*index, key.action.clone());
        let plugin = &self.plugins[index].plugin;
        let unit = self.here().selected.filter(|id| id.kind == ItemKind::Unit);
        if plugin.whole_units
            && let Some(unit) = unit
        {
            let about = {
                let all = self.parts();
                let Some(parts) = all.iter().find(|parts| parts.unit.key() == unit.key) else {
                    return;
                };
                let issues = parts.issues.iter().map(|row| row.issue.number);
                let prs = parts.prs.iter().map(|row| row.pr.number);
                let numbers: Vec<u64> = issues
                    .filter(|_| plugin.acts_on(Kind::Issue))
                    .chain(prs.filter(|_| plugin.acts_on(Kind::Pr)))
                    .collect();
                let focus = self.focus(parts).and_then(|id| id.key.number());
                let focus = focus.filter(|focus| numbers.contains(focus));
                About {
                    focus: focus.or(numbers.first().copied()),
                    ..About::from(numbers)
                }
            };
            if about.numbers.is_empty() {
                let message = format!("{} acts on no open part of {}", plugin.name, unit.key);
                self.toast(message, Tone::Info);
            } else {
                self.call_plugin(index, &action, about, None);
            }
            return;
        }
        let Some(id) = self.target().filter(|&id| self.item(id).is_some()) else {
            return;
        };
        let (kind, other) = match id.kind {
            ItemKind::Issue => (Kind::Issue, "pull requests"),
            _ => (Kind::Pr, "issues"),
        };
        if !plugin.acts_on(kind) {
            self.toast(format!("{} acts on {other} only", plugin.name), Tone::Info);
            return;
        }
        let Some(number) = id.key.number() else {
            return;
        };
        let about = About {
            focus: plugin.whole_units.then_some(number),
            ..About::from(vec![number])
        };
        self.call_plugin(index, &action, about, None);
    }

    /// Whether plugin `index`'s keys work in `tab`.
    fn plugin_works_in(&self, index: usize, tab: &Tab) -> bool {
        works_in(&self.plugins[index].plugin, tab)
    }

    /// Runs the action the open pick named, with the value of the item picked.
    fn picked(&mut self, value: serde_json::Value) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        let (plugin, numbers, action) = match picker.purpose {
            Purpose::Plugin {
                plugin,
                numbers,
                action,
            } => (plugin, numbers, action),
            Purpose::View => {
                if let Some(at) = value.as_u64() {
                    self.show_view(at as usize);
                }
                return;
            }
            Purpose::Sort => {
                if let Some(text) = value.as_str() {
                    self.here_mut().sort = Some(Sort::new(text));
                }
                return;
            }
            Purpose::Fields { number, until } => {
                let key = value["key"].as_str().unwrap_or_default();
                if let Some(&until) = until.get(key) {
                    self.set_value(number, key, value["v"].as_str(), until);
                }
                return;
            }
        };
        let asked = numbers.first().copied().unwrap_or_default();
        let numbers: Vec<u64> = numbers
            .into_iter()
            .filter(|&number| self.row(number).is_some() || self.issue_row(number).is_some())
            .collect();
        if numbers.is_empty() {
            self.toast(format!("#{asked} is no longer open"), Tone::Bad);
            return;
        }
        let focus = self
            .pick_focus
            .take()
            .filter(|focus| numbers.contains(focus));
        let about = About {
            focus,
            ..About::from(numbers)
        };
        self.call_plugin(plugin, &action, about, Some(&value));
    }

    /// Takes a plugin's answer: keeps its data, draws its marks and shows its message.
    fn answer(&mut self, answer: Answer) {
        let Answer {
            plugin: index,
            action,
            about,
            tag,
            reply,
        } = answer;
        if let Some(at) = self
            .preview_calls
            .iter()
            .position(|&(asked, _, _)| asked == tag && tag != 0)
        {
            let (_, _, on) = self.preview_calls.remove(at);
            self.preview_answered(index, on, &about, reply);
            return;
        }
        if tag != 0 {
            self.loaded(tag, reply);
            return;
        }
        let show = action == plugins::SHOW;
        let name = self.plugins[index].plugin.name.clone();
        let reply = reply.and_then(|reply| {
            if !reply.items.is_empty() {
                return Err("only the reply to a pick's load can have items".to_owned());
            }
            Ok(reply)
        });
        let Reply {
            message,
            tone,
            mut data,
            show: mut shown,
            pick,
            items: _,
            reader,
        } = match reply {
            Ok(reply) => reply,
            Err(e) => {
                let message = format!("Plugin {name}: {e}");
                let installed = &mut self.plugins[index];
                if !show || installed.failing.as_ref() != Some(&message) {
                    self.toast(message.clone(), Tone::Bad);
                }
                if show {
                    self.plugins[index].failing = Some(message);
                }
                return;
            }
        };
        if show && !self.plugins[index].plugin.fields.is_empty() {
            let sent: HashSet<_> = about.numbers.iter().copied().collect();
            let prs = self
                .rows
                .iter()
                .filter(|row| about.heads.get(&row.pr.number) == Some(&row.pr.head_oid));
            let issues = self
                .issue_rows
                .iter()
                .map(|row| row.issue.number)
                .filter(|n| sent.contains(n));
            let current: HashSet<_> = prs.map(|row| row.pr.number).chain(issues).collect();
            shown.retain(|number, _| current.contains(number));
            data.retain(|number, _| current.contains(number));
        }
        let installed = &mut self.plugins[index];
        if show {
            installed.failing = None;
            installed.shown = shown;
        } else {
            for (number, mut entry) in shown {
                if let Some(previous) = installed.shown.get_mut(&number) {
                    entry.fields = std::mem::take(&mut previous.fields);
                }
                installed.shown.insert(number, entry);
            }
        }
        let changed: Vec<(u64, serde_json::Value)> = data
            .into_iter()
            .filter(|(number, data)| {
                let kept = self.records.plugin_data(&name, *number);
                kept != (!data.is_null()).then_some(data)
            })
            .collect();
        if !changed.is_empty() {
            let updated = Records::update(&self.records_path, |records| {
                for (number, data) in changed {
                    records.set_plugin_data(&name, number, data);
                }
            });
            match updated {
                Ok(records) => {
                    self.records = records;
                    // A show reply that changes data does not ask for another show.
                    if !show {
                        self.show_plugin(index);
                    }
                }
                Err(e) => self.toast(format!("Plugin {name}: {e:#}"), Tone::Bad),
            }
        }
        if show {
            return;
        }
        // The message that it was being asked goes, with or without one of its own.
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.text == asking(&name))
        {
            self.toast = None;
        }
        if let Some(message) = message {
            let tone = match tone {
                plugins::Tone::Good => Tone::Good,
                plugins::Tone::Info => Tone::Info,
                plugins::Tone::Bad => Tone::Bad,
            };
            self.toast(message, tone);
        }
        if let Some(reader) = reader {
            let open = if self.editor.is_some() {
                Some("a note")
            } else if self.repo_search.is_some() {
                Some("repository search")
            } else if self.picker.is_some() {
                Some("a list to pick from")
            } else if self.confirm.is_some() || self.rule.is_some() {
                Some("a question")
            } else {
                None
            };
            match open {
                Some(open) => self.toast(
                    format!("Plugin {name} asked to show files, but {open} is open"),
                    Tone::Bad,
                ),
                None => self.take_files(index, &about, reader),
            }
        }
        if let Some(pick) = pick {
            if self.repo_search.is_some() {
                self.toast(
                    format!("Plugin {name} asked you to pick during repository search"),
                    Tone::Bad,
                );
            } else if self.editor.is_some() {
                self.toast(
                    format!("Plugin {name} asked you to pick, but a note is open"),
                    Tone::Bad,
                );
            } else {
                self.help_open = false;
                self.searching = false;
                let loads = pick.load.clone();
                let tags: Vec<u64> = loads
                    .iter()
                    .map(|_| {
                        self.last_tag += 1;
                        self.last_tag
                    })
                    .collect();
                let purpose = Purpose::Plugin {
                    plugin: index,
                    numbers: about.numbers.clone(),
                    action: pick.action.clone(),
                };
                self.picker = Some(Picker::new(purpose, pick, &tags));
                self.pick_focus = about.focus;
                for (load, tag) in loads.iter().zip(tags) {
                    self.start_load(index, about.clone(), load, tag);
                }
            }
        }
    }

    /// The color of a plugin's mark.
    fn mark_color(&self, shown: &Shown) -> Color {
        shown
            .color
            .map_or(self.palette.text, |hue| self.palette.hue(hue))
    }

    /// What plugin `index` draws for pull request `number`, when it draws anything.
    fn plugin_shown(&self, index: usize, number: u64) -> Option<&Shown> {
        self.plugins[index].shown.get(&number).filter(|shown| {
            shown.mark.is_some() || !shown.line.trim().is_empty() || !shown.rows.is_empty()
        })
    }

    fn open_editor(&mut self) {
        let Some(item) = self.target().and_then(|id| self.item(id)) else {
            return;
        };
        let (number, issue, basis) = match item {
            Item::Issue(row) => (row.issue.number, true, issue_basis(&row.issue)),
            Item::Pr(row) => (row.pr.number, false, basis(&row.pr)),
            Item::Unit(_) | Item::Merged(_) | Item::Todo(..) => return,
        };
        let note = self.records.records.get(&number);
        let note = note.map(|record| record.note.clone()).unwrap_or_default();
        self.editor = Some(Editor::new(number, issue, basis, note));
        self.detail_open = true;
    }

    /// The title of what `editor` writes about, and what a note written now reads. When
    /// the item closed while the note was being written, the title says so.
    fn editor_context(&self, editor: &Editor) -> (String, Vec<Span<'static>>) {
        let p = &self.palette;
        let (number, issue) = match editor.edit {
            Edit::Note { number, issue, .. } => (number, issue),
            Edit::Add => return (String::new(), Vec::new()),
            Edit::TodoNote(id, _) | Edit::Title(id, _) => {
                let title = self
                    .records
                    .todos
                    .get(&id)
                    .map_or_else(|| format!("T{id} was removed"), |todo| todo.title.clone());
                return (title, Vec::new());
            }
        };
        let context = if issue {
            let row = self.issue_row(number);
            row.map(|row| (row.issue.title.clone(), editor::issue_basis_words(row, p)))
        } else {
            let row = self.row(number);
            row.map(|row| (row.pr.title.clone(), editor::basis_words(row, p)))
        };
        context.unwrap_or_else(|| (format!("#{} is no longer open", number), Vec::new()))
    }

    /// The title and the assignees of what `confirm` asks about.
    fn confirm_context(&self, confirm: &Confirm) -> Option<(String, Vec<String>)> {
        let Confirm::Assign { number, issue } = *confirm else {
            return Some((String::new(), Vec::new()));
        };
        if issue {
            let issue = &self.issue_row(number)?.issue;
            Some((issue.title.clone(), issue.assignees.clone()))
        } else {
            let pr = &self.row(number)?.pr;
            Some((pr.title.clone(), pr.assignees.clone()))
        }
    }

    fn save_editor(&mut self) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        let Edit::Note { number, basis, .. } = editor.edit else {
            self.save_todo(editor);
            return;
        };
        let note = editor.note.text().trim().to_owned();
        let removed = note.is_empty();
        let by = self.who();
        let updated = Records::update(&self.records_path, |records| {
            if removed {
                records.records.remove(&number);
            } else {
                records.records.insert(
                    number,
                    Record {
                        note,
                        by,
                        at: self.now.unwrap_or_else(Timestamp::now),
                        basis,
                    },
                );
            }
        });
        match updated {
            Ok(records) => {
                self.records = records;
                let done = if removed { "Removed" } else { "Saved" };
                self.toast(format!("{done} the note on #{}", number), Tone::Good);
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        self.keep_selection_listed();
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Note | Action::ToggleRead | Action::Edit | Action::Plugin(_)
                if self.read_only_page() =>
            {
                return;
            }
            Action::Open if self.alone && self.open_file_tab().is_some() => return,
            Action::Move(by) => self.move_selection(by),
            Action::First => self.move_selection(isize::MIN / 2),
            Action::Last => self.move_selection(isize::MAX / 2),
            Action::ToggleDetail => {
                self.detail_open = !self.detail_open && self.selected().is_some();
            }
            Action::ScrollDetail(by) => {
                self.detail_scroll = self.detail_scroll.saturating_add_signed(by);
            }
            Action::View(at) => self.show_view(at),
            Action::StepView(by) => self.step_view(by),
            Action::Views => self.pick_view(),
            Action::Sort => self.pick_sort(),
            Action::Tile(place) => self.toggle(Temp::Tile(place)),
            Action::ShowAll => self
                .here_mut()
                .remove(|temp| !matches!(temp, Temp::Tile(_))),
            Action::Mine => self.toggle(Temp::Mine),
            Action::Target => self.cycle_target(),
            Action::Label => self.cycle_label(),
            Action::Search => self.searching = true,
            Action::SearchRepo => {
                self.hits.clear();
                self.repo_search = Some(repo_search::Search::default());
            }
            Action::Open | Action::Copy if self.on_diff() => self.use_diff_path(action),
            Action::Edit if self.on_diff() => {}
            Action::DiffLine(index) => self.open_diff_line(index),
            Action::Diff(command) => self.diff_command(command),
            Action::Open if self.open_file_tab().is_some() => self.open_file(),
            Action::Open => self.open_in_browser(),
            Action::Copy if self.open_file_tab().is_some() => self.copy_path(),
            Action::Copy => self.copy_link(),
            Action::Refresh => self.refresh(),
            Action::AddTodo => self.editor = Some(Editor::todo(Edit::Add)),
            Action::ToggleTodo => self.toggle_todo(),
            Action::TodoIssue => self.draft_issue(),
            Action::Note | Action::Edit if self.selected_todo().is_some() => self.edit_todo(action),
            Action::Note => self.open_editor(),
            Action::Assign => self.ask_to_assign(),
            Action::Preview => self.open_page(),
            Action::PreviewTheme => self.toggle_page_theme(),
            Action::Unfold => self.toggle_unfolded(),
            Action::ClosePage => self.close_page(),
            Action::PageTab(tab) => self.go_to_tab(tab),
            Action::PageStep(by) => self.step_page(by),
            Action::PagePart(by) => self.step_page_part(by),
            Action::PageDetails => self.toggle_page_details(),
            Action::PageSection(index) => self.go_to_section(index),
            Action::GoToFix => self.go_to_fix(),
            Action::GoToIssue => {
                if let Some(number) = self.selected_row().map(|row| row.pr.number) {
                    self.go_to_issue(number);
                }
            }
            Action::Focus(by) => self.move_focus(by),
            Action::ToggleRead => self.toggle_read(),
            Action::Edit if self.open_file_tab().is_some() => self.edit_file(),
            Action::Edit => self.open_fields(),
            Action::MakeRule => self.open_rule(),
            Action::Help => self.help_open = !self.help_open,
            Action::Quit => {
                if let Some(creating) = &mut self.creating {
                    creating.asked_to_quit = true;
                    let id = creating.id;
                    self.toast(
                        format!("Waiting for GitHub on T{id}. Ctrl+C forces quit. Check GitHub before retrying."),
                        Tone::Info,
                    );
                } else {
                    self.quit = true;
                }
            }
            Action::Back => {
                if self.help_open {
                    self.help_open = false;
                } else if self.detail_open {
                    self.detail_open = false;
                } else if !self.here().search.is_empty() {
                    self.set_search(String::new());
                } else {
                    self.here_mut().temps.clear();
                }
            }
            Action::Plugin(key) => self.press_plugin_key(key),
        }
        self.keep_selection_listed();
    }

    /// Takes one key press, click or paste.
    pub fn handle(&mut self, event: &Event) {
        if self.editing.is_some() {
            return;
        }
        self.take(event);
        self.read_what_is_open();
    }

    fn take(&mut self, event: &Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.notice = None;
                self.key(*key);
            }
            Event::Mouse(mouse) => self.mouse(*mouse),
            Event::Paste(_) if self.confirm.is_some() => {}
            Event::Paste(text) if self.picker.is_some() => {
                if let Some(picker) = &mut self.picker {
                    picker.paste(text);
                }
            }
            Event::Paste(text) if self.neovim_paste(text) => {}
            Event::Paste(text) => {
                if let Some(editor) = &mut self.editor {
                    editor.paste(text);
                } else if self.page.is_none()
                    && let Some(search) = &mut self.repo_search
                {
                    search.paste(text);
                } else if self.searching {
                    let search = self.here().search.clone() + &text.replace(['\n', '\r'], " ");
                    self.set_search(search);
                    self.keep_selection_listed();
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if ctrl && key.code == KeyCode::Char('c') {
            if self
                .creating
                .as_ref()
                .is_some_and(|request| request.asked_to_quit)
            {
                self.quit = true;
                return;
            }
            self.act(Action::Quit);
            return;
        }
        if let Some(editor) = &mut self.editor {
            match editor.key(key) {
                editor::Outcome::Continue => {}
                editor::Outcome::Save => self.save_editor(),
                editor::Outcome::Drop => self.editor = None,
            }
            return;
        }
        if let Some(picker) = &mut self.picker {
            match picker.key(key) {
                picker::Outcome::Continue => {}
                picker::Outcome::Pick(value) => self.picked(value),
                picker::Outcome::Cancel => self.picker = None,
                picker::Outcome::Tab { back } => self.cycle_until(back),
            }
            return;
        }
        if let Some(rule) = &mut self.rule {
            match key.code {
                KeyCode::Esc => self.rule = None,
                KeyCode::Enter => self.save_rule(),
                KeyCode::Char(' ') => rule.toggle(rule.selected),
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => rule.move_by(1),
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => rule.move_by(-1),
                _ => {}
            }
            return;
        }
        if let Some(confirm) = &mut self.confirm {
            match confirm.key(key) {
                confirm::Outcome::Continue => {}
                confirm::Outcome::Yes => self.confirmed(),
                confirm::Outcome::No => self.confirm = None,
            }
            return;
        }
        if self.help_open {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('?' | 'q')) {
                self.help_open = false;
            }
            return;
        }
        if self.page.is_some() {
            if !alt {
                self.page_key(key);
            }
            return;
        }
        if self.repo_search.is_some() {
            self.repo_search_key(key);
            return;
        }
        if self.searching {
            let mut search = self.here().search.clone();
            match key.code {
                KeyCode::Esc => {
                    search.clear();
                    self.searching = false;
                }
                KeyCode::Enter => self.searching = self.search_error.is_some(),
                KeyCode::Backspace => self.searching = search.pop().is_some(),
                KeyCode::Down => self.move_selection(1),
                KeyCode::Up => self.move_selection(-1),
                KeyCode::Char('u') if ctrl => search.clear(),
                KeyCode::Char(c) if !ctrl && !alt => search.push(c),
                _ => {}
            }
            if search != self.here().search {
                self.set_search(search);
            }
            self.keep_selection_listed();
            return;
        }
        if ctrl && !alt && key.code == KeyCode::Char('f') {
            self.act(Action::SearchRepo);
            return;
        }
        if ctrl || alt {
            return;
        }
        if let Some(action) = self.action_for(key.code) {
            self.act(action);
        }
    }

    fn action_for(&self, code: KeyCode) -> Option<Action> {
        let detail = self.detail_open && self.selected().is_some();
        let tab = self.here();
        Self::builtin_action(tab.keys(), code, detail).or_else(|| match code {
            KeyCode::Char(c) => self
                .plugin_keys
                .iter()
                .position(|&(index, ref key)| key.key == c && self.plugin_works_in(index, tab))
                .map(Action::Plugin),
            _ => None,
        })
    }

    fn builtin_action(keys: Keys, code: KeyCode, detail: bool) -> Option<Action> {
        Some(match code {
            KeyCode::Char('j') | KeyCode::Down => Action::Move(1),
            KeyCode::Char('k') | KeyCode::Up => Action::Move(-1),
            KeyCode::PageDown if detail => Action::ScrollDetail(5),
            KeyCode::PageUp if detail => Action::ScrollDetail(-5),
            KeyCode::PageDown => Action::Move(10),
            KeyCode::PageUp => Action::Move(-10),
            KeyCode::Char('g') | KeyCode::Home => Action::First,
            KeyCode::Char('G') | KeyCode::End => Action::Last,
            KeyCode::Enter => Action::ToggleDetail,
            KeyCode::Esc => Action::Back,
            KeyCode::Tab => Action::StepView(1),
            KeyCode::BackTab => Action::StepView(-1),
            KeyCode::Char(c @ '1'..='9') if (c as usize - '1' as usize) < keys.tiles => {
                Action::Tile(c as usize - '1' as usize)
            }
            KeyCode::Char('0') => Action::ShowAll,
            KeyCode::Char('m') => Action::Mine,
            KeyCode::Char('t') if keys.prs => Action::Target,
            KeyCode::Char('l') if keys.issues => Action::Label,
            KeyCode::Char('p') => Action::Preview,
            KeyCode::Char('f') if keys.issues => Action::GoToFix,
            KeyCode::Char('i') if keys.prs => Action::GoToIssue,
            KeyCode::Char('[') => Action::Focus(-1),
            KeyCode::Char(']') => Action::Focus(1),
            KeyCode::Char('v') => Action::Views,
            KeyCode::Char('s') => Action::Sort,
            KeyCode::Char('/') => Action::Search,
            KeyCode::Char('o') => Action::Open,
            KeyCode::Char('y') => Action::Copy,
            KeyCode::Char('r') => Action::Refresh,
            KeyCode::Char('c') if keys.units => Action::AddTodo,
            KeyCode::Char('x') if keys.units => Action::ToggleTodo,
            KeyCode::Char('I') if keys.units => Action::TodoIssue,
            KeyCode::Char('n') => Action::Note,
            KeyCode::Char('a') => Action::Assign,
            KeyCode::Char('u') => Action::ToggleRead,
            KeyCode::Char('e') => Action::Edit,
            KeyCode::Char('R') => Action::MakeRule,
            KeyCode::Char('?') => Action::Help,
            KeyCode::Char('q') => Action::Quit,
            _ => return None,
        })
    }

    fn popup_open(&self) -> bool {
        self.help_open
            || self.editor.is_some()
            || self.picker.is_some()
            || self.confirm.is_some()
            || self.rule.is_some()
            || (self.repo_search.is_some() && self.page.is_none())
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
        if !self.popup_open() && self.neovim_mouse(mouse) {
            return;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self.hits.iter().rev().find(|(area, _)| area.contains(at));
                let Some(&(_, hit)) = hit else { return };
                let now = Instant::now();
                let double = self
                    .last_click
                    .is_some_and(|(then, last)| last == hit && now - then < DOUBLE_CLICK);
                self.last_click = Some((now, hit));
                match hit {
                    Hit::Act(action) => self.act(action),
                    Hit::SearchResult(index) => self.pick_result(index),
                    Hit::Row(number) => {
                        self.select(Id::pr(number));
                        self.detail_open = true;
                        if double {
                            self.open_in_browser();
                        }
                    }
                    Hit::Issue(number) => {
                        self.select(Id::issue(number));
                        self.detail_open = true;
                        if double {
                            self.open_in_browser();
                        }
                    }
                    Hit::Unit(key) => {
                        self.select(Id::unit(key));
                        self.detail_open = true;
                        if double {
                            self.open_in_browser();
                        }
                    }
                    Hit::Editor(hit) => {
                        let outcome = match &mut self.editor {
                            Some(editor) => editor.click(hit),
                            None => editor::Outcome::Continue,
                        };
                        match outcome {
                            editor::Outcome::Continue => {}
                            editor::Outcome::Save => self.save_editor(),
                            editor::Outcome::Drop => self.editor = None,
                        }
                    }
                    Hit::Confirm(confirm::Hit::Yes) => self.confirmed(),
                    Hit::Confirm(confirm::Hit::No) => self.confirm = None,
                    Hit::Rule(rule::RuleHit::Cond(place)) => {
                        if let Some(rule) = &mut self.rule {
                            rule.selected = place;
                            rule.toggle(place);
                        }
                    }
                    Hit::Rule(rule::RuleHit::Save) => self.save_rule(),
                    Hit::Rule(rule::RuleHit::Drop) => self.rule = None,
                    Hit::Pick(place) => {
                        let outcome = match &mut self.picker {
                            Some(picker) => picker.click(place),
                            None => picker::Outcome::Continue,
                        };
                        if let picker::Outcome::Pick(value) = outcome {
                            self.picked(value);
                        }
                    }
                    Hit::Nothing => {}
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = mouse.kind == MouseEventKind::ScrollDown;
                if self.page.is_none()
                    && let Some(search) = &mut self.repo_search
                {
                    search.move_by(if down { 1 } else { -1 });
                    return;
                }
                if let Some(picker) = &mut self.picker {
                    picker.move_by(if down { 1 } else { -1 });
                    return;
                }
                if self.help_open
                    || self.editor.is_some()
                    || self.confirm.is_some()
                    || self.rule.is_some()
                {
                    return;
                }
                if self.page.is_some() && !self.detail_area.is_some_and(|area| area.contains(at)) {
                    self.scroll_page(if down { 3 } else { -3 });
                    return;
                }
                if self.detail_area.is_some_and(|area| area.contains(at)) {
                    self.act(Action::ScrollDetail(if down { 3 } else { -3 }));
                } else {
                    self.act(Action::Move(if down { 1 } else { -1 }));
                }
            }
            _ => {}
        }
    }

    fn hit(&mut self, area: Rect, hit: Hit) {
        if area.width > 0 && area.height > 0 {
            self.hits.push((area, hit));
        }
    }

    /// Draws one frame.
    pub fn render(&mut self, frame: &mut Frame) {
        self.hits.clear();
        self.detail_area = None;
        if self
            .toast
            .as_ref()
            .is_some_and(|t| t.until <= Instant::now())
        {
            self.toast = None;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.until <= Instant::now())
        {
            self.notice = None;
        }
        let p = self.palette;
        let area = frame.area();
        frame.render_widget(Block::new().style(Style::new().bg(p.base).fg(p.text)), area);
        if !self.alone {
            self.regroup();
            let chosen = self.here().selected;
            self.keep_selection_listed();
            if self.page.is_none() && self.here().selected != chosen {
                self.detail_open = false;
                self.opened = None;
            }
        }
        if self.alone || self.page.is_some() {
            self.render_page(frame, area);
        } else {
            self.render_list(frame, area);
        }
        self.popups(frame, area);
    }

    /// Draws the list of the open view, its tiles and its details.
    fn render_list(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        let counts = self.counts();
        let has_tiles = !self.here().tiles.is_empty();
        let tiles = area.width >= TILES_FROM;
        let quiet_tile = area.width >= QUIET_TILE_FROM;
        let problems: Vec<&str> = self
            .rules
            .computed
            .problems()
            .iter()
            .map(|problem| problem.text.as_str())
            .chain(self.here().problem.as_deref())
            .chain(self.problems.iter().map(String::as_str))
            .collect();
        let problem = self
            .error
            .clone()
            .or_else(|| (!problems.is_empty()).then(|| problems.join("; ")));
        let [title, tabs, error, strip, tile_row, main, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(u16::from(problem.is_some())),
            Constraint::Length(u16::from(has_tiles)),
            Constraint::Length(match (has_tiles, tiles) {
                (false, _) => 0,
                (true, true) => 4,
                (true, false) => 1,
            }),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.title_bar(frame, title);
        self.tabs_row(frame, tabs, tiles && !quiet_tile, &counts);
        if let Some(message) = &problem {
            let line = Line::styled(
                truncate(message, (error.width as usize).saturating_sub(2)),
                p.red,
            );
            frame.render_widget(line, error.inner(ratatui::layout::Margin::new(1, 0)));
        }
        if has_tiles {
            self.strip(frame, strip, &counts);
            if tiles {
                self.tiles(frame, tile_row, &counts, quiet_tile);
            } else {
                self.tile_line(frame, tile_row, &counts);
            }
        }

        let detail = self.detail_open && self.selected().is_some();
        let side = detail && area.width >= SIDE_DETAIL_FROM;
        let over = detail && !side;
        let focus = !self.popup_open() && !over && !self.searching;
        let side_width = if side {
            (area.width * 36 / 100).clamp(40, 56)
        } else {
            0
        };
        let [list_area, detail_area] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side_width)]).areas(main);
        let tab = self.here();
        let issues_only = tab.issues && !tab.prs;
        let failed = "Nothing to show. Press r to try again.";
        let reading = |what: &str| {
            Some(if self.error.is_some() {
                failed.to_owned()
            } else {
                format!("Reading {what} from GitHub…")
            })
        };
        let waiting = match &tab.saved {
            Err(e) => Some(format!("This view's filter does not work. {e}")),
            Ok(_) if issues_only && self.issues_read.is_none() => reading("issues"),
            Ok(_) if issues_only && !self.issues_enabled => {
                Some("This repository has issues turned off on GitHub.".to_owned())
            }
            Ok(_) if tab.units && !self.units.is_empty() => None,
            Ok(_) if (tab.prs || tab.units) && self.fetched_at.is_none() => {
                reading("pull requests")
            }
            Ok(_) if tab.units && self.issues_read.is_none() => reading("issues"),
            Ok(_) => None,
        };
        if let Some(message) = waiting {
            let at = Rect {
                y: list_area.y + list_area.height / 2,
                height: 1.min(list_area.height),
                ..list_area
            };
            frame.render_widget(Line::styled(message, p.overlay1).centered(), at);
        } else {
            match self.here().view.layout {
                views::Layout::Table => self.table_view(frame, list_area, focus),
                views::Layout::Stacks => self.stacks(frame, list_area, focus),
            }
        }
        let detail_at = if side {
            Some((detail_area, false))
        } else if over {
            let below_title = Rect {
                y: area.y + 1,
                height: area.height.saturating_sub(2),
                ..area
            };
            Some((below_title, true))
        } else {
            None
        };
        if let Some((at, over)) = detail_at {
            self.details(frame, at, over);
        }
        self.key_bar(frame, keys);
    }

    /// Draws what is open over the list or the page: the list of keys, a note, a question,
    /// a rule or a pick.
    fn popups(&mut self, frame: &mut Frame, area: Rect) {
        let p = self.palette;
        if self.page.is_none()
            && let Some(search) = &mut self.repo_search
        {
            self.hits.push((area, Hit::Nothing));
            search.render(frame, area, &self.repo, &p, &mut self.hits);
            return;
        }
        if self.help_open {
            self.help(frame, area);
        } else if let Some(editor) = &self.editor {
            let (title, about) = self.editor_context(editor);
            let mut hits = Vec::new();
            editor.render(frame, area, &p, &title, about, &mut hits);
            self.hits.push((area, Hit::Nothing));
            self.hits
                .extend(hits.into_iter().map(|(rect, hit)| (rect, Hit::Editor(hit))));
        } else if let Some(confirm) = &self.confirm
            && let Some((title, assignees)) = self.confirm_context(confirm)
            && let Some(confirm) = &mut self.confirm
        {
            let mut hits = Vec::new();
            let popup = confirm.render(
                frame,
                area,
                &p,
                &title,
                &assignees,
                &self.viewer,
                &self.repo,
                &mut hits,
            );
            // A click beside the popup says no.
            self.hits.push((area, Hit::Confirm(confirm::Hit::No)));
            self.hits.push((popup, Hit::Nothing));
            self.hits.extend(
                hits.into_iter()
                    .map(|(rect, hit)| (rect, Hit::Confirm(hit))),
            );
        }
        if self.rule.is_some() {
            self.rule_popup(frame, area);
        }
        self.note_fields();
        if let Some(picker) = &mut self.picker {
            let mut hits = Vec::new();
            let spinner = spinner(self.started);
            picker.render(frame, area, &p, spinner, &mut hits);
            self.hits.push((area, Hit::Nothing));
            self.hits.extend(
                hits.into_iter()
                    .map(|(rect, place)| (rect, Hit::Pick(place))),
            );
        }
    }
}

/// The spinner's frame at this moment, for something that runs since `started`.
fn spinner(started: Instant) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[(started.elapsed().as_millis() / 90) as usize % FRAMES.len()]
}

/// The values of `current` that moved: from the one the list showed `before`, or, for an
/// item it did not show, from the one the inbox saw. Only unread items count, so a change
/// you made, or one read since, is not told.
fn moved(
    before: &HashMap<u64, Seen>,
    current: &[(u64, Seen)],
    changes: &[Change],
    records: &Records,
) -> Vec<Moved> {
    let mut moves = Vec::new();
    for (number, values) in current {
        if !records.is_unread(*number) {
            continue;
        }
        for (key, to) in values {
            let from = match before.get(number) {
                Some(shown) => shown.get(key),
                None => changes
                    .iter()
                    .find(|change| change.number == *number && change.key == *key)
                    .map(|change| &change.from),
            };
            if let Some(from) = from.filter(|&from| from != to) {
                moves.push(Moved {
                    number: *number,
                    key: key.clone(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
        }
    }
    moves
}

/// Whether `plugin`'s keys work in `tab`: it shows a kind of item the plugin acts on. A
/// view of units shows both kinds, as their parts.
fn works_in(plugin: &Plugin, tab: &Tab) -> bool {
    let prs = (tab.prs || tab.units) && plugin.acts_on(Kind::Pr);
    let issues = (tab.issues || tab.units) && plugin.acts_on(Kind::Issue);
    prs || issues
}

/// What the key bar says while a plugin works on a key's action.
fn asking(plugin: &str) -> String {
    format!("Asking {plugin}…")
}

/// Puts `text` on the clipboard with OSC 52, which works over ssh. tmux passes it on when
/// its `set-clipboard` option is on.
fn copy_to_clipboard(text: &str) {
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// How long ago `then` was, in the largest unit that fits: `40 s`, `12 min`, `5 h`, `3 d`.
fn ago(then: Timestamp, now: Timestamp) -> String {
    let seconds = now.duration_since(then).as_secs().max(0);
    match seconds {
        ..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{} h", seconds / 3600),
        _ => format!("{} d", seconds / 86_400),
    }
}

/// The day of `at` in the local time zone, such as `7 Dec`.
fn day(at: Timestamp) -> String {
    at.to_zoned(jiff::tz::TimeZone::system())
        .strftime("%-d %b")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ago_uses_the_largest_unit_that_fits() {
        let now: Timestamp = "2026-12-08T12:00:00Z".parse().unwrap();
        let before = |seconds: i64| now - jiff::SignedDuration::from_secs(seconds);
        assert_eq!(ago(before(40), now), "40 s");
        assert_eq!(ago(before(12 * 60 + 5), now), "12 min");
        assert_eq!(ago(before(5 * 3600), now), "5 h");
        assert_eq!(ago(before(3 * 86_400 + 60), now), "3 d");
        assert_eq!(
            ago(now, before(10)),
            "0 s",
            "a clock that runs behind GitHub's"
        );
    }

    #[test]
    fn an_assignment_shows_at_once_and_a_failure_says_why() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../../tests/fixtures/rocket.json");
        let snapshot = crate::github::parse("acme/rocket", pages, now).unwrap();
        let records =
            std::env::temp_dir().join(format!("gh-tui-unit-assign-{}.json", std::process::id()));
        let mut app = App::new("acme/rocket".to_owned(), &Config::default(), records).unwrap();
        app.set_headless(now);
        app.load(snapshot);
        let toast = |app: &App| app.toast.as_ref().map(|t| t.text.clone());

        app.assigned(103, Ok(vec!["cy".to_owned(), "ann".to_owned()]));
        assert_eq!(app.row(103).unwrap().pr.assignees, ["cy", "ann"]);
        assert_eq!(toast(&app).unwrap(), "Assigned you to #103");
        app.select(Id::pr(103));
        app.ask_to_assign();
        assert!(app.confirm.is_none());
        assert_eq!(toast(&app).unwrap(), "You are already assigned to #103");

        app.assigned(105, Err("gh: Not Found (HTTP 404)".to_owned()));
        assert!(app.row(105).unwrap().pr.assignees.is_empty());
        assert_eq!(
            toast(&app).unwrap(),
            "Could not assign you to #105: gh: Not Found (HTTP 404)"
        );
    }

    #[test]
    fn cached_issues_wait_until_a_view_asks_for_issues_and_never_follow_a_read() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../../tests/fixtures/issues.json");
        let issues = crate::github::parse_issues("acme/rocket", pages, now).unwrap();
        let records =
            std::env::temp_dir().join(format!("gh-tui-unit-cached-{}.json", std::process::id()));
        let mut app = App::new("acme/rocket".to_owned(), &Config::default(), records).unwrap();
        app.set_headless(now);
        let account = crate::cache::Account::new("github.com", "ann");
        let mut cached = Cached::open(std::path::Path::new("/nonexistent"), account, "acme/rocket");
        cached.issues = Some(issues.clone());
        app.load_cached(cached.clone());
        assert!(app.issue_rows.is_empty(), "no view asked for issues yet");
        app.ask_for_issues();
        assert_eq!(app.issue_rows.len(), issues.issues.len());

        let mut app = App::new(
            "acme/rocket".to_owned(),
            &Config::default(),
            app.records_path,
        )
        .unwrap();
        app.set_headless(now);
        app.load_cached(cached);
        let mut read = issues;
        read.issues.truncate(1);
        app.load_issues(read);
        app.ask_for_issues();
        assert_eq!(app.issue_rows.len(), 1, "GitHub's issues stay");
        let _ = std::fs::remove_file(&app.records_path);
    }

    #[test]
    fn i_before_the_issues_are_read_goes_there_once_they_come() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../../tests/fixtures/rocket.json");
        let snapshot = crate::github::parse("acme/rocket", pages, now).unwrap();
        let records =
            std::env::temp_dir().join(format!("gh-tui-unit-jump-{}.json", std::process::id()));
        let mut app = App::new("acme/rocket".to_owned(), &Config::default(), records).unwrap();
        app.set_headless(now);
        app.load(snapshot);
        app.select(Id::pr(108));
        app.act(Action::GoToIssue);
        assert_eq!(app.here().view.name, "issues", "the tab of issues only");
        assert_eq!(app.here().selected, None, "nothing to select yet");

        let pages = include_str!("../../tests/fixtures/issues.json");
        app.load_issues(crate::github::parse_issues("acme/rocket", pages, now).unwrap());
        assert_eq!(app.here().selected, Some(Id::issue(88)));
        assert!(app.detail_open);
    }

    /// An app on the fixture, keeping its records in a file of its own.
    fn fixture_app(name: &str) -> App {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let records =
            std::env::temp_dir().join(format!("gh-tui-unit-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&records);
        let mut app = App::new("acme/rocket".to_owned(), &Config::default(), records).unwrap();
        app.set_headless(now);
        let pages = include_str!("../../tests/fixtures/rocket.json");
        app.load(crate::github::parse("acme/rocket", pages, now).unwrap());
        let pages = include_str!("../../tests/fixtures/issues.json");
        app.load_issues(crate::github::parse_issues("acme/rocket", pages, now).unwrap());
        app
    }

    #[test]
    fn a_status_set_in_gh_tui_is_read_at_once() {
        let mut app = fixture_app("set-here");
        let status = |app: &App| -> String {
            let row = app.issue_row(78).unwrap();
            app.status_id(Item::Issue(row)).unwrap().to_owned()
        };
        assert_eq!(status(&app), "new");
        app.assigned(78, Ok(vec!["ann".to_owned()]));
        assert_eq!(status(&app), "assigned");
        assert!(!app.records.is_unread(78));
        // The next read finds what the assignment made.
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pages = include_str!("../../tests/fixtures/issues.json");
        let mut issues = crate::github::parse_issues("acme/rocket", pages, now).unwrap();
        for issue in &mut issues.issues {
            if issue.number == 78 {
                issue.assignees = vec!["ann".to_owned()];
            }
        }
        app.load_issues(issues);
        assert!(!app.records.is_unread(78), "a change you made");
        assert!(app.notice.is_none());
        let _ = std::fs::remove_file(&app.records_path);
    }

    #[test]
    fn the_notice_goes_after_ten_seconds_or_at_a_key() {
        let mut app = fixture_app("notice");
        let moved = |number: u64, from: &str, to: &str| Moved {
            number,
            key: "status".to_owned(),
            from: from.into(),
            to: to.into(),
        };
        app.tell(vec![moved(101, "not_reviewed", "review_requested")]);
        let until = app.notice.as_ref().unwrap().until;
        assert!(until > Instant::now() + NOTICE - Duration::from_secs(1));
        app.tell(vec![moved(78, "new", "assigned")]);
        assert_eq!(
            app.notice.as_ref().unwrap().moves.len(),
            2,
            "a second read adds"
        );

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(132, 30)).unwrap();
        app.notice.as_mut().unwrap().until = Instant::now() - Duration::from_millis(1);
        terminal.draw(|frame| app.render(frame)).unwrap();
        assert!(app.notice.is_none(), "it ran out");

        app.tell(vec![moved(101, "not_reviewed", "review_requested")]);
        app.handle(&Event::Key(KeyEvent::new(
            KeyCode::Char('j'),
            KeyModifiers::NONE,
        )));
        assert!(app.notice.is_none(), "a key ends it");
        assert_eq!(app.here().view.name, "work");
        assert_eq!(
            app.here().selected,
            Some(Id::unit(Key::GitHub(72))),
            "and does what it does"
        );
        let _ = std::fs::remove_file(&app.records_path);
    }

    #[test]
    fn queued_keys_cannot_hide_the_issue_question_or_abandon_a_draft() {
        let mut app = fixture_app("draft-keys");
        let (records, _) = crate::todo::add(
            &app.records_path,
            "Call cy".into(),
            "private".into(),
            "ann".into(),
            app.now(),
        )
        .unwrap();
        app.take_event(worker::Event::Records(Ok(records)));
        app.select(Id::unit(Key::Todo(1)));
        app.live = true;
        app.editor_command = Some("true".into());
        for key in ['I', '?', 'q', 'I'] {
            app.handle(&Event::Key(KeyEvent::new(
                KeyCode::Char(key),
                KeyModifiers::NONE,
            )));
        }
        assert!(!app.quit && !app.help_open);
        let edit = app.editing.take().unwrap();
        app.run_external(edit);
        assert!(matches!(app.confirm, Some(Confirm::Issue { id: 1, .. })));
        assert!(app.creating.is_none());
        let _ = std::fs::remove_file(&app.records_path);
    }

    #[test]
    fn base64_pads_to_whole_groups() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"https://x"), "aHR0cHM6Ly94");
    }
}
