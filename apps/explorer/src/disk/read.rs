//! Reads what is in a folder.

use super::{Stop, Trouble, is_unfinished};
use crate::kinds::{self, Kind};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// One file or folder in a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// A folder, or a link to one.
    pub folder: bool,
    /// Where a link leads.
    pub link: Option<PathBuf>,
    /// A link to nowhere.
    pub broken: bool,
    /// Bytes. For a folder nothing that means anything to a person.
    pub size: u64,
    /// How many things are in a folder. `None` until somebody has counted, or if nobody may.
    pub items: Option<u64>,
    /// Seconds since 1970.
    pub changed: i64,
}

impl Entry {
    pub fn is_hidden(&self) -> bool {
        self.name.as_bytes().starts_with(b".")
    }

    /// The name as text, if it is text.
    pub fn text(&self) -> Option<&str> {
        self.name.to_str()
    }
}

/// Everything in a folder, in the order of the disk. Files that vanish meanwhile are left out.
pub fn read(folder: &Path, stop: &Stop) -> Result<Vec<Entry>, Trouble> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let dir = rustix::fs::open(folder, flags, Mode::empty())?;
    let mut entries = Vec::new();
    for entry in rustix::fs::Dir::read_from(&dir)? {
        if stop.is_set() {
            break;
        }
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name == "." || name == ".." || is_unfinished(name) {
            continue;
        }
        let Ok(stat) = rustix::fs::statat(&dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)
        else {
            continue;
        };
        entries.push(match FileType::from_raw_mode(stat.st_mode) {
            FileType::Symlink => {
                let target = rustix::fs::statat(&dir, entry.file_name(), AtFlags::empty());
                let link = rustix::fs::readlinkat(&dir, entry.file_name(), Vec::new())
                    .map(|link| PathBuf::from(OsStr::from_bytes(link.to_bytes())))
                    .unwrap_or_default();
                match target {
                    Ok(target) => entry_of(name, &target, Some(link)),
                    Err(_) => Entry {
                        broken: true,
                        ..entry_of(name, &stat, Some(link))
                    },
                }
            }
            _ => entry_of(name, &stat, None),
        });
    }
    Ok(entries)
}

fn entry_of(name: &OsStr, stat: &Stat, link: Option<PathBuf>) -> Entry {
    let folder = super::is_folder(stat);
    let runs = stat.st_mode & 0o111 != 0;
    Entry {
        name: name.to_owned(),
        kind: if folder {
            Kind::Folder
        } else {
            kinds::kind_of(&name.to_string_lossy(), runs)
        },
        folder,
        link,
        broken: false,
        size: stat.st_size.try_into().unwrap_or(0),
        items: None,
        changed: stat.st_mtime,
    }
}

/// How many things a window of this folder would show. `None` if it can't be opened.
pub fn count(folder: &Path, hidden: bool) -> Option<u64> {
    let entries = std::fs::read_dir(folder).ok()?;
    let shows =
        |name: &OsStr| (hidden || !name.as_bytes().starts_with(b".")) && !is_unfinished(name);
    Some(
        entries
            .filter_map(Result::ok)
            .filter(|entry| shows(&entry.file_name()))
            .count() as u64,
    )
}

/// The first bytes of a file, for finding out what it is. Empty if it can't be read, and for anything but a file: opening
/// a pipe could wait for ever.
pub fn head(path: &Path, most: usize) -> Vec<u8> {
    use std::io::Read;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    let Ok(file) = rustix::fs::open(path, flags, Mode::empty()) else {
        return Vec::new();
    };
    let is_file = rustix::fs::fstat(&file)
        .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile);
    let mut head = Vec::new();
    if is_file {
        // What was read before an error still says something.
        let _ = std::fs::File::from(file)
            .take(most as u64)
            .read_to_end(&mut head);
    }
    head
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn by_name(entries: &[Entry], name: &str) -> Entry {
        let found = entries.iter().find(|e| e.name == name);
        found.unwrap_or_else(|| panic!("{name} is missing")).clone()
    }

    #[test]
    fn reads_files_folders_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir(at("film")).unwrap();
        fs::write(at("film/a"), "").unwrap();
        fs::write(at("film/.b"), "").unwrap();
        fs::write(at("notes.txt"), "four").unwrap();
        fs::write(at(".doma-unfinished-1"), "x").unwrap();
        symlink("film", at("way")).unwrap();
        symlink("nowhere", at("lost")).unwrap();
        symlink("circle", at("circle")).unwrap();
        let entries = read(dir.path(), &Stop::default()).unwrap();
        assert_eq!(entries.len(), 5);
        let notes = by_name(&entries, "notes.txt");
        assert_eq!(
            (notes.kind, notes.size, notes.folder),
            (Kind::Text, 4, false)
        );
        assert_eq!(by_name(&entries, "film").kind, Kind::Folder);
        let way = by_name(&entries, "way");
        assert!(way.folder && way.link == Some("film".into()));
        assert!(by_name(&entries, "lost").broken && by_name(&entries, "circle").broken);
        assert_eq!(count(&at("film"), false), Some(1));
        assert_eq!(count(&at("film"), true), Some(2));
        assert_eq!(count(&at("notes.txt"), true), None);
    }

    #[test]
    fn says_why_a_folder_cant_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let why = |name: &str| {
            read(&dir.path().join(name), &Stop::default())
                .unwrap_err()
                .0
        };
        assert_eq!(why("gone"), "it isn't there any more");
        fs::write(dir.path().join("file"), "").unwrap();
        assert_eq!(why("file"), "it isn't a folder");
    }

    #[test]
    fn a_pipe_is_never_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &pipe,
            FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        assert!(head(&pipe, 10).is_empty());
        assert_eq!(read(dir.path(), &Stop::default()).unwrap().len(), 1);
    }
}
