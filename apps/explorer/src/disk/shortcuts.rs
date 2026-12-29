//! A shortcut stays a link to the same place when it is moved, even to another drive.

use super::{Trouble, fitting, free_name};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Shortcuts {
    pub made: Vec<PathBuf>,
    /// The folder would not let us make these links. The desktop may.
    pub read_only: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, Trouble)>,
}

pub fn create(folder: &Path, paths: Vec<PathBuf>, desktop: bool) -> Shortcuts {
    let mut done = Shortcuts::default();
    for path in paths {
        let name = match shortcut_name(&path) {
            Ok(name) => name,
            Err(why) => {
                done.failed.push((path, why));
                continue;
            }
        };
        // The name is only a suggestion until symlink succeeds. Even a broken link owns its name.
        loop {
            let to = folder.join(free_name(folder, OsStr::new(&name)));
            match rustix::fs::symlink(&path, &to) {
                Ok(()) => done.made.push(to),
                Err(Errno::EXIST) => continue,
                Err(Errno::ROFS | Errno::ACCESS | Errno::PERM) if !desktop => {
                    done.read_only.push(path)
                }
                Err(why) => done.failed.push((path, why.into())),
            }
            break;
        }
    }
    done
}

fn shortcut_name(path: &Path) -> Result<String, Trouble> {
    let Some(name) = path.file_name().filter(|_| path.is_absolute()) else {
        return Err(Trouble::new("there is no full path to it"));
    };
    let kind = std::fs::metadata(path)?;
    let name = name.to_string_lossy();
    let (stem, ending) = if kind.is_dir() {
        (name.as_ref(), "")
    } else if kind.is_file() {
        crate::kinds::stem(&name)
    } else {
        return Err(Trouble::new("only files and folders can have shortcuts"));
    };
    let suffix = format!(" - Shortcut{ending}");
    Ok(format!(
        "{}{suffix}",
        fitting(stem, 255usize.saturating_sub(suffix.len()))
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn shortcuts_keep_the_ending_and_never_replace_even_a_broken_link() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("archive.tar.gz"), "original").unwrap();
        fs::create_dir(at("drawings.2026")).unwrap();
        fs::write(at("archive - Shortcut.tar.gz"), "taken").unwrap();
        symlink("gone", at("archive - Shortcut 2.tar.gz")).unwrap();
        let done = create(
            dir.path(),
            vec![at("archive.tar.gz"), at("drawings.2026"), at("missing")],
            false,
        );
        assert_eq!(done.failed.len(), 1);
        assert_eq!(
            done.made,
            [
                at("archive - Shortcut 3.tar.gz"),
                at("drawings.2026 - Shortcut")
            ]
        );
        assert_eq!(fs::read_link(&done.made[0]).unwrap(), at("archive.tar.gz"));
        assert_eq!(fs::read_link(&done.made[1]).unwrap(), at("drawings.2026"));
        assert_eq!(
            fs::read_to_string(at("archive - Shortcut.tar.gz")).unwrap(),
            "taken"
        );
        assert_eq!(
            fs::read_link(at("archive - Shortcut 2.tar.gz")).unwrap(),
            Path::new("gone")
        );
    }
}
