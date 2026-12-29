//! What a file is, by its bytes. Its name can say anything.

use crate::Error;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    AppImage,
    Deb,
    Rpm,
}

impl Kind {
    /// What people call it.
    pub fn title(self) -> &'static str {
        match self {
            Kind::AppImage => "AppImage",
            Kind::Deb => "Debian package",
            Kind::Rpm => "RPM package",
        }
    }
}

/// A file system of the kind that AppImages have, in the order of bytes that all of them use.
pub(crate) const SQUASHFS: &[u8] = b"hsqs";

/// `None` for everything that isn't an app to download, and for a file that can't be read. Reads a few bytes.
pub fn kind_of(file: &Path) -> Option<Kind> {
    look(&mut File::open(file).ok()?).ok().flatten()
}

pub(crate) fn look(file: &mut (impl Read + Seek)) -> std::io::Result<Option<Kind>> {
    let mut head = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.by_ref().take(96).read_to_end(&mut head)?;
    if head.starts_with(b"!<arch>\ndebian-binary") {
        return Ok(Some(Kind::Deb));
    }
    if head.starts_with(b"\xed\xab\xee\xdb") {
        return Ok(Some(Kind::Rpm));
    }
    if !head.starts_with(b"\x7fELF") {
        return Ok(None);
    }
    // Its makers have put this into the part of the header that nobody reads. Old tools have left it out.
    let says = head.get(8..10) == Some(b"AI");
    let is = says || image_at(file, &head)?.is_some();
    Ok(is.then_some(Kind::AppImage))
}

/// Where the files of an AppImage begin: right behind the program that is in front of them.
pub(crate) fn image(file: &mut (impl Read + Seek)) -> Result<u64, Error> {
    let mut head = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.by_ref().take(96).read_to_end(&mut head)?;
    if head.get(8..11) == Some(b"AI\x01") {
        return Err(Error::Old);
    }
    let at = image_at(file, &head)?.ok_or(Error::Damaged)?;
    // 62 is the kind of processor that Intel and AMD make.
    match head.get(18..20) {
        Some([62, 0]) if cfg!(target_arch = "x86_64") => Ok(at),
        Some([183, 0]) if cfg!(target_arch = "aarch64") => Ok(at),
        _ => Err(Error::OtherComputer),
    }
}

fn image_at(file: &mut (impl Read + Seek), head: &[u8]) -> std::io::Result<Option<u64>> {
    let Some((table, last, sections)) = sections(head) else {
        return Ok(None);
    };
    let mut ends = vec![sections];
    // The last section can come after the table.
    let mut entry = Vec::new();
    if file.seek(SeekFrom::Start(last)).is_ok() {
        file.by_ref().take(64).read_to_end(&mut entry)?;
    }
    let end = match table {
        Wide::Yes => number(&entry, 24, 8).zip(number(&entry, 32, 8)),
        Wide::No => number(&entry, 16, 4).zip(number(&entry, 20, 4)),
    };
    ends.extend(end.and_then(|(at, size)| at.checked_add(size)));
    ends.sort_unstable();
    for end in ends.into_iter().rev() {
        let mut sign = Vec::new();
        if end > 0 && file.seek(SeekFrom::Start(end)).is_ok() {
            file.by_ref().take(4).read_to_end(&mut sign)?;
        }
        if sign == SQUASHFS {
            return Ok(Some(end));
        }
    }
    Ok(None)
}

enum Wide {
    Yes,
    No,
}

/// Where the last entry of the table of sections is, and where the table ends.
fn sections(head: &[u8]) -> Option<(Wide, u64, u64)> {
    let (wide, at, size, count) = match head.get(4)? {
        2 => (
            Wide::Yes,
            number(head, 0x28, 8)?,
            number(head, 0x3a, 2)?,
            number(head, 0x3c, 2)?,
        ),
        _ => (
            Wide::No,
            number(head, 0x20, 4)?,
            number(head, 0x2e, 2)?,
            number(head, 0x30, 2)?,
        ),
    };
    let last = at.checked_add(size * count.checked_sub(1)?)?;
    Some((wide, last, last.checked_add(size)?))
}

fn number(bytes: &[u8], at: usize, length: usize) -> Option<u64> {
    let bytes = bytes.get(at..at + length)?;
    let digits = bytes.iter().rev();
    Some(digits.fold(0, |number, byte| number << 8 | u64::from(*byte)))
}
