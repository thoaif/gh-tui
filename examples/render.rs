//! Draws the TUI from the synthetic fixture without a terminal, through ratatui's test
//! backend, and prints the screen.
//!
//! ```text
//! cargo run --example render -- [--size 132x36] [--light] [--ansi] [--keys "j j Enter"]
//!     [--plugins tests/fixtures/plugins] [--pictures] [--config FILE]
//! ```
//!
//! `--keys` takes key names (`j`, `G`, `Enter`, `Esc`, `Tab`, `Down`, `PageDown`, `Ctrl+s`),
//! `text:…` to type (`_` for a space) or `click:X,Y` to click the cell in column X, row Y.
//! Each is one event, with a frame drawn before it so that clicks land where they would.
//! `--ansi` prints the colors as 24-bit escape codes, to look at the frame in a terminal.
//! `--plugins` loads the plugins in a folder, and runs them as the frame is drawn.
//! `--pictures` asks the terminal it runs in how it shows pictures, so that a preview's
//! pictures are drawn for it, as kitty graphics for example, instead of in half blocks. It
//! goes with `--ansi`, printed to that same terminal. `--config` reads a config file, for its
//! views.

use std::fmt::Write as _;

use anyhow::{Context as _, bail};
use gh_tui::config::{Config, Theme};
use gh_tui::fields::{Context, Item, Registry};
use gh_tui::github;
use gh_tui::records::{Kind, Record, Records, STATUS, Seen, basis, issue_basis};
use gh_tui::rules::{self, RepoRules};
use gh_tui::ui::App;
use gh_tui::units;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

fn main() -> anyhow::Result<()> {
    let (mut width, mut height) = (132, 36);
    let mut theme = Theme::Dark;
    let mut keys = String::new();
    let mut ansi = false;
    let mut plugins = None;
    let mut pictures = false;
    let mut config_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--size" => {
                let size = value()?;
                let (w, h) = size.split_once('x').context("--size WxH")?;
                (width, height) = (w.parse()?, h.parse()?);
            }
            "--light" => theme = Theme::Light,
            "--ansi" => ansi = true,
            "--keys" => keys = value()?,
            "--plugins" => plugins = Some(std::path::PathBuf::from(value()?)),
            "--pictures" => pictures = true,
            "--config" => config_path = Some(std::path::PathBuf::from(value()?)),
            other => bail!("unknown argument {other}"),
        }
    }

    let now: Timestamp = "2026-12-08T09:00:00Z".parse()?;
    let snapshot = github::parse(
        "acme/rocket",
        include_str!("../tests/fixtures/rocket.json"),
        now,
    )?;
    let issues = github::parse_issues(
        "acme/rocket",
        include_str!("../tests/fixtures/issues.json"),
        now,
    )?;
    let merged = github::parse_merged(
        "acme/rocket",
        include_str!("../tests/fixtures/merged.json"),
        now,
    )?;

    // Notes in a scratch file: three current ones and a stale one.
    let records_path =
        std::env::temp_dir().join(format!("gh-tui-render-{}.json", std::process::id()));
    let record = |number: u64, note: &str, current: bool| {
        let pr = snapshot.prs.iter().find(|pr| pr.number == number).unwrap();
        let record = Record {
            note: note.to_owned(),
            by: "ann".to_owned(),
            at: now,
            basis: if current {
                basis(pr)
            } else {
                "0000000.0".to_owned()
            },
        };
        (number, record)
    };
    Records::update(&records_path, |records| {
        records.records.extend([
            record(114, "Step responses are in the description now.", true),
            record(106, "The dry run still writes the lock file.", true),
            record(102, "Waiting on the uplink team's rate limits.", true),
            record(112, "One question inline was open.", false),
        ]);
        // Notes on issues: one current, and one written before the latest comment.
        let issue_note = |number: u64, note: &str, current: bool| {
            let issue = issues.issues.iter().find(|i| i.number == number).unwrap();
            let record = Record {
                note: note.to_owned(),
                by: "ann".to_owned(),
                at: now,
                basis: if current {
                    issue_basis(issue)
                } else {
                    "issue.0".to_owned()
                },
            };
            (number, record)
        };
        records.records.extend([
            issue_note(
                81,
                "Only on the lunar flyby replay so far. Check how the star catalogue \
                 handles bright limbs.",
                true,
            ),
            issue_note(
                90,
                "Waiting for the planner rewrite before adding units.",
                false,
            ),
        ]);
        // What an earlier run saw: since then #105 and issue #97 have changed status,
        // and #113 has opened. They come out unread, and the bottom row tells of them.
        let earlier = now - jiff::SignedDuration::from_hours(20);
        let registry = Registry::new([]);
        let keys = [STATUS.to_owned()];
        let read = Records::default();
        let cx = Context {
            viewer: &snapshot.viewer,
            now,
            records: &read,
            marks: Vec::new(),
        };
        let seen = |item: Item| registry.seen(&keys, item, &cx);
        let was = |id: &str| Seen::from([(STATUS.to_owned(), id.into())]);
        let rows = units::rows(&snapshot, &RepoRules::default());
        let open: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
        let statuses: Vec<(u64, Seen)> = rows
            .iter()
            .filter(|row| row.pr.number != 113)
            .map(|row| match row.pr.number {
                105 => (105, was("author_responded")),
                number => (number, seen(Item::Pr(row))),
            })
            .collect();
        records.observe(Kind::Pr, &open, &statuses, earlier);
        let issue_rows = rules::issue_rows(&issues, now, 30);
        let open: Vec<u64> = issue_rows.iter().map(|row| row.issue.number).collect();
        let statuses: Vec<(u64, Seen)> = issue_rows
            .iter()
            .map(|row| match row.issue.number {
                97 => (97, was("answered")),
                number => (number, seen(Item::Issue(row))),
            })
            .collect();
        records.observe(Kind::Issue, &open, &statuses, earlier);
    })?;

    let config = Config {
        theme,
        ..match &config_path {
            Some(path) => Config::load(Some(path))?,
            None => Config::default(),
        }
    };
    let mut app = App::new("acme/rocket".to_owned(), &config, records_path.clone())?;
    app.set_headless(now);
    if pictures {
        let picker = ratatui_gfm::Picker::from_query_stdio()
            .map_err(|e| anyhow::anyhow!("could not ask the terminal: {e}"))?;
        app.set_picker(picker);
    }
    if let Some(dir) = &plugins {
        let (plugins, problems) = gh_tui::plugins::load(dir, &config.plugin);
        app.use_plugins(plugins, problems);
    }
    app.load(snapshot);
    app.load_issues(issues);
    app.load_merged(merged, Vec::new());
    // Issue #88's text and its attached picture, for its preview.
    let thread = github::parse_thread(
        "acme/rocket",
        88,
        include_str!("../tests/fixtures/issue-88.json"),
    )?;
    app.show_thread(88, thread);
    // Pull request #104's description, reviews and threads, for its preview.
    let conversation = github::parse_conversation(
        "acme/rocket",
        104,
        include_str!("../tests/fixtures/pull-104.json"),
    )?;
    app.show_conversation(104, conversation);
    let drift = include_bytes!("../crates/ratatui-gfm/tests/fixtures/drift.png");
    app.show_picture(
        "https://github.com/user-attachments/assets/7d0c2f4e-drift",
        ratatui_gfm::decode(drift).map_err(anyhow::Error::msg)?,
    );

    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| app.render(frame))?;
    for step in keys.split_whitespace() {
        for event in events(step)? {
            app.handle(&event);
            terminal.draw(|frame| app.render(frame))?;
        }
    }
    let _ = std::fs::remove_file(records_path);
    print!("{}", screen(terminal.backend().buffer(), ansi));
    Ok(())
}

/// The events one `--keys` word stands for.
fn events(step: &str) -> anyhow::Result<Vec<Event>> {
    let key = |code, modifiers| Event::Key(KeyEvent::new(code, modifiers));
    if let Some(text) = step.strip_prefix("text:") {
        let typed = text.replace('_', " ");
        return Ok(typed
            .chars()
            .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE))
            .collect());
    }
    if let Some(at) = step.strip_prefix("click:") {
        let (x, y) = at.split_once(',').context("click:X,Y")?;
        return Ok(vec![Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x.parse()?,
            row: y.parse()?,
            modifiers: KeyModifiers::NONE,
        })]);
    }
    let (name, modifiers) = match step.strip_prefix("Ctrl+") {
        Some(name) => (name, KeyModifiers::CONTROL),
        None => (step, KeyModifiers::NONE),
    };
    let code = match name {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "BackTab" => KeyCode::BackTab,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "Backspace" => KeyCode::Backspace,
        "Space" => KeyCode::Char(' '),
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => KeyCode::Char(c),
                _ => bail!("no key named {name}"),
            }
        }
    };
    Ok(vec![key(code, modifiers)])
}

/// The buffer as lines of text, with 24-bit color escapes when `ansi` is set.
fn screen(buffer: &Buffer, ansi: bool) -> String {
    let mut out = String::new();
    let area = buffer.area;
    for y in area.top()..area.bottom() {
        let mut last = None;
        let mut skip = 0;
        for x in area.left()..area.right() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let cell = &buffer[(x, y)];
            let symbol = cell.symbol();
            // A kitty picture's cell holds its escape sequence and a placeholder, which
            // take one column.
            skip = if symbol.contains(['\x1b', '\u{10EEEE}']) {
                0
            } else {
                symbol.width().saturating_sub(1)
            };
            if ansi {
                let style = (cell.fg, cell.bg, cell.modifier);
                if last != Some(style) {
                    out.push_str("\x1b[0m");
                    if cell.modifier.contains(Modifier::BOLD) {
                        out.push_str("\x1b[1m");
                    }
                    if cell.modifier.contains(Modifier::ITALIC) {
                        out.push_str("\x1b[3m");
                    }
                    if cell.modifier.contains(Modifier::UNDERLINED) {
                        out.push_str("\x1b[4m");
                    }
                    push_color(&mut out, cell.fg, 38);
                    push_color(&mut out, cell.bg, 48);
                    last = Some(style);
                }
            }
            out.push_str(symbol);
        }
        if ansi {
            out.push_str("\x1b[0m");
        }
        let trimmed = if ansi {
            out.as_str()
        } else {
            out.trim_end_matches(' ')
        };
        out.truncate(trimmed.len());
        out.push('\n');
    }
    out
}

fn push_color(out: &mut String, color: Color, layer: u8) {
    let _ = match color {
        Color::Rgb(r, g, b) => write!(out, "\x1b[{layer};2;{r};{g};{b}m"),
        Color::Indexed(i) => write!(out, "\x1b[{layer};5;{i}m"),
        _ => Ok(()),
    };
}
