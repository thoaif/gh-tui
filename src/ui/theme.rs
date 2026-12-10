//! Catppuccin colors, and the glyph and color of each status.
//!
//! Each status has its own color and its own glyph, and its name is printed beside it.
//! The colors alone do not hold up for color-blind readers (no five hues do), so the
//! glyph and the name carry the status as well.

use ratatui::style::Color;

use crate::config::Theme;
use crate::plugins::Hue;
use crate::records::Verdict;
use crate::rules::{IssueStatus, Status};

/// The glyph of "needs reading": half read.
pub const READING_GLYPH: &str = "◐";
/// The glyph of a quiet issue: a clock. Not `◌`, which means checks are running.
pub const QUIET_GLYPH: &str = "◷";

/// True for the glyph of a status, "needs reading" or "quiet". A plugin's mark may not be
/// one, so that a mark is never taken for a status.
pub fn is_status_glyph(c: char) -> bool {
    Status::ALL
        .into_iter()
        .map(glyph)
        .chain(IssueStatus::ALL.into_iter().map(issue_glyph))
        .chain([READING_GLYPH, QUIET_GLYPH])
        .any(|glyph| glyph.chars().eq([c]))
}

/// The glyph of the pull request status that means the same move.
pub fn issue_glyph(status: IssueStatus) -> &'static str {
    glyph(same_move(status))
}

/// The pull request status whose glyph, color and key an issue status borrows: ○ still
/// means nobody has acted, and ▲ that the other side has the next move.
fn same_move(status: IssueStatus) -> Status {
    match status {
        IssueStatus::New => Status::NotReviewed,
        IssueStatus::Assigned => Status::ReviewRequested,
        IssueStatus::Answered => Status::ChangesRequested,
        IssueStatus::NeedsReply => Status::ReviewAddressed,
        IssueStatus::FixOpen => Status::Reviewed,
    }
}

/// A ring, a disc, a triangle, a diamond or a tick, as the egui build drew them.
pub fn glyph(status: Status) -> &'static str {
    match status {
        Status::NotReviewed => "○",
        Status::ReviewRequested => "●",
        Status::ChangesRequested => "▲",
        Status::ReviewAddressed => "◆",
        Status::Reviewed => "✓",
    }
}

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
        }
    }

    pub fn status(&self, status: Status) -> Color {
        match status {
            Status::NotReviewed => self.overlay2,
            Status::ReviewRequested => self.blue,
            Status::ChangesRequested => self.peach,
            Status::ReviewAddressed => self.mauve,
            Status::Reviewed => self.green,
        }
    }

    pub fn issue_status(&self, status: IssueStatus) -> Color {
        self.status(same_move(status))
    }

    pub fn verdict(&self, verdict: Verdict) -> Color {
        match verdict {
            Verdict::Nothing => self.green,
            Verdict::Something => self.peach,
            Verdict::Blocking => self.red,
        }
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
    fn every_status_has_its_own_glyph_and_color() {
        let palette = Palette::new(Theme::Dark, true);
        for (i, a) in Status::ALL.into_iter().enumerate() {
            for b in Status::ALL.into_iter().skip(i + 1) {
                assert_ne!(glyph(a), glyph(b));
                assert_ne!(palette.status(a), palette.status(b));
            }
            assert!(is_status_glyph(glyph(a).chars().next().unwrap()));
        }
        assert!(is_status_glyph('◐'));
        assert!(is_status_glyph('◷'));
        assert!(!is_status_glyph('»'));
        assert!(
            !is_status_glyph('◌'),
            "running checks are not a status, and quiet is not ◌"
        );
    }

    #[test]
    fn each_issue_status_borrows_a_different_pull_request_status() {
        let palette = Palette::new(Theme::Dark, true);
        for (i, a) in IssueStatus::ALL.into_iter().enumerate() {
            for b in IssueStatus::ALL.into_iter().skip(i + 1) {
                assert_ne!(issue_glyph(a), issue_glyph(b));
                assert_ne!(palette.issue_status(a), palette.issue_status(b));
            }
        }
        assert_eq!(issue_glyph(IssueStatus::New), "○");
        assert_eq!(issue_glyph(IssueStatus::FixOpen), "✓");
    }
}
