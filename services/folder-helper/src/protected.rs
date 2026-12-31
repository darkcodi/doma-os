//! What the guard protects, for whoever wants something out of a previous root (docs/PROTECTED_FILES.md).
//!
//! The guard protects places in the home folder. In the previous roots, everything is safe, because only root gets in
//! there. So only a click of the owner brings back what is protected, or erases it. This is about names and never about
//! what is there: in doubt, a click is needed.

use crate::path::{self, Rel};
use crate::people::Person;
use doma_guard::files::{Rules, Thing};
use rustix::fd::OwnedFd;
use serde::Deserialize;

/// Only the guard knows what in there was protected before somebody deleted it, so all of it counts.
const TRASH: &str = ".local/share/Trash";

/// More links in a row than the kernel follows.
const MOST_LINKS: usize = 40;

/// By default, what is protected without a word from the guard.
#[derive(Debug, Clone, Default)]
pub struct Protected {
    rules: Rules,
    /// Whole paths that are protected although they aren't on the list, such as where a link has led.
    elsewhere: Vec<String>,
}

/// The part of `doma_guard::files::State` that matters here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Said {
    rules: Rules,
    elsewhere: Vec<Elsewhere>,
}

#[derive(Deserialize)]
struct Elsewhere {
    path: String,
}

impl Protected {
    /// Reads the guard's answer. What can't be read says nothing, and then the usual things are protected.
    pub fn said(state: &str) -> Protected {
        let said: Said = serde_json::from_str(state).unwrap_or_else(|e| {
            tracing::warn!("The guard says something else than expected: {e}");
            Said::default()
        });
        Protected {
            rules: said.rules,
            elsewhere: said.elsewhere.into_iter().map(|one| one.path).collect(),
        }
    }

    /// Whether something at this path below the home folder is protected, or has something protected in it. `homes` are the home folders whose
    /// links count: the present one, and the one in the previous root.
    pub fn touches(&self, person: &Person, homes: &[&OwnedFd], path: &[u8]) -> bool {
        if !self.rules.on {
            return false;
        }
        let path = String::from_utf8_lossy(path);
        let is_near = |place: &str| below(&path, place).or(below(place, &path)).is_some();
        let home = format!("/{}/", person.home);
        let mut elsewhere = self.elsewhere.iter().filter_map(|p| p.strip_prefix(&home));
        if is_near(TRASH) || elsewhere.any(is_near) {
            return true;
        }
        self.places().iter().any(|place| {
            let real = homes
                .iter()
                .filter_map(|home| behind_links(home, person, place));
            std::iter::once(place.clone())
                .chain(real)
                .any(|real| match below(&path, &real) {
                    // Some names in there are open to everybody.
                    Some("") => true,
                    Some(rest) => self.rules.thing_of(&format!("~/{place}/{rest}")).is_some(),
                    None => below(&real, &path).is_some(),
                })
        })
    }

    /// Everything on the list that is in the home folder.
    fn places(&self) -> Vec<String> {
        let mut places = Vec::new();
        for thing in self.rules.protected() {
            match Thing::of(thing) {
                Some(usual) => places.extend(usual.places()),
                None => places.extend(thing.strip_prefix("~/").map(String::from)),
            }
        }
        places
    }
}

/// What is left of a path after this folder. Empty for the folder itself.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    match path.strip_prefix(folder)? {
        "" => Some(""),
        rest => rest.strip_prefix('/'),
    }
}

/// Where a path in a home folder really leads. What isn't there can't be a link. `None` if that is outside of the home folder.
fn behind_links(home: &OwnedFd, person: &Person, place: &str) -> Option<String> {
    let parts = |path: &[u8]| -> Vec<Rel> {
        let parts = path.split(|b| *b == b'/').rev();
        parts.filter(|p| !p.is_empty()).map(Rel::from).collect()
    };
    // The next part is the last one in here.
    let mut rest = parts(place.as_bytes());
    let mut real = Rel::new();
    let mut links = 0;
    while let Some(part) = rest.pop() {
        match &*part {
            b"." => continue,
            b".." if real.is_empty() => return None,
            b".." => {
                real = path::split(&real).0.to_vec();
                continue;
            }
            _ => {}
        }
        let at = path::join(&real, &part);
        let Ok(target) = rustix::fs::readlinkat(home, &*at, Vec::new()) else {
            real = at;
            continue;
        };
        links += 1;
        if links > MOST_LINKS {
            return None;
        }
        let mut target = target.as_bytes();
        if let Some(whole) = target.strip_prefix(b"/") {
            real.clear();
            target = whole
                .strip_prefix(person.home.as_bytes())
                .filter(|rest| rest.is_empty() || rest.starts_with(b"/"))?;
        }
        rest.extend(parts(target));
    }
    String::from_utf8(real).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn amber() -> Person {
        Person {
            name: "amber".into(),
            uid: 1000,
            gid: 100,
            home: "home/amber".into(),
        }
    }

    fn touched(protected: &Protected, homes: &[&OwnedFd], paths: &[&str]) -> Vec<bool> {
        let touches = |path: &&str| protected.touches(&amber(), homes, path.as_bytes());
        paths.iter().map(touches).collect()
    }

    #[test]
    fn what_is_in_a_protected_place_or_around_it() {
        let usual = Protected::default();
        for path in [
            ".ssh",
            ".ssh/id",
            ".ssh/work/config",
            ".config",
            ".config/gh/hosts.yml",
            ".mozilla",
            ".local",
            ".local/share/doma/rooms/firefox",
            ".local/share/Trash/files/ssh/id",
        ] {
            assert_eq!(touched(&usual, &[], &[path]), [true], "{path}");
        }
        for path in [
            ".ssh/config",
            ".sshx",
            ".config/ghost",
            ".config/app",
            "Documents",
            ".local/share/other",
        ] {
            assert_eq!(touched(&usual, &[], &[path]), [false], "{path}");
        }
        assert!(usual.touches(&amber(), &[], b".ssh/\xff"));
    }

    #[test]
    fn what_the_guard_says_counts() {
        let own = Protected::said(
            r#"{"on":true,"news":1,"rules":{"on":true,"things":{"ssh-keys":{"open":true},"~/Work/Taxes":{}}},
                "elsewhere":[{"thing":"github-token","path":"/home/amber/dotfiles/gh","in-trash":false},{"path":"/run/media/amber/USB/x"}]}"#,
        );
        let paths = [
            ".ssh",
            "Work",
            "Work/Taxes/2026",
            "Work/other",
            "dotfiles",
            "dotfiles/gh/x",
        ];
        assert_eq!(
            touched(&own, &[], &paths),
            [false, true, true, false, true, true]
        );
        let off = Protected::said(r#"{"rules":{"on":false}}"#);
        assert_eq!(
            touched(&off, &[], &[".ssh", ".local/share/Trash"]),
            [false, false]
        );
        for odd in ["", "[]", "{}", r#"{"rules":7}"#] {
            assert_eq!(touched(&Protected::said(odd), &[], &[".ssh"]), [true]);
        }
    }

    #[test]
    fn where_a_link_leads_counts_too() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir_all(at("dotfiles/config")).unwrap();
        symlink("dotfiles/./ssh/", at(".ssh")).unwrap();
        symlink("/home/amber/dotfiles/config", at(".config")).unwrap();
        symlink("../../secret/../token", at("dotfiles/config/gh")).unwrap();
        symlink("/etc", at(".mozilla")).unwrap();
        symlink("two", at("one")).unwrap();
        symlink("one", at("two")).unwrap();
        let home = disk::open_own(folder.path()).unwrap();
        let lead = |place| behind_links(&home, &amber(), place);
        // Nothing has to be there.
        assert_eq!(lead(".ssh").unwrap(), "dotfiles/ssh");
        assert_eq!(lead(".config/gh/hosts.yml").unwrap(), "token/hosts.yml");
        assert_eq!(lead("Documents/a").unwrap(), "Documents/a");
        assert_eq!((lead(".mozilla/firefox"), lead("one")), (None, None));
        let paths = [
            "dotfiles",
            "dotfiles/ssh/id",
            "dotfiles/ssh/config",
            "token",
            "secret",
        ];
        assert_eq!(
            touched(&Protected::default(), &[&home], &paths),
            [true, true, false, true, false]
        );
    }
}
