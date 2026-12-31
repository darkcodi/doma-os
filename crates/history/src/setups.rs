//! What a version says, read by the profile library.

use crate::error::{Result, at};
use crate::home::Rules;
use crate::layers::{LOCK, Layers, is_firefox};
use crate::repository::Turn;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use doma_profile::{Problems, Profile, Setups};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A profile that has been read and checked.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub setups: Setups,
    /// Files that the settings of any computer name, such as wallpapers.
    pub assets: Vec<Name>,
    /// Which files from the home folder each computer has. `None` is for one that isn't in the profile.
    pub files: BTreeMap<Option<String>, Rules>,
}

/// Versions never change, so nobody has to read one twice. History asks for the same ones again and again.
#[derive(Debug, Default)]
pub(crate) struct Known {
    /// By the settings files.
    settings: HashMap<[u8; 32], Result<Arc<Loaded>, Problems>>,
    /// Settings files, none of which imports [another one with a name of Firefox](Layers::own).
    usual: HashSet<[u8; 32]>,
    /// By the commit.
    versions: HashMap<Id, Seen>,
}

/// What decides how far away a version is.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub lock: Option<Id>,
    /// `None` if that version can't be read.
    pub loaded: Option<Arc<Loaded>>,
}

/// More than anybody looks at in one go.
const MOST_KNOWN: usize = 5000;

/// Whether a file can make a difference to the settings. Those from the home folder can't, and there can be many. Neither can what somebody has
/// chosen in Firefox, and it changes with each click there. It is private, too, so it stays out of what a system is built from. `own` are
/// files with such a name that [are settings](Layers::own).
fn counts(name: &Name, own: &BTreeSet<Name>) -> bool {
    if is_firefox(name) && !own.contains(name) {
        return false;
    }
    match name
        .as_str()
        .map(|name| name.split('/').collect::<Vec<_>>())
    {
        Some(parts) => !matches!(
            parts.as_slice(),
            ["home", ..]
                | ["secrets", "home", ..]
                | ["hosts", _, "home", ..]
                | ["hosts", _, "secrets", "home", ..]
        ),
        None => false,
    }
}

impl Turn<'_> {
    /// Reads and checks the settings in a tree. The inner error is about the profile, the outer one about everything
    /// else.
    pub(crate) fn load(&self, store: &Store, tree: &Tree) -> Result<Result<Arc<Loaded>, Problems>> {
        let hash = |files: &[(&Name, &Entry)]| -> [u8; 32] {
            let mut hash = Sha256::new();
            for (name, entry) in files {
                hash.update(format!(
                    "{:?} {} {}\n",
                    entry.kind,
                    entry.id,
                    name.escaped()
                ));
            }
            hash.finalize().into()
        };
        let with = |own: &BTreeSet<Name>| -> Vec<(&Name, &Entry)> {
            tree.iter().filter(|(name, _)| counts(name, own)).collect()
        };
        let mut files = with(&BTreeSet::new());
        let mut key = hash(&files);
        if !self.known().usual.contains(&key) {
            let own = Layers::of(store, tree)?.own;
            if own.is_empty() {
                self.known().usual.insert(key);
            } else {
                files = with(&own);
                key = hash(&files);
            }
        }
        if let Some(known) = self.known().settings.get(&key) {
            return Ok(known.clone());
        }
        let mut folder = store.temporary("profile");
        if let Some(prefix) = &self.git().prefix {
            folder = folder.join(prefix);
            let parent = folder.parent().expect("host parent");
            std::fs::create_dir_all(parent).map_err(at(parent))?;
        }
        lay_out(store, &files, &folder)?;
        let loaded = read(&folder).map_err(|mut problems| {
            // Where this copy happens to be helps nobody.
            for problem in &mut problems.0 {
                let folder = folder.display().to_string();
                problem.message = problem.message.replace(&folder, "the profile");
            }
            problems
        });
        std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
        let mut known = self.known();
        if known.settings.len() >= MOST_KNOWN {
            known.settings.clear();
            known.usual.clear();
        }
        known.settings.insert(key, loaded.clone());
        Ok(loaded)
    }

    /// A version of the timeline, as far as it matters for the way there.
    pub(crate) fn seen(&self, store: &Store, version: &Id) -> Result<Seen> {
        if let Some(seen) = self.known().versions.get(version) {
            return Ok(seen.clone());
        }
        let tree = store.historical(version)?;
        let seen = Seen {
            lock: tree.get(&Name::from(LOCK)).map(|entry| entry.id.clone()),
            loaded: self.load(store, &tree)?.ok(),
        };
        let mut known = self.known();
        if known.versions.len() >= MOST_KNOWN {
            known.versions.clear();
        }
        known.versions.insert(version.clone(), seen.clone());
        Ok(seen)
    }
}

fn read(folder: &Path) -> Result<Arc<Loaded>, Problems> {
    let profile = Profile::load(folder, None)?;
    let mut assets = profile.assets(None);
    for computer in profile.computers() {
        assets.extend(profile.assets(Some(&computer)));
    }
    assets.sort();
    assets.dedup();
    let setups = Setups::of(&profile)?;
    let mut files = BTreeMap::new();
    if !setups.common.files.is_empty() {
        files.insert(None, Rules::read(&profile, None)?);
    }
    for (name, setup) in &setups.computers {
        if !setup.files.is_empty() {
            files.insert(Some(name.clone()), Rules::read(&profile, Some(name))?);
        }
    }
    Ok(Arc::new(Loaded {
        setups,
        files,
        assets: assets.into_iter().filter_map(Name::new).collect(),
    }))
}

/// Writes what the profile library needs to see. It reads the TOML files. For all others it only matters that they are
/// there, so they stay empty, however large they are.
fn lay_out(store: &Store, files: &[(&Name, &Entry)], folder: &Path) -> Result<()> {
    let is_read =
        |name: &Name, entry: &Entry| name.bytes().ends_with(b".toml") || entry.kind == Kind::Link;
    std::fs::create_dir(folder).map_err(at(folder))?;
    let (read, empty): (Vec<_>, Vec<_>) = files.iter().partition(|(name, e)| is_read(name, e));
    for (name, _) in empty {
        write_file(folder, name, &mut std::io::empty())?;
    }
    write_files(store, read, folder)
}

/// Writes everything that a system can be built from. Files from the home folder aren't part of one.
pub(crate) fn write_out(store: &Store, tree: &Tree, folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(at(folder))?;
    let own = Layers::of(store, tree)?.own;
    let files = tree.iter().filter(|(name, _)| counts(name, &own)).collect();
    write_files(store, files, folder)
}

fn write_files(store: &Store, files: Vec<(&Name, &Entry)>, folder: &Path) -> Result<()> {
    // Links come last. A name is never both a link and a folder, so nothing is written through one.
    let (links, files): (Vec<_>, Vec<_>) =
        files.into_iter().partition(|(_, e)| e.kind == Kind::Link);
    let ids: Vec<&Id> = files.iter().map(|(_, e)| &e.id).collect();
    store.each(&ids, |at, _, content| {
        write_file(folder, files[at].0, content)
    })?;
    let ids: Vec<&Id> = links.iter().map(|(_, e)| &e.id).collect();
    for ((name, _), leads_to) in links.iter().zip(store.read(&ids)?) {
        let path = make_parents(folder, name)?;
        let leads_to = std::ffi::OsStr::from_bytes(&leads_to);
        std::os::unix::fs::symlink(leads_to, &path).map_err(at(&path))?;
    }
    Ok(())
}

fn write_file(folder: &Path, name: &Name, content: &mut dyn std::io::Read) -> Result<()> {
    let path = make_parents(folder, name)?;
    let mut file = std::fs::File::create_new(&path).map_err(at(&path))?;
    std::io::copy(content, &mut file).map_err(at(&path))?;
    Ok(())
}

fn make_parents(folder: &Path, name: &Name) -> Result<PathBuf> {
    let path = folder.join(name.path());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(at(parent))?;
    }
    Ok(path)
}
