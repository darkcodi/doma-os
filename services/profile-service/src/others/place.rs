//! Puts files into the home folder without ever replacing one of the owner's, and without ever writing through a
//! symbolic link: the file may come from a stranger, and so may a link on the way to it.

use crate::{Failure, Result};
use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, RenameFlags, ResolveFlags, fstat, mkdirat, openat,
    openat2, readlinkat, renameat_with, statat, symlinkat, unlinkat,
};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// Numbers after a name of its own, before Doma gives up.
const MOST_NAMES: u32 = 1000;

/// What to put there.
#[derive(Debug, Clone, Copy)]
pub enum Content<'a> {
    /// A copy of this file. On Btrfs it shares its data with the original.
    File(&'a Path),
    Bytes {
        bytes: &'a [u8],
        /// Permission bits.
        mode: u32,
    },
    /// A symbolic link that points here.
    Link(&'a Path),
}

/// Where it ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// At its own place.
    There,
    /// It was there already, byte for byte.
    Same,
    /// Another file has its place, so it got a name of its own. The path starts with `~/`.
    Beside(String),
    /// A folder on the way is a symbolic link, or a file. Nothing was written.
    InTheWay,
}

/// The owner's home folder.
#[derive(Debug)]
pub struct Home {
    root: OwnedFd,
    path: PathBuf,
}

impl Home {
    pub fn open(path: &Path) -> Result<Home> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let root = openat2(CWD, path, flags, Mode::empty(), ResolveFlags::empty())
            .map_err(Failure::os(path))?;
        Ok(Home {
            root,
            path: path.to_owned(),
        })
    }

    /// Whether anything is at this path, a broken link included.
    pub fn has(&self, path: &str) -> bool {
        let Ok(below) = below(path) else { return false };
        std::fs::symlink_metadata(self.path.join(below)).is_ok()
    }

    /// Puts something at `path`, which starts with `~/`. If something else is there, it goes beside it, with `label` in
    /// its name: `~/notes (from Amber).txt`.
    pub fn put(&self, path: &str, content: Content, label: &str) -> Result<Placed> {
        let below = below(path)?;
        let name = below
            .file_name()
            .ok_or_else(|| Failure::refused(format!("{path} doesn't name a file.")))?;
        let parent = below.parent().unwrap_or(Path::new(""));
        let folder = match self.folder(parent) {
            Ok(folder) => folder,
            // A link, or a file with the name of a folder.
            Err(Errno::LOOP | Errno::NOTDIR | Errno::XDEV) => return Ok(Placed::InTheWay),
            Err(error) => return Err(Failure::os(self.path.join(parent))(error)),
        };
        let at = |error: io::Error| Failure::io(path)(error);
        // Most of the time it isn't there, and then nothing has to be compared.
        if is_same(&folder, name, content).map_err(at)? {
            return Ok(Placed::Same);
        }
        let draft = Draft::new(&folder, content).map_err(at)?;
        if draft.take(name).map_err(at)? {
            crate::written::note(path);
            return Ok(Placed::There);
        }
        for number in 1..MOST_NAMES {
            let name = beside(name, label, number);
            if is_same(&folder, &name, content).map_err(at)? || draft.take(&name).map_err(at)? {
                let shown = parent.join(&name);
                return Ok(Placed::Beside(format!("~/{}", shown.display())));
            }
        }
        Err(Failure::refused(format!(
            "There are too many files with a name like {path}. Tidy up a little and try again."
        )))
    }

    /// Opens a folder below the home folder, and makes the ones that are missing.
    fn folder(&self, below: &Path) -> rustix::io::Result<OwnedFd> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut folder = openat(&self.root, ".", flags, Mode::empty())?;
        for part in below.components() {
            let Component::Normal(name) = part else {
                return Err(Errno::INVAL);
            };
            folder = match openat(&folder, name, flags, Mode::empty()) {
                Err(Errno::NOENT) => {
                    match mkdirat(&folder, name, Mode::from_raw_mode(0o755)) {
                        // Somebody else was faster, which is just as good.
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(error) => return Err(error),
                    }
                    openat(&folder, name, flags, Mode::empty())?
                }
                other => other?,
            };
        }
        Ok(folder)
    }
}

/// `~/Documents/a.txt` without `~/`. Refuses anything that leaves the home folder.
fn below(path: &str) -> Result<PathBuf> {
    let refuse = || Failure::refused(format!("{path} isn't a file in your home folder."));
    let below = Path::new(path.strip_prefix("~/").ok_or_else(refuse)?);
    let fine = below
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if !fine || below.as_os_str().is_empty() {
        return Err(refuse());
    }
    Ok(below.components().collect())
}

/// `notes.txt` as `notes (from Amber).txt`, then `notes (from Amber) 2.txt`.
pub fn beside(name: &OsStr, label: &str, number: u32) -> PathBuf {
    let name = Path::new(name);
    let mut new = name.file_stem().unwrap_or_default().to_owned();
    // A name in somebody's profile can hold anything but control characters, and a file name can't hold a slash.
    let label: String = label
        .chars()
        .map(|c| if c == '/' || c.is_control() { '-' } else { c })
        .take(60)
        .collect();
    new.push(format!(" ({label})"));
    if number > 1 {
        new.push(format!(" {number}"));
    }
    if let Some(ending) = name.extension() {
        new.push(".");
        new.push(ending);
    }
    new.into()
}

fn mode_of(content: Content) -> io::Result<u32> {
    Ok(match content {
        Content::File(path) => {
            use std::os::unix::fs::PermissionsExt;
            // Whatever else somebody set on it, only this one bit means something here.
            match std::fs::symlink_metadata(path)?.permissions().mode() & 0o100 {
                0 => 0o644,
                _ => 0o755,
            }
        }
        Content::Bytes { mode, .. } => mode,
        Content::Link(_) => 0o777,
    })
}

/// Opens the content of a file, without following a link.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = openat(CWD, path, flags, Mode::empty())?;
    if FileType::from_raw_mode(fstat(&file)?.st_mode) != FileType::RegularFile {
        return Err(io::Error::other("it isn't an ordinary file"));
    }
    Ok(file.into())
}

/// Whether exactly this is there already.
fn is_same(folder: &OwnedFd, name: impl AsRef<Path>, content: Content) -> io::Result<bool> {
    let name = name.as_ref();
    let there = match statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(there) => there,
        Err(Errno::NOENT) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let kind = FileType::from_raw_mode(there.st_mode);
    if let Content::Link(target) = content {
        return Ok(kind == FileType::Symlink
            && readlinkat(folder, name, Vec::new())?.as_bytes() == target.as_os_str().as_bytes());
    }
    if kind != FileType::RegularFile {
        return Ok(false);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let mut there = File::from(match openat(folder, name, flags, Mode::empty()) {
        Ok(there) => there,
        // The owner can't read it either, so it certainly isn't this one.
        Err(Errno::ACCESS | Errno::NOENT | Errno::LOOP) => return Ok(false),
        Err(error) => return Err(error.into()),
    });
    match content {
        Content::File(path) => {
            let mut file = open(path)?;
            if file.metadata()?.len() != there.metadata()?.len() {
                return Ok(false);
            }
            same_bytes(&mut file, &mut there)
        }
        Content::Bytes { mut bytes, .. } => Ok(
            there.metadata()?.len() == bytes.len() as u64 && same_bytes(&mut bytes, &mut there)?
        ),
        Content::Link(_) => Ok(false),
    }
}

pub(crate) fn same_bytes(a: &mut dyn Read, b: &mut dyn Read) -> io::Result<bool> {
    let fill = |from: &mut dyn Read, buffer: &mut [u8]| -> io::Result<usize> {
        let mut full = 0;
        while full < buffer.len() {
            match from.read(&mut buffer[full..]) {
                Ok(0) => break,
                Ok(read) => full += read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(full)
    };
    let (mut one, mut two) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    loop {
        let (read, other) = (fill(a, &mut one)?, fill(b, &mut two)?);
        if one[..read] != two[..other] {
            return Ok(false);
        }
        if read == 0 {
            return Ok(true);
        }
    }
}

/// Copies a file, sharing the data where the file system can.
pub(crate) fn copy(mut from: File, mut to: &File) -> io::Result<()> {
    if rustix::fs::ioctl_ficlone(to, &from).is_err() {
        io::copy(&mut from, &mut to)?;
    }
    Ok(())
}

/// Complete, and not yet at its place. Goes away unless it gets one.
struct Draft<'a> {
    folder: &'a OwnedFd,
    name: String,
}

impl<'a> Draft<'a> {
    fn new(folder: &'a OwnedFd, content: Content) -> io::Result<Draft<'a>> {
        let mode = mode_of(content)?;
        let mut number = 0;
        loop {
            let draft = Draft {
                folder,
                name: format!(".doma-{}-{number}.part", std::process::id()),
            };
            let taken = match content {
                Content::Link(target) => symlinkat(target, folder, &draft.name),
                _ => {
                    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
                    let made = openat(folder, &draft.name, flags, Mode::from_raw_mode(mode));
                    match made {
                        Ok(file) => {
                            let mut file = File::from(file);
                            match content {
                                Content::File(path) => copy(open(path)?, &file)?,
                                Content::Bytes { bytes, .. } => file.write_all(bytes)?,
                                Content::Link(_) => {}
                            }
                            file.sync_all()?;
                            Ok(())
                        }
                        Err(error) => Err(error),
                    }
                }
            };
            match taken {
                Ok(()) => return Ok(draft),
                Err(Errno::EXIST) if number < 100 => {
                    std::mem::forget(draft);
                    number += 1;
                }
                Err(error) => {
                    // It was never made, so there is nothing to clear away.
                    std::mem::forget(draft);
                    return Err(error.into());
                }
            }
        }
    }

    /// Gives it its name, if nothing else has it.
    fn take(&self, name: impl AsRef<Path>) -> io::Result<bool> {
        let name = name.as_ref();
        match renameat_with(
            self.folder,
            &self.name,
            self.folder,
            name,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(true),
            Err(Errno::EXIST) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for Draft<'_> {
    fn drop(&mut self) {
        // Gone already once it has its place.
        let _ = unlinkat(self.folder, &self.name, AtFlags::empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn bytes(text: &str) -> Content<'_> {
        Content::Bytes {
            bytes: text.as_bytes(),
            mode: 0o644,
        }
    }

    #[test]
    fn a_file_of_the_owner_is_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::open(folder.path()).unwrap();
        let read = |path: &str| std::fs::read_to_string(folder.path().join(path)).unwrap();

        let put = |path: &str, text: &str| home.put(path, bytes(text), "from Amber").unwrap();
        assert_eq!(put("~/a/b/notes.txt", "one"), Placed::There);
        assert_eq!(put("~/a/b/notes.txt", "one"), Placed::Same);
        let beside = |path: &str| Placed::Beside(path.into());
        assert_eq!(
            put("~/a/b/notes.txt", "two"),
            beside("~/a/b/notes (from Amber).txt")
        );
        // Asking again doesn't make yet another one.
        assert_eq!(
            put("~/a/b/notes.txt", "two"),
            beside("~/a/b/notes (from Amber).txt")
        );
        assert_eq!(
            put("~/a/b/notes.txt", "three"),
            beside("~/a/b/notes (from Amber) 2.txt")
        );
        assert_eq!(read("a/b/notes.txt"), "one");
        assert_eq!(read("a/b/notes (from Amber).txt"), "two");
        assert_eq!(read("a/b/notes (from Amber) 2.txt"), "three");
        assert_eq!(put("~/.bashrc", "x"), Placed::There);
        assert_eq!(put("~/.bashrc", "y"), beside("~/.bashrc (from Amber)"));
        // A folder counts as something that is there.
        assert_eq!(put("~/a/b", "x"), beside("~/a/b (from Amber)"));
        // Nothing unfinished stays behind.
        let left = walk(folder.path());
        assert!(!left.iter().any(|name| name.contains(".part")), "{left:?}");
    }

    fn walk(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            found.push(entry.file_name().to_string_lossy().into_owned());
            if entry.file_type().unwrap().is_dir() {
                found.extend(walk(&entry.path()));
            }
        }
        found
    }

    #[test]
    fn nothing_is_written_through_a_link() {
        let folder = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), folder.path().join("elsewhere")).unwrap();
        std::fs::write(folder.path().join("file"), "").unwrap();
        let home = Home::open(folder.path()).unwrap();
        for path in ["~/elsewhere/keys", "~/elsewhere/a/b", "~/file/x"] {
            assert_eq!(
                home.put(path, bytes("x"), "x").unwrap(),
                Placed::InTheWay,
                "{path}"
            );
        }
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
        // A link at the very place is a file of the owner's like any other.
        symlink(outside.path().join("target"), folder.path().join("link")).unwrap();
        assert_eq!(
            home.put("~/link", bytes("x"), "new").unwrap(),
            Placed::Beside("~/link (new)".into())
        );
        assert!(!outside.path().join("target").exists());
        for path in ["~/../x", "/etc/x", "~/", "~/a/../../x", "x"] {
            assert!(home.put(path, bytes("x"), "x").is_err(), "{path}");
        }
    }

    #[test]
    fn links_and_programs_stay_what_they_are() {
        let folder = tempfile::tempdir().unwrap();
        let from = tempfile::tempdir().unwrap();
        let script = from.path().join("script");
        std::fs::write(&script, "#!/bin/sh").unwrap();
        std::fs::set_permissions(&script, PermissionsExt::from_mode(0o6775)).unwrap();
        let home = Home::open(folder.path()).unwrap();
        assert_eq!(
            home.put("~/run", Content::File(&script), "x").unwrap(),
            Placed::There
        );
        let mode = std::fs::metadata(folder.path().join("run"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7700, 0o700, "no special bits come along");

        let target = Path::new("../somewhere");
        assert_eq!(
            home.put("~/l", Content::Link(target), "x").unwrap(),
            Placed::There
        );
        assert_eq!(
            home.put("~/l", Content::Link(target), "x").unwrap(),
            Placed::Same
        );
        assert_eq!(std::fs::read_link(folder.path().join("l")).unwrap(), target);
        // A link where a file should be read isn't followed.
        assert!(
            home.put("~/m", Content::File(&folder.path().join("l")), "x")
                .is_err()
        );
    }

    #[test]
    fn a_label_cant_lead_anywhere() {
        let name = beside(OsStr::new("a.txt"), "from ../../x\n", 1);
        assert_eq!(name, Path::new("a (from ..-..-x-).txt"));
    }
}
