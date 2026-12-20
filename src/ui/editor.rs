//! The popup for writing a note or editing a todo.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::text::{self, truncate, wrap_ranges};
use super::theme::Palette;
use super::{centered, day};
use crate::rules::{IssueRow, Row};

/// A part of the popup a click acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Save,
    Drop,
}

/// What the app should do after a key or a click in the popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Continue,
    Save,
    Drop,
}

pub(super) enum Edit {
    Note {
        number: u64,
        issue: bool,
        /// The state of the pull request or issue when the editor was opened.
        basis: String,
    },
    /// The first line is the title, the rest is the note.
    Add,
    /// Keep the original text to detect concurrent edits on save.
    Title(u64, String),
    TodoNote(u64, String),
}

pub(super) struct Editor {
    pub edit: Edit,
    pub note: TextInput,
}

impl Editor {
    pub fn new(number: u64, issue: bool, basis: String, note: String) -> Self {
        Self {
            edit: Edit::Note {
                number,
                issue,
                basis,
            },
            note: TextInput::new(note),
        }
    }

    pub fn todo(edit: Edit) -> Self {
        let text = match &edit {
            Edit::Add => String::new(),
            Edit::Title(_, old) | Edit::TodoNote(_, old) => old.clone(),
            Edit::Note { .. } => unreachable!(),
        };
        Self {
            edit,
            note: TextInput::new(text),
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Outcome::Drop,
            KeyCode::Char('s') if ctrl => return Outcome::Save,
            KeyCode::Enter if ctrl => return Outcome::Save,
            KeyCode::Enter | KeyCode::Char('\r' | '\n') if matches!(self.edit, Edit::Title(..)) => {
            }
            _ => self.note.key(key),
        }
        Outcome::Continue
    }

    pub fn click(&mut self, hit: Hit) -> Outcome {
        match hit {
            Hit::Save => Outcome::Save,
            Hit::Drop => Outcome::Drop,
        }
    }

    pub fn paste(&mut self, text: &str) {
        let newline = if matches!(self.edit, Edit::Title(..)) {
            " "
        } else {
            "\n"
        };
        self.note
            .insert_str(&text.replace("\r\n", "\n").replace(['\r', '\n'], newline));
    }

    /// Shows the item's title and, for GitHub items, what a note written now reads.
    pub fn render(
        &self,
        frame: &mut Frame,
        area: Rect,
        p: &Palette,
        title: &str,
        about: Vec<Span<'static>>,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let at = centered(
            area,
            68.min(area.width.saturating_sub(4)),
            13.min(area.height),
        );
        frame.render_widget(Clear, at);
        let heading = match self.edit {
            Edit::Note { number, issue, .. } => {
                let kind = if issue { "issue " } else { "" };
                format!(" Note on {kind}#{number} ")
            }
            Edit::Add => " New todo ".to_owned(),
            Edit::Title(id, _) => format!(" Edit T{id} "),
            Edit::TodoNote(id, _) => format!(" Note on T{id} "),
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(heading, Style::new().fg(p.text).bold()))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        let [_, title_row, note, basis, _, actions] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);

        let title = if matches!(self.edit, Edit::Add) {
            "Enter starts an optional note on the next line."
        } else {
            title
        };
        let title = truncate(title, title_row.width as usize);
        frame.render_widget(Line::styled(title, p.subtext1), title_row);

        let (label, placeholder) = match self.edit {
            Edit::Add => (" Title and note ", "Todo title on the first line"),
            Edit::Title(..) => (" Title ", "Todo title"),
            _ => (" Note ", "What to remember about it, in a sentence or two"),
        };
        let note_block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(label, Style::new().fg(p.lavender)));
        let text_area = note_block.inner(note).inner(Margin::new(1, 0));
        frame.render_widget(note_block, note);
        let content = self.note.text();
        if content.is_empty() {
            frame.render_widget(
                Line::styled(placeholder, Style::new().fg(p.overlay0).italic()),
                text_area,
            );
            frame.set_cursor_position((text_area.x, text_area.y));
        } else if !text_area.is_empty() {
            let lines = wrap_ranges(content, text_area.width as usize);
            let (line, column) = self.note.cursor_at(&lines);
            let height = text_area.height as usize;
            let first = (line + 1).saturating_sub(height);
            for (i, range) in lines.iter().enumerate().skip(first).take(height) {
                let at = Rect {
                    y: text_area.y + (i - first) as u16,
                    height: 1,
                    ..text_area
                };
                frame.render_widget(Line::styled(content[range.clone()].to_owned(), p.text), at);
            }
            let x = (text_area.x + column as u16).min(text_area.right());
            frame.set_cursor_position((x, text_area.y + (line - first) as u16));
        }

        let about = if matches!(self.edit, Edit::Note { .. }) {
            about
        } else {
            vec![Span::styled(
                "Saved locally for this repository.",
                p.overlay1,
            )]
        };
        frame.render_widget(Line::from(text::fit(about, basis.width as usize)), basis);

        let keys = [("ctrl+s", "save", Hit::Save), ("esc", "drop", Hit::Drop)];
        let width: u16 = keys
            .iter()
            .map(|(k, l, _)| (k.len() + 1 + l.len() + 3) as u16)
            .sum::<u16>()
            - 3;
        let mut x = actions.right().saturating_sub(width);
        for (key, name, hit) in keys {
            let line = Line::from(vec![
                Span::styled(key, Style::new().fg(p.lavender).bold()),
                Span::styled(format!(" {name}"), p.overlay1),
            ]);
            let cell = Rect {
                x,
                width: line.width() as u16,
                ..actions
            }
            .intersection(actions);
            frame.render_widget(line, cell);
            hits.push((cell, hit));
            x = cell.right() + 3;
        }
    }
}

/// What a note on an issue written now reads: the issue and its comments.
pub(super) fn issue_basis_words(row: &IssueRow, p: &Palette) -> Vec<Span<'static>> {
    let count = row.issue.comment_count;
    let comments = match count {
        0 => "no comments yet".to_owned(),
        1 => "its one comment".to_owned(),
        n => format!("its {n} comments"),
    };
    let stale = if count == 0 {
        "A comment makes it stale."
    } else {
        "A new one makes it stale."
    };
    vec![Span::styled(
        format!("Reads the issue and {comments}. {stale}"),
        p.overlay1,
    )]
}

/// What a note written now is about: the head commit and the latest review or comment.
pub(super) fn basis_words(row: &Row, p: &Palette) -> Vec<Span<'static>> {
    let pr = &row.pr;
    let commit = pr.head_oid.get(..7).unwrap_or(&pr.head_oid).to_owned();
    let reviews = pr.reviews.iter().filter_map(|review| review.at);
    let comments = pr.comments.iter().filter(|c| !c.is_bot).map(|c| c.at);
    let last = reviews.chain(comments).max();
    let mut spans = vec![
        Span::styled("Reads commit ", p.overlay1),
        Span::styled(commit, p.subtext0),
    ];
    spans.push(Span::styled(
        match last {
            Some(at) => format!(" and what was said up to {}", day(at)),
            None => ", with no review or comment yet".to_owned(),
        },
        p.overlay1,
    ));
    spans
}

/// Text being typed, with a cursor.
pub(super) struct TextInput {
    text: String,
    /// A byte index into `text`, always at a character boundary.
    cursor: usize,
}

impl TextInput {
    pub fn new(text: String) -> Self {
        Self {
            cursor: text.len(),
            text,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('w') if ctrl => {
                let start = self.word_start();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Char('u') if ctrl => {
                let start = self.line_start();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Char(c) if !ctrl && !alt => self.insert_str(c.encode_utf8(&mut [0; 4])),
            KeyCode::Enter => self.insert_str("\n"),
            KeyCode::Backspace => {
                if let Some(before) = self.before() {
                    self.text.replace_range(before..self.cursor, "");
                    self.cursor = before;
                }
            }
            KeyCode::Delete => {
                if let Some(after) = self.after() {
                    self.text.replace_range(self.cursor..after, "");
                }
            }
            KeyCode::Left => self.cursor = self.before().unwrap_or(self.cursor),
            KeyCode::Right => self.cursor = self.after().unwrap_or(self.cursor),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => {
                self.cursor = self.text[self.cursor..]
                    .find('\n')
                    .map_or(self.text.len(), |i| self.cursor + i);
            }
            _ => {}
        }
    }

    pub fn insert_str(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    /// The line and column of the cursor among `lines`, as [`wrap_ranges`] gives them.
    pub fn cursor_at(&self, lines: &[std::ops::Range<usize>]) -> (usize, usize) {
        let line = lines
            .iter()
            .rposition(|range| range.start <= self.cursor)
            .unwrap_or(0);
        let range = lines.get(line).cloned().unwrap_or(0..0);
        let end = self.cursor.min(range.end).max(range.start);
        (line, text::width(&self.text[range.start..end]))
    }

    fn before(&self) -> Option<usize> {
        self.text[..self.cursor]
            .char_indices()
            .last()
            .map(|(i, _)| i)
    }

    fn after(&self) -> Option<usize> {
        let c = self.text[self.cursor..].chars().next()?;
        Some(self.cursor + c.len_utf8())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn word_start(&self) -> usize {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end_matches(' ');
        trimmed.rfind([' ', '\n']).map_or(0, |i| i + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(input: &mut TextInput, code: KeyCode) {
        input.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn typing_moves_the_cursor_and_backspace_takes_whole_characters() {
        let mut input = TextInput::new("ok".to_owned());
        press(&mut input, KeyCode::Char('é'));
        press(&mut input, KeyCode::Left);
        press(&mut input, KeyCode::Left);
        press(&mut input, KeyCode::Char('!'));
        assert_eq!(input.text(), "o!ké");
        press(&mut input, KeyCode::End);
        press(&mut input, KeyCode::Backspace);
        assert_eq!(input.text(), "o!k");
        input.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(input.text(), "");
    }

    #[test]
    fn the_cursor_is_found_on_its_wrapped_line() {
        let input = TextInput::new("fixed two".to_owned());
        let lines = wrap_ranges(input.text(), 6);
        assert_eq!(input.cursor_at(&lines), (1, 3));
    }

    #[test]
    fn keys_go_to_the_note_and_escape_drops() {
        let mut editor = Editor::new(1, false, "basis".to_owned(), String::new());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(editor.key(key(KeyCode::Char('l'))), Outcome::Continue);
        editor.key(key(KeyCode::Tab));
        assert_eq!(editor.note.text(), "l", "tab does nothing");
        assert_eq!(editor.key(key(KeyCode::Esc)), Outcome::Drop);
        let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(editor.key(save), Outcome::Save);
    }

    #[test]
    fn new_todos_take_a_title_then_an_optional_multiline_note() {
        let mut editor = Editor::todo(Edit::Add);
        editor.paste("Read the test log");
        let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(editor.key(save), Outcome::Save);
        assert_eq!(editor.note.text(), "Read the test log");
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(editor.key(enter), Outcome::Continue);
        editor.paste("Check the dates.\r\nAsk cy.");
        assert_eq!(editor.key(save), Outcome::Save);
        assert_eq!(
            editor.note.text(),
            "Read the test log\nCheck the dates.\nAsk cy."
        );
    }

    #[test]
    fn a_todo_title_stays_on_one_line_but_its_note_keeps_line_breaks() {
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let mut title = Editor::todo(Edit::Title(3, "Ask ".into()));
        title.paste("cy\r\nabout limits");
        assert_eq!(title.key(enter), Outcome::Continue);
        assert_eq!(title.note.text(), "Ask cy about limits");

        let mut note = Editor::todo(Edit::TodoNote(3, "One".into()));
        note.key(enter);
        note.paste("Two\rThree");
        assert_eq!(note.note.text(), "One\nTwo\nThree");
        assert_eq!(
            note.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Outcome::Drop
        );
    }
}
