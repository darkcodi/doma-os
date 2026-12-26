//! The pixel letters inside a font file: each letter drawn by hand for one size, pixel by pixel ("strikes").
//!
//! The font of the interface has them for the sizes that Doma uses. They are drawn as they are, without smoothing. At a
//! scale of 200%, each of their pixels becomes four.

use std::ops::RangeInclusive;

use skrifa::{
    FontRef, GlyphId,
    bitmap::{BitmapData, BitmapFormat, BitmapStrike, BitmapStrikes},
};

use crate::glyphs::{Letter, Pixels};

/// The sizes at which pixel letters are used, in pixels. Smaller and larger ones look better smooth.
const SIZES: RangeInclusive<f32> = 11.0..=16.0;

/// How many pixels of the screen a pixel of a letter is wide and high at this scale. `None` between whole scales, where
/// letters are smooth.
pub(crate) fn times(scale: f32) -> Option<u8> {
    (scale.fract() == 0.0 && (1.0..=8.0).contains(&scale)).then_some(scale as u8)
}

/// The pixel letters of a size, if the font has them.
pub(crate) fn find<'a>(font: &FontRef<'a>, pixels: f32) -> Option<BitmapStrike<'a>> {
    if !SIZES.contains(&pixels) {
        return None;
    }
    BitmapStrikes::with_format(font, BitmapFormat::Ebdt)?
        .iter()
        .find(|strike| strike.ppem() == pixels)
}

/// `None` if there is no such letter in pixels, and nothing in it if there is nothing to see.
pub(crate) fn letter(strike: &BitmapStrike, glyph: u32) -> Option<Option<Letter>> {
    let glyph = strike.get(GlyphId::new(glyph))?;
    let BitmapData::Mask(data) = &glyph.data else {
        return None;
    };
    let mut mask = vec![0; (glyph.width * glyph.height) as usize];
    data.decode_to_slice(glyph.width, glyph.height, &mut mask)
        .ok()?;
    let visible = mask.iter().any(|covered| *covered > 0);
    Some(visible.then(|| Letter {
        left: glyph.inner_bearing_x as i32,
        top: -(glyph.inner_bearing_y as i32),
        width: glyph.width as i32,
        height: glyph.height as i32,
        pixels: Pixels::Mask(mask),
    }))
}

#[cfg(test)]
mod tests {
    use doma_look::{FontFile, Look, LookPlace};

    use super::*;

    fn font(name: &str) -> Vec<u8> {
        let mut look = Look::built_in().clone();
        look.font.files = vec![name.into()];
        match LookPlace::find().fonts(&look).swap_remove(0) {
            FontFile::Path(path) => std::fs::read(path).unwrap(),
            FontFile::Bytes(bytes) => bytes.to_vec(),
        }
    }

    #[test]
    fn only_some_sizes_and_whole_scales_have_pixel_letters() {
        for name in ["tahoma.ttf", "tahomabd.ttf"] {
            let font = font(name);
            let font = FontRef::new(&font).unwrap();
            let sizes = (6..30).filter(|size| find(&font, *size as f32).is_some());
            assert_eq!(sizes.collect::<Vec<i32>>(), [11, 12, 13, 15, 16], "{name}");
        }
        assert_eq!(
            [1.0, 1.25, 1.5, 2.0, 3.0].map(times),
            [Some(1), None, None, Some(2), Some(3)]
        );
    }
}
