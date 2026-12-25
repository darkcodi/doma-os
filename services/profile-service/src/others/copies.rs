//! Profiles that Doma has changed on the way: with everything that was edited in a preview, or with the locked versions
//! that a single `doma.toml` doesn't bring. Each is a folder of Doma's own, with a note about where it came from.

use super::Here;
use super::open::{chosen_build, lock_in};
use crate::places::Places;
use crate::{Failure, Result};
use doma_snapshot::{Build, Computer, Options, Snapshot, Source, resolve_with};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Says where a copy came from.
pub const ORIGIN: &str = "origin.toml";
/// Nobody goes on with one after that.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// `origin.toml`: what somebody opened to get this profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<String>,
    /// The snapshot.
    pub id: String,
}

impl Origin {
    /// Where a snapshot really came from, also if Doma changed it on the way.
    pub fn of(places: &Places, snapshot: &Snapshot) -> Origin {
        if let Some(origin) = folder_of(places, snapshot)
            .and_then(|folder| std::fs::read_to_string(folder.join(ORIGIN)).ok())
            .and_then(|text| toml::from_str(&text).ok())
        {
            return origin;
        }
        Origin {
            source: snapshot.source.to_string(),
            revision: snapshot.revision.clone(),
            computer: snapshot.computer.clone(),
            id: snapshot.id.clone(),
        }
    }

    pub fn write(&self, folder: &Path) -> Result<()> {
        let text = toml::to_string(self).map_err(|error| Failure::failed(error.to_string()))?;
        let text = format!(
            "# Where this profile came from. Doma wrote this down when it was copied.\n{text}"
        );
        let path = folder.join(ORIGIN);
        std::fs::write(&path, text).map_err(Failure::io(&path))
    }
}

fn place(places: &Places) -> PathBuf {
    places.state.join("opened")
}

/// The copy that a snapshot was made from, if it was.
fn folder_of<'a>(places: &Places, snapshot: &'a Snapshot) -> Option<&'a Path> {
    match &snapshot.source {
        Source::Folder { path, .. } if path.parent() == Some(&place(places)) => Some(path),
        _ => None,
    }
}

/// Makes a copy with `fill` and freezes it for the same computer and Doma build as `from`. `folder` is that of the
/// build, if it is on this computer.
pub fn make(
    here: Here,
    from: &Snapshot,
    folder: Option<&str>,
    fill: impl FnOnce(&Path) -> Result<()>,
) -> Result<Snapshot> {
    let place = place(here.places);
    std::fs::create_dir_all(&place).map_err(Failure::io(&place))?;
    let copy = tempfile::Builder::new()
        .prefix("profile-")
        .tempdir_in(&place)
        .map_err(Failure::io(&place))?;
    fill(copy.path())?;
    Origin::of(here.places, from).write(copy.path())?;

    let manifest = from.manifest()?;
    let build = match manifest.build {
        Build::Folder => Some(folder.ok_or_else(|| lost_build(from))?.to_owned()),
        _ => chosen_build(from)?,
    };
    // Whoever filled the copy took the one of the build that was chosen, or a newer one from inside a preview.
    let versions = lock_in(copy.path())?;
    let source = Source::Folder {
        path: copy.path().to_owned(),
        entry: Some(manifest.entry),
    };
    let options = Options {
        build: build.as_deref(),
        versions: versions.as_deref(),
        ssh_key: here.ssh_key,
        along: Some(true),
        ..Options::default()
    };
    let store = here.places.snapshots();
    let snapshot = match resolve_with(&source, &store, &options) {
        // A preview holds the setup of the one computer that was tried. A copy of a file can hold several.
        Err(doma_snapshot::Error::ChooseComputer(_)) => {
            let computer = from.computer.as_deref();
            let computer = computer.map_or(Computer::Common, Computer::Named);
            resolve_with(
                &source,
                &store,
                &Options {
                    computer,
                    ..options
                },
            )?
        }
        other => other?,
    };
    let _ = copy.keep();
    Ok(snapshot)
}

/// The folder of a Doma build is only known while the service runs.
pub fn lost_build(snapshot: &Snapshot) -> Failure {
    Failure::not_found(format!(
        "Doma no longer knows in which folder the build for {} is. Open the profile with it again.",
        snapshot.setup.name
    ))
}

/// Removes copies that nobody has used for a while.
pub fn tidy(places: &Places) {
    let entries = std::fs::read_dir(place(places))
        .into_iter()
        .flatten()
        .flatten();
    for entry in entries {
        let changed = entry.metadata().and_then(|metadata| metadata.modified());
        let age = changed.ok().and_then(|changed| changed.elapsed().ok());
        if age.is_some_and(|age| age > UNUSED)
            && let Err(error) = std::fs::remove_dir_all(entry.path())
        {
            tracing::warn!("{}: {error}", entry.path().display());
        }
    }
}
