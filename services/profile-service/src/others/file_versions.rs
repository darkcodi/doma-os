//! **Earlier versions** of a file in the repository (docs/DESIGN.md, "Explorer").

use super::Here;
use super::place::{Content, Home, Placed};
use super::secrets;
use crate::{Failure, Result};
use doma_bus::types::FileVersion;
use doma_history::Repository;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

/// The versions in which a file was another one, the newest first.
pub fn list(repository: &Repository, path: &str) -> Result<Vec<FileVersion>> {
    let path = doma_profile::check_folder(path)?;
    let found = repository.file_versions(&path)?;
    let found = found.into_iter().map(|found| FileVersion {
        version: found.version,
        size: found.size,
    });
    Ok(found.collect())
}

/// The most that goes over the bus at once.
const LARGEST: usize = 100_000_000;

/// What was in a file then. For a link, it is where it led.
pub fn read(here: Here, repository: &Repository, path: &str, version: &str) -> Result<Vec<u8>> {
    let (_, content) = opened(
        here,
        repository,
        &doma_profile::check_folder(path)?,
        version,
    )?;
    if content.len() > LARGEST {
        return Err(Failure::refused(format!(
            "{path} was too large then to show it. Restore still works."
        )));
    }
    Ok(content.to_vec())
}

/// Finds a version of a file, and makes it readable.
fn opened(
    here: Here,
    repository: &Repository,
    path: &str,
    version: &str,
) -> Result<(doma_history::FileVersion, zeroize::Zeroizing<Vec<u8>>)> {
    let gone = || Failure::not_found(format!("There is no version {version} of {path}."));
    let found = repository.file_versions(path)?;
    let found = found.into_iter().find(|found| found.version.id == version);
    let found = found.ok_or_else(gone)?;
    let stored = repository.read(version, &found.stored)?.ok_or_else(gone)?;
    let content = match found.encrypted {
        true => secrets::open(here)?
            .decrypt(&found.stored, &stored)
            .map_err(secrets::failure)?,
        false => zeroize::Zeroizing::new(stored),
    };
    Ok((found, content))
}

/// Puts an earlier version next to the present file, or in its place if there is none. Returns the path it got.
pub fn bring_back(
    here: Here,
    repository: &Repository,
    path: &str,
    version: &str,
) -> Result<String> {
    let path = doma_profile::check_folder(path)?;
    let (found, content) = opened(here, repository, &path, version)?;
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
