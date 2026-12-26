//! **Earlier versions** of a file in the repository (docs/DESIGN.md, "Explorer").

use super::Here;
use super::place::{Content, Home, Placed};
use super::secrets;
use crate::{Failure, Result};
use doma_bus::types::Version;
use doma_history::Repository;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

/// The versions in which a file was another one, the newest first.
pub fn list(repository: &Repository, path: &str) -> Result<Vec<Version>> {
    let path = doma_profile::check_folder(path)?;
    let found = repository.file_versions(&path)?;
    Ok(found.into_iter().map(|found| found.version).collect())
}

/// Puts an earlier version next to the present file, or in its place if there is none. Returns the path it got.
pub fn bring_back(
    here: Here,
    repository: &Repository,
    path: &str,
    version: &str,
) -> Result<String> {
    let path = doma_profile::check_folder(path)?;
    let gone = || Failure::not_found(format!("There is no version {version} of {path}."));
    let found = repository.file_versions(&path)?;
    let found = found.into_iter().find(|found| found.version.id == version);
    let found = found.ok_or_else(gone)?;
    let stored = repository.read(version, &found.stored)?.ok_or_else(gone)?;
    let content = match found.encrypted {
        true => secrets::open(here)?
            .decrypt(&found.stored, &stored)
            .map_err(secrets::failure)?,
        false => zeroize::Zeroizing::new(stored),
    };
    let time = found.version.time.parse::<jiff::Timestamp>();
    let label = match time {
        Ok(time) => {
            let here = time.to_zoned_datetime(jiff::tz::TimeZone::system());
            here.strftime("%-d %B %Y").to_string()
        }
        Err(_) => "earlier version".into(),
    };
    let is_link = found.stored.contains("secrets/links/");
    let content = if is_link {
        Content::Link(OsStr::from_bytes(&content).as_ref())
    } else {
        Content::Bytes {
            bytes: &content,
            // What was encrypted is nobody else's business here either.
            mode: if found.encrypted { 0o600 } else { 0o644 },
        }
    };
    match Home::open(&here.places.home)?.put(&path, content, &label)? {
        Placed::There | Placed::Same => Ok(path),
        Placed::Beside(path) => Ok(path),
        Placed::InTheWay => Err(Failure::refused(format!(
            "A folder on the way to {path} is a link now, so Doma doesn't write there."
        ))),
    }
}
