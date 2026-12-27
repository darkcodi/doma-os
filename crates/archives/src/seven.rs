//! 7z files.

use crate::place::{Halt, Item, Place, What};
use crate::{Error, Order};
use sevenz_rust2::{ArchiveEntry, ArchiveReader, Password};
use std::io::{Read, Seek};
use std::time::{SystemTime, UNIX_EPOCH};

/// The upper half of the attributes has the rights as on Unix.
const HAS_MODE: u32 = 0x8000;
const LINK: u32 = 0o120000;

pub fn unpack(input: impl Read + Seek, order: &Order, place: &mut Place) -> Result<(), Error> {
    let password = match &order.password {
        Some(password) => Password::from(password.as_str()),
        None => Password::empty(),
    };
    let has_password = order.password.is_some();
    let explain = |e: sevenz_rust2::Error| {
        use sevenz_rust2::Error as E;
        match e {
            E::PasswordRequired => Error::NeedsPassword,
            E::MaybeBadPassword(_) if has_password => Error::WrongPassword,
            E::MaybeBadPassword(_) => Error::NeedsPassword,
            E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch if has_password => {
                Error::WrongPassword
            }
            E::UnsupportedCompressionMethod(_) | E::Unsupported(_) | E::ExternalUnsupported => {
                Error::Unknown
            }
            _ => Error::Damaged,
        }
    };
    let mut archive = ArchiveReader::new(input, password).map_err(explain)?;
    let files = archive
        .archive()
        .files
        .iter()
        .filter(|file| !file.is_directory);
    let (count, bytes) = files.fold((0, 0u64), |(count, bytes), file| {
        (count + 1, bytes.saturating_add(file.size))
    });
    place.expect(count, bytes)?;
    // Several files can be packed as one, so what follows a broken one can't be read either.
    let mut halt = None;
    let result = archive.for_each_entries(|entry, content| {
        let result = put(place, entry, content);
        let goes_on = result.is_ok();
        halt = result.err();
        Ok(goes_on)
    });
    match (halt, result) {
        (Some(Halt::Over(e)), _) => Err(e),
        (None, Ok(())) => Ok(()),
        (broken, result) => match result.map_err(explain) {
            Err(e @ (Error::NeedsPassword | Error::WrongPassword)) => Err(e),
            _ if broken.is_some() && has_password && place.report.files == 0 => {
                Err(Error::WrongPassword)
            }
            _ if place.report.files > 0 => {
                place.report.damaged = true;
                Ok(())
            }
            Err(e) => Err(e),
            Ok(()) => Err(Error::Damaged),
        },
    }
}

fn put(place: &mut Place, entry: &ArchiveEntry, content: &mut dyn Read) -> Result<(), Halt> {
    // It says that a file should go, which only means something for a copy that is brought up to date.
    if entry.is_anti_item {
        return Ok(());
    }
    let attributes = entry.windows_attributes;
    let mode =
        (entry.has_windows_attributes && attributes & HAS_MODE != 0).then_some(attributes >> 16);
    let changed = SystemTime::from(entry.last_modified_date).duration_since(UNIX_EPOCH);
    let changed = changed
        .ok()
        .and_then(|since| since.as_secs().try_into().ok());
    let item = Item {
        name: entry.name.replace('\\', "/").into_bytes(),
        mode,
        changed: changed.filter(|_| entry.has_last_modified_date),
        size: Some(entry.size),
    };
    if entry.is_directory {
        return place.put(&item, What::Folder);
    }
    match mode.map_or(0, |mode| mode & 0o170000) {
        LINK => {
            let mut to = Vec::new();
            content
                .take(4097)
                .read_to_end(&mut to)
                .map_err(|_| Halt::Broken)?;
            place.put(&item, What::Link(to))
        }
        0 | 0o100000 => place.put(&item, What::File(content)),
        _ => place.put(&item, What::Odd),
    }
}
