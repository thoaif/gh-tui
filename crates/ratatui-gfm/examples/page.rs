//! Shows a Markdown file full screen, pictures and Mermaid diagrams included, to check
//! them in a real terminal: `cargo run -p ratatui-gfm --example page -- FILE.md [--light]`.
//! Images are read from beside the file. j and k scroll, Space pages, q quits.

use std::path::Path;

use ratatui::crossterm::event::{self, Event, KeyCode};
use ratatui::style::Style;
use ratatui::widgets::Block;
use ratatui_gfm::{Options, Page, Picker, Source, Theme, decode, render};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: page FILE.md [--light]")?;
    let dark = args.next().as_deref() != Some("--light");
    let markdown = std::fs::read_to_string(&path)?;
    let folder = Path::new(&path).parent().unwrap_or(Path::new("."));
    let theme = if dark { Theme::mocha() } else { Theme::latte() };

    let mut terminal = ratatui::init();
    // Asked after the alternate screen is up and before any key is read.
    let picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    let width = terminal.size()?.width.saturating_sub(2);
    let options = Options {
        width,
        theme: &theme,
        repo: Some("acme/rocket"),
    };
    let mut page = Page::new(render(&markdown, &options), width, &theme);
    let pictures: Vec<_> = page
        .pictures()
        .into_iter()
        .map(|(index, picture)| (index, picture.source.clone()))
        .collect();
    for (index, source) in pictures {
        let shown = match source {
            Source::Image(url) => std::fs::read(folder.join(&url))
                .map_err(|e| e.to_string())
                .and_then(|bytes| decode(&bytes)),
            Source::Mermaid(diagram) => ratatui_gfm::mermaid::image(&diagram, dark),
        };
        match shown {
            Ok(image) => page.show_image(index, image, &picker),
            Err(why) => page.show_failure(index, &why),
        }
    }

    let mut top = 0;
    let result = loop {
        let drawn = terminal.draw(|frame| {
            let area = frame.area();
            frame.render_widget(Block::new().style(Style::new().bg(base(dark))), area);
            let inner = area.inner(ratatui::layout::Margin::new(1, 0));
            page.render(inner, frame.buffer_mut(), top);
        });
        if let Err(error) = drawn {
            break Err(error.into());
        }
        let height = terminal.size()?.height as usize;
        let last = page.height().saturating_sub(height);
        let Event::Key(key) = event::read()? else {
            continue;
        };
        match key.code {
            KeyCode::Char('q') => break Ok(()),
            KeyCode::Char('j') | KeyCode::Down => top = (top + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => top = top.saturating_sub(1),
            KeyCode::Char(' ') => top = (top + height).min(last),
            KeyCode::Char('g') => top = 0,
            KeyCode::Char('G') => top = last,
            _ => {}
        }
    };
    ratatui::restore();
    result
}

/// Catppuccin's base colour, behind the page.
fn base(dark: bool) -> ratatui::style::Color {
    if dark {
        ratatui::style::Color::Rgb(0x1e, 0x1e, 0x2e)
    } else {
        ratatui::style::Color::Rgb(0xef, 0xf1, 0xf5)
    }
}
