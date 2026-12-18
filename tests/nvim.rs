//! Embeds `nvim --clean` and drives it as the item page does: shows notes, sends keys,
//! resizes and stops it. Where there is no `nvim` on the PATH, as in the Nix build, the
//! tests say so and pass.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gh_tui::nvim::{Event, Nvim};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

const WIDTH: u16 = 50;
const HEIGHT: u16 = 10;
/// What a cell the grid does not cover keeps.
const UNTOUCHED: &str = "¤";

fn have_nvim() -> bool {
    let found = Command::new("nvim").arg("--version").output().is_ok();
    if !found {
        eprintln!("skipped: no nvim on the PATH");
    }
    found
}

fn start(command: &[&str]) -> Nvim {
    let command: Vec<String> = command.iter().map(|part| (*part).to_owned()).collect();
    Nvim::start(&command, WIDTH, HEIGHT, false, "gh-tui").unwrap()
}

/// An empty folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gh-tui-nvim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Takes events until `done` says so, given what was seen, for up to 3 s, and returns them.
fn until(nvim: &mut Nvim, done: impl Fn(&Nvim, &[Event]) -> bool) -> Vec<Event> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut seen = Vec::new();
    loop {
        seen.extend(nvim.events());
        if done(nvim, &seen) {
            return seen;
        }
        assert!(Instant::now() < deadline, "not done after {seen:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn saw(event: Event) -> impl Fn(&Nvim, &[Event]) -> bool {
    move |_, seen| seen.contains(&event)
}

fn cursor_on(line: usize) -> impl Fn(&Nvim, &[Event]) -> bool {
    move |_, seen| {
        let on = |event: &Event| matches!(event, Event::Cursor { line: got, .. } if *got == line);
        seen.iter().any(on)
    }
}

/// The top line of the last cursor event on `line`.
fn top(seen: &[Event], line: usize) -> usize {
    seen.iter()
        .rev()
        .find_map(|event| match event {
            Event::Cursor { line: got, top } if *got == line => Some(*top),
            _ => None,
        })
        .unwrap()
}

/// The rows of the screen, drawn into an area bigger than the grid.
fn screen(nvim: &Nvim) -> Vec<String> {
    let mut buf = Buffer::empty(Rect::new(0, 0, WIDTH + 5, HEIGHT + 2));
    for cell in &mut buf.content {
        cell.set_symbol(UNTOUCHED);
    }
    nvim.render(buf.area, &mut buf);
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

/// The size of the grid, by the cells it draws.
fn size(nvim: &Nvim) -> (usize, usize) {
    let screen = screen(nvim);
    let width = screen[0]
        .chars()
        .take_while(|&c| c.to_string() != UNTOUCHED)
        .count();
    let height = screen
        .iter()
        .take_while(|row| !row.starts_with(UNTOUCHED))
        .count();
    (width, height)
}

fn shows(text: &str) -> impl Fn(&Nvim, &[Event]) -> bool {
    move |nvim, _| screen(nvim).iter().any(|row| row.contains(text))
}

fn press(nvim: &mut Nvim, code: KeyCode) {
    nvim.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(nvim: &mut Nvim, text: &str) {
    for c in text.chars() {
        press(nvim, KeyCode::Char(c));
    }
}

#[test]
fn neovim_draws_a_note_and_its_keys_move_the_cursor_and_call_back() {
    if !have_nvim() {
        return;
    }
    let dir = scratch("keys");
    let mut text = String::from("# First line of a\n");
    for n in 2..=60 {
        let word = if n == 42 { "target" } else { "line" };
        text.push_str(&format!("{word} {n}\n"));
    }
    let (a, b) = (dir.join("a.md"), dir.join("b.md"));
    std::fs::write(&a, &text).unwrap();
    std::fs::write(&b, "# First line of b\n").unwrap();

    let mut nvim = start(&["nvim", "--clean"]);
    assert_eq!(size(&nvim), (usize::from(WIDTH), usize::from(HEIGHT)));
    nvim.show(&a);
    until(&mut nvim, shows("First line of a"));
    assert!(screen(&nvim)[0].starts_with("# First line of a "));

    press(&mut nvim, KeyCode::Char('j'));
    until(&mut nvim, cursor_on(2));
    press(&mut nvim, KeyCode::Char('G'));
    until(&mut nvim, cursor_on(60));
    type_text(&mut nvim, "gg");
    until(&mut nvim, cursor_on(1));
    type_text(&mut nvim, "/target");
    press(&mut nvim, KeyCode::Enter);
    let top_of_42 = top(&until(&mut nvim, cursor_on(42)), 42);
    assert!(top_of_42 > 1, "the window scrolled to line 42");

    press(&mut nvim, KeyCode::Tab);
    until(&mut nvim, saw(Event::Tab { back: false }));
    nvim.key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    until(&mut nvim, saw(Event::Tab { back: true }));
    press(&mut nvim, KeyCode::Esc);
    until(&mut nvim, saw(Event::Back));

    press(&mut nvim, KeyCode::Char('i'));
    until(&mut nvim, saw(Event::Mode("insert".to_owned())));
    assert_eq!(nvim.mode(), "insert");
    press(&mut nvim, KeyCode::Esc);
    let seen = until(&mut nvim, saw(Event::Mode("normal".to_owned())));
    assert!(
        !seen.contains(&Event::Back),
        "Esc in insert mode is Neovim's"
    );

    // Another note, then the first again where it was left.
    nvim.show(&b);
    until(&mut nvim, |nvim, seen| {
        shows("First line of b")(nvim, seen) && cursor_on(1)(nvim, seen)
    });
    nvim.show(&a);
    until(
        &mut nvim,
        saw(Event::Cursor {
            line: 42,
            top: top_of_42,
        }),
    );

    nvim.go_to_line(20);
    until(&mut nvim, saw(Event::Cursor { line: 20, top: 20 }));

    nvim.resize(30, 5);
    until(&mut nvim, |nvim, _| size(nvim) == (30, 5));

    type_text(&mut nvim, ":qa!");
    press(&mut nvim, KeyCode::Enter);
    until(&mut nvim, saw(Event::Exited("nvim quit".to_owned())));
    assert!(!nvim.alive());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dropping_neovim_stops_it_even_through_a_wrapper() {
    if !have_nvim() {
        return;
    }
    let dir = scratch("drop");
    let pid_file = dir.join("pid");
    let wrapper = r#"echo $$ > "$0" && exec nvim --clean "$@""#;
    let nvim = start(&["sh", "-c", wrapper, pid_file.to_str().unwrap()]);
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let running = || {
        let status = Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(Stdio::null())
            .status();
        status.unwrap().success()
    };
    assert!(running());
    drop(nvim);
    assert!(!running(), "Neovim stopped with the page");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_command_that_is_not_there_or_is_not_neovim_is_an_error() {
    let command = ["not-there".to_owned()];
    let error = Nvim::start(&command, WIDTH, HEIGHT, false, "gh-tui").err();
    assert!(error.is_some_and(|e| e.starts_with("could not run not-there")));

    let command = ["false".to_owned()];
    let error = Nvim::start(&command, WIDTH, HEIGHT, false, "gh-tui").err();
    assert_eq!(error.as_deref(), Some("false ended with exit status: 1"));
}
