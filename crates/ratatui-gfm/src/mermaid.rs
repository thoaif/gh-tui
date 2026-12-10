//! Mermaid diagrams drawn by merman, in pure Rust, in Catppuccin's colours.
//!
//! merman follows mermaid.js, the library GitHub runs, closely. The colours come from
//! Mermaid's own `base` theme with Catppuccin's values for its variables, so a diagram
//! matches the text around it in both flavours.

use std::sync::OnceLock;

use merman::ascii::{AsciiRenderOptions, AsciiViewportPolicy, OverflowPolicy};
use merman::svg::export::{NativeFontContext, RasterOptions, bundled_font_data};
use merman::{AsciiRequest, OperationControl, PngRequest, Renderer};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme::{Flavour, LATTE, MOCHA};
use crate::{DynamicImage, Theme};

/// Diagrams are drawn at twice their size, so they stay sharp when a page makes them
/// smaller. [`crate::Page`] counts on this.
const SCALE: f32 = 2.0;

/// merman with its bundled font (Cousine). It never looks for fonts on the system, which
/// fails in some setups, such as a Nix store path.
fn renderer() -> Result<&'static Renderer, String> {
    static RENDERER: OnceLock<Result<Renderer, String>> = OnceLock::new();
    RENDERER
        .get_or_init(|| {
            let control = OperationControl::new();
            let fonts = NativeFontContext::from_font_bytes(
                bundled_font_data(),
                Default::default(),
                &control,
            )
            .map_err(|error| error.to_string())?;
            Renderer::builder()
                .with_native_font_context(fonts)
                .map_err(|error| error.to_string())?
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The diagram in `source` as a picture, in Mocha's colours when `dark` and Latte's
/// otherwise, on the flavour's background.
pub fn image(source: &str, dark: bool) -> Result<DynamicImage, String> {
    let renderer = renderer()?;
    let flavour = if dark { &MOCHA } else { &LATTE };
    let source = format!("{}\n{source}", init(flavour, dark));
    let request = PngRequest {
        svg: renderer.default_svg_request(),
        options: RasterOptions::default()
            .with_scale(SCALE)
            .with_matte(hex(flavour.base)),
    };
    let png = renderer
        .render_png_with(&source, request, OperationControl::new())
        .map_err(|error| error.to_string())?;
    crate::decode(png.bytes())
}

/// The diagram in `source` drawn with box-drawing characters, for a terminal that shows
/// no pictures. merman keeps it within `width` columns where it can.
pub fn text(source: &str, width: u16, theme: &Theme) -> Result<Vec<Line<'static>>, String> {
    let request = AsciiRequest {
        options: AsciiRenderOptions::unicode(),
        viewport: AsciiViewportPolicy::with_max_width(width.into())
            .overflow(OverflowPolicy::Fallback),
        ..Default::default()
    };
    let output = renderer()?
        .render_ascii_with(source, request, OperationControl::new())
        .map_err(|error| error.to_string())?;
    let style = Style::new().fg(theme.text);
    Ok(output
        .text
        .lines()
        .map(|line| Line::from(Span::styled(line.trim_end().to_owned(), style)))
        .collect())
}

fn hex(value: u32) -> String {
    format!("#{value:06x}")
}

/// A Mermaid `init` directive that sets the `base` theme's variables to `c`.
fn init(c: &Flavour, dark: bool) -> String {
    let colours = [
        ("background", c.base),
        ("primaryColor", c.surface0),
        ("primaryTextColor", c.text),
        ("primaryBorderColor", c.lavender),
        ("secondaryColor", c.surface1),
        ("secondaryTextColor", c.text),
        ("secondaryBorderColor", c.overlay0),
        ("tertiaryColor", c.mantle),
        ("tertiaryTextColor", c.text),
        ("tertiaryBorderColor", c.surface2),
        ("lineColor", c.overlay2),
        ("textColor", c.text),
        ("mainBkg", c.surface0),
        ("nodeBorder", c.lavender),
        ("nodeTextColor", c.text),
        ("clusterBkg", c.mantle),
        ("clusterBorder", c.surface2),
        ("titleColor", c.text),
        ("edgeLabelBackground", c.surface1),
        ("actorBkg", c.surface0),
        ("actorBorder", c.lavender),
        ("actorTextColor", c.text),
        ("actorLineColor", c.overlay2),
        ("signalColor", c.text),
        ("signalTextColor", c.text),
        ("labelBoxBkgColor", c.surface0),
        ("labelBoxBorderColor", c.lavender),
        ("labelTextColor", c.text),
        ("loopTextColor", c.text),
        ("noteBkgColor", c.surface1),
        ("noteBorderColor", c.overlay0),
        ("noteTextColor", c.text),
        ("activationBkgColor", c.surface1),
        ("activationBorderColor", c.lavender),
        ("sequenceNumberColor", c.base),
        ("sectionBkgColor", c.surface0),
        ("altSectionBkgColor", c.mantle),
        ("taskBkgColor", c.blue),
        ("taskBorderColor", c.lavender),
        ("taskTextColor", c.base),
        ("taskTextLightColor", c.text),
        ("taskTextOutsideColor", c.text),
        ("activeTaskBkgColor", c.sapphire),
        ("activeTaskBorderColor", c.blue),
        ("doneTaskBkgColor", c.surface2),
        ("doneTaskBorderColor", c.overlay0),
        ("critBkgColor", c.red),
        ("critBorderColor", c.maroon),
        ("gridColor", c.surface1),
        ("todayLineColor", c.peach),
        ("classText", c.text),
        ("labelColor", c.text),
        ("altBackground", c.mantle),
        ("pieTitleTextColor", c.text),
        ("pieSectionTextColor", c.base),
        ("pieLegendTextColor", c.text),
        ("pieStrokeColor", c.base),
        ("pieOuterStrokeColor", c.surface2),
        ("pie1", c.blue),
        ("pie2", c.green),
        ("pie3", c.peach),
        ("pie4", c.mauve),
        ("pie5", c.red),
        ("pie6", c.yellow),
        ("pie7", c.teal),
        ("pie8", c.pink),
        ("pie9", c.sky),
        ("pie10", c.lavender),
        ("pie11", c.maroon),
        ("pie12", c.flamingo),
    ];
    let variables: Vec<String> = colours
        .iter()
        .map(|(name, value)| format!("\"{name}\": \"{}\"", hex(*value)))
        .collect();
    format!(
        "%%{{init: {{\"theme\": \"base\", \"themeVariables\": {{\"darkMode\": {dark}, \
         \"fontSize\": \"14px\", {}}}}}}}%%",
        variables.join(", ")
    )
}
