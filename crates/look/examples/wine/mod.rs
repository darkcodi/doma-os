//! What both repairs of the free Tahoma share: they know the file of Wine, and put other drawings into it.

use std::collections::BTreeSet;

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
    let (head, mut places) = (table(b"head"), table(b"loca"));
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

/// The name of a rule that joins letters in every text, and of one that waits until somebody asks for it.
pub const ALWAYS: &[u8; 4] = b"liga";
pub const WHEN_ASKED: &[u8; 4] = b"dlig";

/// The same font with another name for the rule that joins Latin letters: only "fi" and "fl" are in it. The one that joins
/// Arabic letters has the same name in Wine's file and keeps it.
///
/// The names have to be in order, so the rules change places, and every writing counts them by their new places.
pub fn renamed(file: &[u8], from: &[u8; 4], to: &[u8; 4]) -> Vec<u8> {
    let mut tables = tables(file);
    let found = tables.iter_mut().find(|(tag, _)| tag == b"GSUB");
    let table = &mut found.expect("the font joins letters").1;
    let at = |table: &[u8], at: usize| u16::from_be_bytes([table[at], table[at + 1]]) as usize;

    // Where the rules of each writing are listed, in all of its languages. Several can share one list.
    let scripts = at(table, 4);
    let (mut lists, mut latin) = (BTreeSet::new(), Vec::new());
    for entry in (0..at(table, scripts)).map(|script| scripts + 2 + script * 6) {
        let script = scripts + at(table, entry + 4);
        let languages = (0..at(table, script + 2)).map(|language| script + 8 + language * 6);
        for language in languages.chain([script]) {
            let language = at(table, language);
            if language > 0 {
                let count = script + language + 4;
                let list = count + 2..count + 2 + at(table, count) * 2;
                if table[entry..entry + 4] == *b"latn" {
                    latin.extend(list.clone().step_by(2).map(|rule| at(table, rule)));
                }
                lists.insert((list.start, list.end));
            }
        }
    }

    // Each rule has six bytes here: its name, and where the rest of it is.
    let rules = at(table, 6) + 2;
    let rules = rules..rules + at(table, rules - 2) * 6;
    let old = table[rules.clone()].as_chunks::<6>().0.to_vec();
    let mut new: Vec<_> = old.into_iter().enumerate().collect();
    for (rule, entry) in &mut new {
        if latin.contains(rule) && entry[..4] == *from {
            entry[..4].copy_from_slice(to);
        }
    }
    new.sort_by_key(|(_, entry)| *entry);
    let entries: Vec<_> = new.iter().map(|(_, entry)| *entry).collect();
    table[rules].copy_from_slice(entries.as_flattened());
    for (start, end) in lists {
        let list = table[start..end].as_chunks_mut::<2>().0;
        for rule in &mut *list {
            let before = u16::from_be_bytes(*rule) as usize;
            let now = new.iter().position(|(old, _)| *old == before);
            *rule = (now.expect("a rule that there is") as u16).to_be_bytes();
        }
        list.sort();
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
            let mut bytes = file[start..start + length].to_vec();
            if &tag == b"head" {
                // The number that `put_together` works out counts as nothing in the sums.
                bytes[8..12].fill(0);
            }
            (tag, bytes)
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

/// The numbers and places of the drawings that an app shows for a text.
#[cfg(test)]
fn shaped(font: &harfrust::Font, text: &str, language: &str, asked: bool) -> Vec<[i32; 4]> {
    use harfrust::{Buffer, ShapeOptions, ShaperFont};

    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    buffer.set_language(language.parse().ok());
    let asks = [std::str::from_utf8(WHEN_ASKED).unwrap().parse().unwrap()];
    let options = ShapeOptions::new().features(if asked { &asks } else { &[] });
    harfrust::shape(&ShaperFont::new(font), &mut buffer, options).unwrap();
    let places = buffer.glyph_positions().iter();
    let drawings = buffer.glyph_infos().iter().zip(places);
    drawings
        .map(|(it, at)| [it.glyph_id as i32, at.x_advance, at.x_offset, at.y_offset])
        .collect()
}

/// Every pair of letters looks as it does with the font of Wine, apart from "fi" and "fl". Arabic ones do so in all of their
/// forms and in every language that the font knows.
#[cfg(test)]
pub fn joins_latin_letters_only_when_asked(ours: &[u8], wine: &[u8]) {
    use skrifa::raw::TableProvider;

    let file = FontRef::new(ours).unwrap();
    let [ours, wine] = [ours, wine].map(|file| harfrust::Font::new(file.to_vec(), 0).unwrap());
    let has = |letter: &char| ours.charmap().map_unicode(*letter).is_some();
    let all = |from: u32, to: u32| (from..to).filter_map(char::from_u32).filter(has);
    let mut compared = [0, 0];
    for first in all(0x21, 0x250) {
        let seconds = all(0x21, 0x250).filter(|second| first != 'f' || !"il".contains(*second));
        let words: String = seconds.map(|second| format!("{first}{second} ")).collect();
        let [ours, wine] = [&ours, &wine].map(|font| shaped(font, &words, "en", false));
        assert!(ours == wine, "a pair with {first} looks different");
        compared[0] += ours.len();
    }
    for first in all(0x600, 0x700) {
        // Behind a beh, letters have the forms for the middle and the end of a word.
        let words = |second| format!("{first}{second} \u{628}{first}{second} ");
        let words: String = all(0x600, 0x700).map(words).collect();
        for language in ["ar", "ku", "sd", "ur"] {
            let [ours, wine] = [&ours, &wine].map(|font| shaped(font, &words, language, false));
            assert!(ours == wine, "a pair with {first} looks different");
            compared[1] += ours.len();
        }
    }
    assert!(
        compared[0] > 100_000 && compared[1] > 100_000,
        "{compared:?}"
    );

    // Strict readers want the names in order.
    let rules = file.gsub().unwrap().feature_list().unwrap();
    let names = rules
        .feature_records()
        .iter()
        .map(|rule| rule.feature_tag());
    assert!(names.is_sorted());

    let drawing = |letter| ours.charmap().map_unicode(letter).unwrap().to_u32() as i32;
    let drawings = |text, asked| {
        let shaped = shaped(&ours, text, "en", asked).into_iter();
        shaped.map(|[drawing, ..]| drawing).collect::<Vec<_>>()
    };
    let [apart, joined] = ["fifl", "\u{fb01}\u{fb02}"].map(|text| text.chars().map(drawing));
    assert_eq!(drawings("fifl", false), apart.collect::<Vec<_>>());
    assert_eq!(drawings("fifl", true), joined.collect::<Vec<_>>());
    assert_eq!(
        shaped(&ours, "fifl", "en", true),
        shaped(&wine, "fifl", "en", false)
    );
    // Lam and alef with a hamza, which the Arabic rule of the same name joins.
    assert_eq!(drawings("\u{644}\u{623}", false), [drawing('\u{fef7}')]);
}
