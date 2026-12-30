//! Marks for a folder and everything below it.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};

use crate::{Arrivals, FILE, FOLDER, Group};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Marked {
    pub files: usize,
    pub folders: usize,
    /// Files that have a name somewhere else, too. Whoever knows that name reaches the same file, so the mark covers it.
    pub linked: usize,
}

/// Marks `name` in `folder`, and everything below it if it is a folder. No link is followed.
///
/// This opens folders that have a mark already, so another thread has to answer meanwhile. Each folder is marked before it is
/// listed: what somebody makes in it afterwards is told to `arrivals`.
pub fn mark_all(
    group: &Group,
    arrivals: Option<&Arrivals>,
    folder: impl AsFd,
    name: &Path,
) -> io::Result<Marked> {
    let mut marked = Marked::default();
    let what = statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(what.st_mode) != FileType::Directory {
        file(group, folder, name, &mut marked)?;
        return Ok(marked);
    }
    let mut open = vec![enter(group, arrivals, folder, name)?];
    marked.folders += 1;
    while let Some(folder) = open.pop() {
        for entry in Dir::read_from(&folder)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            let name = Path::new(std::ffi::OsStr::from_bytes(name));
            let sort = match entry.file_type() {
                // Not every file system says it here.
                FileType::Unknown => statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW)
                    .map(|what| FileType::from_raw_mode(what.st_mode)),
                sort => Ok(sort),
            };
            // Whatever is gone by now needs no mark.
            let done = match sort {
                Ok(FileType::Directory) => enter(group, arrivals, &folder, name).map(|below| {
                    marked.folders += 1;
                    open.push(below);
                }),
                Ok(FileType::RegularFile) => file(group, &folder, name, &mut marked),
                _ => Ok(()),
            };
            match done {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(marked)
}

fn file(group: &Group, folder: impl AsFd, name: &Path, marked: &mut Marked) -> io::Result<()> {
    group.mark(&folder, name, FILE)?;
    marked.files += 1;
    if statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW)?.st_nlink > 1 {
        marked.linked += 1;
    }
    Ok(())
}

fn enter(
    group: &Group,
    arrivals: Option<&Arrivals>,
    folder: impl AsFd,
    name: &Path,
) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let below = openat(folder, name, flags, Mode::empty())?;
    if let Some(arrivals) = arrivals {
        arrivals.watch(&below)?;
    }
    group.mark(&below, Path::new("."), FOLDER)?;
    Ok(below)
}
