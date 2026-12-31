//! Changing a file of the owner, whole or not at all. Whatever it is may have been put there by somebody else.

use rustix::fs::{Mode, OFlags};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// No file with settings or keys is longer.
const LARGEST: u64 = 4 * 1024 * 1024;

/// The text of a file, and the file as it was then.
pub(crate) struct Text {
    pub text: Zeroizing<String>,
    pub mode: u32,
    /// Its place on the disk, its size and when it changed. A program can set the time of the change back, but not `ctime`.
    stamp: (u64, u64, u64, i64, i64),
}

fn odd(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, why)
}

/// Where a file really is. Some people keep their settings in another folder and link them.
pub(crate) fn real(path: &Path) -> io::Result<PathBuf> {
    match path.symlink_metadata() {
        Ok(known) if known.is_symlink() => {
            let real = path.canonicalize()?;
            match real.starts_with("/nix/store") {
                true => Err(odd(
                    "it belongs to a setup that Home Manager or another program writes",
                )),
                false => Ok(real),
            }
        }
        _ => Ok(path.into()),
    }
}

/// `None` if there is no such file. A pipe, a device or something very large is an error, and nothing waits.
pub(crate) fn read(path: &Path) -> io::Result<Option<Text>> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = match rustix::fs::open(path, flags, Mode::empty()) {
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        file => File::from(file?),
    };
    let known = file.metadata()?;
    if !known.is_file() {
        return Err(odd("it isn't a file"));
    }
    if known.len() > LARGEST {
        return Err(odd("it is too large"));
    }
    // Its whole length at once, so that no copy of a key is left behind when it grows.
    let mut text = Zeroizing::new(String::with_capacity(known.len() as usize + 1));
    let read = (&file).take(known.len()).read_to_string(&mut text);
    read.map_err(|_| odd("it isn't text"))?;
    Ok(Some(Text {
        text,
        mode: known.permissions().mode() & 0o7777,
        stamp: (
            known.dev(),
            known.ino(),
            known.size(),
            known.ctime(),
            known.ctime_nsec(),
        ),
    }))
}

/// Whether the file is still as it was when it was read.
pub(crate) fn is_as_before(path: &Path, before: Option<&Text>) -> io::Result<bool> {
    let now = read(path)?;
    let stamp = |text: &Text| text.stamp;
    Ok(now.as_ref().map(stamp) == before.map(stamp))
}

/// Puts a file with this text into the place of `path`, and waits until the disk has it. `None` takes the file away.
pub(crate) fn write(path: &Path, text: Option<&str>, mode: u32) -> io::Result<()> {
    let folder = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let Some(text) = text else {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => return File::open(folder)?.sync_all(),
        }
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().ok_or(ErrorKind::InvalidInput)?);
    name.push(".doma-new");
    let new = path.with_file_name(name);
    // One that was left behind, or that somebody has put there.
    match std::fs::remove_file(&new) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = File::from(rustix::fs::open(&new, flags, Mode::RUSR | Mode::WUSR)?);
    let written = (|| {
        file.write_all(text.as_bytes())?;
        file.set_permissions(PermissionsExt::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&new, path)?;
        File::open(folder)?.sync_all()
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_file_is_changed_whole_and_somebody_elses_stays() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::write(at("other"), "stays").unwrap();
        // In the place where the new one is written.
        symlink(at("other"), at(".config.doma-new")).unwrap();
        std::fs::write(at("config"), "old").unwrap();
        let before = read(&at("config")).unwrap().unwrap();
        assert!(is_as_before(&at("config"), Some(&before)).unwrap());
        write(&at("config"), Some("new"), 0o640).unwrap();
        assert!(!is_as_before(&at("config"), Some(&before)).unwrap());
        assert_eq!(std::fs::read_to_string(at("config")).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(at("config")).unwrap().mode() & 0o7777,
            0o640
        );
        assert_eq!(std::fs::read_to_string(at("other")).unwrap(), "stays");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
        write(&at("new/config"), Some("a"), 0o600).unwrap();
        write(&at("new/config"), None, 0).unwrap();
        write(&at("new/config"), None, 0).unwrap();
        assert!(read(&at("new/config")).unwrap().is_none());
    }

    #[test]
    fn only_plain_files_are_read_and_nothing_waits() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        rustix::fs::mkfifoat(rustix::fs::CWD, at("pipe"), Mode::RUSR | Mode::WUSR).unwrap();
        std::fs::write(at("bytes"), [0xff, 0]).unwrap();
        std::fs::write(at("note"), "a").unwrap();
        symlink(at("note"), at("link")).unwrap();
        for name in ["pipe", "bytes", "link", "."] {
            assert!(read(&at(name)).is_err(), "{name}");
        }
        assert!(read(Path::new("/dev/zero")).is_err());
        assert_eq!(
            real(&at("link")).unwrap(),
            at("note").canonicalize().unwrap()
        );
        assert_eq!(real(&at("nothing")).unwrap(), at("nothing"));
        symlink("/nix/store/x-config", at("nix")).unwrap();
        assert!(real(&at("nix")).is_err());
    }
}
