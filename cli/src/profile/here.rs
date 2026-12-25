//! The same work without a profile service, on the files themselves: in CI, or on a computer that doesn't run Doma.
//!
//! Only what takes files and Git is done here. Building, activating and moving folders needs Doma's services.

use crate::error::{Error, Result};
use crate::paths;
use doma_bus::types::{Applied, Folder, Incoming, Job, JobState, Status, Version, Visit};
use doma_history::{Cancel, NoKey, Options, Pushed, Repository};
use doma_profile::{
    Activation, Change, Computers, FolderState, Profile, Setup, app_title, check_folder,
    differences_with, file_rule, folder_state,
};
use rustix::fs::{FlockOperation, flock};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub struct Here {
    root: PathBuf,
    /// This computer's name, whether the profile knows it or not.
    computer: Option<String>,
}

/// Keeps the service and other commands from writing at the same moment. Goes away with the program.
struct Turn(#[expect(dead_code)] File);

impl Here {
    pub fn at(root: PathBuf) -> Result<Here> {
        Ok(Here {
            root: paths::absolute(&root)?,
            computer: this_computer()?,
        })
    }

    pub fn load(&self) -> Result<Profile> {
        if !self.root.join("doma.toml").exists() {
            return Err(Error::not_found(format!(
                "There is no profile in {}. Name its folder with --profile, or start one with \"doma profile create\".",
                self.root.display()
            )));
        }
        Ok(Profile::load(&self.root, None)?)
    }

    /// This computer, if the profile has something of its own for it.
    pub fn computer<'a>(&'a self, profile: &Profile) -> Option<&'a str> {
        let name = self.computer.as_deref()?;
        profile
            .computers()
            .iter()
            .any(|c| c == name)
            .then_some(name)
    }

    pub fn setup(&self, computer: Option<&str>) -> Result<Setup> {
        let profile = self.load()?;
        Ok(profile.setup(computer.or(self.computer(&profile)))?)
    }

    pub fn create(&self, name: &str, computer: &str) -> Result<()> {
        let release = concat!(
            env!("CARGO_PKG_VERSION_MAJOR"),
            ".",
            env!("CARGO_PKG_VERSION_MINOR")
        );
        Profile::create(&self.root, name, release)?;
        let state = paths::state()?;
        let local = state.join("local.toml");
        if !local.exists() {
            fs::create_dir_all(&state).map_err(Error::writing(&state))?;
            let computer = toml::Value::from(computer);
            fs::write(&local, format!("computer = {computer}\n"))
                .map_err(Error::writing(&local))?;
        }
        Repository::open(&self.root, self.options(None)?)?;
        Ok(())
    }

    pub fn folder(&self, path: &str) -> Result<Folder> {
        let setup = self.setup(None)?;
        let path = check_folder(path)?;
        let rule = file_rule(&setup.files, &path).map(|(_, rule)| rule);
        Ok(Folder {
            state: folder_state(&setup.keep.folders, &path),
            included: rule.is_some_and(|rule| rule.include),
            encrypted: rule.is_some_and(|rule| rule.encrypted),
            // Only the folder helper knows what is mounted.
            until_reboot: false,
            path,
        })
    }

    pub fn apply(&self, changes: &[Change]) -> Result<Applied> {
        let _turn = self.turn()?;
        let mut profile = self.load()?;
        if let Some(repository) = self.repository_if_any(None)?
            && repository.visiting()?.is_some()
        {
            return Err(doma_history::Error::Visiting.into());
        }
        let mut applied = Applied {
            changed: false,
            activation: Activation::Immediate,
            files: Vec::new(),
        };
        for change in changes {
            let change = self.assets_in(self.own_value_first(change.clone(), &profile)?)?;
            let edited = profile.apply(&change)?;
            applied.changed |= edited.changed;
            applied.activation = applied.activation.max(edited.activation);
            for file in edited.files {
                if !applied.files.contains(&file) {
                    applied.files.push(file);
                }
            }
        }
        profile.save()?;
        Ok(applied)
    }

    pub fn stop_keeping(&self, folder: &str) -> Result<()> {
        let setup = self.setup(None)?;
        let folder = check_folder(folder)?;
        if let FolderState::Inherited { from } = folder_state(&setup.keep.folders, &folder) {
            return Err(Error::new(
                "kept-with-parent",
                format!("{folder} is kept with {from}. Stop keeping {from}, or leave it."),
            ));
        }
        let computers = Computers::All;
        self.apply(&[Change::StopKeeping { folder, computers }])?;
        Ok(())
    }

    // Versions.

    pub fn status(&self) -> Result<Status> {
        let profile = self.load()?;
        let computer = self.computer(&profile).map(String::from);
        let setup = profile.setup(computer.as_deref())?;
        let mut status = Status {
            computers: profile.computers(),
            computer,
            ..Status::default()
        };
        let Some(repository) = self.repository_if_any(Some(&setup))? else {
            let root = self.root.display();
            status.notice = Some(format!(
                "{root} isn't a repository of its own, so it has no versions."
            ));
            return Ok(status);
        };
        status.uncommitted = repository.uncommitted()?;
        status.unpushed = repository.unpushed()?;
        status.incoming = repository.incoming_from()?;
        status.visiting = repository.visiting()?;
        Ok(status)
    }

    pub fn diff(&self, changes: &[String]) -> Result<String> {
        Ok(self.repository()?.diff(changes)?)
    }

    pub fn commit(&self, message: &str, changes: &[String]) -> Result<String> {
        Ok(self.repository()?.commit(message, changes)?)
    }

    pub fn incoming(&self) -> Result<Incoming> {
        Ok(self.repository()?.incoming(&NoKey)?)
    }

    pub fn versions(&self, limit: u32) -> Result<Vec<Version>> {
        Ok(self.repository()?.versions(limit)?)
    }

    pub fn compare(&self, version: &str) -> Result<Visit> {
        Ok(self.repository()?.compare(version)?)
    }

    pub fn keep_version(&self) -> Result<String> {
        Ok(self.repository()?.keep_version()?)
    }

    pub fn visit(&self, version: Option<&str>) -> Result<Job> {
        let repository = self.repository()?;
        let before = self.setup(None)?;
        match version {
            Some(version) => repository.visit(version)?,
            None => repository.end_visit()?,
        };
        let after = self.setup(None)?;
        let needs_build = differences_with(&before, &after, &app_title)
            .iter()
            .any(|d| d.activation >= Activation::Rebuild);
        let text = match (version.is_some(), needs_build) {
            (true, false) => "The profile is at that version.",
            (false, false) => "The profile is where it was.",
            (_, true) => {
                "The profile is there. Nothing was built, because Doma isn't running here."
            }
        };
        let result = json!({"generation": null, "needs-restart": false});
        Ok(done("visit", text, Some(result)))
    }

    pub fn push(&self) -> Result<Job> {
        let (repository, address) = self.with_address()?;
        match repository.push(&address, &Cancel::default())? {
            Pushed::Done { versions } => {
                let text = match versions {
                    0 => "There was nothing to push.".into(),
                    1 => "1 version pushed.".into(),
                    n => format!("{n} versions pushed."),
                };
                Ok(done("push", &text, Some(json!({"versions": versions}))))
            }
            Pushed::NeedsChanges => Err(Error::new(
                "needs-changes",
                "Your repository has newer versions. Get changes first.",
            )),
        }
    }

    pub fn look(&self) -> Result<Job> {
        let (repository, address) = self.with_address()?;
        let found = repository.look(&address, &Cancel::default())?;
        let versions: u32 = found.iter().map(|from| from.versions).sum();
        let text = match versions {
            0 => "There is nothing new.".into(),
            1 => format!("1 new version from {}.", found[0].computer),
            n => format!("{n} new versions."),
        };
        Ok(done("look", &text, Some(json!({"versions": versions}))))
    }

    fn with_address(&self) -> Result<(Repository, String)> {
        let setup = self.setup(None)?;
        let address = setup.git.private.clone();
        let address = address.ok_or(doma_history::Error::NoRemote)?;
        Ok((self.repository()?, address))
    }

    fn repository(&self) -> Result<Repository> {
        let setup = self.load().and_then(|_| self.setup(None)).ok();
        let repository = self.repository_if_any(setup.as_ref())?;
        repository.ok_or_else(|| {
            Error::new(
                "no-repository",
                format!(
                    "{} isn't a repository of its own, so it has no versions.",
                    self.root.display()
                ),
            )
        })
    }

    /// Never makes one: a profile inside another repository, such as an example, belongs to that.
    fn repository_if_any(&self, setup: Option<&Setup>) -> Result<Option<Repository>> {
        if !self.root.join(".git").exists() {
            return Ok(None);
        }
        Ok(Some(Repository::open(&self.root, self.options(setup)?)?))
    }

    fn options(&self, setup: Option<&Setup>) -> Result<Options> {
        let home = paths::home()?;
        let account = setup.and_then(|setup| setup.account.as_ref());
        let author = account.map(|a| a.full_name.as_ref().unwrap_or(&a.name).clone());
        let computer = match self.load() {
            Ok(profile) if self.computer(&profile).is_none() && !profile.computers().is_empty() => {
                None
            }
            _ => self.computer.clone(),
        };
        Ok(Options {
            computer,
            author: author.unwrap_or_else(|| "Doma".into()),
            key: Some(home.join(".ssh/doma_ed25519")).filter(|key| key.exists()),
            home: Some(home),
            ..Options::default()
        })
    }

    fn turn(&self) -> Result<Turn> {
        let git = self.root.join(".git");
        let (path, file) = if git.is_dir() {
            let path = git.join("doma.lock");
            let file = File::options().create(true).append(true).open(&path);
            (path, file)
        } else {
            (self.root.clone(), File::open(&self.root))
        };
        let file = file.map_err(Error::writing(&path))?;
        loop {
            match flock(&file, FlockOperation::LockExclusive) {
                Ok(()) => return Ok(Turn(file)),
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(Error::writing(&path)(e.into())),
            }
        }
    }

    /// A setting that this computer has a value of its own for changes only here, as a click would
    /// (docs/PROFILES.md, "Imports and assets").
    fn own_value_first(&self, change: Change, profile: &Profile) -> Result<Change> {
        let Some(this) = self.computer(profile) else {
            return Ok(change);
        };
        if profile.computers().len() < 2 {
            return Ok(change);
        }
        let is_own = |key: &str| -> Result<bool> {
            let (own, common) = (profile.setup(Some(this))?, profile.setup(None)?);
            Ok(super::keys::value(&own, key)? != super::keys::value(&common, key)?)
        };
        let own = |computers: &Computers, key: &str| -> Result<Computers> {
            Ok(match computers {
                Computers::All if is_own(key)? => Computers::Only(vec![this.to_owned()]),
                computers => computers.clone(),
            })
        };
        // An unknown key gets its error from the edit, which has the better words.
        let or_all =
            |computers: &Computers, key: &str| own(computers, key).unwrap_or(computers.clone());
        let is_single = |key: &str| {
            use doma_profile::{Kind, Schema};
            let entry = Schema::current().profile.iter().find(|e| {
                key == e.key
                    || key
                        .strip_prefix(&e.key)
                        .is_some_and(|rest| rest.starts_with('.'))
            });
            !entry.is_some_and(|e| matches!(e.value, Kind::List { .. } | Kind::Map { .. }))
        };
        Ok(match change {
            Change::Set {
                key,
                value,
                computers,
            } if is_single(&key) => Change::Set {
                computers: or_all(&computers, &key),
                key,
                value,
            },
            Change::Unset { key, computers } if is_single(&key) => Change::Unset {
                computers: or_all(&computers, &key),
                key,
            },
            Change::SetShortcut {
                shortcut,
                computers,
            } => Change::SetShortcut {
                computers: or_all(&computers, &format!("shortcut.{}", shortcut.keys)),
                shortcut,
            },
            Change::RemoveShortcut { keys, computers } => Change::RemoveShortcut {
                computers: or_all(&computers, &format!("shortcut.{keys}")),
                keys,
            },
            Change::SetFile {
                path,
                include,
                encrypted,
                computers,
            } => Change::SetFile {
                computers: match profile.file_entries(Some(this)) {
                    Ok(entries)
                        if computers == Computers::All
                            && entries
                                .iter()
                                .any(|e| e.path == path && e.computer.is_some()) =>
                    {
                        Computers::Only(vec![this.to_owned()])
                    }
                    _ => computers,
                },
                path,
                include,
                encrypted,
            },
            other => other,
        })
    }

    /// Copies a picture or certificate from somewhere else into the profile, which can't name anything outside itself.
    fn assets_in(&self, change: Change) -> Result<Change> {
        let Change::Set {
            key,
            mut value,
            computers,
        } = change
        else {
            return Ok(change);
        };
        match (key.as_str(), &mut value) {
            ("appearance.wallpaper", Value::Object(fields)) => {
                if let Some(Value::String(file)) = fields.get_mut("file") {
                    *file = self.asset_in(file)?;
                }
            }
            ("appearance.wallpaper.file", Value::String(file)) => *file = self.asset_in(file)?,
            ("network.certificates", Value::Array(files)) => {
                for file in files {
                    if let Value::String(file) = file {
                        *file = self.asset_in(file)?;
                    }
                }
            }
            (key, Value::String(file)) if key.starts_with("network.certificates.") => {
                *file = self.asset_in(file)?;
            }
            _ => {}
        }
        Ok(Change::Set {
            key,
            value,
            computers,
        })
    }

    fn asset_in(&self, file: &str) -> Result<String> {
        let from = paths::on_disk(file)?;
        if !from.is_absolute() {
            return Ok(file.to_owned());
        }
        if let Ok(inside) = from.strip_prefix(&self.root) {
            return Ok(inside.to_string_lossy().into_owned());
        }
        let bytes = fs::read(&from).map_err(Error::reading(&from))?;
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let (stem, end) = match name.rsplit_once('.') {
            Some((stem, end)) if !stem.is_empty() => (stem.to_owned(), format!(".{end}")),
            _ => (name.clone().into_owned(), String::new()),
        };
        let folder = self.root.join("assets");
        fs::create_dir_all(&folder).map_err(Error::writing(&folder))?;
        for number in 1.. {
            let name = match number {
                1 => format!("{stem}{end}"),
                n => format!("{stem}-{n}{end}"),
            };
            let path = folder.join(&name);
            match fs::read(&path) {
                // The very same picture is there already.
                Ok(there) if there == bytes => return Ok(format!("assets/{name}")),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    write_new(&folder, &path, &bytes).map_err(Error::writing(&path))?;
                    return Ok(format!("assets/{name}"));
                }
                Err(e) => return Err(Error::reading(&path)(e)),
            }
        }
        Err(Error::failed("Too many files have this name."))
    }
}

/// Whoever looks sees no file or a whole one.
fn write_new(folder: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let mut file = tempfile::Builder::new()
        .prefix(".doma-")
        .tempfile_in(folder)?;
    file.write_all(bytes)?;
    let readable = fs::Permissions::from_mode(0o644);
    file.as_file().set_permissions(readable)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

/// What a job of the service would say at its end.
fn done(kind: &str, text: &str, result: Option<Value>) -> Job {
    Job {
        id: "job-1".into(),
        kind: kind.into(),
        state: JobState::Done,
        text: text.into(),
        percent: Some(100),
        error: None,
        code: None,
        result,
    }
}

/// `local.toml` says it. Without one, the computer's own name counts.
fn this_computer() -> Result<Option<String>> {
    let path = paths::state()?.join("local.toml");
    match fs::read_to_string(&path) {
        Ok(text) => {
            let table: toml::Table = toml::from_str(&text).map_err(|e| {
                Error::failed(format!(
                    "{} can't be read: {}.",
                    path.display(),
                    e.message()
                ))
            })?;
            Ok(table
                .get("computer")
                .and_then(|c| c.as_str())
                .map(String::from))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let name = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
            Ok(Some(name.trim().to_owned()).filter(|name| !name.is_empty()))
        }
        Err(e) => Err(Error::reading(&path)(e)),
    }
}
