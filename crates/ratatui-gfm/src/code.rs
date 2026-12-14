//! Colouring code with syntect, bat's syntaxes and Catppuccin's own code themes.

use std::io::Cursor;
use std::sync::OnceLock;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme as CodeTheme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::Theme;
use crate::wrap::Row;

/// Catppuccin's themes for bat, from github.com/catppuccin/bat (MIT; the licence is in
/// `themes/LICENSE-catppuccin-bat`).
const MOCHA: &[u8] = include_bytes!("../themes/catppuccin-mocha.tmTheme");
const LATTE: &[u8] = include_bytes!("../themes/catppuccin-latte.tmTheme");

/// bat's syntaxes: syntect's own set lacks TOML, TypeScript and Dockerfile, among others.
/// Loading them takes a moment, so it happens once.
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

fn code_theme(dark: bool) -> &'static CodeTheme {
    static THEMES: OnceLock<[CodeTheme; 2]> = OnceLock::new();
    let [mocha, latte] = THEMES.get_or_init(|| {
        [MOCHA, LATTE].map(|bytes| {
            ThemeSet::load_from_reader(&mut Cursor::new(bytes))
                .expect("the Catppuccin themes are valid tmTheme files")
        })
    });
    if dark { mocha } else { latte }
}

/// The syntax a fence's info string names, as in ```` ```rust ```` or
/// ```` ```rust,ignore ````.
fn syntax(language: &str) -> Option<&'static SyntaxReference> {
    let token = language
        .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == '{')
        .next()
        .unwrap_or("");
    if token.is_empty() {
        return None;
    }
    // A change GitHub suggests in a review. Its lines start with `-` or `+` once the caller
    // gives it the lines it replaces, as gh-tui does.
    let token = if token == "suggestion" { "diff" } else { token };
    syntaxes().find_syntax_by_token(token)
}

/// `code` coloured as `language`, one row per source line, without a background. Tabs
/// become four spaces. Unknown languages come back in the plain text colour.
pub(crate) fn highlight(code: &str, language: &str, theme: &Theme) -> Vec<Row> {
    let code = code.replace('\t', "    ");
    let plain = Style::new().fg(theme.text);
    let Some(syntax) = syntax(language) else {
        return code
            .lines()
            .map(|line| vec![Span::styled(line.to_owned(), plain)])
            .collect();
    };
    let mut lines = HighlightLines::new(syntax, code_theme(theme.dark));
    let mut rows = Vec::new();
    for line in LinesWithEndings::from(&code) {
        let Ok(parts) = lines.highlight_line(line, syntaxes()) else {
            rows.push(vec![Span::styled(
                line.trim_end_matches('\n').to_owned(),
                plain,
            )]);
            continue;
        };
        let row = parts
            .into_iter()
            .filter_map(|(style, text)| {
                let text = text.trim_end_matches(['\n', '\r']);
                (!text.is_empty()).then(|| Span::styled(text.to_owned(), span_style(style, theme)))
            })
            .collect();
        rows.push(row);
    }
    rows
}

fn span_style(style: syntect::highlighting::Style, theme: &Theme) -> Style {
    let fg = style.foreground;
    let mut out = Style::new().fg((theme.rgb)(fg.r, fg.g, fg.b));
    if style.font_style.contains(FontStyle::BOLD) {
        out = out.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        out = out.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        out = out.add_modifier(Modifier::UNDERLINED);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    #[test]
    fn rust_is_coloured_with_mocha_and_latte() {
        let code = "fn main() {\n    let x = 1;\n}\n";
        let dark = highlight(code, "rust", &Theme::mocha());
        let light = highlight(code, "rust", &Theme::latte());
        assert_eq!(dark.len(), 3);
        // Mocha's keywords are mauve; Latte's are its darker mauve.
        assert_eq!(dark[0][0].content, "fn");
        assert_eq!(dark[0][0].style.fg, Some(Color::Rgb(0xcb, 0xa6, 0xf7)));
        assert_eq!(light[0][0].style.fg, Some(Color::Rgb(0x88, 0x39, 0xef)));
    }

    #[test]
    fn the_first_word_of_the_info_string_names_the_language() {
        assert!(syntax("rust,ignore").is_some());
        assert!(syntax("toml").is_some(), "from bat, not syntect's own set");
        assert!(syntax("diff").is_some());
        assert!(syntax("no-such-language").is_none());
    }

    #[test]
    fn a_suggestion_is_coloured_as_a_diff() {
        let rows = highlight("-old\n+new\n", "suggestion", &Theme::mocha());
        let fg = |row: &Row| row.last().and_then(|span| span.style.fg);
        // Mocha's red for the line taken out, its green for the line put in.
        assert_eq!(fg(&rows[0]), Some(Color::Rgb(0xf3, 0x8b, 0xa8)));
        assert_eq!(fg(&rows[1]), Some(Color::Rgb(0xa6, 0xe3, 0xa1)));
    }

    #[test]
    fn an_unknown_language_keeps_its_text_and_tabs_become_spaces() {
        let rows = highlight("a\tb\n", "no-such-language", &Theme::mocha());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0].content, "a    b");
    }
}
