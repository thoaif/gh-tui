//! Checks that a filter passes the pull requests and the issues that the keys of today's
//! tabs show: `m`, `t`, `l`, the status tiles and `/`. `gh-tui list --filter` keeps the
//! rows `list` reads that the query passes, as `listed` does here.

use std::path::PathBuf;

use gh_tui::config::Config;
use gh_tui::fields::{Context, Item, Registry};
use gh_tui::filter::Query;
use gh_tui::github;
use gh_tui::model::{Issues, Snapshot};
use gh_tui::records::Records;
use gh_tui::rules::{self, IssueRow, Row};
use gh_tui::ui::App;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

fn now() -> Timestamp {
    "2026-12-08T09:00:00Z".parse().unwrap()
}

fn pulls() -> Snapshot {
    github::parse("acme/rocket", include_str!("fixtures/rocket.json"), now()).unwrap()
}

fn issues() -> Issues {
    github::parse_issues("acme/rocket", include_str!("fixtures/issues.json"), now()).unwrap()
}

struct Screen {
    app: App,
    terminal: Terminal<TestBackend>,
    records: PathBuf,
}

impl Screen {
    /// The TUI on the fixtures, tall enough to show every row.
    fn new(name: &str) -> Self {
        let records =
            std::env::temp_dir().join(format!("gh-tui-filter-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&records);
        let config = Config::default();
        let mut app = App::new("acme/rocket".to_owned(), &config, records.clone()).unwrap();
        app.set_headless(now());
        app.load(pulls());
        app.load_issues(issues());
        let mut screen = Self {
            app,
            terminal: Terminal::new(TestBackend::new(200, 50)).unwrap(),
            records,
        };
        screen.draw();
        screen
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.terminal.draw(|frame| app.render(frame)).unwrap();
    }

    fn press(&mut self, code: KeyCode) {
        let event = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
        self.app.handle(&event);
        self.draw();
    }

    /// Presses each key of `keys`, `↹` for Tab and `⏎` for Enter.
    fn keys(&mut self, keys: &str) {
        for key in keys.chars() {
            self.press(match key {
                '↹' => KeyCode::Tab,
                '⏎' => KeyCode::Enter,
                c => KeyCode::Char(c),
            });
        }
    }

    /// The numbers of the table's rows, in order. A row starts with the selection bar,
    /// the unread dot and a space, then the number.
    fn rows(&self) -> Vec<u64> {
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.height)
            .filter_map(|y| {
                let line: Vec<String> = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_owned())
                    .collect();
                let starts = line[0] == "│"
                    && ["▌", " "].contains(&line[1].as_str())
                    && ["●", " "].contains(&line[2].as_str())
                    && line[3] == " ";
                let digits: String = line[4..]
                    .iter()
                    .take_while(|cell| cell.chars().all(|c| c.is_ascii_digit()) && !cell.is_empty())
                    .map(String::as_str)
                    .collect();
                if !starts || digits.is_empty() {
                    return None;
                }
                digits.parse().ok()
            })
            .collect()
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.records);
    }
}

/// The rows `gh-tui list --filter QUERY` prints from the fixtures: the pull requests
/// `list` reads that pass, then the issues.
fn listed(query: &str) -> Vec<u64> {
    let snapshot = pulls();
    let prs: Vec<Row> = rules::rows(&snapshot, &Config::default().rules("acme/rocket"));
    let issues: Vec<IssueRow> = rules::issue_rows(&issues(), now(), 30);
    let query = Query::new(query, &Registry::new([])).unwrap_or_else(|e| panic!("{e}"));
    let records = Records::default();
    let cx = Context {
        viewer: &snapshot.viewer,
        now: now(),
        records: &records,
        marks: Vec::new(),
    };
    let items = prs
        .iter()
        .map(Item::Pr)
        .chain(issues.iter().map(Item::Issue));
    items
        .filter(|&item| query.matches(item, &cx))
        .map(Item::number)
        .collect()
}

/// The pull requests' targets, most used first, as `t` steps through them.
fn targets() -> Vec<String> {
    let rows = rules::rows(&pulls(), &Config::default().rules("acme/rocket"));
    let mut counts: Vec<(String, usize)> = Vec::new();
    for row in &rows {
        match counts.iter_mut().find(|(base, _)| *base == row.pr.base) {
            Some((_, count)) => *count += 1,
            None => counts.push((row.pr.base.clone(), 1)),
        }
    }
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts.into_iter().map(|(base, _)| base).collect()
}

/// The issues' labels, most used first, then by name, as `l` steps through them.
fn labels() -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for label in issues().issues.iter().flat_map(|issue| &issue.labels) {
        match counts.iter_mut().find(|(other, _)| other == label) {
            Some((_, count)) => *count += 1,
            None => counts.push((label.clone(), 1)),
        }
    }
    counts.sort_by(|(a, m), (b, n)| n.cmp(m).then(a.cmp(b)));
    counts.into_iter().map(|(label, _)| label).collect()
}

/// Presses `keys` on a fresh screen and checks that the table shows what `query` passes.
fn same(keys: &str, query: &str) {
    let mut screen = Screen::new("same");
    screen.keys(keys);
    let shown = screen.rows();
    assert!(!shown.is_empty() || keys.is_empty(), "{keys} shows no row");
    assert_eq!(listed(query), shown, "{keys:?} and {query:?}");
}

#[test]
fn the_list_tab_and_its_keys_show_what_their_filters_pass() {
    same("", "is:pr");
    same("m", "is:pr involves:@me");
    for (key, status) in [
        ('1', "not_reviewed"),
        ('2', "review_requested"),
        ('3', "changes_requested"),
        ('4', "author_responded"),
        ('5', "reviewed"),
    ] {
        same(&key.to_string(), &format!("is:pr status:{status}"));
    }
    same("2", "is:pr status:\"Review Requested\"");
    let targets = targets();
    assert!(targets.len() >= 3, "{targets:?}");
    for (presses, target) in targets.iter().enumerate() {
        let keys = "t".repeat(presses + 1);
        same(&keys, &format!("is:pr base:{target}"));
    }
    for word in ["fus", "STAGE", "#10", "ann", "cy"] {
        same(&format!("/{word}⏎"), &format!("is:pr {word}"));
    }
    same("/stage 2⏎", "is:pr \"stage 2\"");
    same("m5", "is:pr involves:@me status:reviewed");
    same(
        "t1",
        &format!("is:pr base:{} status:not_reviewed", targets[0]),
    );
    same("/stage⏎tt", &format!("is:pr stage base:{}", targets[1]));
}

#[test]
fn the_issues_tab_and_its_keys_show_what_their_filters_pass() {
    same("↹↹", "is:issue");
    same("↹↹m", "is:issue involves:@me");
    for (key, status) in [
        ('1', "new"),
        ('2', "assigned"),
        ('3', "answered"),
        ('4', "needs_reply"),
        ('5', "fix_open"),
    ] {
        same(&format!("↹↹{key}"), &format!("is:issue status:{status}"));
    }
    same("↹↹6", "is:issue is:quiet");
    let labels = labels();
    assert!(labels.len() >= 3, "{labels:?}");
    for (presses, label) in labels.iter().take(4).enumerate() {
        let keys = format!("↹↹{}", "l".repeat(presses + 1));
        same(&keys, &format!("is:issue label:{label}"));
    }
    for word in ["schedule", "bug", "Guidance", "#9", "dee"] {
        same(&format!("↹↹/{word}⏎"), &format!("is:issue {word}"));
    }
    same(
        "↹↹l4",
        &format!("is:issue label:{} status:needs_reply", labels[0]),
    );
    same("↹↹m3", "is:issue involves:@me status:answered");
}
