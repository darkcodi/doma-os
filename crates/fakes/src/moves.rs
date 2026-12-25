//! Moves folders between the home folder and storage. On some screens, the two are mounts of their own, although they are on
//! one disk. Then a folder is copied, because nothing can be renamed from one mount to another.

use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Moves the folder `from` to `to`, and leaves a link in its place. No program ever finds nothing at `from`, or it could make
/// a new folder there.
pub fn put_away(from: &Path, to: &Path) -> io::Result<()> {
    let name = from.file_name().unwrap_or_default().to_string_lossy();
    let hidden = format!(".{name}.doma-fake");
    let aside = from.with_file_name(&hidden);
    let link = to.with_file_name(&hidden);
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::other(format!("{} is in the way", to.display())));
    }
    // The link itself shows whether something can be renamed from there to here.
    symlink(to, &link)?;
    let one_mount = match fs::rename(&link, &aside) {
        Ok(()) => true,
        Err(e) => {
            fs::remove_file(&link)?;
            if e.kind() != ErrorKind::CrossesDevices {
                return Err(e);
            }
            copy(from, to)?;
            symlink(to, &aside)?;
            false
        }
    };
    let exchange = || renameat_with(CWD, &aside, CWD, from, RenameFlags::EXCHANGE);
    exchange()?;
    if !one_mount {
        return fs::remove_dir_all(&aside);
    }
    fs::rename(&aside, to).inspect_err(|_| {
        let _ = exchange();
    })
}

/// Moves a folder to a place where nothing is.
pub fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            copy(from, to)?;
            fs::remove_dir_all(from)
        }
        other => other,
    }
}

/// Copies folders, files and links, with their rights and times. Sockets and the like stay behind.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut folders: Vec<(PathBuf, fs::Metadata)> = Vec::new();
    for entry in WalkDir::new(from) {
        let entry = entry?;
        let place = to.join(entry.path().strip_prefix(from).map_err(io::Error::other)?);
        let found = entry.metadata()?;
        if found.is_dir() {
            fs::create_dir(&place)?;
            folders.push((place, found));
        } else if found.is_symlink() {
            symlink(fs::read_link(entry.path())?, &place)?;
        } else if found.is_file() {
            fs::copy(entry.path(), &place)?;
            // Without the right to read it, the time isn't worth an error.
            if let Ok(file) = fs::File::open(&place) {
                file.set_modified(found.modified()?)?;
            }
        }
    }
    // The innermost first, and only now: making something in a folder changes its time, and may need the right to write.
    for (place, found) in folders.iter().rev() {
        fs::File::open(place)?.set_modified(found.modified()?)?;
        fs::set_permissions(place, found.permissions())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime};

    fn sample(folder: &Path) -> PathBuf {
        let sample = folder.join("Sample");
        fs::create_dir_all(sample.join("Projects")).unwrap();
        fs::write(sample.join("Projects/plan.txt"), "one").unwrap();
        fs::write(sample.join("run.sh"), "two").unwrap();
        fs::set_permissions(sample.join("run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
        symlink("run.sh", sample.join("link")).unwrap();
        sample
    }

    #[test]
    fn a_folder_goes_and_a_link_stays() {
        let folder = tempfile::tempdir().unwrap();
        let sample = sample(folder.path());
        let to = folder.path().join("stored");
        put_away(&sample, &to).unwrap();
        assert_eq!(fs::read_link(&sample).unwrap(), to);
        assert_eq!(
            fs::read_to_string(sample.join("Projects/plan.txt")).unwrap(),
            "one"
        );
        let left: Vec<_> = fs::read_dir(folder.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }

    #[test]
    fn what_is_in_the_way_stays_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let sample = sample(folder.path());
        let to = folder.path().join("stored");
        fs::write(&to, "mine").unwrap();
        assert!(put_away(&sample, &to).is_err());
        assert!(sample.join("run.sh").is_file() && !sample.is_symlink());
        assert_eq!(fs::read_to_string(&to).unwrap(), "mine");
    }

    #[test]
    fn a_copy_is_the_same_folder() {
        let folder = tempfile::tempdir().unwrap();
        let sample = sample(folder.path());
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        for path in ["run.sh", "Projects/plan.txt", "Projects", ""] {
            let file = fs::File::open(sample.join(path)).unwrap();
            file.set_modified(then).unwrap();
        }
        let to = folder.path().join("copy");
        copy(&sample, &to).unwrap();
        for path in ["run.sh", "Projects/plan.txt", "Projects", ""] {
            let (old, new) = (sample.join(path), to.join(path));
            let (old, new) = (fs::metadata(old).unwrap(), fs::metadata(new).unwrap());
            assert_eq!(new.modified().unwrap(), then, "{path}");
            assert_eq!(new.permissions(), old.permissions(), "{path}");
        }
        assert_eq!(fs::read_link(to.join("link")).unwrap(), Path::new("run.sh"));
        assert_eq!(fs::read_to_string(to.join("run.sh")).unwrap(), "two");
    }
}
