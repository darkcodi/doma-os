//! What both repairs of the free Tahoma share: they know the file of Wine, and put other drawings into it.

use sha2::{Digest, Sha256};
use skrifa::{GlyphId, MetadataProvider, raw::FontRef};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Reads the font of Wine and writes the repaired one, both named on the command line. `wine` is the one that the repair was
/// written for, as `sha256sum` prints it.
pub fn repair(wine: &str, repaired: fn(&[u8]) -> Result<Vec<u8>>) -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        return Err("name the font of Wine and the file to write".into());
    };
    let font = std::fs::read(from)?;
    if sha256(&font) != wine {
        return Err("this isn't the file of Wine that this program knows".into());
    }
    std::fs::write(to, repaired(&font)?)?;
    Ok(())
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn glyph(font: &FontRef, letter: char) -> GlyphId {
    font.charmap().map(letter).expect("the font has it")
}

/// The same font with another drawing for one letter. `left` is the room before it.
pub fn replaced(file: &[u8], glyph: GlyphId, drawing: &[u8], left: i16) -> Vec<u8> {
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
pub fn from_hex(digits: &str) -> Vec<u8> {
    let two = digits.as_bytes().as_chunks::<2>().0.iter();
    two.map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}
