//! A page with pictures in it: their size, and drawing it at any scroll position.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui_gfm::{Item, Options, Page, Picker, Source, Theme, decode, render, render_outlined};

const ISSUE: &str = include_str!("fixtures/issue-88.md");
const DRIFT: &[u8] = include_bytes!("fixtures/drift.png");

fn page(width: u16) -> Page {
    let theme = Theme::mocha();
    let options = Options {
        width,
        theme: &theme,
        repo: Some("acme/rocket"),
    };
    Page::new(render(ISSUE, &options), width, &theme)
}

fn row(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol())
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The page row where `needle` starts, from a tall enough drawing.
fn find(page: &Page, needle: &str) -> usize {
    let area = Rect::new(0, 0, 80, page.height() as u16);
    let mut buf = Buffer::empty(area);
    page.render(area, &mut buf, 0);
    (0..area.height)
        .find(|&y| row(&buf, y).starts_with(needle))
        .map(usize::from)
        .unwrap_or_else(|| panic!("no row starts with {needle:?}"))
}

#[test]
fn pictures_wait_on_one_row_until_shown() {
    let page = page(80);
    let pictures = page.pictures();
    assert_eq!(pictures.len(), 2);
    assert_eq!(pictures[0].1.source, Source::Image("drift.png".to_owned()));
    assert!(matches!(pictures[1].1.source, Source::Mermaid(_)));
    let at = find(&page, "◌ Attitude drift against flight time, bench-14");
    assert_eq!(find(&page, "Where it goes wrong"), at + 2);
}

#[test]
fn a_shown_image_takes_its_rows_and_never_more_than_the_width() {
    let mut page = page(80);
    let before = page.height();
    let at = find(&page, "◌ Attitude drift");
    let image = decode(DRIFT).unwrap();
    // Half blocks take a cell as 10 × 20 pixels: 840 × 400 shrinks to fit 80 columns,
    // 800 × 381, which is 20 rows.
    page.show_image(0, image, &Picker::halfblocks());
    assert_eq!(page.height(), before - 1 + 20);
    assert_eq!(find(&page, "Where it goes wrong"), at + 20 + 1);
}

#[test]
fn a_width_from_html_makes_an_image_smaller() {
    let theme = Theme::mocha();
    let markdown = "<img width=\"200\" alt=\"small\" src=\"drift.png\">";
    let options = Options {
        width: 80,
        theme: &theme,
        repo: None,
    };
    let mut page = Page::new(render(markdown, &options), 80, &theme);
    page.show_image(0, decode(DRIFT).unwrap(), &Picker::halfblocks());
    // 200 CSS pixels at 10 a column; 840 × 400 keeps its shape: 200 × 95, five rows.
    assert_eq!(page.height(), 5);
}

#[test]
fn drawing_at_every_scroll_position_keeps_text_in_place() {
    let mut page = page(80);
    page.show_image(0, decode(DRIFT).unwrap(), &Picker::halfblocks());
    let heading = find(&page, "Where it goes wrong");
    let area = Rect::new(0, 0, 80, 12);
    for top in 0..page.height() {
        let mut buf = Buffer::empty(area);
        page.render(area, &mut buf, top);
        if (top..top + 12).contains(&heading) {
            assert_eq!(
                row(&buf, (heading - top) as u16),
                "Where it goes wrong",
                "top {top}"
            );
        }
    }
}

#[test]
fn lines_and_failures_stand_in_for_a_picture() {
    let mut page = page(80);
    let before = page.height();
    page.show_lines(1, vec![Line::from("┌─┐"), Line::from("└─┘")]);
    page.show_failure(0, "not found");
    assert_eq!(page.height(), before + 1);
    find(
        &page,
        "[picture: Attitude drift against flight time, bench-14] not found",
    );
    find(&page, "┌─┐");
}

#[test]
fn an_item_moves_down_by_the_rows_a_picture_above_it_takes() {
    let theme = Theme::mocha();
    let options = Options {
        width: 80,
        theme: &theme,
        repo: Some("acme/rocket"),
    };
    let (items, outline) = render_outlined(ISSUE, &options);
    let mut page = Page::new(items, 80, &theme);
    // The image comes between the two headings, and the diagram before the tasks.
    let [above, below] = [0, 1].map(|index| outline.headings[index].item);
    let task = outline.tasks[0].item;
    let (above_at, below_at, task_at) = (page.row_of(above), page.row_of(below), page.row_of(task));
    assert_eq!(below_at, find(&page, "Where it goes wrong"));

    page.show_image(0, decode(DRIFT).unwrap(), &Picker::halfblocks());
    assert_eq!(page.row_of(above), above_at);
    assert_eq!(page.row_of(below), below_at + 19, "20 rows instead of 1");
    assert_eq!(page.row_of(below), find(&page, "Where it goes wrong"));

    let diagram = vec![Line::from("┌─┐"), Line::from("│ │"), Line::from("└─┘")];
    page.show_lines(1, diagram);
    assert_eq!(page.row_of(below), below_at + 19);
    assert_eq!(page.row_of(task), task_at + 19 + 2);
    assert_eq!(
        page.row_of(task),
        find(&page, "[x] Reproduced on the bench")
    );
    assert_eq!(page.row_of(usize::MAX), page.height());
}

#[test]
fn find_gives_the_rows_whose_text_has_a_word_counting_pictures_rows() {
    let mut page = page(80);
    let found = page.find("DRIFT");
    assert!(found.len() > 1, "any case: {found:?}");
    let where_ = find(&page, "Where it goes wrong");
    assert_eq!(page.find("where it goes wrong"), [where_]);
    page.show_image(0, decode(DRIFT).unwrap(), &Picker::halfblocks());
    assert_eq!(
        page.find("where it goes wrong"),
        [where_ - 1 + 20],
        "below a picture as tall as it is now"
    );
    assert_eq!(page.find(""), Vec::<usize>::new());
}

#[test]
fn rows_of_the_callers_own_mix_with_rendered_ones() {
    let theme = Theme::mocha();
    let mut items = vec![Item::Line(Line::from("cy · team · 11 d ago"))];
    let options = Options {
        width: 40,
        theme: &theme,
        repo: None,
    };
    items.extend(render("Confirmed on the bench.", &options));
    let page = Page::new(items, 40, &theme);
    assert_eq!(page.height(), 2);
}

#[cfg(feature = "mermaid")]
mod mermaid {
    use super::*;
    use ratatui_gfm::mermaid;

    const FLOWCHART: &str = "flowchart LR\n  IMU[IMU 400 Hz] --> F[Sensor fusion]\n  GPS[GPS 10 Hz] --> F\n  ST[Star tracker 1 Hz] --> F\n  F --> G[Guidance loop]\n";

    #[test]
    fn a_diagram_is_drawn_on_the_flavour_background() {
        let dark = mermaid::image(FLOWCHART, true).unwrap().to_rgba8();
        let light = mermaid::image(FLOWCHART, false).unwrap().to_rgba8();
        assert!(dark.width() > dark.height(), "left to right is wide");
        assert_eq!(
            dark.get_pixel(1, 1).0,
            [0x1e, 0x1e, 0x2e, 0xff],
            "Mocha base"
        );
        assert_eq!(
            light.get_pixel(1, 1).0,
            [0xef, 0xf1, 0xf5, 0xff],
            "Latte base"
        );
    }

    #[test]
    fn a_diagram_takes_about_its_github_size() {
        let mut page = page(100);
        let image = mermaid::image(FLOWCHART, true).unwrap();
        let css_width = image.width() / 2;
        page.show_image(1, image, &Picker::halfblocks());
        let at = find(&page, "Where it goes wrong") + 3;
        let height = page.height();
        assert!(height > at, "the diagram takes rows");
        assert!(
            css_width / 10 <= 100,
            "fits 100 columns: {css_width} CSS pixels"
        );
    }

    #[test]
    fn a_diagram_can_be_drawn_as_text() {
        let lines = mermaid::text(FLOWCHART, 80, &Theme::mocha()).unwrap();
        let text: Vec<String> = lines
            .iter()
            .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(
            text.iter().any(|row| row.contains("Sensor fusion")),
            "{text:#?}"
        );
    }

    #[test]
    fn a_broken_diagram_is_an_error_not_a_panic() {
        assert!(mermaid::image("flowchart LR\n  A -->", true).is_err());
    }
}
