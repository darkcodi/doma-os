//! `profiles.ini`: which profiles there are, which one opens, and [which one Doma takes](chosen). **Every program can write into this file,** so a path
//! in it is only a name to look for and never a place to go to. Whoever opens that folder follows no link, and looks whose it is.

use crate::Trouble;
use doma_firefox::Known;
use doma_firefox::look::{BookmarksNow, Chosen, Memory};
use serde::{Deserialize, Serialize};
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
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // For Firefox, the file ends there.
    let text = text.split('\0').next().unwrap_or_default();
    let mut sections: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut section = None;
    for line in text.split(['\n', '\r']) {
        let line = line.trim_start_matches([' ', '\t']);
        if let Some(head) = line.strip_prefix('[') {
            section = section_of(head);
        } else if let (Some(section), Some((key, value))) = (section, line.split_once('=')) {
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

/// The name behind a `[`. If there is something behind the `]`, Firefox leaves out everything up to the next one, but it doesn't miss the `]` itself.
/// **We may never find a profile that Firefox doesn't:** nobody would see it there, and Doma would take it.
fn section_of(head: &str) -> Option<&str> {
    let (name, behind) = head.split_once(']').unwrap_or((head, ""));
    let is_one = behind.chars().all(|c| matches!(c, ' ' | '\t'));
    is_one.then_some(name)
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

/// Which Firefox takes part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// For [`Memory::firefox`]. If it is another folder than the one in there, it is a first contact.
    pub takes_part: Chosen,
    /// Firefox opens this one by now, and somebody has things of their own in there. **Nothing goes from one to the other before the owner has agreed to
    /// it,** or the bookmarks for work would be at home, and those from home at work. After a yes, put it into [`Memory::firefox`], and then it takes
    /// part.
    pub opens: Option<Chosen>,
}

/// The Firefox that takes part. `None`: there is none, or it is somewhere else.
///
/// The one that has taken part before goes on as long as its folder is there. Three things are different:
///
/// - Whoever changes to another profile in Firefox's own menu goes on with the first one here, and nobody asks, because these profiles are apart on
///   purpose. They all have the same [`store`](Profile::store). Firefox writes it down only when somebody makes a second one, so it can be new, too:
///   then no entry names the old folder any more.
/// - A new one with nothing in it takes over, as after **Create New Profile** in a Firefox that is older than the profile. `is_fresh` says so for the
///   folder with this name, see [`is_fresh`].
/// - So does one that has taken part before. Everything in there went through the profile already.
///
/// `is_there`: whether a folder with this name is there.
pub fn chosen(
    profiles: &[Profile],
    memory: &Memory,
    is_there: impl FnOnce(&str) -> bool,
    is_fresh: impl FnOnce(&str) -> bool,
) -> Option<Choice> {
    let default = profiles.iter().find(|profile| profile.is_default)?;
    let now = Chosen {
        folder: default.folder.clone()?,
        store: default.store.clone(),
    };
    let only = |takes_part: Chosen| {
        Some(Choice {
            takes_part,
            opens: None,
        })
    };
    let before = memory.firefox.as_ref();
    let before = before.filter(|before| before.folder != now.folder);
    let Some(before) = before.filter(|before| is_there(&before.folder)) else {
        return only(now);
    };
    let is_named = |folder: &str| {
        let mut folders = profiles.iter().map(|profile| profile.folder.as_deref());
        folders.any(|one| one == Some(folder))
    };
    let is_in_menu = match &before.store {
        Some(store) => now.store.as_ref() == Some(store),
        None => now.store.is_some() && !is_named(&before.folder),
    };
    if is_in_menu {
        return only(Chosen {
            folder: before.folder.clone(),
            ..now
        });
    }
    let seen = memory.seen.get(&now.folder);
    let has_taken_part =
        seen.is_some_and(|seen| seen.settings.is_some() || seen.bookmarks.is_some());
    if has_taken_part || is_fresh(&now.folder) {
        return only(now);
    }
    Some(Choice {
        takes_part: before.clone(),
        opens: Some(now),
    })
}

/// Whether nobody has anything of their own in a Firefox. What can't be read could be anything, and one that was never open hasn't said it yet.
pub fn is_fresh(known: &Known, bookmarks: Option<&BookmarksNow>) -> bool {
    let has_none = |now: &BookmarksNow| !now.has_mobile && now.tree.without_usual().is_empty();
    known == &Known::default() && bookmarks.is_some_and(has_none)
}

/// For a new one. `folder` has eight letters and digits, and then `.default`: that is how `doma-firefox-look` knows it.
pub fn write(folder: &str) -> Vec<u8> {
    format!(
        "[Profile0]\nName=default\nIsRelative=1\nPath={folder}\nDefault=1\n\n[General]\nStartWithLastProfile=1\nVersion=2\n\n"
    )
    .into_bytes()
}

/// Whether the Firefox that had this profile open last is too new for this one. Then this one won't open it, and nobody knows what is in the files.
///
/// `last` is as in `compatibility.ini`, `162.0.2_20261218144139/20261218144139`, and `own` begins like that, too. Only the first number counts: 162.0
/// opens a profile of 162.9, but none of 163.0a1. A text that says no number is no newer one either, such as `Safe Mode`.
pub fn is_newer(last: &str, own: &str) -> bool {
    let number = |version: &str| {
        let end = version.find(|c: char| !c.is_ascii_digit());
        let digits = &version[..end.unwrap_or(version.len())];
        digits.parse::<u64>().unwrap_or(0)
    };
    number(last) > number(own)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::look::Seen;
    use doma_firefox::{Folder, Item, Key, Mark, Part, Settings, Unknown, Value};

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

    /// If we find a profile that Firefox doesn't, somebody could have Doma take another one without anybody seeing it. As Firefox 162.0.2 did.
    #[test]
    fn only_what_firefox_finds_counts() {
        let a = "[Profile0]\nName=a\nIsRelative=1\nPath=a.x\nDefault=1\n";
        let b = "Name=b\nIsRelative=1\nPath=b.x\nDefault=1\n";
        let opens = |text: &str| default_of(text).unwrap();
        for (head, expected) in [
            ("[Profile1]", "b.x"),
            ("[Profile1] \t", "b.x"),
            ("[Profile1", "b.x"),
            ("[Profile1]x", "a.x"),
            ("[Profile1] [", "a.x"),
            ("[Profile1]]", "a.x"),
            ("[ Profile1]", "a.x"),
            ("[]", "a.x"),
            ("\0\n[Profile1]", "a.x"),
            // Only a comment, so it is still about the first one.
            (";[Profile1]", "b.x"),
        ] {
            assert_eq!(opens(&format!("{a}{head}\n{b}")), expected, "{head:?}");
        }
        assert_eq!(opens(&format!("\u{feff}{a}")), "a.x");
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
            let choice = chosen(&profiles, &Memory::default(), |_| true, |_| true);
            assert_eq!(choice, None);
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

    /// Everything that the service keeps about it.
    fn after(before: &Chosen) -> Memory {
        let seen = Seen {
            settings: Some(Settings::new()),
            ..Seen::default()
        };
        Memory {
            firefox: Some(before.clone()),
            seen: [(before.folder.clone(), seen)].into(),
            ..Memory::default()
        }
    }

    fn only(takes_part: Chosen) -> Option<Choice> {
        Some(Choice {
            takes_part,
            opens: None,
        })
    }

    #[test]
    fn another_profile_of_the_menu_changes_nothing() {
        // Whoever makes a new one there wants it to be empty.
        let choose = |profiles: &[Profile], before: &Chosen| {
            chosen(profiles, &after(before), |_| true, |_| true)
        };
        let one = [profile("one.default", true, None)];
        let first = is("one.default", None);
        let new = chosen(&one, &Memory::default(), |_| true, |_| false);
        assert_eq!(new, only(first.clone()));
        assert_eq!(choose(&one, &first), only(first.clone()));
        // Somebody has made a second one in the menu, and is in it.
        let two = [profile("two.Profile 1", true, Some("d47ee7d2"))];
        let menu = is("one.default", Some("d47ee7d2"));
        assert_eq!(choose(&two, &first), only(menu.clone()));
        assert_eq!(choose(&two, &menu), only(menu.clone()));
        // The first one is gone for good.
        let followed = is("two.Profile 1", Some("d47ee7d2"));
        let gone = |folder: &str| folder != "one.default";
        assert_eq!(chosen(&two, &after(&menu), gone, |_| false), only(followed));
    }

    #[test]
    fn a_new_one_with_nothing_in_it_takes_over() {
        let before = [is("one.default", None), is("one.default", Some("d47ee7d2"))];
        // The window that says "Create New Profile" leaves the old one in the list.
        for store in [None, Some("1b2c3d4e")] {
            let profiles = [
                profile("one.default", false, None),
                profile("new.x", true, store),
            ];
            for before in &before {
                let choice = chosen(&profiles, &after(before), |_| true, |name| name == "new.x");
                assert_eq!(choice, only(is("new.x", store)), "{before:?}");
            }
        }
        let none = chosen(&[], &after(&before[0]), |_| true, |_| true);
        assert_eq!(none, None);
    }

    /// As with two that somebody has made in `about:profiles`. Every program can write `Default=1` there, too, and take the other one out of the list.
    #[test]
    fn two_that_somebody_uses_are_never_mixed() {
        let (home, work) = (is("home.default", None), is("work.x", None));
        let entry = |one: &Chosen, is_default| profile(&one.folder, is_default, None);
        let mut memory = after(&home);
        let at_home = [entry(&home, true), entry(&work, false)];
        let at_work = [entry(&home, false), entry(&work, true)];
        let only_work = [entry(&work, true)];
        let choose =
            |profiles: &[Profile], memory: &Memory| chosen(profiles, memory, |_| true, |_| false);
        for profiles in [&at_work[..], &only_work] {
            let choice = choose(profiles, &memory).unwrap();
            assert_eq!(
                (choice.takes_part, choice.opens),
                (home.clone(), Some(work.clone()))
            );
        }
        assert_eq!(choose(&at_home, &memory), only(home.clone()));
        // The owner has agreed to it. From then on, both have the same, and the way back needs no question.
        memory.firefox = Some(work.clone());
        assert_eq!(choose(&at_work, &memory), only(work.clone()));
        memory.seen.extend(after(&work).seen);
        assert_eq!(choose(&at_home, &memory), only(home));
    }

    #[test]
    fn only_one_that_can_be_read_has_nothing_in_it() {
        let nothing = Known::default();
        let mark = |url: &str| {
            Item::Mark(Mark {
                url: url.into(),
                ..Mark::default()
            })
        };
        let help = Item::Folder(Folder {
            items: vec![mark("https://support.mozilla.org/products/firefox")],
            ..Folder::default()
        });
        let mut now = BookmarksNow::default();
        now.tree.menu.push(help);
        assert!(is_fresh(&nothing, Some(&now)));
        assert!(!is_fresh(&nothing, None));
        let zoom = Known::of([(Key::Zoom, Value::Number(125))].into());
        assert!(!is_fresh(&zoom, Some(&now)));
        let unread = Known {
            unknown: Unknown {
                parts: [Part::Sites].into(),
                ..Unknown::default()
            },
            ..Known::default()
        };
        assert!(!is_fresh(&unread, Some(&now)));
        // Also if it would never get into the profile.
        now.tree.other.push(mark("https://me:secret@192.168.1.1/"));
        assert!(!is_fresh(&nothing, Some(&now)));
    }

    /// As Firefox 162.0.2 did with each of them.
    #[test]
    fn only_a_higher_first_number_is_too_new() {
        let own = "162.0.2_20261218144139/20261218144139";
        for opens in [
            own,
            "162.0.2_20270101000000/20270101000000",
            "162.0.10_20260101000000/20260101000000",
            "162.9.9_20270101000000/20270101000000",
            "99.0_20270101000000/20270101000000",
            "Safe Mode",
            "",
        ] {
            assert!(!is_newer(opens, own), "{opens}");
        }
        for refused in [
            "163.0a1_20260101000000/20260101000000",
            "163.0_1/1",
            "1000.0_1/1",
        ] {
            assert!(is_newer(refused, own), "{refused}");
        }
        assert!(is_newer("163.0", "162.0.2") && !is_newer("162.0", "163.0"));
    }
}
