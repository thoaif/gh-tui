//! Rows ready to scroll, with pictures drawn in their places.

use image::imageops::FilterType;
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use ratatui_image::sliced::{SignedPosition, SlicedImage, SlicedProtocol};

use crate::{DynamicImage, Item, Picker, Picture, Source, Theme};

/// Rows ready to draw and scroll, with pictures between the text. A picture takes one row
/// until the caller hands it over with [`Page::show_image`] or [`Page::show_lines`].
pub struct Page {
    entries: Vec<Entry>,
    pictures: Vec<Slot>,
    width: u16,
    muted: Style,
}

enum Entry {
    Line(Line<'static>),
    /// The place of a picture among the pictures.
    Picture(usize),
}

struct Slot {
    picture: Picture,
    state: State,
}

enum State {
    Waiting,
    Image { protocol: SlicedProtocol, rows: u16 },
    Lines(Vec<Line<'static>>),
    Failed(String),
}

/// A row of text is taken as this many CSS pixels tall. GitHub lays pictures out in CSS
/// pixels, so with this a picture keeps about the size it has beside text on GitHub.
const CSS_PIXELS_PER_ROW: f64 = 20.0;

impl Page {
    /// A page `width` columns wide holding `items`, which may mix rows from
    /// [`crate::render`] with rows of the caller's own.
    pub fn new(items: Vec<Item>, width: u16, theme: &Theme) -> Self {
        let mut entries = Vec::with_capacity(items.len());
        let mut pictures = Vec::new();
        for item in items {
            match item {
                Item::Line(line) => entries.push(Entry::Line(line)),
                Item::Picture(picture) => {
                    entries.push(Entry::Picture(pictures.len()));
                    pictures.push(Slot {
                        picture,
                        state: State::Waiting,
                    });
                }
            }
        }
        Self {
            entries,
            pictures,
            width,
            muted: Style::new().fg(theme.muted),
        }
    }

    /// Each picture with its place among the pictures, which the `show_` calls take.
    pub fn pictures(&self) -> Vec<(usize, &Picture)> {
        self.pictures
            .iter()
            .enumerate()
            .map(|(index, slot)| (index, &slot.picture))
            .collect()
    }

    /// Shows picture `index` as `image`, made smaller to fit the page and any width the
    /// HTML asked for, but never larger than it is.
    pub fn show_image(&mut self, index: usize, image: DynamicImage, picker: &Picker) {
        let width = self.width;
        let Some(slot) = self.pictures.get_mut(index) else {
            return;
        };
        slot.state = match fit(&slot.picture, image, picker, width) {
            Ok((protocol, rows)) => State::Image { protocol, rows },
            Err(why) => State::Failed(why),
        };
    }

    /// Shows picture `index` as rows of text, such as a Mermaid diagram drawn in text for
    /// a terminal without pictures.
    pub fn show_lines(&mut self, index: usize, lines: Vec<Line<'static>>) {
        if let Some(slot) = self.pictures.get_mut(index) {
            slot.state = State::Lines(lines);
        }
    }

    /// Shows that picture `index` could not be had, and why.
    pub fn show_failure(&mut self, index: usize, why: &str) {
        if let Some(slot) = self.pictures.get_mut(index) {
            slot.state = State::Failed(why.to_owned());
        }
    }

    /// The rows the whole page takes.
    pub fn height(&self) -> usize {
        self.entries.iter().map(|entry| self.rows(entry)).sum()
    }

    /// The row that `item`, an index into the items [`Page::new`] took, starts on, with
    /// each picture as tall as it is now. Past the last item, it is [`Page::height`].
    pub fn row_of(&self, item: usize) -> usize {
        let before = self.entries.iter().take(item);
        before.map(|entry| self.rows(entry)).sum()
    }

    /// The start row of each item in order, accounting for the current picture heights.
    pub fn item_rows(&self) -> impl Iterator<Item = usize> {
        self.entries.iter().scan(0, |row, entry| {
            let start = *row;
            *row += self.rows(entry);
            Some(start)
        })
    }

    /// The rows of text that hold `needle`, ignoring case, in order. Rows a picture takes
    /// are not searched.
    pub fn find(&self, needle: &str) -> Vec<usize> {
        let needle = needle.to_lowercase();
        let mut found = Vec::new();
        let mut row = 0;
        for entry in &self.entries {
            if let Entry::Line(line) = entry {
                let text: String = line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect();
                if !needle.is_empty() && text.to_lowercase().contains(&needle) {
                    found.push(row);
                }
            }
            row += self.rows(entry);
        }
        found
    }

    /// Draws the page into `area`, starting at row `top`. A picture partly above `top` is
    /// drawn from the row that shows.
    pub fn render(&self, area: Rect, buf: &mut Buffer, top: usize) {
        let bottom = top + usize::from(area.height);
        let mut y = 0;
        for entry in &self.entries {
            if y >= bottom {
                break;
            }
            let rows = self.rows(entry);
            if y + rows > top {
                self.render_entry(entry, area, buf, y, top);
            }
            y += rows;
        }
    }

    fn render_entry(&self, entry: &Entry, area: Rect, buf: &mut Buffer, y: usize, top: usize) {
        let mut line_at = |row: usize, line: &Line| {
            if row >= top && row < top + usize::from(area.height) {
                let at = area.y + (row - top) as u16;
                buf.set_line(area.x, at, line, area.width);
            }
        };
        let index = match entry {
            Entry::Line(line) => return line_at(y, line),
            Entry::Picture(index) => *index,
        };
        let slot = &self.pictures[index];
        match &slot.state {
            State::Waiting => line_at(y, &self.note(&format!("◌ {}", alt(&slot.picture)))),
            State::Failed(why) => line_at(
                y,
                &self.note(&format!("[picture: {}] {why}", alt(&slot.picture))),
            ),
            State::Lines(lines) => {
                for (offset, line) in lines.iter().enumerate() {
                    line_at(y + offset, line);
                }
            }
            State::Image { protocol, .. } => {
                let offset = y as i64 - top as i64;
                let position = SignedPosition {
                    x: 0,
                    y: offset.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16,
                };
                SlicedImage::new(protocol, position).render(area, buf);
            }
        }
    }

    fn note(&self, text: &str) -> Line<'static> {
        Line::from(Span::styled(text.to_owned(), self.muted))
    }

    fn rows(&self, entry: &Entry) -> usize {
        match entry {
            Entry::Line(_) => 1,
            Entry::Picture(index) => match &self.pictures[*index].state {
                State::Waiting | State::Failed(_) => 1,
                State::Image { rows, .. } => usize::from(*rows),
                State::Lines(lines) => lines.len().max(1),
            },
        }
    }
}

fn alt(picture: &Picture) -> &str {
    if picture.alt.is_empty() {
        "picture"
    } else {
        &picture.alt
    }
}

/// `image` scaled for the terminal's font and encoded for its picture protocol, and the
/// rows it takes.
fn fit(
    picture: &Picture,
    image: DynamicImage,
    picker: &Picker,
    width: u16,
) -> Result<(SlicedProtocol, u16), String> {
    let font = picker.font_size();
    let (font_width, font_height) = (f64::from(font.width.max(1)), f64::from(font.height.max(1)));
    let (natural_width, natural_height) = (f64::from(image.width()), f64::from(image.height()));
    if natural_width < 1.0 || natural_height < 1.0 {
        return Err("the picture is empty".to_owned());
    }
    // Mermaid diagrams are drawn at twice their size, so they stay sharp when made smaller.
    let density = match picture.source {
        Source::Mermaid(_) => 2.0,
        Source::Image(_) => 1.0,
    };
    let mut css_width = natural_width / density;
    if let Some(asked) = picture.width {
        css_width = css_width.min(f64::from(asked));
    }
    let pixel_width = (css_width * font_height / CSS_PIXELS_PER_ROW)
        .min(f64::from(width) * font_width)
        .min(natural_width)
        .round()
        .max(1.0);
    let pixel_height = (pixel_width * natural_height / natural_width)
        .round()
        .max(1.0);
    let (pixel_width, pixel_height) = (pixel_width as u32, pixel_height as u32);
    let image = if (pixel_width, pixel_height) == (image.width(), image.height()) {
        image
    } else {
        image.resize_exact(pixel_width, pixel_height, FilterType::CatmullRom)
    };
    let size = Size::new(
        (f64::from(pixel_width) / font_width).ceil() as u16,
        (f64::from(pixel_height) / font_height).ceil() as u16,
    );
    let protocol = SlicedProtocol::new(picker, image, Some(size)).map_err(|e| e.to_string())?;
    let rows = protocol.size().height.max(1);
    Ok((protocol, rows))
}
