//! The colour of each role, and the two Catppuccin flavours this crate knows.

use ratatui::style::Color;

/// The colour of each role. A program with its own palette fills this in; [`Theme::mocha`]
/// and [`Theme::latte`] are Catppuccin's dark and light flavours.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub text: Color,
    /// Quotes and footnotes.
    pub muted: Color,
    /// List bullets, an open task box and the language of a code block.
    pub faint: Color,
    /// H1 to H6.
    pub headings: [Color; 6],
    /// Links, and the bare URLs, `#123`, `owner/repo#123` and `@user` that GitHub links.
    pub link: Color,
    /// Inline code.
    pub code: Color,
    /// Behind code blocks and inline code.
    pub code_background: Color,
    /// Rules, table lines and quote bars.
    pub rule: Color,
    /// A ticked task box.
    pub done: Color,
    /// The alerts NOTE, TIP, IMPORTANT, WARNING and CAUTION, in that order.
    pub alerts: [Color; 5],
    /// Picks the Mocha or the Latte colours for code and for Mermaid diagrams.
    pub dark: bool,
    /// Turns a colour from the code theme into a terminal colour. A terminal without 24-bit
    /// colour needs the nearest of its 256.
    pub rgb: fn(u8, u8, u8) -> Color,
}

impl Theme {
    /// Catppuccin Mocha, the dark flavour.
    pub fn mocha() -> Self {
        Self::catppuccin(&MOCHA, true)
    }

    /// Catppuccin Latte, the light flavour.
    pub fn latte() -> Self {
        Self::catppuccin(&LATTE, false)
    }

    fn catppuccin(c: &Flavour, dark: bool) -> Self {
        Self {
            text: hex(c.text),
            muted: hex(c.subtext0),
            faint: hex(c.overlay1),
            headings: [c.red, c.peach, c.yellow, c.green, c.sapphire, c.lavender].map(hex),
            link: hex(c.blue),
            code: hex(c.peach),
            code_background: hex(c.mantle),
            rule: hex(c.surface2),
            done: hex(c.green),
            alerts: [c.blue, c.green, c.mauve, c.yellow, c.red].map(hex),
            dark,
            rgb: Color::Rgb,
        }
    }
}

fn hex(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::Rgb(r, g, b)
}

/// The Catppuccin colours this crate uses, from catppuccin.com/palette. Mermaid diagrams
/// use more of them than the text does.
#[cfg_attr(not(feature = "mermaid"), allow(dead_code))]
pub(crate) struct Flavour {
    pub text: u32,
    pub subtext0: u32,
    pub overlay2: u32,
    pub overlay1: u32,
    pub overlay0: u32,
    pub surface2: u32,
    pub surface1: u32,
    pub surface0: u32,
    pub base: u32,
    pub mantle: u32,
    pub red: u32,
    pub maroon: u32,
    pub peach: u32,
    pub yellow: u32,
    pub green: u32,
    pub teal: u32,
    pub sky: u32,
    pub sapphire: u32,
    pub blue: u32,
    pub lavender: u32,
    pub mauve: u32,
    pub pink: u32,
    pub flamingo: u32,
}

pub(crate) const MOCHA: Flavour = Flavour {
    text: 0xcdd6f4,
    subtext0: 0xa6adc8,
    overlay2: 0x9399b2,
    overlay1: 0x7f849c,
    overlay0: 0x6c7086,
    surface2: 0x585b70,
    surface1: 0x45475a,
    surface0: 0x313244,
    base: 0x1e1e2e,
    mantle: 0x181825,
    red: 0xf38ba8,
    maroon: 0xeba0ac,
    peach: 0xfab387,
    yellow: 0xf9e2af,
    green: 0xa6e3a1,
    teal: 0x94e2d5,
    sky: 0x89dceb,
    sapphire: 0x74c7ec,
    blue: 0x89b4fa,
    lavender: 0xb4befe,
    mauve: 0xcba6f7,
    pink: 0xf5c2e7,
    flamingo: 0xf2cdcd,
};

pub(crate) const LATTE: Flavour = Flavour {
    text: 0x4c4f69,
    subtext0: 0x6c6f85,
    overlay2: 0x7c7f93,
    overlay1: 0x8c8fa1,
    overlay0: 0x9ca0b0,
    surface2: 0xacb0be,
    surface1: 0xbcc0cc,
    surface0: 0xccd0da,
    base: 0xeff1f5,
    mantle: 0xe6e9ef,
    red: 0xd20f39,
    maroon: 0xe64553,
    peach: 0xfe640b,
    yellow: 0xdf8e1d,
    green: 0x40a02b,
    teal: 0x179299,
    sky: 0x04a5e5,
    sapphire: 0x209fb5,
    blue: 0x1e66f5,
    lavender: 0x7287fd,
    mauve: 0x8839ef,
    pink: 0xea76cb,
    flamingo: 0xdd7878,
};
