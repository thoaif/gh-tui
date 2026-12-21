//! Catppuccin colors, which an option of a field names, such as the color of a status.
//!
//! Each status has its own color, and its name is always printed in it: the name, not the
//! color, carries the status. docs/adr/0002-statuses-have-no-glyphs.md says why.

use ratatui::style::Color;

use crate::config::Theme;
use crate::plugins::Hue;

/// The glyph of a quiet issue: a clock. Not `◌`, which means checks are running.
pub const QUIET_GLYPH: &str = "◷";

/// The colors one Catppuccin flavour gives each role: Mocha for the dark theme, Latte for
/// the light one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub base: Color,
    pub mantle: Color,
    pub crust: Color,
    pub surface0: Color,
    pub surface1: Color,
    pub surface2: Color,
    pub overlay0: Color,
    pub overlay1: Color,
    pub overlay2: Color,
    pub subtext0: Color,
    pub subtext1: Color,
    pub text: Color,
    pub lavender: Color,
    pub blue: Color,
    pub sky: Color,
    pub teal: Color,
    pub green: Color,
    pub yellow: Color,
    pub peach: Color,
    pub red: Color,
    pub mauve: Color,
    pub pink: Color,
    pub rosewater: Color,
    pub sapphire: Color,
    pub added: Color,
    pub added_word: Color,
    pub removed: Color,
    pub removed_word: Color,
    pub hunk: Color,
}

/// A flavour as hex values, from catppuccin.com/palette.
struct Flavour([u32; 24]);

const MOCHA: Flavour = Flavour([
    0x1e1e2e, 0x181825, 0x11111b, 0x313244, 0x45475a, 0x585b70, 0x6c7086, 0x7f849c, 0x9399b2,
    0xa6adc8, 0xbac2de, 0xcdd6f4, 0xb4befe, 0x89b4fa, 0x89dceb, 0x94e2d5, 0xa6e3a1, 0xf9e2af,
    0xfab387, 0xf38ba8, 0xcba6f7, 0xf5c2e7, 0xf5e0dc, 0x74c7ec,
]);

const LATTE: Flavour = Flavour([
    0xeff1f5, 0xe6e9ef, 0xdce0e8, 0xccd0da, 0xbcc0cc, 0xacb0be, 0x9ca0b0, 0x8c8fa1, 0x7c7f93,
    0x6c6f85, 0x5c5f77, 0x4c4f69, 0x7287fd, 0x1e66f5, 0x04a5e5, 0x179299, 0x40a02b, 0xdf8e1d,
    0xfe640b, 0xd20f39, 0x8839ef, 0xea76cb, 0xdc8a78, 0x209fb5,
]);

impl Palette {
    /// The palette for `theme`. Without `truecolor`, each color becomes the nearest of the
    /// terminal's 256.
    pub fn new(theme: Theme, truecolor: bool) -> Self {
        let Flavour(hex) = match theme {
            Theme::Dark => MOCHA,
            Theme::Light => LATTE,
        };
        // Mix before rounding to the terminal's 256 colours.
        let tint = |accent: u32, percent: u32| {
            let channel = |shift: u32| {
                let base = (hex[0] >> shift) & 255;
                let ink = (accent >> shift) & 255;
                (base * (100 - percent) + ink * percent + 50) / 100
            };
            color(channel(16) << 16 | channel(8) << 8 | channel(0), truecolor)
        };
        let c = hex.map(|hex| color(hex, truecolor));
        Self {
            base: c[0],
            mantle: c[1],
            crust: c[2],
            surface0: c[3],
            surface1: c[4],
            surface2: c[5],
            overlay0: c[6],
            overlay1: c[7],
            overlay2: c[8],
            subtext0: c[9],
            subtext1: c[10],
            text: c[11],
            lavender: c[12],
            blue: c[13],
            sky: c[14],
            teal: c[15],
            green: c[16],
            yellow: c[17],
            peach: c[18],
            red: c[19],
            mauve: c[20],
            pink: c[21],
            rosewater: c[22],
            sapphire: c[23],
            added: tint(hex[16], 15),
            added_word: tint(hex[16], 36),
            removed: tint(hex[19], 15),
            removed_word: tint(hex[19], 36),
            hunk: tint(hex[13], 13),
        }
    }

    /// The color an option names, one of [`crate::stored::COLORS`].
    pub fn named(&self, name: &str) -> Option<Color> {
        Some(match name {
            "base" => self.base,
            "mantle" => self.mantle,
            "crust" => self.crust,
            "surface0" => self.surface0,
            "surface1" => self.surface1,
            "surface2" => self.surface2,
            "overlay0" => self.overlay0,
            "overlay1" => self.overlay1,
            "overlay2" => self.overlay2,
            "subtext0" => self.subtext0,
            "subtext1" => self.subtext1,
            "text" => self.text,
            "lavender" => self.lavender,
            "blue" => self.blue,
            "sky" => self.sky,
            "teal" => self.teal,
            "green" => self.green,
            "yellow" => self.yellow,
            "peach" => self.peach,
            "red" => self.red,
            "mauve" => self.mauve,
            "pink" => self.pink,
            "rosewater" => self.rosewater,
            "sapphire" => self.sapphire,
            _ => return None,
        })
    }

    /// The color a plugin's mark asks for by name.
    pub fn hue(&self, hue: Hue) -> Color {
        match hue {
            Hue::Rosewater => self.rosewater,
            Hue::Pink => self.pink,
            Hue::Mauve => self.mauve,
            Hue::Red => self.red,
            Hue::Peach => self.peach,
            Hue::Yellow => self.yellow,
            Hue::Green => self.green,
            Hue::Teal => self.teal,
            Hue::Sky => self.sky,
            Hue::Blue => self.blue,
            Hue::Lavender => self.lavender,
            Hue::Text => self.text,
            Hue::Subtext => self.subtext1,
            Hue::Overlay => self.overlay1,
        }
    }
}

/// True when the terminal says it shows 24-bit color.
pub fn truecolor() -> bool {
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let term = std::env::var("TERM").unwrap_or_default();
    matches!(colorterm.as_str(), "truecolor" | "24bit")
        || term.ends_with("-direct")
        || ["kitty", "wezterm", "alacritty", "ghostty", "foot"]
            .iter()
            .any(|name| term.contains(name))
}

/// The terminal's color nearest to `r g b` among the 256, for a terminal without 24-bit
/// color.
pub fn nearest(r: u8, g: u8, b: u8) -> Color {
    Color::Indexed(nearest_256(r, g, b))
}

fn color(hex: u32, truecolor: bool) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    if truecolor {
        Color::Rgb(r, g, b)
    } else {
        Color::Indexed(nearest_256(r, g, b))
    }
}

/// The xterm color nearest to `r g b`, from the 6×6×6 cube or the gray ramp. The first 16
/// are left out, because each terminal theme sets them differently.
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let distance = |(x, y, z): (u8, u8, u8)| {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(x, r) + d(y, g) + d(z, b)
    };
    let level = |v: u8| {
        (0..6)
            .min_by_key(|&i| (i32::from(LEVELS[i]) - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (LEVELS[ri], LEVELS[gi], LEVELS[bi]);
    let cube_index = 16 + 36 * ri + 6 * gi + bi;
    let mean = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let step = (mean.saturating_sub(3) / 10).min(23) as u8;
    let gray = 8 + 10 * step;
    if distance((gray, gray, gray)) < distance(cube) {
        232 + step
    } else {
        cube_index as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_tints_mix_the_base_with_each_flavours_own_colours() {
        let dark = Palette::new(Theme::Dark, true);
        let light = Palette::new(Theme::Light, true);
        assert_eq!(dark.hunk, Color::Rgb(44, 50, 73));
        assert_eq!(dark.added, Color::Rgb(50, 60, 63));
        assert_eq!(dark.removed_word, Color::Rgb(107, 69, 90));
        assert_eq!(light.hunk, Color::Rgb(212, 223, 245));
        assert_eq!(light.removed, Color::Rgb(235, 207, 217));
        assert_eq!(light.added_word, Color::Rgb(176, 212, 172));
        assert_eq!(
            Palette::new(Theme::Light, false).added,
            nearest(213, 229, 215)
        );
    }

    #[test]
    fn the_nearest_of_256_takes_the_gray_ramp_for_grays_and_the_cube_for_hues() {
        assert_eq!(
            nearest_256(0x1e, 0x1e, 0x2e),
            235,
            "Mocha base is nearly gray"
        );
        assert_eq!(nearest_256(255, 0, 0), 196);
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(0xcd, 0xd6, 0xf4), 189);
    }

    #[test]
    fn every_color_an_option_can_name_is_in_the_palette() {
        let palette = Palette::new(Theme::Dark, true);
        for name in crate::stored::COLORS {
            assert!(palette.named(name).is_some(), "{name}");
        }
        assert_eq!(palette.named("grene"), None);
    }

    #[test]
    fn each_status_has_its_own_color_and_an_issue_status_that_of_its_move() {
        let palette = Palette::new(Theme::Dark, true);
        let status = crate::computed::Computed::default();
        let status = status.get("status").unwrap();
        let color = |id: &str| -> Color {
            let option = status.option(id).unwrap();
            palette.named(option.color.as_deref().unwrap()).unwrap()
        };
        let prs = ["not_reviewed", "review_requested", "changes_requested"];
        let prs = [&prs[..], &["author_responded", "reviewed"]].concat();
        for (i, a) in prs.iter().enumerate() {
            for b in &prs[i + 1..] {
                assert_ne!(color(a), color(b), "{a} and {b}");
            }
        }
        for option in status.options.iter() {
            if let Some(same) = &option.same_as {
                assert_eq!(color(&option.id), color(same), "{}", option.id);
            }
        }
    }
}
