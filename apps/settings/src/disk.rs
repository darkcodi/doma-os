//! How full the disk is, and with what. Counts files, so it runs on a thread of its own.

use crate::page::Sender;
use doma_profile::{FileRule, FolderState, Setup, file_rule, folder_state};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The disk as a whole, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

pub fn space(home: &Path) -> Option<Space> {
    let disk = rustix::fs::statvfs(home).ok()?;
    Some(Space {
        total: disk.f_blocks.saturating_mul(disk.f_frsize),
        free: disk.f_bavail.saturating_mul(disk.f_frsize),
    })
}

/// Something in the home folder that is gone after the next restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub folder: bool,
    /// Without what is kept inside.
    pub size: u64,
}

/// What was counted so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counted {
    pub kept: u64,
    pub temporary: u64,
    pub items: Vec<Item>,
    pub done: bool,
}

/// What the profile says about files that survive a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    folders: Vec<String>,
    files: BTreeMap<String, FileRule>,
}

impl Rules {
    pub fn of(setup: &Setup) -> Rules {
        Rules {
            folders: setup.keep.folders.clone(),
            files: setup.files.clone(),
        }
    }

    /// `path` starts with `~/`. An included file survives as well.
    fn keep(&self, path: &str) -> bool {
        folder_state(&self.folders, path) != FolderState::Temporary
            || file_rule(&self.files, path).is_some_and(|(_, rule)| rule.include)
    }

    /// Whether anything below a folder is kept that isn't kept itself.
    fn keep_below(&self, path: &str) -> bool {
        let below = |rule: &str| {
            rule.strip_prefix(path)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let included = self.files.iter().filter(|(_, rule)| rule.include);
        below(PROFILE)
            || self.folders.iter().any(|rule| below(rule))
            || included.into_iter().any(|(path, _)| below(path))
    }
}

/// The profile itself. It is kept without a rule.
const PROFILE: &str = "~/.config/doma";

/// How often a count that goes on says how far it is. It is only a number that grows.
const EVERY: Duration = Duration::from_millis(250);

/// Counts what is in the home folder. Stops when `go_on` turns false, without a last word.
pub fn count(home: &Path, rules: &Rules, tell: &Sender<Counted>, go_on: &Arc<AtomicBool>) {
    let mut counter = Counter {
        rules,
        go_on,
        seen: HashSet::new(),
    };
    let mut counted = Counted::default();
    let mut told = Instant::now();
    let device = fs::metadata(home).map(|meta| meta.dev()).unwrap_or(0);
    let mut entries: Vec<_> = fs::read_dir(home).into_iter().flatten().flatten().collect();
    // Hidden ones at the end, as few people know them.
    entries.sort_by_cached_key(|entry| {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        (name.starts_with('.'), name)
    });
    for entry in entries {
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let short = format!("~/{name}");
        let kept = counter.rules.keep(&short);
        // Another disk that is mounted in here isn't cleared by a restart.
        if !kept && meta.dev() != device {
            continue;
        }
        let (keeps, loses) = counter.split(&entry.path(), &short, &meta);
        if !go_on.load(Ordering::Relaxed) {
            return;
        }
        counted.kept += keeps;
        counted.temporary += loses;
        // A folder that is only there to hold a kept one has nothing to lose.
        if !kept && !(keeps > 0 && loses == 0) {
            counted.items.push(Item {
                name,
                folder: meta.is_dir(),
                size: loses,
            });
        }
        if told.elapsed() >= EVERY {
            told = Instant::now();
            tell.send(counted.clone());
        }
    }
    counted.done = true;
    tell.send(counted);
}

struct Counter<'a> {
    rules: &'a Rules,
    go_on: &'a AtomicBool,
    /// Files with several names count once.
    seen: HashSet<(u64, u64)>,
}

impl Counter<'_> {
    /// The bytes that are kept, and those that aren't.
    fn split(&mut self, path: &Path, short: &str, meta: &Metadata) -> (u64, u64) {
        if self.rules.keep(short) {
            return (self.all(path, meta), 0);
        }
        if !meta.is_dir() || !self.rules.keep_below(short) {
            return (0, self.all(path, meta));
        }
        let (mut kept, mut temporary) = (0, 0);
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            let Ok(inside) = entry.path().symlink_metadata() else {
                continue;
            };
            let short = format!("{short}/{}", entry.file_name().to_string_lossy());
            if inside.dev() != meta.dev() && !self.rules.keep(&short) {
                continue;
            }
            let (keeps, loses) = self.split(&entry.path(), &short, &inside);
            kept += keeps;
            temporary += loses;
        }
        (kept, temporary)
    }

    /// Everything in a folder, on the disk that it is on.
    fn all(&mut self, path: &Path, meta: &Metadata) -> u64 {
        let device = meta.dev();
        let mut size = self.one(meta);
        let mut folders = Vec::new();
        if meta.is_dir() {
            folders.push(path.to_owned());
        }
        while let Some(folder) = folders.pop() {
            if !self.go_on.load(Ordering::Relaxed) {
                return size;
            }
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                // Never through a link: what is behind it is counted where it is.
                let Ok(meta) = entry.path().symlink_metadata() else {
                    continue;
                };
                if meta.dev() != device {
                    continue;
                }
                size += self.one(&meta);
                if meta.is_dir() {
                    folders.push(entry.path());
                }
            }
        }
        size
    }

    /// What it takes on the disk, or its size if that is less, as it is for a small file. A folder's own list of names
    /// doesn't count.
    fn one(&mut self, meta: &Metadata) -> u64 {
        if meta.is_dir() || (meta.nlink() > 1 && !self.seen.insert((meta.dev(), meta.ino()))) {
            return 0;
        }
        meta.len().min(meta.blocks() * 512)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn counted(home: &Path, folders: &[&str], files: &[(&str, bool)]) -> Counted {
        let rules = Rules {
            folders: folders.iter().map(|f| f.to_string()).collect(),
            files: files
                .iter()
                .map(|(path, include)| {
                    let rule = FileRule {
                        include: *include,
                        encrypted: false,
                    };
                    (path.to_string(), rule)
                })
                .collect(),
        };
        let last = Arc::new(Mutex::new(Counted::default()));
        let to = last.clone();
        let tell = Sender::new(move |counted| *to.lock().unwrap() = counted);
        count(home, &rules, &tell, &Arc::new(AtomicBool::new(true)));
        let last = last.lock().unwrap().clone();
        assert!(last.done);
        last
    }

    /// Whole blocks, so that every file system gives them the same size.
    fn write(path: &Path, blocks: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1; blocks * 65536]).unwrap();
    }

    fn names(counted: &Counted) -> Vec<&str> {
        counted.items.iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn tells_kept_from_temporary() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        write(&root.join("Documents/a"), 4);
        write(&root.join("Documents/deep/er/b"), 4);
        write(&root.join("Scratch/c"), 2);
        write(&root.join("shopping.txt"), 1);
        write(&root.join("notes.txt"), 1);
        write(&root.join(".cache/x"), 3);
        let counted = counted(root, &["~/Documents"], &[("~/notes.txt", true)]);
        assert_eq!(names(&counted), ["Scratch", "shopping.txt", ".cache"]);
        assert!(counted.kept >= 9 * 65536, "{counted:?}");
        assert!(counted.temporary >= 6 * 65536 && counted.temporary < counted.kept);
        assert!(counted.items[0].folder && !counted.items[1].folder);
    }

    #[test]
    fn a_kept_folder_inside_a_temporary_one_is_kept() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        write(&root.join("Sample/Projects/a"), 4);
        write(&root.join("Sample/loose"), 1);
        write(&root.join("Holder/Only/b"), 4);
        let counted = counted(root, &["~/Sample/Projects", "~/Holder/Only"], &[]);
        // Holder has nothing that could get lost.
        assert_eq!(names(&counted), ["Sample"]);
        assert!(counted.items[0].size < 2 * 65536);
        assert!(counted.kept >= 8 * 65536);
    }

    #[test]
    fn the_profile_is_kept_without_a_rule() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        write(&root.join(".config/doma/doma.toml"), 2);
        assert!(names(&counted(root, &[], &[])).is_empty());
        write(&root.join(".config/other/settings"), 1);
        let counted = counted(root, &[], &[]);
        assert_eq!(names(&counted), [".config"]);
        assert_eq!(counted.items[0].size, 65536);
        assert_eq!(counted.kept, 2 * 65536);
    }

    #[test]
    fn an_empty_folder_is_listed_and_links_arent_followed() {
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        write(&elsewhere.path().join("big"), 64);
        fs::create_dir(home.path().join("Empty")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), home.path().join("link")).unwrap();
        let counted = counted(home.path(), &[], &[]);
        assert_eq!(names(&counted), ["Empty", "link"]);
        assert!(counted.temporary < 65536);
    }

    #[test]
    fn a_file_with_two_names_counts_once() {
        let home = tempfile::tempdir().unwrap();
        write(&home.path().join("Scratch/a"), 8);
        fs::hard_link(home.path().join("Scratch/a"), home.path().join("Scratch/b")).unwrap();
        let counted = counted(home.path(), &[], &[]);
        assert!(counted.temporary < 12 * 65536, "{counted:?}");
    }

    #[test]
    fn stops_when_nobody_wants_to_know() {
        let home = tempfile::tempdir().unwrap();
        write(&home.path().join("a"), 1);
        let tell = Sender::new(|_| panic!("said something"));
        count(
            home.path(),
            &Rules::default(),
            &tell,
            &Arc::new(AtomicBool::new(false)),
        );
    }

    #[test]
    fn the_disk_has_a_size() {
        let space = space(&std::env::temp_dir()).unwrap();
        assert!(space.total >= space.free && space.total > 0);
        assert_eq!(super::space(Path::new("/nonexistent")), None);
    }
}
