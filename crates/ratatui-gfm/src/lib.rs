//! GitHub-flavoured Markdown drawn with ratatui, with pictures and Mermaid diagrams.
//!
//! [`render`] turns Markdown into rows already wrapped to a width, with pictures left as
//! places to fill, and [`render_outlined`] also says which of them hold the headings and
//! task-list items, for a table of contents. A [`Page`] holds those rows, takes the pictures once the caller has
//! fetched or drawn them, and draws any window of rows, pictures included. Fetching is
//! left to the caller, so this crate never touches the network.

mod code;
mod html;
mod markdown;
#[cfg(feature = "mermaid")]
pub mod mermaid;
mod page;
mod refs;
mod table;
mod theme;
mod wrap;

pub use code::highlight;
pub use image::DynamicImage;
pub use page::Page;
pub use ratatui_image::picker::{Picker, ProtocolType};
pub use theme::Theme;

use ratatui::text::Line;

/// What [`render`] needs besides the Markdown.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    /// The columns each row may take.
    pub width: u16,
    pub theme: &'a Theme,
    /// The repository as `owner/name`. With it, a bare `#123` is shown as a reference.
    pub repo: Option<&'a str>,
}

/// One row of text, or a picture that takes as many rows as it needs.
#[derive(Clone, Debug)]
pub enum Item {
    Line(Line<'static>),
    Picture(Picture),
}

/// A picture in the document: an image to fetch, or a Mermaid diagram to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub source: Source,
    pub alt: String,
    /// The width an HTML `<img width="…">` asks for, in CSS pixels.
    pub width: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The URL as the Markdown wrote it.
    Image(String),
    /// The diagram's source, without the fence.
    Mermaid(String),
}

/// What a document holds, for a table of contents: its headings and its task-list items,
/// each in the order it is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    pub headings: Vec<Heading>,
    pub tasks: Vec<Task>,
}

/// A heading of the document, from `#` or from a line of `=` or `-` under its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// From 1 for `#` to 6 for `######`.
    pub level: u8,
    /// The text the reader sees, without its markup: a link shows its label.
    pub text: String,
    /// The item the heading starts on, among those [`render_outlined`] gives.
    pub item: usize,
    /// The line of the Markdown it is written on, from 1.
    pub line: usize,
}

/// A task-list item, such as `- [x] Pin the temperature`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Task {
    /// The item its box is on, among those [`render_outlined`] gives.
    pub item: usize,
    /// Whether the box is ticked.
    pub done: bool,
}

/// `markdown` as rows no wider than `options.width`, with pictures in their places.
pub fn render(markdown: &str, options: &Options) -> Vec<Item> {
    render_outlined(markdown, options).0
}

/// The rows [`render`] gives, and the [`Outline`] that says where among them the
/// headings and task-list items are.
pub fn render_outlined(markdown: &str, options: &Options) -> (Vec<Item>, Outline) {
    markdown::render(markdown, options)
}

/// `text` as one code block coloured as `language`, as a fence with that info string
/// shows it: a language, such as `rust`, or a file's extension, such as `rs` or `patch`.
pub fn code(text: &str, language: &str, options: &Options) -> Vec<Item> {
    markdown::render_code(text, language, options)
}

/// A PNG, JPEG, GIF (its first frame) or WebP file as an image.
pub fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    image::load_from_memory(bytes).map_err(|error| error.to_string())
}
