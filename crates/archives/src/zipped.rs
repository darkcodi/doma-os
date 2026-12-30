//! ZIP files.

use crate::place::{Halt, Item, Place, What};
use crate::{Error, Order, names};
use jiff::tz::TimeZone;
use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;
use zip::extra_fields::ExtraField;
use zip::read::ZipFile;
use zip::result::ZipError;
use zip::{ZipArchive, ZipReadOptions};

/// The list of files is read whole, and it can say anything. This is enough for about a million of them.
const LIST: u64 = 128 << 20;
/// A password is tried on a file of at most this size, so that a wrong one is noticed at once.
const TRIED: u64 = 64 << 20;

const REGULAR: u32 = 0o100000;
const FOLDER: u32 = 0o040000;
const LINK: u32 = 0o120000;

/// Reads only so much until somebody allows more.
struct Metered<R> {
    inner: R,
    may: Rc<Cell<Option<u64>>>,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(may) = self.may.get() else {
            return self.inner.read(buf);
        };
        if may == 0 && !buf.is_empty() {
            return Err(io::Error::other(
                "its list of files is longer than any real one",
            ));
        }
        let most = usize::try_from(may).map_or(buf.len(), |may| may.min(buf.len()));
        let read = self.inner.read(&mut buf[..most])?;
        self.may.set(Some(may - read as u64));
        Ok(read)
    }
}

impl<R: Seek> Seek for Metered<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

pub fn unpack(
    input: impl Read + Seek,
    order: &Order,
    zone: &TimeZone,
    place: &mut Place,
) -> Result<(), Error> {
    let may = Rc::new(Cell::new(Some(LIST)));
    let input = Metered {
        inner: input,
        may: may.clone(),
    };
    let mut archive = ZipArchive::new(input).map_err(|_| Error::Damaged)?;
    let mut files = 0;
    let mut bytes: u64 = 0;
    // The smallest one with a password, to try it.
    let mut locked: Option<(u64, usize)> = None;
    for at in 0..archive.len() {
        let Ok(entry) = archive.by_index_data(at) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        files += 1;
        bytes = bytes.saturating_add(entry.size());
        if entry.encrypted() && locked.is_none_or(|(size, _)| entry.size() < size) {
            locked = Some((entry.size(), at));
        }
    }
    if archive.len() as u64 > crate::MOST_FILES {
        return Err(Error::TooMany);
    }
    place.expect(files, bytes)?;
    // The list is read, and the files may be as large as they are.
    may.set(None);
    let password = order.password.as_deref().map(str::as_bytes);
    if let Some((_, at)) = locked {
        let password = password.ok_or(Error::NeedsPassword)?;
        // One of 256 wrong passwords looks right at first. Only the content shows it.
        let mut entry = archive
            .by_index_decrypt(at, password)
            .map_err(|e| match e {
                ZipError::Io(_) | ZipError::InvalidArchive(_) => Error::Damaged,
                ZipError::CompressionMethodNotSupported(_) | ZipError::UnsupportedArchive(_) => {
                    Error::Unknown
                }
                _ => Error::WrongPassword,
            })?;
        if entry.size() <= TRIED
            && io::copy(&mut entry.by_ref().take(TRIED), &mut io::sink()).is_err()
        {
            return Err(Error::WrongPassword);
        }
    }
    if archive.has_duplicate_names() {
        let why = "it has several files with the same name. Only the last one of them is there";
        place.leave(b"The archive", why);
    }
    for at in 0..archive.len() {
        let known = archive.by_index_raw(at).ok();
        let known = known.map(|entry| (describe(&entry, order, zone), entry.is_dir()));
        let (mut item, folder) = match known {
            Some(known) => known,
            None => {
                let name = archive.name_for_index(at).and_then(Result::ok);
                let name = name.unwrap_or_default().into_owned();
                place.leave(name.as_bytes(), "it is damaged");
                continue;
            }
        };
        let kind = item.mode.map_or(0, |mode| mode & 0o170000);
        if folder || kind == FOLDER {
            put(place, &item, What::Folder)?;
            continue;
        }
        if !matches!(kind, 0 | REGULAR | LINK) {
            put(place, &item, What::Odd)?;
            continue;
        }
        let options = ZipReadOptions::new().password(password);
        let mut entry = match archive.by_index_with_options(at, options) {
            Ok(entry) => entry,
            Err(e) => {
                let why = match e {
                    ZipError::InvalidPassword => "it has another password",
                    ZipError::CompressionMethodNotSupported(_)
                    | ZipError::UnsupportedArchive(_) => {
                        "it is packed in a way that Doma doesn't know"
                    }
                    _ => "it is damaged",
                };
                place.leave(&item.name, why);
                continue;
            }
        };
        if kind == LINK {
            let mut to = Vec::new();
            match entry.by_ref().take(4097).read_to_end(&mut to) {
                Ok(_) => put(place, &item, What::Link(to))?,
                Err(_) => place.leave(&item.name, "it is damaged"),
            }
            continue;
        }
        // It lies about its size if there is more. The checksum finds everything else.
        let size = item.size.unwrap_or(u64::MAX);
        let mut content = Exactly {
            inner: &mut entry,
            left: size,
        };
        item.size = Some(size);
        put(place, &item, What::File(&mut content))?;
    }
    Ok(())
}

/// One broken file doesn't touch the others: the list says where each of them begins.
fn put(place: &mut Place, item: &Item, what: What) -> Result<(), Error> {
    match place.put(item, what) {
        Ok(()) => Ok(()),
        Err(Halt::Over(e)) => Err(e),
        Err(Halt::Broken) => {
            place.leave(&item.name, "it is damaged");
            Ok(())
        }
    }
}

struct Exactly<'a, 'b, R: Read> {
    inner: &'a mut ZipFile<'b, R>,
    left: u64,
}

impl<R: Read> Read for Exactly<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        match self.left.checked_sub(read as u64) {
            Some(left) => self.left = left,
            None => return Err(io::Error::other("it is longer than the list says")),
        }
        Ok(read)
    }
}

fn describe<R: Read>(entry: &ZipFile<R>, order: &Order, zone: &TimeZone) -> Item {
    let raw = entry.name_raw();
    let has_plain_name = std::str::from_utf8(raw).is_ok();
    let mut extra = entry.extra_data_fields();
    let name = match entry.name() {
        // Some programs give the same name in Unicode, too.
        Ok(name) if !has_plain_name && extra.any(|f| matches!(f, ExtraField::UnicodePath(_))) => {
            name.into_owned()
        }
        _ => names::from_old_windows(raw, &order.language).into_owned(),
    };
    // Some programs for Windows write it their own way.
    let name = match name.contains('/') {
        true => name,
        false => name.replace('\\', "/"),
    };
    let exact = entry.extra_data_fields().find_map(|field| match field {
        ExtraField::ExtendedTimestamp(times) => times.mod_time(),
        _ => None,
    });
    let local = || {
        // Without a time zone, so it is that of whoever unpacks it.
        let time = entry.last_modified()?;
        let part = |part: u8| i8::try_from(part).ok();
        let date = jiff::civil::DateTime::new(
            i16::try_from(time.year()).ok()?,
            part(time.month())?,
            part(time.day())?,
            part(time.hour())?,
            part(time.minute())?,
            part(time.second())?,
            0,
        );
        let there = date.ok()?.to_zoned_datetime(zone.clone()).ok()?;
        Some(there.timestamp().as_second())
    };
    Item {
        name: name.into_bytes(),
        mode: entry.unix_mode(),
        changed: exact.map(i64::from).or_else(local),
        size: Some(entry.size()),
    }
}
