//! The profile that the other desktop finds in `~/.config/doma`: the author's, frozen at the version you try.
//!
//! The folder it came from may hold anything, such as everything you ever downloaded. So this never copies a folder. It
//! copies the files the profile consists of, and if they aren't what was frozen, it writes the frozen settings.

use crate::error::{Error, Result, at};
use crate::folder::Folder;
use doma_profile::Profile;
use doma_snapshot::Snapshot;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

/// Where Doma looks for the profile.
pub(crate) const PLACE: &str = ".config/doma";
const ENTRY: &str = "doma.toml";
const LOCK: &str = "flake.lock";

pub(crate) fn write(snapshot: &Snapshot, home: &Folder) -> Result<()> {
    let place = Path::new(PLACE);
    let frozen = snapshot
        .manifest()
        .map_err(|error| Error::System(error.to_string()))?
        .files;
    let is_frozen = |path: &Path| path.to_str().is_some_and(|path| frozen.contains_key(path));
    let (source, files) = match as_written(snapshot) {
        Some(written) => written,
        None => {
            let odd =
                |what: String| Error::System(format!("its settings can't be written: {what}"));
            let text = toml::to_string_pretty(&snapshot.setup).map_err(|e| odd(e.to_string()))?;
            let mut entry = tempfile::tempfile().map_err(at(ENTRY))?;
            entry.write_all(text.as_bytes()).map_err(at(ENTRY))?;
            std::io::Seek::rewind(&mut entry).map_err(at(ENTRY))?;
            home.copy(&place.join(ENTRY), &entry).map_err(at(ENTRY))?;
            let assets = frozen
                .keys()
                .map(PathBuf::from)
                .filter(|path| path.starts_with("assets"))
                .collect();
            (snapshot.folder.clone(), assets)
        }
    };
    // The author's own is for the build that the profile names. Somebody may have chosen another one.
    let lock = snapshot.folder.join(LOCK);
    if lock.is_file() {
        let lock = std::fs::File::open(&lock).map_err(at(&lock))?;
        home.copy(&place.join(LOCK), &lock).map_err(at(LOCK))?;
    }
    let written = Folder::open(&source).map_err(at(&source))?;
    let kept = Folder::open(&snapshot.folder).map_err(at(&snapshot.folder))?;
    for path in files {
        // The settings are the same, so a picture has the same path in both. Its author may have replaced it since.
        let from = if is_frozen(&path) { &kept } else { &written };
        let file = from.file(&path).map_err(at(source.join(&path)))?;
        home.copy(&place.join(&path), &file).map_err(at(&path))?;
    }
    Ok(())
}

/// The files as their author wrote them, with every comment, if they still say what was frozen.
///
/// Only for a profile with a single computer. With several, the frozen settings are those of the one you try, and the
/// others are nobody's business.
fn as_written(snapshot: &Snapshot) -> Option<(PathBuf, BTreeSet<PathBuf>)> {
    let folder = snapshot.profile_folder()?;
    let profile = Profile::load(&folder, None).ok()?;
    if !profile.computers().is_empty() || profile.setup(None).ok()? != snapshot.setup {
        return None;
    }
    let mut files: BTreeSet<PathBuf> = profile.assets(None).into_iter().map(Into::into).collect();
    let mut todo = vec![PathBuf::from(ENTRY)];
    while let Some(path) = todo.pop() {
        let text = std::fs::read_to_string(folder.join(&path)).ok()?;
        let table: toml::Table = text.parse().ok()?;
        let beside = path.parent().unwrap_or(Path::new("")).to_owned();
        if !files.insert(path) {
            continue;
        }
        let imports = table.get("imports").and_then(toml::Value::as_array);
        for import in imports.into_iter().flatten() {
            todo.push(inside(&beside.join(import.as_str()?))?);
        }
    }
    // Something was edited while we read it, or is reached through a link. The frozen settings are right in any case.
    let root = Folder::open(&folder).ok()?;
    let fine = files.iter().all(|path| root.file(path).is_ok());
    fine.then_some((folder, files))
}

/// `a/./b/../c` as `a/c`. `None` if it climbs out.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => result.push(name),
            Component::CurDir => {}
            Component::ParentDir if result.pop() => {}
            _ => return None,
        }
    }
    Some(result)
}
