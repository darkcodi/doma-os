//! Repairs the 9 in the free Tahoma of the Wine project, whose bowl is too small and ends in a thick hook. The 9 becomes
//! the 6, turned upside down in its place. This makes `tahoma.ttf` out of the file that Wine has in its folder `fonts`:
//!
//! ```sh
//! cargo run -p doma-look --example repair_nine -- wine/fonts/tahoma.ttf crates/look/assets/fonts/tahoma.ttf
//! ```
//!
//! The pixel letters for small sizes are well drawn and stay. Like `repair_joined`, which is for the bold weight, it also has
//! "fi" and "fl" joined only for whoever asks.

mod wine;

use std::error::Error;

use skrifa::{
    GlyphId,
    raw::{FontRef, TableProvider, tables::glyf::Glyph},
};
use wine::{ALWAYS, WHEN_ASKED, glyph, renamed, replaced};

/// The file of Wine that this was written for.
const WINE: &str = "f1e0bfc7e7102145f2416fdc19e375fe61d0038910dcf4e8c07750aaaeb8e801";

fn main() -> Result<(), Box<dyn Error>> {
    wine::repair(WINE, repaired)
}

fn repaired(file: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let font = FontRef::new(file)?;
    let (six, nine) = (glyph(&font, '6'), glyph(&font, '9'));
    let widths = font.hmtx()?;
    let width = widths.advance(six).ok_or("the 6 has no width")? as i16;
    if widths.advance(nine) != widths.advance(six) {
        return Err("the 6 and the 9 aren't equally wide".into());
    }
    let shape = turned(&shape(&font, six)?, width);
    let file = replaced(file, nine, &written(&shape), shape.edges[0]);
    Ok(renamed(&file, ALWAYS, WHEN_ASKED))
}

#[derive(Debug, PartialEq)]
struct Shape {
    /// How far the letter reaches: left, bottom, right, top. Points beside a curve can lie outside of that.
    edges: [i16; 4],
    /// The points of each outline: x, y, and whether the line goes through it.
    outlines: Vec<Vec<(i16, i16, bool)>>,
}

fn shape(font: &FontRef, glyph: GlyphId) -> Result<Shape, Box<dyn Error>> {
    let Some(Glyph::Simple(simple)) = font.loca(None)?.get_glyf(glyph, &font.glyf()?)? else {
        return Err("this letter has no outlines of its own".into());
    };
    let mut points = simple.points().map(|p| (p.x, p.y, p.on_curve));
    let mut start = 0;
    let outlines = simple.end_pts_of_contours().iter().map(|end| {
        let outline = points.by_ref().take(end.get() as usize + 1 - start);
        start = end.get() as usize + 1;
        outline.collect()
    });
    Ok(Shape {
        edges: [
            simple.x_min(),
            simple.y_min(),
            simple.x_max(),
            simple.y_max(),
        ],
        outlines: outlines.collect(),
    })
}

/// Turned by 180 degrees: top and bottom stay where they are, and the room to the left and right changes places. The
/// points keep their order, because a turn doesn't change which side of a line is inside.
fn turned(shape: &Shape, width: i16) -> Shape {
    let [left, bottom, right, top] = shape.edges;
    let turn = |&(x, y, on): &(i16, i16, bool)| (width - x, bottom + top - y, on);
    let outlines = shape.outlines.iter();
    Shape {
        edges: [width - right, bottom, width - left, top],
        outlines: outlines.map(|o| o.iter().map(turn).collect()).collect(),
    }
}

/// A letter as it stands in the table `glyf`, without instructions.
fn written(shape: &Shape) -> Vec<u8> {
    let points = || shape.outlines.iter().flatten();
    let mut bytes = (shape.outlines.len() as i16).to_be_bytes().to_vec();
    bytes.extend(shape.edges.iter().flat_map(|edge| edge.to_be_bytes()));
    let mut end = 0;
    for outline in &shape.outlines {
        end += outline.len() as u16;
        bytes.extend((end - 1).to_be_bytes());
    }
    bytes.extend([0, 0]);

    // Every number is the way from the point before. Short ways take one byte, and their direction is in the flag.
    let mut flags: Vec<u8> = points().map(|p| p.2 as u8).collect();
    let mut ways = Vec::new();
    for (all, short, same) in [
        (points().map(|p| p.0).collect::<Vec<_>>(), 0x02, 0x10),
        (points().map(|p| p.1).collect(), 0x04, 0x20),
    ] {
        let mut before = 0;
        for (at, flag) in all.into_iter().zip(&mut flags) {
            let way = at - before;
            before = at;
            match (way, u8::try_from(way.unsigned_abs())) {
                (0, _) => *flag |= same,
                (_, Ok(way_short)) => {
                    *flag |= short | if way > 0 { same } else { 0 };
                    ways.push(way_short);
                }
                _ => ways.extend(way.to_be_bytes()),
            }
        }
    }
    bytes.extend(flags);
    bytes.extend(ways);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wine::{from_hex, joins_latin_letters_only_when_asked, sha256};

    const OURS: &[u8] = include_bytes!("../assets/fonts/tahoma.ttf");

    /// The 9 of Wine, as it stands in its file, and the room before it.
    const OLD: (&str, i16) = (
        "\
        00020078ffe3043a05ef002d003f000037331e0136373e013736270e0423222e03373e06333216171602070e01070e02\
        2e02012e030e020706070617163332373686e5328c953b3129171d10042f2b465d364b937c592510040c202a4a5b8750\
        b2db362f0d34155f2e45a49893704b02b5042d4252534d3a10440f124c4a7b6e4a4bfc452845574a6f788a69032d1f28\
        152a526e9351162b4a3e462f20acada0fe58a33fca2e4748032c506803c73a552b15030e160b35667c59575353000000",
        120,
    );

    #[test]
    fn the_nine_is_the_six_upside_down() {
        let font = FontRef::new(OURS).unwrap();
        let [six, nine] = ['6', '9'].map(|digit| shape(&font, glyph(&font, digit)).unwrap());
        assert_eq!(nine, turned(&six, 1118));
        assert_eq!(six.edges, [95, -31, 1053, 1495]);
        assert_eq!(nine.edges, [65, -31, 1023, 1495]);
        // Where the 6 ends at the top, and the 9 at the bottom.
        assert_eq!(six.outlines[0][0], (924, 1495, true));
        assert_eq!(nine.outlines[0][0], (194, -31, true));
        let widths = font.hmtx().unwrap();
        let nine = glyph(&font, '9');
        assert_eq!(widths.advance(nine), Some(1118));
        assert_eq!(widths.side_bearing(nine), Some(65));
    }

    /// Our file with the old 9 and the old name of the rule for "fi" and "fl".
    fn wine() -> Vec<u8> {
        let nine = glyph(&FontRef::new(OURS).unwrap(), '9');
        let file = replaced(OURS, nine, &from_hex(OLD.0), OLD.1);
        renamed(&file, WHEN_ASKED, ALWAYS)
    }

    /// Byte by byte, this is the file of Wine again. So nothing else in it is different.
    #[test]
    fn only_the_nine_and_one_rule_are_different_from_the_file_of_wine() {
        assert_eq!(sha256(&wine()), WINE);
        assert!(repaired(&wine()).unwrap() == OURS, "it can be made again");
    }

    #[test]
    fn latin_letters_are_joined_only_when_asked_and_arabic_ones_as_before() {
        joins_latin_letters_only_when_asked(OURS, &wine());
    }
}
