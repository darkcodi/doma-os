//! The owner's programs, by the folders of his `PATH`, and the folder with the links that stand for them in a room.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// They make somebody else of whoever starts them, and in a room, nobody can.
const NEVER: &[&str] = &[
    "sudo", "sudoedit", "su", "doas", "pkexec", "run0", "sg", "newgrp",
];
/// Doma's program for links has these names, too, and comes before what the app brings along.
pub const OPENERS: &[&str] = &["xdg-open", "gio", "gtk-launch"];
/// So many folders are kept, for rooms that still have an older one.
const KEPT: usize = 4;

/// Where a name leads: the program as it is started, in the store. A program with many names, such as `ls`, keeps the one that was
/// asked for.
pub fn find(path: &[PathBuf], name: &str) -> Option<PathBuf> {
    let is_name = !name.is_empty() && !name.contains(['/', '\0', '\n']) && !name.starts_with('.');
    if !is_name || NEVER.contains(&name) || name == "doma" || name.starts_with("doma-") {
        return None;
    }
    let mut found = None;
    for folder in path {
        let place = folder.join(name);
        let Ok(about) = place.metadata() else {
            continue;
        };
        if !about.is_file() || about.mode() & 0o111 == 0 {
            continue;
        }
        // `mount` and `passwd` are there twice on NixOS: as they are, and with rights that no room gives.
        if has_rights(&place, &about) {
            return None;
        }
        found = found.or(Some(place));
    }
    in_store(&found?)
}

/// It gets more rights than whoever starts it.
fn has_rights(program: &Path, about: &fs::Metadata) -> bool {
    let mut nothing = [0_u8; 0];
    about.mode() & 0o6000 != 0
        || rustix::fs::getxattr(program, "security.capability", &mut nothing).is_ok()
}

/// Follows links until they stay within one package.
fn in_store(program: &Path) -> Option<PathBuf> {
    let mut at = program.to_owned();
    for _ in 0..40 {
        let folder = at.parent()?.canonicalize().ok()?;
        at = folder.join(at.file_name()?);
        let here = crate::store::item(&at);
        let Ok(target) = fs::read_link(&at) else {
            return here.map(|_| at);
        };
        let next = folder.join(target);
        let next = next.parent()?.canonicalize().ok()?.join(next.file_name()?);
        if here.is_some() && crate::store::item(&next) == here {
            return Some(at);
        }
        at = next;
    }
    None
}

/// Every name in these folders that can be started from a room.
fn names(path: &[PathBuf]) -> BTreeSet<String> {
    let files = path.iter().filter_map(|folder| fs::read_dir(folder).ok());
    let names = files.flat_map(|files| files.flatten().map(|file| file.file_name()));
    let names: BTreeSet<String> = names.filter_map(|name| name.into_string().ok()).collect();
    let there = names.into_iter().filter(|name| find(path, name).is_some());
    there
        .filter(|name| !OPENERS.contains(&name.as_str()))
        .collect()
}

/// The folder with a link for each name in `last`, and one for each of [`OPENERS`] in `first`. They all lead to `program`, which is a path
/// in the room. Made once for each state of these folders, in `cache`.
pub fn links(path: &[PathBuf], cache: &Path, program: &Path) -> Result<PathBuf> {
    let folder = cache.join(state(path, program));
    if folder.is_dir() {
        return Ok(folder);
    }
    fs::create_dir_all(cache)
        .with_context(|| format!("The folder {} can't be made", cache.display()))?;
    // Two apps can start at once, so nobody sees half of it.
    let new = cache.join(format!(
        ".new-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let make = || -> io::Result<()> {
        let _ = fs::remove_dir_all(&new);
        for (part, names) in [
            ("last", names(path)),
            (
                "first",
                OPENERS.iter().map(|name| name.to_string()).collect(),
            ),
        ] {
            let part = new.join(part);
            fs::create_dir_all(&part)?;
            for name in names {
                symlink(program, part.join(name))?;
            }
        }
        match fs::rename(&new, &folder) {
            Err(_) if folder.is_dir() => fs::remove_dir_all(&new),
            result => result,
        }
    };
    make().context("The names of your programs can't be put into the room")?;
    tidy(cache, &folder);
    Ok(folder)
}

fn state(path: &[PathBuf], program: &Path) -> String {
    let mut state = Sha256::new();
    state.update(program.as_os_str().as_bytes());
    for folder in path {
        // What is in the store never changes.
        let real = folder.canonicalize().unwrap_or_default();
        let changed = real
            .metadata()
            .map(|about| (about.mtime(), about.mtime_nsec()));
        state.update(real.as_os_str().as_bytes());
        state.update(format!("{changed:?}\n"));
    }
    hex::encode(&state.finalize()[..16])
}

fn tidy(cache: &Path, folder: &Path) {
    let all = fs::read_dir(cache).into_iter().flatten().flatten();
    let mut all: Vec<(SystemTime, PathBuf)> = all
        .filter(|entry| !entry.file_name().as_bytes().starts_with(b"."))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(_, path)| path != folder)
        .collect();
    all.sort();
    for (_, old) in all.iter().rev().skip(KEPT - 1) {
        if let Err(e) = fs::remove_dir_all(old) {
            tracing::warn!("{} is left over: {e}", old.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// The folders of whoever runs the tests that lead to the store.
    fn path() -> Vec<PathBuf> {
        let path = std::env::var_os("PATH").unwrap();
        std::env::split_paths(&path).collect()
    }

    #[test]
    fn a_name_leads_to_its_package_and_keeps_its_name() {
        let ls = find(&path(), "ls").unwrap();
        assert!(
            ls.starts_with("/nix/store") && ls.ends_with("bin/ls"),
            "{ls:?}"
        );
        for never in [
            "sudo",
            "su",
            "doma",
            "doma-room",
            "",
            "../ls",
            ".",
            "no-such-program",
        ] {
            assert_eq!(find(&path(), never), None, "{never}");
        }
    }

    #[test]
    fn what_has_more_rights_is_left_out_everywhere() {
        let folder = tempfile::tempdir().unwrap();
        let bash = find(&path(), "bash").unwrap();
        let ping = folder.path().join("bash");
        fs::write(&ping, "x").unwrap();
        fs::set_permissions(&ping, PermissionsExt::from_mode(0o4755)).unwrap();
        let mut both = vec![bash.parent().unwrap().to_owned(), folder.path().to_owned()];
        assert_eq!(find(&both, "bash"), None);
        both.pop();
        assert_eq!(find(&both, "bash"), Some(bash));
    }

    #[test]
    fn the_links_are_made_once_for_each_state() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        let bash = find(&path(), "bash").unwrap();
        fs::create_dir(place("own")).unwrap();
        let own = [place("own"), bash.parent().unwrap().to_owned()];
        let program = Path::new("/run/doma-room/programs/doma-outside");
        let make = || links(&own, &place("cache"), program).unwrap();
        let first = make();
        assert_eq!(fs::read_link(first.join("last/bash")).unwrap(), program);
        assert_eq!(
            fs::read_link(first.join("first/xdg-open")).unwrap(),
            program
        );
        let made = first.metadata().unwrap().modified().unwrap();
        assert_eq!(make(), first);
        assert_eq!(first.metadata().unwrap().modified().unwrap(), made);
        symlink(find(&path(), "ls").unwrap(), place("own/ls")).unwrap();
        let second = make();
        assert_ne!(second, first);
        assert!(second.join("last/ls").is_symlink());
        // It isn't in the store, so it can't be brought.
        fs::write(place("own/script"), "x").unwrap();
        fs::set_permissions(place("own/script"), PermissionsExt::from_mode(0o755)).unwrap();
        assert!(!make().join("last/script").is_symlink());
        assert!(first.is_dir());
    }
}
