//! Walking pulldown-cmark's events and laying out the rows they make.

use std::collections::HashMap;

use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options as Extensions, Parser, Tag, TagEnd,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::html::{self, Html, Token};
use crate::table::{self, Table};
use crate::wrap::{self, Row};
use crate::{Heading, Item, Options, Outline, Picture, Source, Task, Theme, code, refs};

pub(crate) fn render(markdown: &str, options: &Options) -> (Vec<Item>, Outline) {
    // GitHub's extensions. Math is left out on purpose, so a dollar sign stays one.
    let extensions = Extensions::ENABLE_TABLES
        | Extensions::ENABLE_STRIKETHROUGH
        | Extensions::ENABLE_TASKLISTS
        | Extensions::ENABLE_FOOTNOTES
        | Extensions::ENABLE_GFM;
    let mut writer = Writer::new(options);
    // Where each line starts, to say which line a heading is written on.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(markdown.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    for (event, range) in Parser::new_ext(markdown, extensions).into_offset_iter() {
        writer.line = starts.partition_point(|&start| start <= range.start);
        writer.event(event);
    }
    writer.finish()
}

pub(crate) fn render_code(text: &str, language: &str, options: &Options) -> Vec<Item> {
    let mut writer = Writer::new(options);
    writer.code_rows(language, text);
    writer.finish().0
}

/// The titles of GitHub's five alerts, in [`Theme::alerts`] order. The signs are one
/// column wide, so rows keep their width in every terminal.
const ALERTS: [&str; 5] = ["ⓘ Note", "✦ Tip", "✱ Important", "⚠ Warning", "⊘ Caution"];

/// Bullets for each depth of nested list.
const BULLETS: [&str; 3] = ["•", "◦", "▪"];

/// Emphasis that is open at the current point of the text.
#[derive(Clone, Copy, Default)]
struct Marks {
    bold: u16,
    italic: u16,
    strike: u16,
    link: u16,
    code: u16,
}

/// A piece of the paragraph being built.
enum Piece {
    Span(Span<'static>),
    Break,
}

/// A block that puts something before each of its rows.
enum Container {
    /// A quote's bar, in this style.
    Quote(Style),
    /// A list item's marker on its first row, and as many spaces on the rest.
    Item {
        marker: Row,
        width: usize,
        used: bool,
        /// For a task-list item, whether its box is ticked, so the outline can say which
        /// row the box is drawn on.
        task: Option<bool>,
    },
}

struct List {
    /// The next number, for an ordered list.
    next: Option<u64>,
    /// A loose list has a blank row between its items.
    loose: bool,
}

struct CodeBlock {
    language: String,
    text: String,
}

#[derive(Default)]
struct Footnotes {
    /// Numbers in the order the references first appear, as GitHub numbers them.
    numbers: HashMap<String, usize>,
    /// Each definition's rows and outline. GitHub shows them all at the end.
    written: Vec<(usize, Vec<Item>, Outline)>,
    /// The rows, outline and gap from outside the definition being written.
    outside: Option<(usize, Vec<Item>, Outline, bool)>,
}

struct Writer<'a> {
    theme: &'a Theme,
    width: usize,
    /// True when a bare `#123` is a reference, which needs the repository.
    issues: bool,
    out: Vec<Item>,
    /// Where the headings and tasks are in `out`.
    outline: Outline,
    /// The heading being read: the text its rows show so far, the item it starts on once
    /// it has one, and the line it is written on.
    heading: Option<(String, Option<usize>, usize)>,
    /// The line of the Markdown the event being taken starts on, from 1.
    line: usize,
    containers: Vec<Container>,
    lists: Vec<List>,
    /// The paragraph, heading or cell being built.
    pieces: Vec<Piece>,
    /// Text not yet split into its plain and linked parts. pulldown-cmark can hand one
    /// run of text over in several pieces, so they are joined first.
    text: String,
    marks: Marks,
    /// Emphasis from inline HTML, which is closed at the end of each block in case a tag
    /// never is.
    html_marks: Marks,
    /// The base style of each open block: a heading's colour, a quote's quieter text.
    styles: Vec<Style>,
    /// A blank row is owed before the next row.
    gap: bool,
    code: Option<CodeBlock>,
    /// The URL and alt text of the image being read.
    image: Option<(String, String)>,
    table: Option<(Table, Vec<Row>)>,
    html: Html,
    /// How many items there were when the HTML block started.
    html_start: usize,
    footnotes: Footnotes,
}

impl<'a> Writer<'a> {
    fn new(options: &Options<'a>) -> Self {
        Self {
            theme: options.theme,
            width: usize::from(options.width).max(1),
            issues: options.repo.is_some(),
            out: Vec::new(),
            outline: Outline::default(),
            heading: None,
            line: 1,
            containers: Vec::new(),
            lists: Vec::new(),
            pieces: Vec::new(),
            text: String::new(),
            marks: Marks::default(),
            html_marks: Marks::default(),
            styles: Vec::new(),
            gap: false,
            code: None,
            image: None,
            table: None,
            html: Html::default(),
            html_start: 0,
            footnotes: Footnotes::default(),
        }
    }

    fn event(&mut self, event: Event) {
        if let Some(code) = &mut self.code {
            match event {
                Event::Text(text) => code.text.push_str(&text),
                Event::End(TagEnd::CodeBlock) => self.end_code_block(),
                _ => {}
            }
            return;
        }
        if let Some((url, alt)) = &mut self.image {
            match event {
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::End(TagEnd::Image) => {
                    let (url, alt) = (std::mem::take(url), std::mem::take(alt));
                    self.image = None;
                    self.picture(Picture {
                        source: Source::Image(url),
                        alt,
                        width: None,
                    });
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Text(text) => self.text.push_str(&text),
            Event::SoftBreak => self.text.push(' '),
            event => {
                self.flush_text();
                match event {
                    Event::Start(tag) => self.start(tag),
                    Event::End(tag) => self.end(tag),
                    Event::Code(code) => {
                        let style = self.code_style(self.style());
                        self.pieces
                            .push(Piece::Span(Span::styled(code.into_string(), style)));
                    }
                    Event::Html(raw) | Event::InlineHtml(raw) => self.raw_html(&raw),
                    Event::HardBreak => self.pieces.push(Piece::Break),
                    Event::Rule => {
                        self.flush_pieces();
                        self.rule();
                        self.gap = true;
                    }
                    Event::TaskListMarker(done) => self.task(done),
                    Event::FootnoteReference(label) => {
                        let number = self.footnote(&label);
                        let style = self.style().fg(self.theme.link);
                        self.pieces
                            .push(Piece::Span(Span::styled(format!("[{number}]"), style)));
                    }
                    Event::InlineMath(text) | Event::DisplayMath(text) => {
                        self.text.push_str(&text);
                    }
                    _ => {}
                }
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                self.flush_pieces();
                if matches!(self.containers.last(), Some(Container::Item { .. }))
                    && let Some(list) = self.lists.last_mut()
                {
                    list.loose = true;
                }
            }
            Tag::Heading { level, .. } => {
                self.flush_pieces();
                let style = Style::new()
                    .fg(self.theme.headings[level as usize - 1])
                    .add_modifier(Modifier::BOLD);
                self.styles.push(style);
                self.heading = Some((String::new(), None, self.line));
            }
            Tag::BlockQuote(kind) => {
                self.flush_pieces();
                self.settle_gap();
                let alert = kind.map(alert_index);
                let bar = Style::new().fg(match alert {
                    Some(index) => self.theme.alerts[index],
                    None => self.theme.rule,
                });
                self.containers.push(Container::Quote(bar));
                let text = if alert.is_some() {
                    self.theme.text
                } else {
                    self.theme.muted
                };
                self.styles.push(Style::new().fg(text));
                if let Some(index) = alert {
                    let title = bar.add_modifier(Modifier::BOLD);
                    self.row(vec![Span::styled(ALERTS[index], title)]);
                }
            }
            Tag::CodeBlock(kind) => {
                self.flush_pieces();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info.into_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some(CodeBlock {
                    language,
                    text: String::new(),
                });
            }
            Tag::HtmlBlock => {
                self.flush_pieces();
                self.html_start = self.out.len();
            }
            Tag::List(first) => {
                self.flush_pieces();
                self.settle_gap();
                self.lists.push(List {
                    next: first,
                    loose: false,
                });
            }
            Tag::Item => {
                self.flush_pieces();
                if self.lists.last().is_some_and(|list| !list.loose) {
                    self.gap = false;
                }
                let depth = self.lists.len().saturating_sub(1);
                let (text, style) = match self.lists.last_mut().and_then(|l| l.next.as_mut()) {
                    Some(number) => {
                        let text = format!("{number}. ");
                        *number += 1;
                        (text, Style::new().fg(self.theme.muted))
                    }
                    None => (
                        format!("{} ", BULLETS[depth % BULLETS.len()]),
                        Style::new().fg(self.theme.faint),
                    ),
                };
                self.containers.push(Container::Item {
                    width: unicode_width::UnicodeWidthStr::width(text.as_str()),
                    marker: vec![Span::styled(text, style)],
                    used: false,
                    task: None,
                });
            }
            Tag::FootnoteDefinition(label) => {
                self.flush_pieces();
                let number = self.footnote(&label);
                let outside = std::mem::take(&mut self.out);
                let outline = std::mem::take(&mut self.outline);
                self.footnotes.outside = Some((number, outside, outline, self.gap));
                self.gap = false;
                let marker = format!("[{number}]: ");
                let muted = Style::new().fg(self.theme.muted);
                self.containers.push(Container::Item {
                    width: marker.len(),
                    marker: vec![Span::styled(marker, muted)],
                    used: false,
                    task: None,
                });
                self.styles.push(muted);
            }
            Tag::Table(alignments) => {
                self.flush_pieces();
                let table = Table {
                    alignments,
                    rows: Vec::new(),
                };
                self.table = Some((table, Vec::new()));
            }
            Tag::Emphasis => self.marks.italic += 1,
            Tag::Strong => self.marks.bold += 1,
            Tag::Strikethrough => self.marks.strike += 1,
            Tag::Link { .. } => self.marks.link += 1,
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.into_string(), String::new()))
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.end_block(),
            TagEnd::Heading(level) => {
                self.flush_pieces();
                if let Some((text, Some(item), line)) = self.heading.take() {
                    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !text.is_empty() {
                        let heading = Heading {
                            level: level as u8,
                            text,
                            item,
                            line,
                        };
                        self.outline.headings.push(heading);
                    }
                }
                if level <= HeadingLevel::H2 {
                    self.rule();
                }
                self.styles.pop();
                self.end_block();
            }
            TagEnd::BlockQuote(_) => {
                self.flush_pieces();
                self.containers.pop();
                self.styles.pop();
                self.gap = true;
            }
            TagEnd::HtmlBlock => {
                self.flush_pieces();
                self.html_marks = Marks::default();
                if self.out.len() > self.html_start {
                    self.gap = true;
                }
            }
            TagEnd::List(_) => {
                self.flush_pieces();
                self.lists.pop();
                self.gap = true;
            }
            TagEnd::Item => {
                self.flush_pieces();
                if matches!(
                    self.containers.last(),
                    Some(Container::Item { used: false, .. })
                ) {
                    self.row(Vec::new());
                }
                self.containers.pop();
                self.html_marks = Marks::default();
            }
            TagEnd::FootnoteDefinition => {
                self.flush_pieces();
                self.containers.pop();
                self.styles.pop();
                if let Some((number, outside, outline, gap)) = self.footnotes.outside.take() {
                    let written = std::mem::replace(&mut self.out, outside);
                    let outline = std::mem::replace(&mut self.outline, outline);
                    self.footnotes.written.push((number, written, outline));
                    self.gap = gap;
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some((table, row)) = &mut self.table {
                    table.rows.push(std::mem::take(row));
                }
            }
            TagEnd::TableCell => {
                let cell = self.take_cell();
                if let Some((_, row)) = &mut self.table {
                    row.push(cell);
                }
                self.html_marks = Marks::default();
            }
            TagEnd::Table => {
                if let Some((table, _)) = self.table.take() {
                    let rule = Style::new().fg(self.theme.rule);
                    for row in table::lay_out(&table, self.room(), rule) {
                        self.row(row);
                    }
                }
                self.gap = true;
            }
            TagEnd::Emphasis => self.marks.italic = self.marks.italic.saturating_sub(1),
            TagEnd::Strong => self.marks.bold = self.marks.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.marks.strike = self.marks.strike.saturating_sub(1),
            TagEnd::Link => self.marks.link = self.marks.link.saturating_sub(1),
            _ => {}
        }
    }

    fn end_block(&mut self) {
        self.flush_pieces();
        self.html_marks = Marks::default();
        self.gap = true;
    }

    fn end_code_block(&mut self) {
        let Some(CodeBlock { language, text }) = self.code.take() else {
            return;
        };
        let name = language
            .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == '{')
            .next()
            .unwrap_or("");
        if name == "mermaid" {
            self.picture(Picture {
                source: Source::Mermaid(text),
                alt: "Mermaid diagram".to_owned(),
                width: None,
            });
        } else {
            self.code_rows(name, &text);
        }
        self.gap = true;
    }

    /// The rows of a code block: on the code background, a row above with the language
    /// at its right end, the code a column in from each side, and a row below.
    fn code_rows(&mut self, language: &str, text: &str) {
        let room = self.room();
        let back = Style::new().bg(self.theme.code_background);
        let label = unicode_width::UnicodeWidthStr::width(language);
        let top = if !language.is_empty() && label + 2 <= room {
            vec![
                Span::styled(" ".repeat(room - label - 1), back),
                Span::styled(language.to_owned(), back.fg(self.theme.faint)),
                Span::styled(" ", back),
            ]
        } else {
            vec![Span::styled(" ".repeat(room), back)]
        };
        self.row(top);
        let inner = room.saturating_sub(2).max(1);
        for line in code::highlight(text, language, self.theme) {
            let line: Row = line
                .into_iter()
                .map(|span| span.patch_style(back))
                .collect();
            let mut parts = wrap::columns(&line, inner);
            if parts.is_empty() {
                parts.push(Vec::new());
            }
            for part in parts {
                let mut row = vec![Span::styled(" ", back)];
                row.extend(part);
                self.row(wrap::pad(row, room, back));
            }
        }
        self.row(vec![Span::styled(" ".repeat(room), back)]);
    }

    /// Writes a picture as an item of its own. Inside a table there is no room for one,
    /// so the alt text stands in.
    fn picture(&mut self, picture: Picture) {
        if self.table.is_some() {
            let style = Style::new().fg(self.theme.muted);
            self.pieces.push(Piece::Span(Span::styled(
                format!("[{}]", picture.alt),
                style,
            )));
            return;
        }
        self.flush_text();
        self.flush_pieces();
        // A list item that starts with a picture still shows its marker first.
        if matches!(
            self.containers.last(),
            Some(Container::Item { used: false, .. })
        ) {
            self.row(Vec::new());
        }
        self.settle_gap();
        self.put(Item::Picture(picture));
    }

    fn task(&mut self, done: bool) {
        let (text, colour) = if done {
            ("[x]", self.theme.done)
        } else {
            ("[ ]", self.theme.faint)
        };
        if let Some(Container::Item {
            marker,
            width,
            used: false,
            task,
        }) = self.containers.last_mut()
        {
            *marker = vec![Span::styled(text, Style::new().fg(colour)), Span::raw(" ")];
            *width = 4;
            *task = Some(done);
        }
    }

    fn footnote(&mut self, label: &str) -> usize {
        let next = self.footnotes.numbers.len() + 1;
        *self
            .footnotes
            .numbers
            .entry(label.to_owned())
            .or_insert(next)
    }

    fn rule(&mut self) {
        let line = "─".repeat(self.room());
        self.row(vec![Span::styled(line, Style::new().fg(self.theme.rule))]);
    }

    fn raw_html(&mut self, raw: &str) {
        for token in self.html.tokens(raw) {
            match token {
                Token::Text(text) => self.text.push_str(&text.replace(['\n', '\r', '\t'], " ")),
                Token::Open { name, attributes } => {
                    self.flush_text();
                    self.open_tag(&name, &attributes);
                }
                Token::Close(name) => {
                    self.flush_text();
                    self.close_tag(&name);
                }
            }
        }
    }

    fn open_tag(&mut self, name: &str, attributes: &str) {
        let marks = &mut self.html_marks;
        match name {
            "br" => self.pieces.push(Piece::Break),
            "img" => {
                if let Some(src) = html::attribute(attributes, "src") {
                    let width = html::attribute(attributes, "width")
                        .and_then(|w| w.trim().trim_end_matches("px").parse().ok());
                    self.picture(Picture {
                        source: Source::Image(src),
                        alt: html::attribute(attributes, "alt").unwrap_or_default(),
                        width,
                    });
                }
            }
            "b" | "strong" => marks.bold += 1,
            "i" | "em" => marks.italic += 1,
            "s" | "del" | "strike" => marks.strike += 1,
            "code" | "kbd" | "tt" | "samp" => marks.code += 1,
            "a" => marks.link += 1,
            "summary" => {
                self.flush_pieces();
                self.html_marks.bold += 1;
                self.text.push_str("▸ ");
            }
            "hr" => {
                self.flush_pieces();
                self.rule();
                self.gap = true;
            }
            "td" | "th" => self.text.push(' '),
            name if is_block(name) => {
                self.flush_pieces();
                self.gap = true;
            }
            "li" | "tr" => self.flush_pieces(),
            _ => {}
        }
    }

    fn close_tag(&mut self, name: &str) {
        let marks = &mut self.html_marks;
        match name {
            "b" | "strong" => marks.bold = marks.bold.saturating_sub(1),
            "i" | "em" => marks.italic = marks.italic.saturating_sub(1),
            "s" | "del" | "strike" => marks.strike = marks.strike.saturating_sub(1),
            "code" | "kbd" | "tt" | "samp" => marks.code = marks.code.saturating_sub(1),
            "a" => marks.link = marks.link.saturating_sub(1),
            "summary" => {
                marks.bold = marks.bold.saturating_sub(1);
                self.flush_pieces();
                self.gap = true;
            }
            name if is_block(name) => {
                self.flush_pieces();
                self.gap = true;
            }
            "li" | "tr" => self.flush_pieces(),
            _ => {}
        }
    }

    /// The style for text at this point: the block's base, then any open emphasis.
    fn style(&self) -> Style {
        let mut style = self
            .styles
            .last()
            .copied()
            .unwrap_or_else(|| Style::new().fg(self.theme.text));
        let (a, b) = (self.marks, self.html_marks);
        if a.bold + b.bold > 0 {
            style = style.add_modifier(Modifier::BOLD);
        }
        if a.italic + b.italic > 0 {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if a.strike + b.strike > 0 {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        if b.code > 0 {
            style = self.code_style(style);
        }
        if a.link + b.link > 0 {
            style = style.fg(self.theme.link).add_modifier(Modifier::UNDERLINED);
        }
        style
    }

    fn code_style(&self, style: Style) -> Style {
        style.fg(self.theme.code).bg(self.theme.code_background)
    }

    /// Moves the text read so far into the pieces, with what GitHub would link in the
    /// link colour. Text that is already a link or code is left whole.
    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let style = self.style();
        let whole = self.marks.link + self.html_marks.link + self.html_marks.code > 0;
        if whole {
            self.pieces.push(Piece::Span(Span::styled(text, style)));
            return;
        }
        let link = style.fg(self.theme.link);
        for span in refs::spans(&text, style, link, self.issues) {
            self.pieces.push(Piece::Span(span));
        }
    }

    /// Writes the paragraph built so far as wrapped rows. Inside a table the pieces wait
    /// for the end of their cell instead.
    fn flush_pieces(&mut self) {
        if self.table.is_some() || self.pieces.is_empty() {
            return;
        }
        let pieces = std::mem::take(&mut self.pieces);
        let visible = pieces.iter().any(|piece| match piece {
            Piece::Span(span) => !span.content.trim().is_empty(),
            Piece::Break => false,
        });
        if !visible {
            return;
        }
        if let Some((text, _, _)) = &mut self.heading {
            for piece in &pieces {
                match piece {
                    Piece::Span(span) => text.push_str(&span.content),
                    Piece::Break => text.push(' '),
                }
            }
        }
        let mut runs = vec![Vec::new()];
        for piece in pieces {
            match piece {
                Piece::Span(span) => runs.last_mut().expect("never empty").push(span),
                Piece::Break => runs.push(Vec::new()),
            }
        }
        if runs.len() > 1 && runs.last().is_some_and(Vec::is_empty) {
            runs.pop();
        }
        let room = self.room();
        for run in runs {
            let rows = wrap::words(&run, room);
            if rows.is_empty() {
                self.row(Vec::new());
            }
            for row in rows {
                self.row(row);
            }
        }
    }

    /// The text of a table cell, all on one line.
    fn take_cell(&mut self) -> Row {
        let cell = std::mem::take(&mut self.pieces)
            .into_iter()
            .map(|piece| match piece {
                Piece::Span(span) => span,
                Piece::Break => Span::raw(" "),
            })
            .collect();
        wrap::join(cell)
    }

    /// The columns left for text inside the open quotes and list items.
    fn room(&self) -> usize {
        let used: usize = self
            .containers
            .iter()
            .map(|container| match container {
                Container::Quote(_) => 2,
                Container::Item { width, .. } => *width,
            })
            .sum();
        self.width.saturating_sub(used).max(1)
    }

    /// Writes one row with the open quotes' bars and list markers in front.
    fn row(&mut self, spans: Row) {
        self.settle_gap();
        let mut row = Vec::new();
        for container in &mut self.containers {
            match container {
                Container::Quote(style) => row.push(Span::styled("▎ ", *style)),
                Container::Item {
                    marker,
                    width,
                    used,
                    task,
                } => {
                    if *used {
                        row.push(Span::raw(" ".repeat(*width)));
                    } else {
                        row.extend(marker.iter().cloned());
                        *used = true;
                        if let Some(done) = *task {
                            let item = self.out.len();
                            self.outline.tasks.push(Task { item, done });
                        }
                    }
                }
            }
        }
        row.extend(spans);
        self.put(Item::Line(Line::from(wrap::join(row))));
    }

    /// Adds a row or a picture, which starts the heading being read if nothing has.
    fn put(&mut self, item: Item) {
        if let Some((_, start, _)) = &mut self.heading {
            start.get_or_insert(self.out.len());
        }
        self.out.push(item);
    }

    /// Writes the blank row that is owed, if any. It keeps the bars of open quotes, so a
    /// quote does not break in two.
    fn settle_gap(&mut self) {
        if !std::mem::take(&mut self.gap) || self.out.is_empty() {
            return;
        }
        let mut row: Row = Vec::new();
        for container in &self.containers {
            match container {
                Container::Quote(style) => row.push(Span::styled("▎ ", *style)),
                Container::Item { width, .. } => row.push(Span::raw(" ".repeat(*width))),
            }
        }
        while row
            .last()
            .is_some_and(|span| span.content.trim().is_empty())
        {
            row.pop();
        }
        if let Some(last) = row.last_mut() {
            last.content = last.content.trim_end().to_owned().into();
        }
        self.out.push(Item::Line(Line::from(row)));
    }

    fn finish(mut self) -> (Vec<Item>, Outline) {
        self.flush_text();
        self.flush_pieces();
        let mut written = std::mem::take(&mut self.footnotes.written);
        written.sort_by_key(|(number, ..)| *number);
        if !written.is_empty() {
            self.gap = true;
            self.settle_gap();
        }
        for (_, items, mut outline) in written {
            let start = self.out.len();
            outline.headings.iter_mut().for_each(|h| h.item += start);
            outline.tasks.iter_mut().for_each(|t| t.item += start);
            self.outline.headings.extend(outline.headings);
            self.outline.tasks.extend(outline.tasks);
            self.out.extend(items);
        }
        while let Some(Item::Line(line)) = self.out.last() {
            if line.width() > 0 {
                break;
            }
            self.out.pop();
        }
        (self.out, self.outline)
    }
}

fn alert_index(kind: BlockQuoteKind) -> usize {
    match kind {
        BlockQuoteKind::Note => 0,
        BlockQuoteKind::Tip => 1,
        BlockQuoteKind::Important => 2,
        BlockQuoteKind::Warning => 3,
        BlockQuoteKind::Caution => 4,
    }
}

/// HTML tags that start and end a block of their own.
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "details"
            | "p"
            | "div"
            | "center"
            | "table"
            | "blockquote"
            | "pre"
            | "ul"
            | "ol"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}
