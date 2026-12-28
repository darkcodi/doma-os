//! Repairs the 9 in the free Tahoma of the Wine project, whose bowl is too small and ends in a thick hook. The 9 becomes
//! the 6, turned upside down in its place. This makes `tahoma.ttf` out of the file that Wine has in its folder `fonts`:
//!
//! ```sh
//! cargo run -p doma-look --example repair_nine -- wine/fonts/tahoma.ttf crates/look/assets/fonts/tahoma.ttf
//! ```
//!
//! The pixel letters for small sizes are well drawn and stay, and so does the bold weight.

use std::error::Error;

use sha2::{Digest, Sha256};
use skrifa::{
    GlyphId, MetadataProvider,
    raw::{FontRef, TableProvider, tables::glyf::Glyph},
};

/// The file of Wine that this was written for, as `sha256sum` prints it.
const WINE: &str = "f1e0bfc7e7102145f2416fdc19e375fe61d0038910dcf4e8c07750aaaeb8e801";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        return Err("name the font of Wine and the file to write".into());
    };
    let font = std::fs::read(from)?;
    if sha256(&font) != WINE {
        return Err("this isn't the file of Wine that this program knows".into());
    }
    std::fs::write(to, repaired(&font)?)?;
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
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
    Ok(replaced(file, nine, &written(&shape), shape.edges[0]))
}

fn glyph(font: &FontRef, letter: char) -> GlyphId {
    font.charmap().map(letter).expect("every font has digits")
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

/// The same font with another drawing for one letter. `left` is the room before it.
fn replaced(file: &[u8], glyph: GlyphId, drawing: &[u8], left: i16) -> Vec<u8> {
    let mut tables = tables(file);
    let mut table = |name: &[u8; 4]| {
        let found = tables.iter().position(|(tag, _)| tag == name);
        std::mem::take(&mut tables[found.expect("every font has this table")].1)
    };
    let (mut head, mut places) = (table(b"head"), table(b"loca"));
    let (mut drawings, mut widths) = (table(b"glyf"), table(b"hmtx"));
    let glyph = glyph.to_u32() as usize;

    assert_eq!(head[50..52], [0, 0], "places of two bytes, in steps of two");
    let place = |at: &[u8]| u16::from_be_bytes([at[0], at[1]]) as usize * 2;
    let (start, end) = (place(&places[glyph * 2..]), place(&places[glyph * 2 + 2..]));
    drawings.splice(start..end, drawing.iter().copied());
    for later in places[glyph * 2 + 2..].as_chunks_mut::<2>().0 {
        let moved = (place(later) + drawing.len() - (end - start)) / 2;
        *later = (moved as u16).to_be_bytes();
    }
    widths[glyph * 4 + 2..][..2].copy_from_slice(&left.to_be_bytes());
    head[8..12].fill(0);
    for (name, changed) in [
        (b"head", head),
        (b"loca", places),
        (b"glyf", drawings),
        (b"hmtx", widths),
    ] {
        let found = tables.iter_mut().find(|(tag, _)| tag == name);
        found.expect("it was there before").1 = changed;
    }
    put_together(&file[..12], &tables)
}

type Table = ([u8; 4], Vec<u8>);

fn number(bytes: &[u8]) -> u32 {
    let mut four = [0; 4];
    four[..bytes.len()].copy_from_slice(bytes);
    u32::from_be_bytes(four)
}

/// The tables of a font, in the order in which they stand in the file.
fn tables(file: &[u8]) -> Vec<Table> {
    let count = u16::from_be_bytes([file[4], file[5]]) as usize;
    let mut list: Vec<_> = file[12..].as_chunks::<16>().0.iter().take(count).collect();
    list.sort_by_key(|entry| number(&entry[8..12]));
    list.iter()
        .map(|entry| {
            let [start, length] = [8, 12].map(|at| number(&entry[at..at + 4]) as usize);
            let tag = entry[..4].try_into().expect("four bytes");
            (tag, file[start..start + length].to_vec())
        })
        .collect()
}

fn sum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).map(number).fold(0, u32::wrapping_add)
}

fn put_together(start: &[u8], tables: &[Table]) -> Vec<u8> {
    let first = start.len() + tables.len() * 16;
    let (mut list, mut body, mut head) = (Vec::new(), Vec::new(), 0);
    for (tag, bytes) in tables {
        let at = first + body.len();
        if tag == b"head" {
            head = at;
        }
        let numbers = [sum(bytes), at as u32, bytes.len() as u32];
        list.push((tag, numbers.map(u32::to_be_bytes).concat()));
        body.extend(bytes);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    list.sort();
    let mut file = start.to_vec();
    for (tag, numbers) in list {
        file.extend(tag);
        file.extend(numbers);
    }
    file.extend(body);
    // This number makes the sum of the whole file the same for every font.
    let rest = 0xB1B0_AFBA_u32.wrapping_sub(sum(&file));
    file[head + 8..head + 12].copy_from_slice(&rest.to_be_bytes());
    file
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// With its old 9 the file is that of Wine again, byte by byte. So nothing else in it is different.
    #[test]
    fn only_the_nine_is_different_from_the_file_of_wine() {
        let digits = OLD.0.as_bytes().chunks(2);
        let old: Vec<u8> = digits
            .map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
            .collect();
        let nine = glyph(&FontRef::new(OURS).unwrap(), '9');
        let wine = replaced(OURS, nine, &old, OLD.1);
        assert_eq!(sha256(&wine), WINE);
        assert!(repaired(&wine).unwrap() == OURS, "it can be made again");
    }
}
