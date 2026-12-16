//! GitHub-flavoured Markdown drawn with ratatui, with pictures and Mermaid diagrams.
//!
//! [`render`] turns Markdown into rows already wrapped to a width, with pictures left as
//! places to fill. A [`Page`] holds those rows, takes the pictures once the caller has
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

/// `markdown` as rows no wider than `options.width`, with pictures in their places.
pub fn render(markdown: &str, options: &Options) -> Vec<Item> {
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
