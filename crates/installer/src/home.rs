//! The new home folder: what goes into it, and which of it survives the first restart.
//!
//! A clean root starts at every boot, also at the first one after the installation. So a file that belongs into a folder
//! that is kept goes to where such folders really are, `/persistent/home/<user>`. The others go into the root, exactly
//! where they were on the old computer: the first boot clears them away, and Explorer lists them under **Cleared away**.
//! Files of the owner's repository are the exception, because the folder helper carries those over
//! (docs/PROFILES.md, "Files in your repository").
//!
//! Nothing here ever replaces a file. The ones that the owner added come first, then those of the profile.

use crate::error::{Error, Result, at};
use crate::extra;
use crate::folder::{Folder, copy_all, give_to};
use crate::places::Places;
use doma_profile::{FolderState, Setup, file_rule, folder_state};
use doma_secrets::{Replace, Secrets};
use serde_json::json;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(crate) struct Home {
    /// `/persistent/home/<user>` on the new disk.
    kept: Folder,
    /// What goes into the root at the end. On the same file system, so that moving a file costs nothing.
    cleared: Folder,
    rules: Vec<String>,
    /// What came along and is in no kept folder. Paths in the home folder.
    temporary: Vec<PathBuf>,
    /// The files came along with the very profile that is installed, from the same home folder.
    is_complete: bool,
    /// Files that weren't written, because something with that name was there already.
    pub skipped: Vec<String>,
}

/// The installer's own folder on the new disk. Gone at the end.
const NEW: &str = ".doma-new";
/// The profile and what Doma knows about this computer are always kept, without a rule.
const ALWAYS: [&str; 2] = ["~/.config/doma", "~/.local/state/doma"];

impl Home {
    pub fn new(places: &Places, login: &str, setup: &Setup) -> Result<Home> {
        let persistent = Folder::own(&places.persistent())?;
        let made = |folder: Option<Folder>| {
            folder.ok_or_else(|| Error::other("The new disk isn't empty."))
        };
        made(persistent.below(Path::new("home"), 0o755)?)?;
        let kept = made(persistent.below(&Path::new("home").join(login), 0o700)?)?;
        let cleared = made(persistent.below(&Path::new(NEW).join("home"), 0o700)?)?;
        let mut rules = setup.keep.folders.clone();
        rules.extend(ALWAYS.map(String::from));
        Ok(Home {
            kept,
            cleared,
            rules,
            temporary: Vec::new(),
            is_complete: false,
            skipped: Vec::new(),
        })
    }

    /// Where the kept folders are.
    pub fn kept(&self) -> &Path {
        self.kept.path()
    }

    fn is_kept(&self, path: &Path) -> bool {
        folder_state(&self.rules, &shown(path)) != FolderState::Temporary
    }

    /// Whether some folder inside this one is kept.
    fn has_kept_inside(&self, path: &Path) -> bool {
        let start = format!("{}/", shown(path));
        self.rules.iter().any(|rule| rule.starts_with(&start))
    }

    /// Where the owner's own files are unpacked first.
    pub fn staging(places: &Places) -> PathBuf {
        places.persistent().join(NEW).join("files")
    }

    /// Where the profile is.
    pub fn profile(&self) -> PathBuf {
        self.kept().join(extra::PROFILE)
    }

    /// Moves the files that the owner added from [`Home::staging`] to their places. `profile_is_used` says that this
    /// installation was made from the profile among them. Then it becomes the one at [`Home::profile`].
    pub fn take_files(&mut self, places: &Places, profile_is_used: bool) -> Result<()> {
        let staging = Home::staging(places);
        for old in [extra::PROFILE, extra::STATE] {
            let path = staging.join(old);
            // Not through a link that has one of these names.
            let real = path
                .ancestors()
                .take_while(|above| *above != staging)
                .all(|part| std::fs::symlink_metadata(part).is_ok_and(|about| about.is_dir()));
            if !real {
                continue;
            }
            if old == extra::PROFILE {
                let (above, name) = (Path::new(".config"), OsStr::new("doma"));
                // The owner may have chosen another one. This one can have changes that are nowhere else, so it doesn't just
                // go.
                let root = if profile_is_used {
                    &self.kept
                } else {
                    &self.cleared
                };
                let from = Folder::own(&path.with_file_name(""))?;
                let to = self.folder_like(root, &from, above)?;
                match to {
                    Some(to) if to.take(&from, name)? => {}
                    _ => return Err(Error::other("The new disk isn't empty.")),
                }
                if !profile_is_used {
                    self.temporary.push(old.into());
                }
                self.is_complete = profile_is_used;
            } else {
                // It is about the old computer.
                std::fs::remove_dir_all(&path).map_err(at(&path))?;
            }
        }
        let from = Folder::own(&staging)?;
        self.merge(&from, Path::new(""))?;
        std::fs::remove_dir_all(&staging).map_err(at(&staging))
    }

    fn merge(&mut self, from: &Folder, inside: &Path) -> Result<()> {
        for (name, is_folder) in from.entries()? {
            let path = inside.join(&name);
            let kept = self.is_kept(&path);
            let whole = !is_folder || kept || !self.has_kept_inside(&path);
            let root = if kept { &self.kept } else { &self.cleared };
            // Only makes the folders above it if there is something to put there.
            if whole && let Some(to) = self.folder_like(root, from, inside)? {
                if !to.has(&name) && to.take(from, &name)? {
                    if !kept {
                        self.temporary.push(path);
                    }
                    continue;
                }
                if !is_folder {
                    self.skipped.push(shown(&path));
                    continue;
                }
            } else if whole {
                self.skipped.push(shown(&path));
                continue;
            }
            let Some(below) = from.below(Path::new(&name), 0o700)? else {
                continue;
            };
            self.merge(&below, &path)?;
        }
        Ok(())
    }

    /// The same folder below `root`, with the permissions it has in `from`.
    fn folder_like(&self, root: &Folder, from: &Folder, inside: &Path) -> Result<Option<Folder>> {
        let is_new = std::fs::symlink_metadata(root.path().join(inside)).is_err();
        let folder = root.below(inside, 0o700)?;
        if let (Some(folder), true) = (&folder, is_new && inside != Path::new("")) {
            folder.look_like(from)?;
        }
        Ok(folder)
    }

    /// Copies the files that a profile includes without encryption.
    pub fn take_included(&mut self, profile: &Path, computer: &str, setup: &Setup) -> Result<()> {
        // The computer's own file wins over the one they have in common, and is there first.
        let mut seen = BTreeSet::new();
        for home in [
            Path::new("hosts").join(computer).join("home"),
            PathBuf::from("home"),
        ] {
            let from = profile.join(&home);
            if std::fs::symlink_metadata(&from).is_ok_and(|about| about.is_symlink()) {
                continue;
            }
            for entry in walkdir::WalkDir::new(&from)
                .follow_links(false)
                .sort_by_file_name()
            {
                let Ok(entry) = entry else {
                    break;
                };
                let about = entry
                    .metadata()
                    .map_err(|error| Error::other(error.to_string()))?;
                let Ok(path) = entry.path().strip_prefix(&from) else {
                    continue;
                };
                let title = shown(path);
                let rule = file_rule(&setup.files, &title).map(|(_, rule)| rule);
                if !rule.is_some_and(|rule| rule.include && !rule.encrypted)
                    || !about.is_symlink() && !about.is_file()
                    || !seen.insert(path.to_owned())
                {
                    continue;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                let root = match self.is_kept(path) {
                    true => &self.kept,
                    false => &self.cleared,
                };
                let folder = root.below(path.parent().unwrap_or(Path::new("")), 0o755)?;
                let done = match &folder {
                    None => false,
                    Some(folder) if about.is_symlink() => {
                        let target = std::fs::read_link(entry.path()).map_err(at(entry.path()))?;
                        folder.link(name, target.as_os_str())?
                    }
                    Some(folder) => {
                        let mode = if about.mode() & 0o100 == 0 {
                            0o644
                        } else {
                            0o755
                        };
                        folder.file(
                            name,
                            &mut File::open(entry.path()).map_err(at(entry.path()))?,
                            mode,
                            None,
                        )?
                    }
                };
                // An included file is in the home folder and in the repository, so it usually comes along twice. If the two
                // differ, the one from the home folder is the newer one.
                let done = done
                    || self.is_complete
                    || folder.map_or(Ok(false), |folder| folder.has_same(name, entry.path()))?;
                if !done {
                    self.skipped.push(title);
                }
            }
        }
        Ok(())
    }

    /// Opens the encrypted files of the owner's repository.
    pub fn take_secrets(&mut self, secrets: &Secrets) -> Result<()> {
        for path in secrets.files()? {
            let below = path.strip_prefix("~/").unwrap_or(&path);
            let root = match self.is_kept(Path::new(below)) {
                true => self.kept.path(),
                false => self.cleared.path(),
            };
            let done = match secrets.open_file(root, &path, Replace::Never) {
                Ok(opened) => opened != doma_secrets::Opened::Differs || self.is_complete,
                // One damaged file doesn't stop an installation. It stays in the repository.
                Err(_) => false,
            };
            if !done {
                self.skipped.push(path);
            }
        }
        Ok(())
    }

    /// The files of the repository that are in no kept folder. Sorted.
    fn carried(&self, setup: &Setup) -> Vec<PathBuf> {
        let included = setup.files.iter().filter(|(_, rule)| rule.include);
        let mut carried: Vec<PathBuf> = included
            .flat_map(|(entry, _)| {
                let start = entry.strip_prefix("~/").unwrap_or(entry);
                walkdir::WalkDir::new(self.cleared.path().join(start)).follow_root_links(false)
            })
            // Most of them are in a kept folder, and not here.
            .flatten()
            .filter(|entry| !entry.file_type().is_dir())
            .filter_map(|entry| {
                let path = entry.path().strip_prefix(self.cleared.path()).ok()?;
                let (_, rule) = file_rule(&setup.files, &shown(path))?;
                rule.include.then(|| path.to_owned())
            })
            .collect();
        carried.sort();
        carried.dedup();
        carried
    }

    /// Everything in `path` that the first boot really clears away.
    fn without(&self, carried: &[PathBuf], path: &Path, left: &mut Vec<String>) -> Result<()> {
        if !carried.iter().any(|file| file.starts_with(path)) {
            left.push(shown(path));
        } else if carried.binary_search_by(|file| (**file).cmp(path)).is_err() {
            for (name, _) in Folder::own(&self.cleared.path().join(path))?.entries()? {
                self.without(carried, &path.join(name), left)?;
            }
        }
        Ok(())
    }

    /// Writes the folder helper's own list of what to keep. Before the first sign-in, nobody else could tell it. Returns
    /// what the first boot will clear away, starting with `~/`.
    pub fn finish(&self, places: &Places, login: &str, setup: &Setup) -> Result<Vec<String>> {
        let carried = self.carried(setup);
        let mut temporary = Vec::new();
        for path in &self.temporary {
            self.without(&carried, path, &mut temporary)?;
        }
        let carried: Vec<String> = carried.iter().map(|path| shown(path)).collect();
        let folder = places.persistent().join("doma/folders");
        std::fs::create_dir_all(&folder).map_err(at(&folder))?;
        let path = folder.join(format!("{login}.json"));
        let list = json!({
            "version": 1,
            "user": login,
            "uid": places.owner.uid,
            "folders": setup.keep.folders,
            "stopped": [],
            "carried": carried,
            "cleared-days": setup.storage.cleared_days,
        });
        std::fs::write(&path, format!("{list}\n")).map_err(at(&path))?;
        Ok(temporary)
    }

    /// Moves what isn't kept into the new root, and removes the installer's own folder. `top` is the folder with all
    /// subvolumes.
    pub fn fill_root(places: &Places, top: &Path, root: &Path, login: &str) -> Result<()> {
        let new = top.join("persistent").join(NEW);
        let from = new.join("home");
        if std::fs::read_dir(&from).is_ok_and(|mut entries| entries.next().is_some()) {
            let above = root.join("home");
            std::fs::create_dir_all(&above).map_err(at(&above))?;
            let home = above.join(login);
            // Between two subvolumes, a file can't be moved. Copying shares its data, so it is just as quick.
            copy_all(&from, &home, |_| true)?;
            Folder::own(&home)?.look_like(&Folder::own(&from)?)?;
            give_to(&home, places.owner)?;
        }
        std::fs::remove_dir_all(&new).map_err(at(&new))
    }
}

/// `~/Documents/x`
fn shown(path: &Path) -> String {
    format!("~/{}", path.display())
}

/// Writes a file that only root can read, or everybody.
pub(crate) fn root_file(path: &Path, content: &[u8], mode: u32) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let name = path.file_name().unwrap_or(OsStr::new("x"));
    if Folder::own(folder)?.file(name, &mut &content[..], mode, None)? {
        Ok(())
    } else {
        Err(Error::other(format!(
            "{} is there already.",
            path.display()
        )))
    }
}
