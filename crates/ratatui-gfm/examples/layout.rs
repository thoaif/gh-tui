//! Prints a Markdown file as this crate lays it out, as plain text, so the layout can be
//! checked without a terminal:
//! `cargo run -p ratatui-gfm --example layout -- FILE.md [WIDTH]`.

use ratatui_gfm::{Item, Options, Source, Theme, render};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: layout FILE.md [WIDTH]")?;
    let width = args.next().map(|w| w.parse()).transpose()?.unwrap_or(100);
    let markdown = std::fs::read_to_string(path)?;
    let theme = Theme::mocha();
    let options = Options {
        width,
        theme: &theme,
        repo: Some("acme/rocket"),
    };
    for item in render(&markdown, &options) {
        match item {
            Item::Line(line) => {
                let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                println!("{}", text.trim_end());
            }
            Item::Picture(picture) => match picture.source {
                Source::Image(url) => println!("[picture: {}] {url}", picture.alt),
                Source::Mermaid(_) => println!("[picture: {}]", picture.alt),
            },
        }
    }
    Ok(())
}
