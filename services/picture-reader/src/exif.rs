//! The small picture in the notes that a camera adds to a photo (Exif 2.3, "Thumbnail data").

/// Finds it, if there is one. `exif` begins with the order of its bytes.
pub fn thumbnail(exif: &[u8]) -> Option<&[u8]> {
    let little = match exif.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let two = |at: usize| {
        let bytes = exif.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let four = |at: usize| {
        let bytes = exif.get(at..at.checked_add(4)?)?.try_into().ok()?;
        let number = if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        };
        usize::try_from(number).ok()
    };
    // The first list is about the photo, and the one after it about the small picture.
    let first = four(4)?;
    let second = four(first.checked_add(2 + usize::from(two(first)?) * 12)?)?;
    let entries = usize::from(two(second)?);
    let value = |wanted: u16| {
        let mut entries = (0..entries).map(|entry| second + 2 + entry * 12);
        four(entries.find(|at| two(*at) == Some(wanted))? + 8)
    };
    let (from, long) = (value(0x0201)?, value(0x0202)?);
    exif.get(from..from.checked_add(long)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes with one entry about the photo and two about the small picture.
    fn notes(from: u32, long: u32) -> Vec<u8> {
        let mut notes = b"II*\0\x08\0\0\0".to_vec();
        let entry = |tag: u16, value: u32| {
            let head = [tag.to_le_bytes(), 4u16.to_le_bytes()].concat();
            [
                head,
                1u32.to_le_bytes().to_vec(),
                value.to_le_bytes().to_vec(),
            ]
            .concat()
        };
        notes.extend([&[1, 0][..], &entry(0x0112, 6), &26u32.to_le_bytes()].concat());
        notes.extend(
            [
                &[2, 0][..],
                &entry(0x0201, from),
                &entry(0x0202, long),
                &[0; 4],
            ]
            .concat(),
        );
        notes.extend(b"small");
        notes
    }

    #[test]
    fn the_small_picture_is_found_and_a_lie_is_not_followed() {
        assert_eq!(thumbnail(&notes(56, 5)), Some(&b"small"[..]));
        assert_eq!(thumbnail(&notes(56, 6)), None, "behind the end");
        assert_eq!(thumbnail(&notes(u32::MAX, u32::MAX)), None);
        let all = notes(56, 5);
        for end in 0..all.len() {
            thumbnail(&all[..end]);
        }
        assert_eq!(thumbnail(b"Exif"), None);
    }
}
