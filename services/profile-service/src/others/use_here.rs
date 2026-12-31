//! Another Doma build for the profile of this computer (docs/INSTALLER.md, "Where Doma comes from"). It arrives in the profile as
//! one change that the owner can commit or undo.
//!
//! What is written here is worked out from the frozen snapshot. Afterwards, the profile leads to the same desktop as the one that
//! was reviewed: [`same_desktop`] proves it.

use super::open::chosen_setup;
use super::place::{folder_in, way};
use crate::places::{Places, set_local};
use crate::{Failure, Result};
use doma_guard::files::Closed;
use doma_history::Root;
use doma_profile::{Change, Computers, Profile};
use doma_snapshot::Snapshot;
use std::path::{Path, PathBuf};

const LOCK: &str = "flake.lock";

/// Files of the profile as they were before, by their paths in it. `None` for one that wasn't there.
type Then = Vec<(String, Option<Vec<u8>>)>;

/// What has changed in the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Used {
    before: Then,
}

impl Used {
    /// Puts the profile back as it was.
    pub fn take_back(&self, profile: &Path, closed: &Closed) -> Result<()> {
        put_back(profile, &self.before, closed)
    }
}

fn put_back(profile: &Path, before: &Then, closed: &Closed) -> Result<()> {
    for (path, bytes) in before {
        let path = Path::new(path);
        let failed = |error| Failure::io(profile.join(path))(error);
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        let folder = folder_in(profile, above, closed).map_err(failed)?;
        let place = way(&folder, name);
        match bytes {
            Some(bytes) => write(&place, bytes)?,
            None => match std::fs::remove_file(&place) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(failed(error));
                }
                _ => {}
            },
        }
    }
    Ok(())
}

/// What a change of the build writes: the lock file, and settings. All of it is in the profile.
fn is_of_the_profile(path: &str) -> bool {
    let is_inside = |part| matches!(part, std::path::Component::Normal(_));
    (path == LOCK || path.ends_with(".toml")) && Path::new(path).components().all(is_inside)
}

/// `taking-over.json`, while another build is written into the profile.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Note {
    before: Then,
    /// The Doma build in a folder on this computer that was used until then.
    build: Option<String>,
}

fn note(places: &Places) -> PathBuf {
    places.state.join("taking-over.json")
}

/// The profile has the other build now, or everything is as it was before.
pub fn is_done(places: &Places) {
    if let Err(error) = std::fs::remove_file(note(places))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("{}: {error}", note(places).display());
    }
}

/// Puts the profile back as it was if a program was killed while it changed the build. Returns whether it was. The caller
/// holds the writer.
///
/// Every program can write such a note. So it says nothing about files that a change of the build never touches, and `closed` what is protected.
pub fn take_back_interrupted(places: &Places, closed: impl FnOnce() -> Closed) -> Result<bool> {
    let path = note(places);
    let text = match places.read_own(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        // A link. Doma makes none.
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            is_done(places);
            return Ok(false);
        }
        Err(error) => return Err(Failure::io(&path)(error)),
    };
    let note = serde_json::from_slice::<Note>(&text).ok();
    let (profile, closed) = (places.active(), closed());
    let is_there = |path: &str| {
        let above = Path::new(path).parent().unwrap_or(Path::new(""));
        is_of_the_profile(path) && folder_in(&profile, above, &closed).is_ok()
    };
    let Some(note) = note.filter(|note| note.before.iter().all(|(path, _)| is_there(path))) else {
        // It is written in one piece, so this isn't one of Doma's.
        is_done(places);
        return Ok(false);
    };
    tracing::warn!("Doma was interrupted while it changed the Doma build. The one before is back.");
    put_back(&profile, &note.before, &closed)?;
    set_local(places, "build", note.build.as_deref())?;
    is_done(places);
    Ok(true)
}

/// Puts the Doma build of a snapshot into the profile it was made from, and its locked versions. Nothing is built or committed.
///
/// The caller holds the writer. If this fails, the profile on the disk is what it was. If it works, a note about what
/// was there stays on the disk until the caller says that [it is done](is_done): if the program is killed before that,
/// [`take_back_interrupted`] puts everything back.
pub fn use_here(places: &Places, profile: &mut Profile, snapshot: &Snapshot) -> Result<Used> {
    let mut edited = profile.clone();
    // The build is the same for the whole profile.
    let change = Change::Set {
        key: "build".into(),
        value: chosen_setup(snapshot)?.build.into(),
        computers: Computers::All,
    };
    let mut files = edited.apply(&change)?.files;
    files.push(LOCK.into());
    files.sort();
    files.dedup();
    // The note lies open, so what is in it comes from the profile itself, and not from where a link leads.
    let folder = Root::open(&places.active())?;
    let before = files.into_iter().map(|path| {
        let now = folder.read_linked(&path)?;
        Ok((path, now))
    });
    let before: Then = before.collect::<Result<_>>()?;
    // From now on, what is there is safe, whatever happens to this program.
    let text = serde_json::to_vec(&Note {
        before: before.clone(),
        build: super::local_build(places),
    })?;
    places.write_own(&note(places), &text)?;
    let written = replace(&places.active().join(LOCK), &snapshot.folder.join(LOCK))
        .and_then(|()| Ok(edited.save()?));
    if let Err(failure) = written {
        // If that fails, too, the note stays, so whoever writes to the profile next tries again.
        put_back(&places.active(), &before, &Closed::default())?;
        is_done(places);
        return Err(failure);
    }
    *profile = edited;
    Ok(Used { before })
}

/// Whether two snapshots are the same desktop. If not, something changed since the owner looked.
pub fn same_desktop(reviewed: &Snapshot, now: &Snapshot) -> Result<()> {
    // If the owner opened it with another Doma build, their profile names that one now.
    let chosen = Snapshot {
        setup: chosen_setup(reviewed)?,
        ..reviewed.clone()
    };
    if chosen.desktop_key()? == now.desktop_key()? {
        return Ok(());
    }
    Err(Failure::new(
        "changed",
        "Your profile has changed since you looked at this, so nothing was activated. Choose the Doma build again.",
    ))
}

/// Makes `to` the same as `from`, which can also mean that it goes away.
pub(super) fn replace(to: &Path, from: &Path) -> Result<()> {
    let (old, new) = (content(to)?, content(from)?);
    match new {
        _ if old == new => Ok(()),
        Some(new) => write(to, &new),
        None => std::fs::remove_file(to).map_err(Failure::io(to)),
    }
}

/// The bytes of a file, or `None` if there is none.
fn content(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failure::io(path)(error)),
    }
}

/// Replaces a file of the repository in one step.
pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::Builder::new()
        .prefix(".doma-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
        .tempfile_in(folder)
        .map_err(Failure::io(folder))?;
    file.write_all(bytes).map_err(Failure::io(path))?;
    file.as_file().sync_all().map_err(Failure::io(path))?;
    file.persist(path)
        .map_err(|error| Failure::io(path)(error.error))?;
    Ok(())
}
