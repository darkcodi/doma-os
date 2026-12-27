//! What the versions are called in History, for the menu before the start (`crates/boot-menu`).
//!
//! The names come from the owner's repository, which this program can't read, so the profile service says them. Two files in
//! the helper's folder:
//!
//! - `names.json` has the name of each version that has one.
//! - `versions` is the list for the menu: a line for each version, with its number, when it was made, and its name.
//!   `nix/boot-menu/install.sh` copies it to the partition that the computer starts from.
//!
//! **That partition isn't encrypted.** The owner decided on 27 December 2026 that the names may be there, and nothing else
//! that is private (docs/SECURITY.md, "What anybody can read").

use crate::change::{write_text, write_whole};
use crate::error::Result;
use crate::generations::Generation;
use crate::machine::text;
use crate::places::Places;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;

/// More letters than the menu ever has room for.
const LONGEST: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Names(BTreeMap<u64, Named>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Named {
    /// Numbers are given again once the newest generations are gone. Then it is another system.
    system: PathBuf,
    name: String,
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

    /// Writes both files, if there is anything new. A name goes away together with its version.
    pub fn write(mut self, places: &Places, all: &[Generation]) -> Result<()> {
        self.0.retain(|number, named| {
            all.iter()
                .any(|one| one.number == *number && one.system == named.system)
        });
        if self != Names::read(places) {
            write_whole(&places.state.join("names.json"), &self)?;
        }
        let list = self.list(all, &TimeZone::system());
        let place = places.state.join("versions");
        match text(&place) {
            Some(there) if there == list => Ok(()),
            _ => write_text(&place, &list),
        }
    }

    /// The newest first.
    fn list(&self, all: &[Generation], zone: &TimeZone) -> String {
        let mut list = String::new();
        for one in all.iter().rev() {
            let name = self.0.get(&one.number).map_or("", |named| &named.name);
            let made = one
                .made
                .to_zoned_datetime(zone.clone())
                .strftime("%Y-%m-%d %H:%M");
            let line = format!("version {} {made} {name}", one.number);
            _ = writeln!(list, "{}", line.trim_end());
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

        // Number 2 is another system now.
        let all = versions(&[(1, "a"), (2, "c")]);
        Names::read(&places).write(&places, &all).unwrap();
        assert!(list().contains("Harbor") && !list().contains("Terminal"));

        for broken in ["", "{", "[]", "\u{0}"] {
            std::fs::write(places.state.join("names.json"), broken).unwrap();
            assert_eq!(Names::read(&places), Names::default());
        }
    }
}
