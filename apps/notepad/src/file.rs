//! Reads files, and puts another text in their place.
//!
//! **Whoever pulls the plug finds the old text or the new one,** and never half of it: the new one is written beside the old
//! one, and takes its name once all of it is on the disk.

use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{self, BufWriter, ErrorKind, Read as _, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use doma_toolkit::Prepared;
use rustix::fs::{Access, access};
use serde::{Deserialize, Serialize};

use crate::format::{self, Format, Trouble};

/// A larger file would need more memory than a small computer has to spare.
pub const LARGEST: u64 = 256 << 20;

/// What the file on the disk was like when it was read or written, to notice when somebody else changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    changed: SystemTime,
    size: u64,
}

impl Stamp {
    /// `None` if there is no such file.
    pub fn of(file: &Path) -> Option<Stamp> {
        let about = fs::metadata(file).ok()?;
        Some(Stamp {
            changed: about.modified().ok()?,
            size: about.len(),
        })
    }
}

/// A file that was opened.
#[derive(Debug)]
pub struct Opened {
    pub text: Prepared,
    pub format: Format,
    /// `None` for a file that isn't there yet.
    pub stamp: Option<Stamp>,
    pub is_text: bool,
    /// Written again, it would be the same.
    pub is_exact: bool,
    /// This person may change it.
    pub is_writable: bool,
}

/// Reads a file, in this encoding or in the one it looks like. The error is a sentence.
pub fn open(file: &Path, encoding: Option<&str>) -> Result<Opened, String> {
    let words = |error: &io::Error| said(error);
    let about = match fs::metadata(file) {
        Ok(about) => about,
        // As with other editors: a name that nobody has yet begins a new file.
        Err(error)
            if error.kind() == ErrorKind::NotFound && file.parent().is_some_and(Path::is_dir) =>
        {
            return Ok(Opened {
                text: Prepared::default(),
                format: Format::default(),
                stamp: None,
                is_text: true,
                is_exact: true,
                is_writable: true,
            });
        }
        Err(error) => return Err(words(&error)),
    };
    if about.is_dir() {
        return Err("It is a folder.".into());
    }
    // Reading from a device or a pipe may never end.
    if !about.is_file() {
        return Err("It is a device and not a file.".into());
    }
    if about.len() > LARGEST {
        let size = about.len() as f64 / 1e9;
        return Err(format!(
            "It has {size:.1} GB, and Notepad opens files up to 256 MB."
        ));
    }
    let stamp = Stamp::of(file);
    let mut bytes = Vec::with_capacity(about.len() as usize + 1);
    // A log may grow without an end meanwhile.
    let mut from = File::open(file)
        .map_err(|error| words(&error))?
        .take(LARGEST);
    from.read_to_end(&mut bytes)
        .map_err(|error| words(&error))?;
    let read = format::read(&bytes, encoding);
    drop(bytes);
    if Prepared::is_too_long(&read.text) {
        return Err("It has more than 20 million lines, and Notepad can’t show that many.".into());
    }
    Ok(Opened {
        text: Prepared::new(&read.text),
        format: read.format,
        stamp,
        is_text: read.is_text,
        is_exact: read.is_exact,
        is_writable: access(file, Access::WRITE_OK).is_ok(),
    })
}

/// Why a file isn't written.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// Somebody else has changed it, and that would be lost.
    Changed,
    /// Its encoding doesn't have this letter.
    Letter(char),
    /// A sentence.
    Disk(String),
}

/// Writes a text into a file. `known` is what the file was like when somebody saw it last: with another one there now, nothing
/// happens. `None` replaces whatever is there.
pub fn save(
    file: &Path,
    parts: &[Arc<str>],
    format: &Format,
    known: Option<Option<Stamp>>,
) -> Result<Stamp, Refused> {
    let disk = |error: io::Error| Refused::Disk(said(&error));
    if known.is_some_and(|known| Stamp::of(file).is_some_and(|now| Some(now) != known)) {
        return Err(Refused::Changed);
    }
    // A link stays a link, and what it leads to gets the text.
    let real = target(file).map_err(disk)?;
    let old = fs::metadata(&real).ok();
    if old.is_some() {
        access(&real, Access::WRITE_OK).map_err(|error| disk(error.into()))?;
    }
    let beside = beside(&real);
    let written = write_beside(&beside, parts, format, old.is_none());
    let done = match (written, &old) {
        (Ok(new), Some(old)) => {
            // A file with several names would lose the others, and one of somebody else would change hands.
            if old.nlink() == 1 && dress(&new, old, &real) {
                drop(new);
                fs::rename(&beside, &real).map_err(Trouble::Disk)
            } else {
                pour(&beside, &real).map_err(Trouble::Disk)
            }
        }
        (Ok(_), None) => fs::rename(&beside, &real).map_err(Trouble::Disk),
        // Nobody may put a file into this folder, such as /etc, but the file itself can be written.
        (Err(Trouble::Disk(error)), Some(_)) if error.kind() == ErrorKind::PermissionDenied => {
            let room = std::env::temp_dir().join(beside.file_name().unwrap_or_default());
            let done = write_beside(&room, parts, format, false)
                .and_then(|_| pour(&room, &real).map_err(Trouble::Disk));
            let _ = fs::remove_file(&room);
            done
        }
        (Err(trouble), _) => Err(trouble),
    };
    let _ = fs::remove_file(&beside);
    done.map_err(|trouble| match trouble {
        Trouble::Letter(letter) => Refused::Letter(letter),
        Trouble::Disk(error) => disk(error),
    })?;
    // The name is on the disk, too.
    if let Some(folder) = real.parent().and_then(|folder| File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
    Stamp::of(file).ok_or_else(|| Refused::Disk("It is gone again.".into()))
}

/// Where a name leads to. The last link may lead to a file that isn't there yet.
fn target(file: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut at = file.to_path_buf();
            for _ in 0..40 {
                let Ok(next) = fs::read_link(&at) else { break };
                at = at.parent().unwrap_or(Path::new("/")).join(next);
            }
            Ok(at)
        }
        found => found,
    }
}

fn beside(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let start = &name[..name.floor_char_boundary(180)];
    file.with_file_name(format!(".{start}.{}.saving", std::process::id()))
}

fn write_beside(
    file: &Path,
    parts: &[Arc<str>],
    format: &Format,
    is_new: bool,
) -> Result<File, Trouble> {
    // One that a crash has left there.
    let _ = fs::remove_file(file);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    if !is_new {
        // Nobody reads it before it has the rights of the old one.
        options.mode(0o600);
    }
    let new = options.open(file).map_err(Trouble::Disk)?;
    let mut to = BufWriter::with_capacity(1 << 20, &new);
    let written = format::write(parts, format, &mut |part| to.write_all(part));
    let synced = written.and_then(|()| {
        to.flush().map_err(Trouble::Disk)?;
        drop(to);
        new.sync_all().map_err(Trouble::Disk)
    });
    match synced {
        Ok(()) => Ok(new),
        Err(trouble) => {
            let _ = fs::remove_file(file);
            Err(trouble)
        }
    }
}

/// Gives a file the owner, the rights and the notes of the old one. False if that can't be.
fn dress(new: &File, old: &fs::Metadata, real: &Path) -> bool {
    let is_same = new
        .metadata()
        .is_ok_and(|new| (new.uid(), new.gid()) == (old.uid(), old.gid()));
    if !is_same && std::os::unix::fs::fchown(new, Some(old.uid()), Some(old.gid())).is_err() {
        return false;
    }
    notes(new, real)
        && new
            .set_permissions(Permissions::from_mode(old.mode() & 0o7777))
            .is_ok()
}

/// Copies what else is written about a file, such as who else may read it.
fn notes(new: &File, old: &Path) -> bool {
    use rustix::fs::{XattrFlags, fsetxattr, getxattr, listxattr};
    let mut names = vec![0_u8; 64 << 10];
    let Ok(long) = listxattr(old, &mut names[..]) else {
        // Not every file system knows them.
        return true;
    };
    let mut value = vec![0_u8; 64 << 10];
    names[..long]
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .all(|name| {
            // The kernel gives a new file the right ones of these.
            if name.starts_with(b"security.") || name.starts_with(b"trusted.") {
                return true;
            }
            getxattr(old, name, &mut value[..])
                .and_then(|long| fsetxattr(new, name, &value[..long], XattrFlags::empty()))
                .is_ok()
        })
}

/// Writes one file over another without a new one in its place. The room it needs is taken first, so that a full disk is
/// noticed while the old text is still there.
fn pour(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let long = source.metadata()?.len();
    let mut target = OpenOptions::new().write(true).open(to)?;
    let old = target.metadata()?.len();
    if long > old {
        let more = rustix::fs::fallocate(
            &target,
            rustix::fs::FallocateFlags::KEEP_SIZE,
            old,
            long - old,
        );
        match more {
            Err(rustix::io::Errno::NOSPC) => return Err(ErrorKind::StorageFull.into()),
            // Not every file system can do that.
            _ => {}
        }
    }
    io::copy(&mut source, &mut target)?;
    target.set_len(long)?;
    target.sync_all()
}

/// What went wrong, in words.
pub fn said(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "The folder isn’t there any more.".into(),
        ErrorKind::PermissionDenied => "You aren’t allowed to do that.".into(),
        ErrorKind::StorageFull => "There is no room left on the disk.".into(),
        ErrorKind::QuotaExceeded => "You have no room left on this disk.".into(),
        ErrorKind::ReadOnlyFilesystem => "Nothing can be written on this disk.".into(),
        ErrorKind::IsADirectory => "It is a folder.".into(),
        _ => format!("The disk says: {error}."),
    }
}
