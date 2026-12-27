//! Saves that a photo should be shown turned, without touching the photo.
//!
//! A camera that is held upright doesn't turn its pixels either: it writes down how it was held (Exif 2.3, "Orientation"), and
//! every program turns the photo while it shows it. So all that changes here is this number. Nothing is decoded and written
//! anew, which would cost quality each time, and turning it back makes the same file as before.

use std::{
    fs, io,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

use crate::{Problem, ask, has_ending};

const ORIENTATION: u16 = 0x0112;
const NOTES: &[u8] = b"Exif\0\0";

/// Whether a file with this name has room for that. Only JPEG has it in one place that every program looks at.
pub fn can_save_turn(name: &Path) -> bool {
    has_ending(name, &["jpg", "jpeg", "jpe", "jfif"])
}

/// Saves so many quarter turns to the right, on top of what the file says already. The old file is replaced in one step.
pub fn save_turn(file: &Path, quarters: u8) -> Result<(), Problem> {
    let file = fs::canonicalize(file).map_err(Problem::Closed)?;
    let (open, _) = ask::open(&file)?;
    let mut old = Vec::new();
    io::Read::read_to_end(&mut &open, &mut old).map_err(Problem::Closed)?;
    let new = turned(&old, quarters).ok_or(Problem::Damaged)?;
    replace(&file, &open, &new).map_err(Problem::Closed)
}

fn replace(file: &Path, old: &fs::File, new: &[u8]) -> io::Result<()> {
    let stat = old.metadata()?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let beside = file.with_file_name(format!(".{name}.{}.turned", std::process::id()));
    let written = (|| {
        let mut to = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&beside)?;
        to.set_permissions(fs::Permissions::from_mode(stat.mode() & 0o7777))?;
        to.write_all(new)?;
        to.sync_all()?;
        fs::rename(&beside, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

/// The same file with another number in it. `None` if it isn't a JPEG, or one that breaks off before its pixels.
fn turned(old: &[u8], quarters: u8) -> Option<Vec<u8>> {
    if !old.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    // What a file begins with: parts with a mark, a length and what is in them. New notes go behind the first one, if that
    // only says that this is a JPEG.
    let (mut at, mut new_at) = (2, 2);
    loop {
        let [0xff, mark] = *old.get(at..at + 2)? else {
            return None;
        };
        // From here on it is the picture.
        if matches!(mark, 0xda | 0xd9) || (0xc0..=0xc3).contains(&mark) {
            break;
        }
        let long = usize::from(u16::from_be_bytes(
            old.get(at + 2..at + 4)?.try_into().ok()?,
        ));
        let part = old.get(at + 4..at + 2 + long)?;
        if mark == 0xe1 && part.starts_with(NOTES) {
            let notes = change(&part[NOTES.len()..], quarters)?;
            return with_notes(&old[..at], &notes, &old[at + 2 + long..]);
        }
        at += 2 + long;
        if mark == 0xe0 && new_at == 2 {
            new_at = at;
        }
    }
    let empty = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    with_notes(&old[..new_at], &change(empty, quarters)?, &old[new_at..])
}

fn with_notes(before: &[u8], notes: &[u8], after: &[u8]) -> Option<Vec<u8>> {
    let long = u16::try_from(2 + NOTES.len() + notes.len()).ok()?;
    Some(
        [
            before,
            &[0xff, 0xe1],
            &long.to_be_bytes(),
            NOTES,
            notes,
            after,
        ]
        .concat(),
    )
}

/// The notes with another turn. If they said nothing about that, their first list is written again at the end, with one line
/// more. Everything else stays where it is, because notes point at each other by their place.
fn change(notes: &[u8], quarters: u8) -> Option<Vec<u8>> {
    let little = match notes.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let two = |at: usize| -> Option<u16> {
        let bytes = notes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let of_two = |number: u16| {
        if little {
            number.to_le_bytes()
        } else {
            number.to_be_bytes()
        }
    };
    let of_four = |number: u32| {
        if little {
            number.to_le_bytes()
        } else {
            number.to_be_bytes()
        }
    };
    let first = notes.get(4..8)?.try_into().ok()?;
    let first = if little {
        u32::from_le_bytes(first)
    } else {
        u32::from_be_bytes(first)
    };
    let first = usize::try_from(first).ok()?;
    let count = usize::from(two(first)?);
    let lines = first.checked_add(2)?;
    let rest = lines.checked_add(count * 12)?;
    let mut new = notes.to_vec();
    if let Some(line) = (0..count)
        .map(|n| lines + n * 12)
        .find(|at| two(*at) == Some(ORIENTATION))
    {
        let now = two(line + 8)?;
        new.get_mut(line + 8..line + 10)?
            .copy_from_slice(&of_two(next(now, quarters)));
        return Some(new);
    }
    let line = [
        &of_two(ORIENTATION)[..],
        &of_two(3),
        &of_four(1),
        &of_two(next(1, quarters)),
        &[0, 0],
    ]
    .concat();
    // Lines are in the order of their numbers.
    let before = (0..count)
        .take_while(|n| two(lines + n * 12).is_some_and(|tag| tag < ORIENTATION))
        .count();
    let split = lines + before * 12;
    let list = [
        &of_two(u16::try_from(count + 1).ok()?)[..],
        notes.get(lines..split)?,
        &line,
        notes.get(split..rest)?,
        notes.get(rest..rest + 4)?,
    ];
    // They begin at an even place.
    new.resize(new.len().next_multiple_of(2), 0);
    let place = of_four(u32::try_from(new.len()).ok()?);
    new[4..8].copy_from_slice(&place);
    new.extend(list.concat());
    Some(new)
}

/// How a photo is turned after some more quarters to the right. From 1 to 8, and half of them are mirrored.
fn next(now: u16, quarters: u8) -> u16 {
    const PLAIN: [u16; 4] = [1, 6, 3, 8];
    const MIRRORED: [u16; 4] = [2, 7, 4, 5];
    let further = |ring: [u16; 4]| {
        let at = ring.iter().position(|one| *one == now)?;
        Some(ring[(at + usize::from(quarters)) % 4])
    };
    further(PLAIN)
        .or_else(|| further(MIRRORED))
        .unwrap_or(PLAIN[usize::from(quarters) % 4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_quarters_are_none() {
        for now in 1..=8 {
            assert_eq!(next(now, 4), now);
            assert_eq!(next(next(now, 1), 3), now);
        }
        assert_eq!((next(1, 1), next(2, 1), next(0, 2)), (6, 7, 3));
    }

    #[test]
    fn what_isnt_whole_is_left_alone() {
        let photo = turned(b"\xff\xd8\xff\xe0\0\x04ab\xff\xda\0\x02pixels", 1).unwrap();
        assert!(photo.starts_with(b"\xff\xd8\xff\xe0\0\x04ab\xff\xe1"));
        assert!(photo.ends_with(b"\xff\xda\0\x02pixels"));
        // Once there is a number, only that changes.
        let again = turned(&photo, 3).unwrap();
        let other = photo
            .iter()
            .zip(&again)
            .filter(|(one, other)| one != other)
            .count();
        assert_eq!((again.len(), other), (photo.len(), 1));
        for end in 0..photo.len() - 10 {
            assert!(turned(&photo[..end], 1).is_none(), "{end}");
        }
        assert!(turned(b"GIF89a", 1).is_none());
    }
}
