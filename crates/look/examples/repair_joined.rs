//! Repairs two letters in the bold weight of the free Tahoma of the Wine project: the joined "fi" and "fl", which have the
//! thin drawings of the normal weight there. They become the bold "f" with the bold "i" or "l" beside it, as wide as before.
//! This makes `tahomabd.ttf` out of the file that Wine has in its folder `fonts`:
//!
//! ```sh
//! cargo run -p doma-look --example repair_joined -- wine/fonts/tahomabd.ttf crates/look/assets/fonts/tahomabd.ttf
//! ```
//!
//! The pixel letters for small sizes stay as they are. The bold weight has none of these two for 12 pixels and more, and smooth
//! ones would stand out. So both are joined only for whoever asks.

mod wine;

use skrifa::{
    GlyphId,
    raw::{FontRef, TableProvider},
};
use wine::{ALWAYS, Result, WHEN_ASKED, glyph, renamed, replaced};

/// The file of Wine that this was written for.
const WINE: &str = "287d63199b931de89a76ea80551df50f74dba9a9a800034f4eb584887684d272";

/// The joined letters, and what stands in them after the f.
const JOINED: [(char, char); 2] = [('\u{fb01}', 'i'), ('\u{fb02}', 'l')];

fn main() -> Result<()> {
    wine::repair(WINE, repaired)
}

fn repaired(file: &[u8]) -> Result<Vec<u8>> {
    let mut file = file.to_vec();
    for (joined, second) in JOINED {
        let font = FontRef::new(&file)?;
        let [joined, first, second] = [joined, 'f', second].map(|letter| glyph(&font, letter));
        let widths = font.hmtx()?;
        let width = |glyph| widths.advance(glyph).ok_or("a letter has no width");
        // The second letter ends where the joined one does, so that this one keeps its width.
        let right = width(joined)? as i16 - width(second)? as i16;
        let (drawing, left) = beside(&font, first, second, right)?;
        file = replaced(&file, joined, &drawing, left);
    }
    Ok(renamed(&file, ALWAYS, WHEN_ASKED))
}

/// How far a letter reaches: left, bottom, right, top.
fn edges(font: &FontRef, glyph: GlyphId) -> Result<[i16; 4]> {
    let drawing = font.loca(None)?.get_glyf(glyph, &font.glyf()?)?;
    let drawing = drawing.ok_or("this letter has nothing to see")?;
    Ok([
        drawing.x_min(),
        drawing.y_min(),
        drawing.x_max(),
        drawing.y_max(),
    ])
}

/// Two letters as one, the second one moved to the right, as it stands in the table `glyf`. And how much room is before it.
fn beside(font: &FontRef, first: GlyphId, second: GlyphId, right: i16) -> Result<(Vec<u8>, i16)> {
    let ([left, low, _, high], [_, low2, end, high2]) = (edges(font, first)?, edges(font, second)?);
    // Numbers of two bytes say how far a part moves, and with MORE, another part follows. Another flag would round the way to
    // whole pixels. It is left out, or the "i" could come too close to the "f" at some sizes and leave its width at others.
    const MOVED: i16 = 1 | 2;
    const MORE: i16 = 32;
    let [first, second] = [first, second].map(|glyph| glyph.to_u32() as i16);
    // -1 stands for a letter that has parts and no outlines of its own. The 0 at the end fills it up to four bytes.
    let edges = [left, low.min(low2), right + end, high.max(high2)];
    let parts = [MOVED | MORE, first, 0, 0, MOVED, second, right, 0];
    let words = [&[-1], &edges[..], &parts, &[0]].concat();
    let bytes = words.into_iter().flat_map(i16::to_be_bytes);
    Ok((bytes.collect(), left))
}

#[cfg(test)]
mod tests {
    use skrifa::{
        MetadataProvider,
        instance::{LocationRef, Size},
        outline::pen::PathElement,
    };

    use super::*;
    use crate::wine::{from_hex, joins_latin_letters_only_when_asked, sha256};

    const OURS: &[u8] = include_bytes!("../assets/fonts/tahomabd.ttf");

    /// "fi" and "fl" of Wine, as they stand in its file. The room before both.
    const OLD: ([&str; 2], i16) = (
        [
            "\
            0002001d0000043806140003001900000115333519012311211123112335333510213315232207061d01037fb9b9fe07\
            b9b0b00160b9b06327260614ebebfe4cfba003d1fc2f03d18f4e0166992a296563000000",
            "\
            0001001d000004380614001600000121112311212207061d0121152111231123353335343602380200b9feb763272601\
            2ffed1b9b0b0b00614f9ec057b2a2965638ffc2f03d18f4ebaac0000",
        ],
        29,
    );

    /// The lines and curves of a letter, moved to the right.
    fn outline(font: &FontRef, letter: char, right: f32) -> Vec<PathElement> {
        let mut path = Vec::new();
        let drawing = font.outline_glyphs().get(glyph(font, letter)).unwrap();
        drawing.draw(Size::unscaled(), &mut path).unwrap();
        for step in &mut path {
            match step {
                PathElement::MoveTo { x, .. } | PathElement::LineTo { x, .. } => *x += right,
                PathElement::QuadTo { cx0, x, .. } => (*cx0, *x) = (*cx0 + right, *x + right),
                PathElement::CurveTo { .. } => panic!("this kind of font has none"),
                PathElement::Close => {}
            }
        }
        path
    }

    #[test]
    fn joined_letters_are_the_bold_ones_beside_each_other() {
        let font = FontRef::new(OURS).unwrap();
        let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        for ((joined, second), (wide, right)) in JOINED.into_iter().zip([(1387, 769), (1402, 784)])
        {
            let both = [
                outline(&font, 'f', 0.0),
                outline(&font, second, right as f32),
            ];
            assert_eq!(outline(&font, joined, 0.0), both.concat(), "{joined}");

            let glyph = |letter| glyph(&font, letter);
            let [f, last] = ['f', second].map(|letter| edges(&font, glyph(letter)).unwrap());
            assert!(f[2] + 100 < last[0] + right, "there is room between them");
            let whole = [f[0], 0, last[2] + right, f[3]];
            assert_eq!(edges(&font, glyph(joined)).unwrap(), whole);
            assert_eq!(metrics.advance_width(glyph(joined)), Some(wide as f32));
            assert_eq!(metrics.left_side_bearing(glyph(joined)), Some(f[0] as f32));
        }
    }

    /// Our file with the two old letters and the old name of the rule for them.
    fn wine() -> Vec<u8> {
        let font = FontRef::new(OURS).unwrap();
        let mut file = renamed(OURS, WHEN_ASKED, ALWAYS);
        for ((joined, _), old) in JOINED.into_iter().zip(OLD.0) {
            file = replaced(&file, glyph(&font, joined), &from_hex(old), OLD.1);
        }
        file
    }

    /// Byte by byte, this is the file of Wine again. So nothing else in it is different.
    #[test]
    fn only_two_letters_and_one_rule_are_different_from_the_file_of_wine() {
        assert_eq!(sha256(&wine()), WINE);
        assert!(repaired(&wine()).unwrap() == OURS, "it can be made again");
    }

    #[test]
    fn latin_letters_are_joined_only_when_asked_and_arabic_ones_as_before() {
        joins_latin_letters_only_when_asked(OURS, &wine());
    }
}
