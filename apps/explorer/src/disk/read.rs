//! Reads what is in a folder.

use super::{Stop, Trouble, is_unfinished};
use crate::kinds::{self, Kind};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, Statx, StatxFlags};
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
    /// The same. Not every disk remembers it.
    pub created: Option<i64>,
}

impl Entry {
    /// Shortcuts use the icon and app of what they open, even after a rename.
    pub fn target_or_name(&self) -> &Path {
        self.link
            .as_deref()
            .filter(|target| target.is_absolute() && !self.broken)
            .unwrap_or_else(|| Path::new(&self.name))
    }

    pub fn is_hidden(&self) -> bool {
        self.name.as_bytes().starts_with(b".")
    }

    /// The name to show. What was found in a folder below has its whole way there as its name.
    pub fn shown_name(&self) -> String {
        crate::home::shown(Path::new(&self.name).file_name().unwrap_or(&self.name))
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
        // With the day it was made, which costs nothing more this way.
        let look = |how| {
            let all = StatxFlags::BASIC_STATS | StatxFlags::BTIME;
            rustix::fs::statx(&dir, entry.file_name(), how, all)
        };
        let Ok(stat) = look(AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        entries.push(match type_of(&stat) {
            FileType::Symlink => {
                let target = look(AtFlags::empty());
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

/// Everything in a folder and in all folders below that has these words in its name, but never more than `most`. The names
/// are the ways there from the folder.
pub fn find(folder: &Path, words: &str, hidden: bool, most: usize, stop: &Stop) -> Vec<Entry> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let mut found = Vec::new();
    // What is near comes first.
    let mut waiting = std::collections::VecDeque::from([PathBuf::new()]);
    while let Some(way) = waiting.pop_front() {
        // Folders that nobody may read have nothing to show.
        for mut entry in read(&folder.join(&way), stop).unwrap_or_default() {
            if stop.is_set() || found.len() >= most {
                return found;
            }
            if entry.is_hidden() && !hidden {
                continue;
            }
            let there = way.join(&entry.name);
            let name = entry.name.to_string_lossy().to_lowercase();
            // A link may lead back up.
            if entry.folder && entry.link.is_none() {
                waiting.push_back(there.clone());
            }
            if words.iter().all(|word| name.contains(word.as_str())) {
                entry.name = there.into_os_string();
                found.push(entry);
            }
        }
    }
    found
}

/// The folders in a folder by name, and whether there are folders in them. For the tree.
pub fn branch(folder: &Path) -> Vec<(OsString, bool)> {
    let inside = |folder: &Path| {
        let entries = std::fs::read_dir(folder)
            .ok()
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.file_name())
            .filter(|name| !name.as_bytes().starts_with(b".") && !is_unfinished(name))
    };
    let mut folders: Vec<(OsString, bool)> = inside(folder)
        .map(|name| {
            let more = inside(&folder.join(&name)).next().is_some();
            (name, more)
        })
        .collect();
    folders.sort_by(|(a, _), (b, _)| {
        crate::model::natural(&a.to_string_lossy(), &b.to_string_lossy())
    });
    folders
}

/// The first folders whose names begin like this, in the order of a window, and whether these are all. For the address.
/// Nothing is asked about the rest, so it is quick with many files, too.
pub fn folders(folder: &Path, begins: &str, most: usize, stop: &Stop) -> (Vec<OsString>, bool) {
    let mut found: Vec<(String, OsString)> = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if stop.is_set() {
            return (Vec::new(), false);
        }
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if !crate::model::fits(&text, begins) || is_unfinished(&name) {
            continue;
        }
        let is_folder = entry.file_type().is_ok_and(|kind| match kind.is_symlink() {
            true => entry.path().is_dir(),
            false => kind.is_dir(),
        });
        if is_folder {
            found.push((text.into_owned(), name));
        }
    }
    found.sort_by(|(a, _), (b, _)| crate::model::natural(a, b));
    let whole = found.len() <= most;
    found.truncate(most);
    (found.into_iter().map(|(_, name)| name).collect(), whole)
}

/// How many bytes are free where a folder is.
pub fn free(folder: &Path) -> Option<u64> {
    let space = rustix::fs::statvfs(folder).ok()?;
    Some(space.f_bavail * space.f_frsize)
}

fn type_of(stat: &Statx) -> FileType {
    FileType::from_raw_mode(stat.stx_mode.into())
}

fn entry_of(name: &OsStr, stat: &Statx, link: Option<PathBuf>) -> Entry {
    let folder = type_of(stat) == FileType::Directory;
    // Everybody may run a link that leads nowhere, but it is no program.
    let link_itself = type_of(stat) == FileType::Symlink;
    let runs = !link_itself && stat.stx_mode & 0o111 != 0;
    let knows_age = stat.stx_mask & StatxFlags::BTIME.bits() != 0;
    Entry {
        name: name.to_owned(),
        kind: if folder {
            Kind::Folder
        } else {
            let target = link
                .as_deref()
                .filter(|path| path.is_absolute() && !link_itself)
                .and_then(Path::file_name);
            kinds::kind_of(&target.unwrap_or(name).to_string_lossy(), runs)
        },
        folder,
        link,
        broken: false,
        size: stat.stx_size,
        items: None,
        changed: stat.stx_mtime.tv_sec,
        created: knows_age.then_some(stat.stx_btime.tv_sec),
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
        fs::create_dir(at("film/cuts")).unwrap();
        fs::write(at("film/cuts/Notes for A.txt"), "").unwrap();
        let find = |words: &str| {
            let found = find(dir.path(), words, false, 100, &Stop::default());
            let mut names: Vec<_> = found
                .iter()
                .map(|e| e.name.to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(find("notes"), ["film/cuts/Notes for A.txt", "notes.txt"]);
        assert_eq!(find("a not"), ["film/cuts/Notes for A.txt"]);
        assert_eq!(branch(dir.path()), [("film".into(), true)]);
        let folders = |begins, most| folders(dir.path(), begins, most, &Stop::default());
        assert_eq!(folders("F", 9), (vec!["film".into()], true));
        assert_eq!(folders("", 0), (vec![], false));
        assert_eq!(folders("n", 9), (vec![], true));
        fs::remove_dir_all(at("film/cuts")).unwrap();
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
