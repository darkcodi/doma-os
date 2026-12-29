//! A `.rpm`: a header with everything about the package, and a packed cpio with its files. Its scripts are in the header, and
//! nobody runs them.

use crate::{Error, Found};
use doma_archives::place::{Halt, Item, Place, What};
use doma_archives::stream::{self, Packing};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

/// More than any real header has.
const NOTES: u32 = 64 << 20;
const NAME: u32 = 1000;
const VERSION: u32 = 1001;
const ARCH: u32 = 1022;

struct Header {
    index: Vec<u8>,
    store: Vec<u8>,
}

impl Header {
    fn read(file: &mut impl Read) -> Result<Header, Error> {
        let mut head = [0; 16];
        file.read_exact(&mut head)?;
        let number =
            |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let (entries, size) = (number(8), number(12));
        if head[..3] != [0x8e, 0xad, 0xe8] || entries > NOTES / 16 || size > NOTES {
            return Err(Error::Damaged);
        }
        let mut part = |size: u32| -> Result<Vec<u8>, Error> {
            let mut bytes = Vec::new();
            file.by_ref().take(size.into()).read_to_end(&mut bytes)?;
            match bytes.len() == size as usize {
                true => Ok(bytes),
                false => Err(Error::Damaged),
            }
        };
        Ok(Header {
            index: part(entries * 16)?,
            store: part(size)?,
        })
    }

    /// The text of a note.
    fn text(&self, tag: u32) -> String {
        let mut entries = self.index.as_chunks::<16>().0.iter();
        let number = |entry: &[u8; 16], at: usize| {
            u32::from_be_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
        };
        let entry = entries.find(|entry| number(entry, 0) == tag);
        let text = entry.and_then(|entry| self.store.get(number(entry, 8) as usize..));
        let text = text.and_then(|text| text.split(|byte| *byte == 0).next());
        String::from_utf8_lossy(text.unwrap_or_default()).into_owned()
    }
}

pub fn unpack(file: File, place: &mut Place) -> Result<Found, Error> {
    let mut file = BufReader::new(file);
    file.seek(SeekFrom::Start(96))?;
    let signature = Header::read(&mut file)?;
    // Only the first of the two is filled up to a multiple of 8.
    let over = signature.store.len() % 8;
    file.seek_relative(((8 - over) % 8) as i64)?;
    let header = Header::read(&mut file)?;
    let arch = header.text(ARCH);
    if arch != "noarch" && arch != std::env::consts::ARCH {
        return Err(Error::OtherComputer);
    }
    let packing = Packing::of(file.fill_buf()?);
    let packing = match packing {
        Some(packing) => packing,
        None if file.fill_buf()?.starts_with(b"0707") => Packing::Not,
        None => return Err(Error::Old),
    };
    match files(&mut stream::plain(file, packing), place) {
        Ok(()) => {}
        Err(Halt::Broken) => return Err(Error::Damaged),
        Err(Halt::Over(e)) => return Err(e.into()),
    }
    Ok(Found {
        package: header.text(NAME),
        version: header.text(VERSION),
        ..Found::default()
    })
}

fn broken(_: std::io::Error) -> Halt {
    Halt::Broken
}

fn files(cpio: &mut dyn Read, place: &mut Place) -> Result<(), Halt> {
    // Of a file with several names, only the last one has the content.
    let mut names: HashMap<(u64, u64), Vec<Item>> = HashMap::new();
    let mut waiting = 0;
    loop {
        let mut head = [0; 110];
        cpio.read_exact(&mut head).map_err(broken)?;
        // The other kind has no names of its own, and is for packages with files of more than 4 GB.
        if !matches!(&head[..6], b"070701" | b"070702") {
            return Err(Halt::Broken);
        }
        let number = |field: usize| {
            let digits = std::str::from_utf8(&head[6 + field * 8..14 + field * 8]).ok();
            digits
                .and_then(|digits| u64::from_str_radix(digits, 16).ok())
                .ok_or(Halt::Broken)
        };
        let (mode, size, length) = (number(1)?, number(6)?, number(11)?);
        if !(1..=4096).contains(&length) {
            return Err(Halt::Broken);
        }
        let mut name = vec![0; length as usize];
        cpio.read_exact(&mut name).map_err(broken)?;
        name.pop();
        skip(cpio, (110 + length).next_multiple_of(4) - 110 - length)?;
        if name == b"TRAILER!!!" {
            break;
        }
        let item = Item {
            name,
            mode: Some(mode as u32 & 0o7777),
            changed: Some(number(5)? as i64),
            size: Some(size),
        };
        let after = size.next_multiple_of(4) - size;
        match mode & 0o170_000 {
            0o100_000 => {
                let file = (number(7)? << 32 | number(8)?, number(0)?);
                if number(4)? > 1 && size == 0 {
                    waiting += 1;
                    if waiting > 100_000 {
                        return Err(Halt::Broken);
                    }
                    names.entry(file).or_default().push(item);
                    continue;
                }
                let mut content = cpio.take(size);
                place.put(&item, What::File(&mut content))?;
                // A file that was left out is passed over.
                let rest = content.limit();
                skip(cpio, rest)?;
                for other in names.remove(&file).unwrap_or_default() {
                    place.put(&other, What::Twin(item.name.clone()))?;
                }
            }
            0o120_000 if size < 4096 => {
                let mut to = vec![0; size as usize];
                cpio.read_exact(&mut to).map_err(broken)?;
                place.put(&item, What::Link(to))?;
            }
            0o040_000 => {
                skip(cpio, size)?;
                place.put(&item, What::Folder)?;
            }
            _ => {
                skip(cpio, size)?;
                place.put(&item, What::Odd)?;
            }
        }
        skip(cpio, after)?;
    }
    // Nothing is in these.
    for item in names.into_values().flatten() {
        place.put(&item, What::File(&mut std::io::empty()))?;
    }
    Ok(())
}

fn skip(cpio: &mut dyn Read, bytes: u64) -> Result<(), Halt> {
    let skipped = std::io::copy(&mut cpio.take(bytes), &mut std::io::sink()).map_err(broken)?;
    match skipped == bytes {
        true => Ok(()),
        false => Err(Halt::Broken),
    }
}
