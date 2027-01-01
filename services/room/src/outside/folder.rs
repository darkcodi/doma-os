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

/// They can't work in a room. Many apps look whether one is there, and take another way if it isn't, so it is better not to have it:
/// `if command -v systemd-run; then exec systemd-run --user ...`.
const NEVER: &[&str] = &[
    // They make somebody else of whoever starts them.
    "sudo",
    "sudoedit",
    "su",
    "doas",
    "pkexec",
    "run0",
    "sg",
    "newgrp",
    // They talk to a service that no room has.
    "systemctl",
    "loginctl",
    "journalctl",
    "machinectl",
    "busctl",
    "hostnamectl",
    "timedatectl",
    "localectl",
    "coredumpctl",
    "networkctl",
    "resolvectl",
    "bootctl",
    "flatpak",
    "nix",
    "doma",
    // They would put a bus of their own in place of the one of the room, and on that one is no portal.
    "dbus-launch",
    "dbus-run-session",
];
/// The same for everything that begins like this.
const NEVER_LIKE: &[&str] = &["systemd-", "nix-", "nixos-", "doma-"];
/// Doma's program for links has these names, too, and comes before what the app brings along.
pub const OPENERS: &[&str] = &["xdg-open", "gio", "gtk-launch"];
/// The ID of the app that stands for every other one.
const OPENER: &str = "doma-open";
/// So many folders are kept, for rooms that still have an older one.
const KEPT: usize = 4;

/// Where a name leads: the program as it is started, in the store. A program with many names, such as `ls`, keeps the one that was
/// asked for.
pub fn find(path: &[PathBuf], name: &str) -> Option<PathBuf> {
    find_with(path, name, file_mode)
}

fn file_mode(file: &Path) -> Option<u32> {
    let about = file.metadata().ok()?;
    about.is_file().then(|| about.mode())
}

fn find_with(path: &[PathBuf], name: &str, mode: impl Fn(&Path) -> Option<u32>) -> Option<PathBuf> {
    let is_name = !name.is_empty() && !name.contains(['/', '\0', '\n']) && !name.starts_with('.');
    let never = NEVER.contains(&name) || NEVER_LIKE.iter().any(|like| name.starts_with(like));
    if !is_name || never {
        return None;
    }
    let mut found = None;
    for folder in path {
        let place = folder.join(name);
        let Some(mode) = mode(&place) else {
            continue;
        };
        if mode & 0o111 == 0 {
            continue;
        }
        // `mount` and `passwd` are there twice on NixOS: as they are, and with rights that no room gives.
        if has_rights(&place, mode) {
            return None;
        }
        found = found.or(Some(place));
    }
    in_store(&found?)
}

/// It gets more rights than whoever starts it.
fn has_rights(program: &Path, mode: u32) -> bool {
    let mut nothing = [0_u8; 0];
    mode & 0o6000 != 0 || rustix::fs::getxattr(program, "security.capability", &mut nothing).is_ok()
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

/// A folder with links only for [`OPENERS`], leading to `program`.
pub fn openers(folder: &Path, program: &Path) -> Result<()> {
    fs::create_dir_all(folder)
        .with_context(|| format!("The folder {} can't be made", folder.display()))?;
    for name in OPENERS {
        symlink(program, folder.join(name))
            .with_context(|| format!("The link for {name} can't be made"))?;
    }
    Ok(())
}

/// The folder with a link for each name in `last`, and one for each of [`OPENERS`] in `first`. They all lead to `program`, which is a path
/// in the room. `share` has an app that opens whatever one of the owner's apps opens, and `data` is where those are. Made once for each
/// state of all these folders, in `cache`.
pub fn links(path: &[PathBuf], data: &[PathBuf], cache: &Path, program: &Path) -> Result<PathBuf> {
    let folder = cache.join(state(path, data, program));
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
        opener(&new.join("share/applications"), data)?;
        match fs::rename(&new, &folder) {
            Err(_) if folder.is_dir() => fs::remove_dir_all(&new),
            result => result,
        }
    };
    make().context("The names of your programs can't be put into the room")?;
    tidy(cache, &folder);
    Ok(folder)
}

/// Libraries such as GIO look for an app and not for `xdg-open`. This one is `xdg-open`.
fn opener(folder: &Path, data: &[PathBuf]) -> io::Result<()> {
    let mut kinds = BTreeSet::from(
        [
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "x-scheme-handler/mailto",
            "inode/directory",
        ]
        .map(String::from),
    );
    let files = data
        .iter()
        .filter_map(|data| fs::read_dir(data.join("applications")).ok());
    for file in files.flat_map(|files| files.flatten()) {
        let text = fs::read_to_string(file.path()).unwrap_or_default();
        let line = text.lines().find_map(|line| line.strip_prefix("MimeType="));
        let own = line.into_iter().flat_map(|line| line.split(';'));
        let is_kind = |kind: &&str| kind.contains('/') && !kind.contains(['=', '[', ' ']);
        kinds.extend(own.map(str::trim).filter(is_kind).map(str::to_owned));
    }
    fs::create_dir_all(folder)?;
    let all = kinds
        .iter()
        .map(|kind| format!("{kind};"))
        .collect::<String>();
    let app = format!(
        "[Desktop Entry]\nType=Application\nName=Another app\nNoDisplay=true\nExec=xdg-open %u\nMimeType={all}\n"
    );
    fs::write(folder.join(format!("{OPENER}.desktop")), app)?;
    let lines = kinds
        .iter()
        .map(|kind| format!("{kind}={OPENER}.desktop;\n"));
    let lines = lines.collect::<String>();
    fs::write(
        folder.join("mimeapps.list"),
        format!("[Default Applications]\n{lines}"),
    )?;
    fs::write(
        folder.join("mimeinfo.cache"),
        format!("[MIME Cache]\n{lines}"),
    )
}

fn state(path: &[PathBuf], data: &[PathBuf], program: &Path) -> String {
    let mut state = Sha256::new();
    state.update(program.as_os_str().as_bytes());
    // Another version of Doma can leave out others.
    state.update(format!("{NEVER:?}{NEVER_LIKE:?}{OPENERS:?}"));
    let apps: Vec<PathBuf> = data.iter().map(|data| data.join("applications")).collect();
    for folder in path.iter().chain(&apps) {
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
    fn what_can_not_work_in_a_room_is_not_there() {
        let folder = tempfile::tempdir().unwrap();
        let ls = find(&path(), "ls").unwrap();
        let never = [
            "systemd-run",
            "systemd-inhibit",
            "systemctl",
            "busctl",
            "nix-shell",
            "nix",
            "flatpak",
            "dbus-launch",
            "doma-explorer",
        ];
        for name in never.iter().chain(&["ls", "nixfmt"]) {
            symlink(&ls, folder.path().join(name)).unwrap();
        }
        let there: Vec<String> = names(&[folder.path().to_owned()]).into_iter().collect();
        assert_eq!(there, ["ls", "nixfmt"]);
    }

    #[test]
    fn what_has_more_rights_is_left_out_everywhere() {
        let folder = tempfile::tempdir().unwrap();
        let bash = find(&path(), "bash").unwrap();
        let ping = folder.path().join("bash");
        fs::write(&ping, "x").unwrap();
        let mut both = vec![bash.parent().unwrap().to_owned(), folder.path().to_owned()];
        fs::set_permissions(&ping, PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(find(&both, "bash"), Some(bash.clone()));
        // Nix refuses to set the setuid bit. Give the lookup the same mode in that case.
        let found = match fs::set_permissions(&ping, PermissionsExt::from_mode(0o4755)) {
            Ok(()) => find(&both, "bash"),
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => find_with(&both, "bash", |file| {
                if file == ping {
                    Some(0o4755)
                } else {
                    file_mode(file)
                }
            }),
            Err(e) => panic!("{e}"),
        };
        assert_eq!(found, None);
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
        let make = || links(&own, &[place("data")], &place("cache"), program).unwrap();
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
        fs::create_dir_all(place("data/applications")).unwrap();
        let app = "[Desktop Entry]\nMimeType=x-scheme-handler/tg;image/png;\n";
        fs::write(place("data/applications/telegram.desktop"), app).unwrap();
        let list = fs::read_to_string(make().join("share/applications/mimeapps.list")).unwrap();
        assert!(
            list.contains("\nx-scheme-handler/tg=doma-open.desktop;\n"),
            "{list}"
        );
        // It isn't in the store, so it can't be brought.
        fs::write(place("own/script"), "x").unwrap();
        fs::set_permissions(place("own/script"), PermissionsExt::from_mode(0o755)).unwrap();
        assert!(!make().join("last/script").is_symlink());
        assert!(first.is_dir());
    }

    #[test]
    fn openers_only_makes_the_three_links() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("openers");
        let program = Path::new("/run/doma-room/programs/doma-outside");
        openers(&target, program).unwrap();
        let mut names: Vec<String> = fs::read_dir(&target)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                assert_eq!(fs::read_link(entry.path()).unwrap(), program);
                entry.file_name().into_string().unwrap()
            })
            .collect();
        names.sort();
        assert_eq!(names, ["gio", "gtk-launch", "xdg-open"]);
    }
}
