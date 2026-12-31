//! The desktop to install: what a profile offers, and the profile and system for one computer.

use crate::drive;
use crate::error::{Error, Result, at};
use crate::folder::{Folder, copy_some, remove_some};
use crate::installer::Wanted;
use crate::job::Job;
use crate::places::Places;
use doma_activation_helper::flake::Machine;
use doma_history::{Options, Repository};
use doma_profile::{Change, Computers, Hardware, Origin, Profile, app_title, check_computer_name};
use doma_snapshot::{Computer as Whose, Snapshot, Source};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// A desktop that can be installed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offer {
    /// New computers start with their own copy of the drive's setup.
    pub independent: bool,
    /// Such as `Animation studio`.
    pub name: String,
    /// The Doma build it was made with.
    pub build: String,
    /// What each new computer gets.
    pub apps: Vec<App>,
    /// It is the owner's own repository, so this computer takes the place of one in it.
    pub own: bool,
    pub computers: Vec<Known>,
    /// The login name in the profile.
    pub login: Option<String>,
    pub full_name: Option<String>,
    /// The keyboard layouts as the profile writes them, such as `us,de`.
    pub layouts: String,
    /// The zone in the profile, before the owner chooses another.
    pub time_zone: String,
    /// There are passwords and encrypted files in the repository, which the recovery key opens.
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
    pub title: String,
    pub login: Option<String>,
    pub full_name: Option<String>,
    pub locked_secrets: bool,
    pub name: String,
    pub apps: Vec<App>,
    /// It can have keyboard layouts of its own.
    pub layouts: String,
    /// The zone in the profile, before the owner chooses another.
    pub time_zone: String,
    /// When it last made a version, in the form of RFC 3339.
    pub changed: Option<String>,
}

/// Which computer this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    /// The first computer of a setup. It gets everything in it, except these apps.
    New { name: String, without: Vec<String> },
    /// Takes the place of the computer with this name, and gets its setup. One setup is for one computer, so nobody else can
    /// be added to it.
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
    // With one computer in the setup, that is the one whose place this one takes.
    let known = profile.computers();
    let only = known.first().filter(|_| own && known.len() == 1);
    let common = profile.setup(only.map(String::as_str))?;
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
    for name in known.into_iter().filter(|_| own) {
        let setup = profile.setup(Some(&name))?;
        computers.push(Known {
            title: setup.name.clone(),
            login: setup.account.as_ref().map(|a| a.name.clone()),
            full_name: setup.account.as_ref().and_then(|a| a.full_name.clone()),
            locked_secrets: folder.join("secrets/keys.toml").is_file(),
            apps: apps(&setup.software.apps),
            layouts: setup.system.keyboard.clone(),
            time_zone: setup.system.time_zone.clone(),
            changed: changed(&name),
            name,
        });
    }
    let account = common.account.as_ref().filter(|_| own);
    Ok(Offer {
        independent: false,
        name: common.name.clone(),
        build: common.build.clone(),
        apps: apps(&common.software.apps),
        own,
        computers,
        login: account.map(|account| account.name.clone()),
        full_name: account.and_then(|account| account.full_name.clone()),
        layouts: common.system.keyboard.clone(),
        time_zone: common.system.time_zone.clone(),
        locked_secrets: own && folder.join("secrets/keys.toml").is_file(),
    })
}

/// The drive supplies defaults for a *new* setup. No existing host supplies those defaults.
pub(crate) fn independent(folder: &Path, drive: &Path) -> Result<Offer> {
    let mut offer = offer(drive, false)?;
    offer.own = true;
    offer.independent = true;
    for name in doma_profile::host_names(folder)? {
        let host = doma_profile::host_folder(folder, &name)?;
        doma_profile::installation(&host)?;
        let profile = Profile::load(&host, None)?;
        let setup = profile.setup(profile.computers().contains(&name).then_some(name.as_str()))?;
        offer.computers.push(Known {
            title: setup.name.clone(),
            login: setup.account.as_ref().map(|a| a.name.clone()),
            full_name: setup.account.as_ref().and_then(|a| a.full_name.clone()),
            locked_secrets: host.join("secrets/keys.toml").is_file(),
            name: name.clone(),
            apps: setup
                .software
                .apps
                .into_iter()
                .map(|name| App {
                    title: app_title(&name),
                    name,
                })
                .collect(),
            layouts: setup.system.keyboard,
            time_zone: setup.system.time_zone,
            changed: Repository::open(
                &host,
                Options {
                    computer: Some(name.clone()),
                    ..Options::default()
                },
            )
            .ok()
            .and_then(|r| r.versions(1).ok())
            .and_then(|mut list| list.pop())
            .map(|v| v.time),
        });
    }
    Ok(offer)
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

/// Another Doma for a setup from the owner's repository.
pub(crate) struct Newer {
    /// What the setup names.
    pub before: String,
    pub build: String,
    pub lock: Vec<u8>,
}

/// The finished programs of the first versions are nowhere any more, and compiling them would take hours. A setup that was made
/// with one of them gets the Doma of the drive. `None` for any other setup. `drive` is the desktop on the drive.
pub(crate) fn newer_doma(
    base: &Path,
    computer: &str,
    drive: impl FnOnce() -> Result<PathBuf>,
) -> Result<Option<Newer>> {
    let profile = Profile::load(base, None)?;
    let there = profile.computers();
    let computer = there.iter().find(|there| *there == computer);
    let before = profile.setup(computer.map(String::as_str))?.build;
    if !Origin::of(&before).has_lost_its_programs() {
        return Ok(None);
    }
    let drive = drive()?;
    let build = Profile::load(&drive, None)?.setup(None)?.build;
    let origin = Origin::of(&build);
    if !matches!(origin, Origin::Release(_)) || origin.has_lost_its_programs() {
        // The owner has chosen the official Doma, and nobody else's.
        return Err(gone(format!("Doma {before}")));
    }
    let lock = drive.join("flake.lock");
    let lock = std::fs::read(&lock).map_err(at(&lock))?;
    Ok(Some(Newer {
        before,
        build,
        lock,
    }))
}

fn gone(what: String) -> Error {
    Error::refused(
        format!(
            "The finished programs of {what} can't be downloaded any more, and compiling them would take hours."
        ),
        "Start from a drive with the newest official Doma, or choose a newer version of your setup.",
    )
}

/// Puts the profile together: a copy of `base` with this computer in it. `base` itself stays as it is.
///
/// A different keyboard or time zone counts for this computer alone, unless it is the only one in the profile.
pub(crate) fn prepare(
    places: &Places,
    (base, own, newer): (&Path, bool, Option<&Newer>),
    wanted: &Wanted,
    person: Option<&Person>,
    hardware: &Hardware,
    push_to: Option<&str>,
    job: &Job,
) -> Result<Prepared> {
    let Wanted {
        which, keyboard, ..
    } = wanted;
    check_computer_name(which.name())?;
    let staged = places.work.join("profile");
    let independent =
        (!own && matches!(which, Which::New { .. })) || doma_profile::host_of(base).is_some();
    let folder = if independent {
        doma_profile::host_folder(&staged, which.name())?
    } else {
        staged
    };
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
        Which::Known { .. } if !independent && !there.iter().any(|computer| computer == name) => {
            return Err(Error::refused(
                format!("There is no computer named {name} in this profile."),
                "Choose another one.",
            ));
        }
        Which::New { .. } if !there.is_empty() => {
            return Err(Error::refused(
                format!(
                    "This setup is for {}, and a setup is for one computer.",
                    there.join(", ")
                ),
                "Take the place of that one, or start with a repository of its own.",
            ));
        }
        _ => {}
    }
    let person = person.cloned().unwrap_or_else(|| Person {
        login: "doma".into(),
        full_name: String::new(),
    });
    if independent {
        let id = doma_profile::new_installation().map_err(at(&folder))?;
        let path = folder.join("installation");
        let _ = std::fs::remove_file(&path);
        if !Folder::own(&folder)?.file(
            OsStr::new("installation"),
            &mut format!("{id}\n").as_bytes(),
            0o644,
            None,
        )? {
            return Err(Error::other("Could not write the installation ID."));
        }
    }
    write_hardware(&folder, name, hardware)?;
    let mut profile = Profile::load(&folder, None)?;
    if let Some(newer) = newer {
        profile.apply(&Change::Set {
            key: "build".into(),
            value: newer.build.as_str().into(),
            computers: Computers::All,
        })?;
        let _ = std::fs::remove_file(folder.join("flake.lock"));
        Folder::own(&folder)?.file(
            OsStr::new("flake.lock"),
            &mut newer.lock.as_slice(),
            0o644,
            None,
        )?;
    }
    if let Which::New { without, .. } = which {
        for app in without {
            let computers = Computers::Only(vec![name.to_owned()]);
            profile.apply(&Change::RemoveApp {
                app: app.clone(),
                computers,
            })?;
        }
    }
    let system = profile.setup(Some(name))?.system;
    for (key, previous, value) in [
        ("system.keyboard", system.keyboard, keyboard.as_ref()),
        (
            "system.time-zone",
            system.time_zone,
            Some(&wanted.time_zone),
        ),
    ] {
        let Some(value) = value.filter(|value| **value != previous) else {
            continue;
        };
        let alone = there.iter().all(|there| there == name);
        profile.apply(&Change::Set {
            key: key.into(),
            value: value.as_str().into(),
            computers: if alone {
                Computers::All
            } else {
                Computers::Only(vec![name.to_owned()])
            },
        })?;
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
    if let Some(address) = push_to
        && profile.setup(Some(name))?.git.private.is_none()
    {
        let mut with = profile.clone();
        let change = Change::Set {
            key: "git.private".into(),
            value: address.into(),
            computers: Computers::All,
        };
        // Without it, everything else works, and Control Panel asks for the address.
        if with.apply(&change).is_ok() {
            profile = with;
        }
    }
    profile.save()?;
    job.check()?;

    let snapshot = snapshot(places, &folder, name)?;
    if snapshot.setup.system.time_zone != wanted.time_zone {
        return Err(Error::refused(
            "The profile has a different time zone.",
            "Check the time zone in your profile.",
        ));
    }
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
    let (repo, computer) =
        doma_profile::host_of(folder).map_or((folder, None), |(root, name)| (root, Some(name)));
    if !repo.join(".git").is_dir() {
        return Ok(None);
    }
    let changes = Repository::open(folder, options(places, computer, "Doma"))?.uncommitted()?;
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
    let snapshot = doma_snapshot::resolve_with(&source, &store, &options)?;
    let source = snapshot.folder.join(doma_snapshot::DOMA_SOURCE).join("nix");
    if Origin::of(&build).is_official()
        && source.join("programs.json").exists()
        && !source.join("archives.json").exists()
    {
        return Err(gone("this older Doma".into()));
    }
    Ok(snapshot)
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
    let host = if doma_profile::host_of(folder).is_some() {
        Folder::own(folder)?
    } else {
        Folder::own(folder)?
            .below(&Path::new("hosts").join(name), 0o755)?
            .ok_or_else(in_the_way)?
    };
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
        // The first push has only what was chosen in the installer, and there is no desktop yet that could ask.
        before_push: None,
    }
}

pub(crate) const GIT_KEY: &str = "git-key";
pub(crate) const KNOWN_HOSTS: &str = "known-hosts";
