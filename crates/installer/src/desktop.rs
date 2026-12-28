//! The desktop to install: what a profile offers, and the profile and system for one computer.

use crate::drive;
use crate::error::{Error, Result, at};
use crate::folder::{Folder, copy_some, remove_some};
use crate::installer::Wanted;
use crate::job::Job;
use crate::places::Places;
use doma_activation_helper::flake::Machine;
use doma_history::{Options, Repository};
use doma_profile::{
    Change, Computers, FolderState, Hardware, Profile, app_title, check_computer_name, folder_state,
};
use doma_snapshot::{Computer as Whose, Snapshot, Source};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// A desktop that can be installed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offer {
    /// Such as `Animation studio`.
    pub name: String,
    /// The Doma build it was made with.
    pub build: String,
    /// What each new computer gets.
    pub apps: Vec<App>,
    /// It is the owner's own repository, so this can be one of the computers in it.
    pub own: bool,
    pub computers: Vec<Known>,
    /// The login name in the profile. The same on all computers.
    pub login: Option<String>,
    pub full_name: Option<String>,
    /// The keyboard layouts as the profile writes them, such as `us,de`.
    pub layouts: String,
    /// There are passwords and encrypted files in the repository, which another computer or the recovery key opens.
    pub locked_secrets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// The name in nixpkgs.
    pub name: String,
    pub title: String,
}

/// One of the computers in a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    pub apps: Vec<App>,
    /// It can have keyboard layouts of its own.
    pub layouts: String,
    /// When it last made a version, in the form of RFC 3339.
    pub changed: Option<String>,
}

/// Which computer this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    /// Gets everything the computers have in common, except these apps.
    New { name: String, without: Vec<String> },
    /// Gets its own setup back.
    Known { name: String },
}

impl Which {
    pub fn name(&self) -> &str {
        match self {
            Which::New { name, .. } | Which::Known { name } => name,
        }
    }
}

/// Whether something in a profile belongs to its setup. The others are the files for the home folder and the history. They
/// can be as large as the drive, and until step 5 there is only memory to put them in, so they wait for the new disk.
pub(crate) fn is_setup(path: &Path) -> bool {
    let mut parts = path.iter();
    match parts.next().and_then(OsStr::to_str) {
        Some(".git" | "home") => false,
        Some("hosts") => parts.nth(1) != Some(OsStr::new("home")),
        _ => true,
    }
}

/// Reads what a profile offers. Runs nothing.
pub(crate) fn offer(folder: &Path, own: bool) -> Result<Offer> {
    let profile = Profile::load(folder, None)?;
    let common = profile.setup(None)?;
    let apps = |names: &[String]| {
        names
            .iter()
            .map(|name| App {
                name: name.clone(),
                title: app_title(name),
            })
            .collect::<Vec<App>>()
    };
    let changed = |computer: &str| {
        // Only a repository knows about earlier versions.
        let versions = folder.join(".git").is_dir().then(|| {
            Repository::open(folder, Options::default())
                .ok()?
                .versions(200)
                .ok()
        });
        versions
            .flatten()?
            .into_iter()
            .find(|version| version.computer == computer)
            .map(|version| version.time)
    };
    let mut computers = Vec::new();
    for name in profile.computers().into_iter().filter(|_| own) {
        let setup = profile.setup(Some(&name))?;
        computers.push(Known {
            apps: apps(&setup.software.apps),
            layouts: setup.system.keyboard.clone(),
            changed: changed(&name),
            name,
        });
    }
    let account = common.account.as_ref().filter(|_| own);
    Ok(Offer {
        name: common.name.clone(),
        build: common.build.clone(),
        apps: apps(&common.software.apps),
        own,
        computers,
        login: account.map(|account| account.name.clone()),
        full_name: account.and_then(|account| account.full_name.clone()),
        layouts: common.system.keyboard.clone(),
        locked_secrets: own && folder.join("secrets/keys.toml").is_file(),
    })
}

/// Who signs in. Only used if the profile doesn't say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Person {
    pub login: String,
    pub full_name: String,
}

/// The profile for one computer, and the snapshot of it.
pub(crate) struct Prepared {
    /// Its [setup](is_setup), as it goes into the new home folder.
    pub folder: PathBuf,
    pub snapshot: Snapshot,
    pub machine: Machine,
    pub login: String,
}

/// Puts the profile together: a copy of `base` with this computer in it. `base` itself stays as it is.
///
/// Other keyboard layouts than the profile has count for this computer alone, unless it is the only one.
/// `old` is the computer that the owner's files come from. What was kept there is kept here, too.
pub(crate) fn prepare(
    places: &Places,
    base: &Path,
    wanted: &Wanted,
    person: Option<&Person>,
    hardware: &Hardware,
    old: Option<&str>,
    job: &Job,
) -> Result<Prepared> {
    let Wanted {
        which, keyboard, ..
    } = wanted;
    check_computer_name(which.name())?;
    let folder = places.work.join("profile");
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
    }
    copy_some(base, &folder, is_setup, |_| !job.is_stopped())?;
    if Profile::load(&folder, None).is_err() {
        // The wallpaper can be one of the files for the home folder.
        std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
        copy_some(
            base,
            &folder,
            |path| !path.starts_with(".git"),
            |_| !job.is_stopped(),
        )?;
    }

    let name = which.name();
    let before = Profile::load(&folder, None)?;
    let there = before.computers();
    match which {
        Which::Known { .. } if !there.iter().any(|computer| computer == name) => {
            return Err(Error::refused(
                format!("There is no computer named {name} in this profile."),
                "Choose another one.",
            ));
        }
        Which::New { .. } if there.iter().any(|computer| computer == name) => {
            return Err(Error::refused(
                format!("{name} is in your profile already."),
                "Choose it there, or take another name.",
            ));
        }
        _ => {}
    }
    let person = person.cloned().unwrap_or_else(|| Person {
        login: "doma".into(),
        full_name: String::new(),
    });
    write_hardware(&folder, name, hardware)?;
    let is_new = matches!(which, Which::New { .. });
    if is_new && !there.is_empty() && before.setup(None)?.account.is_none() {
        // Each computer has a login name of its own, and without one, the profile wouldn't be complete.
        let account = toml::toml! { [account] name = (person.login.as_str()) };
        write_host(&folder, name, "doma.toml", &account)?;
    }
    let mut profile = Profile::load(&folder, None)?;
    if let Which::New { without, .. } = which {
        for app in without {
            let computers = Computers::Only(vec![name.to_owned()]);
            profile.apply(&Change::RemoveApp {
                app: app.clone(),
                computers,
            })?;
        }
    }
    if let Some(layouts) = keyboard
        && profile.setup(Some(name))?.system.keyboard != *layouts
    {
        let alone = there.iter().all(|there| there == name);
        profile.apply(&Change::Set {
            key: "system.keyboard".into(),
            value: layouts.as_str().into(),
            computers: match alone {
                true => Computers::All,
                false => Computers::Only(vec![name.to_owned()]),
            },
        })?;
    }
    if let Some(old) = old.filter(|old| *old != name && there.iter().any(|there| there == old)) {
        let kept = profile.setup(Some(name))?.keep.folders;
        for folder in profile.setup(Some(old))?.keep.folders {
            if folder_state(&kept, &folder) == FolderState::Temporary {
                let computers = Computers::Only(vec![name.to_owned()]);
                profile.apply(&Change::Keep { folder, computers })?;
            }
        }
    }
    let known = profile.setup(Some(name))?.account;
    if known.is_none() {
        for (key, value) in [
            ("account.name", &person.login),
            ("account.full-name", &person.full_name),
        ] {
            if !value.is_empty() {
                let change = Change::Set {
                    key: key.into(),
                    value: value.as_str().into(),
                    computers: Computers::All,
                };
                profile.apply(&change)?;
            }
        }
    }
    profile.save()?;
    job.check()?;

    let snapshot = snapshot(places, &folder, name)?;
    let login = snapshot
        .setup
        .account
        .as_ref()
        .map(|account| account.name.clone());
    let machine = Machine {
        computer: name.to_owned(),
        hardware: hardware.clone(),
    };
    let login = login.ok_or_else(|| Error::other("This profile doesn't say who signs in."))?;
    Ok(Prepared {
        folder,
        snapshot,
        machine,
        login,
    })
}

/// What isn't committed in a profile. `None` if it isn't in a repository.
pub(crate) fn uncommitted(places: &Places, folder: &Path) -> Result<Option<BTreeSet<String>>> {
    if !folder.join(".git").is_dir() {
        return Ok(None);
    }
    let changes = Repository::open(folder, options(places, None, "Doma"))?.uncommitted()?;
    Ok(Some(changes.into_iter().map(|change| change.id).collect()))
}

/// Replaces the setup in the whole profile on the new disk with the one that was prepared for this computer.
pub(crate) fn lay_over(prepared: &Path, profile: &Path) -> Result<()> {
    remove_some(profile, is_setup)?;
    copy_some(prepared, profile, is_setup, |_| true)
}

fn snapshot(places: &Places, folder: &Path, computer: &str) -> Result<Snapshot> {
    let source = Source::Folder {
        path: folder.to_owned(),
        entry: None,
    };
    let store = places.work.join("snapshots");
    let mut options = doma_snapshot::Options {
        computer: Whose::Named(computer),
        // The files next to it are still where they are.
        along: Some(false),
        ..doma_snapshot::Options::default()
    };
    // The drive brings the source of a fork along, so that nobody has to download it.
    let build = Profile::load(folder, None)?.setup(Some(computer))?.build;
    let on_the_drive = drive::Manifest::read(places)
        .ok()
        .map(|manifest| drive::snapshot(places, &manifest.snapshot));
    let on_the_drive = on_the_drive.filter(|folder| {
        let setup = std::fs::read(folder.join("setup.json")).unwrap_or_default();
        serde_json::from_slice::<serde_json::Value>(&setup)
            .is_ok_and(|setup| setup["build"] == build.as_str())
    });
    let source_folder = on_the_drive
        .map(|folder| folder.join(doma_snapshot::DOMA_SOURCE))
        .filter(|folder| folder.is_dir());
    let source_folder = source_folder.as_deref().and_then(Path::to_str);
    options.build = source_folder;
    Ok(doma_snapshot::resolve_with(&source, &store, &options)?)
}

/// `hosts/<name>/hardware.toml`, new. The display layout of an old computer stays behind.
fn write_hardware(folder: &Path, name: &str, hardware: &Hardware) -> Result<()> {
    let mut table = toml::Table::try_from(hardware).map_err(odd)?;
    table.retain(|_, value| value.as_array().is_none_or(|list| !list.is_empty()));
    write_host(folder, name, "hardware.toml", &table)
}

fn odd(error: toml::ser::Error) -> Error {
    Error::other(format!(
        "The settings of this computer can't be written: {error}."
    ))
}

/// Writes one file of a computer anew.
fn write_host(folder: &Path, name: &str, file: &str, content: &toml::Table) -> Result<()> {
    let text = toml::to_string_pretty(content).map_err(odd)?;
    let in_the_way = || {
        Error::other(format!(
            "Something is in the way of hosts/{name}/{file} in this profile."
        ))
    };
    let host = Folder::own(folder)?
        .below(&Path::new("hosts").join(name), 0o755)?
        .ok_or_else(in_the_way)?;
    let _ = std::fs::remove_file(host.path().join(file));
    if host.file(OsStr::new(file), &mut text.as_bytes(), 0o644, None)? {
        Ok(())
    } else {
        Err(in_the_way())
    }
}

/// How Doma uses Git here: with the key that was made for this installation, and no settings of anybody.
pub(crate) fn options(places: &Places, computer: Option<&str>, author: &str) -> Options {
    let program = |name: &str| {
        places
            .programs
            .as_ref()
            .map_or_else(|| name.into(), |folder| folder.join(name))
    };
    Options {
        computer: computer.map(Into::into),
        author: author.into(),
        home: None,
        key: Some(places.work.join(GIT_KEY)),
        known_hosts: Some(places.work.join(KNOWN_HOSTS)),
        git: program("git"),
        ssh: program("ssh"),
    }
}

pub(crate) const GIT_KEY: &str = "git-key";
pub(crate) const KNOWN_HOSTS: &str = "known-hosts";
