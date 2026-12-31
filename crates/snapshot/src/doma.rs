//! The Doma source a snapshot is for: a release, a fork pinned to a commit, or a local folder with its edits.

use crate::address::{self, Remote, remote_source};
use crate::beneath::{Links, Root, Trouble, inside};
use crate::checkout::fetch_repository;
use crate::git::{Pin, working_tree};
use crate::lock::{self, Lock};
use crate::store::{Build, DOMA_SOURCE, Freezer, Manifest, Staging, Store, link_stays_inside};
use crate::{Error, Options, Source};
use std::collections::BTreeSet;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn refused(message: impl Into<String>) -> Error {
    Error::Source(message.into())
}

/// Longer than any lock file. Only to never read an endless one.
const LONGEST_LOCK: u64 = 16 * 1024 * 1024;

/// A Doma source, found but not frozen yet.
pub(crate) enum DomaSource {
    Release(String),
    /// Files on the disk.
    Tree {
        build: Build,
        root: PathBuf,
        files: BTreeSet<PathBuf>,
        /// For a fork, the folder it was downloaded to.
        _staging: Option<Staging>,
    },
    /// Another snapshot already holds the same commit.
    Known {
        folder: PathBuf,
        manifest: Manifest,
        build: Build,
    },
}

/// Whether somebody who chooses this build means a release, and neither an address nor a folder.
pub(crate) fn is_release(build: &str) -> Result<bool, Error> {
    let build = build.trim();
    Ok(as_folder(build)?.is_none() && !build.contains(['/', ':']))
}

/// The commit that a profile pins its own build to, if that is a fork: the one in its address, or the one in its lock
/// file. `None` if only somebody who asks can tell.
pub fn pinned_commit(build: &str, lock: Option<&[u8]>) -> Option<String> {
    let (url, revision) = address_of(build.trim()).ok()?;
    let remote = Remote::parse(&url).ok()?;
    let lock = lock.and_then(|lock| Lock::parse(lock).ok());
    lock.and_then(|lock| lock.doma(&remote, revision.as_deref()))
        .or_else(|| address::commit(&revision?))
}

/// The commit of the Doma build that a lock file names.
pub fn locked_commit(lock: &[u8]) -> Option<String> {
    Lock::read(lock).ok()?.commit()
}

/// When that commit was made, in seconds since 1970.
pub fn locked_time(lock: &[u8]) -> Option<i64> {
    Lock::read(lock).ok()?.time()
}

/// Checks that a snapshot leads to the build it is for. `folder` is the folder of one that was checked.
///
/// The source of a build is in the snapshot, and is what counts. Only for a release, the lock file says where the source
/// is. So one that comes with a source for a release, or without one for any other build, would run something else than
/// it says.
pub fn check_build(folder: &Path) -> Result<(), Error> {
    let read = |name: &str| match std::fs::read(folder.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::io(folder.join(name))(error)),
    };
    let manifest = read(crate::store::MANIFEST)?.unwrap_or_default();
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|error| {
        refused(format!(
            "Nothing says which Doma build this is for: {error}."
        ))
    })?;
    let has_source = folder.join(DOMA_SOURCE).is_dir();
    let lock = read(lock::FILE)?;
    let lock = lock.as_deref().map(Lock::parse).transpose()?;
    match (&manifest.build, has_source) {
        (Build::Release { version }, false) => match lock {
            Some(lock) => Ok(lock.check_release(version)?),
            None => Ok(()),
        },
        (Build::Release { version }, true) => Err(refused(format!(
            "This version says that it is for Doma {version}, and brings the source of another build."
        ))),
        (Build::Repository { .. } | Build::Folder, false) => Err(refused(
            "The source of the Doma build is missing from this version.",
        )),
        (Build::Repository { .. } | Build::Folder, true) => {
            let own = read(&format!("{DOMA_SOURCE}/{}", lock::FILE))?;
            match (lock, own) {
                (Some(lock), Some(own)) => Ok(lock.check_against(&own)?),
                _ => Ok(()),
            }
        }
    }
}

/// The address of a build on the web, and the branch, tag or commit in it.
fn address_of(build: &str) -> Result<(String, Option<String>), Error> {
    match remote_source(build)? {
        Some(Source::Repository { url, revision, .. }) => Ok((url, revision)),
        Some(Source::Link { url }) => {
            let url = address::web_url(&url)?;
            let (revision, _) = address::asked_for(&url);
            Ok((address::plain(&url), revision))
        }
        _ => Err(refused(format!(
            "Doma can't tell which build \"{build}\" is. Name a release, such as 1.0, or the address of a fork."
        ))),
    }
}

/// Finds the Doma source. `named` is what the profile says, and counts only if `options` names no other one.
pub(crate) fn find(
    named: &str,
    lock: Option<&Lock>,
    store: &Store,
    options: &Options,
) -> Result<DomaSource, Error> {
    let (build, chosen) = match options.build {
        Some(build) => (build.trim(), true),
        None => (named.trim(), false),
    };
    if chosen && let Some(folder) = as_folder(build)? {
        return local(&folder, store, options);
    }
    if !build.contains(['/', ':']) {
        return release(build).map(DomaSource::Release);
    }
    // The profile may come from a stranger, so it can only name a build by an address on the web.
    let (url, revision) = address_of(build)?;
    let remote = Remote::parse(&url)?;
    // The lock file already pins the build a profile is made with. Then nobody has to be asked, and a rebuild
    // works without a network.
    let pinned = lock.and_then(|lock| lock.doma(&remote, revision.as_deref()));
    let revision = if chosen && options.versions.is_some() {
        let pinned =
            pinned.ok_or_else(|| refused("The lock file is for a different Doma source."))?;
        if let Some(asked) = revision.as_deref().and_then(address::commit)
            && asked != pinned
        {
            return Err(refused("The lock file is for a different Doma commit."));
        }
        Some(pinned)
    } else {
        pinned.filter(|_| !chosen).or(revision)
    };
    fork(&url, &remote, revision.as_deref(), store, options)
}

fn release(version: &str) -> Result<String, Error> {
    let fine = !version.is_empty()
        && version.len() <= 200
        && !version.chars().any(|c| c.is_control() || c.is_whitespace());
    match fine {
        true => Ok(version.to_owned()),
        false => Err(refused(
            "The profile doesn't say which Doma build it was made with. Add a line such as build = \"1.0\" to it.",
        )),
    }
}

/// A build from this computer is written as a path: `.`, `../doma` or `/home/ada/doma`.
fn as_folder(build: &str) -> Result<Option<PathBuf>, Error> {
    let is_path = matches!(build, "." | ".." | "~")
        || ["./", "../", "/", "~/"]
            .iter()
            .any(|start| build.starts_with(start));
    // `doma` alone could be a release, `src/doma` only a folder.
    let looks_like_one = build.contains('/') && !build.contains(':') && Path::new(build).is_dir();
    if !is_path && !looks_like_one {
        return Ok(None);
    }
    match address::parse_source(build)? {
        Source::Folder { path, .. } => Ok(Some(path)),
        Source::Repository { url, .. } => Err(refused(format!(
            "{url} is a repository without files. Clone it, and name the folder of the clone."
        ))),
        _ => Err(refused(format!("{build} isn't a folder."))),
    }
}

fn fork(
    url: &str,
    remote: &Remote,
    revision: Option<&str>,
    store: &Store,
    options: &Options,
) -> Result<DomaSource, Error> {
    let known = |commit: &str| {
        let (folder, manifest) = store.with_doma(commit)?;
        Some(DomaSource::Known {
            folder,
            manifest,
            build: Build::Repository {
                url: url.to_owned(),
                commit: commit.to_owned(),
            },
        })
    };
    let staging = store.staging()?;
    let into = staging.folder("source")?;
    let mut found = None;
    let tree = fetch_repository(remote, revision, false, &staging, &into, options, |pin| {
        if let Pin::Commit { id, .. } = pin {
            found = known(id);
        }
        found.is_none()
    })?;
    if let Some(found) = found {
        return Ok(found);
    }
    let Some((tree, _)) = tree else {
        return Err(refused(format!("Doma couldn't read {remote}.")));
    };
    if let Some(submodule) = tree.submodules.first() {
        return Err(submodule_in(&remote.to_string(), submodule));
    }
    let mut files = BTreeSet::new();
    for entry in walkdir::WalkDir::new(&into).follow_links(false) {
        let entry = entry.map_err(|error| Error::Io {
            path: into.clone(),
            error: error
                .into_io_error()
                .unwrap_or(std::io::ErrorKind::Other.into()),
        })?;
        if !entry.file_type().is_dir()
            && let Ok(path) = entry.path().strip_prefix(&into)
        {
            files.insert(path.to_owned());
        }
    }
    Ok(DomaSource::Tree {
        build: Build::Repository {
            url: url.to_owned(),
            commit: tree.commit,
        },
        root: into,
        files,
        _staging: Some(staging),
    })
}

fn submodule_in(place: &str, submodule: &str) -> Error {
    refused(format!(
        "{place} has a Git submodule at {submodule}, and Doma doesn't follow submodules. Put its files into the repository."
    ))
}

/// New files in a local Doma source that Git neither tracks nor ignores. They aren't part of a snapshot until they are
/// chosen with [`Options::new_files`].
pub fn new_files(folder: &Path) -> Result<Vec<PathBuf>, Error> {
    let folder = std::path::absolute(folder).map_err(Error::io(folder))?;
    let home = tempfile::tempdir().map_err(Error::io(std::env::temp_dir()))?;
    Ok(working_tree(&folder, home.path())?
        .map(|tree| tree.new)
        .unwrap_or_default())
}

fn local(folder: &Path, store: &Store, options: &Options) -> Result<DomaSource, Error> {
    let staging = store.staging()?;
    let mut files = BTreeSet::new();
    match working_tree(folder, staging.path())? {
        Some(tree) => {
            if let Some(submodule) = tree.submodules.first() {
                return Err(submodule_in(
                    &folder.display().to_string(),
                    &submodule.display().to_string(),
                ));
            }
            // Edited files count as they are on the disk, and deleted ones not at all.
            files.extend(
                tree.tracked
                    .into_iter()
                    .filter(|file| std::fs::symlink_metadata(folder.join(file)).is_ok()),
            );
            for chosen in options.new_files {
                let chosen = relative(folder, chosen)?;
                let before = files.len();
                files.extend(
                    tree.new
                        .iter()
                        .filter(|file| file.starts_with(&chosen))
                        .cloned(),
                );
                if files.len() == before && !files.iter().any(|file| file.starts_with(&chosen)) {
                    // Not in the list, because Git ignores it. The owner named it all the same.
                    files.extend(everything(folder, &chosen, options)?);
                }
            }
        }
        // Not in Git, for example an unpacked release. Then everything counts.
        None => files.extend(everything(folder, Path::new(""), options)?),
    }
    if files.is_empty() {
        return Err(refused(format!(
            "{} holds no Doma source.",
            folder.display()
        )));
    }
    Ok(DomaSource::Tree {
        build: Build::Folder,
        root: folder.to_owned(),
        files,
        _staging: None,
    })
}

/// A chosen file, relative to the source folder.
fn relative(folder: &Path, chosen: &Path) -> Result<PathBuf, Error> {
    let within = match chosen.is_absolute() {
        true => chosen.strip_prefix(folder).ok(),
        false => Some(chosen),
    };
    let path = within.and_then(inside).ok_or_else(|| {
        refused(format!(
            "{} isn't in the Doma source at {}.",
            chosen.display(),
            folder.display()
        ))
    })?;
    if std::fs::symlink_metadata(folder.join(&path)).is_err() {
        return Err(refused(format!(
            "There is no file or folder at {}.",
            folder.join(&path).display()
        )));
    }
    Ok(path)
}

/// Every file in a folder, except for repositories and what a build tool marked as its cache.
fn everything(folder: &Path, start: &Path, options: &Options) -> Result<Vec<PathBuf>, Error> {
    let mut files = Vec::new();
    let walk = walkdir::WalkDir::new(folder.join(start))
        .follow_links(false)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|entry| {
            !crate::bundle::is_git_folder(entry.file_name().as_encoded_bytes())
                && !(entry.file_type().is_dir() && entry.path().join("CACHEDIR.TAG").exists())
        });
    for entry in walk {
        let entry = entry.map_err(|error| Error::Io {
            path: error.path().unwrap_or(folder).to_owned(),
            error: error
                .into_io_error()
                .unwrap_or(std::io::ErrorKind::Other.into()),
        })?;
        if entry.file_type().is_dir() {
            continue;
        }
        if let Ok(path) = entry.path().strip_prefix(folder) {
            files.push(path.to_owned());
        }
        if files.len() > options.limits.files {
            return Err(refused(format!(
                "{} holds more than {} files, so it isn't just a Doma source. Remove what was built in it.",
                folder.display(),
                options.limits.files
            )));
        }
    }
    Ok(files)
}

impl DomaSource {
    /// Checks that the lock file of a profile brings only what this build is made of. It may name other versions.
    pub fn check(&self, lock: &Lock) -> Result<(), Error> {
        let root = match self {
            DomaSource::Release(version) => return Ok(lock.check_release(version)?),
            DomaSource::Tree { root, files, .. } if files.contains(Path::new(lock::FILE)) => {
                root.clone()
            }
            DomaSource::Tree { .. } => return Ok(()),
            DomaSource::Known { folder, .. } => folder.join(DOMA_SOURCE),
        };
        let own = Root::open(&root)
            .map_err(Trouble::Io)
            .and_then(|root| root.file(lock::FILE, Links::Never));
        let mut text = Vec::new();
        match own {
            Ok(file) => file
                .take(LONGEST_LOCK)
                .read_to_end(&mut text)
                .map_err(Error::io(root.join(lock::FILE)))?,
            // The build brings no versions of its own.
            Err(_) => return Ok(()),
        };
        Ok(lock.check_against(&text)?)
    }

    /// Copies the source into a snapshot. Returns what the snapshot says about it.
    pub fn freeze(self, freezer: &mut Freezer) -> Result<Build, Error> {
        match self {
            DomaSource::Release(version) => Ok(Build::Release { version }),
            DomaSource::Known {
                folder,
                manifest,
                build,
            } => {
                let root = Root::open(&folder).map_err(Error::io(&folder))?;
                for (name, frozen) in &manifest.files {
                    if Path::new(name).starts_with(DOMA_SOURCE) {
                        freezer.take(&root, &manifest.id, name, frozen)?;
                    }
                }
                Ok(build)
            }
            DomaSource::Tree {
                build, root, files, ..
            } => {
                let source = Root::open(&root).map_err(Error::io(&root))?;
                let before = (build == Build::Folder).then(|| crate::folder::head(&root));
                for path in &files {
                    freeze_file(&source, &root, path, freezer)?;
                }
                if let Some(before) = before {
                    freezer.record_folder(&root, before);
                }
                Ok(build)
            }
        }
    }
}

fn freeze_file(
    source: &Root,
    root: &Path,
    path: &Path,
    freezer: &mut Freezer,
) -> Result<(), Error> {
    let full = root.join(path);
    let name = format!("{DOMA_SOURCE}/{}", address::path_as_text(path)?);
    match source.file(path, Links::Never) {
        Ok(mut file) => {
            let mode = file
                .metadata()
                .map_err(Error::io(&full))?
                .permissions()
                .mode();
            freezer.file(&name, &mut file, mode & 0o100 != 0)
        }
        // Deleted, or its folder was replaced by a link since. For Git, such a file is gone, too.
        Err(Trouble::Missing) => Ok(()),
        Err(Trouble::Leaves) => match std::fs::symlink_metadata(&full) {
            Ok(metadata) if metadata.is_symlink() => {
                let Ok(target) = source.link(path) else {
                    return Ok(());
                };
                if !link_stays_inside(path, &target) {
                    return Err(refused(format!(
                        "The link {} leads out of the Doma source, to {}. Replace it with a copy of the file.",
                        full.display(),
                        target.display()
                    )));
                }
                freezer.link(&name, address::path_as_text(&target)?)
            }
            _ => Ok(()),
        },
        Err(Trouble::NotAFile) => Err(refused(format!(
            "{} isn't an ordinary file, so it can't be part of a Doma source.",
            full.display()
        ))),
        Err(Trouble::Io(error)) => Err(Error::io(full)(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lock file pins the Doma build too, so a rebuild with an unchanged fork works without a network.
    #[test]
    fn a_locked_fork_that_is_already_here_needs_no_network() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("snapshots")).unwrap();
        let options = Options::default();
        let commit = "0123456789abcdef0123456789abcdef01234567";
        // Nobody will ever answer at this address.
        let url = "https://doma.invalid/ada/doma";
        let build = Build::Repository {
            url: url.into(),
            commit: commit.into(),
        };
        let mut freezer = Freezer::new(&store, "It", &options.limits).unwrap();
        freezer.bytes("doma-source/flake.nix", b"{ }").unwrap();
        let first = freezer.finish(1, "doma.toml", build.clone()).unwrap();
        store.remember_doma(commit, &first.id).unwrap();

        let lock = serde_json::json!({
            "version": 7,
            "root": "root",
            "nodes": {
                "root": { "inputs": { "doma": "doma" } },
                "doma": {
                    "locked": { "type": "git", "url": url, "rev": commit },
                    "original": { "type": "git", "url": url, "ref": "main" }
                }
            }
        });
        let lock = Lock::parse(lock.to_string().as_bytes()).unwrap();
        let found = find(&format!("{url}#main"), Some(&lock), &store, &options).unwrap();
        let mut freezer = Freezer::new(&store, "It", &options.limits).unwrap();
        assert_eq!(found.freeze(&mut freezer).unwrap(), build);
        let again = freezer.finish(1, "doma.toml", build).unwrap();
        assert_eq!(again, first);

        // For another branch, the lock file says nothing, and the repository has to be asked.
        let error = find(&format!("{url}#next"), Some(&lock), &store, &options);
        assert!(error.is_err());
    }

    #[test]
    fn a_release_is_a_word() {
        assert_eq!(release("1.0").unwrap(), "1.0");
        assert!(release("").is_err());
        assert!(release("1.0\n").is_err());
        assert!(release("one two").is_err());
    }

    #[test]
    fn only_a_path_names_a_folder() {
        assert_eq!(as_folder("1.0").unwrap(), None);
        assert_eq!(as_folder("https://github.com/ada/doma").unwrap(), None);
        assert_eq!(as_folder("github:ada/doma").unwrap(), None);
        assert!(as_folder(".").unwrap().is_some());
        assert!(as_folder("/nowhere/at/all").is_err());
    }
}
