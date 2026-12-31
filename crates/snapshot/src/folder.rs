//! Git history is optional. Only the files frozen into a build say what will be installed.
//! Compare those bytes with Git's tree without asking Git to read working files. A repository
//! can name a program as a clean filter, even for what looks like an ordinary diff.

use crate::beneath::{Links, Root};
use crate::{DOMA_SOURCE, Frozen, Snapshot, address, git};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRevision {
    pub commit: String,
    pub edits: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderHistory {
    pub behind: u64,
    /// Full ID and first line, newest first. A long history shows the newest 200.
    pub commits: Vec<(String, String)>,
}

fn ask(root: &Path, args: &[&str], limit: u64) -> Option<Vec<u8>> {
    let mut cmd = git::command(Path::new("/dev/null"));
    cmd.arg("-C").arg(root).args(args);
    let until = Instant::now() + Duration::from_secs(10);
    let out = git::run(&mut cmd, None, until, limit, |_| Ok(())).ok()??;
    (out.status.success() && !out.cut_off).then_some(out.stdout)
}

pub(crate) fn head(root: &Path) -> Option<String> {
    // Don't attribute an unpacked Doma tree inside somebody else's checkout to the parent.
    if !root.join(".git").exists() {
        return None;
    }
    let id = ask(root, &["rev-parse", "--verify", "HEAD^{commit}"], 80)?;
    address::commit(std::str::from_utf8(id.trim_ascii()).ok()?)
}

pub(crate) fn record(
    root: &Path,
    before: Option<String>,
    frozen: &Path,
    files: &BTreeMap<String, Frozen>,
) -> Option<FolderRevision> {
    let commit = before?;
    if head(root)? != commit {
        return None;
    }
    let edits = different(root, &commit, frozen, files).map(|paths| !paths.is_empty());
    Some(FolderRevision { commit, edits })
}

/// A release has a commit in its lock file but no snapshot of its sources. A checkout
/// with that commit can still show the changed files, including local edits.
pub fn folder_changes_from(root: &Path, commit: &str, next: &Snapshot) -> Option<Vec<String>> {
    let commit = address::commit(commit)?;
    different(root, &commit, &next.folder, &next.manifest().ok()?.files)
}

fn different(
    root: &Path,
    commit: &str,
    frozen: &Path,
    files: &BTreeMap<String, Frozen>,
) -> Option<Vec<String>> {
    let entries = ask(root, &["ls-tree", "-rz", commit, "--"], 32 * 1024 * 1024)?;
    let frozen = Root::open(frozen).ok()?;
    let mut candidates: BTreeMap<_, _> = files
        .iter()
        .filter_map(|(name, file)| Some((name.strip_prefix("doma-source/")?, file)))
        .collect();
    let mut changes = Vec::new();
    for entry in entries.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let (meta, path) = std::str::from_utf8(entry).ok()?.split_once('\t')?;
        let (mode, id) = meta.split_once(" blob ")?;
        let name = format!("{DOMA_SOURCE}/{path}");
        // Paths are only opened if the freezer itself wrote them.
        let Some(file) = candidates.remove(path) else {
            changes.push(path.to_owned());
            continue;
        };
        let actual = if commit.len() == 40 {
            blob::<sha1::Sha1>(&frozen, &name, file)?
        } else {
            blob::<sha2::Sha256>(&frozen, &name, file)?
        };
        if (mode, id) != (actual.0, actual.1.as_str()) {
            changes.push(path.to_owned());
        }
    }
    changes.extend(candidates.into_keys().map(str::to_owned));
    Some(changes)
}

fn blob<H: Digest>(root: &Root, name: &str, file: &Frozen) -> Option<(&'static str, String)> {
    let mut hash = H::new();
    let mode = match file {
        Frozen::Link { link } => {
            hash.update(format!("blob {}\0", link.len()));
            hash.update(link.as_bytes());
            "120000"
        }
        Frozen::File {
            size, executable, ..
        } => {
            hash.update(format!("blob {size}\0"));
            let mut src = root.file(name, Links::Never).ok()?;
            let mut buf = [0_u8; 32768];
            loop {
                let n = std::io::Read::read(&mut src, &mut buf).ok()?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            if *executable { "100755" } else { "100644" }
        }
    };
    Some((mode, hex::encode(hash.finalize())))
}

/// The count includes merge commits and their other parents. Never present a divergent,
/// truncated or missing history as a count of updates.
pub fn folder_history(root: &Path, current: &str, latest: &str) -> Option<FolderHistory> {
    let current = address::commit(current)?;
    let latest = address::commit(latest)?;
    if current == latest {
        return Some(FolderHistory {
            behind: 0,
            commits: vec![],
        });
    }
    let shallow = ask(root, &["rev-parse", "--is-shallow-repository"], 10)?;
    if shallow.trim_ascii() != b"false" {
        return None;
    }
    let range = format!("{current}...{latest}");
    let counts = ask(
        root,
        &["rev-list", "--count", "--left-right", &range, "--"],
        64,
    )?;
    let (left, right) = std::str::from_utf8(counts.trim_ascii())
        .ok()?
        .split_once('\t')?;
    if left != "0" {
        return None;
    }
    let behind = right.parse::<u64>().ok()?;
    let lines = ask(
        root,
        &[
            "rev-list",
            "--max-count=200",
            "--format=%H%x00%s",
            "--no-commit-header",
            &range,
            "--",
        ],
        4 * 1024 * 1024,
    )?;
    let commits = String::from_utf8_lossy(&lines)
        .lines()
        .filter_map(|line| {
            let (id, subject) = line.split_once('\0')?;
            Some((address::commit(id)?, git::clean(subject)))
        })
        .collect();
    Some(FolderHistory { behind, commits })
}
