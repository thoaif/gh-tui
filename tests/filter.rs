use std::collections::BTreeMap;
use std::path::PathBuf;

use gh_tui::config::Config;
use gh_tui::fields::{Context, Item, Registry};
use gh_tui::filter::Query;
use gh_tui::github;
use gh_tui::model::{Issues, Snapshot};
use gh_tui::records::Records;
use gh_tui::rules::{self, IssueRow, Row};
use gh_tui::ui::App;
use gh_tui::{units, views};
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

fn config() -> Config {
    toml::from_str(
        r#"
        [view.list]
        filter = "is:pr -is:draft"
        columns = ["number", "title", "status", "updated"]
        sort = "number"
        tiles = "status"
        "#,
    )
    .unwrap()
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
        let mut app = App::new("acme/rocket".to_owned(), &config(), records.clone()).unwrap();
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

    fn keys(&mut self, keys: &str) {
        for key in keys.chars() {
            self.press(match key {
                '⏎' => KeyCode::Enter,
                c => KeyCode::Char(c),
            });
        }
    }

    fn open(&mut self, view: &str) {
        self.keys(&format!("v{view}⏎"));
    }

    fn read(&mut self, snapshot: Snapshot) {
        self.app.load(snapshot);
        self.draw();
    }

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
                let rest = line[4..].concat();
                let rest = ["PR", "Issue"]
                    .iter()
                    .find_map(|kind| rest.strip_prefix(kind))
                    .map_or(rest.as_str(), str::trim_start);
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if !starts || digits.is_empty() {
                    return None;
                }
                digits.parse().ok()
            })
            .collect()
    }

    fn units(&self) -> Vec<u64> {
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.height)
            .filter_map(|y| {
                let line: String = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect();
                let row = line.strip_prefix('│')?;
                let first = row.split_whitespace().find(|word| word.starts_with('#'))?;
                first.trim_start_matches('#').parse().ok()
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
    listed_by(query, None, &Records::default(), &pulls())
}

fn listed_by(
    query: &str,
    sort: Option<&views::Sort>,
    records: &Records,
    snapshot: &Snapshot,
) -> Vec<u64> {
    let prs: Vec<Row> = rules::rows(snapshot, &Config::default().rules("acme/rocket"));
    let issues: Vec<IssueRow> = rules::issue_rows(&issues(), now(), 30);
    let registry = Registry::new([]);
    let query = Query::new(query, &registry).unwrap_or_else(|e| panic!("{e}"));
    let cx = Context {
        viewer: &snapshot.viewer,
        now: now(),
        records,
        marks: Vec::new(),
    };
    let items = prs
        .iter()
        .map(Item::Pr)
        .chain(issues.iter().map(Item::Issue));
    let mut items: Vec<Item> = items.filter(|&item| query.matches(item, &cx)).collect();
    if let Some(sort) = sort {
        items.sort_by(|&a, &b| sort.compare(a, b, &registry, &cx));
    }
    items
        .into_iter()
        .map(|item| item.number().unwrap())
        .collect()
}

fn view(name: &str) -> views::View {
    let views = views::views(&config(), "acme/rocket");
    views.into_iter().find(|view| view.name == name).unwrap()
}

fn listed_units(query: &str, records: &Records, snapshot: &Snapshot) -> Vec<u64> {
    let read = issues();
    let grouped = units::units(
        &snapshot.prs,
        &read.issues,
        &[],
        &BTreeMap::new(),
        &[],
        false,
    );
    let prs = units::rows(snapshot, &Config::default().rules("acme/rocket"));
    let issues = rules::issue_rows(&read, now(), 30);
    let registry = Registry::new([]);
    let query = Query::new(query, &registry).unwrap_or_else(|e| panic!("{e}"));
    let cx = Context {
        viewer: &snapshot.viewer,
        now: now(),
        records,
        marks: Vec::new(),
    };
    let parts = units::parts(&grouped, &prs, &issues, &[], &records.todos);
    let passing = parts
        .iter()
        .filter(|unit| query.matches(Item::Unit(unit), &cx));
    passing
        .map(|unit| unit.unit.key().number().unwrap())
        .collect()
}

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

/// In the view `name`, `keys` show what `query` passes, in the view's order.
fn same(name: &str, keys: &str, query: &str) {
    let mut screen = Screen::new(&format!("same-{name}"));
    screen.open(name);
    screen.keys(keys);
    let shown = screen.rows();
    assert!(!shown.is_empty(), "{keys} shows no row");
    let view = view(name);
    let query = format!("{} {query}", view.filter);
    let expected = listed_by(&query, view.sort.as_ref(), &Records::default(), &pulls());
    assert_eq!(expected, shown, "{name}: {keys:?} and {query:?}");
}

#[test]
fn the_list_tab_and_its_keys_show_what_their_filters_pass() {
    assert_eq!(
        listed("is:pr -is:draft"),
        listed("is:pr"),
        "list reads no draft"
    );
    let same = |keys: &str, query: &str| same("list", keys, query);
    same("", "is:pr");
    same("m", "is:pr involves:@me");
    for (key, status) in [
        ('1', "not_reviewed"),
        ('2', "review_requested"),
        ('3', "changes_requested"),
        ('4', "author_responded"),
        ('6', "reviewed"),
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
    same("/stage 2⏎", "is:pr stage 2");
    same("/\"stage 2\"⏎", "is:pr \"stage 2\"");
    same("m6", "is:pr involves:@me status:reviewed");
    same(
        "t1",
        &format!("is:pr base:{} status:not_reviewed", targets[0]),
    );
    same("/stage⏎tt", &format!("is:pr stage base:{}", targets[1]));
}

#[test]
fn list_issues_resolves_me_in_filters_and_status_rules_without_reading_pull_requests() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;

    let dir = std::env::temp_dir().join(format!("gh-tui-list-issues-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let gh = dir.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
case "$*" in
    *'pullRequests('*) echo 'unexpected pull request query' >&2; exit 1 ;;
    *'viewer { login }'*'issues('*) cat tests/fixtures/issues.json ;;
    *) echo 'expected issues with the viewer' >&2; exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
    let config = dir.join("config.toml");
    let list = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_gh-tui"))
            .env("XDG_DATA_HOME", &dir)
            .env(
                "PATH",
                format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
            )
            .args(["-R", "acme/rocket", "--config"])
            .arg(&config)
            .args(["list", "--issues", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let issues = result["issues"].as_array().unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["number"], 81);
        issues[0]["status"].clone()
    };

    fs::write(&config, "").unwrap();
    assert_eq!(list(&["--filter", "assignees:@me"]), "Assigned");
    fs::write(
        &config,
        r#"[[field.status.extra]]
before = "assigned"
when = "is:issue assignees:@me"
then = "needs_reply"
"#,
    )
    .unwrap();
    assert_eq!(list(&["--unread"]), "Needs Reply");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_issues_tab_and_its_keys_show_what_their_filters_pass() {
    let same = |keys: &str, query: &str| same("issues", keys, query);
    same("", "is:issue");
    same("m", "is:issue involves:@me");
    for (key, status) in [
        ('1', "new"),
        ('2', "assigned"),
        ('3', "answered"),
        ('4', "needs_reply"),
        ('5', "fix_open"),
    ] {
        same(&key.to_string(), &format!("is:issue status:{status}"));
    }
    same("6", "is:issue is:quiet");
    let labels = labels();
    assert!(labels.len() >= 3, "{labels:?}");
    for (presses, label) in labels.iter().take(4).enumerate() {
        let keys = "l".repeat(presses + 1);
        same(&keys, &format!("is:issue label:{label}"));
    }
    for word in ["schedule", "bug", "Guidance", "#9", "dee"] {
        same(&format!("/{word}⏎"), &format!("is:issue {word}"));
    }
    same(
        "l4",
        &format!("is:issue label:{} status:needs_reply", labels[0]),
    );
    same("m3", "is:issue involves:@me status:answered");
    same("/label:bug -status:new⏎", "is:issue label:bug -status:new");
    same("/fix:108⏎", "is:issue fixes:108");
    same(
        "/no:assignees -label:bug⏎",
        "is:issue no:assignees -label:bug",
    );
}

#[test]
fn mine_mixes_pull_requests_and_issues_and_its_keys_work_on_both() {
    let same = |keys: &str, query: &str| same("mine", keys, query);
    same("", "");
    assert!(!listed("is:pr involves:@me").is_empty());
    assert!(!listed("is:issue involves:@me").is_empty());
    // A tile counts a pull request status and the issue status for the same move.
    for (key, statuses) in [
        ('1', "not_reviewed,new"),
        ('2', "review_requested,assigned"),
        ('3', "changes_requested,answered"),
        ('4', "author_responded,needs_reply"),
        ('6', "reviewed,fix_open"),
    ] {
        same(&key.to_string(), &format!("status:{statuses}"));
    }
    // The targets and labels of Mine's own items.
    let mine: Vec<u64> = listed("involves:@me");
    let rows = rules::rows(&pulls(), &Config::default().rules("acme/rocket"));
    let mut bases: Vec<(String, usize)> = Vec::new();
    for row in rows.iter().filter(|row| mine.contains(&row.pr.number)) {
        match bases.iter_mut().find(|(base, _)| *base == row.pr.base) {
            Some((_, count)) => *count += 1,
            None => bases.push((row.pr.base.clone(), 1)),
        }
    }
    bases.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    same("t", &format!("base:{}", bases[0].0));
    same("tt", &format!("base:{}", bases[1].0));
    let issues = rules::issue_rows(&issues(), now(), 30);
    let mut labels: Vec<(&String, usize)> = Vec::new();
    let pr_labels = rows.iter().filter(|row| mine.contains(&row.pr.number));
    let issue_labels = issues.iter().filter(|row| mine.contains(&row.issue.number));
    let all = pr_labels
        .flat_map(|row| &row.pr.labels)
        .chain(issue_labels.flat_map(|row| &row.issue.labels));
    for label in all {
        match labels.iter_mut().find(|(other, _)| *other == label) {
            Some((_, count)) => *count += 1,
            None => labels.push((label, 1)),
        }
    }
    labels.sort_by(|(a, m), (b, n)| n.cmp(m).then(a.cmp(b)));
    same("l", &format!("label:{}", labels[0].0));
    same("/bug⏎", "bug");
    same("/is:issue⏎3", "is:issue status:answered");
}

#[test]
fn every_default_table_view_lists_what_list_view_prints() {
    let mut screen = Screen::new("views");
    let mut changed = pulls();
    for pr in &mut changed.prs {
        if [101, 113].contains(&pr.number) {
            pr.requested = vec!["bob".to_owned()];
        }
    }
    screen.read(changed.clone());
    let records = Records::load(&screen.records).unwrap();
    for name in ["inbox", "mine", "issues", "list"] {
        screen.open(name);
        let view = view(name);
        let expected = listed_by(&view.filter, view.sort.as_ref(), &records, &changed);
        assert!(!expected.is_empty(), "{name}");
        assert_eq!(screen.rows(), expected, "{name}");
    }
    for name in ["work", "my move", "reviewing"] {
        screen.open(name);
        let view = view(&name.replace(' ', "_"));
        let expected = listed_units(&view.filter, &records, &changed);
        assert!(!expected.is_empty(), "{name}");
        assert_eq!(screen.units(), expected, "{name}");
    }
}
