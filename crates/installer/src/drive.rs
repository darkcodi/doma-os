//! What is on the drive that Doma was started from, and whether all of it can be read.
//!
//! Whoever builds an image puts this into it, besides the live system:
//!
//! | Path on the drive | What |
//! | --- | --- |
//! | `doma/drive.json` | The list: [`Manifest`] |
//! | `doma/desktop.doma` | The reviewed export as a bundle, with the other files in it if some were added |
//! | `doma/snapshots/<ID>/` | The frozen snapshot of that export |
//! | `doma/cache/` | Lightweight images only: the parts of a Nix cache that no other cache has |

use crate::error::{Error, Result, at};
use crate::job::{Job, Meter};
use crate::places::Places;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub(crate) const LIST: &str = "doma/drive.json";
const BUNDLE: &str = "doma/desktop.doma";
const SNAPSHOTS: &str = "doma/snapshots";
pub(crate) const FORMAT: u32 = 1;
const LONGEST_LIST: u64 = 64 << 20;

/// `doma/drive.json`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Manifest {
    #[serde(rename = "doma-drive")]
    pub format: u32,
    /// `x86_64-linux` or `aarch64-linux`.
    pub platform: String,
    /// The ID of the snapshot that the owner reviewed.
    pub snapshot: String,
    /// What the installed system takes on the disk.
    pub system_bytes: u64,
    /// Everything on the drive that the installation reads.
    pub files: Vec<Stored>,
    /// Lightweight images only: what has to be downloaded, as the files of a Nix cache.
    #[serde(default)]
    pub missing: Vec<Missing>,
    /// Where to download that, the first one first.
    #[serde(default)]
    pub caches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Stored {
    /// Relative to the root of the drive.
    pub path: String,
    /// What it is, for the owner, such as `the system`.
    pub title: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Missing {
    /// Relative to the cache, such as `nar/<hash>.nar.xz`.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Manifest {
    pub fn read(places: &Places) -> Result<Manifest> {
        let path = places.drive.join(LIST);
        let damaged = |why: String| {
            Error::other(format!(
                "The list of what is on this drive can't be used: {why}."
            ))
        };
        let mut text = Vec::new();
        File::open(&path)
            .and_then(|file| file.take(LONGEST_LIST).read_to_end(&mut text))
            .map_err(at(&path))?;
        let manifest: Manifest = serde_json::from_slice(&text).map_err(|error| {
            // A newer format may have changed everything else.
            #[derive(Deserialize)]
            struct Format {
                #[serde(rename = "doma-drive")]
                format: u32,
            }
            match serde_json::from_slice::<Format>(&text) {
                Ok(Format { format }) if format > FORMAT => newer(),
                _ => damaged(error.to_string()),
            }
        })?;
        if manifest.format > FORMAT {
            return Err(newer());
        }
        let paths = manifest
            .files
            .iter()
            .map(|file| &file.path)
            .chain(manifest.missing.iter().map(|file| &file.path));
        if let Some(odd) = paths.into_iter().find(|path| !stays_inside(path)) {
            return Err(damaged(format!("it names \"{}\"", odd.escape_debug())));
        }
        Ok(manifest)
    }

    /// Bytes that have to be downloaded.
    pub fn missing_bytes(&self) -> u64 {
        self.missing
            .iter()
            .fold(0, |sum, file| sum.saturating_add(file.size))
    }

    /// Reads everything and compares it with the list.
    pub fn verify(&self, places: &Places, job: &Job) -> Result<()> {
        let all = self
            .files
            .iter()
            .fold(0u64, |sum, file| sum.saturating_add(file.size));
        let mut meter = Meter::new(job, all);
        for file in &self.files {
            meter.text(format!("Checking {}", file.title));
            let path = places.drive.join(&file.path);
            let fine = match File::open(&path) {
                Ok(opened) => match hash(opened, |bytes| meter.add(bytes)) {
                    Ok(Some((size, sha256))) => {
                        size == file.size && sha256 == file.sha256.to_lowercase()
                    }
                    Ok(None) => return Err(Error::cancelled()),
                    // The drive can't read it any more.
                    Err(_) => false,
                },
                Err(_) => false,
            };
            if !fine {
                return Err(Error::other(format!(
                    "{} on the drive is damaged.",
                    capital(&file.title)
                ))
                .with_fix("Write the image to the drive again, or use another drive."));
            }
        }
        Ok(())
    }
}

fn newer() -> Error {
    Error::other("This drive was made with a newer version of Doma than the one that runs.")
}

pub(crate) fn bundle(places: &Places) -> PathBuf {
    places.drive.join(BUNDLE)
}

/// The folder of a frozen snapshot on the drive.
pub(crate) fn snapshot(places: &Places, id: &str) -> PathBuf {
    places.drive.join(SNAPSHOTS).join(id)
}

/// Whether a path is relative and stays below where it starts.
pub(crate) fn stays_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// The size and hash of everything in a file, or `None` if `go_on` said no.
pub(crate) fn hash(
    mut from: impl Read,
    mut go_on: impl FnMut(u64) -> bool,
) -> std::io::Result<Option<(u64, String)>> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    let mut size = 0;
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(Some((size, hex::encode(hash.finalize())))),
            Ok(count) => {
                hash.update(&buffer[..count]);
                size += count as u64;
                if !go_on(count as u64) {
                    return Ok(None);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
