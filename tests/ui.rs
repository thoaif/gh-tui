//! Drives the TUI with keys and clicks, without a terminal, and reads the screen it draws
//! from the synthetic fixture.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gh_tui::cache::{Account, Cached};
use gh_tui::config::{Config, ReadWhen, Unread};
use gh_tui::fields::{Context, Item, Registry};
use gh_tui::github;
use gh_tui::model::{Found, FoundItem, IssueRef, Issues, Merged, MergedPr, Snapshot, State};
use gh_tui::plugins;
use gh_tui::records::{Kind, Records, Seen};
use gh_tui::ui::App;
use gh_tui::worker::Event as Read;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::{Color, Modifier};

/// Catppuccin Mocha's colors of Not Reviewed and of Author Responded.
const OVERLAY2: Color = Color::Rgb(0x93, 0x99, 0xb2);
const MAUVE: Color = Color::Rgb(0xcb, 0xa6, 0xf7);

struct Screen {
    app: App,
    terminal: Terminal<TestBackend>,
    records: PathBuf,
}

/// The plugins in `tests/fixtures/plugins`.
fn fixture_plugins() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugins")
}

fn fixture_pulls() -> Snapshot {
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    github::parse("acme/rocket", include_str!("fixtures/rocket.json"), now).unwrap()
}

fn fixture_issues() -> Issues {
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    github::parse_issues("acme/rocket", include_str!("fixtures/issues.json"), now).unwrap()
}

fn fixture_merged() -> Merged {
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    github::parse_merged("acme/rocket", include_str!("fixtures/merged.json"), now).unwrap()
}

fn statuses<'a>(
    items: impl Iterator<Item = Item<'a>>,
    records: &Records,
    now: jiff::Timestamp,
) -> Vec<(u64, Seen)> {
    let registry = Registry::new([]);
    let cx = Context {
        viewer: "ann",
        now,
        records,
        marks: Vec::new(),
    };
    let keys = ["status".to_owned()];
    let seen = items.map(|item| (item.number().unwrap(), registry.seen(&keys, item, &cx)));
    seen.collect()
}

const LIST: &str = r#"
[view.list]
filter = "is:pr -is:draft"
columns = [
  "number", "plugin.*", "title", "status", "notes", "author", "base", "reviewed_by",
  "requested", "assignees", "updated",
]
drop = ["assignees", "requested", "reviewed_by", "author", "base", "notes"]
sort = "number"
tiles = "status"
"#;

fn with_list(config: &Config) -> Config {
    let mut config = config.clone();
    if !config.view.0.iter().any(|(name, _)| name == "list") {
        let mut list: Config = toml::from_str(LIST).unwrap();
        config.view.0.append(&mut list.view.0);
    }
    config
}

impl Screen {
    /// A screen on the List view.
    fn new(name: &str, width: u16, height: u16) -> Self {
        Self::build(name, width, height, None)
    }

    /// A screen with the plugins in `plugins`.
    fn with_plugins(name: &str, width: u16, height: u16, plugins: &Path) -> Self {
        Self::build(name, width, height, Some(plugins))
    }

    /// A screen whose records file holds `records` from the start.
    fn with_records(name: &str, width: u16, height: u16, records: &Records) -> Self {
        Self::build_with(name, width, height, None, Some(records), &Config::default())
    }

    fn with_config(name: &str, width: u16, height: u16, config: &Config) -> Self {
        Self::build_with(name, width, height, None, None, config)
    }

    fn build(name: &str, width: u16, height: u16, plugins: Option<&Path>) -> Self {
        Self::build_with(name, width, height, plugins, None, &Config::default())
    }

    fn build_with(
        name: &str,
        width: u16,
        height: u16,
        plugins: Option<&Path>,
        kept: Option<&Records>,
        config: &Config,
    ) -> Self {
        let config = with_list(config);
        let mut screen = Self::opening(name, width, height, plugins, kept, &config);
        screen.open("list");
        screen
    }

    /// A screen as gh-tui opens, on its first tab.
    fn opening(
        name: &str,
        width: u16,
        height: u16,
        plugins: Option<&Path>,
        kept: Option<&Records>,
        config: &Config,
    ) -> Self {
        let records =
            std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&records);
        if let Some(kept) = kept {
            Records::update(&records, |records| *records = kept.clone()).unwrap();
        }
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let mut app = App::new("acme/rocket".to_owned(), config, records.clone()).unwrap();
        app.set_headless(now);
        if let Some(dir) = plugins {
            let (plugins, problems) = plugins::load(dir, &config.plugin);
            app.use_plugins(plugins, problems);
        }
        app.load(fixture_pulls());
        app.load_issues(fixture_issues());
        app.load_merged(fixture_merged(), Vec::new());
        let thread =
            github::parse_thread("acme/rocket", 88, include_str!("fixtures/issue-88.json"))
                .unwrap();
        app.show_thread(88, thread);
        let conversation =
            github::parse_conversation("acme/rocket", 104, include_str!("fixtures/pull-104.json"))
                .unwrap();
        app.show_conversation(104, conversation);
        let mut screen = Self {
            app,
            terminal: Terminal::new(TestBackend::new(width, height)).unwrap(),
            records,
        };
        screen.draw();
        screen
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.terminal.draw(|frame| app.render(frame)).unwrap();
    }

    fn send(&mut self, event: Event) {
        self.app.handle(&event);
        self.draw();
    }

    fn press(&mut self, code: KeyCode) {
        self.send(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    fn keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    fn open(&mut self, view: &str) {
        self.keys(&format!("v{view}"));
        self.press(KeyCode::Enter);
    }

    fn click(&mut self, (column, row): (u16, u16)) {
        self.send(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }));
    }

    /// The screen as lines, one cell to a character.
    fn lines(&self) -> Vec<String> {
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_owned())
                    .collect()
            })
            .collect()
    }

    fn text(&self) -> String {
        self.lines().join("\n")
    }

    /// The numbers of the rows with the unread dot, which has a cell of its own after the
    /// selection bar.
    fn unread(&self) -> Vec<u64> {
        self.lines()
            .iter()
            .filter_map(|line| {
                let mut chars = line.chars().skip(2);
                if chars.next() != Some('●') {
                    return None;
                }
                let number: String = chars
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(char::is_ascii_digit)
                    .collect();
                number.parse().ok()
            })
            .collect()
    }

    fn read(&mut self, snapshot: Snapshot) {
        self.app.load(snapshot);
        self.draw();
    }

    fn read_issues(&mut self, issues: Issues) {
        self.app.load_issues(issues);
        self.draw();
    }

    fn has(&self, needle: &str) -> bool {
        self.text().contains(needle)
    }

    fn color(&self, needle: &str) -> Color {
        let (x, y) = self.find(needle);
        self.terminal.backend().buffer()[(x, y)].fg
    }

    fn underlined_on_row(&self, needle: &str) -> String {
        let (_, y) = self.find(needle);
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|x| &buffer[(x, y)])
            .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
            .map(|cell| cell.symbol())
            .collect()
    }

    /// Where `needle` first shows, as a column and a row.
    fn find(&self, needle: &str) -> (u16, u16) {
        for (y, line) in self.lines().iter().enumerate() {
            if let Some(i) = line.find(needle) {
                let x = line[..i].chars().count();
                return (x as u16, y as u16);
            }
        }
        panic!("{needle:?} is not on the screen:\n{}", self.text());
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.records);
    }
}

#[test]
fn a_wide_screen_shows_five_tiles_every_column_and_details_beside_the_list() {
    let mut screen = Screen::new("wide", 180, 40);
    for tile in [
        "Not Reviewed",
        "Review Requested",
        "Changes Requested",
        "Author Responded",
        "Reviewed",
    ] {
        assert!(screen.has(tile), "{tile}");
    }
    for heading in [
        "Notes",
        "Author",
        "Target",
        "Reviewed by",
        "Requested",
        "Assignees",
    ] {
        assert!(screen.has(heading), "{heading}");
    }
    assert!(screen.has(" 13 of 13 "), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "));
    assert!(
        screen.has(" Pull requests "),
        "the list stays beside the details"
    );
}

#[test]
fn a_narrow_screen_folds_the_tiles_and_covers_the_list_with_details() {
    let mut screen = Screen::new("narrow", 80, 24);
    assert!(screen.has(" 4 Not reviewed "), "{}", screen.text());
    assert!(screen.has(" 2 Responded "));
    assert_eq!(
        screen.color("2 Responded"),
        MAUVE,
        "in the color of Author Responded"
    );
    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "));
    assert!(!screen.has(" Pull requests "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    assert!(screen.has(" Pull requests "));
}

#[test]
fn stacks_draw_the_fusion_chain_as_a_tree() {
    let mut screen = Screen::new("stacks", 132, 36);
    screen.open("stacks");
    assert!(screen.has("    #107 Stage 1"), "{}", screen.text());
    assert!(screen.has("├─#108"));
    assert!(screen.has("│ └─#109"));
    assert!(screen.has("└─#110"));
    assert!(screen.has("Review Requested"), "the status by name");
    assert!(screen.has("release/1.x"));
    // j moves through the stacks in their order: 107 is first, then 108.
    screen.keys("gj");
    screen.press(KeyCode::Enter);
    assert!(screen.has("Stage 2: fuse the IMU"), "{}", screen.text());
    assert!(screen.has("based on #107"));
}

#[test]
fn a_status_key_filters_the_list_and_esc_clears_it() {
    let mut screen = Screen::new("filter", 132, 36);
    screen.keys("3");
    assert!(screen.has(" 2 of 13 "), "{}", screen.text());
    assert!(screen.has("Split the guidance loop"));
    screen.press(KeyCode::Esc);
    assert!(screen.has(" 13 of 13 "));
}

#[test]
fn search_narrows_the_list_as_it_is_typed() {
    let mut screen = Screen::new("search", 132, 36);
    screen.keys("/fus");
    assert!(screen.has("/fus"));
    assert!(screen.has(" 4 of 4 "), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(screen.has("fus"), "the search stays as a chip");
    screen.press(KeyCode::Esc);
    assert!(screen.has(" 13 of 13 "));
}

#[test]
fn search_marks_whole_characters_in_the_original_title() {
    for (title, query, expected) in [
        ("ΟΣ test", "test ος", "ΟΣtest"),
        ("İİ\u{212a}ab", "ka", "\u{212a}a"),
        ("Fix \u{212a} bug", "bug", "bug"),
        ("İssue", "i", "İ"),
        ("Fix \u{212a} cafe\u{301}", "cafe", "cafe\u{301}"),
        ("İssue", "i \u{307}s", "İs"),
        ("abcdef", "abc bcd", "abc"),
    ] {
        let mut screen = Screen::new("search-title", 132, 36);
        let mut pulls = fixture_pulls();
        pulls.prs[0].title = title.to_owned();
        screen.read(pulls);
        screen.keys(&format!("/{query}"));

        let marked = screen.underlined_on_row(title);
        assert_eq!(marked, expected, "searching for {query:?} in {title:?}");
    }
}

#[test]
fn clicking_a_tile_filters_and_clicking_a_row_opens_details() {
    let mut screen = Screen::new("click", 132, 36);
    let tile = screen.find("Changes Requested");
    screen.click(tile);
    assert!(screen.has(" 2 of 13 "), "{}", screen.text());
    let row = screen.find("Split the guidance loop");
    screen.click(row);
    assert!(screen.has(" Details "));
    assert!(screen.has("asked for changes on"));
}

#[test]
fn a_note_written_in_the_popup_is_saved_to_the_records_file() {
    let mut screen = Screen::new("note", 132, 36);
    // 101, 102, 103, 104.
    screen.keys("jjj");
    screen.keys("n");
    assert!(screen.has(" Note on #104 "), "{}", screen.text());
    assert!(
        screen.has("ctrl+s save   esc drop"),
        "the note has the keys"
    );
    screen.keys("Fixed.");
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    assert!(screen.has("Saved the note on #104"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.records[&104].note, "Fixed.");
    assert!(screen.has("Notes ─"), "{}", screen.text());
    assert!(screen.has("Fixed."), "the details show it");
    assert!(screen.has("noted"), "and the Notes column");
}

#[test]
fn a_asks_before_assigning_you_and_only_a_yes_assigns() {
    let mut screen = Screen::new("assign", 132, 36);
    // 101, 102, 103.
    screen.keys("jj");
    let ask = |screen: &mut Screen| {
        screen.keys("a");
        assert!(screen.has(" Assign #103 "), "{}", screen.text());
    };
    ask(&mut screen);
    assert!(screen.has("Assign ann to #103 on GitHub?"));
    assert!(screen.has("Split the guidance loop into stages"));
    assert!(screen.has("Assigned now: nobody"));
    assert!(screen.has("y/enter assign   n/esc cancel"), "the key bar");

    screen.keys("n");
    assert!(!screen.has(" Assign #103 "), "n says no");
    assert!(!screen.has(" Note on #103 "), "and writes no note");
    assert!(!screen.has("Assigning"));
    ask(&mut screen);
    screen.press(KeyCode::Esc);
    assert!(!screen.has(" Assign #103 "), "esc says no");
    ask(&mut screen);
    screen.keys("jko");
    assert!(screen.has(" Assign #103 "), "other keys do nothing");
    screen.keys("q");
    assert!(
        !screen.app.quit_requested(),
        "q says no instead of quitting"
    );
    assert!(!screen.has(" Assign #103 "));
    ask(&mut screen);
    screen.click((0, 0));
    assert!(!screen.has(" Assign #103 "), "a click beside it says no");
    assert!(!screen.has("Assigning"));

    ask(&mut screen);
    screen.keys("y");
    assert!(!screen.has(" Assign #103 "));
    assert!(screen.has("Assigning you to #103…"), "{}", screen.text());
}

#[test]
fn enter_or_a_click_on_assign_says_yes() {
    let mut screen = Screen::new("assign-yes", 132, 36);
    screen.keys("jja");
    screen.press(KeyCode::Enter);
    assert!(screen.has("Assigning you to #103…"), "{}", screen.text());
    let mut screen = Screen::new("assign-click", 132, 36);
    screen.keys("jja");
    let yes = screen.find("y assign");
    screen.click(yes);
    assert!(screen.has("Assigning you to #103…"), "{}", screen.text());
}

#[test]
fn a_does_not_ask_about_a_pull_request_you_are_assigned_to() {
    let mut screen = Screen::new("assigned", 132, 36);
    // 101 to 106.
    screen.keys("jjjjj");
    screen.keys("a");
    assert!(!screen.has(" Assign #106 "), "{}", screen.text());
    assert!(screen.has("You are already assigned to #106"));
}

#[test]
fn q_quits_but_is_typed_into_the_search() {
    let mut screen = Screen::new("quit", 100, 30);
    screen.keys("/q");
    assert!(!screen.app.quit_requested());
    screen.press(KeyCode::Esc);
    screen.keys("q");
    assert!(screen.app.quit_requested());
}

#[test]
fn no_screen_size_breaks_any_view() {
    let widths = [
        1, 2, 3, 5, 8, 12, 20, 40, 64, 80, 105, 106, 109, 110, 126, 127, 200,
    ];
    let heights = [1, 2, 3, 4, 6, 8, 12, 24, 50];
    let issues = |s: &mut Screen| s.open("issues");
    let work = |s: &mut Screen| s.open("work");
    let states: [&dyn Fn(&mut Screen); 33] = [
        &|_| {},
        &|s| s.press(KeyCode::Enter),
        &|s| s.open("stacks"),
        &|s| s.open("inbox"),
        &|s| s.open("mine"),
        &|s| {
            s.open("mine");
            s.press(KeyCode::Enter);
        },
        &|s| s.keys("v"),
        &|s| s.keys("s"),
        &|s| s.keys("/label:"),
        &|s| s.keys("/is:issue"),
        &|s| s.keys("?"),
        &|s| s.keys("n"),
        &|s| s.keys("/zzz"),
        &|s| s.keys("p"),
        &|s| s.keys("jjjp"),
        &|s| s.keys("jjjpzG"),
        &|s| s.keys("jja"),
        &|s| issues(s),
        &|s| {
            issues(s);
            s.keys("jjjjj");
            s.press(KeyCode::Enter);
        },
        &|s| {
            issues(s);
            s.keys("n");
        },
        &|s| {
            issues(s);
            s.keys("?");
        },
        &|s| {
            issues(s);
            s.keys("jjjjjp");
        },
        &|s| {
            issues(s);
            s.keys("s");
        },
        &|s| work(s),
        &|s| {
            work(s);
            s.keys("jjjjj");
            s.press(KeyCode::Enter);
        },
        &|s| {
            work(s);
            s.keys("jjjjj]");
        },
        &|s| {
            work(s);
            s.keys("8");
            s.press(KeyCode::Enter);
        },
        &|s| {
            work(s);
            s.keys("?");
        },
        &|s| s.open("my move"),
        &|s| s.keys("Ge"),
        &|s| {
            s.keys("Ge");
            s.press(KeyCode::Down);
            s.press(KeyCode::Down);
            s.press(KeyCode::Enter);
            s.keys("R");
        },
        &|s| {
            issues(s);
            s.keys("jjje");
        },
        &|s| {
            work(s);
            s.keys("jjjjj]e");
        },
    ];
    let plugins = fixture_plugins();
    for (i, state) in states.iter().enumerate() {
        for (j, plugins) in [None, Some(plugins.as_path())].into_iter().enumerate() {
            let mut screen = Screen::build(&format!("sizes-{i}-{j}"), 132, 36, plugins);
            state(&mut screen);
            for &width in &widths {
                for &height in &heights {
                    screen.terminal.backend_mut().resize(width, height);
                    screen
                        .terminal
                        .resize(ratatui::layout::Rect::new(0, 0, width, height))
                        .unwrap();
                    screen.draw();
                }
            }
        }
    }
}

#[test]
fn a_plugin_marks_its_column_and_fills_a_row_of_the_details() {
    let mut screen = Screen::with_plugins("plugin-show", 132, 36, &fixture_plugins());
    assert!(screen.has("#    F  Title"), "{}", screen.text());
    assert!(
        screen.has("101  »  Parse launch windows"),
        "{}",
        screen.text()
    );
    assert!(screen.has("102  !  Retry telemetry"));
    assert!(screen.has("103     Split the guidance loop"), "no mark");
    assert!(
        screen.has("p page   n note   h fake   w fake   e edit   a assign   u unread"),
        "the key bar has the plugin's key after the note's"
    );
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("fake        » Tab 3 · agent working"),
        "{}",
        screen.text()
    );
    screen.keys("j");
    assert!(screen.has("fake        ! Waiting on you"));
    screen.keys("j");
    assert!(
        !screen.has("fake        "),
        "#103 has nothing from the plugin"
    );
    screen.press(KeyCode::Esc);
    screen.open("stacks");
    let marked = screen.find("» #101 Parse launch windows");
    assert_eq!(
        screen.find("#107 Stage 1").0,
        marked.0 + 2,
        "the numbers line up"
    );
    screen.keys("?");
    assert!(screen.has("Poke the fake plugin"));
}

#[test]
fn a_plugin_key_sends_the_selected_pull_request_and_keeps_what_comes_back() {
    let mut screen = Screen::with_plugins("plugin-key", 132, 36, &fixture_plugins());
    screen.keys("h");
    assert!(screen.has("Done: poke"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("fake", 101).unwrap();
    assert_eq!(request["protocol"], 1);
    assert_eq!(request["repo"], "acme/rocket");
    assert_eq!(request["action"], "poke");
    let pr = &request["prs"][0];
    assert_eq!(pr["pr"]["number"], 101);
    assert_eq!(pr["pr"]["status"], "Not Reviewed");
    assert_eq!(pr["data"], serde_json::Value::Null, "nothing kept yet");
    screen.keys("h");
    let records = Records::load(&screen.records).unwrap();
    let again = records.plugin_data("fake", 101).unwrap();
    assert_eq!(
        again["prs"][0]["data"]["action"], "poke",
        "the second call is sent what the first kept"
    );
}

#[test]
fn a_plugin_that_takes_a_key_of_gh_tuis_loses_it_and_says_so() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-clash-{}", std::process::id()));
    let folder = dir.join("clash");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "clash", "run": ["true"], "keys": [
            {"key": "n", "action": "note", "help": "Not this one"},
            {"key": "u", "action": "u", "help": "Nor this, which came later"},
            {"key": "v", "action": "v", "help": "Nor the views"},
            {"key": "s", "action": "s", "help": "Nor the sort"},
            {"key": "]", "action": "]", "help": "Nor the focus"},
            {"key": "e", "action": "e", "help": "Nor the fields"},
            {"key": "R", "action": "R", "help": "Nor the rules"},
            {"key": "z", "action": "z", "help": "This one"}]}"#,
    )
    .unwrap();
    let mut screen = Screen::with_plugins("plugin-clash", 260, 36, &dir);
    assert!(
        screen.has("plugin clash: the key n is gh-tui's"),
        "{}",
        screen.text()
    );
    assert!(screen.has("plugin clash: the key u is gh-tui's"));
    assert!(screen.has("plugin clash: the key v is gh-tui's"));
    assert!(screen.has("plugin clash: the key s is gh-tui's"));
    assert!(screen.has("plugin clash: the key ] is gh-tui's"));
    assert!(screen.has("plugin clash: the key e is gh-tui's"));
    assert!(screen.has("plugin clash: the key R is gh-tui's"));
    assert!(screen.has("z clash"));
    screen.keys("n");
    assert!(screen.has(" Note on #101 "), "n still writes a note");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_may_use_any_mark_one_cell_wide() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-marks-{}", std::process::id()));
    let folder = dir.join("marks");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "marks", "heading": "M", "run": ["sh", "-c",
            "cat >/dev/null; printf '{\"show\": {\"101\": {\"mark\": \"○\"}}}'"]}"#,
    )
    .unwrap();
    let screen = Screen::with_plugins("plugin-marks", 132, 36, &dir);
    assert!(
        screen.has("101  ○  Parse launch windows"),
        "{}",
        screen.text()
    );
    assert!(!screen.has("plugin marks"), "no complaint");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_can_ask_which_one_and_is_sent_the_pick() {
    let mut screen = Screen::with_plugins("plugin-pick", 132, 36, &fixture_plugins());
    screen.keys("w");
    assert!(screen.has(" Workspace for #101 "), "{}", screen.text());
    assert!(screen.has("❯ "), "the search bar is on top");
    assert!(screen.has("4/4"), "{}", screen.text());
    // Labels line up, and the detail follows two columns after the longest.
    assert!(screen.has(&format!("ground{}local", " ".repeat(16))));
    assert!(
        screen.has(&format!("rocket{}lab", " ".repeat(16))),
        "lab's items loaded"
    );
    assert!(screen.has("✗ farm did not answer"), "{}", screen.text());
    assert!(screen.has("↑/↓ move"), "the key bar says how to pick");

    // Letters are typed into the search, not taken as keys.
    screen.keys("lab");
    assert!(screen.has("❯ lab"));
    assert!(screen.has("2/4"), "{}", screen.text());
    assert!(!screen.has("ground "));
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Enter);
    assert!(!screen.has(" Workspace for #101 "));
    assert!(screen.has("Done: chosen"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("fake", 101).unwrap();
    assert_eq!(request["action"], "chosen");
    assert_eq!(request["prs"][0]["pr"]["number"], 101);
    assert_eq!(request["picked"]["workspace"], "w3");
    assert_eq!(request["picked"]["machine"], "lab");

    screen.keys("w");
    screen.press(KeyCode::Esc);
    assert!(!screen.has(" Workspace for #101 "), "esc cancels");

    screen.keys("w");
    let item = screen.find(&format!("rocket{}local", " ".repeat(16)));
    screen.click(item);
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("fake", 101).unwrap();
    assert_eq!(request["picked"]["workspace"], "w2", "a click picks");
    assert_eq!(request["picked"].get("machine"), None);
}

#[test]
fn a_pick_opens_at_once_and_what_it_loads_joins_as_it_comes() {
    let mut screen = Screen::with_plugins("plugin-load", 132, 36, &fixture_plugins());
    screen.app.start_plugins();
    let lab = format!("rocket{}lab", " ".repeat(16));
    let wait_for = |screen: &mut Screen, ready: &dyn Fn(&Screen) -> bool| {
        let started = std::time::Instant::now();
        while !ready(screen) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "{}",
                screen.text()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            screen.app.take_events();
            screen.draw();
        }
    };
    screen.keys("w");
    wait_for(&mut screen, &|s| s.has(" Workspace for #101 "));
    // lab takes 0.3 s, and its load started when the picker opened.
    assert!(
        screen.has("ground"),
        "this machine's items are there at once"
    );
    assert!(!screen.has(&lab), "{}", screen.text());
    assert!(screen.has(" lab "), "lab is loading, with a spinner");
    wait_for(&mut screen, &|s| s.has(&lab));
    assert!(screen.has("4/4"), "{}", screen.text());
    assert!(screen.has("✗ farm did not answer"));
}

/// A folder with plugin `both`, which acts on issues as well as pull requests. `show`
/// marks issue #88 and pull request #101, and keeps the request it was sent under #2.
/// `poke` keeps the request it was sent under #1.
fn plugin_for_both(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}", std::process::id()));
    let folder = dir.join("both");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "both", "heading": "B", "run": ["sh", "./both.sh"],
            "kinds": ["pr", "issue"],
            "keys": [{"key": "h", "action": "poke", "help": "Poke both kinds"}]}"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("both.sh"),
        r#"case "$1" in
show)
  printf '%s' '{"show": {
    "88": {"mark": "»", "color": "yellow", "line": "Tab 9 · agent working"},
    "101": {"mark": "!", "color": "red", "line": "Waiting on you"}}, "data": {"2": '
  cat
  printf '}}'
  ;;
poke)
  printf '{"message": "Done: poke", "tone": "good", "data": {"1": '
  cat
  printf '}}'
  ;;
esac"#,
    )
    .unwrap();
    dir
}

#[test]
fn list_and_the_tui_share_status_but_never_store_a_live_report() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;

    let dir = reports("live-list");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        r#"
        [field.report]
        options = ["bad"]
        rules = [{ when = "plugin.tests.result:failed", then = "bad" }]
        [view.failures]
        filter = "is:pr report:bad"
    "#,
    )
    .unwrap();
    let config = Config::load(Some(&path)).unwrap();
    let records = dir.join("gh-tui/acme/rocket.json");
    let mut app = App::new("acme/rocket".into(), &config, records.clone()).unwrap();
    let (plugins, problems) = plugins::load(&dir, &config.plugin);
    app.use_plugins(plugins, problems);
    app.load(fixture_pulls());
    let before = Records::load(&records).unwrap();
    assert_eq!(before.inbox[&102].seen["status"], "review_requested");
    let gh = dir.join("gh");
    std::fs::write(&gh, "#!/bin/sh\ncat tests/fixtures/rocket.json\n").unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut list = Command::new(env!("CARGO_BIN_EXE_gh-tui"));
    list.env(
        "PATH",
        std::env::join_paths(
            std::iter::once(dir.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap(),
    )
    .env("XDG_DATA_HOME", &dir)
    .args(["-R", "acme/rocket", "--config"])
    .arg(&path)
    .args(["list", "--json"]);
    for reply in [
        "{\"show\":{\"102\":{\"fields\":{\"result\":\"passed\"}}}}",
        "{}",
    ] {
        std::fs::write(dir.join("tests/reply"), reply).unwrap();
        app.load(fixture_pulls());
        let output = list.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(Records::load(&records).unwrap(), before);
    }
    let output = list.args(["--view", "failures"]).output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("live plugin"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn show_every_updates_unit_rules_tiles_and_selection_without_changing_the_inbox() {
    let dir = reports("live-units");
    let config = config(
        r#"
        [views]
        order = ["triage"]
        [field.alert]
        on = "unit"
        options = ["broken"]
        rules = [{ when = "pr.plugin.tests.result:failed pr.draft:no issue.plugin.tests.running:yes", then = "broken" }]
        [view.triage]
        filter = "is:unit alert:broken"
        columns = ["refs", "title", "alert"]
        tiles = "alert"
        badge = "pr.plugin.tests.failures:>=10"
    "#,
    );
    gh_tui::views::check(&config).unwrap();
    let mut screen = Screen::opening("live-units", 98, 24, None, None, &config);
    let before = Records::load(&screen.records).unwrap();
    let (mut plugins, problems) = plugins::load(&dir, &config.plugin);
    plugins[0].show_every = Some(std::time::Duration::ZERO);
    screen.app.use_plugins(plugins, problems);
    screen.draw();
    assert_eq!(unit_keys(&screen), [95], "{}", screen.text());
    assert!(
        screen.has("1 broken") && screen.has("Triage 1"),
        "{}",
        screen.text()
    );
    let reply = dir.join("tests/reply");
    for (fields, broken) in [
        (serde_json::json!({"result":"passed"}), false),
        (serde_json::json!({"result":"failed"}), true),
        (serde_json::json!({}), false),
    ] {
        let show = serde_json::json!({"show": {
            "102": {"fields": fields}, "95": {"fields": {"running": true}}
        }});
        std::fs::write(&reply, show.to_string()).unwrap();
        screen.app.take_events();
        screen.draw();
        assert!(!screen.has("Triage 1"), "the omitted count was cleared");
        if broken {
            assert_eq!(unit_keys(&screen), [95]);
            assert!(screen.has("▌"), "the row is selected when it returns");
        } else {
            assert!(
                unit_keys(&screen).is_empty() && screen.has("0 broken"),
                "{}",
                screen.text()
            );
        }
    }
    screen.read(fixture_pulls());
    assert_eq!(Records::load(&screen.records).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_push_drops_the_old_report_and_its_late_reply_even_if_the_new_show_fails() {
    let dir = reports("live-push");
    let folder = dir.join("tests");
    let config = config(
        r#"
        [views]
        order = ["reports"]
        [view.reports]
        filter = "has:plugin.tests.summary"
        columns = ["number", "plugin.tests.summary"]
    "#,
    );
    let mut screen = Screen::opening("live-push", 132, 22, Some(&dir), None, &config);
    assert!(screen.has("12 failures"));
    std::fs::write(
        folder.join("reports.sh"),
        r#"
        cd "$GH_TUI_PLUGIN_DIR"
        cat > request
        if grep -q new-commit request; then echo 'report offline' >&2; exit 1; fi
        touch started
        while [ ! -e release ]; do sleep 0.01; done
        echo '{"data":{"102":"old pass"},"show":{"102":{"fields":{"summary":"old pass"}},
                       "101":{"fields":{"summary":"unchanged"}},
                       "95":{"fields":{"summary":"issue report"}}}}'
    "#,
    )
    .unwrap();
    screen.app.start_plugins();
    screen.read(fixture_pulls());
    let started = std::time::Instant::now();
    while !folder.join("started").exists() {
        assert!(started.elapsed().as_secs() < 5);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut next = fixture_pulls();
    next.prs[1].head_oid = "new-commit".into();
    screen.read(next);
    std::fs::write(folder.join("release"), "").unwrap();
    assert!(
        !screen.has("12 failures"),
        "clear the previous head at once"
    );
    while !screen.has("report offline") {
        assert!(started.elapsed().as_secs() < 5, "{}", screen.text());
        std::thread::sleep(std::time::Duration::from_millis(5));
        screen.app.take_events();
        screen.draw();
        assert!(!screen.has("old pass"), "{}", screen.text());
    }
    assert!(
        screen.has("unchanged") && screen.has("issue report"),
        "{}",
        screen.text()
    );
    assert_eq!(
        Records::load(&screen.records)
            .unwrap()
            .plugin_data("tests", 102),
        None
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_report_plugin_names_the_field_and_leaves_other_tabs_usable() {
    let config = config(
        r#"
        [views]
        order = ["failures", "issues"]
        [view.failures]
        filter = "is:pr plugin.tests.result:failed"
    "#,
    );
    let mut screen = Screen::opening("no-reports", 88, 18, None, None, &config);
    assert!(screen.has("plugin.tests.result"), "{}", screen.text());
    screen.press(KeyCode::Tab);
    assert!(screen.has(" 15 of 15 "), "{}", screen.text());
}

#[test]
fn a_refresh_keeps_the_selection_when_another_plugin_now_matches_the_row() {
    let dir = reports("live-batch");
    let other = dir.join("z");
    std::fs::create_dir(&other).unwrap();
    std::fs::copy(dir.join("tests/reports.sh"), other.join("reports.sh")).unwrap();
    std::fs::write(
        other.join("plugin.json"),
        r#"{
        "protocol": 1, "name": "z", "run": ["sh", "./reports.sh"],
        "fields": {"running": {"type":"yes/no"}}
    }"#,
    )
    .unwrap();
    let config = config(
        r#"
        [views]
        order = ["reports"]
        [field.alert]
        options = ["check"]
        rules = [
            { when = "plugin.tests.result:failed", then = "check" },
            { when = "is:plugin.z.running", then = "check" },
        ]
        [view.reports]
        filter = "is:pr alert:check"
        columns = ["number", "title"]
        sort = "number"
    "#,
    );
    std::fs::write(other.join("reply"), "{}").unwrap();
    let mut screen = Screen::opening("live-batch", 100, 18, None, None, &config);
    let (mut plugins, problems) = plugins::load(&dir, &config.plugin);
    for plugin in &mut plugins {
        plugin.show_every = Some(std::time::Duration::ZERO);
    }
    screen.app.use_plugins(plugins, problems);
    screen.draw();
    assert!(screen.selected().contains("101"), "{}", screen.text());
    std::fs::write(
        dir.join("tests/reply"),
        r#"{"show":{"102":{"fields":{"result":"failed"}}}}"#,
    )
    .unwrap();
    std::fs::write(
        other.join("reply"),
        r#"{"show":{"101":{"fields":{"running":true}}}}"#,
    )
    .unwrap();
    screen.app.take_events();
    screen.draw();
    assert!(screen.selected().contains("101"), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bad_report_fields_explain_the_error_on_their_own_tab() {
    let dir = reports("live-badges");
    let config = config(
        r#"
        [views]
        order = ["badges", "tiles", "ranking", "summary", "issues"]
        [view.badges]
        filter = "is:pr"
        badge = "plugin.tests.result:failde"
        [view.tiles]
        filter = "is:pr"
        tiles = "plugin.tests.failures"
        [view.ranking]
        filter = "is:pr"
        sort = "-plugin.tests.failurs"
        [view.summary]
        filter = "is:pr"
        columns = ["number", "plugin.tests.sumary"]
    "#,
    );
    gh_tui::views::check(&config).unwrap();
    let mut screen = Screen::opening("live-badges", 98, 18, Some(&dir), None, &config);
    for reason in [
        "failde",
        "plugin.tests.failures",
        "plugin.tests.failurs",
        "plugin.tests.sumary",
    ] {
        assert!(screen.has(reason), "expected {reason} in {}", screen.text());
        screen.press(KeyCode::Tab);
    }
    assert!(!screen.has("plugin.tests."), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn live_plugin_fields_filter_sort_and_draw_alongside_marks() {
    let dir = reports("live-table");
    let config = config(
        r#"
        [views]
        order = ["failures", "passing"]
        [view.failures]
        filter = "is:pr plugin.tests.result:failed plugin.tests.failures:>1"
        columns = ["number", "plugin.*", "plugin.tests.failures", "plugin.tests.summary"]
        sort = "-plugin.tests.failures"
        tiles = ["plugin.tests.result", "plugin.tests.running"]
        badge = "is:plugin.tests.running"
        [view.passing]
        filter = "is:pr plugin.tests.result:passed"
        columns = ["number", "plugin.tests.failures"]
    "#,
    );
    gh_tui::views::check(&config).unwrap();
    let mut screen = Screen::opening("live-table", 146, 26, Some(&dir), None, &config);
    assert!(screen.has("Failures 1"), "{}", screen.text());
    assert!(screen.has(" 2 of 2 "), "{}", screen.text());
    assert!(screen.find("12 failures").1 < screen.find(" 2 failures").1);
    assert!(screen.has("102  !"), "{}", screen.text());
    assert_eq!(screen.text().matches("Summary").count(), 1);
    assert!(screen.has("Running"));
    screen.keys("3");
    assert!(
        screen.has(" 1 of 2 ") && screen.has("12 failures"),
        "{}",
        screen.text()
    );
    screen.keys("h");
    assert!(
        screen.has("12 failures"),
        "a key's mark update keeps the fields"
    );
    let request: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("tests/request")).unwrap()).unwrap();
    assert_eq!(request["prs"][0]["pr"]["number"], 102);
    assert_eq!(
        request["prs"][0]["pr"]["head_oid"],
        fixture_pulls().prs[1].head_oid
    );
    screen.press(KeyCode::Tab);
    assert!(
        screen.selected().split_whitespace().any(|cell| cell == "0"),
        "{}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn reports(name: &str) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt as _;
    let dir = std::env::temp_dir().join(format!(
        "gh-tui-ui-{name}-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    ));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let folder = dir.join("tests");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{
        "protocol": 1, "name": "tests", "run": ["sh", "./reports.sh"],
        "kinds": ["pr", "issue"],
        "keys": [{"key":"h","action":"open","help":"Open the report"}],
        "fields": {
            "result": {"type":"select","options":["failed","passed"]},
            "failures": {"type":"number","name":"Failed tests"},
            "running": {"type":"yes/no"}, "summary": {"type":"text"}
        }
    }"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("reports.sh"),
        r#"
        cd "$GH_TUI_PLUGIN_DIR"
        cat > request
        if [ "$1" = show ]; then cat reply; else echo '{"show":{"102":{"mark":"+"}}}'; fi
    "#,
    )
    .unwrap();
    std::fs::write(folder.join("reply"), r#"{"show":{
        "101":{"fields":{"result":"failed","failures":2,"summary":"2 failures"}},
        "102":{"mark":"!","fields":{"result":"failed","failures":12,"summary":"12 failures","running":true}},
        "103":{"fields":{"result":"passed","failures":0}},
        "95":{"fields":{"running":true}}
    }}"#).unwrap();
    dir
}

#[test]
fn a_plugin_is_sent_the_settings_the_config_gives_it_with_each_call() {
    let dir = plugin_for_both("plugin-settings");
    let config = config(
        r#"[plugin.both.settings]
        review = { agent = "codex", skill = "rust-review" }"#,
    );
    let mut screen = Screen::build_with("plugin-settings", 132, 36, Some(&dir), None, &config);
    let settings = serde_json::json!({"review": {"agent": "codex", "skill": "rust-review"}});
    let records = Records::load(&screen.records).unwrap();
    let show = records.plugin_data("both", 2).unwrap();
    assert_eq!(show["action"], "show");
    assert_eq!(show["settings"], settings, "{show}");
    assert!(show["prs_fetched_at"].is_string());
    let pr = show["prs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["pr"]["number"] == 101)
        .unwrap();
    assert_eq!(pr["pr"]["status"], "Not Reviewed");
    assert_eq!(pr["pr"]["status_id"], "not_reviewed");

    screen.keys("h");
    assert!(screen.has("Done: poke"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let key = records.plugin_data("both", 1).unwrap();
    assert_eq!(key["action"], "poke");
    assert_eq!(key["settings"], settings, "{key}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_that_asks_for_issues_acts_on_them_and_marks_them() {
    let dir = plugin_for_both("plugin-both");
    let config = config(
        r#"[view.marked]
        filter = "is:issue"
        columns = ["number", "plugin.*", "title"]

        [view.agents]
        filter = "is:unit issue.plugin.both:»"
        columns = ["refs", "title"]"#,
    );
    let mut screen = Screen::build_with("plugin-both", 132, 36, Some(&dir), None, &config);
    let records = Records::load(&screen.records).unwrap();
    let show = records.plugin_data("both", 2).unwrap();
    assert_eq!(show["action"], "show");
    let issues = show["issues"].as_array().unwrap();
    assert!(issues.iter().any(|entry| entry["issue"]["number"] == 88));
    let pr = show["prs"].as_array().unwrap();
    let pr = pr
        .iter()
        .find(|entry| entry["pr"]["number"] == 108)
        .unwrap();
    assert_eq!(pr["pr"]["closes"], serde_json::json!([88]), "{pr}");

    screen.open("marked");
    assert!(screen.has("88   »  IMU drift grows"), "{}", screen.text());
    assert!(screen.has("h both"), "{}", screen.text());
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("h");
    assert!(screen.has("Done: poke"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("both", 1).unwrap();
    assert_eq!(request["prs"], serde_json::json!([]));
    let issue = &request["issues"][0];
    assert_eq!(issue["issue"]["number"], 88);
    assert_eq!(issue["issue"]["closed_by"], serde_json::json!([108]));
    assert_eq!(issue["issue"]["status"], "Fix Open");
    assert_eq!(issue["data"], serde_json::Value::Null);

    screen.press(KeyCode::Enter);
    assert!(
        screen.has("both        » Tab 9 · agent working"),
        "{}",
        screen.text()
    );
    assert!(
        screen.has("h both"),
        "the details list its key: {}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    screen.keys("?");
    assert!(screen.has("Poke both kinds"));
    screen.press(KeyCode::Esc);

    screen.open("agents");
    assert!(screen.has(" 1 of 1 "), "{}", screen.text());
    assert!(
        screen.has("#88  ←#108"),
        "a filter reaches the issue's mark: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_for_pull_requests_says_so_on_an_issue() {
    let mut screen = Screen::with_plugins("plugin-pr-only", 132, 36, &fixture_plugins());
    screen.open("mine");
    assert!(screen.has("h fake"), "{}", screen.text());
    screen.keys("/#81");
    screen.press(KeyCode::Enter);
    screen.keys("h");
    assert!(
        screen.has("fake acts on pull requests only"),
        "{}",
        screen.text()
    );
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.plugin_data("fake", 101), None, "it was not called");
    let shown = records.plugins.get("fake");
    assert!(shown.is_none(), "{shown:?}");
}

#[test]
fn a_plugin_key_that_a_view_takes_is_left_out_and_names_the_view() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-views-{}", std::process::id()));
    let folder = dir.join("clash");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "clash", "run": ["true"], "keys": [
            {"key": "l", "action": "l", "help": "Labels, in views of issues"},
            {"key": "8", "action": "8", "help": "Work's eighth tile"},
            {"key": "9", "action": "9", "help": "Work’s ninth tile"}]}"#,
    )
    .unwrap();
    let screen = Screen::with_plugins("plugin-views", 260, 36, &dir);
    assert!(
        screen.has("plugin clash: the key l is gh-tui's in Inbox"),
        "{}",
        screen.text()
    );
    assert!(screen.has("plugin clash: the key 8 is gh-tui's in Work"));
    assert!(
        screen.has("plugin clash: the key 9 is gh-tui's in Work"),
        "{}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn issues(screen: &mut Screen) {
    screen.open("issues");
}

#[test]
fn the_issues_tab_borrows_the_pull_request_colors_for_the_same_move() {
    let mut screen = Screen::new("issues", 132, 36);
    issues(&mut screen);
    for tile in [
        "New",
        "Assigned",
        "Answered",
        "Needs Reply",
        "Fix Open",
        "Quiet",
    ] {
        assert!(screen.has(tile), "{tile}");
    }
    assert!(screen.has("│ 4    "), "{}", screen.text());
    assert!(screen.has("◷ 2"), "quiet keeps its clock");
    assert!(screen.has(" Issues "));
    assert!(screen.has(" 15 of 15 "));
    assert!(screen.has("15 open"), "the title bar counts issues");
    assert!(screen.has("Fix Open     #108 "), "{}", screen.text());
    assert_eq!(
        screen.color("#108 "),
        OVERLAY2,
        "the fix is in the color of its own status, Not Reviewed"
    );
    assert_eq!(
        screen.color("#114 "),
        MAUVE,
        "and this one Author Responded"
    );
    assert!(screen.has("◷ 47 d"), "a quiet issue's age");
    assert!(screen.has("l any label"));
    assert!(!screen.has("t any target"), "target is for pull requests");
    assert!(screen.has("p page"), "{}", screen.text());
}

#[test]
fn issue_filters_have_their_own_status_and_labels_and_search_labels_too() {
    let mut screen = Screen::new("issue-filters", 132, 36);
    screen.keys("3");
    issues(&mut screen);
    assert!(
        screen.has(" 15 of 15 "),
        "the pull requests' filter stays there"
    );
    screen.keys("4");
    assert!(screen.has(" 2 of 15 "), "{}", screen.text());
    assert!(screen.has("Add a dry-run mode"));
    screen.keys("6");
    assert!(screen.has(" 2 of 15 "));
    assert!(screen.has("Thruster valve test"), "quiet");
    screen.keys("0l");
    assert!(screen.has(" 8 of 8 "), "bug, the most used label");
    assert!(screen.has("l  bug "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.keys("/schedule");
    screen.press(KeyCode::Enter);
    assert!(screen.has(" 2 of 2 "), "{}", screen.text());
    assert!(screen.has("Crash when the schedule file is empty"));
    screen.press(KeyCode::Esc);
    screen.open("list");
    assert!(
        screen.has(" 2 of 13 "),
        "back on List, its own filter stays: {}",
        screen.text()
    );
}

#[test]
fn issue_details_give_the_rule_and_the_latest_comment() {
    let mut screen = Screen::new("issue-details", 132, 36);
    issues(&mut screen);
    screen.keys("jjj");
    screen.press(KeyCode::Enter);
    assert!(screen.has("│ Assigned "), "{}", screen.text());
    assert!(screen.has("│ Someone is assigned, and no pull request"));
    assert!(screen.has("│ Rule 10: is:issue has:assignees "));
    assert!(screen.has("│ assignees is ann "));
    assert!(screen.has("2: 1 from the team, 1 from"));
    assert!(screen.has("ann, on the team, 4 d ago"));
    assert!(screen.has("I can reproduce it with the lunar flyby"));
    screen.keys("jj");
    assert!(
        screen.has("Rule 8: is:issue has:fixes"),
        "{}",
        screen.text()
    );
    assert!(screen.has("│ fixes is #108 "));
    assert!(screen.has("Fixed by    #108 Not Reviewed"));
}

#[test]
fn a_note_on_an_issue_shows_as_noted() {
    let mut screen = Screen::new("issue-note", 132, 36);
    issues(&mut screen);
    screen.keys("jjjjj");
    screen.keys("n");
    assert!(screen.has(" Note on issue #88 "), "{}", screen.text());
    assert!(screen.has("Reads the issue and its 2 comments. A new one makes it stale."));
    screen.keys("Waiting on #108.");
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    assert!(screen.has("Saved the note on #88"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let record = &records.records[&88];
    assert_eq!(record.note, "Waiting on #108.");
    assert!(record.basis.starts_with("issue."));
    screen.press(KeyCode::PageDown);
    assert!(screen.has("Waiting on #108."), "the details end with it");
    screen.press(KeyCode::Esc);
    assert!(screen.has("noted"), "{}", screen.text());
}

#[test]
fn f_goes_to_the_fixing_pull_request_and_i_comes_back() {
    let mut screen = Screen::new("issue-jumps", 132, 36);
    issues(&mut screen);
    screen.keys("f");
    assert!(
        screen.has("No open pull request will close #63"),
        "{}",
        screen.text()
    );
    screen.keys("jjjjjf");
    assert!(
        screen.has(" Stacks "),
        "the first view that lists #108: {}",
        screen.text()
    );
    assert!(screen.has("▌    ├─#108 Stage 2: fuse the IMU"));
    screen.press(KeyCode::Esc);
    screen.keys("i");
    assert!(screen.has(" Issues "), "{}", screen.text());
    assert!(screen.has("IMU drift grows after 20 minutes of flight"));
    assert!(screen.has(" Details "));
    screen.open("list");
    screen.keys("gi");
    assert!(screen.has("#101 closes no open issue"), "{}", screen.text());
}

#[test]
fn a_asks_before_assigning_you_to_an_issue() {
    let mut screen = Screen::new("issue-assign", 132, 36);
    issues(&mut screen);
    screen.keys("a");
    assert!(screen.has(" Assign #63 "), "{}", screen.text());
    assert!(screen.has("Rename the sim crate to flight-sim"));
    assert!(screen.has("Assigned now: nobody"));
    screen.keys("y");
    assert!(screen.has("Assigning you to #63…"), "{}", screen.text());
    screen.keys("jjj");
    screen.keys("a");
    assert!(screen.has("You are already assigned to #81"));
}

#[test]
fn plugin_keys_do_nothing_on_the_issues_tab() {
    let mut screen = Screen::with_plugins("plugin-issues", 132, 36, &fixture_plugins());
    issues(&mut screen);
    assert!(!screen.has("h fake"), "{}", screen.text());
    screen.keys("h");
    assert!(!screen.has("Done: poke"));
    screen.keys("?");
    assert!(!screen.has("Poke the fake plugin"));
    assert!(screen.has("The page of the issue"));
}

#[test]
fn p_previews_an_issue_rendered_with_its_comments() {
    let mut screen = Screen::new("preview", 132, 40);
    issues(&mut screen);
    screen.keys("jjjjjp");
    assert!(screen.has(" Issue #88 "), "{}", screen.text());
    assert!(
        !screen.has("1 #88") && !screen.has("tab next"),
        "an issue without notes has one tab"
    );
    assert!(screen.has("#88  kai opened 12 d ago  ·  2 comments  ·  bug, fusion"));
    assert!(screen.has("Fix Open   #108 will close it   assigned to cy"));
    assert!(screen.has("What happens"));
    assert!(
        !screen.has("## What"),
        "the Markdown is rendered, not shown"
    );
    assert!(
        screen.has("Attitude drift against flight time, bench-14"),
        "the image's caption: {}",
        screen.text()
    );
    assert!(screen.has("t light"), "the key bar has the preview's keys");
    // Without pictures in the terminal, the diagram is drawn in text.
    screen.keys("G");
    assert!(screen.has("cy · team · 11 d ago"), "{}", screen.text());
    assert!(screen.has("End of #88. o opens it on GitHub."));
    screen.keys("g");
    assert!(screen.has("What happens"));
    screen.press(KeyCode::PageDown);
    assert!(screen.has("│ Sensor fusion ├"), "{}", screen.text());

    screen.keys("t");
    assert!(screen.has("t dark"), "Latte now");
    screen.keys("p");
    assert!(!screen.has(" Issue #88 "), "p closes it");
    screen.keys("p");
    assert!(screen.has("t dark"), "the flavour holds for the session");
    screen.press(KeyCode::Esc);
    assert!(!screen.has(" Issue #88 "));
    assert!(screen.has(" Issues "), "back on the tab");
}

#[test]
fn n_in_the_preview_writes_a_note_over_it() {
    let mut screen = Screen::new("preview-note", 132, 40);
    issues(&mut screen);
    screen.keys("jjjjjp");
    screen.keys("n");
    assert!(screen.has(" Note on issue #88 "), "{}", screen.text());
    screen.keys("Bias reset.");
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    assert!(!screen.has(" Note on issue #88 "));
    assert!(screen.has(" Issue #88 "), "the preview stays open");
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.records[&88].note, "Bias reset.");
}

#[test]
fn an_issue_not_read_yet_says_so_in_the_preview() {
    let mut screen = Screen::new("preview-reading", 132, 40);
    issues(&mut screen);
    screen.keys("p");
    assert!(screen.has(" Issue #63 "), "{}", screen.text());
    assert!(screen.has("Reading #63 from GitHub…"));
    let back = screen.find("esc back to Issues");
    screen.click(back);
    assert!(!screen.has(" Issue #63 "), "a click on esc closes it");
}

#[test]
fn p_previews_a_pull_request_with_its_reviews_and_threads() {
    let mut screen = Screen::new("pull-preview", 132, 80);
    assert!(screen.has("p page"), "{}", screen.text());
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    assert!(screen.has("#104  ann opened 9 d ago  ·  feature/104 → main  ·  +118 −12 in 3 files"));
    assert!(screen.has("Author Responded   ✓ checks passing"));
    assert!(screen.has("On the bench this saves about 3.2 ms per fix."));
    assert!(screen.has("↑ ann pushed 2 commits · 9 d ago  2222222 Reuse frames"));
    assert!(screen.has("bob · team · ▲ changes requested · 4 d ago ─"));
    assert!(screen.has("Nice saving. Three things before it goes in."));
    assert!(
        screen.has("✓ src/tracker/cache.rs:22  resolved · 2 comments"),
        "a resolved thread folds: {}",
        screen.text()
    );
    assert!(!screen.has("Bounded at 4 frames."));
    assert!(screen.has("┌ src/tracker/cache.rs:31"));
    assert!(
        screen.has("│  @@ -0,0 +1,40 @@"),
        "the diff starts with where it is"
    );
    assert!(screen.has("│  +        frame.exposure_us"));
    assert!(
        !screen.has("+use crate::frame::Frame;"),
        "only its last lines"
    );
    assert!(screen.has("┌ src/tracker/mod.rs:99  outdated"));
    assert!(
        screen.has("│  -        let frame = self.decode(raw);"),
        "a suggestion shows the line it replaces: {}",
        screen.text()
    );
    assert!(screen.has("│  +        let frame = self.cache.get_or_decode(raw);"));
    assert!(
        !screen.has("ann · team · reviewed"),
        "a reply in a thread is not a review of its own"
    );
    assert!(
        screen.has("⋯ codecov · bot · 2 d ago  Codecov Report"),
        "a bot's comment folds"
    );
    assert!(!screen.has("96.4%"));
    assert!(screen.has("End of #104. Tab shows the changed files."));
    assert!(screen.has("z unfold"), "{}", screen.text());

    screen.keys("z");
    assert!(screen.has("┌ src/tracker/cache.rs:22  resolved"));
    assert!(screen.has("Bounded at 4 frames."));
    assert!(screen.has("z fold"));
    screen.keys("G");
    assert!(screen.has("codecov · bot · 2 d ago"), "{}", screen.text());
    assert!(screen.has("src/tracker/cache.rs │ 96.4%"));
    screen.keys("p");
    assert!(!screen.has(" Pull request #104 "), "p closes it");
    screen.keys("p");
    assert!(
        screen.has("✓ src/tracker/cache.rs:22  resolved · 2 comments"),
        "a new preview starts folded"
    );
}

#[test]
fn p_previews_a_pull_request_from_stacks_and_the_details() {
    let mut screen = Screen::new("pull-preview-stacks", 132, 40);
    screen.press(KeyCode::Enter);
    assert!(screen.has("p page   o open"), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.open("stacks");
    screen.keys("/frames");
    screen.press(KeyCode::Enter);
    screen.keys("p");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.keys("gp");
    assert!(
        screen.has(" Pull request #104 "),
        "the only one the search leaves"
    );
    screen.press(KeyCode::Esc);
    screen.press(KeyCode::Esc);
    screen.keys("gp");
    assert!(
        screen.has("Reading #107 from GitHub…"),
        "the first in Stacks, not read here: {}",
        screen.text()
    );
}

#[test]
fn a_note_written_in_a_pull_requests_preview_ends_it() {
    let mut screen = Screen::new("pull-preview-note", 132, 80);
    screen.keys("jjjp");
    screen.keys("n");
    assert!(screen.has(" Note on #104 "), "{}", screen.text());
    screen.keys("The key still ignores gain.");
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    assert!(screen.has(" Pull request #104 "), "the preview stays open");
    assert!(
        screen.has("▌ Note by ann"),
        "the note is on the page now: {}",
        screen.text()
    );
    assert!(screen.has("▌ The key still ignores gain."));
    assert!(screen.has("▌ Nothing has changed since."));
    let text = screen.text();
    assert!(
        text.find("Nothing has changed since.") > text.find("Codecov Report"),
        "a current note comes last"
    );
}

#[test]
fn a_stale_note_sits_where_it_was_written_and_what_came_since_is_new() {
    let mut records = Records::default();
    records.records.insert(
        104,
        gh_tui::records::Record {
            note: "Waiting for a bound on the cache.".to_owned(),
            by: "ann".to_owned(),
            at: "2026-12-03T12:00:00Z".parse().unwrap(),
            // The second commit, and bob's review on 3 Dec at 09:30.
            basis: "2222222.1796290200".to_owned(),
        },
    );
    let mut screen = Screen::with_records("pull-preview-stale", 132, 80, &records);
    screen.keys("jjjp");
    assert!(screen.has("▌ Note by ann"), "{}", screen.text());
    assert!(screen.has("▌ Waiting for a bound on the cache."));
    assert!(screen.has("▌ Stale: what came after it is below."));
    let text = screen.text();
    let note = text.find("Stale: what came after").unwrap();
    assert!(
        text.find("Nice saving.").unwrap() < note,
        "bob's review was read"
    );
    assert!(
        note < text.find("pushed 1 commit").unwrap(),
        "the push came after"
    );
    assert!(
        screen.has("│ ann · team · 2 d ago · new"),
        "a reply in an older thread is marked new"
    );
    assert!(!screen.has("bob · team · 4 d ago · new"));
}

fn requested_on_101_and(more: &[u64]) -> Snapshot {
    let mut snapshot = fixture_pulls();
    for pr in &mut snapshot.prs {
        if pr.number == 101 || more.contains(&pr.number) {
            pr.requested = vec!["bob".to_owned()];
        }
    }
    snapshot
}

#[test]
fn the_first_read_reads_everything() {
    let screen = Screen::new("unread-first", 132, 36);
    assert_eq!(screen.unread(), Vec::<u64>::new(), "{}", screen.text());
    assert!(!screen.has("●"), "no dot and no notice");
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.inbox[&101].kind, Kind::Pr);
    assert_eq!(records.inbox[&88].kind, Kind::Issue);
}

#[test]
fn a_change_of_status_makes_a_row_unread_and_the_bottom_row_says_so() {
    let mut screen = Screen::new("unread-change", 132, 36);
    screen.read(requested_on_101_and(&[]));
    assert_eq!(screen.unread(), [101], "{}", screen.text());
    assert!(
        screen.has("▌● 101  Parse launch windows"),
        "a cell of its own"
    );
    assert!(
        screen.has("● #101 Not Reviewed → Review Requested"),
        "{}",
        screen.text()
    );
    screen.keys("j");
    assert!(!screen.has("● #101"), "a key ends the notice");
    assert!(screen.has("j/k move"));
    assert_eq!(screen.unread(), [101], "the dot stays");
    assert!(Records::load(&screen.records).unwrap().is_unread(101));

    screen.open("stacks");
    assert_eq!(screen.unread(), [101], "in Stacks too: {}", screen.text());
    assert!(screen.has(" ●   #101 Parse launch windows"));
}

#[test]
fn any_field_that_unread_fields_names_makes_a_row_unread() {
    let config: Config = toml::from_str("[unread]\nfields = [\"status\", \"labels\"]").unwrap();
    let mut screen = Screen::with_config("unread-fields", 132, 36, &config);
    assert_eq!(
        screen.unread(),
        Vec::<u64>::new(),
        "the first read reads all"
    );
    let mut labelled = requested_on_101_and(&[]);
    for pr in &mut labelled.prs {
        if pr.number == 106 {
            pr.labels = vec!["urgent".to_owned()];
        }
    }
    screen.read(labelled);
    assert_eq!(screen.unread(), [101, 106], "{}", screen.text());
    assert!(
        screen
            .has("● 2 changes   #101 Not Reviewed → Review Requested   #106 Labels none → urgent"),
        "{}",
        screen.text()
    );
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(
        records.inbox[&106].seen["labels"],
        serde_json::json!(["urgent"])
    );
    assert_eq!(records.inbox[&106].was["status"], "reviewed");
}

#[test]
fn several_changes_are_counted_then_listed() {
    let mut screen = Screen::new("unread-several", 132, 36);
    screen.read(requested_on_101_and(&[113]));
    assert_eq!(screen.unread(), [101, 113]);
    assert!(
        screen.has(
            "● 2 status changes   #101 Not Reviewed → Review Requested   \
             #113 Not Reviewed → Review Requested"
        ),
        "{}",
        screen.text()
    );
}

#[test]
fn a_change_and_back_before_reading_stays_unread() {
    let mut screen = Screen::new("unread-back", 132, 36);
    screen.read(requested_on_101_and(&[]));
    screen.keys("j");
    screen.read(fixture_pulls());
    assert_eq!(screen.unread(), [101], "{}", screen.text());
    assert!(screen.has("● #101 Review Requested → Not Reviewed"));
}

#[test]
fn a_new_pull_request_is_unread() {
    let mut screen = Screen::new("unread-new", 132, 36);
    let mut snapshot = fixture_pulls();
    let mut new = snapshot.prs[0].clone();
    new.number = 120;
    new.title = "Log the launch window".to_owned();
    snapshot.prs.push(new);
    screen.read(snapshot);
    assert_eq!(screen.unread(), [120], "{}", screen.text());
    assert!(
        !screen.has("status change"),
        "a new one has no status change to tell"
    );
}

#[test]
fn u_marks_read_and_unread_again() {
    let mut screen = Screen::new("unread-u", 132, 36);
    screen.read(requested_on_101_and(&[]));
    screen.press(KeyCode::Esc);
    assert!(screen.has("u read"), "the key bar says what u does");
    screen.keys("u");
    assert_eq!(screen.unread(), Vec::<u64>::new(), "{}", screen.text());
    assert!(screen.has("Marked #101 read"));
    assert!(!Records::load(&screen.records).unwrap().is_unread(101));
    screen.keys("ju");
    assert_eq!(screen.unread(), [102], "{}", screen.text());
    assert!(screen.has("Marked #102 unread"));
    let records = Records::load(&screen.records).unwrap();
    assert!(records.is_unread(102), "a read one can be unread again");
    screen.keys("?");
    assert!(screen.has("Mark read, or unread again"));
}

#[test]
fn opening_the_details_reads_an_item_once() {
    let mut screen = Screen::new("unread-details", 132, 36);
    screen.read(requested_on_101_and(&[]));
    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "));
    assert_eq!(screen.unread(), Vec::<u64>::new(), "{}", screen.text());
    screen.keys("u");
    assert_eq!(screen.unread(), [101], "u on an open item sticks");
    screen.press(KeyCode::PageDown);
    screen.read(requested_on_101_and(&[]));
    assert_eq!(screen.unread(), [101], "while the details stay on it");
    screen.press(KeyCode::Esc);
    screen.press(KeyCode::Enter);
    assert_eq!(
        screen.unread(),
        Vec::<u64>::new(),
        "opening them again reads it"
    );

    screen.press(KeyCode::Esc);
    screen.read(requested_on_101_and(&[113]));
    screen.keys("G");
    assert_eq!(screen.unread(), [113]);
    screen.keys("p");
    assert!(screen.has(" Pull request #114 "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.keys("kp");
    assert!(screen.has(" Pull request #113 "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    assert_eq!(screen.unread(), Vec::<u64>::new(), "so does the preview");
}

#[test]
fn with_read_when_key_only_u_reads() {
    let config = Config {
        unread: Unread {
            read_when: ReadWhen::Key,
            notify: false,
            ..Unread::default()
        },
        ..Config::default()
    };
    let mut screen = Screen::with_config("unread-key", 132, 36, &config);
    screen.read(requested_on_101_and(&[]));
    assert!(!screen.has("● #101"), "no notice: {}", screen.text());
    screen.press(KeyCode::Enter);
    assert_eq!(screen.unread(), [101], "{}", screen.text());
    screen.keys("u");
    assert_eq!(screen.unread(), Vec::<u64>::new());
}

#[test]
fn a_change_gh_tui_list_saw_first_is_still_told() {
    let mut screen = Screen::new("unread-list-first", 132, 36);
    let changed = requested_on_101_and(&[]);
    // `gh-tui list`, in another terminal, reads GitHub first.
    let open: Vec<u64> = changed.prs.iter().map(|pr| pr.number).collect();
    let rows = gh_tui::rules::rows(&changed, &Default::default());
    let at = "2026-12-08T09:01:00Z".parse().unwrap();
    Records::update(&screen.records, |records| {
        let seen = statuses(rows.iter().map(Item::Pr), records, at);
        records.observe(Kind::Pr, &open, &seen, at);
    })
    .unwrap();
    screen.read(changed);
    assert_eq!(screen.unread(), [101]);
    assert!(
        screen.has("● #101 Not Reviewed → Review Requested"),
        "{}",
        screen.text()
    );
}

#[test]
fn an_issue_that_changed_is_unread_on_the_issues_tab() {
    let mut screen = Screen::new("unread-issue", 132, 36);
    issues(&mut screen);
    let mut changed = fixture_issues();
    for issue in &mut changed.issues {
        if issue.number == 78 {
            issue.assignees = vec!["dee".to_owned()];
        }
    }
    screen.read_issues(changed);
    assert_eq!(screen.unread(), [78], "{}", screen.text());
    assert!(screen.has("● #78 New → Assigned"));
    screen.read(fixture_pulls());
    assert_eq!(screen.unread(), [78], "a read of pull requests keeps it");
}

#[test]
fn a_broken_status_rule_shows_in_the_error_row_and_the_shipped_rules_decide() {
    let config = |when: &str| -> Config {
        let text = format!(
            "[[field.status.extra]]\nbefore = \"review_requested\"\nwhen = \"{when}\"\n\
             then = \"changes_requested\""
        );
        toml::from_str(&text).unwrap()
    };
    let status_of_102 = |screen: &Screen| -> String {
        let lines = screen.lines();
        let row = lines
            .iter()
            .find(|line| line.contains("102  Retry"))
            .unwrap();
        row.split("backoff").nth(1).unwrap().trim().to_owned()
    };
    let works = Screen::with_config("rule-works", 132, 36, &config("is:pr label:telemetry"));
    assert!(status_of_102(&works).starts_with("Changes Requested"));
    assert!(works.lines()[2].starts_with(" ━"), "no error row");

    let broken = config("is:pr label:telemetry efort:>3");
    let broken = Screen::with_config("rule-broken", 132, 36, &broken);
    assert!(
        broken.lines()[2].starts_with(
            " status uses the shipped rules. Extra rule 1 of [field.status]: efort is not a \
             field."
        ),
        "{}",
        broken.text()
    );
    assert!(status_of_102(&broken).starts_with("Review Requested"));
}

fn tab_bar(screen: &Screen) -> String {
    screen.lines()[1]
        .split("  ")
        .next()
        .unwrap()
        .trim()
        .to_owned()
}

fn headings(screen: &Screen) -> Vec<String> {
    let lines = screen.lines();
    let line = lines
        .iter()
        .find(|line| line.contains("  Title  "))
        .unwrap();
    let inside = line.trim_matches(|c| c == '│' || c == ' ');
    inside
        .split("  ")
        .map(str::trim)
        .filter(|heading| !heading.is_empty())
        .map(str::to_owned)
        .collect()
}

fn config(text: &str) -> Config {
    toml::from_str(text).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn gh_tui_opens_on_the_first_view_and_the_views_are_the_tabs() {
    let mut screen = Screen::opening("views-open", 132, 36, None, None, &Config::default());
    assert_eq!(
        tab_bar(&screen),
        "Work │ Inbox │ My move │ Reviewing │ Mine │ Stacks │ Issues"
    );
    assert!(screen.has(" Units of work "), "{}", screen.text());
    assert!(screen.has(" 26 of 26 "), "{}", screen.text());
    screen.press(KeyCode::Tab);
    assert!(
        screen.has("No pull request or issue passes this view's filter."),
        "the first read reads everything: {}",
        screen.text()
    );
    screen.press(KeyCode::BackTab);
    screen.press(KeyCode::BackTab);
    assert!(
        screen.has(" 15 of 15 "),
        "round to Issues: {}",
        screen.text()
    );
    screen.click((screen.find("Mine").0, 1));
    assert!(
        screen.has(" Pull requests and issues "),
        "{}",
        screen.text()
    );
    assert!(
        screen.has(" 9 of 9 "),
        "a click picks a tab: {}",
        screen.text()
    );

    let ordered = config("[views]\norder = [\"issues\", \"stacks\"]");
    let screen = Screen::opening("views-order", 132, 36, None, None, &ordered);
    assert_eq!(
        tab_bar(&screen),
        "Issues │ Stacks │ Work │ Inbox │ My move │ Reviewing │ Mine"
    );
    assert!(screen.has(" 15 of 15 "), "on Issues: {}", screen.text());
}

#[test]
fn a_view_from_the_config_shows_only_its_listed_columns_in_order() {
    let mut screen = Screen::with_config(
        "views-columns",
        132,
        36,
        &config(
            r#"
            [view.waiting]
            filter = "is:pr base:main"
            columns = ["updated", "number", "author", "title", "requested"]
            sort = "-updated"
            "#,
        ),
    );
    screen.open("waiting");
    assert_eq!(
        headings(&screen),
        ["Updated", "#", "Author", "Title", "Requested"],
        "{}",
        screen.text()
    );
    assert!(!screen.has("Status"), "no tiles and no status column");
    assert!(!screen.has("1-5"), "{}", screen.text());
    let rows: Vec<usize> = ["101", "102", "105"]
        .iter()
        .map(|number| screen.find(&format!("  {number}  ")).1 as usize)
        .collect();
    assert!(
        rows.is_sorted(),
        "the latest update first: {}",
        screen.text()
    );
}

#[test]
fn a_view_can_show_a_field_of_your_own() {
    let mut records = Records::default();
    let value = gh_tui::records::FieldValue {
        v: 4.into(),
        by: "ann".into(),
        at: "2026-12-08T09:00:00Z".parse().unwrap(),
        basis: String::new(),
        until: "never".into(),
        why: None,
        rules_said: None,
        seen: Default::default(),
    };
    records.set_field(104, "effort", Some(value));
    let config = config(
        r#"
        [field.effort]
        on = "pr"
        type = "scale"
        min = 1
        max = 5

        [view.heavy]
        filter = "is:pr effort:>=3"
        columns = ["number", "title", "effort"]
        "#,
    );
    let mut screen = Screen::build_with("views-stored", 132, 36, None, Some(&records), &config);
    screen.open("heavy");
    assert_eq!(
        headings(&screen),
        ["#", "Title", "Effort"],
        "{}",
        screen.text()
    );
    assert!(screen.has(" 1 of 1 "), "{}", screen.text());
    assert!(
        screen.has("104  Cache star tracker frames"),
        "{}",
        screen.text()
    );
}

#[test]
fn a_view_can_show_a_field_of_your_own_that_rules_work_out() {
    let config = config(
        r#"
        [field.move]
        on = "pr"
        options = ["author", "reviewers"]
        rules = [
          { when = "status:changes_requested", then = "author" },
          { when = "status:review_requested,author_responded", then = "reviewers" },
        ]

        [view.moves]
        filter = "is:pr move:author"
        columns = ["number", "title", "move"]
        "#,
    );
    let mut screen = Screen::with_config("views-computed", 132, 36, &config);
    screen.open("moves");
    assert_eq!(
        headings(&screen),
        ["#", "Title", "Move"],
        "{}",
        screen.text()
    );
    assert!(screen.has("author"), "{}", screen.text());
    assert!(!screen.has("reviewers"), "{}", screen.text());
}

#[test]
fn the_inbox_keeps_a_row_read_there_until_you_leave_it() {
    let mut screen = Screen::new("views-inbox", 132, 36);
    screen.read(requested_on_101_and(&[113]));
    assert!(
        tab_bar(&screen).starts_with("Work │ Inbox 2 │"),
        "{}",
        screen.text()
    );
    screen.open("inbox");
    assert_eq!(screen.unread(), [101, 113], "{}", screen.text());
    assert!(
        screen.has("PR     101  Parse launch windows"),
        "{}",
        screen.text()
    );
    let was = |screen: &Screen| {
        screen
            .lines()
            .iter()
            .filter(|l| l.contains("Not Reviewed  "))
            .count()
    };
    assert_eq!(was(&screen), 2, "the status before: {}", screen.text());
    screen.press(KeyCode::Enter);
    assert_eq!(screen.unread(), [113], "the details read #101");
    assert!(
        screen.has("101  Parse launch windows"),
        "it stays: {}",
        screen.text()
    );
    assert_eq!(was(&screen), 2, "and so does its Was");
    assert!(
        tab_bar(&screen).starts_with("Work │ Inbox 1 │"),
        "{}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    screen.keys("ju");
    assert_eq!(screen.unread(), Vec::<u64>::new());
    assert!(screen.has(" 2 of 2 "), "{}", screen.text());
    assert!(
        tab_bar(&screen).starts_with("Work │ Inbox │"),
        "no badge at 0"
    );
    screen.open("list");
    screen.open("inbox");
    assert!(
        screen.has("No pull request or issue passes this view's filter."),
        "gone once you left: {}",
        screen.text()
    );
}

#[test]
fn each_view_keeps_its_own_conditions_selection_and_sort() {
    let mut screen = Screen::new("views-own", 132, 36);
    screen.keys("3j");
    assert!(screen.has(" 2 of 13 "), "{}", screen.text());
    screen.open("issues");
    screen.keys("/bug");
    screen.press(KeyCode::Enter);
    screen.keys("jj");
    let issues = screen.text();
    screen.open("list");
    assert!(screen.has(" 2 of 13 "), "{}", screen.text());
    assert!(
        screen.has("▌  105  Rewrite the build"),
        "the selection stays: {}",
        screen.text()
    );
    assert!(!screen.has("/ bug"), "the search is the Issues view's");
    screen.open("issues");
    assert_eq!(screen.text(), issues);

    screen.open("list");
    screen.press(KeyCode::Esc);
    screen.keys("s");
    assert!(screen.has(" Sort by "), "{}", screen.text());
    assert!(screen.has("lowest first, now"), "{}", screen.text());
    screen.keys("updated newest");
    screen.press(KeyCode::Enter);
    let first = |screen: &Screen| {
        let lines = screen.lines();
        let at = lines
            .iter()
            .position(|line| line.contains("  Title  "))
            .unwrap();
        lines[at + 1].clone()
    };
    assert!(
        first(&screen).contains("109  Stage 3"),
        "15 h ago: {}",
        screen.text()
    );
    assert!(
        screen.has("▌  105  Rewrite the build"),
        "the selection stays on its item"
    );
    screen.open("issues");
    assert!(screen.has("Fix Open"));
    screen.press(KeyCode::Esc);
    assert!(first(&screen).contains("63 "), "Issues keeps its own sort");
    screen.open("stacks");
    screen.keys("s");
    assert!(screen.has("Stacks keep the order of their trees"));
}

#[test]
fn in_a_view_of_both_kinds_an_issue_status_shares_the_tile_of_the_same_move() {
    let mut wide = Screen::new("views-mixed-wide", 212, 36);
    wide.open("mine");
    for tile in [
        "Not Reviewed / New",
        "Review Requested / Assigned",
        "Changes Requested / Answered",
        "Author Responded / Needs Reply",
        "Review Addressed",
        "Reviewed / Fix Open",
    ] {
        assert!(wide.has(tile), "{tile}: {}", wide.text());
    }
    let mut screen = Screen::new("views-mixed", 132, 36);
    screen.open("mine");
    assert!(
        screen.has("Changes / Answered"),
        "the short names when narrow"
    );
    assert!(screen.has("l any label") && screen.has("t any target"));
    assert!(screen.has("1-6 status"), "{}", screen.text());
    let tiles = screen.lines()[4].clone();
    let counts: Vec<usize> = tiles
        .split('│')
        .filter_map(|cell| cell.split_whitespace().next()?.parse().ok())
        .collect();
    let total = screen.text().matches(" PR ").count() + screen.text().matches(" Issue ").count();
    assert_eq!(counts.iter().sum::<usize>(), total, "{}", screen.text());
    screen.keys("1");
    assert!(
        screen.has(&format!(" {} of {total} ", counts[0])),
        "{}",
        screen.text()
    );
}

#[test]
fn a_search_is_a_query_and_one_that_does_not_work_says_why() {
    let mut screen = Screen::new("views-search", 132, 36);
    screen.open("issues");
    screen.keys("/label:bug -status:new");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("/ label:bug -status:new"),
        "the chip: {}",
        screen.text()
    );
    assert!(screen.has("l any label"), "a search is not the label key's");
    assert!(!screen.has("Rename the sim crate"), "#63 has no bug label");
    screen.press(KeyCode::Esc);
    assert!(screen.has(" 15 of 15 "), "{}", screen.text());

    screen.keys("/status:reviewd");
    assert!(
        screen.has("status has no option reviewd"),
        "the key bar says why: {}",
        screen.text()
    );
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("status has no option reviewd"),
        "enter keeps it open"
    );
    screen.press(KeyCode::Esc);
    assert!(!screen.has("no option"), "{}", screen.text());
    assert!(screen.has(" 15 of 15 "), "{}", screen.text());
}

#[test]
fn tabs_that_do_not_fit_leave_room_for_v() {
    let mut views = String::new();
    for name in [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf",
    ] {
        views.push_str(&format!("[view.{name}]\nfilter = \"is:pr\"\n\n"));
    }
    let mut screen = Screen::opening("views-more", 80, 24, None, None, &config(&views));
    let bar = tab_bar(&screen);
    assert!(bar.starts_with("Work │ Inbox │"), "{}", screen.text());
    assert!(bar.ends_with(" v"), "{}", screen.text());
    screen.open("golf");
    let bar = tab_bar(&screen);
    assert!(bar.contains("Golf │ +"), "{}", screen.text());
    let more = screen.find("+");
    screen.click(more);
    assert!(screen.has(" Views "), "{}", screen.text());
}

#[test]
fn every_view_of_the_examples_draws() {
    let examples = include_str!("../docs/examples/config.toml");
    let mut records = Records::default();
    for (number, area) in [(104, "core"), (81, "ui")] {
        let value = gh_tui::records::FieldValue {
            v: area.into(),
            by: "ann".into(),
            at: "2026-12-08T09:00:00Z".parse().unwrap(),
            basis: String::new(),
            until: "never".into(),
            why: None,
            rules_said: None,
            seen: Default::default(),
        };
        records.set_field(number, "area", Some(value));
    }
    let config = config(examples);
    let mut screen = Screen::opening("views-examples", 132, 36, None, Some(&records), &config);
    assert_eq!(
        tab_bar(&screen),
        "Work │ Inbox │ My move │ Doing │ Reviewing │ Waiting │ Mine │ Issues │ Triage │ Heavy \
         │ Areas"
    );
    for _ in 0..11 {
        screen.press(KeyCode::Tab);
        assert!(!screen.has("does not work"), "{}", screen.text());
    }
    screen.open("doing");
    assert!(screen.has(" Units of work "), "{}", screen.text());
    assert!(
        screen.has("#81 ") && screen.has("#101 "),
        "assigned to #81, and the author of #101: {}",
        screen.text()
    );
    screen.open("areas");
    assert_eq!(
        headings(&screen),
        ["Kind", "#", "Title", "Area", "Status", "Updated"]
    );
    assert!(screen.has(" 2 of 2 "), "{}", screen.text());
    for tile in ["ui", "core", "docs"] {
        assert!(
            screen.has(&format!("│ {tile} ")),
            "{tile}: {}",
            screen.text()
        );
    }
}

#[test]
fn a_status_set_by_hand_shows_in_the_table_and_the_details() {
    let read = fixture_issues();
    let issue = read.issues.iter().find(|issue| issue.number == 81).unwrap();
    let mut records = Records::default();
    let value = gh_tui::records::FieldValue {
        v: "answered".into(),
        by: "ann".into(),
        at: "2026-12-08T08:00:00Z".parse().unwrap(),
        basis: gh_tui::records::issue_basis(issue),
        until: "change".into(),
        why: Some("The reporter has the answer in the thread".into()),
        rules_said: Some("assigned".into()),
        seen: Default::default(),
    };
    records.set_field(81, "status", Some(value));
    let mut screen = Screen::with_records("status-by-hand", 160, 36, &records);
    issues(&mut screen);
    let lines = screen.lines();
    let row = lines
        .iter()
        .find(|line| line.contains("Star tracker loses lock"))
        .unwrap_or_else(|| panic!("{}", screen.text()));
    assert!(row.contains(" Answered ✎ "), "{row}");
    screen.keys("jjj");
    screen.press(KeyCode::Enter);
    for line in [
        "│ Answered ✎ ",
        "│ Set by hand by you 1 h ago, until the next comment. ",
        "│ The rules say Assigned. ",
        "│ Why: The reporter has the answer in the thread ",
        "│ R makes a rule from it. ",
        "│ Rule 10: is:issue has:assignees ",
    ] {
        assert!(screen.has(line), "{line}: {}", screen.text());
    }
    assert!(screen.has("e edit   R rule"), "{}", screen.text());
}

fn on_114(name: &str) -> Screen {
    let mut screen = Screen::new(name, 160, 40);
    screen.keys("G");
    screen.press(KeyCode::Enter);
    assert!(screen.has("│ Author Responded "), "{}", screen.text());
    screen
}

fn kept_on(screen: &Screen, number: u64, key: &str) -> Option<gh_tui::records::FieldValue> {
    let records = Records::load(&screen.records).unwrap();
    records.field(number, key).cloned()
}

#[test]
fn e_sets_the_status_by_hand_and_tab_changes_how_long_it_lasts() {
    let mut screen = on_114("e-status");
    screen.keys("e");
    assert!(screen.has(" Fields of #114 "), "{}", screen.text());
    assert!(
        screen.has("▌ Author Responded     status, now"),
        "it starts on the status now: {}",
        screen.text()
    );
    assert!(screen.has("↺ Back to the rules  status, gives Author Responded"));
    for value in ["yes", "partly", "no"] {
        assert!(
            screen.has(&format!("  {value:<21}addressed")),
            "{value}: {}",
            screen.text()
        );
    }
    assert!(!screen.has(" New "), "an issue's status is not offered");
    assert!(screen.has("Until  [any change]  next push  rules change  never"));
    assert!(screen.has("tab until"));
    assert!(
        screen.has("The rules give Author Responded too, so this clears the "),
        "{}",
        screen.text()
    );
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Down);
    assert!(screen.has("Ends at the next push, review or comment by a person."));
    screen.press(KeyCode::Tab);
    assert!(screen.has("Until  any change  [next push]  rules change  never"));
    assert!(screen.has("Ends at the next push."));
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Set #114 to Reviewed by hand, until the next push. R makes a rule"),
        "{}",
        screen.text()
    );
    let kept = kept_on(&screen, 114, "status").expect("kept in the records file");
    assert_eq!(kept.v, "reviewed");
    assert_eq!((kept.by.as_str(), kept.until.as_str()), ("ann", "push"));
    assert_eq!(kept.rules_said.as_deref(), Some("author_responded"));
    assert_eq!(kept.seen["responded"], true, "what the rules read");
    assert!(screen.has(" Reviewed ✎ "), "{}", screen.text());
    assert!(screen.has("│ Set by hand by you 0 s ago, until the next push. "));
    assert!(screen.has("│ The rules say Author Responded. "));

    screen.keys("e");
    assert!(screen.has("▌ Reviewed             status, set by hand"));
    assert!(screen.has("Author Responded     status, what the rules say"));
    assert!(screen.has("[next push]"), "it lasts as it was set");
    screen.keys("back");
    screen.press(KeyCode::Enter);
    assert!(screen.has("#114 follows the rules again: Author Responded"));
    assert_eq!(kept_on(&screen, 114, "status"), None);
    assert!(screen.has("│ Author Responded "), "{}", screen.text());

    screen.keys("e");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("The rules give Author Responded too, so nothing is set by hand on #114"),
        "{}",
        screen.text()
    );
    assert_eq!(kept_on(&screen, 114, "status"), None);
}

#[test]
fn addressed_set_with_e_says_whether_the_response_deals_with_the_request() {
    let mut screen = on_114("e-addressed");
    screen.keys("e");
    screen.keys("yes");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Set addressed to yes on #114"),
        "{}",
        screen.text()
    );
    let row = screen.lines()[21].clone();
    assert!(row.contains(" Review Addressed "), "{row}");
    assert!(screen.has("│ Review Addressed "));
    assert!(screen.has("│ Rule 1: is:pr decision:changes_requested "));
    assert!(
        screen.has("│ Addressed   yes · you 0 s ago "),
        "{}",
        screen.text()
    );
    assert!(!screen.has("✎"), "a field you set has no mark");

    screen.keys("e");
    screen.keys("partly");
    screen.press(KeyCode::Enter);
    assert!(screen.has("│ Changes Requested "), "{}", screen.text());
    assert!(screen.has("│ Rule 2: is:pr decision:changes_requested "));
    assert!(screen.has("│ Addressed   partly · you 0 s ago "));
    let kept = kept_on(&screen, 114, "addressed").unwrap();
    assert_eq!(
        (kept.v.as_str(), kept.until.as_str()),
        (Some("partly"), "change")
    );
}

#[test]
fn the_details_give_the_reason_a_script_set_with_why() {
    let pulls = fixture_pulls();
    let pr = pulls.prs.iter().find(|pr| pr.number == 114).unwrap();
    let mut records = Records::default();
    let value = gh_tui::records::FieldValue {
        v: "partly".into(),
        by: "triage-script".into(),
        at: "2026-12-08T07:00:00Z".parse().unwrap(),
        basis: gh_tui::records::basis(pr),
        until: "change".into(),
        why: Some("The point about the cold-start overshoot has no reply".into()),
        rules_said: None,
        seen: Default::default(),
    };
    records.set_field(114, "addressed", Some(value));
    let mut screen = Screen::with_records("addressed-why", 160, 40, &records);
    screen.keys("G");
    screen.press(KeyCode::Enter);
    assert!(screen.has("│ Changes Requested "), "{}", screen.text());
    assert!(
        screen.has("│ Addressed   partly · triage-script 2 h ago "),
        "{}",
        screen.text()
    );
    assert!(screen.has("│             The point about the cold-start "));
}

#[test]
fn r_makes_a_rule_from_a_value_set_by_hand_and_keeps_the_comments() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-rule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let before = "# How often gh-tui reads GitHub again.\nrefresh_minutes = 5\n\n\
                  # Reviews by the bot do not count.\n[repo.\"acme/rocket\"]\n\
                  ignore_reviewers = [\"ci-bot\"]\n";
    std::fs::write(&path, before).unwrap();
    let mut screen = on_114("rule");
    screen.app.set_config_path(Some(path.clone()));
    screen.keys("R");
    assert!(
        screen.has("#114 follows the rules. Set a value by hand with e first."),
        "{}",
        screen.text()
    );

    screen.keys("e");
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Enter);
    screen.keys("R");
    assert!(screen.has(" Make a rule from #114 "), "{}", screen.text());
    assert!(screen.has("You set Reviewed. The rules say Author Responded, from rule 3."));
    assert!(screen.has("[x] is:pr "), "{}", screen.text());
    assert!(screen.has("[x] decision:changes_requested "));
    assert!(screen.has("[x] responded:yes "));
    assert!(screen.has("from the rule that matched"));
    assert!(screen.has("[ ] checks:passing "));
    assert!(screen.has("true on #114"));
    assert!(screen.has("Changes  #114  set by hand: the rule gives it, so it is cleared"));
    assert!(
        screen.has("#104  Author Responded → Reviewed"),
        "{}",
        screen.text()
    );
    assert!(
        screen.has("before = \"author_responded\""),
        "{}",
        screen.text()
    );
    assert!(screen.has("makes it rule 3."));
    assert!(screen.has("space tick   enter save   esc drop"));

    let line = screen
        .lines()
        .iter()
        .position(|l| l.contains("[ ] checks:passing"))
        .unwrap();
    let at = screen
        .lines()
        .iter()
        .position(|l| l.contains("▌[x] is:pr"))
        .unwrap();
    for _ in at..line {
        screen.press(KeyCode::Down);
    }
    screen.keys(" ");
    assert!(screen.has("[x] checks:passing "), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Added a rule to config.toml, as rule 3. It gives what you set by hand on #114"),
        "{}",
        screen.text()
    );
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.starts_with(before),
        "the file as it was comes first:\n{after}"
    );
    assert!(
        after.contains(
            "\n# Made with R from #114 on 2026-12-08: you set Reviewed where the rules gave \
             Author Responded.\n[[field.status.extra]]\nbefore = \"author_responded\"\n\
             when = \"is:pr decision:changes_requested responded:yes checks:passing\"\n\
             then = \"reviewed\"\n"
        ),
        "{after}"
    );
    let config = Config::load(Some(&path)).unwrap();
    assert_eq!(config.rules("acme/rocket").computed.problems(), []);
    assert_eq!(
        kept_on(&screen, 114, "status"),
        None,
        "the rule gives it now"
    );
    assert!(screen.has("│ Reviewed "), "{}", screen.text());
    assert!(screen.has("│ Rule 3, extra rule 1 of [field.status]: is:pr "));
    assert!(!screen.has("✎"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_rule_made_where_a_rule_of_yours_matched_goes_just_above_it() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-rule-above-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let text = "# Passing checks are enough after a response.\n[[field.status.extra]]\n\
                before = \"author_responded\"\n\
                when = \"is:pr decision:changes_requested responded:yes checks:passing\"\n\
                then = \"reviewed\"\n";
    std::fs::write(&path, text).unwrap();
    let mut screen = Screen::build_with("rule-above", 160, 40, None, None, &config(text));
    screen.app.set_config_path(Some(path.clone()));
    screen.keys("G");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("│ Rule 3, extra rule 1 of [field.status]: is:pr "),
        "{}",
        screen.text()
    );
    screen.keys("echanges");
    screen.press(KeyCode::Enter);
    screen.keys("R");
    assert!(
        screen.has("You set Changes Requested. The rules say Reviewed, from rule 3."),
        "{}",
        screen.text()
    );
    assert!(screen.has("[x] checks:passing "), "{}", screen.text());
    let line = screen
        .lines()
        .iter()
        .position(|l| l.contains("[ ] author:bob"))
        .unwrap();
    let at = screen
        .lines()
        .iter()
        .position(|l| l.contains("▌[x] is:pr"))
        .unwrap();
    for _ in at..line {
        screen.press(KeyCode::Down);
    }
    screen.keys(" ");
    assert!(screen.has("makes it rule 3."), "{}", screen.text());
    screen.press(KeyCode::Enter);
    let after = std::fs::read_to_string(&path).unwrap();
    let new = after.find("author:bob").expect("the new rule");
    let yours = after.find("# Passing checks").expect("the comment stays");
    assert!(new < yours, "the new rule comes first:\n{after}");
    assert!(
        screen.has("│ Rule 3, extra rule 1 of [field.status]: is:pr "),
        "{}",
        screen.text()
    );
    assert!(screen.has("│ Changes Requested "), "{}", screen.text());
    assert_eq!(
        kept_on(&screen, 114, "status"),
        None,
        "the rule gives it now"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn e_and_r_are_in_the_list_of_keys() {
    let mut screen = Screen::new("keys-e-r", 132, 40);
    screen.keys("?");
    assert!(
        screen.has("Set the status or a field by hand"),
        "{}",
        screen.text()
    );
    assert!(screen.has("Make a rule from a value by hand"));
}

fn unit_keys(screen: &Screen) -> Vec<u64> {
    let lines = screen.lines();
    let table = lines.iter().skip_while(|line| !line.contains("Issue ← PR"));
    table
        .skip(1)
        .filter_map(|line| {
            let first = line.split_whitespace().find(|word| word.starts_with('#'))?;
            first.trim_start_matches('#').parse().ok()
        })
        .collect()
}

fn unit_line(screen: &Screen, key: u64) -> String {
    let lines = screen.lines();
    let found = lines.iter().find(|line| {
        line.split_whitespace().find(|word| word.starts_with('#')) == Some(&format!("#{key}"))
    });
    found
        .cloned()
        .unwrap_or_else(|| panic!("no line for #{key}:\n{}", screen.text()))
}

fn merged_pr(number: u64, closes: &[u64]) -> MergedPr {
    MergedPr {
        number,
        title: format!("Merged {number}"),
        url: format!("https://github.com/acme/rocket/pull/{number}"),
        author: "ann".to_owned(),
        merged_at: "2026-12-07T09:00:00Z".parse().unwrap(),
        base: "main".to_owned(),
        head: format!("feature/{number}"),
        is_fork: false,
        closes: closes
            .iter()
            .map(|&number| IssueRef {
                number,
                title: format!("Issue {number}"),
            })
            .collect(),
    }
}

#[test]
fn work_draws_one_line_per_unit_with_its_stage_and_next() {
    let read = fixture_issues();
    let issue = read.issues.iter().find(|issue| issue.number == 72).unwrap();
    let mut records = Records::default();
    let started = gh_tui::records::FieldValue {
        v: true.into(),
        by: "ann".into(),
        at: "2026-12-08T08:00:00Z".parse().unwrap(),
        basis: gh_tui::records::issue_basis(issue),
        until: "never".into(),
        why: None,
        rules_said: None,
        seen: Default::default(),
    };
    records.set_field(72, "started", Some(started));
    let config = Config::default();
    let mut screen = Screen::opening("units-work", 132, 40, None, Some(&records), &config);
    let mut merged = fixture_merged();
    merged.prs.push(merged_pr(92, &[63]));
    screen.app.load_merged(merged, Vec::new());
    screen.draw();
    assert!(screen.has(" Units of work "), "{}", screen.text());
    assert_eq!(
        unit_keys(&screen),
        [
            63, 72, 78, 81, 85, 88, 89, 90, 93, 95, 97, 98, 99, 100, 101, 103, 104, 105, 106, 107,
            109, 110, 111, 112, 115, 116
        ],
        "one line each, and #87 merged more than three days ago: {}",
        screen.text()
    );
    let cases: [(u64, &str, &str); 23] = [
        (63, "Started", ""),
        (72, "Started", ""),
        (78, "New", ""),
        (81, "Assigned", "you"),
        (85, "New", ""),
        (88, "PR open", "cy"),
        (89, "Done", ""),
        (93, "Reviewed", "cy"),
        (95, "PR open", "you, flight-software"),
        (97, "Started", ""),
        (98, "Done", ""),
        (101, "PR open", "you"),
        (103, "Reviewed", "cy"),
        (104, "Reviewed", "bob"),
        (105, "Reviewed", "eli"),
        (106, "Reviewed", "bob"),
        (107, "Approved", "cy"),
        (109, "PR open", "dee"),
        (110, "PR open", "dee"),
        (111, "PR open", "guest"),
        (112, "Reviewed", "you"),
        (115, "New", ""),
        (116, "Assigned", "cy"),
    ];
    for (key, stage, next) in cases {
        let line = unit_line(&screen, key);
        let pips = line.rfind(['▮', '▯']).unwrap();
        let after = line[pips + '▮'.len_utf8()..]
            .strip_prefix(&format!(" {stage} "))
            .unwrap_or_else(|| panic!("#{key} is not {stage}: {line}"))
            .trim_start();
        if next.is_empty() {
            assert!(after.starts_with(char::is_numeric), "#{key}: {line}");
        } else {
            assert!(after.starts_with(next), "#{key}: {line}");
        }
    }
    assert!(unit_line(&screen, 93).contains("#93  ←#114  Gimbal overshoots"));
    assert!(unit_line(&screen, 93).contains("▮▮▮▮▮▮▯▯▯ Reviewed"));
    assert!(
        unit_line(&screen, 63).contains("#63  ←#92 "),
        "a merge, the issue open"
    );
    assert!(unit_line(&screen, 101).contains("      #101  Parse launch windows"));
    assert!(unit_line(&screen, 97).contains("#97  ←#117"), "a draft");
    assert!(screen.has("1-9 stage"), "{}", screen.text());
}

#[test]
fn e_on_a_unit_sets_the_pull_request_in_focus_and_addressed_moves_its_stage() {
    let config = Config::default();
    // Narrow, so that the details cover the list and their row of keys has room.
    let mut screen = Screen::opening("units-e", 100, 60, None, None, &config);
    screen.keys("gjjjjjjjj");
    assert!(
        unit_line(&screen, 93).starts_with("│▌  #93 "),
        "{}",
        screen.text()
    );
    assert!(unit_line(&screen, 93).contains("▮▮▮▮▮▮▯▯▯ Reviewed"));
    screen.press(KeyCode::Enter);
    assert!(screen.has("│ ▌ Pull request #114 ─"), "{}", screen.text());
    assert!(
        screen.has("n write note   e edit   o open"),
        "{}",
        screen.text()
    );
    assert!(!screen.has("R rule"), "nothing is set by hand yet");

    screen.keys("e");
    assert!(
        screen.has(" Fields of #114 "),
        "the part in focus: {}",
        screen.text()
    );
    screen.keys("yes");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Set addressed to yes on #114"),
        "{}",
        screen.text()
    );
    assert!(screen.has("│ ▌▮ Addressed "), "{}", screen.text());
    assert!(screen.has("│ Addressed   yes · you 0 s ago "));
    screen.press(KeyCode::Esc);
    let line = unit_line(&screen, 93);
    assert!(line.contains("▮▮▮▮▮▮▮▯▯ Addressed"), "{line}");

    screen.press(KeyCode::Enter);
    screen.keys("e");
    assert!(
        screen.has("▌ Review Addressed     status, now"),
        "{}",
        screen.text()
    );
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Set #114 to Reviewed by hand"),
        "{}",
        screen.text()
    );
    assert!(screen.has("│ ▌▮ Reviewed "), "{}", screen.text());
    assert!(screen.has("e edit   R rule"), "{}", screen.text());
    screen.keys("R");
    assert!(screen.has(" Make a rule from #114 "), "{}", screen.text());
}

#[test]
fn an_issue_one_of_its_two_pull_requests_closed_stays_one_line_at_the_open_ones_stage() {
    let config = Config::default();
    let mut screen = Screen::opening("units-closed", 132, 40, None, None, &config);
    // #92 merged into main and GitHub closed #93. #114, still open, also closes #93.
    let mut issues = fixture_issues();
    issues.issues.retain(|issue| issue.number != 93);
    screen.read_issues(issues);
    let mut merged = fixture_merged();
    merged.prs.push(merged_pr(92, &[93]));
    screen.app.load_merged(merged, Vec::new());
    screen.draw();
    let keys = unit_keys(&screen);
    assert_eq!(keys.iter().filter(|&&key| key == 93).count(), 1);
    assert!(!keys.contains(&114) && !keys.contains(&92), "{keys:?}");
    let line = unit_line(&screen, 93);
    assert!(line.contains("#93  ←#114 +1  Gimbal overshoots"), "{line}");
    assert!(
        line.contains("▮▮▮▮▮▮▯▯▯ Reviewed   cy"),
        "#114's stage: {line}"
    );

    screen.keys("/#93");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("│ Issue #93 (closed), pull request #114 and "),
        "{}",
        screen.text()
    );
    assert!(screen.has("│ pull request #92 (merged) "));
}

#[test]
fn a_done_unit_leaves_after_keep_done() {
    let defaults = Config::default();
    let mut screen = Screen::opening("units-done", 132, 40, None, None, &defaults);
    screen.keys("9");
    assert_eq!(
        unit_keys(&screen),
        [89, 98],
        "#87's merge is older than three days: {}",
        screen.text()
    );
    assert!(unit_line(&screen, 89).contains("#89  ←#96   Uplink handshake times out"));
    assert!(unit_line(&screen, 89).contains("▮▮▮▮▮▮▮▮▮ Done"));
    // Three days after #96 merged, with no read of GitHub since.
    screen
        .app
        .set_headless("2026-12-10T16:00:00Z".parse().unwrap());
    screen.draw();
    assert_eq!(unit_keys(&screen), [0; 0], "{}", screen.text());
    screen.press(KeyCode::Esc);
    assert!(!unit_keys(&screen).contains(&89));

    let off = config("[units]\nkeep_done = \"0d\"");
    let mut screen = Screen::opening("units-done-off", 132, 40, None, None, &off);
    screen.keys("9");
    assert_eq!(unit_keys(&screen), [0; 0], "{}", screen.text());
}

#[test]
fn a_units_details_show_its_parts_and_keys_act_on_the_one_in_focus() {
    let config = Config::default();
    let mut screen = Screen::opening("units-details", 132, 60, None, None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    for text in [
        " Unit ",
        "│ IMU drift grows after 20 minutes of flight ",
        "│ Issue #88 and pull request #108 ",
        "│ ▌▮ PR open ",
        "│  ▯ Reviewed ",
        "│ Rule 5: has:pr pr.draft:no ",
        "│ Next  cy ",
        "│ Rule 3: stage:pr_open → pr.author ",
        "│   Issue #88 ─",
        "│ Thumbs up   4 ",
        "│ ▌ Pull request #108 ─",
        "│ Stage 2: fuse the IMU through the trait ",
        "[ ] issue   p page   n write note",
    ] {
        assert!(screen.has(text), "{text}: {}", screen.text());
    }
    assert!(screen.has("[ ] part"), "the key bar: {}", screen.text());
    screen.keys("y");
    assert!(
        screen.has("Copied the link to #108"),
        "the next move is #108's author's"
    );
    screen.keys("n");
    assert!(screen.has(" Note on #108 "), "{}", screen.text());
    screen.press(KeyCode::Esc);

    screen.keys("]");
    assert!(screen.has("│ ▌ Issue #88 ─"), "{}", screen.text());
    assert!(screen.has("│   Pull request #108 ─"));
    assert!(screen.has("[ ] pull request   p page   n write note "));
    screen.keys("n");
    assert!(screen.has(" Note on issue #88 "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.keys("p");
    assert!(screen.has(" Issue #88 "), "the preview: {}", screen.text());
    assert!(screen.has("What happens"));
    screen.press(KeyCode::Esc);
    screen.keys("[");
    assert!(screen.has("│ ▌ Pull request #108 ─"), "{}", screen.text());
    screen.keys("y");
    assert!(screen.has("Copied the link to #108"));
}

#[test]
fn a_unit_is_read_and_marked_with_its_parts() {
    let config = Config::default();
    let mut screen = Screen::opening("units-read", 132, 40, None, None, &config);
    // #108 of #88 changed, and so did #101, which is a unit of its own.
    screen.read(requested_on_101_and(&[108]));
    assert_eq!(screen.unread(), [88, 101], "{}", screen.text());
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    assert_eq!(screen.unread(), Vec::<u64>::new(), "the details read it");
    assert!(!Records::load(&screen.records).unwrap().is_unread(108));
    screen.keys("u");
    assert!(screen.has("Marked #88 unread"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    assert!(
        records.is_unread(88) && records.is_unread(108),
        "both parts"
    );
    assert_eq!(screen.unread(), [88]);
    screen.keys("u");
    let records = Records::load(&screen.records).unwrap();
    assert!(!records.is_unread(88) && !records.is_unread(108));
}

#[test]
fn a_plugin_key_acts_on_the_pull_request_in_focus() {
    let plugins = fixture_plugins();
    let config = Config::default();
    let mut screen = Screen::opening("units-plugin", 132, 40, Some(&plugins), None, &config);
    assert!(screen.has("h fake"), "{}", screen.text());
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("h");
    assert!(screen.has("Done: poke"), "{}", screen.text());
    // The fake plugin keeps each request under #101.
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("fake", 101).unwrap();
    assert_eq!(request["prs"][0]["pr"]["number"], 108);
}

#[test]
fn a_plugin_key_acts_on_the_issue_in_focus_when_the_plugin_asks_for_issues() {
    let dir = plugin_for_both("units-both");
    let config = Config::default();
    let mut screen = Screen::opening("units-both", 132, 40, Some(&dir), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("[");
    assert!(screen.has("▌ Issue #88 ─"), "{}", screen.text());
    assert!(
        screen.has("both        » Tab 9 · agent working"),
        "the unit's details have the issue's row: {}",
        screen.text()
    );
    screen.keys("h");
    assert!(screen.has("Done: poke"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("both", 1).unwrap();
    assert_eq!(request["issues"][0]["issue"]["number"], 88, "{request}");
    std::fs::remove_dir_all(dir).unwrap();

    let plugins = fixture_plugins();
    let mut screen = Screen::opening("units-pr-only", 132, 40, Some(&plugins), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("[");
    screen.keys("h");
    assert!(
        screen.has("fake acts on pull requests only"),
        "{}",
        screen.text()
    );
}

#[test]
fn my_move_and_reviewing_list_the_units_for_you() {
    let config = Config::default();
    let mut screen = Screen::opening("units-mine", 132, 40, None, None, &config);
    screen.open("my move");
    assert_eq!(unit_keys(&screen), [81, 95, 101, 112], "{}", screen.text());
    screen.open("reviewing");
    assert_eq!(unit_keys(&screen), [95, 106, 107], "{}", screen.text());
    screen.open("work");
    screen.keys("m");
    assert_eq!(
        unit_keys(&screen),
        [81, 95, 99, 101, 104, 106, 107, 112],
        "a unit you have a role in: {}",
        screen.text()
    );
}

/// A 4×4 green PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x02, 0x00, 0x00, 0x00, 0x26, 0x93, 0x09,
    0x29, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x58, 0xf6, 0x78, 0x21,
    0x1c, 0x31, 0x10, 0xc7, 0x01, 0x00, 0x84, 0xf1, 0x22, 0xa1, 0x1c, 0x0d, 0x9f, 0x57, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A folder with plugin `notes`, which acts on pull requests and issues, asks for whole
/// units and gives its files to the page, as `plugins/notes-dir` does, and the files it
/// shows in `notes/files`. `show` marks pull request #108 with `P`, and issues #88 and #93
/// with `I`, each with rows. `open`, run by `N` or by the page, keeps the request it was
/// sent under #1 and names the files of #88 and #108. On #101 it says there is no folder.
fn notes_plugin(name: &str) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt as _;
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let folder = dir.join("notes");
    let files = folder.join("files");
    std::fs::create_dir_all(files.join("Issue-88")).unwrap();
    std::fs::create_dir_all(files.join("PR-108/shots")).unwrap();
    std::fs::write(
        files.join("Issue-88/triage.md"),
        "# Triage of #88\n\nThe IMU drifts.\n",
    )
    .unwrap();
    let points: String = (1..=40).map(|n| format!("Point {n}.\n\n")).collect();
    std::fs::write(
        files.join("PR-108/review.md"),
        format!(
            "# Review of #108\n\n![chart](shots/chart.png)\n\n![gone](shots/gone.png)\n\n{points}"
        ),
    )
    .unwrap();
    std::fs::write(
        files.join("PR-108/fixes.patch"),
        "--- a/imu.rs\n+++ b/imu.rs\n-old line\n+new line\n",
    )
    .unwrap();
    std::fs::write(files.join("PR-108/shot.png"), PNG).unwrap();
    std::fs::write(files.join("PR-108/shots/chart.png"), PNG).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "notes", "heading": "≡", "run": ["sh", "./notes.sh"],
            "kinds": ["pr", "issue"], "whole_units": true, "preview": "open",
            "keys": [{"key": "N", "action": "open", "help": "Read the notes"}]}"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("notes.sh"),
        r##"input=$(cat)
printf '%s\n' "$input" >> "$GH_TUI_PLUGIN_DIR/request"
case "$1" in
show)
  printf '%s' '{"show": {
    "108": {"mark": "P", "color": "subtext", "line": "4 files, newest 2 d ago", "rows": [
      {"text": "review", "detail": "2 d"},
      {"text": "fixes.patch", "detail": "3 d", "color": "overlay"},
      {"text": "1 file that is not text", "color": "overlay"}]},
    "88": {"mark": "I", "color": "subtext", "line": "1 file, newest 5 h ago",
           "rows": [{"text": "triage", "detail": "5 h"}]},
    "93": {"mark": "I", "color": "subtext", "line": "1 file, newest 1 d ago",
           "rows": [{"text": "plan", "detail": "1 d"}]}}}'
  ;;
open)
  case "$input" in
  *'"number":101'*)
    printf '%s' '{"message": "No notes folder: looked in ~/notes/projects/acme/rocket/PR-101"}'
    exit 0
    ;;
  esac
  case "$input" in *'"focus":88'*) open=0 ;; *) open=1 ;; esac
  f="$GH_TUI_PLUGIN_DIR/files"
  printf '{"data": {"1": %s}, "reader": {"title": "Notes on #88 and #108", "open": %s,
    "tabs": [{"label": "triage", "path": "%s/Issue-88/triage.md", "number": 88},
             {"label": "review", "path": "%s/PR-108/review.md", "number": 108},
             {"label": "fixes.patch", "path": "%s/PR-108/fixes.patch", "number": 108},
             {"label": "shot.png", "path": "%s/PR-108/shot.png", "number": 108}]}}' \
    "$input" "$open" "$f" "$f" "$f" "$f"
  ;;
esac"##,
    )
    .unwrap();
    dir
}

/// The first row of the open file's text, under the line about it and the rule.
fn page_top(screen: &Screen) -> String {
    let lines = screen.lines();
    let top = lines.iter().position(|line| line.contains("╭")).unwrap();
    lines[top + 3].clone()
}

#[test]
fn a_unit_shows_the_mark_of_the_part_that_gives_its_stage_else_its_issues() {
    let dir = notes_plugin("notes-marks");
    let config = Config::default();
    let screen = Screen::opening("notes-marks", 132, 40, Some(&dir), None, &config);
    assert!(screen.has("Issue ← PR  ≡  Title"), "{}", screen.text());
    let both = unit_line(&screen, 88);
    assert!(
        both.contains("#88  ←#108  P  IMU drift"),
        "#108 gives #88 its stage: {both}"
    );
    let issue = unit_line(&screen, 93);
    assert!(
        issue.contains("←#114  I  Gimbal"),
        "#114 has no mark, so the issue's: {issue}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_draws_rows_under_its_row_in_each_part_of_a_unit() {
    let dir = notes_plugin("notes-rows");
    let config = Config::default();
    let mut screen = Screen::opening("notes-rows", 132, 100, Some(&dir), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    let lines = screen.lines();
    let at = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle}: {}", screen.text()))
    };
    let issue = at("Issue #88 ─");
    let pr = at("Pull request #108 ─");
    let triage = at("notes       I 1 file, newest 5 h ago");
    assert!(issue < triage && triage < pr, "{}", screen.text());
    assert!(lines[triage + 1].contains("            triage"));
    assert!(
        lines[triage + 1]
            .trim_end_matches([' ', '│'])
            .ends_with("5 h")
    );
    let review = at("notes       P 4 files, newest 2 d ago");
    assert!(pr < review, "{}", screen.text());
    assert!(lines[review + 1].contains("            review"));
    assert!(lines[review + 2].contains("            fixes.patch"));
    assert!(lines[review + 3].contains("            1 file that is not text"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn n_opens_the_units_page_on_the_first_note_of_the_part_in_focus() {
    let dir = notes_plugin("notes-read");
    let config = Config::default();
    let mut screen = Screen::opening("notes-read", 132, 40, Some(&dir), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("N");
    assert!(
        screen.has(" Issue #88 ← #108  IMU drift grows after 20 minutes of flight"),
        "{}",
        screen.text()
    );
    assert!(
        screen.has("1 #88 │ 2 triage ┃ 3 #108 │ 4 Files │ 5 review │ 6 fixes.patch │ 7 shot.png"),
        "each part's conversation, then its files: {}",
        screen.text()
    );
    assert_eq!(
        screen.color("5 review"),
        Color::Rgb(0xb4, 0xbe, 0xfe),
        "the first file of #108, in focus, is open, in lavender"
    );
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("notes", 1).unwrap();
    assert_eq!(request["issues"][0]["issue"]["number"], 88, "{request}");
    assert_eq!(request["prs"][0]["pr"]["number"], 108);
    assert_eq!(request["focus"], 108);

    assert!(screen.has("Review of #108"), "rendered: {}", screen.text());
    assert!(!screen.has("# Review"), "{}", screen.text());
    assert!(
        !screen.has("[picture: chart]"),
        "read from beside the file: {}",
        screen.text()
    );
    assert!(screen.has("[picture: gone] could not read it"));
    assert!(screen.has("╭ review.md "), "{}", screen.text());
    assert!(screen.has(" PR-108/ ╮"), "its folder: {}", screen.text());
    assert!(screen.has("tab next"), "{}", screen.text());

    screen.keys("jjjjjjjjjj");
    let scrolled = note_top(&screen);
    assert!(!scrolled.contains("Review of #108"), "{}", screen.text());
    screen.press(KeyCode::Tab);
    assert!(screen.has("-old line"), "{}", screen.text());
    assert_eq!(
        screen.color("old line"),
        Color::Rgb(0xf3, 0x8b, 0xa8),
        "a diff, in red"
    );
    screen.press(KeyCode::BackTab);
    assert_eq!(note_top(&screen), scrolled, "the review kept its place");
    screen.keys("2");
    assert!(screen.has("Triage of #88"), "{}", screen.text());
    assert!(
        screen.has("│ #88  Fix Open"),
        "the contents name the part: {}",
        screen.text()
    );
    screen.keys("7");
    assert!(
        screen.has("It is not text, so it has no page here."),
        "{}",
        screen.text()
    );
    screen.keys("y");
    assert!(screen.has("Copied the path of shot.png"));
    screen.keys("[");
    assert!(screen.has("╭ Conversation "), "{}", screen.text());
    assert!(screen.has("What happens"), "#88's: {}", screen.text());
    screen.keys("N");
    assert!(
        screen.has("Triage of #88"),
        "N on the page: the first note of the open part: {}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    assert!(!screen.has("Issue #88 ← #108"), "{}", screen.text());
    assert!(screen.has(" Work "), "back on the list: {}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn e_edits_the_open_file_and_a_file_that_changes_is_read_again_in_its_place() {
    let dir = notes_plugin("notes-edit");
    let config = Config::default();
    let mut screen = Screen::opening("notes-edit", 132, 40, Some(&dir), None, &config);
    screen.app.set_editor("printf 'Added by the editor.\\n' >>");
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("N2");
    assert!(screen.has("Triage of #88"), "{}", screen.text());
    assert!(!screen.has("Added by the editor."));
    screen.keys("e");
    assert!(screen.has("Added by the editor."), "{}", screen.text());

    screen.keys("5jjjj");
    let place = page_top(&screen);
    assert!(screen.has("Point 9."), "{}", screen.text());
    let review = dir.join("notes/files/PR-108/review.md");
    let text = std::fs::read_to_string(&review).unwrap();
    std::fs::write(
        &review,
        text.replace("Point 9.", "Point 9, changed on disk."),
    )
    .unwrap();
    screen.draw();
    assert!(screen.has("Point 9, changed on disk."), "{}", screen.text());
    assert_eq!(page_top(&screen), place, "in its place");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn n_on_one_item_sends_it_alone_and_says_when_it_has_no_folder() {
    let dir = notes_plugin("notes-one");
    let mut screen = Screen::with_plugins("notes-one", 132, 40, &dir);
    screen.keys("/#108");
    screen.press(KeyCode::Enter);
    screen.keys("N");
    assert!(screen.has(" Pull request #108 "), "{}", screen.text());
    assert!(
        screen.has("1 #108 │ 2 Files │ 3 review │ 4 fixes.patch │ 5 shot.png"),
        "#88's file is not for this page: {}",
        screen.text()
    );
    assert!(screen.has("Review of #108"), "{}", screen.text());
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("notes", 1).unwrap();
    assert_eq!(request["prs"].as_array().unwrap().len(), 1, "{request}");
    assert_eq!(request["prs"][0]["pr"]["number"], 108);
    assert_eq!(request["issues"], serde_json::json!([]));
    assert_eq!(request["focus"], 108);
    screen.keys("q");
    assert!(!screen.has(" Pull request #108 "), "{}", screen.text());

    screen.press(KeyCode::Esc);
    screen.keys("/#101");
    screen.press(KeyCode::Enter);
    screen.keys("N");
    assert!(
        screen.has("No notes folder: looked in ~/notes/projects/acme/rocket/PR-101"),
        "{}",
        screen.text()
    );
    assert!(
        !screen.has(" Pull request #101 "),
        "no page: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A screen on List with the notes plugin, #108 selected, and any pull request's
/// conversation read as #104's is.
fn on_108(name: &str, width: u16, height: u16) -> (Screen, PathBuf) {
    let dir = notes_plugin(name);
    let mut screen = Screen::with_plugins(name, width, height, &dir);
    let conversation = include_str!("fixtures/pull-104.json");
    let conversation = github::parse_conversation("acme/rocket", 104, conversation).unwrap();
    screen.app.show_conversation(108, conversation);
    screen.keys("/#108");
    screen.press(KeyCode::Enter);
    (screen, dir)
}

#[test]
fn p_shows_the_page_with_its_tabs_and_the_details_beside_them() {
    let (mut screen, dir) = on_108("page-wide", 132, 36);
    screen.keys("p");
    let text = screen.text();
    assert!(
        screen.has(" Pull request #108  Stage 2: fuse the IMU through the trait"),
        "{text}"
    );
    assert!(screen.has("esc back to List"), "{text}");
    assert!(
        screen.has(" 1 #108 │ 2 Files 3 │ 3 review │ 4 fixes.patch │ 5 shot.png"),
        "{text}"
    );
    assert!(screen.has("╭ Conversation "), "{text}");
    assert!(
        screen.has("Nice saving. Three things before it goes in."),
        "{text}"
    );
    assert!(screen.has("╭ Details "), "beside it: {text}");
    assert!(
        !screen.has("│ Stage 2: fuse the IMU through the trait"),
        "the title is in the header only: {text}"
    );
    assert!(screen.has("│   review "), "{text}");
    assert!(screen.has("│   tab or a click opens one"), "{text}");
    assert!(screen.has("e fields") && screen.has("z unfold"), "{text}");
    screen.keys("3");
    assert!(
        screen.has("e edit"),
        "the keys follow the tab: {}",
        screen.text()
    );
    assert!(!screen.has("z unfold"), "{}", screen.text());
    screen.keys("1y");
    assert!(screen.has("Copied the link to #108"), "{}", screen.text());

    screen.keys("3");
    assert!(screen.has("╭ review.md "), "{}", screen.text());
    assert!(
        screen.has("╭ Contents "),
        "a note's contents in place of the details: {}",
        screen.text()
    );
    screen.keys("1");
    let row = screen.find("  fixes.patch ");
    screen.click(row);
    assert!(
        screen.has("╭ fixes.patch "),
        "a click on its row in the details opens its tab: {}",
        screen.text()
    );
    screen.keys("y");
    assert!(
        screen.has("Copied the path of fixes.patch"),
        "{}",
        screen.text()
    );

    screen.press(KeyCode::Enter);
    assert!(
        !screen.has("╭ Contents "),
        "enter hides them: {}",
        screen.text()
    );
    screen.press(KeyCode::Enter);
    assert!(screen.has("╭ Contents "));
    screen.press(KeyCode::Esc);
    assert!(!screen.has(" Pull request #108 "), "{}", screen.text());
    assert!(
        screen.has("▌  108  P  Stage 2"),
        "back on #108: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn below_110_columns_enter_shows_the_details_over_the_page_and_esc_hides_them() {
    let (mut screen, dir) = on_108("page-narrow", 100, 30);
    screen.keys("p");
    assert!(screen.has(" Pull request #108 "), "{}", screen.text());
    assert!(!screen.has("╭ Details "), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(screen.has("╭ Details "), "{}", screen.text());
    assert!(screen.has("esc back"), "{}", screen.text());
    screen.press(KeyCode::Esc);
    assert!(!screen.has("╭ Details "), "{}", screen.text());
    assert!(screen.has(" Pull request #108 "), "esc hides them first");
    screen.press(KeyCode::Esc);
    assert!(
        !screen.has(" Pull request #108 "),
        "then leaves: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn p_on_a_unit_shows_each_parts_tabs_and_the_details_follow_the_open_part() {
    let dir = notes_plugin("page-unit");
    let config = Config::default();
    let mut screen = Screen::opening("page-unit", 132, 50, Some(&dir), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("p");
    assert!(screen.has(" Issue #88 ← #108 "), "{}", screen.text());
    assert!(screen.has("esc back to Work"), "{}", screen.text());
    assert!(
        screen.has("1 #88 │ 2 triage ┃ 3 #108 │ 4 Files │ 5 review │ 6 fixes.patch │ 7 shot.png"),
        "{}",
        screen.text()
    );
    assert!(screen.has("╭ Unit "), "{}", screen.text());
    assert!(
        screen.has("│ ▌ Pull request #108 ─"),
        "on #108, in focus: {}",
        screen.text()
    );
    assert_eq!(screen.color("3 #108"), Color::Rgb(0xb4, 0xbe, 0xfe));
    screen.keys("[");
    assert_eq!(screen.color("1 #88"), Color::Rgb(0xb4, 0xbe, 0xfe));
    assert!(screen.has("│ ▌ Issue #88 ─"), "{}", screen.text());
    assert!(
        screen.has("What happens"),
        "#88's conversation: {}",
        screen.text()
    );
    screen.keys("n");
    assert!(
        screen.has(" Note on issue #88 "),
        "n on the open part: {}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    screen.keys("]");
    assert!(screen.has("│ ▌ Pull request #108 ─"), "{}", screen.text());
    screen.keys("y");
    assert!(screen.has("Copied the link to #108"), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pull_request_has_files_even_without_a_preview_plugin() {
    let mut screen = Screen::new("page-plain", 132, 40);
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    assert!(screen.has("1 #104 │ 2 Files 3"), "{}", screen.text());
    assert!(screen.has("tab next"), "{}", screen.text());
    let plugins = fixture_plugins();
    let mut screen = Screen::with_plugins("page-no-preview", 132, 40, &plugins);
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    assert!(
        screen.has("1 #104 │ 2 Files 3") && !screen.has("Files 3 │ 3"),
        "a plugin without preview adds no tabs: {}",
        screen.text()
    );
}

#[test]
fn a_plugin_that_fails_leaves_the_page_working_on_the_conversation() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-page-fails-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("broken");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "broken", "run": ["sh", "./broken.sh"], "preview": "open"}"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("broken.sh"),
        "case \"$1\" in show) echo '{}' ;; *) echo 'no luck' >&2; exit 3 ;; esac\n",
    )
    .unwrap();
    let mut screen = Screen::with_plugins("page-fails", 132, 40, &dir);
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    assert!(screen.has("Plugin broken:"), "{}", screen.text());
    assert!(screen.has("Nice saving."), "{}", screen.text());
    screen.keys("y");
    screen.press(KeyCode::Esc);
    screen.keys("p");
    assert!(
        screen.has("Copied the link to #104"),
        "not again: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_page_keeps_its_item_when_a_read_of_github_closes_it() {
    let mut screen = Screen::new("page-closed", 132, 40);
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    let mut pulls = fixture_pulls();
    pulls.prs.retain(|pr| pr.number != 104);
    screen.read(pulls);
    assert!(
        screen.has(" Pull request #104 "),
        "the page stays: {}",
        screen.text()
    );
    assert!(
        screen.has("#104 is no longer open"),
        "not another item's details: {}",
        screen.text()
    );
    screen.keys("n");
    assert!(
        !screen.has(" Note on "),
        "no note on another item: {}",
        screen.text()
    );
    screen.keys("y");
    assert!(screen.has("Copied the link to #104"), "{}", screen.text());
}

#[test]
fn an_answer_for_a_page_that_closed_does_not_reach_the_next_one() {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-page-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("slow");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(dir.join("a.md"), "# A\n").unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "slow", "run": ["sh", "./slow.sh"], "preview": "open"}"#,
    )
    .unwrap();
    // Each page's file is named after its item, and the answer comes late.
    std::fs::write(
        folder.join("slow.sh"),
        format!(
            r#"case "$1" in
show) cat >/dev/null; echo '{{}}' ;;
*) n=$(cat | tr -d ' \n' | sed 's/.*"number":\([0-9]*\).*/\1/'); sleep 0.3
   printf '{{"message": "late", "reader": {{"title": "t", "tabs": [{{"label": "of-%s", "path": "{}"}}]}}}}' "$n" ;;
esac
"#,
            dir.join("a.md").display()
        ),
    )
    .unwrap();
    let mut screen = Screen::with_plugins("page-late", 132, 40, &dir);
    screen.app.start_plugins();
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    screen.press(KeyCode::Esc);
    screen.keys("jp");
    assert!(screen.has(" Pull request #105 "), "{}", screen.text());
    let started = std::time::Instant::now();
    while !screen.has("of-105") && started.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(50));
        screen.app.take_events();
        screen.draw();
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    screen.app.take_events();
    screen.draw();
    assert!(screen.has("3 of-105"), "{}", screen.text());
    assert!(
        !screen.has("of-104"),
        "#104's answer came to nothing: {}",
        screen.text()
    );
    assert!(
        !screen.has("late"),
        "the page asked, so no message: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn n_in_a_view_of_units_opens_the_units_page_even_of_one_part() {
    let dir = notes_plugin("notes-unit-one");
    let config = Config::default();
    let mut screen = Screen::opening("notes-unit-one", 132, 40, Some(&dir), None, &config);
    screen.keys("/#81");
    screen.press(KeyCode::Enter);
    screen.keys("N");
    assert!(screen.has("esc back to Work"), "{}", screen.text());
    assert!(
        screen.has("╭ Unit "),
        "the unit's details: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A folder with plugin `notes`, as [`notes_plugin`] has it, whose files for #108 are a
/// review with headings and a checklist, a patch, a note with no checklist and one with no
/// headings.
fn review_plugin(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("notes");
    let files = folder.join("files");
    std::fs::create_dir_all(&files).unwrap();
    let review = include_str!("../crates/ratatui-gfm/tests/fixtures/review-114.md");
    std::fs::write(files.join("rust-review.md"), review).unwrap();
    std::fs::write(
        files.join("fixes.patch"),
        "--- a/src/pid.rs\n+++ b/src/pid.rs\n@@ -1 +1 @@\n-old\n+new\n\
         --- a/tests/gimbal.rs\n+++ b/tests/gimbal.rs\n@@ -1 +1,2 @@\n-a\n+b\n+c\n",
    )
    .unwrap();
    std::fs::write(files.join("plain.md"), "# Plain\n\nNo boxes to tick.\n").unwrap();
    std::fs::write(files.join("bare.md"), "Nothing but text.\n").unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        r#"{"protocol": 1, "name": "notes", "run": ["sh", "./notes.sh"],
            "kinds": ["pr", "issue"], "whole_units": true, "preview": "open",
            "keys": [{"key": "N", "action": "open", "help": "Read the notes"}]}"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("notes.sh"),
        r#"cat >/dev/null
case "$1" in
show) echo '{}' ;;
open)
  f="$GH_TUI_PLUGIN_DIR/files"
  printf '{"reader": {"title": "t", "tabs": [
    {"label": "rust-review", "path": "%s/rust-review.md", "number": 108},
    {"label": "fixes.patch", "path": "%s/fixes.patch", "number": 108},
    {"label": "plain", "path": "%s/plain.md", "number": 108},
    {"label": "bare", "path": "%s/bare.md", "number": 108}]}}' "$f" "$f" "$f" "$f"
  ;;
esac"#,
    )
    .unwrap();
    dir
}

/// A screen on List with [`review_plugin`], on #108's page.
fn review_page(name: &str, width: u16, height: u16) -> (Screen, PathBuf) {
    let dir = review_plugin(name);
    let mut screen = Screen::with_plugins(name, width, height, &dir);
    screen.keys("/#108");
    screen.press(KeyCode::Enter);
    screen.keys("p");
    (screen, dir)
}

/// The first row of the open file's text.
fn note_top(screen: &Screen) -> String {
    page_top(screen)
        .split('│')
        .nth(1)
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn a_notes_contents_stand_beside_it_and_mark_the_section_it_is_in() {
    let (mut screen, dir) = review_page("contents", 132, 40);
    assert!(screen.has("╭ Details "), "the conversation has the details");
    screen.keys("3");
    let text = screen.text();
    assert!(screen.has("╭ Contents "), "{text}");
    assert!(screen.has("│ #108  Not Reviewed   ✓ checks"), "{text}");
    assert!(screen.has("│▌Rust review: acme/rocket #114"), "{text}");
    assert!(screen.has("│   Blockers "), "indented by level: {text}");
    assert!(screen.has("Checklist ━"), "{text}");
    assert!(screen.has(" 3 of 5 │"), "{text}");
    let minor = screen.find("  Minor ");
    let line = &screen.lines()[usize::from(minor.1)];
    assert!(line.contains("2/2"), "{line}");
    assert_eq!(
        screen.color("2/2"),
        Color::Rgb(0xa6, 0xe3, 0xa1),
        "all ticked, in green"
    );
    assert!(screen.has("J/K section"), "{}", screen.text());

    screen.keys("JJJ");
    assert!(
        screen.has("│▌    cold_start_overshoot runs the cold"),
        "the fourth heading: {}",
        screen.text()
    );
    assert_eq!(
        note_top(&screen),
        "cold_start_overshoot runs the cold gains warm on CI"
    );
    screen.keys("JJJJ");
    assert!(
        screen.has("│▌  Measured "),
        "the last, though the note cannot scroll that far: {}",
        screen.text()
    );
    screen.keys("K");
    assert!(screen.has("│▌  Minor "), "{}", screen.text());
    screen.keys("g");
    assert!(
        screen.has("│▌Rust review"),
        "scrolling marks by place: {}",
        screen.text()
    );
    let minor = screen.find("  Minor ");
    screen.click(minor);
    assert!(screen.has("│▌  Minor "), "{}", screen.text());
    assert!(
        !note_top(&screen).starts_with("Rust review"),
        "it went there: {}",
        screen.text()
    );

    let review = dir.join("notes/files/rust-review.md");
    let text = std::fs::read_to_string(&review).unwrap();
    std::fs::write(&review, text.replace("* [ ] Say where", "* [x] Say where")).unwrap();
    screen.draw();
    assert!(screen.has(" 4 of 5 │"), "read again: {}", screen.text());

    let status = screen.find("#108  Not Reviewed");
    screen.click(status);
    assert!(screen.has("╭ Conversation "), "{}", screen.text());
    assert!(screen.has("╭ Details "), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_patchs_contents_are_its_files_and_a_note_may_have_no_checklist_or_headings() {
    let (mut screen, dir) = review_page("contents-kinds", 132, 30);
    screen.keys("4");
    let text = screen.text();
    assert!(screen.has("╭ fixes.patch "), "{text}");
    let gimbal = screen.find(" tests/gimbal.rs ");
    let line = &screen.lines()[usize::from(gimbal.1)];
    assert!(line.contains("+2 −1"), "{line}");
    assert!(!screen.has("Checklist"), "{text}");
    screen.keys("5");
    assert!(screen.has("│▌Plain "), "{}", screen.text());
    assert!(!screen.has("Checklist"), "no checklist, no foot");
    screen.keys("6");
    assert!(screen.has("│ No headings. "), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn below_110_columns_enter_shows_the_contents_over_the_page() {
    let (mut screen, dir) = review_page("contents-narrow", 100, 30);
    screen.keys("3");
    assert!(!screen.has("╭ Contents "), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(screen.has("╭ Contents "), "{}", screen.text());
    let minor = screen.find("  Minor ");
    screen.click(minor);
    assert!(
        !screen.has("╭ Contents "),
        "a heading shows the note: {}",
        screen.text()
    );
    assert!(
        screen.has("│ Minor ") && screen.has("↑ PgUp"),
        "as far as the note scrolls: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn slash_searches_the_open_tab_and_n_goes_between_matches_until_esc() {
    let (mut screen, dir) = review_page("contents-search", 132, 40);
    screen.keys("3/overshoot");
    assert!(
        screen.has("/overshoot"),
        "typed in the key bar: {}",
        screen.text()
    );
    screen.press(KeyCode::Enter);
    assert!(screen.has("/overshoot  1 of "), "{}", screen.text());
    screen.keys("n");
    assert!(screen.has("/overshoot  2 of "), "{}", screen.text());
    let first = note_top(&screen);
    screen.keys("n");
    assert_ne!(note_top(&screen), first, "{}", screen.text());
    screen.keys("N");
    assert_eq!(note_top(&screen), first);
    screen.press(KeyCode::Esc);
    assert!(!screen.has("/overshoot"), "{}", screen.text());
    assert!(screen.has("╭ rust-review.md "), "esc ended the search only");
    screen.keys("n");
    assert!(
        screen.has(" Note on #108 "),
        "n writes a note again: {}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    screen.keys("/nothing-like-it");
    screen.press(KeyCode::Enter);
    assert!(screen.has("no match"), "{}", screen.text());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ctrl_d_and_ctrl_u_go_half_a_page() {
    let (mut screen, dir) = review_page("contents-half", 132, 24);
    screen.keys("3");
    let top = note_top(&screen);
    let ctrl = |c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    screen.send(ctrl('d'));
    assert_ne!(note_top(&screen), top, "{}", screen.text());
    screen.send(ctrl('u'));
    assert_eq!(note_top(&screen), top);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Whether there is a Neovim to embed. Without one, the tests of it say so and pass.
fn has_neovim() -> bool {
    let found = std::process::Command::new("nvim").arg("--version").output();
    let has = found.is_ok_and(|out| out.status.success());
    if !has {
        eprintln!("skipped: no nvim on the PATH");
    }
    has
}

/// Takes background events and draws until `done` holds or 5 s pass.
fn until(screen: &mut Screen, done: impl Fn(&Screen) -> bool) -> bool {
    let started = std::time::Instant::now();
    loop {
        screen.app.take_events();
        screen.draw();
        if done(screen) {
            return true;
        }
        if started.elapsed() > std::time::Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A screen on #108's page with [`review_plugin`], whose notes `neovim` draws.
fn neovim_page(name: &str, neovim: &str) -> (Screen, PathBuf) {
    let dir = review_plugin(name);
    let config = config(&format!("neovim = {neovim}"));
    let mut screen = Screen::build_with(name, 132, 40, Some(&dir), None, &config);
    screen.keys("/#108");
    screen.press(KeyCode::Enter);
    screen.keys("p");
    (screen, dir)
}

#[test]
fn neovim_draws_the_notes_and_calls_back_for_tab_and_esc() {
    if !has_neovim() {
        return;
    }
    let (mut screen, dir) = neovim_page("nvim-page", r#"["nvim", "--clean"]"#);
    assert!(screen.has("╭ Conversation "), "gh-tui's: {}", screen.text());
    screen.keys("3");
    let drawn = until(&mut screen, |s| s.has("│ # Rust review: acme/rocket #114"));
    assert!(drawn, "drawn by Neovim, as written: {}", screen.text());
    assert!(screen.has(" Neovim ╮"), "{}", screen.text());
    assert!(screen.has("╰ NORMAL "), "the mode: {}", screen.text());
    assert!(
        screen.has("and every other key go to Neovim"),
        "{}",
        screen.text()
    );
    assert!(screen.has("│▌Rust review"), "{}", screen.text());

    screen.keys("G");
    let last = until(&mut screen, |s| s.has("│▌  Measured "));
    assert!(last, "the contents follow the cursor: {}", screen.text());
    screen.keys("gg");
    assert!(until(&mut screen, |s| s.has("│▌Rust review")));
    screen.keys("]]");
    let next = until(&mut screen, |s| s.has("│▌  Verdict"));
    assert!(next, "]] goes to the next heading: {}", screen.text());
    let minor = screen.find("  Minor ");
    screen.click(minor);
    let went = until(&mut screen, |s| {
        s.has("│▌  Minor ") && s.lines().iter().any(|line| line.contains("│ ## Minor"))
    });
    assert!(went, "a click goes there in Neovim: {}", screen.text());
    screen.keys("i");
    assert!(
        until(&mut screen, |s| s.has("╰ INSERT ")),
        "{}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    assert!(
        until(&mut screen, |s| s.has("╰ NORMAL ")),
        "{}",
        screen.text()
    );

    screen.press(KeyCode::Tab);
    let tab = until(&mut screen, |s| s.has("╭ fixes.patch "));
    assert!(tab, "Tab goes to the next tab: {}", screen.text());
    assert!(until(&mut screen, |s| s.has("│ +++ b/tests/gimbal.rs")));
    screen.keys("1");
    assert!(
        screen.has("╭ fixes.patch "),
        "1 went to Neovim: {}",
        screen.text()
    );
    let conversation = screen.find("1 #108");
    screen.click(conversation);
    assert!(screen.has("╭ Conversation "), "{}", screen.text());
    screen.keys("3");
    let back = until(&mut screen, |s| s.has("│ ## Minor"));
    assert!(
        back,
        "the same Neovim, where it was left: {}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    let left = until(&mut screen, |s| !s.has(" Pull request #108 "));
    assert!(
        left,
        "Esc in normal mode goes back to the list: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn without_a_neovim_gh_tui_draws_the_notes_and_says_why() {
    let (mut screen, dir) = neovim_page("nvim-gone", r#"["not-there"]"#);
    screen.keys("3");
    assert!(
        screen.has("│ Rust review: acme/rocket #114"),
        "gh-tui's renderer: {}",
        screen.text()
    );
    assert!(
        screen.has("gh-tui draws the notes. Neovim: could not run not-there"),
        "{}",
        screen.text()
    );
    assert!(
        screen.has("╭ Contents "),
        "#43's contents: {}",
        screen.text()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugin_without_whole_units_is_sent_the_part_in_focus_alone() {
    let dir = plugin_for_both("units-alone");
    let config = Config::default();
    let mut screen = Screen::opening("units-alone", 132, 40, Some(&dir), None, &config);
    screen.keys("/#88");
    screen.press(KeyCode::Enter);
    screen.keys("h");
    let records = Records::load(&screen.records).unwrap();
    let request = records.plugin_data("both", 1).unwrap();
    assert_eq!(request["prs"][0]["pr"]["number"], 108, "{request}");
    assert_eq!(request["issues"], serde_json::json!([]));
    assert_eq!(request.get("focus"), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn repository_search_leaves_the_view_and_its_filter_in_place() {
    let mut screen = Screen::new("repo-search", 160, 26);
    assert!(screen.has("ctrl+f search repo"));
    screen.keys("/104");
    assert!(!screen.has("ctrl+f search repo"));
    screen.press(KeyCode::Enter);
    let before = screen.text();
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('f'),
        KeyModifiers::CONTROL,
    )));
    assert!(screen.has("Search acme/rocket"), "{}", screen.text());
    screen.send(Event::Paste("lift\noff".into()));
    assert!(screen.has("lift off"));
    screen.press(KeyCode::Enter);
    assert!(screen.has("Searching"), "{}", screen.text());
    screen.press(KeyCode::Esc);
    assert_eq!(screen.text(), before);
}

/// Pull request `number` of the fixture, as `gh-tui preview` reads it, ended as `state` says.
fn found_pull(number: u64, state: State) -> Found {
    let pr = fixture_pulls()
        .prs
        .into_iter()
        .find(|pr| pr.number == number);
    found(FoundItem::Pr(pr.unwrap()), state)
}

/// Issue `number` of the fixture, as `gh-tui preview` reads it, ended as `state` says.
fn found_issue(number: u64, state: State) -> Found {
    let issue = fixture_issues()
        .issues
        .into_iter()
        .find(|i| i.number == number);
    found(FoundItem::Issue(issue.unwrap()), state)
}

fn found(item: FoundItem, state: State) -> Found {
    Found {
        viewer: "ann".to_owned(),
        fetched_at: "2026-12-08T09:00:00Z".parse().unwrap(),
        state,
        item,
    }
}

impl Screen {
    /// A screen that shows `found` alone, as `gh-tui preview` does.
    fn alone(name: &str, width: u16, height: u16, found: Found) -> Self {
        let records =
            std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&records);
        Self::alone_with(width, height, found, records, None)
    }

    /// The same, with the records file at `records` as it is.
    fn alone_with(
        width: u16,
        height: u16,
        found: Found,
        records: PathBuf,
        plugins: Option<&Path>,
    ) -> Self {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let config = Config::default();
        let mut app = App::new("acme/rocket".to_owned(), &config, records.clone()).unwrap();
        app.set_headless(now);
        if let Some(dir) = plugins {
            app.start_preview_plugins(dir);
        }
        let number = match &found.item {
            FoundItem::Pr(pr) => pr.number,
            FoundItem::Issue(issue) => issue.number,
        };
        // Any pull request reads as 104 does, and any issue as 88.
        let conversation = include_str!("fixtures/pull-104.json");
        let conversation = github::parse_conversation("acme/rocket", 104, conversation).unwrap();
        app.show_conversation(number, conversation);
        let thread = include_str!("fixtures/issue-88.json");
        app.show_thread(
            number,
            github::parse_thread("acme/rocket", 88, thread).unwrap(),
        );
        app.preview_alone(found);
        let mut screen = Self {
            app,
            terminal: Terminal::new(TestBackend::new(width, height)).unwrap(),
            records,
        };
        screen.draw();
        screen
    }
}

#[test]
fn a_preview_alone_shows_only_its_own_files_and_keeps_them_read_only() {
    let dir = notes_plugin("alone-files");
    let records = dir.join("records.json");
    let found = found_pull(108, State::Open);
    let mut screen = Screen::alone_with(150, 40, found, records, Some(&dir));
    assert!(until(&mut screen, |s| s.has(
        "1 #108 │ 2 Files 3 │ 3 review │ 4 fixes.patch │ 5 shot.png"
    )));
    assert!(screen.has("╭ Conversation ") && !screen.has("triage"));
    screen.press(KeyCode::Tab);
    screen.press(KeyCode::Tab);
    assert!(screen.has("Review of #108"), "{}", screen.text());
    assert!(
        !screen.has("e edit") && !screen.has("o open"),
        "{}",
        screen.text()
    );
    let path = dir.join("notes/files/PR-108/review.md");
    let before = std::fs::read(&path).unwrap();
    screen.app.set_editor("printf 'Edited' >>");
    screen.keys("enu");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!screen.has("Note on"));
    screen.keys("?");
    assert!(!screen.has("Edit the note") && !screen.has("Mark read"));
    assert!(!screen.has("Read the notes"));
    screen.press(KeyCode::Esc);
    screen.press(KeyCode::Tab);
    assert!(screen.has("-old line"));
    screen.press(KeyCode::Tab);
    assert!(screen.has("It is not text") && !screen.has("o opens it"));
    screen.press(KeyCode::Tab);
    screen.keys("N");
    assert!(screen.has("╭ Conversation "), "plugin keys are off");
    screen.keys("q");
    assert!(screen.app.quit_requested());
    assert!(
        !screen.records.exists(),
        "the plugin's data and read marks stay unsaved"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_preview_alone_can_still_move_by_section_when_a_note_gets_shorter() {
    let dir = notes_plugin("alone-shorter");
    let path = dir.join("notes/files/Issue-88/triage.md");
    std::fs::write(&path, "# Triage\n\n## Flight tests\n").unwrap();
    let found = found_issue(88, State::Open);
    let mut screen = Screen::alone_with(132, 40, found, dir.join("records.json"), Some(&dir));
    assert!(until(&mut screen, |s| s.has("2 triage")));
    screen.press(KeyCode::Tab);
    screen.keys("J");
    assert!(screen.has("Flight tests"));
    std::fs::write(&path, "# Triage\n").unwrap();
    screen.draw();
    screen.keys("K");
    assert!(screen.has("Triage") && !screen.has("Flight tests"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_preview_alone_gives_the_plugin_and_the_file_tab_the_same_final_status() {
    let dir = notes_plugin("alone-ended");
    for (found, kind, number, status, tab) in [
        (
            found_issue(88, State::Closed),
            "issue",
            88,
            "Closed",
            "2 triage",
        ),
        (
            found_pull(108, State::Merged),
            "pr",
            108,
            "Merged",
            "3 review",
        ),
    ] {
        let mut screen = Screen::alone_with(132, 40, found, dir.join("records.json"), Some(&dir));
        assert!(until(&mut screen, |s| s.has(tab)), "{}", screen.text());
        screen.click(screen.find(tab));
        assert!(screen.has("╭ Contents "));
        assert!(
            screen.has(&format!("#{number}  {status}")),
            "{}",
            screen.text()
        );
        screen.keys("1");
        assert!(screen.has("╭ Conversation "));
        let path = dir.join("notes/request");
        let request: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(request["focus"], number);
        assert_eq!(request["action"], "open");
        assert_eq!(request[format!("{kind}s")][0][kind]["status"], status);
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pull_request_alone_shows_its_preview_and_nothing_else() {
    let mut screen = Screen::alone("alone-pull", 132, 60, found_pull(104, State::Open));
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    assert!(screen.has(" acme/rocket"), "the repository, above");
    assert!(
        screen.has("Author Responded   ✓ checks passing"),
        "the status, worked out from 104 alone: {}",
        screen.text()
    );
    assert!(screen.has("Nice saving. Three things before it goes in."));
    assert!(screen.has("y copy") && screen.has("z unfold"));
    assert!(screen.has("esc close"), "{}", screen.text());
    assert!(
        screen.has("╭ Details "),
        "its details, from it alone: {}",
        screen.text()
    );
    assert!(!screen.has("e fields"), "it sets no value");
    assert!(!screen.has("n note"), "it writes no note");
    assert!(!screen.has("Reading pull requests"), "no list behind it");
    assert!(
        !screen.has("write note"),
        "no keys that write in the details"
    );
    screen.keys("y");
    assert!(screen.has("Copied the link to #104"), "{}", screen.text());
    screen.keys("q");
    assert!(screen.app.quit_requested(), "closing it ends gh-tui");
    assert!(!screen.has(" Pull request #104 "));
}

#[test]
fn esc_or_a_click_on_it_ends_a_preview_alone() {
    let mut screen = Screen::alone("alone-esc", 132, 40, found_pull(104, State::Open));
    screen.press(KeyCode::Esc);
    assert!(screen.app.quit_requested());
    let mut screen = Screen::alone("alone-click", 132, 40, found_pull(104, State::Open));
    let close = screen.find("esc close");
    screen.click(close);
    assert!(screen.app.quit_requested());
}

#[test]
fn clicking_back_on_narrow_conversation_details_returns_to_the_conversation() {
    let mut screen = Screen::alone("narrow-back", 90, 28, found_issue(88, State::Closed));
    screen.press(KeyCode::Enter);
    assert!(screen.has("╭ Details"));
    screen.click(screen.find("esc back"));
    assert!(screen.has("╭ Conversation") && !screen.has("╭ Details"));
    assert!(!screen.app.quit_requested());
}

#[test]
fn a_click_on_a_key_of_a_preview_alone_acts_on_it() {
    let mut screen = Screen::alone("alone-key", 132, 40, found_pull(104, State::Open));
    let fold = screen.find("z unfold");
    screen.click(fold);
    assert!(!screen.app.quit_requested(), "{}", screen.text());
    assert!(screen.has("z fold"), "{}", screen.text());
}

#[test]
fn a_pull_request_alone_names_the_issues_it_closes_until_it_ends() {
    let screen = Screen::alone("alone-closes", 132, 40, found_pull(102, State::Open));
    assert!(screen.has(" Pull request #102 "), "{}", screen.text());
    assert!(screen.has("closes #95"), "{}", screen.text());
    let screen = Screen::alone("alone-merged", 132, 40, found_pull(102, State::Merged));
    assert!(screen.has("Merged"), "{}", screen.text());
    assert!(
        screen.has("││ Merged "),
        "the details say how it ended too: {}",
        screen.text()
    );
    assert!(
        !screen.has("Rule "),
        "no rule for an open item: {}",
        screen.text()
    );
    assert_eq!(screen.color("Merged"), MAUVE, "as GitHub colours it");
    assert!(!screen.has("closes #95"), "it closed them already");
    let screen = Screen::alone("alone-closed", 132, 40, found_pull(102, State::Closed));
    assert!(screen.has("Closed"), "{}", screen.text());
    assert!(!screen.has("closes #95"));
}

#[test]
fn an_issue_alone_says_how_it_ended_and_not_what_will_close_it() {
    let screen = Screen::alone("alone-issue", 132, 40, found_issue(88, State::Open));
    assert!(screen.has(" Issue #88 "), "{}", screen.text());
    assert!(screen.has("Fix Open   #108 will close it   assigned to cy"));
    let screen = Screen::alone("alone-done", 132, 40, found_issue(88, State::Closed));
    assert!(screen.has("Closed   assigned to cy"), "{}", screen.text());
    assert_eq!(screen.color("Closed   assigned"), MAUVE);
    let screen = Screen::alone(
        "alone-not-planned",
        132,
        40,
        found_issue(88, State::NotPlanned),
    );
    assert!(screen.has("Closed as not planned   assigned to cy"));
    let screen = Screen::alone(
        "alone-duplicate",
        132,
        40,
        found_issue(88, State::Duplicate),
    );
    assert!(screen.has("Closed as duplicate   assigned to cy"));
}

#[test]
fn a_preview_alone_writes_nothing() {
    // What a session of the TUI leaves: a note on 104, 104 and 105 unread, and a
    // plugin's data on 104.
    let mut tui = Screen::new("alone-writes", 132, 40);
    tui.keys("jjjpn");
    tui.keys("Bench it.");
    tui.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    Records::update(&tui.records, |records| {
        for number in [104, 105] {
            assert!(
                records.mark(number, false, now),
                "the TUI has seen {number}"
            );
        }
        records.set_plugin_data("herdr", 104, serde_json::json!({"tab": "w1:t3"}));
    })
    .unwrap();
    let records = Records::load(&tui.records).unwrap();
    assert_eq!(records.records[&104].note, "Bench it.");
    assert!(records.is_unread(104), "so that opening it would read it");
    let before = std::fs::read(&tui.records).unwrap();
    let found = found_pull(104, State::Open);
    let mut screen = Screen::alone_with(132, 40, found, tui.records.clone(), None);
    // A click on a key, then every key of the preview but o, which would open a browser,
    // each checked on its own: `u` twice would put a read mark back as it was.
    let copy = screen.find("y copy");
    screen.click(copy);
    assert_eq!(
        std::fs::read(&tui.records).unwrap(),
        before,
        "after a click"
    );
    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    let mut events: Vec<Event> = "jk gGtztnuyeJK"
        .chars()
        .map(|c| key(KeyCode::Char(c)))
        .collect();
    events.extend([key(KeyCode::PageDown), key(KeyCode::PageUp)]);
    events.push(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    for event in events {
        screen.send(event.clone());
        let after = std::fs::read(&tui.records).unwrap();
        assert_eq!(after, before, "after {event:?}");
    }
    assert!(!screen.app.quit_requested(), "{}", screen.text());
    let close = screen.find("esc close");
    screen.click(close);
    assert!(screen.app.quit_requested());
    assert_eq!(std::fs::read(&tui.records).unwrap(), before);
}

#[test]
fn y_in_a_preview_copies_its_link_after_a_read_moves_the_selection() {
    let mut screen = Screen::new("preview-copy", 132, 40);
    screen.keys("jjjp");
    assert!(screen.has(" Pull request #104 "), "{}", screen.text());
    let mut pulls = fixture_pulls();
    pulls.prs.retain(|pr| pr.number != 104);
    screen.read(pulls);
    assert!(screen.has(" Pull request #104 "), "the preview stays");
    screen.keys("y");
    assert!(screen.has("Copied the link to #104"), "{}", screen.text());
}

impl Screen {
    /// A screen as gh-tui opens before GitHub answers, with nothing read yet, on the List
    /// view, with the records file holding `kept`.
    fn before_any_read(name: &str, width: u16, height: u16, kept: &Records) -> Self {
        let records =
            std::env::temp_dir().join(format!("gh-tui-ui-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&records);
        if *kept != Records::default() {
            Records::update(&records, |records| *records = kept.clone()).unwrap();
        }
        let config = with_list(&Config::default());
        let mut app = App::new("acme/rocket".to_owned(), &config, records.clone()).unwrap();
        app.set_headless("2026-12-08T09:00:00Z".parse().unwrap());
        let mut screen = Self {
            app,
            terminal: Terminal::new(TestBackend::new(width, height)).unwrap(),
            records,
        };
        screen.open("list");
        screen
    }

    /// Shows the lists `cached` holds, as the TUI does before its first read.
    fn show_cached(&mut self, cached: Cached) {
        self.app.load_cached(cached);
        self.draw();
    }

    /// Takes `event` as the TUI takes one from the worker, and draws.
    fn take(&mut self, event: Read) {
        self.app.take_event(event);
        self.draw();
    }

    fn title(&self) -> String {
        self.lines()[0].clone()
    }

    fn selected(&self) -> String {
        let (_, y) = self.find("▌");
        self.lines()[y as usize].clone()
    }
}

/// The lists an earlier session read, from the cache: the fixture's, read two hours before
/// the screen's time, with #104 under an older title.
fn cached_lists() -> Cached {
    let then = "2026-12-08T07:00:00Z".parse().unwrap();
    let mut prs = fixture_pulls();
    prs.fetched_at = then;
    for pr in &mut prs.prs {
        if pr.number == 104 {
            pr.title = "An older title".to_owned();
        }
    }
    let mut issues = fixture_issues();
    issues.fetched_at = then;
    let nowhere = Path::new("/nonexistent");
    let mut cached = Cached::open(nowhere, Account::new("github.com", "ann"), "acme/rocket");
    cached.prs = Some(prs);
    cached.issues = Some(issues);
    cached.merged = Some((fixture_merged(), Vec::new()));
    cached
}

/// Records in which the pull requests `unread` were changed since they were last read.
fn unread_after_a_change(unread: &[u64]) -> Records {
    let mut kept = Records::default();
    let mut changed = fixture_pulls();
    for pr in &mut changed.prs {
        if unread.contains(&pr.number) {
            pr.requested = vec!["bob".to_owned()];
        }
    }
    for (snapshot, at) in [
        (fixture_pulls(), "2026-12-08T07:00:00Z"),
        (changed, "2026-12-08T08:00:00Z"),
    ] {
        let open: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
        let rows = gh_tui::rules::rows(&snapshot, &Default::default());
        let at = at.parse().unwrap();
        let seen = statuses(rows.iter().map(Item::Pr), &kept, at);
        kept.observe(Kind::Pr, &open, &seen, at);
    }
    kept
}

#[test]
fn cached_rows_show_at_once_and_can_be_browsed_before_github_answers() {
    let mut screen = Screen::before_any_read("cached-browse", 132, 36, &Records::default());
    screen.take(Read::Fetching);
    assert!(screen.has("Reading pull requests from GitHub…"));
    assert!(!screen.title().contains(" ago"), "{}", screen.title());

    screen.show_cached(cached_lists());
    assert!(!screen.has("Reading pull requests"), "{}", screen.text());
    assert!(screen.has("104  An older title"), "{}", screen.text());
    assert!(screen.has(" 13 of 13 "), "{}", screen.text());
    let title = screen.title();
    assert!(
        title.contains("read 2 h ago") && title.contains("reading GitHub"),
        "how old the rows are, while GitHub is read again: {title}"
    );

    screen.keys("jj");
    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "), "{}", screen.text());
    assert!(
        screen.has("#103 by cy"),
        "#103's details: {}",
        screen.text()
    );
    assert!(
        !screen.records.exists(),
        "rows from the cache change nothing in the records file"
    );
    assert!(!screen.has("●"), "and make nothing unread");

    screen.take(Read::Loaded(Ok(fixture_pulls())));
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.inbox[&101].kind, Kind::Pr, "the read observes");
    assert!(!screen.has("●"), "the first read reads everything");
}

#[test]
fn a_read_after_cached_rows_updates_them_in_place_and_keeps_the_selection() {
    let mut screen = Screen::before_any_read("cached-update", 132, 36, &Records::default());
    screen.show_cached(cached_lists());
    screen.take(Read::Fetching);
    screen.keys("jjjj");
    screen.press(KeyCode::Enter);
    assert!(screen.selected().contains("105"), "{}", screen.text());
    assert!(screen.has(" Details "));

    // #102 closed and #104 has its title now.
    let mut read = fixture_pulls();
    read.prs.retain(|pr| pr.number != 102);
    screen.take(Read::Loaded(Ok(read)));
    assert!(!screen.has("An older title"), "{}", screen.text());
    assert!(screen.has("104  "), "{}", screen.text());
    assert!(!screen.has("102  "), "{}", screen.text());
    assert!(screen.has(" 12 of 12 "), "{}", screen.text());
    assert!(
        screen.selected().contains("105"),
        "the same row is selected: {}",
        screen.text()
    );
    assert!(screen.has(" Details "), "and its details stay open");
    let title = screen.title();
    assert!(title.contains("read 0 s ago"), "{title}");
    assert!(!title.contains("reading GitHub"), "{title}");
}

#[test]
fn cached_rows_stay_with_their_age_and_the_error_when_github_cannot_be_read() {
    let mut screen = Screen::before_any_read("cached-failed", 132, 36, &Records::default());
    screen.show_cached(cached_lists());
    screen.take(Read::Fetching);
    let failed = "gh: could not connect to api.github.com".to_owned();
    screen.take(Read::Loaded(Err(failed)));
    assert!(screen.has("104  An older title"), "{}", screen.text());
    assert!(
        screen.has("Could not read GitHub: gh: could not connect to api.github.com"),
        "{}",
        screen.text()
    );
    let title = screen.title();
    assert!(title.contains("read 2 h ago"), "{title}");
    assert!(!title.contains("reading GitHub"), "{title}");

    screen.take(Read::Fetching);
    screen.take(Read::Loaded(Ok(fixture_pulls())));
    assert!(!screen.has("Could not read GitHub"), "{}", screen.text());
    assert!(!screen.has("An older title"), "{}", screen.text());
    let title = screen.title();
    assert!(title.contains("read 0 s ago"), "{title}");
}

#[test]
fn cached_lists_never_take_the_place_of_a_read() {
    let mut screen = Screen::before_any_read("cached-late", 132, 36, &Records::default());
    screen.take(Read::Loaded(Ok(fixture_pulls())));
    screen.show_cached(cached_lists());
    assert!(!screen.has("An older title"), "{}", screen.text());
    let title = screen.title();
    assert!(title.contains("read 0 s ago"), "{title}");
}

#[test]
fn cached_issues_wait_for_a_view_that_asks_for_issues() {
    let mut screen = Screen::before_any_read("cached-issues", 132, 36, &Records::default());
    screen.show_cached(cached_lists());
    screen.open("issues");
    assert!(!screen.has("Reading issues"), "{}", screen.text());
    assert!(screen.has("88  "), "{}", screen.text());
    assert!(
        screen.title().contains("read 2 h ago"),
        "{}",
        screen.title()
    );
    screen.take(Read::Issues(Ok(fixture_issues())));
    assert!(
        screen.title().contains("read 0 s ago"),
        "{}",
        screen.title()
    );

    screen.open("work");
    assert!(!screen.has("Reading"), "{}", screen.text());
    assert!(screen.has("#88"), "{}", screen.text());
    assert!(
        screen.title().contains("read 2 h ago"),
        "the oldest list a unit is made of: {}",
        screen.title()
    );
    screen.open("list");
    assert!(
        screen.title().contains("read 2 h ago"),
        "{}",
        screen.title()
    );
}

#[test]
fn nothing_is_marked_read_on_cached_rows_until_github_answers() {
    // The last session read the fixture, then `gh-tui list` saw #101's review requested.
    let kept = unread_after_a_change(&[101]);
    assert!(kept.is_unread(101));
    let mut screen = Screen::before_any_read("cached-unread", 132, 36, &kept);
    screen.show_cached(cached_lists());
    assert!(screen.selected().contains("101"), "{}", screen.text());
    assert!(
        screen.has("Not Reviewed"),
        "the older row: {}",
        screen.text()
    );

    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "), "{}", screen.text());
    assert!(
        Records::load(&screen.records).unwrap().is_unread(101),
        "a row older than the change is not read"
    );
    screen.press(KeyCode::Enter);
    screen.take(Read::Loaded(Ok(requested_on_101_and(&[]))));
    assert!(
        Records::load(&screen.records).unwrap().is_unread(101),
        "closed before GitHub answered, so still unread"
    );
    assert_eq!(screen.unread(), [101], "{}", screen.text());

    // Open on GitHub's row, it is read.
    screen.press(KeyCode::Enter);
    assert!(!Records::load(&screen.records).unwrap().is_unread(101));
}

#[test]
fn the_details_open_on_cached_rows_are_read_when_github_answers() {
    let kept = unread_after_a_change(&[101]);
    let mut screen = Screen::before_any_read("cached-open", 132, 36, &kept);
    screen.show_cached(cached_lists());
    screen.press(KeyCode::Enter);
    assert!(Records::load(&screen.records).unwrap().is_unread(101));
    screen.take(Read::Loaded(Ok(requested_on_101_and(&[]))));
    assert!(
        !Records::load(&screen.records).unwrap().is_unread(101),
        "its details show GitHub's row now"
    );
}

#[test]
fn a_note_being_written_stays_open_when_its_pull_request_closes() {
    let mut screen = Screen::before_any_read("cached-note", 132, 36, &Records::default());
    screen.show_cached(cached_lists());
    screen.keys("jn");
    assert!(screen.has(" Note on #102 "), "{}", screen.text());
    screen.keys("Half a ");
    let mut read = fixture_pulls();
    read.prs.retain(|pr| pr.number != 102);
    screen.take(Read::Loaded(Ok(read)));
    assert!(screen.has(" Note on #102 "), "{}", screen.text());
    assert!(screen.has("#102 is no longer open"), "{}", screen.text());
    screen.keys("thought. q");
    assert!(!screen.app.quit_requested(), "the keys stay in the note");
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.records[&102].note, "Half a thought. q");
}

#[test]
fn the_details_of_an_issue_that_closed_do_not_move_to_another() {
    let mut screen = Screen::new("closed-issue", 132, 36);
    issues(&mut screen);
    screen.press(KeyCode::Enter);
    let selected = screen.selected();
    let number: u64 = selected
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap();
    assert!(screen.has(" Details "), "{}", screen.text());
    let mut read = fixture_issues();
    read.issues.retain(|issue| issue.number != number);
    screen.read_issues(read);
    assert!(!screen.has(" Details "), "{}", screen.text());
}

#[test]
fn plugins_are_asked_about_github_s_rows_and_not_the_cached_ones() {
    let mut screen = Screen::before_any_read("cached-plugin", 132, 36, &Records::default());
    let (plugins, problems) = plugins::load(&fixture_plugins(), &BTreeMap::new());
    screen.app.use_plugins(plugins, problems);
    screen.show_cached(cached_lists());
    assert!(
        screen.has("101     Parse launch windows"),
        "{}",
        screen.text()
    );
    screen.take(Read::Loaded(Ok(fixture_pulls())));
    assert!(
        screen.has("101  »  Parse launch windows"),
        "{}",
        screen.text()
    );
}

#[test]
fn a_read_that_moves_the_selection_closes_the_details_and_reads_nothing() {
    let kept = unread_after_a_change(&[101, 106]);
    assert!(kept.is_unread(106));
    let mut screen = Screen::before_any_read("cached-moved", 132, 36, &kept);
    let mut cached = cached_lists();
    cached.prs = Some(requested_on_101_and(&[106]));
    screen.show_cached(cached);
    screen.keys("/requested:bob");
    screen.press(KeyCode::Enter);
    assert!(screen.selected().contains("101"), "{}", screen.text());
    screen.press(KeyCode::Enter);
    assert!(screen.has(" Details "), "{}", screen.text());

    let mut read = fixture_pulls();
    for pr in &mut read.prs {
        if pr.number == 106 {
            pr.requested = vec!["bob".to_owned()];
        }
    }
    screen.take(Read::Loaded(Ok(read)));
    assert!(screen.selected().contains("106"), "{}", screen.text());
    assert!(!screen.has(" Details "), "{}", screen.text());
    assert!(
        Records::load(&screen.records).unwrap().is_unread(106),
        "#106 was never opened"
    );
}

#[test]
fn an_item_marked_unread_on_cached_rows_stays_unread_when_github_answers() {
    let mut screen = Screen::before_any_read("cached-u", 132, 36, &unread_after_a_change(&[]));
    screen.show_cached(cached_lists());
    assert!(screen.selected().contains("101"), "{}", screen.text());
    screen.press(KeyCode::Enter);
    screen.keys("u");
    assert!(Records::load(&screen.records).unwrap().is_unread(101));
    screen.take(Read::Loaded(Ok(fixture_pulls())));
    assert!(screen.has(" Details "), "{}", screen.text());
    assert!(
        Records::load(&screen.records).unwrap().is_unread(101),
        "u holds while the details stay open"
    );
}

#[test]
fn the_title_bar_keeps_the_age_as_it_narrows() {
    for (width, end) in [
        (100, "read 2 h ago   ⠋ reading GitHub"),
        (56, "read 2 h ago ⠋"),
        (45, "read 2 h ago"),
    ] {
        let name = format!("cached-title-{width}");
        let mut screen = Screen::before_any_read(&name, width, 30, &Records::default());
        screen.show_cached(cached_lists());
        screen.take(Read::Fetching);
        let title = screen.title();
        assert!(title.trim_end().ends_with(end), "{width} columns: {title}");
    }
}

fn save_popup(screen: &mut Screen) {
    screen.send(Event::Key(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL,
    )));
}

#[test]
fn a_todo_is_local_work_even_before_github_answers() {
    let mut screen = Screen::opening("local-todo", 132, 40, None, None, &Config::default());
    screen.keys("c");
    screen.send(Event::Paste("Ask cy about the gimbal".into()));
    screen.press(KeyCode::Enter);
    screen.send(Event::Paste("Before #93 merges.".into()));
    save_popup(&mut screen);
    let line = screen
        .lines()
        .into_iter()
        .find(|line| line.contains("Ask cy about the gimbal"))
        .unwrap_or_else(|| panic!("{}", screen.text()));
    assert!(
        line.contains("T1") && line.contains("▮▯▯▯▯▯▯▯▯ Todo") && line.contains("you"),
        "{line}"
    );
    screen.keys("m");
    assert!(screen.has("Ask cy about the gimbal"));
    screen.open("my move");
    assert!(screen.has("Ask cy about the gimbal"), "{}", screen.text());
    screen.press(KeyCode::Enter);
    for text in ["Before #93 merges.", "ann", "I issue"] {
        assert!(screen.has(text), "missing {text}: {}", screen.text());
    }
    screen.open("inbox");
    assert!(!screen.has("Ask cy about the gimbal"));
    let mut offline = App::new(
        "acme/rocket".into(),
        &Config::default(),
        screen.records.clone(),
    )
    .unwrap();
    offline.set_headless("2026-12-08T10:00:00Z".parse().unwrap());
    screen.app = offline;
    screen.draw();
    assert!(screen.has("Ask cy about the gimbal"), "{}", screen.text());
    screen.app.take_event(Read::Loaded(Err("offline".into())));
    screen.keys("x");
    assert!(
        screen
            .lines()
            .iter()
            .any(|line| line.contains("T1") && line.contains("Done")),
        "{}",
        screen.text()
    );
    screen.keys("x");
    assert!(
        screen
            .lines()
            .iter()
            .any(|line| line.contains("T1") && line.contains("Todo"))
    );
    screen.keys("x");
    screen
        .app
        .set_headless("2026-12-12T10:00:00Z".parse().unwrap());
    screen.draw();
    assert!(!screen.has("Ask cy about the gimbal"));
}

#[test]
fn a_todo_has_its_own_selection_note_and_title_beside_the_same_issue_number() {
    let mut records = Records {
        next_todo: 88,
        ..Records::default()
    };
    records.records.insert(
        88,
        gh_tui::records::Record {
            by: "ann".into(),
            note: "Issue note".into(),
            basis: "issue.0".into(),
            at: "2026-12-01T10:00:00Z".parse().unwrap(),
        },
    );
    let mut screen = Screen::opening(
        "todo-collision",
        132,
        45,
        None,
        Some(&records),
        &Config::default(),
    );
    screen.keys("cCancelled");
    screen.press(KeyCode::Esc);
    screen.keys("c");
    save_popup(&mut screen);
    assert!(
        screen.has("New todo"),
        "an empty title keeps the editor open"
    );
    screen.send(Event::Paste("Call cy\nFirst line".into()));
    save_popup(&mut screen);
    assert!(screen.has("T88"));
    screen.keys("n");
    screen.press(KeyCode::Enter);
    screen.send(Event::Paste("Second line".into()));
    save_popup(&mut screen);
    screen.keys("e");
    screen.send(Event::Paste(" tomorrow".into()));
    save_popup(&mut screen);
    screen.keys("uay");
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("Call cy tomorrow") && screen.has("Second line"),
        "{}",
        screen.text()
    );
    assert!(!screen.has("Issue note"));
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.todos[&88].note, "First line\nSecond line");
    assert_eq!(records.records[&88].note, "Issue note");
    assert!(!records.is_unread(88));
    let records =
        gh_tui::todo::edit(&screen.records, 88, Some("Another day".into()), None).unwrap();
    screen.take(Read::Records(Ok(records)));
    assert!(screen.has("Another day"));
    let records = gh_tui::todo::link(&screen.records, 88, Some(88)).unwrap();
    screen.take(Read::Records(Ok(records)));
    screen.keys("/has:todo");
    screen.press(KeyCode::Enter);
    assert_eq!(unit_keys(&screen), [88]);
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("from T88") && screen.has("PR open"),
        "{}",
        screen.text()
    );
}

#[test]
fn the_issue_draft_is_edited_then_confirmed_and_a_refusal_keeps_the_todo() {
    let mut screen = Screen::opening("todo-confirm", 116, 60, None, None, &Config::default());
    screen.keys("c");
    screen.send(Event::Paste("Private title\nPrivate note".into()));
    save_popup(&mut screen);
    let before = Records::load(&screen.records).unwrap();
    screen.app.set_editor("false");
    screen.keys("I");
    assert!(screen.has("false ended"), "{}", screen.text());
    screen.app.set_editor("sh -c 'echo > \"$1\"' sh");
    screen.keys("I");
    assert!(screen.has("No title"));
    screen.app.set_editor(r#"sh -c 'grep -q "Private title" "$1" && grep -q "Private note" "$1" && printf "Public title\n\nPublic body\n" > "$1"' sh"#);
    screen.keys("I");
    for text in [
        "Create issue from T1",
        "acme/rocket",
        "Public title",
        "Public body",
        "y create",
    ] {
        assert!(screen.has(text), "{text}: {}", screen.text());
    }
    screen.keys("n");
    assert!(!screen.has("Create issue from T1"));
    assert_eq!(Records::load(&screen.records).unwrap(), before);
    screen.keys("Iy");
    assert!(screen.has("Creating an issue from T1"));
    screen.take(Read::Created(1, Box::new(Err("permission denied".into()))));
    assert!(screen.has("permission denied") && screen.has("Private title"));
    assert_eq!(Records::load(&screen.records).unwrap(), before);
    screen.keys("Iy");
    let mut issue = fixture_issues().issues.remove(0);
    issue.number = 120;
    issue.title = "Public title".into();
    issue.comments.clear();
    issue.assignees.clear();
    issue.fixes.clear();
    let records = gh_tui::todo::link(&screen.records, 1, Some(120)).unwrap();
    screen.take(Read::Created(1, Box::new(Ok((records, issue)))));
    let line = unit_line(&screen, 120);
    assert!(
        line.starts_with("│▌  #120") && line.contains("Public title") && line.contains("New"),
        "{line}"
    );
    screen.press(KeyCode::Enter);
    assert!(
        screen.has("from T1") && screen.has("Private note"),
        "{}",
        screen.text()
    );
    assert!(!Records::load(&screen.records).unwrap().is_unread(120));
}

#[test]
fn a_todo_editor_only_saves_over_the_value_it_opened() {
    let mut screen = Screen::opening("todo-conflict", 132, 40, None, None, &Config::default());
    screen.keys("cCall cy");
    save_popup(&mut screen);
    screen.keys("nMy draft");
    let records = gh_tui::todo::edit(&screen.records, 1, None, Some("CLI note".into())).unwrap();
    screen.take(Read::Records(Ok(records)));
    save_popup(&mut screen);
    assert_eq!(
        Records::load(&screen.records).unwrap().todos[&1].note,
        "CLI note"
    );
    assert!(
        screen.has("My draft") && screen.has("changed"),
        "{}",
        screen.text()
    );
    screen.press(KeyCode::Esc);
    screen.keys("e tomorrow");
    gh_tui::todo::edit(&screen.records, 1, Some("Today".into()), None).unwrap();
    save_popup(&mut screen);
    assert_eq!(
        Records::load(&screen.records).unwrap().todos[&1].title,
        "Today"
    );
    screen.press(KeyCode::Esc);
    screen.keys("n added");
    save_popup(&mut screen);
    let records = Records::load(&screen.records).unwrap();
    assert_eq!(records.todos[&1].title, "Today");
    assert_eq!(records.todos[&1].note, "CLI note added");
}

#[test]
fn a_todo_added_before_the_first_read_stays_mine() {
    let mut screen = Screen::opening("todo-no-login", 132, 40, None, None, &Config::default());
    screen.app = App::new(
        "acme/rocket".into(),
        &Config::default(),
        screen.records.clone(),
    )
    .unwrap();
    screen.keys("cCall cy");
    save_popup(&mut screen);
    screen.open("my move");
    assert!(screen.has("Call cy"), "{}", screen.text());
    screen.take(Read::Loaded(Ok(fixture_pulls())));
    assert!(screen.has("Call cy"), "{}", screen.text());
}

#[test]
fn files_follow_each_pull_conversation_and_wait_for_the_first_visit() {
    let mut screen = Screen::new("files-loading", 132, 36);
    screen.keys("jjjp");
    assert!(screen.has("1 #104 │ 2 Files 3"), "{}", screen.text());
    screen.press(KeyCode::Tab);
    assert!(screen.has("Reading files"), "{}", screen.text());
    screen.press(KeyCode::BackTab);
    assert!(screen.has("╭ Conversation "));
}

#[test]
fn the_files_tab_reads_github_on_demand_and_marks_the_current_path() {
    // Only the child sees the stand-in gh. Other tests may run concurrently.
    if std::env::var_os("GH_TUI_TEST_FILES").is_none() {
        let dir = std::env::temp_dir().join(format!("gh-tui-files-{}", std::process::id()));
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(&gh, include_str!("fixtures/files-gh.sh")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "the_files_tab_reads_github_on_demand_and_marks_the_current_path",
                "--nocapture",
            ])
            .env(
                "PATH",
                format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
            )
            .env("GH_TUI_TEST_FILES", &dir)
            .status()
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.success());
        return;
    }
    let dir = PathBuf::from(std::env::var_os("GH_TUI_TEST_FILES").unwrap());
    assert_eq!(
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .next()
            .as_ref(),
        Some(&dir)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("gh")).unwrap(),
        include_str!("fixtures/files-gh.sh")
    );
    let mut screen = Screen::new("files", 132, 36);
    screen.app.start_diff_worker();
    screen.keys("jjjp");
    assert!(!dir.join("calls").exists());
    screen.press(KeyCode::Tab);
    assert!(until(&mut screen, |s| s.has("@@ -20")), "{}", screen.text());
    navigate_files(&mut screen);
    choose_changes(&mut screen);
    mark_files(&mut screen, &dir);
    refresh_files(&mut screen, &dir);
    preview_files(&dir);
    check_revisions(&dir);
}

fn navigate_files(screen: &mut Screen) {
    assert!(screen.has("All 3 commits"));
    assert!(screen.has("1 of 3 viewed"));
    assert!(screen.has("changed since last view"));
    assert!(screen.has("1 thread"));
    assert!(screen.has("cache.rs:22  resolved"));
    assert!(!screen.has("Bounded at 4 frames."));
    assert!(screen.has("cache.rs:31"));
    assert!(!screen.has("mod.rs:99"));
    assert_eq!(
        screen.find("frame.exposure_us").1 + 1,
        screen.find("cache.rs:31").1
    );
    screen.click(screen.find("cache.rs:22"));
    assert!(screen.has("Bounded at 4 frames."));
    screen.click(screen.find("cache.rs:22"));
    screen.keys("c");
    assert!(screen.has("Bounded at 4 frames."));
    screen.keys("c");
    assert_eq!(screen.find("cache.rs:31").1, 7);
    screen.keys("c");
    assert_eq!(screen.find("cache.rs:22").1, 7);
    screen.keys("C");
    assert_eq!(screen.find("cache.rs:31").1, 7);
    screen.keys("g}}");
    assert!(!screen.has("@@ -20"));
    assert!(screen.has("@@ -29"));
    screen.keys("{");
    assert!(screen.has("@@ -20"));
    screen.keys("J");
    assert!(screen.has("▸ src/tracker/mod.rs"));
    assert!(!screen.has("self.fix(frame)"));
    screen.keys("z");
    assert!(screen.has("self.fix(frame)"));
    screen.keys("K");
    screen.click(screen.find("A tracker.rs"));
    assert!(screen.has("▾ tests/tracker.rs"));
    assert!(!screen.has("@@ -20"));
    screen.app.handle(&Event::Key(KeyEvent::new(
        KeyCode::Char('G'),
        KeyModifiers::NONE,
    )));
    screen.keys("s");
    assert!(screen.has("fn test_cache()"));
    screen.keys("g");
    assert!(screen.has("split  ·") && !screen.has("╭ Files ─"));
    assert_eq!(
        screen.find("frame.gain").1,
        screen.find("frame.exposure_us").1
    );
    screen.keys("s");
    screen.keys("/exposure_us");
    screen.press(KeyCode::Enter);
    assert!(screen.has("1 of 1"));
    let y = screen.find("frame.exposure_us").1;
    assert_eq!(screen.terminal.backend().buffer()[(1, y)].symbol(), "▌");
    screen.press(KeyCode::Esc);
    screen.keys("1g");
    screen.click(screen.find("cache.rs:31"));
    assert_eq!(screen.find("frame.exposure_us").1, 7, "{}", screen.text());
    assert_eq!(screen.find("cache.rs:31").1, 8);
}

fn choose_changes(screen: &mut Screen) {
    screen.keys("gd");
    assert!(
        until(screen, |s| s.has("1 commit   +1")),
        "{}",
        screen.text()
    );
    assert!(screen.has("bob asked for changes here"));
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Enter);
    assert!(screen.has("Since your review") && screen.has("cache.rs:31"));
    assert!(!screen.has("cache.rs:22"));
    screen.keys("dG");
    screen.press(KeyCode::Enter);
    screen.keys("1g");
    screen.click(screen.find("cache.rs:31"));
    // The earlier commit reply must not replace the target of the link.
    screen.keys("d");
    assert!(screen.has("Which changes") && screen.has("All 3 commits"));
    screen.keys("G");
    screen.press(KeyCode::Enter);
    assert!(until(screen, |s| s.has("fn first()")), "{}", screen.text());
    assert!(
        !screen.has("cache.rs:31"),
        "The same line number in a historical revision"
    );
    screen.keys("dg");
    screen.press(KeyCode::Enter);
}

fn mark_files(screen: &mut Screen, dir: &Path) {
    screen.keys("vv");
    assert!(
        until(screen, |s| s.has("2 of 3 viewed")),
        "{}",
        screen.text()
    );
    assert!(
        std::fs::read_to_string(dir.join("calls"))
            .unwrap()
            .contains("path=src/tracker/cache.rs")
    );

    let calls = || std::fs::read_to_string(dir.join("calls")).unwrap();
    assert_eq!(calls().matches("markFileAsViewed").count(), 1);
    assert!(screen.has("▾ tests/tracker.rs"), "skip viewed files");
    screen.keys("gdj");
    screen.press(KeyCode::Enter);
    assert!(screen.has("1 of 1 viewed") && !screen.has("frame.exposure_us"));
    screen.keys("v");
    assert!(until(screen, |s| s.has("0 of 1 viewed")));
    assert!(screen.has("frame.exposure_us"));
    assert!(calls().contains("unmarkFileAsViewed"));
    std::fs::write(dir.join("deny"), "").unwrap();
    screen.keys("v");
    assert!(
        until(screen, |s| s.has("No permission")),
        "{}",
        screen.text()
    );
    assert!(screen.has("0 of 1 viewed") && screen.has("frame.exposure_us"));
    screen.keys("vp");
    assert!(until(screen, |s| s.has("Viewed on #104 failed")
        && !s.has("Files changed")));
}

fn refresh_files(screen: &mut Screen, dir: &Path) {
    let calls = || std::fs::read_to_string(dir.join("calls")).unwrap();
    std::fs::write(dir.join("diverged"), "").unwrap();
    // A different review SHA is no longer an ancestor of the head.
    std::fs::write(
        dir.join("info"),
        include_str!("fixtures/pull-104-info.json").replace(
            "2222222222222222222222222222222222222222",
            "2222222222222222222222222222222222222223",
        ),
    )
    .unwrap();
    screen.keys("p2");
    assert!(until(screen, |s| s.has("@@ -20")));
    assert_eq!(
        calls().matches("pulls/104/files").count(),
        1,
        "cached by revision"
    );
    screen.keys("d");
    assert!(until(screen, |s| s.has("diverged")), "{}", screen.text());
    screen.keys("j");
    screen.press(KeyCode::Enter);
    assert!(screen.has("Which changes") && screen.has("All 3 commits"));
    screen.press(KeyCode::Esc);
    screen.terminal.backend_mut().resize(100, 36);
    screen
        .terminal
        .resize(ratatui::layout::Rect::new(0, 0, 100, 36))
        .unwrap();
    screen.keys("s");
    assert!(screen.has("unified") && !screen.has("╭ Files ─"));
    screen.press(KeyCode::Enter);
    assert!(screen.has("╭ Files ─") && screen.has("1 of 3"));
    screen.click(screen.find("M mod.rs"));
    assert!(screen.has("▸ src/tracker/mod.rs") && !screen.has("╭ Files ─"));
    screen.keys("y");
    assert!(screen.has("Copied src/tracker/mod.rs"));

    // The terminal can deliver both keys before the next draw.
    screen.app.handle(&Event::Key(KeyEvent::new(
        KeyCode::Char('z'),
        KeyModifiers::NONE,
    )));
    screen.keys("v");
    assert!(
        until(screen, |s| s.has("0 of 3 viewed")),
        "{}",
        screen.text()
    );
    assert!(calls().contains("path=src/tracker/mod.rs"));

    let head = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    std::fs::write(
        dir.join("info"),
        include_str!("fixtures/pull-104-info.json")
            .replace("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa68", head),
    )
    .unwrap();
    std::fs::write(dir.join("files"),r#"[
        {"filename":"new.rs","status":"added","additions":401,"deletions":0,"patch":"@@ -0,0 +1 @@\n+first"},
        {"filename":"src/tracker/mod.rs","status":"removed","additions":0,"deletions":1,"patch":"@@ -1 +0,0 @@\n-old module"},
        {"filename":"next.txt","previous_filename":"old.txt","status":"renamed","additions":1,"deletions":1,"patch":"@@ -1 +1 @@\n-old\n+next"},
        {"filename":"diagram.png","status":"added","additions":0,"deletions":0}
    ]"#).unwrap();
    let before = calls().matches("markFileAsViewed").count();
    screen.keys("v");
    assert!(
        until(screen, |s| s.has("Pull request or account changed")),
        "{}",
        screen.text()
    );
    assert_eq!(calls().matches("markFileAsViewed").count(), before);

    let mut snapshot = fixture_pulls();
    snapshot
        .prs
        .iter_mut()
        .find(|p| p.number == 104)
        .unwrap()
        .head_oid = head.into();
    screen.read(snapshot);
    let talk =
        github::parse_conversation("acme/rocket", 104, include_str!("fixtures/pull-104.json"))
            .unwrap();
    screen.app.show_conversation(104, talk);
    assert!(until(screen, |s| s.has("deleted")), "{}", screen.text());
    assert!(screen.has("old.txt → next.txt") && screen.has("Binary or no patch"));
    assert!(!screen.has("new.rs"), "refresh keeps the file");
    screen.keys("g");
    assert!(screen.has("▸ new.rs") && !screen.has("old module"));
    screen.keys("Z");
    assert!(screen.has("old module") && screen.has("+ first"));
}

fn preview_files(dir: &Path) {
    let calls = || std::fs::read_to_string(dir.join("calls")).unwrap();
    let mut preview = Screen::alone("files-read-only", 132, 36, found_pull(104, State::Open));
    preview.app.start_diff_worker();
    std::fs::write(dir.join("info"), "{}").unwrap();
    preview.keys("2");
    assert!(until(&mut preview, |s| s.has("Could not read files")));
    std::fs::write(
        dir.join("info"),
        include_str!("fixtures/pull-104-info.json"),
    )
    .unwrap();
    preview.keys("r");
    assert!(until(&mut preview, |s| s.has("deleted")));
    let before = calls();
    preview.keys("Jve");
    assert!(!preview.has("v viewed"));
    assert_eq!(calls(), before);
}

fn check_revisions(dir: &Path) {
    let config = toml::from_str(r#"diff_view = "split""#).unwrap();
    let mut screen = Screen::with_config("files-split", 119, 36, &config);
    let talk = include_str!("fixtures/pull-104.json")
        .replace(r#""line": 31,"#, r#""line": 30, "diffSide": "LEFT","#);
    screen.app.show_conversation(
        104,
        github::parse_conversation("acme/rocket", 104, &talk).unwrap(),
    );
    screen.app.start_diff_worker();
    let mut info: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/pull-104-info.json")).unwrap();
    info["data"]["repository"]["pullRequest"]["reviews"]["nodes"] = serde_json::json!([]);
    std::fs::write(dir.join("info"), info.to_string()).unwrap();
    std::fs::write(
        dir.join("moved"),
        info.to_string().replace(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa68",
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ),
    )
    .unwrap();
    std::fs::write(dir.join("files"), "[]").unwrap();
    screen.keys("jjjp2");
    assert!(
        until(&mut screen, |s| s.has("Pull request or account changed")),
        "{}",
        screen.text()
    );
    std::fs::remove_file(dir.join("moved")).unwrap();
    std::fs::remove_file(dir.join("files")).unwrap();
    screen.keys("r");
    assert!(
        until(&mut screen, |s| s.has("frame.gain")),
        "{}",
        screen.text()
    );
    assert!(screen.has("unified"));
    assert_eq!(
        screen.find("frame.gain").1 + 1,
        screen.find("cache.rs:30").1
    );
    screen.terminal.backend_mut().resize(120, 36);
    screen
        .terminal
        .resize(ratatui::layout::Rect::new(0, 0, 120, 36))
        .unwrap();
    screen.keys("t");
    assert!(
        screen.has("split  ·") && !screen.has("╭ Files ─"),
        "{}",
        screen.text()
    );
    screen.keys("dj");
    screen.press(KeyCode::Enter);
    assert!(screen.has("No review yet") && screen.has("Which changes"));
    screen.press(KeyCode::Esc);
    std::fs::write(dir.join("files"), "[]").unwrap();
    let mut empty = Screen::new("files-empty", 132, 36);
    empty.app.start_diff_worker();
    empty.keys("jjjp2");
    assert!(until(&mut empty, |s| s.has("No files changed in this range.")));
    empty.keys("GJvzs");
    assert!(empty.has("No files changed in this range."));
}
