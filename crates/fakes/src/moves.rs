//! Moves folders into the home folder. On some screens, the two are mounts of their own, although they are on
//! one disk. Then a folder is copied, because nothing can be renamed from one mount to another.

use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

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
