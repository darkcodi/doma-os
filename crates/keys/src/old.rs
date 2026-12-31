//! The files of oo7 in the home folder of the owner, where the passwords of apps were before Doma Keys. The service can't get there, so three
//! programs do it for the service: the desk hands them over and takes them away after 30 days, and the window puts them back before the owner
//! goes to an older Doma.
//!
//! They are encrypted with the password of the sign-in, and nobody here opens them.

use crate::apps::checksum;
use crate::request::Files;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The bus goes along with them, and the kernel takes only so many files at once.
const MOST: usize = 12;
/// Larger than any that somebody has. The service has room for a few of these and not for more.
pub const LONGEST: u64 = 4 << 20;

/// `~/.local/share/keyrings/v1`
pub fn folder() -> Option<PathBuf> {
    let named = |name| std::env::var_os(name).map(PathBuf::from);
    let data = named("XDG_DATA_HOME").filter(|path| path.is_absolute());
    let data = data.or_else(|| Some(named("HOME")?.join(".local/share")))?;
    Some(data.join("keyrings/v1"))
}

/// Links could lead anywhere, and a pipe would make everybody wait.
fn open(path: &Path) -> io::Result<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    match file.metadata()? {
        about if about.is_file() && about.len() <= LONGEST => Ok(file),
        _ => Err(ErrorKind::InvalidInput.into()),
    }
}

fn paths(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.map(|file| file.path());
    let mut files: Vec<PathBuf> = files
        .filter(|path| path.extension().is_some_and(|kind| kind == "keyring"))
        .collect();
    // oo7 has made these two by itself, and there is only room for a few.
    let is_other =
        |path: &PathBuf| !path.ends_with("login.keyring") && !path.ends_with("default.keyring");
    files.sort_by_key(|path| (is_other(path), path.clone()));
    files
}

/// All of them, for [`crate::Client::be_the_desk`].
pub fn files(folder: &Path) -> Vec<File> {
    let files = paths(folder).into_iter();
    files
        .filter_map(|path| open(&path).ok())
        .take(MOST)
        .collect()
}

/// Takes away those with these checksums ([`crate::Event::OldMayGo`]). One that has changed since then stays, because an older Doma has written
/// it. Returns how many are gone.
pub fn remove(folder: &Path, sums: &[String]) -> io::Result<usize> {
    let mut gone = 0;
    for path in paths(folder) {
        let Ok(mut file) = open(&path) else {
            continue;
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        if sums.contains(&checksum(&bytes)) {
            fs::remove_file(&path)?;
            gone += 1;
        }
    }
    if gone > 0 {
        File::open(folder)?.sync_all()?;
    }
    Ok(gone)
}

/// Puts them back for an older Doma ([`crate::Request::OldFiles`]). **A file that is there is never written over.** Returns how many are back,
/// or were still there.
pub fn put_back(folder: &Path, files: &Files) -> io::Result<usize> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let mut back = 0;
    for (name, bytes) in &files.0 {
        // It comes from the service, which had it from the desk.
        if name.contains('/') || !name.ends_with(".keyring") {
            continue;
        }
        let beside = folder.join(format!(".{name}.new"));
        let mut options = OpenOptions::new();
        let options = options.write(true).create(true).truncate(true).mode(0o600);
        let mut file = options.open(&beside)?;
        file.write_all(&bytes.0)?;
        file.sync_all()?;
        // Unlike renaming, this fails if there is one.
        let linked = fs::hard_link(&beside, folder.join(name));
        fs::remove_file(&beside)?;
        match linked {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => back += 1,
        }
    }
    File::open(folder)?.sync_all()?;
    Ok(back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bytes;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_files_go_only_as_they_were_and_come_back_the_same() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("keyrings/v1");
        assert!(files(&folder).is_empty());
        assert_eq!(remove(&folder, &[]).unwrap(), 0);
        let one = Bytes(b"sealed one".to_vec());
        let two = Bytes(b"sealed two".to_vec());
        let all = Files(BTreeMap::from([
            ("login.keyring".into(), one.clone()),
            ("work.keyring".into(), two.clone()),
            ("../evil.keyring".into(), two),
            (".bashrc".into(), one),
        ]));
        assert_eq!(put_back(&folder, &all).unwrap(), 2);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder.join("login.keyring")), 0o600);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        assert_eq!(
            fs::read_dir(home.path().join("keyrings")).unwrap().count(),
            1
        );

        // An older Doma has changed one of them.
        fs::write(folder.join("work.keyring"), "newer").unwrap();
        assert_eq!(put_back(&folder, &all).unwrap(), 2);
        assert_eq!(fs::read(folder.join("work.keyring")).unwrap(), b"newer");
        let sums = [checksum(b"sealed one"), checksum(b"sealed two")];
        assert_eq!(remove(&folder, &sums).unwrap(), 1);
        assert!(folder.join("work.keyring").exists());
    }

    #[test]
    fn only_real_files_are_handed_over() {
        let home = tempfile::tempdir().unwrap();
        let at = |name: &str| home.path().join(name);
        fs::write(at("login.keyring"), "x").unwrap();
        fs::write(at("notes.txt"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", at("link.keyring")).unwrap();
        fs::create_dir(at("folder.keyring")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(at("pipe.keyring"))
            .status();
        assert!(made.unwrap().success());
        assert_eq!(files(home.path()).len(), 1);

        // Those that oo7 makes by itself come first, whatever else somebody has put there.
        for number in 0..20 {
            fs::write(at(&format!("a-{number}.keyring")), "junk").unwrap();
        }
        let mut first = files(home.path()).remove(0);
        let mut text = String::new();
        first.read_to_string(&mut text).unwrap();
        assert_eq!(text, "x");
    }
}
