//! Which files of a project Git has in its history, read from Git's own list without starting Git.
//!
//! Git would run what the settings of a project name, and those come from strangers.

use crate::read;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The list of a project with a million files has about 100 MB.
const MOST: u64 = 128 * 1024 * 1024;

/// The files that Git has, as seen from the project. Empty if nothing can be told.
pub(crate) fn tracked(project: &Path) -> HashSet<Vec<u8>> {
    let Some(git) = git_folder(project) else {
        return HashSet::new();
    };
    // Its entries are longer, and nobody uses it.
    let settings = read::read(&git.join("config"), 1024 * 1024);
    if settings.is_ok_and(|text| {
        String::from_utf8_lossy(&text.bytes)
            .to_lowercase()
            .contains("objectformat = sha256")
    }) {
        return HashSet::new();
    }
    let index = read::read(&git.join("index"), MOST);
    index
        .ok()
        .and_then(|index| names(&index.bytes))
        .unwrap_or_default()
}

/// `.git`, or where the file of that name leads: worktrees and projects inside of others have theirs elsewhere.
fn git_folder(project: &Path) -> Option<PathBuf> {
    let git = project.join(".git");
    if std::fs::symlink_metadata(&git).ok()?.is_dir() {
        return Some(git);
    }
    let content = read::read(&git, 8 * 1024).ok()?.bytes;
    let place = Path::new(OsStr::from_bytes(
        content.strip_prefix(b"gitdir: ")?.trim_ascii_end(),
    ));
    let mut folder = PathBuf::new();
    for part in project.join(place).components() {
        match part {
            Component::ParentDir => {
                folder.pop();
            }
            part => folder.push(part),
        }
    }
    Some(folder)
}

/// [The format](https://git-scm.com/docs/index-format), versions 2 to 4.
fn names(index: &[u8]) -> Option<HashSet<Vec<u8>>> {
    let number = |at: usize| Some(u32::from_be_bytes(index.get(at..at + 4)?.try_into().ok()?));
    if index.get(..4)? != b"DIRC" {
        return None;
    }
    let (version, count) = (number(4)?, number(8)?);
    if !(2..=4).contains(&version) {
        return None;
    }
    let mut names = HashSet::new();
    let mut last: Vec<u8> = Vec::new();
    let mut at = 12;
    for _ in 0..count {
        let start = at;
        let flags = u16::from_be_bytes(index.get(at + 60..at + 62)?.try_into().ok()?);
        at += if flags & 0x4000 != 0 && version > 2 {
            64
        } else {
            62
        };
        if version == 4 {
            let (cut, long) = shorter(index.get(at..)?)?;
            at += long;
            last.truncate(last.len().checked_sub(cut)?);
        } else {
            last.clear();
        }
        let long = index.get(at..)?.iter().position(|byte| *byte == 0)?;
        last.extend_from_slice(&index[at..at + long]);
        at += long + 1;
        if version < 4 {
            // Zeros up to a multiple of eight.
            at = start + (at - start).next_multiple_of(8);
        }
        names.insert(last.clone());
    }
    Some(names)
}

/// How many letters of the name before are gone, in Git's number of a changing length.
fn shorter(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0usize;
    for (at, byte) in bytes.iter().take(8).enumerate() {
        value = (value << 7) | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((value, at + 1));
        }
        value += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(folder: &Path, words: &[&str]) {
        let run = Command::new("git")
            .args([
                "-c",
                "user.name=me",
                "-c",
                "user.email=me@example.org",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(words)
            .current_dir(folder)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(run.status.success(), "{words:?}: {run:?}");
    }

    fn sorted(folder: &Path) -> Vec<String> {
        let names = tracked(folder).into_iter();
        let mut names: Vec<_> = names.map(|name| String::from_utf8(name).unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_list_of_git_is_read_in_every_version() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().join("shop");
        std::fs::create_dir_all(project.join("src/deep")).unwrap();
        git(&project, &["init", "-q"]);
        let files = [
            "README",
            "src/a.rs",
            "src/ab.rs",
            "src/deep/other.rs",
            "src/later.rs",
        ];
        for file in files {
            std::fs::write(project.join(file), file).unwrap();
        }
        std::fs::write(project.join("secret"), "").unwrap();
        assert!(tracked(&project).is_empty());
        git(
            &project,
            &["add", "README", "src/a.rs", "src/ab.rs", "src/deep"],
        );
        // Entries with more flags come only from version 3 on.
        git(&project, &["add", "-N", "src/later.rs"]);
        for version in ["2", "3", "4"] {
            git(&project, &["update-index", "--index-version", version]);
            assert_eq!(sorted(&project), files, "version {version}");
        }
        git(&project, &["commit", "-qm", "one"]);
        git(&project, &["worktree", "add", "-q", "../fix"]);
        assert!(sorted(&folder.path().join("fix")).contains(&"src/a.rs".into()));
        assert!(tracked(&project.join("src")).is_empty(), "no project");
    }

    #[test]
    fn a_broken_list_says_nothing() {
        let folder = tempfile::tempdir().unwrap();
        git(folder.path(), &["init", "-q"]);
        std::fs::write(folder.path().join("a"), "").unwrap();
        std::fs::write(folder.path().join("b"), "").unwrap();
        git(folder.path(), &["add", "."]);
        for version in ["2", "4"] {
            git(folder.path(), &["update-index", "--index-version", version]);
            let index = std::fs::read(folder.path().join(".git/index")).unwrap();
            assert_eq!(names(&index).unwrap().len(), 2);
            for end in 0..index.len() {
                let _ = names(&index[..end]);
                let mut odd = index.clone();
                odd[end] ^= 0xff;
                let _ = names(&odd);
            }
        }
    }
}
