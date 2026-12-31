//! Comparing the projects with the list.

use crate::list::{Entry, Kind, List};
use doma_packages::{Package, Project, Source};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// One entry of the list for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hole {
    pub package: Package,
    pub entry: Arc<Entry>,
    pub folder: PathBuf,
    pub lock: PathBuf,
}

impl Hole {
    /// What is said once, and can be ignored: this entry in this project, whatever the version is.
    pub fn id(&self) -> String {
        id(&self.entry.id, &self.folder.to_string_lossy())
    }
}

pub(crate) fn id(entry: &str, folder: &str) -> String {
    format!("{entry} {folder}")
}

/// A lock file that can't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub lock: PathBuf,
    pub why: String,
}

#[derive(Debug, Default)]
pub struct Look {
    /// Everything that the list says, also about packages that are only unmaintained. See [`Entry::kind`].
    pub holes: Vec<Hole>,
    /// So many projects have a lock file.
    pub projects: usize,
    pub unread: Vec<Unread>,
}

/// Reads all lock files and compares them. A worktree isn't looked at if its repository is among the projects, or each hole would be
/// there as often as an agent has a worktree.
pub fn look(projects: &[Project], list: &List) -> Look {
    let folders: HashSet<_> = projects.iter().map(|project| &project.folder).collect();
    let mut look = Look::default();
    for project in projects {
        let main = project.worktree_of.as_ref();
        if project.locks.is_empty() || main.is_some_and(|main| folders.contains(main)) {
            continue;
        }
        look.projects += 1;
        for lock in &project.locks {
            let packages = match lock.read() {
                Ok(packages) => packages,
                Err(why) => {
                    look.unread.push(Unread {
                        lock: lock.path.clone(),
                        why: why.to_string(),
                    });
                    continue;
                }
            };
            for package in packages {
                if package.source != Source::Public {
                    continue;
                }
                for entry in list.about(package.ecosystem, &package.name, &package.version) {
                    look.holes.push(Hole {
                        package: package.clone(),
                        entry,
                        folder: project.folder.clone(),
                        lock: lock.path.clone(),
                    });
                }
            }
        }
    }
    look
}

/// One version of a package, with everything known about it and all projects that have it. That is what somebody repairs in one go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub package: Package,
    /// The newest one first.
    pub entries: Vec<Arc<Entry>>,
    /// The nearest version without any of them.
    pub fixed: Option<String>,
    pub folders: Vec<PathBuf>,
    pub locks: Vec<PathBuf>,
}

impl Item {
    /// See [`Hole::id`].
    pub fn ids(&self) -> impl Iterator<Item = String> {
        self.folders.iter().flat_map(|folder| {
            let folder = folder.to_string_lossy();
            self.entries.iter().map(move |entry| id(&entry.id, &folder))
        })
    }

    /// The newest entry.
    pub fn first(&self) -> &Entry {
        &self.entries[0]
    }

    pub fn kind(&self) -> Kind {
        let kinds = self.entries.iter().map(|entry| entry.kind);
        kinds.min().unwrap_or(Kind::Notice)
    }
}

/// Puts holes together that go away together: those with the newest entries come first.
pub fn group(holes: &[Hole]) -> Vec<Item> {
    // First by project, because the owner can have ignored an entry for one of them only.
    let mut by_project: BTreeMap<_, (Vec<Arc<Entry>>, BTreeSet<_>)> = BTreeMap::new();
    for hole in holes {
        let (entries, locks) = by_project.entry((&hole.package, &hole.folder)).or_default();
        if !entries.iter().any(|entry| entry.id == hole.entry.id) {
            entries.push(Arc::clone(&hole.entry));
        }
        locks.insert(&hole.lock);
    }
    let mut items: Vec<Item> = Vec::new();
    for ((package, folder), (mut entries, locks)) in by_project {
        entries.sort_by(|a, b| (b.published, &b.id).cmp(&(a.published, &a.id)));
        let locks = locks.into_iter().cloned();
        let same = items
            .iter_mut()
            .find(|item| item.package == *package && item.entries == entries);
        match same {
            Some(item) => {
                item.folders.push(folder.clone());
                item.locks.extend(locks);
            }
            None => {
                let fixed = List::fixed(&entries, &package.name, &package.version);
                items.push(Item {
                    package: package.clone(),
                    fixed: fixed.map(|version| version.to_string()),
                    folders: vec![folder.clone()],
                    locks: locks.collect(),
                    entries,
                });
            }
        }
    }
    items.sort_by(|a, b| {
        let newest = |item: &Item| item.first().published;
        newest(b)
            .cmp(&newest(a))
            .then_with(|| a.package.cmp(&b.package))
    });
    items
}
