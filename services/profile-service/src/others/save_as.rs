//! **Save Profile As…**: a copy of somebody's profile in a folder of its own, with a note about where it came from.

use super::Here;
use super::copies::{Origin, lost_build};
use super::open::{chosen_build, chosen_setup, lock_in, unchanged};
use super::use_here::replace;
use crate::{Failure, Result};
use doma_profile::{Change, Computers, Profile};
use doma_snapshot::{Computer, Options, Snapshot, Source, resolve_with};
use std::collections::BTreeSet;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// Writes the profile of a snapshot into a new or empty folder. It appears there complete or not at all. Nothing is
/// committed, pushed or activated. Returns where it is.
///
/// `build` is the folder of the Doma build, if it is on this computer.
pub fn save_as(
    here: Here,
    snapshot: &Snapshot,
    build: Option<&str>,
    folder: &str,
) -> Result<PathBuf> {
    let into = wanted_folder(here, folder)?;
    let source = source_of(snapshot)?;
    let parent = into.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(parent).map_err(Failure::io(parent))?;
    let draft = tempfile::Builder::new()
        .prefix(".doma-")
        .permissions(PermissionsExt::from_mode(0o755))
        .tempdir_in(parent)
        .map_err(Failure::io(parent))?;

    match &source {
        From::Whole(root) => copy_folder(root, draft.path())?,
        From::Parts(root, parts) => copy_parts(root, parts, draft.path())?,
    }
    // Only now, so that nothing can change between the check and the copy.
    check_source(here, snapshot, build)?;
    name_build(snapshot, draft.path())?;
    Origin::of(here.places, snapshot).write(draft.path())?;

    // This replaces an empty folder, and nothing else.
    std::fs::rename(draft.path(), &into).map_err(|error| match error.kind() {
        std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotADirectory => taken(folder),
        _ => Failure::io(&into)(error),
    })?;
    let _ = draft.keep();
    Ok(into)
}

fn taken(folder: &str) -> Failure {
    Failure::refused(format!(
        "{folder} isn't empty. Choose a new folder, so that nothing in there gets mixed up."
    ))
}

fn wanted_folder(here: Here, folder: &str) -> Result<PathBuf> {
    let into = match folder.strip_prefix("~/") {
        Some(_) => here.places.at_home(folder.trim_end_matches('/')),
        None => PathBuf::from(folder),
    };
    let odd = into
        .components()
        .any(|part| part == std::path::Component::ParentDir);
    if !into.is_absolute() || odd || into == here.places.home {
        return Err(Failure::refused(format!(
            "\"{folder}\" can't be the folder for a copy. Name the whole path of a new one, such as ~/Projects/amber."
        )));
    }
    for own in [&here.places.profile, &here.places.state] {
        if into.starts_with(own) {
            return Err(Failure::refused(format!(
                "{} is Doma's own folder. Save the copy somewhere else, or use the profile on this machine.",
                own.display()
            )));
        }
    }
    match std::fs::read_dir(&into) {
        Ok(mut there) => match there.next() {
            None => Ok(into),
            Some(_) => Err(taken(folder)),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(into),
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => Err(taken(folder)),
        Err(error) => Err(Failure::io(&into)(error)),
    }
}

enum From {
    /// The folder holds a profile and nothing else.
    Whole(PathBuf),
    /// These files and folders belong to the profile. What is beside them is none of its business.
    Parts(PathBuf, BTreeSet<PathBuf>),
}

/// Where the author's own files are, with all their comments. For a file or folder of this computer, that is where it
/// was opened.
fn source_of(snapshot: &Snapshot) -> Result<From> {
    let gone = || {
        Failure::not_found(format!(
            "{} isn't there any more. Open it again to save a copy.",
            snapshot.source
        ))
    };
    let root = snapshot.profile_folder().ok_or_else(gone)?;
    match &snapshot.source {
        Source::File { .. } => {
            let parts = parts(&root, &snapshot.manifest()?.entry)?;
            Ok(From::Parts(root, parts))
        }
        _ => Ok(From::Whole(root)),
    }
}

/// A file or folder of this computer has to be what it was when it was opened, with the files that come along. A
/// download is in Doma's own store. `folder` is that of the Doma build, if it is on this computer.
fn check_source(here: Here, snapshot: &Snapshot, folder: Option<&str>) -> Result<()> {
    if !matches!(snapshot.source, Source::File { .. } | Source::Folder { .. }) {
        return Ok(());
    }
    let build = match snapshot.manifest()?.build {
        doma_snapshot::Build::Folder => {
            Some(folder.ok_or_else(|| lost_build(snapshot))?.to_owned())
        }
        _ => chosen_build(snapshot)?,
    };
    let versions = lock_in(&snapshot.folder)?;
    let options = Options {
        computer: snapshot
            .computer
            .as_deref()
            .map_or(Computer::Common, Computer::Named),
        build: build.as_deref(),
        versions: versions.as_deref(),
        ssh_key: here.ssh_key,
        along: Some(true),
        ..Options::default()
    };
    let now = resolve_with(&snapshot.source, &here.places.snapshots(), &options)?;
    unchanged(here.places, snapshot, &now)
}

pub(super) fn copy_parts(root: &Path, parts: &BTreeSet<PathBuf>, into: &Path) -> Result<()> {
    for part in parts {
        let from = root.join(part);
        if from.is_dir() {
            copy_folder(&from, &into.join(part))?;
        } else {
            copy_file(&from, &into.join(part))?;
        }
    }
    Ok(())
}

/// The files that a profile with this entry point consists of.
pub(super) fn parts(root: &Path, entry: &str) -> Result<BTreeSet<PathBuf>> {
    let profile = Profile::load(root, Some(entry))?;
    let mut parts = BTreeSet::new();
    let mut open = vec![PathBuf::from(entry)];
    while let Some(file) = open.pop() {
        if !parts.insert(file.clone()) {
            continue;
        }
        let path = root.join(&file);
        let text = std::fs::read_to_string(&path).map_err(Failure::io(&path))?;
        // The profile has just been read, so this can only fail if somebody writes to it right now.
        let table: toml::Table =
            toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| {
                Failure::new("changed", format!("{} is being changed.", path.display()))
            })?;
        let imports = table.get("imports").and_then(toml::Value::as_array);
        for import in imports
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_str)
        {
            let folder = file.parent().unwrap_or(Path::new(""));
            open.extend(plain(&folder.join(import)));
        }
    }
    let computers = profile.computers();
    for computer in computers.iter().map(|c| Some(c.as_str())).chain([None]) {
        parts.extend(profile.assets(computer).into_iter().map(PathBuf::from));
    }
    for more in ["flake.lock", "home", "hosts"] {
        if std::fs::symlink_metadata(root.join(more)).is_ok_and(|there| !there.is_symlink()) {
            parts.insert(more.into());
        }
    }
    Ok(parts)
}

/// `a/../b` as `b`. The loader has checked that nothing leaves the folder.
fn plain(path: &Path) -> Option<PathBuf> {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::Normal(name) => plain.push(name),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if plain.pop() => {}
            _ => return None,
        }
    }
    Some(plain)
}

/// Copies a folder without Git's own files. Links stay links, and nothing is followed.
pub(super) fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    let walk = walkdir::WalkDir::new(from)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !is_git(entry.file_name()));
    for entry in walk {
        let entry = entry.map_err(|error| Failure::failed(error.to_string()))?;
        let Ok(inside) = entry.path().strip_prefix(from) else {
            continue;
        };
        let to = to.join(inside);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&to).map_err(Failure::io(&to))?;
        } else {
            copy_file(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Git runs commands that are written in such a folder.
fn is_git(name: &std::ffi::OsStr) -> bool {
    name.eq_ignore_ascii_case(".git")
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder).map_err(Failure::io(folder))?;
    }
    let there = std::fs::symlink_metadata(from).map_err(Failure::io(from))?;
    if there.is_symlink() {
        let target = std::fs::read_link(from).map_err(Failure::io(from))?;
        return symlink(target, to).map_err(Failure::io(to));
    }
    if !there.is_file() {
        return Ok(());
    }
    let mode = if there.permissions().mode() & 0o100 == 0 {
        0o644
    } else {
        0o755
    };
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(to)
        .map_err(Failure::io(to))?;
    let source = super::place::open(from).map_err(Failure::io(from))?;
    super::place::copy(source, &file).map_err(Failure::io(to))
}

/// Writes down the Doma build it was opened with, if its author named another one.
fn name_build(snapshot: &Snapshot, copy: &Path) -> Result<()> {
    if matches!(
        snapshot.manifest()?.build,
        doma_snapshot::Build::Release { .. }
    ) {
        // Only this file says which code a release is.
        replace(
            &copy.join("flake.lock"),
            &snapshot.folder.join("flake.lock"),
        )?;
    }
    let build = chosen_setup(snapshot)?.build;
    if build == snapshot.setup.build {
        return Ok(());
    }
    let entry = snapshot.manifest()?.entry;
    let mut profile = Profile::load(copy, Some(&entry))?;
    profile.apply(&Change::Set {
        key: "build".into(),
        value: build.into(),
        computers: Computers::All,
    })?;
    profile.save()?;
    Ok(())
}
