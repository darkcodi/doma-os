//! The pixel letters inside a font file: each letter drawn by hand for one size, pixel by pixel ("strikes").
//!
//! The font of the interface has them for the sizes that Doma uses. They are drawn as they are, without smoothing. At a
//! scale of 200%, each of their pixels becomes four.

use std::ops::RangeInclusive;

use skrifa::{
    FontRef, GlyphId,
    bitmap::{BitmapData, BitmapFormat, BitmapStrike, BitmapStrikes},
};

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

/// One letter as a mask, with its place from where it stands on the line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PixelLetter {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub mask: Vec<u8>,
}

/// `None` if there is no such letter, or nothing to see in it.
pub(crate) fn letter(strike: &BitmapStrike, glyph: u32, times: u8) -> Option<PixelLetter> {
    let glyph = strike.get(GlyphId::new(glyph))?;
    let BitmapData::Mask(data) = &glyph.data else {
        return None;
    };
    let (width, height, times) = (
        glyph.width as usize,
        glyph.height as usize,
        usize::from(times),
    );
    let mut small = vec![0; width * height];
    data.decode_to_slice(glyph.width, glyph.height, &mut small)
        .ok()?;
    if small.iter().all(|covered| *covered == 0) {
        return None;
    }
    let mask = (0..height * times)
        .flat_map(|y| {
            let row = &small[y / times * width..][..width];
            row.iter()
                .flat_map(|covered| std::iter::repeat_n(*covered, times))
        })
        .collect();
    let times = times as i32;
    Some(PixelLetter {
        left: glyph.inner_bearing_x as i32 * times,
        top: -(glyph.inner_bearing_y as i32) * times,
        width: width as i32 * times,
        height: height as i32 * times,
        mask,
    })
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

    fn rows(letter: &PixelLetter) -> Vec<String> {
        let rows = letter.mask.chunks(letter.width as usize);
        rows.map(|row| {
            row.iter()
                .map(|on| if *on == 255 { '#' } else { '.' })
                .collect()
        })
        .collect()
    }

    #[test]
    fn a_letter_is_drawn_pixel_by_pixel() {
        let font = font("tahoma.ttf");
        let font = FontRef::new(&font).unwrap();
        let strike = find(&font, 12.0).unwrap();
        let glyph = |letter| {
            skrifa::MetadataProvider::charmap(&font)
                .map(letter)
                .unwrap()
        };
        let once = letter(&strike, glyph('e').to_u32(), 1).unwrap();
        assert_eq!((once.left, once.top), (0, -7));
        let drawn = [
            ".####.", "#....#", "#....#", "######", "#.....", "#....#", ".####.",
        ];
        assert_eq!(rows(&once), drawn);
        let twice = letter(&strike, glyph('e').to_u32(), 2).unwrap();
        assert_eq!((twice.left, twice.top), (0, -14));
        let doubled = rows(&once).into_iter().flat_map(|row| {
            let wide: String = row.chars().flat_map(|on| [on, on]).collect();
            [wide.clone(), wide]
        });
        assert_eq!(rows(&twice), doubled.collect::<Vec<_>>());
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
