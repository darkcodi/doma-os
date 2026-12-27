//! What the versions are called in History, for the menu before the start (`crates/boot-menu`).
//!
//! The names come from the owner's repository, which this program can't read, so the profile service says them. Four files
//! in the helper's folder:
//!
//! - `names.json` has the name of each version that has one.
//! - `offers.json` has the commits that the menu offers. Many of them can share a system, and each has settings and apps of
//!   its own.
//! - `versions` is the list for the menu. `nix/boot-menu/install.sh` copies it to the partition that the computer starts
//!   from. First comes a line for each version of the system, with its number, when it was made, and its name. Then comes the
//!   number that a start without a choice leads to, and a line for each commit whose system is on the disk: its number, the
//!   version that has its system, when it was made, and its name.
//! - `versions-changed` is empty. It is there from a new list until `install.sh` begins to read it.
//!
//! ```text
//! version 12 2026-12-26 14:05 Remote sign-in
//! version 11 2026-12-26 10:15
//! here 57
//! commit 57 12 2026-12-27 09:30 Add Blender
//! commit 56 12 2026-12-26 14:05 Remote sign-in
//! ```
//!
//! **That partition isn't encrypted.** The owner decided on 27 December 2026 that the names may be there, and nothing else
//! that is private (docs/SECURITY.md, "What anybody can read").

use crate::change::{write_text, write_whole};
use crate::error::{Error, Result};
use crate::generations::{self, Generation};
use crate::journal::Journal;
use crate::machine::text;
use crate::places::Places;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::File;
use std::path::{Path, PathBuf};

/// More letters than the menu ever has room for.
const LONGEST: usize = 100;
/// More commits than anybody looks through before a start.
const MOST: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Names(BTreeMap<u64, Named>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Named {
    /// Numbers are given again once the newest generations are gone. Then it is another system.
    system: PathBuf,
    name: String,
}

/// The commits that can be started, as the profile service has listed them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Offers {
    /// The number that a start without a choice leads to.
    here: u32,
    /// In the order of the timeline, the newest first.
    versions: Vec<Offer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Offer {
    number: u32,
    made: Timestamp,
    /// Only for comparing it with the systems that are there. Nothing here opens it. Without one, the version counts that starts
    /// by default.
    system: Option<PathBuf>,
    name: String,
}

impl Offers {
    /// Everything in here is what a caller says: number, seconds since 1970, system and name of each.
    pub fn new(places: &Places, here: u32, versions: Vec<(u32, i64, String, String)>) -> Offers {
        let mut offers: Vec<Offer> = Vec::new();
        for (number, made, system, name) in versions.into_iter().take(MOST) {
            // That is the computer as it was left, with something that isn't a commit yet. On a visit, 0 isn't where the computer
            // is but where **Return** leads.
            let as_left = number == 0 && here == 0;
            let system = match as_left {
                true => None,
                false => places.in_store(Path::new(&system)).ok(),
            };
            let made = Timestamp::from_second(made).ok();
            let Some(made) = made.filter(|_| as_left || system.is_some()) else {
                tracing::warn!("Number {number} for the menu isn't one.");
                continue;
            };
            if offers.iter().all(|offer| offer.number != number) {
                let name = one_line(&name);
                offers.push(Offer {
                    number,
                    made,
                    system,
                    name,
                });
            }
        }
        Offers {
            here,
            versions: offers,
        }
    }

    /// Without the file, or with a damaged one, the menu has the versions of the system.
    pub fn read(places: &Places) -> Offers {
        let offers = text(&place(places)).map(|text| serde_json::from_str(&text));
        offers.and_then(|offers| offers.ok()).unwrap_or_default()
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        if *self == Offers::read(places) {
            return Ok(());
        }
        write_whole(&place(places), self)
    }

    /// The system that this number stands for. Nothing if that is whatever starts by default.
    pub fn system(&self, number: u32) -> Option<&Path> {
        let offer = self.versions.iter().find(|offer| offer.number == number)?;
        offer.system.as_deref()
    }

    /// The lines for the menu. Which version has the system of a commit can change with every switch, so it is only looked up
    /// here.
    fn list(
        &self,
        places: &Places,
        all: &[Generation],
        journal: &Journal,
        zone: &TimeZone,
    ) -> String {
        let mut list = String::new();
        if !self.versions.is_empty() {
            _ = writeln!(list, "here {}", self.here);
        }
        for offer in &self.versions {
            let version = match &offer.system {
                Some(system) => generations::with(all, journal, system),
                None => generations::default(places)
                    .filter(|default| all.iter().any(|one| one.number == *default)),
            };
            if let Some(version) = version {
                let begin = format!("commit {} {version}", offer.number);
                line(&mut list, &begin, offer.made, zone, &offer.name);
            }
        }
        list
    }
}

fn place(places: &Places) -> PathBuf {
    places.state.join("offers.json")
}

/// Says that the menu doesn't have the list yet. systemd looks for this file whenever `install.sh` has ended
/// (`nix/modules/boot-menu.nix`). It wouldn't see that the list itself has changed in the meantime.
pub fn changed(places: &Places) -> PathBuf {
    places.state.join("versions-changed")
}

/// One line for the menu: what it is about, the day and the time, and a name.
fn line(list: &mut String, begin: &str, made: Timestamp, zone: &TimeZone, name: &str) {
    let made = made
        .to_zoned_datetime(zone.clone())
        .strftime("%Y-%m-%d %H:%M");
    let line = format!("{begin} {made} {name}");
    _ = writeln!(list, "{}", line.trim_end());
}

impl Names {
    /// Without the file, or with a damaged one, no version has a name.
    pub fn read(places: &Places) -> Names {
        let place = places.state.join("names.json");
        let names = text(&place).map(|text| serde_json::from_str(&text));
        names.and_then(|names| names.ok()).unwrap_or_default()
    }

    /// Notes names that somebody has said. A number that isn't on the disk is passed over, and the other versions keep
    /// theirs.
    pub fn say(&mut self, all: &[Generation], names: &[(u64, String)]) {
        for (number, name) in names {
            let Some(one) = all.iter().find(|one| one.number == *number) else {
                continue;
            };
            let named = Named {
                system: one.system.clone(),
                name: one_line(name),
            };
            self.0.insert(*number, named);
        }
    }

    /// Writes the names and the list for the menu, if there is anything new. A name goes away together with its version.
    pub fn write(mut self, places: &Places, all: &[Generation]) -> Result<()> {
        self.0.retain(|number, named| {
            all.iter()
                .any(|one| one.number == *number && one.system == named.system)
        });
        if self != Names::read(places) {
            write_whole(&places.state.join("names.json"), &self)?;
        }
        let zone = TimeZone::system();
        // An older `install.sh` only looks for the lines of the versions, and at no more than the beginning of the file.
        let mut list = self.list(all, &zone);
        list += &Offers::read(places).list(places, all, &Journal::read(places), &zone);
        let place = places.state.join("versions");
        if text(&place).is_some_and(|there| there == list) {
            return Ok(());
        }
        write_text(&place, &list)?;
        // Only now, because whoever takes it away reads the list after that.
        let changed = changed(places);
        File::create(&changed).map_err(|error| Error::io(&changed, error))?;
        Ok(())
    }

    /// The newest first.
    fn list(&self, all: &[Generation], zone: &TimeZone) -> String {
        let mut list = String::new();
        for one in all.iter().rev() {
            let name = self.0.get(&one.number).map_or("", |named| &named.name);
            line(
                &mut list,
                &format!("version {}", one.number),
                one.made,
                zone,
                name,
            );
        }
        list
    }
}

/// A text as a single line that can't do anything but be read. A line break in a name would otherwise add lines of its own
/// to a file that is read before the start.
fn one_line(text: &str) -> String {
    let seen = |letter: &char| {
        !matches!(letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let plain = |letter: char| match letter.is_control() {
        true => ' ',
        false => letter,
    };
    // Whoever sends a name of many megabytes doesn't get to have all of it looked at.
    let text: String = text.chars().take(4096).filter(seen).map(plain).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(LONGEST).collect();
    line.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::tests::inside;
    use jiff::Timestamp;

    fn versions(numbers: &[(u64, &str)]) -> Vec<Generation> {
        let made = |number: u64| Timestamp::from_second(1_798_000_000 + number as i64 * 3600);
        numbers
            .iter()
            .map(|(number, system)| Generation {
                number: *number,
                system: system.into(),
                made: made(*number).unwrap(),
            })
            .collect()
    }

    #[test]
    fn the_list_has_a_line_for_each_version() {
        let all = versions(&[(3, "a"), (12, "b")]);
        let mut names = Names::default();
        names.say(
            &all,
            &[(12, "Remote sign-in".into()), (13, "Not here".into())],
        );
        assert_eq!(
            names.list(&all, &TimeZone::UTC),
            "version 12 2026-12-23 16:26 Remote sign-in\nversion 3 2026-12-23 07:26\n"
        );
        let ahead = TimeZone::fixed(jiff::tz::offset(2));
        assert!(
            names
                .list(&all, &ahead)
                .starts_with("version 12 2026-12-23 18:26 ")
        );
    }

    #[test]
    fn a_name_is_only_ever_a_name() {
        let all = versions(&[(1, "a")]);
        let of = |name: &str| {
            let mut names = Names::default();
            names.say(&all, &[(1, name.into())]);
            names.list(&all, &TimeZone::UTC)
        };
        let begin = "version 1 2026-12-23 05:26";
        assert_eq!(
            of("Add Blender\nversion 9 2026-01-01 00:00 Mine\r\nscale 300\u{0}\u{1b}[2J"),
            format!("{begin} Add Blender version 9 2026-01-01 00:00 Mine scale 300 [2J\n")
        );
        assert_eq!(
            of("\u{202e}gpj.exe\u{2069}\u{200b}\u{feff}"),
            format!("{begin} gpj.exe\n")
        );
        assert_eq!(of(" \u{2028}\u{85}\t\u{200f} "), format!("{begin}\n"));
        let long = of(&"ä".repeat(3_000_000));
        assert_eq!(long.matches('ä').count(), LONGEST);
        assert_eq!(long.lines().count(), 1);
    }

    #[test]
    fn a_list_that_cant_be_read_offers_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let places = inside(folder.path());
        std::fs::create_dir(&places.state).unwrap();
        let system = format!("{}/{}-a", places.store.display(), "1".repeat(32));
        let offers = Offers::new(
            &places,
            0,
            vec![
                (0, 0, "whatever".into(), "x".into()),
                (3, 0, system, "y".into()),
            ],
        );
        offers.write(&places).unwrap();
        assert_eq!(Offers::read(&places), offers);
        // What starts by default has no system of its own here.
        assert!(
            offers.system(0).is_none() && offers.system(3).is_some() && offers.system(4).is_none()
        );
        for broken in ["", "{", "[]", r#"{"versions":[{"number":-1}]}"#, "\u{0}"] {
            std::fs::write(place(&places), broken).unwrap();
            assert_eq!(Offers::read(&places), Offers::default());
        }
        // A newer Doma may have more to say.
        std::fs::write(place(&places), r#"{"here":7,"more":[1]}"#).unwrap();
        assert_eq!(Offers::read(&places).here, 7);
    }

    #[test]
    fn names_stay_as_long_as_their_versions() {
        let folder = tempfile::tempdir().unwrap();
        let places = inside(folder.path());
        std::fs::create_dir(&places.state).unwrap();
        let list = || std::fs::read_to_string(places.state.join("versions")).unwrap();
        let mut names = Names::read(&places);
        let all = versions(&[(1, "a"), (2, "b")]);
        names.say(&all, &[(1, "Harbor".into()), (2, "Terminal".into())]);
        names.write(&places, &all).unwrap();
        assert!(list().contains("Harbor") && list().contains("Terminal"));
        std::fs::remove_file(changed(&places)).expect("nothing says that the list is new");

        // Nothing new isn't written again: something waits for a change of this file.
        let place = places.state.join("versions");
        std::fs::remove_file(places.state.join("names.json")).unwrap();
        let before = std::fs::metadata(&place).unwrap().modified().unwrap();
        let mut names = Names::default();
        names.say(&all, &[(1, "Harbor".into()), (2, "Terminal".into())]);
        names.write(&places, &all).unwrap();
        assert_eq!(
            std::fs::metadata(&place).unwrap().modified().unwrap(),
            before
        );
        assert!(!changed(&places).exists());

        // Number 2 is another system now.
        let all = versions(&[(1, "a"), (2, "c")]);
        Names::read(&places).write(&places, &all).unwrap();
        assert!(list().contains("Harbor") && !list().contains("Terminal"));
        assert!(changed(&places).exists());

        for broken in ["", "{", "[]", "\u{0}"] {
            std::fs::write(places.state.join("names.json"), broken).unwrap();
            assert_eq!(Names::read(&places), Names::default());
        }
    }
}
