//! Looks at files before they go into the repository: does one of them hold keys or passwords, is one of them large?

use super::{Stop, is_folder, look, read};
use rustix::fs::FileType;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Git keeps every version of a file, and every Git host has its limits (docs/PROFILES.md).
pub const LARGE: u64 = 10_000_000;
/// How much of a file is read. Keys and passwords are at the top of the files that are made for them.
const HEAD: usize = 4096;
/// A folder with more files than this isn't looked through to the end.
const MOST: usize = 20_000;

/// What the owner should know before a file goes into the repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Files that look like they hold keys or passwords.
    pub secret: Vec<PathBuf>,
    /// Files over [`LARGE`], with their size.
    pub large: Vec<(PathBuf, u64)>,
    pub files: u64,
    pub bytes: u64,
}

/// Looks at a file, or at everything in a folder. `short` gives the path as the profile writes it.
pub fn inspect(paths: &[PathBuf], short: &dyn Fn(&Path) -> Option<String>, stop: &Stop) -> Found {
    let mut found = Found::default();
    for path in paths {
        walk(path, short, stop, &mut found, true);
    }
    found
}

fn walk(
    path: &Path,
    short: &dyn Fn(&Path) -> Option<String>,
    stop: &Stop,
    found: &mut Found,
    top: bool,
) {
    if stop.is_set() || found.files as usize >= MOST {
        return;
    }
    let Ok(stat) = look(path) else { return };
    if is_folder(&stat) {
        // Never goes into the repository, unless the owner has chosen exactly this one.
        if !top && path.file_name() == Some(OsStr::new(".git")) {
            return;
        }
        for child in fs::read_dir(path).into_iter().flatten().flatten() {
            walk(&child.path(), short, stop, found, false);
        }
        return;
    }
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return;
    }
    let size = u64::try_from(stat.st_size).unwrap_or(0);
    found.files += 1;
    found.bytes += size;
    if size > LARGE {
        found.large.push((path.to_owned(), size));
    }
    if let Some(short) = short(path)
        && doma_profile::looks_secret(&short, &read::head(path, HEAD)).is_some()
    {
        found.secret.push(path.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Home;

    #[test]
    fn finds_keys_and_large_files_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("film/.git")).unwrap();
        fs::write(at("film/.env"), "A=1").unwrap();
        fs::write(at("film/deploy"), "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
        fs::write(at("film/.git/.env"), "A=1").unwrap();
        fs::write(at("film/notes.txt"), "hello").unwrap();
        fs::File::create(at("film/trailer.mp4"))
            .unwrap()
            .set_len(48_000_000)
            .unwrap();
        let home = Home::new(dir.path());
        let found = inspect(&[at("film")], &|path| home.short(path), &Stop::default());
        let mut secret = found.secret.clone();
        secret.sort();
        assert_eq!(secret, [at("film/.env"), at("film/deploy")]);
        assert_eq!(found.large, [(at("film/trailer.mp4"), 48_000_000)]);
        assert_eq!(found.files, 4);
        let stop = Stop::default();
        stop.now();
        assert_eq!(
            inspect(&[at("film")], &|path| home.short(path), &stop),
            Found::default()
        );
    }
}
