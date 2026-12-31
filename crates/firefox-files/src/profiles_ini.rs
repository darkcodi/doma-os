//! `profiles.ini`: which profiles there are, which one opens, and [which one Doma takes](chosen). **Every program can write into this file,** so a path
//! in it is only a name to look for and never a place to go to. Whoever opens that folder follows no link, and looks whose it is.

use crate::Trouble;
use doma_firefox::look::Chosen;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Profile {
    /// The name of the folder, right beside the file. `None`: it is somewhere else, and takes no part.
    pub folder: Option<String>,
    /// The one that Firefox opens if nobody says anything.
    pub is_default: bool,
    /// The same for all profiles of Firefox's own menu. The file has one entry for all of them, with the folder of the one that was in front last.
    pub store: Option<String>,
}

/// The profiles as Firefox finds them: `[Profile0]`, `[Profile1]` and so on, up to the first number that isn't there.
pub fn read(file: &[u8]) -> Result<Vec<Profile>, Trouble> {
    let text = std::str::from_utf8(file).map_err(|_| Trouble::Damaged)?;
    let mut sections: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut section = "";
    for line in text.split(['\n', '\r']) {
        let line = line.trim_start_matches([' ', '\t']);
        if let Some(name) = line.strip_prefix('[') {
            section = name.split(']').next().unwrap_or_default();
        } else if let Some((key, value)) = line.split_once('=') {
            sections.entry(section).or_default().insert(key, value);
        }
    }
    let mut profiles = Vec::new();
    let mut default = None;
    // The Developer Edition has one with a name of its own, and doesn't open it as the default.
    let mut others = Vec::new();
    for number in 0.. {
        let name = format!("Profile{number}");
        let Some(section) = sections.get(name.as_str()) else {
            break;
        };
        let get = |key| section.get(key).copied();
        let Some(relative) = get("IsRelative") else {
            break;
        };
        let (Some(name), Some(path)) = (get("Name"), get("Path")) else {
            continue;
        };
        if get("Default") == Some("1") {
            default = Some(profiles.len());
        }
        if name != "dev-edition-default" {
            others.push(profiles.len());
        }
        profiles.push(Profile {
            folder: (relative == "1" && is_folder(path)).then(|| path.into()),
            is_default: false,
            store: get("StoreID").filter(|id| !id.is_empty()).map(Into::into),
        });
    }
    if let (None, [only]) = (default, others.as_slice()) {
        default = Some(*only);
    }
    if let Some(default) = default {
        profiles[default].is_default = true;
    }
    Ok(profiles)
}

/// Whether this can be the folder of a profile right beside `profiles.ini`. Doma's own memory is in there, and so are files that every program may
/// write, which begin like the two lists.
fn is_folder(name: &str) -> bool {
    let is_one = (1..=255).contains(&name.len())
        && !name.contains(['/', '\0'])
        && !name.starts_with("profiles.ini")
        && !name.starts_with("installs.ini");
    is_one && ![".", "..", "doma", "Profile Groups"].contains(&name)
}

/// The Firefox that takes part. `None`: there is none, or it is somewhere else. If it is another folder than `before`, it is a first contact.
///
/// Whoever changes to another profile in Firefox's own menu goes on with the first one here, because these profiles are apart on purpose. They all have
/// the same [`store`](Profile::store). Firefox writes it down only when somebody makes a second one, so it can be new, too: then the old folder is still
/// there, but no entry names it any more.
///
/// `is_there`: whether a folder with this name is there.
pub fn chosen(
    profiles: &[Profile],
    before: Option<&Chosen>,
    is_there: impl Fn(&str) -> bool,
) -> Option<Chosen> {
    let default = profiles.iter().find(|profile| profile.is_default)?;
    let now = Chosen {
        folder: default.folder.clone()?,
        store: default.store.clone(),
    };
    let is_same = |before: &&Chosen| {
        let is_named = |folder: &str| {
            let mut folders = profiles.iter().map(|profile| profile.folder.as_deref());
            folders.any(|one| one == Some(folder))
        };
        let is_in_menu = match &before.store {
            Some(store) => now.store.as_ref() == Some(store),
            None => now.store.is_some() && !is_named(&before.folder),
        };
        is_in_menu && is_there(&before.folder)
    };
    match before.filter(is_same) {
        Some(before) => Some(Chosen {
            folder: before.folder.clone(),
            ..now
        }),
        None => Some(now),
    }
}

/// For a new one. `folder` has eight letters and digits, and then `.default`: that is how `doma-firefox-look` knows it.
pub fn write(folder: &str) -> Vec<u8> {
    format!(
        "[Profile0]\nName=default\nIsRelative=1\nPath={folder}\nDefault=1\n\n[General]\nStartWithLastProfile=1\nVersion=2\n\n"
    )
    .into_bytes()
}

/// Whether the Firefox that had this profile open last is newer than this one. Then this one won't open it, and nobody knows what is in the files.
///
/// Both are as in `compatibility.ini`: `162.0.2_20261218144139/20261218144139`. Without the builds, only the versions count.
pub fn is_newer(last: &str, own: &str) -> bool {
    let (last, last_builds) = last.split_once('_').unwrap_or((last, ""));
    let (own, own_builds) = own.split_once('_').unwrap_or((own, ""));
    // A build is a date with a time, so each has as many digits as the other.
    let builds = match own_builds {
        "" => Ordering::Equal,
        own_builds => last_builds.cmp(own_builds),
    };
    let (last, own) = (version(last), version(own));
    // `162.0` and `162.0.0` are the same.
    let part = |version: &[Part], at: usize| {
        let nothing = || (0, true, String::new(), 0);
        version.get(at).cloned().unwrap_or_else(nothing)
    };
    (0..last.len().max(own.len()))
        .map(|at| part(&last, at).cmp(&part(&own, at)))
        .fold(Ordering::Equal, Ordering::then)
        .then(builds)
        .is_gt()
}

/// A number, whether nothing follows, letters, and another number.
type Part = (u64, bool, String, u64);

/// A version as something that can be compared: `163.0b1` comes before `163.0`.
fn version(text: &str) -> Vec<Part> {
    fn split(text: &str, are_digits: bool) -> (&str, &str) {
        let end = text.find(|c: char| c.is_ascii_digit() != are_digits);
        text.split_at(end.unwrap_or(text.len()))
    }
    let number = |digits: &str| digits.parse().unwrap_or(0);
    let part = |part| {
        let (first, rest) = split(part, true);
        let (letters, more) = split(rest, false);
        let second = split(more, true).0;
        (
            number(first),
            rest.is_empty(),
            letters.into(),
            number(second),
        )
    };
    text.split('.').map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: &str = "[General]\nStartWithLastProfile=1\nVersion=2\n\n[Profile0]\nName=default\nIsRelative=1\n\
                         Path=aiSwKy0A.Profile 1\nDefault=1\nStoreID=d47ee7d2\nShowSelector=1\n";

    fn profile(folder: &str, is_default: bool, store: Option<&str>) -> Profile {
        Profile {
            folder: Some(folder.into()),
            is_default,
            store: store.map(Into::into),
        }
    }

    #[test]
    fn what_doma_writes_is_what_it_reads() {
        let profiles = read(&write("d0ma5ett.default")).unwrap();
        assert_eq!(profiles, [profile("d0ma5ett.default", true, None)]);
        let profiles = read(GROUP.as_bytes()).unwrap();
        let group = profile("aiSwKy0A.Profile 1", true, Some("d47ee7d2"));
        assert_eq!(profiles, [group]);
    }

    /// The folder of the default one, in a list of names with something more.
    fn default(entries: &[(&str, &str)]) -> Option<String> {
        let entry = |(at, (name, more)): (usize, &(&str, &str))| {
            format!("[Profile{at}]\r\nName={name}\r\nIsRelative=1\r\nPath={name}.x\r\n{more}\r\n")
        };
        let text: String = entries.iter().enumerate().map(entry).collect();
        default_of(&text)
    }

    fn default_of(text: &str) -> Option<String> {
        let profiles = read(text.as_bytes()).unwrap();
        let mut all = profiles.into_iter().filter(|one| one.is_default);
        let default = all.next().and_then(|one| one.folder);
        assert_eq!(all.next(), None);
        default
    }

    #[test]
    fn the_same_one_is_the_default_as_for_firefox() {
        let b = Some(String::from("b.x"));
        assert_eq!(default(&[("a", ""), ("b", "Default=1")]), b);
        assert_eq!(default(&[("a", "Default=1"), ("b", "Default=1")]), b);
        assert_eq!(default(&[("dev-edition-default", ""), ("b", "")]), b);
        assert_eq!(default(&[("b", "")]), b);
        // Firefox asks.
        assert_eq!(default(&[("a", ""), ("b", "Default=0")]), None);
        // It never looks behind a number that is missing.
        let gap = "[Profile0]\nName=b\nIsRelative=1\nPath=b.x\n\
                   [Profile2]\nName=c\nIsRelative=1\nPath=c.x\nDefault=1\n";
        assert_eq!(default_of(gap), b);
        assert_eq!(read(b""), Ok(vec![]));
        assert_eq!(read(b"\xff"), Err(Trouble::Damaged));
    }

    #[test]
    fn a_path_is_only_a_name() {
        let long = "x".repeat(256);
        for path in [
            "../other.default",
            "/etc",
            "a/b",
            ".",
            "..",
            "",
            "doma",
            "profiles.ini.d",
            "installs.ini",
            "Profile Groups",
            &long,
        ] {
            let text = format!("[Profile0]\nName=a\nIsRelative=1\nPath={path}\nDefault=1\n");
            let profiles = read(text.as_bytes()).unwrap();
            assert_eq!((profiles.len(), &profiles[0].folder), (1, &None), "{path}");
            assert_eq!(chosen(&profiles, None, |_| true), None);
        }
        let far = "[Profile0]\nName=a\nIsRelative=0\nPath=home\nDefault=1\n";
        assert_eq!(read(far.as_bytes()).unwrap()[0].folder, None);
    }

    fn is(folder: &str, store: Option<&str>) -> Chosen {
        Chosen {
            folder: folder.into(),
            store: store.map(Into::into),
        }
    }

    #[test]
    fn another_profile_of_the_menu_changes_nothing() {
        let there = |_: &str| true;
        let one = [profile("one.default", true, None)];
        let first = chosen(&one, None, there).unwrap();
        assert_eq!(first, is("one.default", None));
        assert_eq!(chosen(&one, Some(&first), there), Some(first.clone()));
        // Somebody has made a second one in the menu, and is in it.
        let two = [profile("two.Profile 1", true, Some("d47ee7d2"))];
        let menu = chosen(&two, Some(&first), there).unwrap();
        assert_eq!(menu, is("one.default", Some("d47ee7d2")));
        assert_eq!(chosen(&two, Some(&menu), there), Some(menu.clone()));
        // The first one is gone for good.
        let gone = |folder: &str| folder != "one.default";
        let followed = is("two.Profile 1", Some("d47ee7d2"));
        assert_eq!(chosen(&two, Some(&menu), gone), Some(followed));
    }

    #[test]
    fn another_default_is_followed() {
        let there = |_: &str| true;
        let before = [is("one.default", None), is("one.default", Some("d47ee7d2"))];
        // The window that says "Create New Profile" leaves the old one in the list.
        for store in [None, Some("1b2c3d4e")] {
            let profiles = [
                profile("one.default", false, None),
                profile("new.x", true, store),
            ];
            for before in &before {
                let now = chosen(&profiles, Some(before), there);
                assert_eq!(now, Some(is("new.x", store)), "{before:?}");
            }
        }
        assert_eq!(chosen(&[], Some(&before[0]), there), None);
    }

    #[test]
    fn an_older_firefox_is_known_by_its_version() {
        let own = "162.0.2_20261218144139/20261218144139";
        for older in [
            own,
            "162.0.2_20261201000000/20261201000000",
            "162.0b9_20270101000000/20270101000000",
            "99.0_20270101000000/20270101000000",
            "162.0.2",
            "Safe Mode",
            "",
        ] {
            assert!(!is_newer(older, own), "{older}");
        }
        for newer in [
            "162.0.2_20261219000000/20261219000000",
            "162.0.10_20260101000000/20260101000000",
            "163.0b1_20260101000000/20260101000000",
            "163.0_1/1",
        ] {
            assert!(is_newer(newer, own), "{newer}");
        }
        assert!(is_newer("163.0", "163.0b1") && !is_newer("163.0b1", "163.0"));
        assert!(is_newer("163.0b10", "163.0b9") && !is_newer("162.0", "162"));
        // Somebody who has no build to say.
        assert!(!is_newer(
            "162.0.2_20261219000000/20261219000000",
            "162.0.2"
        ));
    }
}
