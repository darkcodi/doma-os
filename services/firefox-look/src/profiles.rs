//! Which profiles Firefox has.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The home folders that an isolated Firefox has for itself. Nobody has tried yet where the one from
/// Flathub has its profiles.
pub const ROOMS: [&str; 3] = [
    ".local/share/doma/rooms/firefox/home",
    ".local/share/doma/rooms/firefox-esr/home",
    ".local/share/doma/rooms/firefox-devedition/home",
];

/// The home folder of the room that this place is in.
pub fn room(place: &Path) -> Option<&Path> {
    let is_room = |at: &&Path| ROOMS.iter().any(|room| at.ends_with(room));
    place.ancestors().find(is_room)
}

/// The folders of all profiles in this place, and what is wrong with the list of them.
pub fn in_place(place: &Path) -> (BTreeSet<PathBuf>, Vec<String>) {
    let (mut profiles, mut problems) = (BTreeSet::new(), Vec::new());
    let list = place.join("profiles.ini");
    match read(&list) {
        Ok(text) => {
            for path in listed(&text) {
                match folder(place, path) {
                    Some(profile) => _ = profiles.insert(profile),
                    None => problems.push(format!(
                        "{} names {:?}, which is no place for a profile",
                        list.display(),
                        path.display()
                    )),
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => problems.push(format!("{} can't be read: {e}", list.display())),
    }
    // Those from "New profile" in Firefox's menu are in a database, and in the list only while they were the last to be used.
    for entry in fs::read_dir(place).into_iter().flatten().flatten() {
        if is_name_of_profile(entry.file_name().as_bytes())
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            profiles.insert(entry.path());
        }
    }
    // An app in a room writes this list itself, and its links, too. What it names out here belongs to the owner.
    if let Some(room) = room(place) {
        let room = room.canonicalize().ok();
        let is_inside = |profile: &PathBuf| {
            let real = profile.canonicalize().ok();
            real.zip(room.as_ref())
                .is_some_and(|(real, room)| real.starts_with(room))
        };
        profiles.retain(is_inside);
    }
    (profiles, problems)
}

fn read(list: &Path) -> io::Result<Vec<u8>> {
    // A pipe would never end.
    if !fs::metadata(list)?.is_file() {
        return Err(io::Error::other("it is no file"));
    }
    fs::read(list)
}

/// Every `Path=` of a section `[Profile0]`, `[Profile1]` and so on. Whatever else is in there, or broken, is passed over, as
/// Firefox does it.
fn listed(text: &[u8]) -> Vec<&Path> {
    let mut in_profile = false;
    let mut paths = Vec::new();
    for line in text.split(|byte| matches!(byte, b'\n' | b'\r')) {
        let line = line.trim_ascii();
        if let Some(section) = line.strip_prefix(b"[") {
            let number = section
                .strip_prefix(b"Profile")
                .and_then(|rest| rest.strip_suffix(b"]"));
            in_profile = number
                .is_some_and(|number| !number.is_empty() && number.iter().all(u8::is_ascii_digit));
        } else if in_profile && let Some(path) = line.strip_prefix(b"Path=") {
            paths.push(Path::new(OsStr::from_bytes(path)));
        }
    }
    paths
}

/// Firefox writes a whole path for a profile outside of its own folder (`IsRelative=0`). So one that leads out of there with
/// `..` isn't from Firefox.
fn folder(place: &Path, path: &Path) -> Option<PathBuf> {
    let mut inside = path.components();
    if path.is_absolute() {
        inside.next();
    }
    let is_plain = |part: Component| matches!(part, Component::Normal(_));
    let is_fine = inside.clone().next().is_some() && inside.all(is_plain);
    is_fine.then(|| place.join(path))
}

/// Such as `x1Yz34ab.default-release`: eight letters or digits by chance, and the name.
fn is_name_of_profile(name: &[u8]) -> bool {
    let is_letter = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    name.len() > 9 && name[8] == b'.' && name[..8].iter().all(is_letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_read_as_far_as_it_makes_sense() {
        let list = b"\xef\xbb\xbf[Install4F96D1932A9F858E]\nDefault=a.default\nPath=no\n\n[Profile0]\r\nName=default\r\n\
            IsRelative=1\r\nPath=a.default\r\n[General\nPath=no\n[ProfileX]\nPath=no\n\xff\xfe=\n[Profile12]\nPath=/data/b\nPath";
        assert_eq!(listed(list), [Path::new("a.default"), Path::new("/data/b")]);
    }

    #[test]
    fn an_isolated_firefox_names_nothing_outside() {
        let home = tempfile::tempdir().unwrap();
        let place = home.path().join(ROOMS[0]).join(".mozilla/firefox");
        for folder in ["abcdefgh.own", "ijklmnop.new"] {
            fs::create_dir_all(place.join(folder)).unwrap();
        }
        let secret = home.path().join("Secret");
        fs::create_dir(&secret).unwrap();
        std::os::unix::fs::symlink(&secret, place.join("link")).unwrap();
        let list = format!(
            "[Profile0]\nPath=abcdefgh.own\n[Profile1]\nPath={}\n[Profile2]\nPath=link\n",
            secret.display()
        );
        fs::write(place.join("profiles.ini"), list).unwrap();
        let found = in_place(&place).0;
        assert_eq!(
            found,
            ["abcdefgh.own", "ijklmnop.new"]
                .map(|name| place.join(name))
                .into()
        );
    }

    #[test]
    fn a_profile_is_in_the_folder_or_has_a_whole_path() {
        let folder = |path: &str| folder(Path::new("/f"), Path::new(path));
        assert_eq!(folder("a.default"), Some("/f/a.default".into()));
        assert_eq!(folder("Profiles/a"), Some("/f/Profiles/a".into()));
        assert_eq!(folder("/data/b"), Some("/data/b".into()));
        for path in ["", ".", "..", "../b", "a/../../b", "/", "/data/../b"] {
            assert_eq!(folder(path), None, "{path}");
        }
    }

    #[test]
    fn firefox_names_the_folder_of_a_profile_by_chance() {
        assert!(is_name_of_profile(b"x1Yz34ab.default-release"));
        for other in [
            "Crash Reports",
            "Profile Groups",
            "x1Yz34ab",
            "x1Yz34ab.",
            "a.default",
        ] {
            assert!(!is_name_of_profile(other.as_bytes()), "{other}");
        }
    }
}
