//! What a reader sees for each part of GitHub's Markdown.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui_gfm::{Item, Options, Picture, Source, Theme, render};

fn items(markdown: &str, width: u16) -> Vec<Item> {
    let theme = Theme::mocha();
    let options = Options {
        width,
        theme: &theme,
        repo: Some("acme/rocket"),
    };
    render(markdown, &options)
}

fn text(line: &Line) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// Each row as plain text, without trailing spaces; a picture as `[picture: alt]`.
fn rows(markdown: &str, width: u16) -> Vec<String> {
    items(markdown, width)
        .iter()
        .map(|item| match item {
            Item::Line(line) => text(line).trim_end().to_owned(),
            Item::Picture(picture) => format!("[picture: {}]", picture.alt),
        })
        .collect()
}

fn lines(markdown: &str, width: u16) -> Vec<Line<'static>> {
    items(markdown, width)
        .into_iter()
        .filter_map(|item| match item {
            Item::Line(line) => Some(line),
            Item::Picture(_) => None,
        })
        .collect()
}

/// The style of the first span whose text is `needle`.
fn style_of(markdown: &str, needle: &str) -> Style {
    lines(markdown, 80)
        .iter()
        .flat_map(|line| line.spans.iter())
        .find(|span| span.content == needle)
        .unwrap_or_else(|| panic!("no span {needle:?}"))
        .style
}

fn pictures(markdown: &str) -> Vec<Picture> {
    items(markdown, 80)
        .into_iter()
        .filter_map(|item| match item {
            Item::Picture(picture) => Some(picture),
            Item::Line(_) => None,
        })
        .collect()
}

const MOCHA_TEXT: Color = Color::Rgb(0xcd, 0xd6, 0xf4);
const MOCHA_BLUE: Color = Color::Rgb(0x89, 0xb4, 0xfa);

#[test]
fn headings_lose_their_marks_and_the_first_two_get_a_rule() {
    assert_eq!(
        rows("# One\n\n## Two\n\n### Three\n\ntext", 10),
        [
            "One",
            "──────────",
            "",
            "Two",
            "──────────",
            "",
            "Three",
            "",
            "text"
        ]
    );
    let style = style_of("## Two", "Two");
    assert_eq!(style.fg, Some(Color::Rgb(0xfa, 0xb3, 0x87)), "H2 is peach");
    assert!(style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn paragraphs_wrap_to_the_width_with_one_blank_row_between() {
    assert_eq!(
        rows("one two three four\nfive\n\nsix", 9),
        ["one two", "three", "four five", "", "six"]
    );
}

#[test]
fn emphasis_keeps_its_style_when_wrapped() {
    let lines = lines("plain **bold words here** end", 12);
    let bold: Vec<&Span> = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .filter(|span| span.style.add_modifier.contains(Modifier::BOLD))
        .collect();
    let bold_text: Vec<&str> = bold.iter().map(|s| s.content.trim()).collect();
    assert_eq!(bold_text, ["bold", "words here"]);
    assert!(
        style_of("a ~~gone~~ b", "gone")
            .add_modifier
            .contains(Modifier::CROSSED_OUT)
    );
    assert!(
        style_of("a *it* b", "it")
            .add_modifier
            .contains(Modifier::ITALIC)
    );
}

#[test]
fn links_show_their_label_only_and_github_references_are_linked() {
    assert_eq!(
        rows("see [the docs](https://example.com)", 80),
        ["see the docs"]
    );
    let link = style_of("see [the docs](https://example.com)", "the docs");
    assert_eq!(link.fg, Some(MOCHA_BLUE));
    assert!(link.add_modifier.contains(Modifier::UNDERLINED));
    for reference in ["#108", "@cy", "acme/rocket#95", "https://example.com/x"] {
        let markdown = format!("fixed by {reference} today");
        assert_eq!(
            style_of(&markdown, reference).fg,
            Some(MOCHA_BLUE),
            "{reference}"
        );
    }
    assert_eq!(
        style_of("fixed by `#108` today", "#108").fg,
        Some(Color::Rgb(0xfa, 0xb3, 0x87))
    );
}

#[test]
fn a_bare_number_is_a_reference_only_when_the_repository_is_known() {
    let theme = Theme::mocha();
    let options = Options {
        width: 40,
        theme: &theme,
        repo: None,
    };
    let Item::Line(line) = &render("see #4", &options)[0] else {
        panic!("a row");
    };
    assert!(
        line.spans
            .iter()
            .all(|span| span.style.fg == Some(MOCHA_TEXT))
    );
}

#[test]
fn inline_code_sits_on_the_code_background() {
    let style = style_of("the `fusion::Ekf` state", "fusion::Ekf");
    assert_eq!(style.bg, Some(Color::Rgb(0x18, 0x18, 0x25)), "mantle");
}

#[test]
fn lists_have_bullets_numbers_and_indented_continuations() {
    let markdown = "- one\n- two that wraps\n  - inner\n\n1. first\n2. second";
    assert_eq!(
        rows(markdown, 12),
        [
            "• one",
            "• two that",
            "  wraps",
            "  ◦ inner",
            "",
            "1. first",
            "2. second"
        ]
    );
}

#[test]
fn loose_lists_keep_a_blank_row_between_items() {
    assert_eq!(rows("- one\n\n- two", 20), ["• one", "", "• two"]);
}

#[test]
fn task_items_show_their_box_instead_of_a_bullet() {
    let markdown = "- [x] done thing\n- [ ] open thing";
    assert_eq!(rows(markdown, 40), ["[x] done thing", "[ ] open thing"]);
    assert_eq!(
        style_of(markdown, "[x]").fg,
        Some(Color::Rgb(0xa6, 0xe3, 0xa1)),
        "green"
    );
    assert_eq!(
        rows("- [ ] a task that wraps", 12),
        ["[ ] a task", "    that", "    wraps"]
    );
}

#[test]
fn quotes_have_a_bar_on_every_row_and_nest() {
    assert_eq!(
        rows("> a quote that wraps\n>\n> > nested", 12),
        ["▎ a quote", "▎ that wraps", "▎", "▎ ▎ nested"]
    );
}

#[test]
fn alerts_get_a_title_in_their_colour() {
    let markdown = "> [!WARNING]\n> Overshoot is 14%.";
    assert_eq!(rows(markdown, 40), ["▎ ⚠ Warning", "▎ Overshoot is 14%."]);
    let yellow = Color::Rgb(0xf9, 0xe2, 0xaf);
    assert_eq!(style_of(markdown, "⚠ Warning").fg, Some(yellow));
    assert_eq!(style_of(markdown, "▎ ").fg, Some(yellow));
}

#[test]
fn code_blocks_fill_the_width_with_the_language_at_the_top() {
    let markdown = "```rust\nlet x = 1;\n```";
    let lines = lines(markdown, 20);
    let texts: Vec<String> = lines.iter().map(text).collect();
    assert_eq!(
        texts,
        [
            "               rust ",
            " let x = 1;         ",
            "                    ",
        ]
    );
    let mantle = Color::Rgb(0x18, 0x18, 0x25);
    for line in &lines {
        assert!(line.spans.iter().all(|span| span.style.bg == Some(mantle)));
    }
    assert_eq!(
        style_of(markdown, "let").fg,
        Some(Color::Rgb(0xcb, 0xa6, 0xf7)),
        "mauve"
    );
}

#[test]
fn a_whole_file_is_one_code_block_coloured_by_its_extension() {
    let theme = Theme::mocha();
    let options = Options {
        width: 16,
        theme: &theme,
        repo: None,
    };
    let lines: Vec<Line> = ratatui_gfm::code("-old\n```\n+new\n", "patch", &options)
        .into_iter()
        .filter_map(|item| match item {
            Item::Line(line) => Some(line),
            Item::Picture(_) => None,
        })
        .collect();
    let texts: Vec<String> = lines.iter().map(text).collect();
    assert_eq!(
        texts,
        [
            "          patch ",
            " -old           ",
            " ```            ",
            " +new           ",
            "                ",
        ],
        "a fence in the file is only text"
    );
    let fg = |row: usize, word: &str| {
        let mut spans = lines[row].spans.iter();
        spans
            .find(|span| span.content.contains(word))
            .and_then(|span| span.style.fg)
    };
    assert_eq!(fg(1, "old"), Some(Color::Rgb(0xf3, 0x8b, 0xa8)), "red");
    assert_eq!(fg(3, "new"), Some(Color::Rgb(0xa6, 0xe3, 0xa1)), "green");
}

#[test]
fn long_code_lines_wrap_instead_of_being_cut() {
    let texts: Vec<String> = lines("```\nabcdefghij\n```", 8).iter().map(text).collect();
    assert_eq!(texts[1..3], [" abcdef ", " ghij   "]);
}

#[test]
fn tables_line_up_with_a_rule_under_the_header() {
    let markdown = "| Run | Drift |\n|:--|--:|\n| bench-14 | 0.41° |";
    assert_eq!(
        rows(markdown, 40),
        [
            " Run      │ Drift",
            "──────────┼──────",
            " bench-14 │ 0.41°"
        ]
    );
}

#[test]
fn a_rule_crosses_the_width() {
    assert_eq!(rows("a\n\n---\n\nb", 5), ["a", "", "─────", "", "b"]);
}

#[test]
fn footnotes_are_numbered_and_gathered_at_the_end() {
    let markdown = "First[^b] and second[^a].\n\n[^a]: Alpha.\n[^b]: Beta.\n\nLast.";
    assert_eq!(
        rows(markdown, 40),
        [
            "First[1] and second[2].",
            "",
            "Last.",
            "",
            "[1]: Beta.",
            "[2]: Alpha."
        ]
    );
}

#[test]
fn images_and_mermaid_blocks_become_pictures_in_place() {
    let markdown = "Before ![a chart](drift.png) after\n\n```mermaid\nflowchart LR\n  A --> B\n```";
    assert_eq!(
        rows(markdown, 40),
        [
            "Before",
            "[picture: a chart]",
            "after",
            "",
            "[picture: Mermaid diagram]"
        ]
    );
    let pictures = pictures(markdown);
    assert_eq!(pictures[0].source, Source::Image("drift.png".to_owned()));
    assert_eq!(
        pictures[1].source,
        Source::Mermaid("flowchart LR\n  A --> B\n".to_owned())
    );
}

#[test]
fn an_html_img_is_a_picture_with_its_width() {
    let markdown = "<img width=\"640\" alt=\"Screenshot\" src=\"https://github.com/user-attachments/assets/abc\" />";
    assert_eq!(
        pictures(markdown),
        [Picture {
            source: Source::Image("https://github.com/user-attachments/assets/abc".to_owned()),
            alt: "Screenshot".to_owned(),
            width: Some(640),
        }]
    );
}

#[test]
fn html_comments_are_hidden_even_over_several_lines() {
    let markdown = "<!--\nPlease describe the bug.\n\nSteps:\n-->\n\n### Describe the bug\n\nIt drifts. <!-- inline --> Badly.";
    assert_eq!(
        rows(markdown, 40),
        ["Describe the bug", "", "It drifts.  Badly."]
    );
}

#[test]
fn details_show_their_summary_and_then_the_content() {
    let markdown = "<details>\n<summary>Ground <b>log</b></summary>\n\npanicked at 'index'\n</details>\n\nafter";
    assert_eq!(
        rows(markdown, 40),
        ["▸ Ground log", "", "panicked at 'index'", "", "after"]
    );
    assert!(
        style_of(markdown, "▸ Ground log")
            .add_modifier
            .contains(Modifier::BOLD)
    );
}

#[test]
fn other_html_shows_its_text_without_tags() {
    assert_eq!(
        rows("Press <kbd>Ctrl</kbd>+<kbd>C</kbd>, a<br>b &amp; c", 40),
        ["Press Ctrl+C, a", "b & c"]
    );
    assert_eq!(
        style_of("Press <kbd>Ctrl</kbd> now", "Ctrl").fg,
        Some(Color::Rgb(0xfa, 0xb3, 0x87))
    );
    assert_eq!(
        rows("<p align=\"center\">\n  Centred &copy; text\n</p>", 40),
        ["Centred © text"]
    );
}

#[test]
fn dollars_stay_as_typed() {
    assert_eq!(rows("costs $5 and $6", 40), ["costs $5 and $6"]);
}

#[test]
fn latte_gives_the_light_colours() {
    let theme = Theme::latte();
    let options = Options {
        width: 40,
        theme: &theme,
        repo: None,
    };
    let Item::Line(line) = &render("plain", &options)[0] else {
        panic!("a row");
    };
    assert_eq!(line.spans[0].style.fg, Some(Color::Rgb(0x4c, 0x4f, 0x69)));
}

#[test]
fn the_issue_88_fixture_matches_the_mock() {
    let markdown = include_str!("fixtures/issue-88.md");
    let rows = rows(markdown, 100);
    assert_eq!(rows[0], "What happens");
    assert!(rows.contains(&"[picture: Attitude drift against flight time, bench-14]".to_owned()));
    assert!(rows.contains(&"[picture: Mermaid diagram]".to_owned()));
    assert!(rows.contains(&"[x] Reproduced on the bench".to_owned()));
    assert!(rows.contains(&" bench-14 │ 20      │ 0.41°".to_owned()));
    assert!(
        rows.iter()
            .all(|row| unicode_width::UnicodeWidthStr::width(row.as_str()) <= 100)
    );
}
