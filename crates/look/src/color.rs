use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, de};

/// A color in sRGB. The opacity isn't multiplied into the others.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::new(0, 0, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// The way pictures store it: red, green and blue multiplied with the opacity.
    pub fn premultiplied(self) -> [u8; 4] {
        let times = |c: u8| ((c as u32 * self.a as u32 + 127) / 255) as u8;
        [times(self.r), times(self.g), times(self.b), self.a]
    }

    /// The same color, this much as opaque.
    pub fn faded(self, by: f32) -> Color {
        Color {
            a: (self.a as f32 * by.clamp(0.0, 1.0)).round() as u8,
            ..self
        }
    }

    /// How well text in this color can be read on `ground`, from 1 to 21, as WCAG defines it. Both are opaque.
    pub fn contrast(self, ground: Color) -> f32 {
        fn light(c: Color) -> f32 {
            let part = |c: u8| {
                let c = c as f32 / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
        }
        let (a, b) = (light(self), light(ground));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)?;
        if self.a != 255 {
            write!(f, "{:02x}", self.a)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Color {
    type Err = String;

    fn from_str(text: &str) -> Result<Color, String> {
        let wrong = || {
            format!(
                "\"{text}\" is not a color. Write it like \"#0a246a\", or \"#0a246a80\" for half opaque"
            )
        };
        let digits = text.strip_prefix('#').ok_or_else(wrong)?;
        if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(wrong());
        }
        let value = u32::from_str_radix(digits, 16).map_err(|_| wrong())?;
        let [r, g, b, a] = if digits.len() == 6 {
            value << 8 | 0xff
        } else {
            value
        }
        .to_be_bytes();
        Ok(Color { r, g, b, a })
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        struct Visitor;
        impl de::Visitor<'_> for Visitor {
            type Value = Color;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a color such as \"#0a246a\" or \"@face\"")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Color, E> {
                text.parse().map_err(E::custom)
            }
        }
        d.deserialize_str(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_and_written() {
        assert_eq!("#ffca1c".parse(), Ok(Color::new(255, 202, 28, 255)));
        assert_eq!("#0000003d".parse(), Ok(Color::new(0, 0, 0, 0x3d)));
        assert_eq!(Color::new(1, 2, 3, 4).to_string(), "#01020304");
        assert_eq!(Color::new(255, 202, 28, 255).to_string(), "#ffca1c");
        for wrong in [
            "ffca1c", "#ffca1", "#ffca1c8", "#gggggg", "#+fca1c", "", "#", "red", "#ффф",
        ] {
            assert!(wrong.parse::<Color>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn opacity_is_multiplied_in() {
        assert_eq!(
            Color::new(255, 128, 0, 128).premultiplied(),
            [128, 64, 0, 128]
        );
        assert_eq!(Color::new(9, 8, 7, 255).premultiplied(), [9, 8, 7, 255]);
        assert_eq!(Color::new(9, 8, 7, 0).premultiplied(), [0, 0, 0, 0]);
        assert_eq!(Color::new(0, 0, 0, 255).faded(0.38).a, 97);
    }

    #[test]
    fn contrast_is_what_wcag_says() {
        let (black, white) = (Color::new(0, 0, 0, 255), Color::new(255, 255, 255, 255));
        assert_eq!(black.contrast(white).round(), 21.0);
        assert_eq!(white.contrast(white), 1.0);
    }
}
