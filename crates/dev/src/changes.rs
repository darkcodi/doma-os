//! Which edits belong to a check. Selected are edits to files that are in the last commit, plus new files that were
//! named. Everything else is left out and listed.

use crate::error::{Error, Result, did_you_mean, listed};
use crate::git::{Git, names};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Component, Path};

/// Paths are relative to the worktree. A folder stands for everything in it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Selection {
    /// New files to add.
    pub include: Vec<String>,
    /// Edits to leave out. Wins over `include`.
    pub exclude: Vec<String>,
}

/// The selected changes, frozen as a Git tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frozen {
    pub(crate) tree: String,
    /// The files that differ from the last commit.
    pub(crate) files: Vec<String>,
    /// Sentences for the owner: `docs/x.md (edited)`.
    pub(crate) left_out: Vec<String>,
}

/// What differs between a commit and the files on the disk.
struct Edits {
    edited: BTreeSet<String>,
    new: BTreeSet<String>,
}

/// Builds the tree without touching the real index. `parent` is the commit the changes go on top of.
pub(crate) fn freeze(
    git: &Git,
    parent: &str,
    selection: &Selection,
    scratch: &Path,
) -> Result<Frozen> {
    let include = clean(&selection.include)?;
    let exclude = clean(&selection.exclude)?;
    let folder = tempfile::tempdir_in(scratch).map_err(Error::writing(scratch))?;
    let index = folder.path().join("index");
    git.call("read the last commit")
        .args(["read-tree", parent])
        .index(&index)
        .run()?;
    let edits = edits(git, &index)?;

    let mut include_unused: BTreeSet<&String> = include.iter().collect();
    let mut exclude_unused: BTreeSet<&String> = exclude.iter().collect();
    let mut selected = BTreeSet::new();
    let mut left_out = Vec::new();
    for (path, new) in edits
        .edited
        .iter()
        .map(|p| (p, false))
        .chain(edits.new.iter().map(|p| (p, true)))
    {
        let excluded: Vec<_> = exclude.iter().filter(|given| covers(given, path)).collect();
        let included: Vec<_> = include.iter().filter(|given| covers(given, path)).collect();
        exclude_unused.retain(|given| !excluded.contains(given));
        include_unused.retain(|given| !included.contains(given));
        if !excluded.is_empty() {
            left_out.push(format!("{path} (excluded)"));
        } else if new && included.is_empty() {
            left_out.push(format!("{path} (new, add it with --include)"));
        } else {
            selected.insert(path.clone());
        }
    }

    // A misspelled name would silently change what gets tested and committed.
    let known = || edits.edited.iter().chain(&edits.new).map(String::as_str);
    if let Some(given) = exclude_unused.first() {
        return Err(Error::NotFound(format!(
            "There is no edit to leave out at {given}.{}",
            did_you_mean(given, known())
        )));
    }
    for given in include_unused {
        // Ignored files are only taken if they are named one by one.
        let ignored = ["ls-files", "--others", "-z", "--", given.as_str()];
        let ignored = names(
            &git.call("look for new files")
                .args(ignored)
                .index(&index)
                .run()?
                .stdout,
        );
        if ignored.iter().any(|path| path == given) {
            selected.insert(given.clone());
        } else if !ignored.is_empty() {
            return Err(Error::refused(format!(
                "Git ignores everything in {given}. Name the files one by one if you want them anyway."
            )));
        } else if git.file(parent, given)?.is_none() && git.id(parent, given)?.is_none() {
            return Err(Error::NotFound(format!(
                "There is no new file {given}.{}",
                did_you_mean(given, known())
            )));
        }
    }
    let repositories: Vec<_> = selected
        .iter()
        .filter(|path| path.ends_with('/'))
        .cloned()
        .collect();
    if !repositories.is_empty() {
        return Err(Error::refused(format!(
            "{} is a Git repository of its own and can't be added. Leave it out, or remove its .git folder.",
            listed(&repositories)
        )));
    }

    let mut input = Vec::new();
    for path in &selected {
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    if !input.is_empty() {
        let args = [
            "update-index",
            "--add",
            "--remove",
            "--replace",
            "-z",
            "--stdin",
        ];
        git.call("freeze your changes")
            .args(args)
            .index(&index)
            .input(input)
            .run()?;
    }
    let tree = git
        .call("freeze your changes")
        .args(["write-tree"])
        .index(&index)
        .text()?;
    let files = git.changed(&git.tree_of(parent)?, &tree)?;
    Ok(Frozen {
        tree,
        files,
        left_out,
    })
}

/// Everything on the disk as it is, new files included, for a look at work in progress. `index` is kept between calls,
/// so only files that changed are read again.
pub(crate) fn everything(git: &Git, parent: &str, index: &Path) -> Result<String> {
    if !index.exists() {
        git.call("read the last commit")
            .args(["read-tree", parent])
            .index(index)
            .run()?;
    }
    git.call("look at your changes")
        .args(["add", "--all", "--ignore-errors", "--", "."])
        .index(index)
        .output()?;
    git.call("look at your changes")
        .args(["write-tree"])
        .index(index)
        .text()
}

fn edits(git: &Git, index: &Path) -> Result<Edits> {
    let doing = "look at your changes";
    // This index has never seen a file, so Git compares the content of each one. It ends with 1 if any differs.
    git.call(doing)
        .args(["update-index", "-q", "--refresh"])
        .index(index)
        .output()?;
    let edited = git
        .call(doing)
        .args(["diff-files", "-z", "--name-only"])
        .index(index)
        .run()?;
    let new = ["ls-files", "--others", "--exclude-standard", "-z"];
    let new = git.call(doing).args(new).index(index).run()?;
    Ok(Edits {
        edited: names(&edited.stdout).into_iter().collect(),
        new: names(&new.stdout).into_iter().collect(),
    })
}

/// `folder` covers `folder/file`.
fn covers(given: &str, path: &str) -> bool {
    given.is_empty()
        || path
            .strip_prefix(given)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Paths without `./` and a slash at the end. `.` is the whole worktree.
fn clean(paths: &[String]) -> Result<Vec<String>> {
    let clean = paths.iter().map(|given| {
        let mut parts = Vec::new();
        for part in Path::new(given).components() {
            match part {
                Component::CurDir => {}
                Component::Normal(part) => parts.push(part.to_string_lossy()),
                _ => {
                    return Err(Error::refused(format!(
                        "{given} isn't in the worktree. Name files by their path inside it."
                    )));
                }
            }
        }
        if given.is_empty() {
            return Err(Error::refused("A file name is empty."));
        }
        Ok(parts.join("/"))
    });
    clean.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_covers_what_is_in_it() {
        assert!(covers("src", "src/a.rs"));
        assert!(covers("src/a.rs", "src/a.rs"));
        assert!(!covers("src/a", "src/a.rs"));
        assert!(!covers("src/a.rs", "src"));
        assert!(covers("", "anything"));
    }

    #[test]
    fn paths_stay_inside() {
        let clean = |path: &str| clean(&[path.into()]);
        assert_eq!(clean("./src//a.rs/").unwrap(), ["src/a.rs"]);
        assert_eq!(clean(".").unwrap(), [""]);
        for bad in ["../x", "/etc/passwd", "src/../../x", ""] {
            assert!(clean(bad).is_err(), "{bad}");
        }
    }
}
