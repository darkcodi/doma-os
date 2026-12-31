//! Goes through the home folder. It follows no link, stays on the disks of this computer, and ends when its time is up.

use crate::places::{self, Interest};
use crate::read::Stamp;
use crate::tracked::tracked;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// A small file that may have a key in it.
#[derive(Debug)]
pub(crate) struct Entry {
    /// As seen from the home folder.
    pub path: String,
    /// As seen from the project that it is in, or else the same as `path`.
    pub in_project: String,
    pub interest: Interest,
    pub stamp: Stamp,
    /// Git has it in the history of the project.
    pub tracked: bool,
}

pub(crate) struct Walk<'a> {
    pub home: &'a Path,
    /// Mounts that aren't disks of this computer: a server, a phone.
    pub elsewhere: HashSet<PathBuf>,
    /// What Protected files guards. Even trying to open it would be refused, with a balloon.
    pub guarded: &'a [PathBuf],
    pub depth: usize,
    /// So many files and folders are looked at.
    pub entries: usize,
    /// Larger files are nobody's notes.
    pub largest: u64,
    pub ends: Instant,
    pub stop: &'a AtomicBool,
}

struct Project {
    /// The length of its path, with the `/` behind it.
    long: usize,
    tracked: HashSet<Vec<u8>>,
}

impl Walk<'_> {
    pub fn is_guarded(&self, path: &Path) -> bool {
        self.guarded.iter().any(|guarded| path.starts_with(guarded))
            || self.elsewhere.iter().any(|there| path.starts_with(there))
    }

    pub fn is_over(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || Instant::now() >= self.ends
    }

    /// Hands over one file after the other, those near the home folder first. Returns whether that was everything.
    ///
    /// A file whose name isn't text is left out: nothing in the list could name it.
    pub fn run(&self, mut visit: impl FnMut(Entry)) -> bool {
        let mut left = self.entries;
        let mut folders = HashSet::new();
        let mut projects: Vec<Project> = Vec::new();
        // The path from the home folder, how deep it is, and its project.
        let mut next = VecDeque::from([(String::new(), 0, None::<usize>)]);
        while let Some((folder, deep, mut project)) = next.pop_front() {
            let whole = self.home.join(&folder);
            // A folder can be mounted a second time, also inside of itself.
            let known = std::fs::symlink_metadata(&whole)
                .ok()
                .map(|known| Stamp::of(&known).file);
            if self.is_guarded(&whole) || known.is_none_or(|known| !folders.insert(known)) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&whole) else {
                continue;
            };
            let entries: Vec<_> = entries
                .flatten()
                .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
                .collect();
            let has = |name: &str| entries.iter().any(|(own, _)| own == name);
            if has("CACHEDIR.TAG") {
                continue;
            }
            if has(".git") && !folder.is_empty() {
                projects.push(Project {
                    long: folder.len() + 1,
                    tracked: tracked(&whole),
                });
                project = Some(projects.len() - 1);
            }
            for (name, entry) in entries {
                if left == 0 || self.is_over() {
                    return false;
                }
                left -= 1;
                let path = match folder.is_empty() {
                    true => name.clone(),
                    false => format!("{folder}/{name}"),
                };
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    // Only the settings of a project can have a key in there.
                    if name == ".git" {
                        self.visit(format!("{path}/config"), None, Interest::Text, &mut visit);
                    } else if deep < self.depth && places::is_open(&path) {
                        next.push_back((path, deep + 1, project));
                    }
                } else if kind.is_file() {
                    let interest = places::interest(&name);
                    let project = project.map(|project| &projects[project]);
                    if interest != Interest::None {
                        self.visit(path, project, interest, &mut visit);
                    }
                }
            }
        }
        true
    }

    fn visit(
        &self,
        path: String,
        project: Option<&Project>,
        interest: Interest,
        visit: &mut impl FnMut(Entry),
    ) {
        let whole = self.home.join(&path);
        let in_project = project.map_or(&*path, |project| &path[project.long..]);
        let tracked =
            project.is_some_and(|project| project.tracked.contains(in_project.as_bytes()));
        // Whatever is in the history of a project is looked at when it is pushed. A `.env` in there is a mistake.
        if tracked && interest != Interest::Values {
            return;
        }
        let known = std::fs::symlink_metadata(&whole)
            .ok()
            .filter(|known| known.is_file());
        let Some(known) = known.filter(|known| (1..=self.largest).contains(&known.len())) else {
            return;
        };
        if self.is_guarded(&whole) {
            return;
        }
        visit(Entry {
            in_project: in_project.to_owned(),
            interest,
            stamp: Stamp::of(&known),
            tracked,
            path,
        });
    }
}
