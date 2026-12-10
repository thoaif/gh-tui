//! The popup for writing a note and a verdict on a pull request, or a note on an issue.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear};

use super::text::{self, truncate, wrap_ranges};
use super::theme::Palette;
use super::{centered, day};
use crate::records::Verdict;
use crate::rules::{IssueRow, Row};

/// The choices in the order they are shown and cycled through.
const CHOICES: [Option<Verdict>; 4] = [
    None,
    Some(Verdict::Nothing),
    Some(Verdict::Something),
    Some(Verdict::Blocking),
];

fn label(choice: Option<Verdict>) -> &'static str {
    match choice {
        None => "No verdict",
        Some(Verdict::Nothing) => "Nothing",
        Some(Verdict::Something) => "Some",
        Some(Verdict::Blocking) => "Blocking",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Verdict,
    Note,
}

/// A part of the popup a click acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Verdict(Option<Verdict>),
    Note,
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

/// A record being written.
pub(super) struct Editor {
    pub number: u64,
    /// The note is on an issue, which has no verdict.
    pub issue: bool,
    /// The state of the pull request or issue when the editor was opened, which is the
    /// state the reader is looking at.
    pub basis: String,
    pub verdict: Option<Verdict>,
    pub note: TextInput,
    pub field: Field,
}

impl Editor {
    pub fn new(number: u64, basis: String, verdict: Option<Verdict>, note: String) -> Self {
        Self {
            number,
            issue: false,
            basis,
            verdict,
            note: TextInput::new(note),
            field: Field::Verdict,
        }
    }

    /// An editor for a note on an issue: no verdict, so the note has the keys.
    pub fn for_issue(number: u64, basis: String, note: String) -> Self {
        Self {
            number,
            issue: true,
            basis,
            verdict: None,
            note: TextInput::new(note),
            field: Field::Note,
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Outcome::Drop,
            KeyCode::Char('s') if ctrl => return Outcome::Save,
            KeyCode::Enter if ctrl => return Outcome::Save,
            KeyCode::Tab | KeyCode::BackTab if self.issue => {}
            KeyCode::Tab | KeyCode::BackTab => {
                self.field = match self.field {
                    Field::Verdict => Field::Note,
                    Field::Note => Field::Verdict,
                };
            }
            _ => match self.field {
                Field::Verdict => match key.code {
                    KeyCode::Left | KeyCode::Char('h') => self.cycle(CHOICES.len() - 1),
                    KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => self.cycle(1),
                    KeyCode::Enter | KeyCode::Down => self.field = Field::Note,
                    _ => {}
                },
                Field::Note => self.note.key(key),
            },
        }
        Outcome::Continue
    }

    pub fn click(&mut self, hit: Hit) -> Outcome {
        match hit {
            Hit::Verdict(choice) => {
                self.verdict = choice;
                self.field = Field::Verdict;
            }
            Hit::Note => self.field = Field::Note,
            Hit::Save => return Outcome::Save,
            Hit::Drop => return Outcome::Drop,
        }
        Outcome::Continue
    }

    pub fn paste(&mut self, text: &str) {
        self.field = Field::Note;
        self.note
            .insert_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
    }

    fn cycle(&mut self, by: usize) {
        let at = CHOICES.iter().position(|c| *c == self.verdict).unwrap_or(0);
        self.verdict = CHOICES[(at + by) % CHOICES.len()];
    }

    /// Draws the popup in the middle of `area` and returns what clicks on it do. `title`
    /// is the issue's, shown above an issue's note, and `about` says what a note written
    /// now reads.
    pub fn render(
        &self,
        frame: &mut Frame,
        area: Rect,
        p: &Palette,
        title: &str,
        about: Vec<Span<'static>>,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let height = if self.issue { 13 } else { 16 };
        let at = centered(
            area,
            68.min(area.width.saturating_sub(4)),
            height.min(area.height),
        );
        frame.render_widget(Clear, at);
        let heading = if self.issue {
            format!(" Note on issue #{} ", self.number)
        } else {
            format!(" Note on #{} ", self.number)
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(p.lavender))
            .title(Line::styled(heading, Style::new().fg(p.text).bold()))
            .title_top(Line::styled(" esc ", p.overlay1).right_aligned())
            .style(Style::new().bg(p.base));
        let inner = block.inner(at).inner(Margin::new(1, 0));
        frame.render_widget(block, at);
        let [_, question, choices, _, note, basis, _, actions] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(u16::from(!self.issue)),
            Constraint::Length(u16::from(!self.issue)),
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);

        let placeholder = if self.issue {
            let title = truncate(title, question.width as usize);
            frame.render_widget(Line::styled(title, p.subtext1), question);
            "What to remember about it, in a sentence or two"
        } else {
            frame.render_widget(
                Line::styled("What is still outstanding?", p.subtext1),
                question,
            );
            "What you found, in a sentence or two"
        };
        let on_verdict = self.field == Field::Verdict && !self.issue;
        if on_verdict {
            let row = Rect {
                x: at.x + 1,
                width: at.width.saturating_sub(2),
                ..choices
            };
            frame.render_widget(Block::new().style(Style::new().bg(p.surface0)), row);
        }
        let mut x = choices.x;
        for choice in CHOICES.iter().copied().filter(|_| !self.issue) {
            let chosen = self.verdict == choice;
            let mark = if chosen { "(•) " } else { "( ) " };
            let text = format!("{mark}{}", label(choice));
            let width = text::width(&text) as u16;
            if x + width > choices.right() {
                break;
            }
            let style = if chosen {
                let color = choice.map_or(p.subtext0, |v| p.verdict(v));
                Style::new().fg(color).bold()
            } else {
                Style::new().fg(p.overlay1)
            };
            let cell = Rect {
                x,
                width,
                ..choices
            };
            frame.render_widget(Line::styled(text, style), cell);
            hits.push((cell, Hit::Verdict(choice)));
            x += width + 3;
        }

        let on_note = self.field == Field::Note;
        let note_block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(if on_note { p.lavender } else { p.surface1 }))
            .title(Line::styled(
                " Note ",
                Style::new().fg(if on_note { p.lavender } else { p.subtext1 }),
            ));
        let text_area = note_block.inner(note).inner(Margin::new(1, 0));
        frame.render_widget(note_block, note);
        hits.push((note, Hit::Note));
        let content = self.note.text();
        if content.is_empty() {
            frame.render_widget(
                Line::styled(placeholder, Style::new().fg(p.overlay0).italic()),
                text_area,
            );
            if on_note {
                frame.set_cursor_position((text_area.x, text_area.y));
            }
        } else {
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
            if on_note {
                let x = (text_area.x + column as u16).min(text_area.right());
                frame.set_cursor_position((x, text_area.y + (line - first) as u16));
            }
        }

        frame.render_widget(Line::from(text::fit(about, basis.width as usize)), basis);

        let keys: &[(&str, &str, Option<Hit>)] = if self.issue {
            &[
                ("ctrl+s", "save", Some(Hit::Save)),
                ("esc", "drop", Some(Hit::Drop)),
            ]
        } else {
            &[
                ("tab", "switch", None),
                ("ctrl+s", "save", Some(Hit::Save)),
                ("esc", "drop", Some(Hit::Drop)),
            ]
        };
        let width: u16 = keys
            .iter()
            .map(|(k, l, _)| (k.len() + 1 + l.len() + 3) as u16)
            .sum::<u16>()
            - 3;
        let mut x = actions.right().saturating_sub(width);
        for &(key, name, hit) in keys {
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
            if let Some(hit) = hit {
                hits.push((cell, hit));
            }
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
    fn the_verdict_cycles_both_ways_and_escape_drops() {
        let mut editor = Editor::new(1, "basis".to_owned(), None, String::new());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        editor.key(key(KeyCode::Right));
        assert_eq!(editor.verdict, Some(Verdict::Nothing));
        editor.key(key(KeyCode::Left));
        editor.key(key(KeyCode::Left));
        assert_eq!(editor.verdict, Some(Verdict::Blocking));
        assert_eq!(editor.key(key(KeyCode::Esc)), Outcome::Drop);
        let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(editor.key(save), Outcome::Save);
    }
}
