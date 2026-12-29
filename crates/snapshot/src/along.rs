//! Files that travel next to a snapshot: those its author included from the home folder, without encryption. They
//! don't change the system, so the ID doesn't cover them (docs/PROFILES.md, "Snapshots").

use crate::beneath::{Links, Root};
use crate::store::Store;
use crate::{Error, Snapshot, Source};
use doma_profile::{Setup, check_computer_name, file_rule};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// A file that came along with a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Along {
    /// Where it belongs, starting with `~/`.
    pub path: String,
    pub size: u64,
    /// Set for a symbolic link: where it points. Only the link came along. Whoever copies it has to make a link
    /// again. Following it would read a file of this computer.
    pub link: Option<PathBuf>,
    /// Where it is now.
    pub file: PathBuf,
}

impl Snapshot {
    /// The files that came along, by their path. Empty if the snapshot was made without them.
    ///
    /// They are those of this very snapshot, and stay what they are, whatever the author has changed since. To find them
    /// again later, keep the [reference](Snapshot::reference): the ID alone doesn't cover them.
    pub fn along(&self) -> Result<Vec<Along>, Error> {
        let Some(source) = self.kept_source() else {
            return Ok(Vec::new());
        };
        select(&source, &self.setup, self.computer.as_deref())?
            .into_iter()
            .map(|(path, inside, metadata)| {
                let file = source.join(inside);
                Ok(Along {
                    path: format!("~/{}", path.display()),
                    size: metadata.len(),
                    link: metadata
                        .is_symlink()
                        .then(|| std::fs::read_link(&file))
                        .transpose()
                        .map_err(Error::io(&file))?,
                    file,
                })
            })
            .collect()
    }

    /// The profile as its author wrote it, with every comment. For a download, this is the
    /// copy that belongs to this snapshot, whatever has happened to the original since. For a file or folder of this
    /// computer it is the folder itself. `None` if it isn't there any more.
    pub fn profile_folder(&self) -> Option<PathBuf> {
        let folder = match &self.source {
            Source::File { path } => path.parent()?.to_owned(),
            Source::Folder { path, .. } => path.clone(),
            _ => self.kept_source()?,
        };
        if let Some(name) = self.computer.as_deref()
            && !folder.join("doma.toml").exists()
            && let Ok(host) = doma_profile::host_folder(&folder, name)
            && host.join("doma.toml").is_file()
        {
            return Some(host);
        }
        folder.is_dir().then_some(folder)
    }

    fn kept_source(&self) -> Option<PathBuf> {
        let store = Store::open(self.folder.parent()?).ok()?;
        let source = store.source(&self.id, self.beside.as_deref()?);
        source.is_dir().then_some(source)
    }
}

/// The path below the home folder, the path in the source, and what is there.
type Found = (PathBuf, PathBuf, std::fs::Metadata);

/// All files and links below a folder, sorted, with paths relative to it. Follows nothing, and skips pipes and the like.
fn walk(folder: &Path) -> Result<Vec<(PathBuf, std::fs::Metadata)>, Error> {
    let mut found = Vec::new();
    for entry in walkdir::WalkDir::new(folder)
        .follow_links(false)
        .follow_root_links(false)
        .sort_by_file_name()
        .into_iter()
        // A repository in an included folder comes without its history, and Git would run what is in there.
        .filter_entry(|entry| !crate::bundle::is_git_folder(entry.file_name().as_encoded_bytes()))
    {
        let entry = entry.map_err(|error| Error::Io {
            path: error.path().unwrap_or(folder).to_owned(),
            error: error
                .into_io_error()
                .unwrap_or(std::io::ErrorKind::Other.into()),
        })?;
        let kind = entry.file_type();
        if !kind.is_file() && !kind.is_symlink() {
            continue;
        }
        let metadata = entry.metadata().map_err(|error| Error::Io {
            path: entry.path().to_owned(),
            error: error.into(),
        })?;
        let relative = entry
            .path()
            .strip_prefix(folder)
            .map(Path::to_owned)
            .unwrap_or_default();
        found.push((relative, metadata));
    }
    Ok(found)
}

/// Whether every folder on the way is a real one.
pub(crate) fn no_links_on_the_way(root: &Path, path: &Path) -> bool {
    path.ancestors()
        .filter(|above| !above.as_os_str().is_empty())
        .all(|above| {
            std::fs::symlink_metadata(root.join(above)).is_ok_and(|metadata| metadata.is_dir())
        })
}

/// The files for one computer that were included without encryption, sorted by their path in the home folder.
fn select(root: &Path, setup: &Setup, computer: Option<&str>) -> Result<Vec<Found>, Error> {
    let mut files = BTreeMap::new();
    // The computer's own file wins over the one they have in common.
    let own = computer
        .filter(|computer| check_computer_name(computer).is_ok())
        .map(|computer| Path::new("hosts").join(computer).join("home"));
    for home in own.into_iter().chain([PathBuf::from("home")]) {
        if !no_links_on_the_way(root, &home) {
            continue;
        }
        for (path, metadata) in walk(&root.join(&home))? {
            let name = format!("~/{}", path.to_string_lossy());
            let included = file_rule(&setup.files, &name)
                .is_some_and(|(_, rule)| rule.include && !rule.encrypted);
            if included {
                files
                    .entry(path)
                    .or_insert_with_key(|path| (home.join(path), metadata));
            }
        }
    }
    Ok(files
        .into_iter()
        .map(|(path, (inside, metadata))| (path, inside, metadata))
        .collect())
}

/// Copies the files for one computer from a folder that belongs to the owner, each to the same path in the copy.
/// Returns a hash that is another one as soon as any of them has changed.
pub(crate) fn collect(
    root: &Path,
    setup: &Setup,
    computer: Option<&str>,
    into: &Path,
) -> Result<String, Error> {
    let source = Root::open(root).map_err(Error::io(root))?;
    let mut hash = Sha256::new();
    for (_, inside, metadata) in select(root, setup, computer)? {
        // Included files can be films, so they aren't read for this. No program can write to a file and leave the time
        // of its last change as it was.
        hash.update(inside.as_os_str().as_bytes());
        for number in [
            0,
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mode().into(),
            metadata.ctime().cast_unsigned(),
            metadata.ctime_nsec().cast_unsigned(),
        ] {
            hash.update(number.to_le_bytes());
        }
        let (from, to) = (root.join(&inside), into.join(&inside));
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder).map_err(Error::io(folder))?;
        }
        if metadata.is_symlink() {
            let target = std::fs::read_link(&from).map_err(Error::io(&from))?;
            symlink(target, &to).map_err(Error::io(&to))?;
        } else {
            copy(&source, &inside, &metadata, &to).map_err(Error::io(&from))?;
        }
    }
    Ok(hex::encode(hash.finalize()))
}

/// Copies a file. On Btrfs, the copy shares its data with the original and takes no space.
fn copy(
    source: &Root,
    path: &Path,
    metadata: &std::fs::Metadata,
    to: &Path,
) -> std::io::Result<()> {
    let mut from = source.file(path, Links::Never)?;
    let mode = match metadata.permissions().mode() & 0o100 {
        0 => 0o644,
        _ => 0o755,
    };
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(to)?;
    if rustix::fs::ioctl_ficlone(&to, &from).is_err() {
        std::io::copy(&mut from, &mut to)?;
    }
    Ok(())
}
