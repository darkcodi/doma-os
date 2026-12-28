//! Shares a setup (docs/SHARING.md, "Share"). [`review`] says everything that goes along. [`Reviewed::hand_over`] then
//! sends exactly that, or nothing if something has changed since.

use super::{Here, Work, counting};
use crate::{Failure, Result};
use doma_bus::types::{self, ShareRequest, ShareReview};
use doma_profile::{Change, Computers, Profile, Setup, SoundChoice, SoundEvent, differences};
use doma_snapshot::Options;
use doma_snapshot::share::{self, Form, GitTarget, Review};
use serde_json::{Value, json};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use zeroize::Zeroizing;

/// The setup itself. Without it there is nothing to share.
const ENTRY: &str = "doma.toml";
const LOCK: &str = "flake.lock";
/// Folders of a profile that a copy for a review has no use for. Included files come from the home folder.
const NOT_NEEDED: [&str; 3] = [".git", "home", "secrets"];

/// What the owner looked at, ready to go.
pub struct Reviewed {
    review: Review,
    target: Option<String>,
    /// For a review that leaves something out: the profile without it.
    copy: Option<tempfile::TempDir>,
    /// The name of the frozen setup. Empty if it couldn't be frozen.
    snapshot: String,
    /// Only for an image: leave out what the other computer can download.
    lightweight: bool,
    /// Only for an image: the drive to erase and write to.
    drive: Option<String>,
}

impl From<share::Error> for Failure {
    fn from(error: share::Error) -> Failure {
        use share::Error;
        match error {
            Error::Profile(problems) => problems.into(),
            Error::Cancelled => Failure::cancelled(),
            Error::ChooseComputer(_) => Failure::new("choose-computer", error.to_string()),
            Error::Changed(_) => Failure::new("changed", error.to_string()),
            Error::Refused(text) => Failure::refused(text),
            Error::Host(text) => Failure::failed(text),
            Error::Bundle(_) => Failure::refused(error.to_string()),
            Error::Io { .. } => Failure::failed(error.to_string()),
        }
    }
}

fn form_of(name: &str) -> Result<Form> {
    match name {
        "git" => Ok(Form::Git),
        "folder" => Ok(Form::Folder),
        "bundle" => Ok(Form::Bundle),
        "single-file" => Ok(Form::SingleFile),
        "image" => Ok(Form::Image),
        _ => Err(Failure::refused(format!(
            "\"{name}\" isn't a way to share. There are git, folder, bundle, single-file and image."
        ))),
    }
}

/// Looks at everything that would go along. Nothing leaves the computer.
///
/// `passphrase` encrypts the other files of `request.extra`.
pub fn review(
    here: Here,
    request: &ShareRequest,
    passphrase: Option<Zeroizing<Vec<u8>>>,
) -> Result<(ShareReview, Reviewed)> {
    let form = form_of(&request.form)?;
    let passphrase = passphrase
        .map(|bytes| {
            let text = std::str::from_utf8(&bytes);
            let text = text.map_err(|_| Failure::refused("The passphrase has to be text."))?;
            Ok::<_, Failure>(text.to_owned().into())
        })
        .transpose()?;
    let lightweight = match request.mode.as_deref() {
        None | Some("offline") => false,
        Some("lightweight") => true,
        Some(other) => {
            return Err(Failure::refused(format!(
                "\"{other}\" isn't a kind of image. There are offline and lightweight."
            )));
        }
    };
    let copy = match request.leave_out.as_slice() {
        [] => None,
        paths => Some(without(here, paths)?),
    };
    let account = here.setup.account.as_ref();
    let pictures = super::shipped(here.places, "wallpapers");
    let reviewed = share::review(
        share::Request {
            form,
            profile: match &copy {
                Some(copy) => copy.path().to_owned(),
                None => here.places.profile.clone(),
            },
            entry: None,
            computer: here
                .computers
                .iter()
                .any(|name| name == here.computer)
                .then(|| here.computer.to_owned()),
            home: here.places.home.clone(),
            state: Some(here.places.state.clone()),
            pictures: pictures.is_dir().then_some(pictures),
            author: account.map(|a| a.full_name.clone().unwrap_or_else(|| a.name.clone())),
            other_files: request.extra.clone(),
            passphrase,
            unencrypted: request.unencrypted,
        },
        &mut |_| true,
    )?;
    let options = Options {
        ssh_key: here.ssh_key,
        ..Options::default()
    };
    // Only somebody who is offline and runs a fork gets none. The review itself needs no network.
    let snapshot = reviewed.snapshot(&here.places.snapshots(), &options);
    let snapshot = snapshot
        .map(|snapshot| snapshot.id)
        .unwrap_or_else(|error| {
            tracing::warn!("The share can't be frozen: {error}");
            String::new()
        });
    let files = |list: &[share::SharedFile]| {
        list.iter()
            .map(|file| types::SharedFile {
                path: file.path.clone(),
                size: file.size,
            })
            .collect()
    };
    let mut warnings: Vec<_> = reviewed
        .warnings
        .iter()
        .map(|warning| types::Warning {
            kind: warning.kind.clone(),
            path: warning.path.clone(),
            text: warning.text.clone(),
        })
        .collect();
    if form == Form::Image {
        super::unfree::warn(here.places, &reviewed.toml, lightweight, &mut warnings);
    }
    let shown = ShareReview {
        id: reviewed.id.clone(),
        snapshot: snapshot.clone(),
        setup: reviewed.setup.clone(),
        files: files(&reviewed.files),
        warnings,
        gone: reviewed.gone.clone(),
        missing: reviewed.missing.clone(),
        settings: settings(&reviewed.toml),
        extra: files(&reviewed.other_files),
        image: (form == Form::Image)
            .then(|| super::image::facts(here.places, &reviewed, lightweight)),
    };
    let ready = Reviewed {
        review: reviewed,
        target: request
            .target
            .clone()
            .filter(|target| !target.trim().is_empty()),
        copy,
        snapshot,
        lightweight,
        drive: request.drive.clone(),
    };
    Ok((shown, ready))
}

/// The setup in words, with the key of each setting. Files are listed one by one instead.
fn settings(toml: &str) -> Vec<doma_profile::Difference> {
    let nothing = json!({"schema": doma_profile::SCHEMA, "name": "", "build": ""});
    let (Ok(nothing), Ok(shared)) = (
        serde_json::from_value::<Setup>(nothing),
        toml::from_str::<Setup>(toml),
    ) else {
        return Vec::new();
    };
    let mut said = differences(&nothing, &shared);
    said.retain(|difference| !difference.key.starts_with("files."));
    said
}

/// A copy of the profile that doesn't mention these files. The owner's own profile stays as it is.
fn without(here: Here, paths: &[String]) -> Result<tempfile::TempDir> {
    let root = &here.places.profile;
    // Next to Doma's own state and not in /tmp, because it is as private as the profile.
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&here.places.state)
        .map_err(Failure::io(&here.places.state))?;
    let copy = tempfile::Builder::new()
        .prefix(".share-")
        .tempdir_in(&here.places.state)
        .map_err(Failure::io(&here.places.state))?;
    copy_profile(root, copy.path(), paths.iter().any(|path| path == LOCK))?;
    let mut profile = Profile::load(copy.path(), None)?;
    let everywhere = match profile.computers() {
        all if all.is_empty() => Computers::All,
        all => Computers::Only(all),
    };
    for path in paths {
        let changes = if path.starts_with("~/") {
            vec![Change::SetFile {
                path: path.clone(),
                include: Some(false),
                encrypted: None,
                computers: everywhere.clone(),
            }]
        } else if path == LOCK {
            continue;
        } else {
            leave_asset(here.setup, path, &everywhere)?
        };
        for change in &changes {
            profile.apply(change)?;
        }
    }
    profile.save()?;
    Ok(copy)
}

/// The changes that make a setup do without an asset. A share has all of them in `assets/`, whichever computer's they
/// are.
fn leave_asset(setup: &Setup, path: &str, everywhere: &Computers) -> Result<Vec<Change>> {
    let is_it = |asset: &str| {
        let name = Path::new(asset).file_name();
        name.is_some() && Path::new("assets").join(name.unwrap_or_default()) == Path::new(path)
    };
    let unset = |key: String| Change::Unset {
        key,
        computers: everywhere.clone(),
    };
    if setup
        .appearance
        .wallpaper
        .as_ref()
        .is_some_and(|w| is_it(&w.file))
    {
        return Ok(vec![unset("appearance.wallpaper".into())]);
    }
    // The same file can be there for several things.
    let is_heard = |event: &SoundEvent| matches!(setup.sounds.of(*event), SoundChoice::File(file) if is_it(file));
    let heard: Vec<SoundEvent> = SoundEvent::ALL.into_iter().filter(is_heard).collect();
    if !heard.is_empty() {
        let keys = heard.iter().map(|event| format!("sounds.{}", event.name()));
        return Ok(keys.map(unset).collect());
    }
    let certificates = &setup.network.certificates;
    if certificates.iter().any(|asset| is_it(asset)) {
        let rest: Vec<&String> = certificates.iter().filter(|asset| !is_it(asset)).collect();
        return Ok(vec![Change::Set {
            key: "network.certificates".into(),
            value: json!(rest),
            computers: everywhere.clone(),
        }]);
    }
    Err(Failure::refused(if path == ENTRY {
        "doma.toml is the setup itself, so it can't stay behind.".to_owned()
    } else {
        format!("{path} isn't part of this share, so it can't stay behind.")
    }))
}

fn copy_profile(root: &Path, into: &Path, without_lock: bool) -> Result<()> {
    let walk = walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            // Also those of single computers, in `hosts/<name>/`.
            let depth = entry
                .path()
                .strip_prefix(root)
                .map_or(0, |path| path.components().count());
            !(NOT_NEEDED.contains(&&*name) && matches!(depth, 1 | 3))
        });
    for entry in walk {
        let entry = entry.map_err(|error| Failure::failed(error.to_string()))?;
        let Ok(path) = entry.path().strip_prefix(root) else {
            continue;
        };
        let to = into.join(path);
        if entry.file_type().is_dir() {
            std::fs::create_dir(&to).map_err(Failure::io(&to))?;
        } else if entry.file_type().is_symlink() {
            let target = std::fs::read_link(entry.path()).map_err(Failure::io(entry.path()))?;
            symlink(target, &to).map_err(Failure::io(&to))?;
        } else if entry.file_type().is_file() && !(without_lock && path == Path::new(LOCK)) {
            std::fs::copy(entry.path(), &to).map_err(Failure::io(entry.path()))?;
        }
    }
    // The copy belongs to the same repository, so that Doma still notices when somebody is about to share into it.
    let git = root.join(".git");
    if git.is_dir() {
        let pointer = into.join(".git");
        std::fs::write(&pointer, format!("gitdir: {}\n", git.display()))
            .map_err(Failure::io(&pointer))?;
    }
    Ok(())
}

impl Reviewed {
    pub fn form(&self) -> Form {
        self.review.form
    }

    pub fn review(&self) -> &Review {
        &self.review
    }

    /// The name of the frozen setup.
    pub fn snapshot(&self) -> Result<&str> {
        match self.snapshot.as_str() {
            "" => Err(Failure::failed(
                "Your setup couldn't be frozen, so nobody could build it again. Connect to a network and look at what \
                 goes along once more.",
            )),
            name => Ok(name),
        }
    }

    pub fn lightweight(&self) -> bool {
        self.lightweight
    }

    pub fn drive(&self) -> Option<&str> {
        self.drive.as_deref()
    }

    /// The whole path that the owner chose.
    pub fn target(&self, places: &crate::places::Places, what: &str) -> Result<PathBuf> {
        let target = self.target.as_deref().unwrap_or_default().trim();
        let path = match target.strip_prefix("~/") {
            Some(_) => places.at_home(target),
            None => PathBuf::from(target),
        };
        match path.is_absolute() {
            true => Ok(path),
            false => Err(Failure::refused(format!(
                "Choose where to put the {what}: a whole path, starting with / or ~/."
            ))),
        }
    }

    /// Whether the profile was copied to leave something out.
    pub fn leaves_out(&self) -> bool {
        self.copy.is_some()
    }

    /// Sends exactly what was reviewed. Returns the result of the job.
    pub fn hand_over(&self, here: Here, work: &dyn Work) -> Result<Value> {
        let total = self.review.size();
        let target = |what: &str| self.target(here.places, what);
        match self.review.form {
            Form::Folder => {
                let folder = target("folder")?;
                let mut progress = counting(work, "Copying your setup", total);
                self.review.to_folder(&folder, &mut progress)?;
                Ok(json!({"path": folder}))
            }
            Form::Bundle => {
                let file = target("bundle")?;
                let mut progress = counting(work, "Writing the bundle", total);
                self.review.to_bundle(&file, &mut progress)?;
                Ok(json!({"path": file}))
            }
            Form::SingleFile => {
                let file = self.target.is_some().then(|| target("file")).transpose()?;
                let text = self.review.to_single_file(file.as_deref())?;
                Ok(match file {
                    Some(file) => json!({"path": file, "text": text}),
                    // For the clipboard.
                    None => json!({"text": text}),
                })
            }
            Form::Git => {
                let public = here.setup.git.public.clone();
                let remote = self.target.clone().or(public).ok_or_else(|| {
                    Failure::new(
                        "no-repository",
                        "You have no public repository yet. Enter its address in Control Panel, under Git.",
                    )
                })?;
                work.say("Sharing your setup", None);
                let mut progress = counting(work, "Sharing your setup", total);
                let published = self.review.to_git(
                    &GitTarget {
                        repository: here.places.state.join("shared.git"),
                        remote: Some(remote),
                        ssh_key: here.ssh_key.map(Path::to_owned),
                        message: None,
                        time: SystemTime::now(),
                    },
                    &mut progress,
                )?;
                Ok(json!({
                    "link": published.link,
                    "version": published.commit,
                    "new": published.new,
                }))
            }
            // It takes Nix, so `image` does it.
            Form::Image => Err(Failure::failed("An image has to be built.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_that_stays_behind_is_missed_nowhere() {
        let setup = serde_json::from_value(json!({
            "schema": 1, "name": "Amber", "build": "1.0",
            "sounds": {
                "question": "hosts/thinkpad/assets/ding.wav", "trash": "assets/ding.wav",
                "start": "assets/other.wav", "leave": "none",
            },
        }))
        .unwrap();
        let changes = leave_asset(&setup, "assets/ding.wav", &Computers::All).unwrap();
        let unset = |key: &str| Change::Unset {
            key: key.into(),
            computers: Computers::All,
        };
        assert_eq!(changes, [unset("sounds.question"), unset("sounds.trash")]);
        assert!(leave_asset(&setup, "assets/gone.wav", &Computers::All).is_err());
    }
}
