//! Fits the letters of a font to whole pixels at one size.
//!
//! At 100% scale, a letter that stands between two pixels is blurred. Browsers and desktops therefore round the width
//! of each letter, and so did the browser in which the design was approved. Parley doesn't. But it takes widths from
//! the font, so here they are rounded in a copy of the font: how wide each letter is, and how much closer some pairs
//! stand. The drawings of the letters stay as they are.

/// The font with whole widths at this size in pixels. `None` if the file isn't a TrueType or OpenType font.
pub(crate) fn whole_pixels(mut font: Vec<u8>, pixels: f32) -> Option<Vec<u8>> {
    let units = f32::from(u16_at(&font, table(&font, b"head")? + 18)?);
    if units <= 0.0 || pixels <= 0.0 {
        return None;
    }
    let fit = |width: f32| (((width * pixels / units).round()) * units / pixels).round();
    let count = usize::from(u16_at(&font, table(&font, b"hhea")? + 34)?);
    let widths = table(&font, b"hmtx")?;
    for glyph in 0..count {
        let at = widths + glyph * 4;
        let width = fit(f32::from(u16_at(&font, at)?)).clamp(0.0, 65535.0) as u16;
        put(&mut font, at, width)?;
    }
    if let Some(start) = table(&font, b"GPOS") {
        for at in pair_distances(&font, start).unwrap_or_default() {
            let distance = fit(f32::from(u16_at(&font, at)? as i16));
            put(
                &mut font,
                at,
                (distance.clamp(-32768.0, 32767.0) as i16) as u16,
            )?;
        }
    }
    Some(font)
}

fn u16_at(font: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(font.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(font: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn put(font: &mut [u8], at: usize, value: u16) -> Option<()> {
    font.get_mut(at..at + 2)?
        .copy_from_slice(&value.to_be_bytes());
    Some(())
}

/// Where a table of the font begins.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<usize> {
    (0..usize::from(u16_at(font, 4)?))
        .map(|entry| 12 + entry * 16)
        .find(|at| font.get(*at..*at + 4) == Some(tag))
        .and_then(|at| u32_at(font, at + 8))
}

/// The places of all numbers that say how much closer or further apart two letters stand.
fn pair_distances(font: &[u8], gpos: usize) -> Option<Vec<usize>> {
    const PAIRS: u16 = 2;
    const EXTENSION: u16 = 9;
    let u16_at = |at| u16_at(font, at);
    let offset = |at| u16_at(at).map(usize::from);
    let mut places = Vec::new();
    let lookups = gpos + offset(gpos + 8)?;
    for lookup in 0..offset(lookups)? {
        let lookup = lookups + offset(lookups + 2 + lookup * 2)?;
        let kind = u16_at(lookup)?;
        for part in 0..offset(lookup + 4)? {
            let mut part = lookup + offset(lookup + 6 + part * 2)?;
            let mut kind = kind;
            if kind == EXTENSION {
                kind = u16_at(part + 2)?;
                part += u32_at(font, part + 4)?;
            }
            if kind == PAIRS {
                pairs(font, part, &mut places)?;
            }
        }
    }
    // Several places of a font can share the same numbers.
    places.sort_unstable();
    places.dedup();
    Some(places)
}

fn pairs(font: &[u8], part: usize, places: &mut Vec<usize>) -> Option<()> {
    const PLACE_X: u16 = 1;
    const PLACE_Y: u16 = 2;
    const WIDTH: u16 = 4;
    let number = |at| u16_at(font, at).map(usize::from);
    let (first, second) = (u16_at(font, part + 4)?, u16_at(font, part + 6)?);
    if first & WIDTH == 0 {
        return Some(());
    }
    let size = |format: u16| format.count_ones() as usize * 2;
    let both = size(first) + size(second);
    let before = size(first & (PLACE_X | PLACE_Y));
    match u16_at(font, part)? {
        // Pairs of single letters.
        1 => {
            for set in 0..number(part + 8)? {
                let set = part + number(part + 10 + set * 2)?;
                for pair in 0..number(set)? {
                    places.push(set + 2 + pair * (2 + both) + 2 + before);
                }
            }
        }
        // Pairs of groups of letters.
        2 => {
            let count = number(part + 12)? * number(part + 14)?;
            places.extend((0..count).map(|pair| part + 16 + pair * both + before));
        }
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use doma_look::{FontFile, Look, LookPlace};

    use super::*;

    fn regular() -> Vec<u8> {
        let place = LookPlace::find();
        place
            .fonts(Look::built_in())
            .into_iter()
            .map(|font| match font {
                FontFile::Path(path) => std::fs::read(path).unwrap(),
                FontFile::Bytes(bytes) => bytes.to_vec(),
            })
            .next()
            .unwrap()
    }

    #[test]
    fn every_letter_is_a_whole_number_of_pixels_wide() {
        let font = whole_pixels(regular(), 13.0).unwrap();
        let units = f32::from(u16_at(&font, table(&font, b"head").unwrap() + 18).unwrap());
        let count = u16_at(&font, table(&font, b"hhea").unwrap() + 34).unwrap();
        let widths = table(&font, b"hmtx").unwrap();
        for glyph in 0..usize::from(count) {
            let width = f32::from(u16_at(&font, widths + glyph * 4).unwrap()) * 13.0 / units;
            assert!((width - width.round()).abs() < 0.01, "{glyph}: {width}");
        }
    }

    #[test]
    fn pairs_stand_a_whole_number_of_pixels_closer() {
        let font = whole_pixels(regular(), 13.0).unwrap();
        let start = table(&font, b"GPOS").unwrap();
        let places = pair_distances(&font, start).unwrap();
        assert!(places.len() > 100);
        let closer = places
            .iter()
            .filter(|at| (u16_at(&font, **at).unwrap() as i16) < 0)
            .count();
        assert!(closer > 0);
    }

    #[test]
    fn something_else_than_a_font_is_refused() {
        assert_eq!(whole_pixels(b"not a font at all".to_vec(), 13.0), None);
        assert_eq!(whole_pixels(Vec::new(), 13.0), None);
        let mut cut = regular();
        cut.truncate(2000);
        assert_eq!(whole_pixels(cut, 13.0), None);
    }
}
