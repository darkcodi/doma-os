//! Which colors the cells have.
//!
//! Programs know 16 colors by name and nothing of what is behind them. Yellow words can be read on black and not on white.
//! So each of the 16 is there twice, and what is behind a word decides which one it gets.

use alacritty_terminal::{
    term::color::Colors as Set,
    vte::ansi::{Color as Said, NamedColor, Rgb},
};
use doma_toolkit::{Color, Look, Paint};
use serde::{Deserialize, Serialize};

/// Black on white, as in every other window, or light on black.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ground {
    #[default]
    White,
    Black,
}

const ON_LIGHT: [Paint; 16] = [
    Paint::OnLightBlack,
    Paint::OnLightRed,
    Paint::OnLightGreen,
    Paint::OnLightYellow,
    Paint::OnLightBlue,
    Paint::OnLightMagenta,
    Paint::OnLightCyan,
    Paint::OnLightWhite,
    Paint::OnLightBrightBlack,
    Paint::OnLightBrightRed,
    Paint::OnLightBrightGreen,
    Paint::OnLightBrightYellow,
    Paint::OnLightBrightBlue,
    Paint::OnLightBrightMagenta,
    Paint::OnLightBrightCyan,
    Paint::OnLightBrightWhite,
];
const ON_DARK: [Paint; 16] = [
    Paint::OnDarkBlack,
    Paint::OnDarkRed,
    Paint::OnDarkGreen,
    Paint::OnDarkYellow,
    Paint::OnDarkBlue,
    Paint::OnDarkMagenta,
    Paint::OnDarkCyan,
    Paint::OnDarkWhite,
    Paint::OnDarkBrightBlack,
    Paint::OnDarkBrightRed,
    Paint::OnDarkBrightGreen,
    Paint::OnDarkBrightYellow,
    Paint::OnDarkBrightBlue,
    Paint::OnDarkBrightMagenta,
    Paint::OnDarkBrightCyan,
    Paint::OnDarkBrightWhite,
];
/// Behind words. White and the bright ones are as light as they say.
const BEHIND: [Paint; 16] = [
    Paint::OnLightBlack,
    Paint::OnLightRed,
    Paint::BehindGreen,
    Paint::BehindYellow,
    Paint::OnLightBlue,
    Paint::OnLightMagenta,
    Paint::BehindCyan,
    Paint::OnDarkWhite,
    Paint::OnDarkBrightBlack,
    Paint::OnDarkRed,
    Paint::OnDarkGreen,
    Paint::OnDarkYellow,
    Paint::OnDarkBlue,
    Paint::OnDarkMagenta,
    Paint::OnDarkCyan,
    Paint::OnDarkBrightWhite,
];

/// All colors, ready to be looked up for thousands of cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub ground: Color,
    pub ink: Color,
    pub select: Color,
    pub select_ink: Color,
    pub found: Color,
    pub found_now: Color,
    pub found_ink: Color,
    on_light: [Color; 16],
    on_dark: [Color; 16],
    behind: [Color; 16],
    /// The colors from 16 on, for words on the usual ground.
    more: Vec<Color>,
}

impl Palette {
    pub fn new(ground: Ground, look: &Look) -> Palette {
        let colors = |names: [Paint; 16]| names.map(|name| look.color(name));
        let (ground, ink) = match ground {
            Ground::White => (Paint::Doc, Paint::Ink),
            Ground::Black => (Paint::OnDarkBlack, Paint::OnDarkWhite),
        };
        let (ground, ink) = (look.color(ground), look.color(ink));
        Palette {
            ground,
            ink,
            select: look.color(Paint::Select),
            select_ink: look.color(Paint::SelectInk),
            found: look.color(Paint::Found),
            found_now: look.color(Paint::FoundNow),
            found_ink: look.color(Paint::FoundInk),
            on_light: colors(ON_LIGHT),
            on_dark: colors(ON_DARK),
            behind: colors(BEHIND),
            more: (16..=255)
                .map(|at| readable(numbered(at), ground, ink))
                .collect(),
        }
    }

    /// With what a program has set for itself.
    pub fn usual(&self, set: &Set) -> (Color, Color) {
        let own = |name: NamedColor, usual| set[name].map_or(usual, color);
        (
            own(NamedColor::Foreground, self.ink),
            own(NamedColor::Background, self.ground),
        )
    }

    pub fn behind(&self, said: Said, usual: Color, set: &Set) -> Color {
        match said {
            Said::Spec(rgb) => color(rgb),
            Said::Indexed(at) => match (set[usize::from(at)], at) {
                (Some(own), _) => color(own),
                (None, 0..=15) => self.behind[usize::from(at)],
                (None, _) => numbered(at),
            },
            Said::Named(name) => match name as usize {
                at @ 0..=15 => set[at].map_or(self.behind[at], color),
                at if at == NamedColor::Foreground as usize => self.usual(set).0,
                _ => usual,
            },
        }
    }

    pub fn ink(&self, said: Said, ground: Color, usual: (Color, Color), set: &Set) -> Color {
        let named = |at: usize| match set[at] {
            Some(own) => color(own),
            // What is called white is a light grey, and too dark for a ground in the middle.
            None if at == 7 && is_dark(ground) && self.on_dark[7].contrast(ground) < 3.0 => {
                self.on_dark[15]
            }
            None if is_dark(ground) => self.on_dark[at],
            None => self.on_light[at],
        };
        match said {
            Said::Spec(rgb) => color(rgb),
            Said::Indexed(at @ 0..=15) => named(at.into()),
            Said::Indexed(at) => match set[usize::from(at)] {
                Some(own) => color(own),
                None if ground == self.ground => self.more[usize::from(at) - 16],
                None => numbered(at),
            },
            Said::Named(name) => match name as usize {
                at @ 0..=15 => named(at),
                at if at == NamedColor::Background as usize => usual.1,
                at if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                    .contains(&at) =>
                {
                    named(at - NamedColor::DimBlack as usize)
                }
                // The usual ink on a ground that hides it, such as black words where only the ground was set.
                _ if usual == (self.ink, self.ground)
                    && ground != self.ground
                    && self.ink.contrast(ground) < 4.5 =>
                {
                    if is_dark(ground) {
                        self.on_dark[15]
                    } else {
                        self.on_light[0]
                    }
                }
                _ => usual.0,
            },
        }
    }

    /// What a program hears that asks for a color by its number.
    pub fn answer(&self, index: usize) -> Rgb {
        let own = match index {
            0..=15 if is_dark(self.ground) => self.on_dark[index],
            0..=15 => self.on_light[index],
            16..=255 => numbered(index as u8),
            at if at == NamedColor::Background as usize => self.ground,
            _ => self.ink,
        };
        Rgb {
            r: own.r,
            g: own.g,
            b: own.b,
        }
    }
}

fn color(rgb: Rgb) -> Color {
    Color::new(rgb.r, rgb.g, rgb.b, 255)
}

/// The colors from 16 on, which are the same everywhere: a cube, and then greys.
fn numbered(at: u8) -> Color {
    if at >= 232 {
        let grey = 8 + 10 * (at - 232);
        return Color::new(grey, grey, grey, 255);
    }
    let step = |by: u8| match at.saturating_sub(16) / by % 6 {
        0 => 0,
        part => 55 + 40 * part,
    };
    Color::new(step(36), step(6), step(1), 255)
}

fn is_dark(color: Color) -> bool {
    2 * u32::from(color.r) + 5 * u32::from(color.g) + u32::from(color.b) < 8 * 128
}

pub fn mixed(one: Color, other: Color, part: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part).round() as u8;
    Color::new(
        mix(one.r, other.r),
        mix(one.g, other.g),
        mix(one.b, other.b),
        255,
    )
}

/// Many programs pick a pale yellow and never see it on white. It keeps its hue, and gets as much darker as it takes.
fn readable(own: Color, ground: Color, ink: Color) -> Color {
    const LEAST: f32 = 2.5;
    let steps = (0..=10).map(|step| mixed(own, ink, step as f32 / 10.0));
    steps
        .into_iter()
        .find(|color| color.contrast(ground) >= LEAST)
        .unwrap_or(ink)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palettes() -> [Palette; 2] {
        [Ground::White, Ground::Black].map(|ground| Palette::new(ground, Look::built_in()))
    }

    #[test]
    fn all_named_colors_can_be_read_on_both_grounds() {
        let set = Set::default();
        for palette in palettes() {
            let usual = palette.usual(&set);
            let hidden = if is_dark(palette.ground) { 0 } else { 99 };
            for at in (0..=255).filter(|at| *at != hidden && *at != 16 && !(232..=236).contains(at))
            {
                let ink = palette.ink(Said::Indexed(at), palette.ground, usual, &set);
                assert!(
                    ink.contrast(palette.ground) > 2.4,
                    "{at} on {:?}",
                    palette.ground
                );
            }
        }
    }

    #[test]
    fn words_on_a_colored_ground_can_be_read_too() {
        let set = Set::default();
        for palette in palettes() {
            let usual = palette.usual(&set);
            for ground in 0..=7u8 {
                let behind = palette.behind(Said::Indexed(ground), usual.1, &set);
                let plain = Said::Named(NamedColor::Foreground);
                let bright = Said::Indexed(if ground == 7 { 0 } else { 15 });
                // Programs put black on these, such as `htop` in its headings.
                let black = Said::Indexed(if matches!(ground, 2 | 3 | 6 | 7) {
                    0
                } else {
                    15
                });
                let white = Said::Indexed(if ground == 7 { 0 } else { 7 });
                for (ink, least) in [(plain, 4.0), (bright, 4.0), (black, 4.0), (white, 3.0)] {
                    let ink = palette.ink(ink, behind, usual, &set);
                    assert!(
                        ink.contrast(behind) > least,
                        "{ink:?} on {ground}: {behind:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_a_program_sets_counts() {
        let [palette, _] = palettes();
        let mut set = Set::default();
        let pink = Rgb {
            r: 250,
            g: 180,
            b: 200,
        };
        set[NamedColor::Background] = Some(pink);
        set[2] = Some(pink);
        let usual = palette.usual(&set);
        assert_eq!(usual.1, color(pink));
        assert_eq!(
            palette.ink(Said::Indexed(2), usual.1, usual, &set),
            color(pink)
        );
        let exact = Said::Spec(Rgb {
            r: 255,
            g: 255,
            b: 250,
        });
        assert_eq!(
            palette.ink(exact, palette.ground, usual, &set),
            Color::new(255, 255, 250, 255)
        );
    }

    #[test]
    fn the_cube_is_the_one_that_everybody_has() {
        assert_eq!(numbered(16), Color::new(0, 0, 0, 255));
        assert_eq!(numbered(196), Color::new(255, 0, 0, 255));
        assert_eq!(numbered(110), Color::new(135, 175, 215, 255));
        assert_eq!(numbered(255), Color::new(238, 238, 238, 255));
    }
}
