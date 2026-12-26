//! Reads folders and the profile's rules, beside the window.
//!
//! The work itself is in the library of Explorer, so a folder looks the same here and there.

use doma_explorer::disk::read::Entry;
use doma_explorer::disk::{self, Stop, read};
use doma_explorer::home::Home;
use doma_explorer::kinds::folder_icon;
use doma_explorer::rules::Rules;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// It isn't there, or not any more.
    Gone,
    /// The rest of a sentence, such as `you may not open it`.
    Other(String),
}

impl Why {
    pub fn words(&self) -> &str {
        match self {
            Why::Gone => "it isn't there any more",
            Why::Other(words) => words,
        }
    }
}

/// A folder in the list at the left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub title: String,
    pub path: PathBuf,
    /// Its name in the look: such as `home`, `documents` or `usb`.
    pub icon: &'static str,
}

/// What is at a path where something is about to be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Nothing,
    File,
    Folder,
    /// There is no folder to put it in.
    NoFolder,
    /// The folder is there, and nothing can be saved in it.
    Closed,
}

/// Everything the dialogs need from the disk and the profile. May take long.
pub trait Disk: Send + Sync {
    fn read(&self, folder: &Path, stop: &Stop) -> Result<Vec<Entry>, Why>;
    /// How many things are in each of these folders.
    fn count(
        &self,
        folder: &Path,
        names: &[OsString],
        hidden: bool,
        stop: &Stop,
    ) -> Vec<(OsString, u64)>;
    /// The rules of the profile, from the profile service.
    fn rules(&self) -> Result<Rules, Why>;
    /// The folders among these that exist, and the drives that are open.
    fn places(&self, folders: &[String]) -> Vec<Place>;
    fn make_folder(&self, folder: &Path, name: &str) -> Result<(), Why>;
    fn look_at(&self, path: &Path) -> Result<Found, Why>;
    /// A path in the folder for each name, none of them taken.
    fn free_paths(&self, folder: &Path, names: &[OsString]) -> Result<Vec<PathBuf>, Why>;
}

pub struct RealDisk {
    home: Home,
}

impl RealDisk {
    pub fn new(home: Home) -> RealDisk {
        RealDisk { home }
    }
}

/// How long the profile service may take. The window is there all the while, only without marks.
const PATIENCE: Duration = Duration::from_secs(10);

impl Disk for RealDisk {
    fn read(&self, folder: &Path, stop: &Stop) -> Result<Vec<Entry>, Why> {
        read::read(folder, stop).map_err(|trouble| match std::fs::metadata(folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => Why::Gone,
            _ => Why::Other(trouble.0),
        })
    }

    fn count(
        &self,
        folder: &Path,
        names: &[OsString],
        hidden: bool,
        stop: &Stop,
    ) -> Vec<(OsString, u64)> {
        let count = |name: &OsString| {
            let count = (!stop.is_set()).then(|| read::count(&folder.join(name), hidden))??;
            Some((name.clone(), count))
        };
        names.iter().filter_map(count).collect()
    }

    fn rules(&self) -> Result<Rules, Why> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let runtime = runtime.map_err(|error| Why::Other(error.to_string()))?;
        let setup = runtime.block_on(async {
            let ask = async {
                let bus = zbus::Connection::session().await?;
                doma_bus::ProfileProxy::new(&bus).await?.setup().await
            };
            tokio::time::timeout(PATIENCE, ask).await
        });
        let setup = match setup {
            Ok(Ok(setup)) => setup,
            Ok(Err(error)) => return Err(Why::Other(error.to_string())),
            Err(_) => return Err(Why::Other("the profile service doesn't answer".into())),
        };
        let setup: doma_profile::Setup =
            serde_json::from_str(&setup).map_err(|error| Why::Other(error.to_string()))?;
        Ok(Rules::of(&setup))
    }

    fn places(&self, folders: &[String]) -> Vec<Place> {
        let mut places = vec![Place {
            title: "Home".into(),
            path: self.home.path().into(),
            icon: "home",
        }];
        let kept = folders
            .iter()
            .filter_map(|short| self.home.long(short))
            .filter(|path| path.is_dir());
        places.extend(kept.map(|path| Place {
            title: self.home.title(&path),
            icon: folder_icon(&self.home, &path),
            path,
        }));
        places.extend(drives(
            std::fs::read("/proc/self/mountinfo")
                .unwrap_or_default()
                .as_slice(),
        ));
        places.push(Place {
            title: "Doma".into(),
            path: "/".into(),
            icon: "computer",
        });
        places
    }

    fn make_folder(&self, folder: &Path, name: &str) -> Result<(), Why> {
        std::fs::create_dir(folder.join(name)).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => Why::Other("There is one by that name already.".into()),
            ErrorKind::NotFound => Why::Other("The folder around it isn't there any more.".into()),
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                Why::Other("You can't make a folder here.".into())
            }
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
                Why::Other("The disk is full.".into())
            }
            _ => Why::Other(format!("That didn't work: {error}.")),
        })
    }

    fn look_at(&self, path: &Path) -> Result<Found, Why> {
        match std::fs::metadata(path) {
            Ok(there) if there.is_dir() => return Ok(Found::Folder),
            Ok(_) => return Ok(Found::File),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) if error.kind() == ErrorKind::NotADirectory => return Ok(Found::NoFolder),
            Err(error) => return Err(Why::Other(error.to_string())),
        }
        // A link to nowhere is replaced like a file.
        if disk::exists(path) {
            return Ok(Found::File);
        }
        let Some(folder) = path.parent().filter(|folder| folder.is_dir()) else {
            return Ok(Found::NoFolder);
        };
        let access = rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK;
        Ok(if rustix::fs::access(folder, access).is_ok() {
            Found::Nothing
        } else {
            Found::Closed
        })
    }

    fn free_paths(&self, folder: &Path, names: &[OsString]) -> Result<Vec<PathBuf>, Why> {
        if !folder.is_dir() {
            return Err(Why::Gone);
        }
        let mut paths: Vec<PathBuf> = Vec::with_capacity(names.len());
        for name in names {
            let mut path = folder.join(disk::free_name(folder, name));
            // Two of the app's own names can be the same.
            let mut number = 2;
            while paths.contains(&path) {
                let text = name.to_string_lossy();
                let (stem, ending) = doma_explorer::kinds::stem(&text);
                let other = format!("{stem} {number}{ending}");
                path = folder.join(disk::free_name(folder, OsStr::new(&other)));
                number += 1;
            }
            paths.push(path);
        }
        Ok(paths)
    }
}

/// Drives that somebody opened. They are mounted below `/run/media/<user>`.
fn drives(mounts: &[u8]) -> Vec<Place> {
    let text = String::from_utf8_lossy(mounts);
    let at = text.lines().filter_map(|line| line.split(' ').nth(4));
    let mut drives: Vec<Place> = at
        .filter(|path| path.starts_with("/run/media/"))
        .map(|path| PathBuf::from(path.replace("\\040", " ")))
        .filter_map(|path| {
            Some(Place {
                title: doma_explorer::home::shown(path.file_name()?),
                icon: "usb",
                path,
            })
        })
        .collect();
    drives.sort_by(|a, b| a.title.cmp(&b.title));
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk_in(home: &Path) -> RealDisk {
        RealDisk::new(Home::new(home))
    }

    #[test]
    fn looks_before_saving() {
        let home = tempfile::tempdir().unwrap();
        let at = |name: &str| home.path().join(name);
        std::fs::create_dir(at("folder")).unwrap();
        std::fs::write(at("file"), "").unwrap();
        std::os::unix::fs::symlink("nowhere", at("link")).unwrap();
        let disk = disk_in(home.path());
        for (name, found) in [
            ("new.txt", Found::Nothing),
            ("file", Found::File),
            ("link", Found::File),
            ("folder", Found::Folder),
            ("missing/new.txt", Found::NoFolder),
            ("file/new.txt", Found::NoFolder),
        ] {
            assert_eq!(disk.look_at(&at(name)), Ok(found), "{name}");
        }
        assert_eq!(disk.look_at(Path::new("/proc/new.txt")), Ok(Found::Closed));
    }

    #[test]
    fn many_files_get_names_that_are_free() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("a.png"), "").unwrap();
        let names = ["a.png", "b.png", "b.png"].map(OsString::from);
        let paths = disk_in(home.path())
            .free_paths(home.path(), &names)
            .unwrap();
        let names: Vec<_> = paths
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a 2.png", "b.png", "b 2.png"]);
        assert_eq!(
            disk_in(home.path()).free_paths(&home.path().join("x"), &[]),
            Err(Why::Gone)
        );
    }

    #[test]
    fn a_folder_that_is_gone_is_told_from_one_that_is_closed() {
        let home = tempfile::tempdir().unwrap();
        let disk = disk_in(home.path());
        assert_eq!(
            disk.read(&home.path().join("x"), &Stop::default()),
            Err(Why::Gone)
        );
        std::fs::write(home.path().join("file"), "").unwrap();
        assert!(matches!(
            disk.read(&home.path().join("file"), &Stop::default()),
            Err(Why::Other(_))
        ));
        assert_eq!(disk.make_folder(home.path(), "new"), Ok(()));
        let again = disk.make_folder(home.path(), "new").unwrap_err();
        assert_eq!(again.words(), "There is one by that name already.");
    }

    #[test]
    fn places_are_what_is_there() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("Projects")).unwrap();
        let folders = ["~/Projects", "~/Gone", "nonsense"].map(String::from);
        let places = disk_in(home.path()).places(&folders);
        let titles: Vec<_> = places
            .iter()
            .filter(|p| p.icon != "usb")
            .map(|p| p.title.as_str())
            .collect();
        assert_eq!(titles, ["Home", "Projects", "Doma"]);
        let mounts = b"1 2 0:3 / /proc rw - proc proc rw\n2 3 8:1 / /run/media/ana/My\\040Stick rw - vfat /dev/sdb1 rw\n";
        assert_eq!(drives(mounts)[0].title, "My Stick");
    }
}
