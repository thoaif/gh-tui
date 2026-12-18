//! A document's headings and task-list items, and the rows they are drawn on.

use ratatui_gfm::{Item, Options, Outline, Theme, render, render_outlined};

const REVIEW: &str = include_str!("fixtures/review-114.md");
const ISSUE: &str = include_str!("fixtures/issue-88.md");

fn options(theme: &Theme) -> Options<'_> {
    Options {
        width: 72,
        theme,
        repo: Some("acme/rocket"),
    }
}

/// Each row as plain text; a picture as `[picture: alt]`.
fn texts(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::Line(line) => line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect(),
            Item::Picture(picture) => format!("[picture: {}]", picture.alt),
        })
        .collect()
}

/// The rows of `markdown` as plain text, and its outline.
fn outlined(markdown: &str) -> (Vec<String>, Outline) {
    let theme = Theme::mocha();
    let (items, outline) = render_outlined(markdown, &options(&theme));
    (texts(&items), outline)
}

fn headings(outline: &Outline) -> Vec<(u8, &str)> {
    let headings = outline.headings.iter();
    headings.map(|h| (h.level, h.text.as_str())).collect()
}

#[test]
fn a_review_note_gives_its_headings_and_tasks_with_their_rows() {
    let (rows, outline) = outlined(REVIEW);
    assert_eq!(
        headings(&outline),
        [
            (1, "Rust review: acme/rocket #114 at 74b430d"),
            (2, "Verdict: FAIL, 1 Blocker · 1 Major · 2 Minor"),
            (2, "Blockers"),
            (3, "cold_start_overshoot runs the cold gains warm on CI"),
            (2, "Major"),
            (3, "1. BLEND_SECS still has no comment"),
            (2, "Minor"),
            (2, "Measured"),
        ]
    );
    for heading in &outline.headings {
        assert!(
            rows[heading.item].starts_with(&heading.text),
            "{:?} is on {:?}",
            heading.text,
            rows[heading.item]
        );
    }
    let done: Vec<bool> = outline.tasks.iter().map(|task| task.done).collect();
    assert_eq!(done, [true, false, false, true, true], "3 of 5 ticked");
    let boxes: Vec<&str> = outline
        .tasks
        .iter()
        .map(|task| &rows[task.item][..4])
        .collect();
    assert_eq!(boxes, ["[x] ", "[ ] ", "[ ] ", "[x] ", "[x] "]);
    assert!(rows[outline.tasks[2].item].ends_with("beside BLEND_SECS"));
}

#[test]
fn hashes_in_code_and_html_are_not_headings() {
    let markdown = "```markdown\n# Not a heading\n```\n\n```bash\n# a comment\nls\n```\n\n    # indented code\n\n<h2>HTML</h2>\n\n> ```\n> # quoted code\n> ```\n\n# A heading";
    let (rows, outline) = outlined(markdown);
    assert_eq!(headings(&outline), [(1, "A heading")]);
    assert_eq!(rows[outline.headings[0].item], "A heading");
}

#[test]
fn headings_of_every_level_show_their_text_without_markup() {
    let markdown = "# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six\n\nSetext one\n==========\n\nSee [the docs](https://example.com), `code` and *it*\n---\n\n# Rocket ![build](badge.svg)\n\n# ![logo](logo.png)\n\n#\n\n> ## Quoted";
    let (rows, outline) = outlined(markdown);
    assert_eq!(
        headings(&outline),
        [
            (1, "One"),
            (2, "Two"),
            (3, "Three"),
            (4, "Four"),
            (5, "Five"),
            (6, "Six"),
            (1, "Setext one"),
            (2, "See the docs, code and it"),
            (1, "Rocket"),
            (2, "Quoted"),
        ],
        "a heading with no text, only a picture or nothing, is left out"
    );
    let quoted = outline.headings.last().unwrap();
    assert_eq!(
        rows[quoted.item], "▎ Quoted",
        "a quote's heading has its bar"
    );
}

#[test]
fn a_task_nested_in_a_list_is_found_on_the_row_of_its_box() {
    let markdown =
        "- Bench\n  - [x] Reproduced on the bench\n  - [ ] Reproduced in flight\n- [ ] Write it up";
    let (rows, outline) = outlined(markdown);
    let tasks: Vec<(&str, bool)> = outline
        .tasks
        .iter()
        .map(|task| (rows[task.item].as_str(), task.done))
        .collect();
    assert_eq!(
        tasks,
        [
            ("  [x] Reproduced on the bench", true),
            ("  [ ] Reproduced in flight", false),
            ("[ ] Write it up", false),
        ]
    );
}

#[test]
fn a_task_in_a_footnote_is_on_its_row_at_the_end() {
    let markdown = "See the note.[^a]\n\n[^a]: Still to do:\n\n    - [ ] Fly it\n\n- [x] Bench it";
    let (rows, outline) = outlined(markdown);
    let tasks: Vec<&str> = outline
        .tasks
        .iter()
        .map(|task| rows[task.item].trim_start())
        .collect();
    assert_eq!(tasks, ["[x] Bench it", "[ ] Fly it"], "in the order drawn");
}

#[test]
fn render_gives_the_rows_render_outlined_does() {
    let theme = Theme::mocha();
    for markdown in [REVIEW, ISSUE] {
        let outlined = render_outlined(markdown, &options(&theme)).0;
        assert_eq!(texts(&render(markdown, &options(&theme))), texts(&outlined));
    }
}

#[test]
fn each_heading_says_the_line_it_is_written_on() {
    let (_, outline) = outlined(REVIEW);
    let lines: Vec<(usize, &str)> = outline
        .headings
        .iter()
        .map(|h| (h.line, h.text.as_str()))
        .collect();
    for (line, text) in &lines {
        let written = REVIEW.lines().nth(line - 1).unwrap();
        let word = text.split_whitespace().next().unwrap();
        assert!(
            written.contains(word),
            "line {line} is {written:?}, not {text:?}"
        );
    }
    assert_eq!(lines[0].0, 1);
    let measured = lines.iter().find(|(_, text)| *text == "Measured").unwrap();
    assert_eq!(
        REVIEW.lines().nth(measured.0 - 1),
        Some("Measured"),
        "a setext heading starts on its text"
    );
}
