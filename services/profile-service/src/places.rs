//! Where everything is. Tests put all of it into a temporary folder.

use crate::error::{Failure, Result};
use doma_history::Root;
use serde::Deserialize;
use std::io;
use std::path::{Path, PathBuf};

/// Has a folder for each user, in which that user can keep things in the Nix store. Doma's NixOS modules make the owner's.
const APPS: &str = "/nix/var/nix/profiles/per-user";

/// Folders and files that the service works with.
#[derive(Debug, Clone)]
pub struct Places {
    /// The owner's home folder.
    pub home: PathBuf,
    /// The profile repository.
    pub profile: PathBuf,
    /// Doma's own state of this user.
    pub state: PathBuf,
    /// The system that is running. What it was made from is in its folder `doma/`.
    pub system: PathBuf,
    /// Says who owns this computer and which Doma build it runs. Written by Doma's NixOS modules.
    pub about: PathBuf,
    /// Where the greeter finds out who signs in here. Not there on a virtual screen.
    pub greeter: PathBuf,
    /// The home folder with the owner's Firefox. **Only the real service of the owner's session has one,** from
    /// [`home_of_the_owner`](crate::firefox::home_of_the_owner). So no test and no other program gets near a Firefox that somebody uses.
    pub firefox: Option<PathBuf>,
    /// The programs of this Doma build, next to this one.
    pub programs: PathBuf,
    /// The owner's links to sets of apps. See [`crate::sets`].
    pub apps: PathBuf,
    /// The system profile and its generations. It says what starts by default.
    pub profiles: PathBuf,
    /// The variables of the firmware, a file for each.
    pub firmware: PathBuf,
}

/// `/etc/doma/system.json`
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct About {
    pub computer: Option<String>,
    pub build: Option<String>,
    pub platform: Option<String>,
}

impl Places {
    /// The places on this computer, as the environment has them.
    pub fn here() -> Result<Places> {
        let home = std::env::var_os("HOME").filter(|home| Path::new(home).is_absolute());
        let home = PathBuf::from(home.ok_or_else(|| {
            Failure::failed("HOME isn't set, so nobody knows whose profile this is about.")
        })?);
        let or = |name: &str, usual: &str| match std::env::var_os(name) {
            Some(folder) if Path::new(&folder).is_absolute() => PathBuf::from(folder),
            _ => home.join(usual),
        };
        let persistent = match std::env::var_os("DOMA_SCREEN") {
            Some(_) => std::env::var_os("DOMA_PERSISTENT"),
            None => None,
        };
        let persistent = PathBuf::from(persistent.unwrap_or_else(|| "/persistent".into()));
        // The versions of the computer aren't those of a screen on it.
        let on_a_screen = std::env::var_os("DOMA_SCREEN").and(home.parent());
        let computers = |usual: &str, name: &str| match on_a_screen {
            Some(folder) => folder.join(name),
            None => usual.into(),
        };
        let (profiles, firmware) = (
            computers("/nix/var/nix/profiles", "profiles"),
            computers("/sys/firmware/efi/efivars", "efivars"),
        );
        let program = doma_beside::program().map_err(Failure::io("/proc/self/exe"))?;
        let state = or("DOMA_STATE", ".local/state/doma");
        let owner = std::env::var_os("USER").filter(|name| !name.is_empty());
        let owner = owner.or_else(|| home.file_name().map(ToOwned::to_owned));
        let apps = match (
            std::env::var_os("DOMA_SCREEN"),
            std::env::var_os("DOMA_APPS"),
        ) {
            // The apps of the computer aren't those of a screen on it.
            (Some(_), None) => state.join("apps"),
            (Some(_), Some(folder)) => folder.into(),
            (None, _) => Path::new(APPS).join(owner.unwrap_or_default()),
        };
        Ok(Places {
            profile: or("DOMA_PROFILE", ".config/doma"),
            state,
            home,
            system: "/run/current-system".into(),
            about: "/etc/doma/system.json".into(),
            greeter: persistent.join("doma/greeter"),
            firefox: None,
            programs: program.parent().unwrap_or(Path::new("/")).to_owned(),
            apps,
            profiles,
            firmware,
        })
    }

    /// The profile and the Git checkout have different roots. Recheck the binding after
    /// a rename or checkout. A missing installation must never fall back to the root.
    pub fn active(&self) -> PathBuf {
        doma_profile::local_profile(&self.profile, &self.local())
            .unwrap_or_else(|_| PathBuf::from("/dev/null/doma"))
    }

    /// Where frozen snapshots are.
    pub fn snapshots(&self) -> PathBuf {
        self.state.join("snapshots")
    }

    /// Holds this computer's name in the profile.
    pub fn local(&self) -> PathBuf {
        self.state.join("local.toml")
    }

    /// This computer's key for secrets.
    pub fn key(&self) -> PathBuf {
        self.state.join("key")
    }

    /// What removed computers could read, until the owner has replaced it.
    pub fn exposed(&self) -> PathBuf {
        self.state.join("exposed.json")
    }

    /// A file that says what the running system was made from, such as `setup.json`.
    pub fn recorded(&self, name: &str) -> PathBuf {
        self.system.join("doma").join(name)
    }

    pub fn about(&self) -> About {
        let text = std::fs::read(&self.about).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// `~/Sample` as a path on the disk.
    pub fn at_home(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(rest) if !rest.is_empty() => self.home.join(rest),
            _ => self.home.clone(),
        }
    }

    /// The other way round. `None` if it isn't in the home folder.
    pub fn from_home(&self, path: &Path) -> Option<String> {
        let inside = path.strip_prefix(&self.home).ok()?.to_str()?;
        Some(format!("~/{inside}"))
    }

    /// Doma's own folder, open. **Whatever is in there is reached below it and never through a link.** Every program of the owner can put one
    /// there, and this service may open more than they can (docs/PROTECTED_FILES.md).
    pub fn own(&self) -> Result<Root> {
        std::fs::create_dir_all(&self.state).map_err(Failure::io(&self.state))?;
        Ok(Root::open(&self.state)?)
    }

    /// What a file of [this folder](Places::own) holds. For a link, or anything else that is no file, the error is
    /// [`InvalidData`](io::ErrorKind::InvalidData).
    pub fn read_own(&self, path: &Path) -> io::Result<Vec<u8>> {
        use doma_history::Error;
        let name = path.strip_prefix(&self.state).map_err(io::Error::other)?;
        match Root::open(&self.state).and_then(|own| own.read(name)) {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => Err(io::ErrorKind::NotFound.into()),
            Err(Error::Io { error, .. }) => Err(error),
            Err(error) => Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        }
    }

    /// Replaces a file of [this folder](Places::own) in one step, readable only by the owner.
    pub fn write_own(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let name = path.strip_prefix(&self.state).map_err(io::Error::other);
        let name = name.map_err(Failure::io(path))?;
        let folder = self.own()?.make(name.parent().unwrap_or(Path::new("")))?;
        let file = folder.way().join(path.file_name().unwrap_or_default());
        replace(&file, bytes).map_err(Failure::io(path))
    }

    /// `local.toml`, what only this computer knows about itself. Empty if there is none.
    pub fn local_text(&self) -> String {
        let text = self.read_own(&self.local()).unwrap_or_default();
        String::from_utf8(text).unwrap_or_default()
    }
}

/// The SSH key that opens the Git host: the one the owner chose, or else the one that Doma makes.
pub fn git_key(places: &Places) -> PathBuf {
    #[derive(Deserialize)]
    #[serde(rename_all = "kebab-case")]
    struct Local {
        git_key: Option<String>,
    }
    let chosen = toml::from_str::<Local>(&places.local_text())
        .ok()
        .and_then(|local| local.git_key);
    match chosen {
        Some(path) if path.starts_with("~/") => places.at_home(&path),
        Some(path) => path.into(),
        None => places.home.join(".ssh/doma_ed25519"),
    }
}

/// Changes one line of `local.toml`, what only this computer knows about itself. `None` removes it.
pub fn set_local(places: &Places, key: &str, value: Option<&str>) -> Result<()> {
    let path = places.local();
    let text = match places.read_own(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        // Whatever is there says how this computer is called. It isn't replaced by a file that doesn't.
        text => text.map_err(Failure::io(&path))?,
    };
    let text = String::from_utf8(text).unwrap_or_default();
    let mut local: toml::Table = toml::from_str(&text).unwrap_or_default();
    match value {
        Some(value) => local.insert(key.into(), value.into()),
        None => local.remove(key),
    };
    places.write_own(&path, local.to_string().as_bytes())
}

/// Replaces a file in one step, readable only by the owner. For one of Doma's own folder, there is [`Places::write_own`].
pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(folder)
        .and_then(|()| replace(path, bytes))
        .map_err(Failure::io(path))
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("/")))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Which start of the computer this is. Files in temporary folders are gone after another one.
pub fn boot() -> String {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    id.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_the_home_folder() {
        let places = Places {
            home: "/home/amber".into(),
            profile: "/home/amber/.config/doma".into(),
            state: "/home/amber/.local/state/doma".into(),
            system: "/run/current-system".into(),
            about: "/etc/doma/system.json".into(),
            greeter: "/persistent/doma/greeter".into(),
            firefox: None,
            programs: "/bin".into(),
            apps: "/apps".into(),
            profiles: "/profiles".into(),
            firmware: "/efivars".into(),
        };
        assert_eq!(places.at_home("~/Sample"), Path::new("/home/amber/Sample"));
        assert_eq!(places.at_home("~/"), Path::new("/home/amber"));
        assert_eq!(
            places.from_home(Path::new("/home/amber/a/b")).as_deref(),
            Some("~/a/b")
        );
        assert_eq!(places.from_home(Path::new("/home/ambers/a")), None);
    }
}
