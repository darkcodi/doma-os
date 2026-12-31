//! The folder of the service, `/var/lib/doma-keys`. **What is written is there after a power cut, or what was there before.** Whoever calls
//! hears `Ok` only once it is on the disk, because somebody deletes an old file after that.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Where **Start anew** puts what nobody can open: `before-1798639200`.
const ASIDE: &str = "before-";
/// What a power cut in the middle of [`write`] leaves.
const LEFT: &str = ".new";
/// Many times what a new vault takes.
const ROOM: usize = 256 * 1024;
/// The setup leaves the key from the 24 words here, for the first sign-in. It is no entry, and a new key opens nothing less because of it.
pub const ARRIVE: &str = "arrive";

/// Beside it first, and then in its place, so that one of the two is always whole.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(LEFT);
    let beside = folder.join(name);
    match fs::remove_file(&beside) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let written = || {
        let mut options = OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&beside, path)
    };
    if let Err(e) = written() {
        // With a full disk, half a file would only be in the way of the next one.
        let _ = fs::remove_file(&beside);
        return Err(e);
    }
    File::open(folder)?.sync_all()
}

/// Every file below a folder, by its path in there. Leftovers don't count.
pub fn files(folder: &Path) -> io::Result<BTreeMap<String, Vec<u8>>> {
    let mut all = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        let inside = match fs::read_dir(&next) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            inside => inside?,
        };
        for file in inside {
            let path = file?.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(folder).unwrap_or(&path);
            let name = name.to_string_lossy().into_owned();
            if !name.ends_with(LEFT) {
                all.insert(name, fs::read(&path)?);
            }
        }
    }
    Ok(all)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    for (name, bytes) in files(from)? {
        let path = to.join(name);
        fs::create_dir_all(path.parent().unwrap_or(to))?;
        write(&path, &bytes)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Disk {
    folder: PathBuf,
}

impl Disk {
    pub fn at(folder: impl Into<PathBuf>) -> io::Result<Disk> {
        let folder = folder.into();
        fs::create_dir_all(&folder)?;
        Ok(Disk { folder })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// `None` only if there is no such file. A disk that can't be read is an error, and never looks like an empty one.
    pub fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        write(&self.path(name), bytes)
    }

    pub fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.path(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => File::open(&self.folder)?.sync_all(),
        }
    }

    /// Whether something new can be written. It is tried out, because a number of free bytes says little about it.
    pub fn has_room(&self) -> io::Result<()> {
        // Random, or a disk that packs its files would find room for it.
        let bytes: Vec<u8> = (0..ROOM / 1024)
            .flat_map(|_| crate::slots::random::<1024>())
            .collect();
        let path = self.path(&format!("room{LEFT}"));
        let written = || {
            let mut file = File::create(&path)?;
            file.write_all(&bytes)?;
            file.sync_all()
        };
        let done = written();
        let _ = fs::remove_file(&path);
        done
    }

    /// Everything but what doesn't count: leftovers, empty folders and what was put aside.
    fn names(&self) -> io::Result<Vec<PathBuf>> {
        let mut names = Vec::new();
        for file in fs::read_dir(&self.folder)? {
            let file = file?;
            let name = file.file_name();
            let name = name.to_string_lossy();
            let is_empty = || {
                let inside = fs::read_dir(file.path());
                inside.is_ok_and(|mut inside| inside.next().is_none())
            };
            if !name.starts_with(ASIDE) && !name.ends_with(LEFT) && name != ARRIVE && !is_empty() {
                names.push(file.path());
            }
        }
        Ok(names)
    }

    /// Whether nobody has ever had anything in here. **Only then may a new key be made.** Everything else could be entries that another key
    /// opens.
    pub fn is_untouched(&self) -> io::Result<bool> {
        Ok(self.names()?.is_empty())
    }

    /// Puts everything into a folder of its own and deletes nothing. After a power cut in the middle, the rest is still here, and the next
    /// time puts that aside, too.
    ///
    /// The folder `stays` is only copied, before anything else moves. **It never leaves its place,** because without it this one would look
    /// as if nobody had ever had anything in here.
    pub fn put_aside(&self, seconds: i64, stays: Option<&str>) -> io::Result<PathBuf> {
        let aside = (0..)
            .map(|more| self.path(&format!("{ASIDE}{}", seconds + more)))
            .find(|path| !path.exists())
            .ok_or(ErrorKind::AlreadyExists)?;
        fs::create_dir(&aside)?;
        if let Some(stays) = stays
            && let Err(e) = copy(&self.path(stays), &aside.join(stays))
        {
            // The disk is full, for example. Nothing has moved yet, and this is only half a copy.
            let _ = fs::remove_dir_all(&aside);
            return Err(e);
        }
        // What opens it goes last. Without the rest beside it, it would open nothing.
        let mut names = self.names()?;
        names.retain(|path| path.file_name() != stays.map(OsStr::new));
        names.sort_by_key(|path| path.file_name() == Some(OsStr::new("slots.json")));
        for path in names {
            fs::rename(&path, aside.join(path.file_name().unwrap_or_default()))?;
        }
        File::open(&aside)?.sync_all()?;
        File::open(&self.folder)?.sync_all()?;
        Ok(aside)
    }
}

/// A sentence for the owner about a file that couldn't be written.
pub fn why(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "The disk is full, so nothing new can be saved.".into()
        }
        ErrorKind::ReadOnlyFilesystem => "The disk can only be read.".into(),
        _ => format!("The disk has a problem: {error}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_and_what_was_put_aside_dont_count_and_everything_else_does() {
        let folder = tempfile::tempdir().unwrap();
        let disk = Disk::at(folder.path()).unwrap();
        assert!(disk.is_untouched().unwrap());
        fs::write(disk.path("slots.json.new"), "half").unwrap();
        fs::create_dir(disk.path("apps")).unwrap();
        fs::write(disk.path(ARRIVE), "from the setup").unwrap();
        assert!(disk.is_untouched().unwrap());
        fs::write(disk.path("apps/0123"), "sealed").unwrap();
        assert!(!disk.is_untouched().unwrap());
        disk.write("slots.json", b"{}").unwrap();
        assert!(!disk.path("slots.json.new").exists());

        let aside = disk.put_aside(7, None).unwrap();
        assert!(disk.is_untouched().unwrap());
        assert_eq!(fs::read(aside.join("apps/0123")).unwrap(), b"sealed");
        assert_eq!(fs::read(aside.join("slots.json")).unwrap(), b"{}");
        disk.write("slots.json", b"again").unwrap();
        assert_ne!(
            disk.put_aside(7, None).unwrap(),
            aside,
            "it never writes over it"
        );
    }

    #[test]
    fn what_stays_is_copied_whole_before_anything_moves() {
        let folder = tempfile::tempdir().unwrap();
        let disk = Disk::at(folder.path()).unwrap();
        fs::create_dir_all(disk.path("set/entries/0")).unwrap();
        fs::write(disk.path("set/entries/0/12"), "sealed").unwrap();
        fs::write(disk.path("slots.json"), "cut off").unwrap();
        // A name that is longer than a name can be with what `write` adds to it, so the copy fails in the middle, as on a full disk.
        let odd = disk.path(&format!("set/entries/{}", "x".repeat(253)));
        fs::write(&odd, "").unwrap();
        assert!(disk.put_aside(7, Some("set")).is_err());
        assert!(!disk.path("before-7").exists());
        assert_eq!(fs::read(disk.path("slots.json")).unwrap(), b"cut off");

        fs::remove_file(odd).unwrap();
        let aside = disk.put_aside(7, Some("set")).unwrap();
        for set in [disk.path("set"), aside.join("set")] {
            assert_eq!(fs::read(set.join("entries/0/12")).unwrap(), b"sealed");
        }
        assert!(!disk.path("slots.json").exists() && aside.join("slots.json").exists());
        assert!(!disk.is_untouched().unwrap());
    }

    #[test]
    fn a_folder_that_nobody_can_read_isnt_empty() {
        let disk = Disk {
            folder: "/nowhere/at/all".into(),
        };
        assert!(disk.is_untouched().is_err());
        let file = tempfile::NamedTempFile::new().unwrap();
        let disk = Disk {
            folder: file.path().into(),
        };
        assert!(disk.read("slots.json").is_err());
    }
}
