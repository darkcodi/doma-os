//! What Doma has written down for the menu, in `EFI/doma/menu.conf`: the words of each version, and how large things are.
//!
//! ```text
//! scale 150
//! wait 1000
//! computer thinkpad
//! version 12 2026-12-26 14:05 Remote sign-in
//! ```
//!
//! A line that isn't understood is skipped, and nothing in here decides what can be started.

use crate::entries::lines;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notes {
    /// In hundredths. Without it, the display decides.
    pub scale: Option<u32>,
    /// How long the quiet picture waits for a key, in milliseconds.
    pub wait: u32,
    pub computer: Option<String>,
    pub look: Look,
    pub versions: Vec<Words>,
}

/// Three looks to choose from. Only one of them stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A window that asks, as the one for shutting down.
    Window,
    /// The whole display, as when Windows was installed.
    Whole,
    /// The dialog with the houses, which grows.
    Houses,
}

/// How a version is called in History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub number: u32,
    /// The day and the time, for people.
    pub made: String,
    pub words: String,
}

impl Notes {
    pub fn read(content: &str) -> Notes {
        let mut notes = Notes {
            scale: None,
            wait: 1000,
            computer: None,
            look: Look::Houses,
            versions: Vec::new(),
        };
        for (key, value) in lines(content) {
            match key {
                "scale" => notes.scale = value.parse().ok(),
                "wait" => notes.wait = value.parse().unwrap_or(notes.wait).min(60_000),
                "computer" => notes.computer = Some(value.into()),
                "look" => {
                    notes.look = match value {
                        "window" => Look::Window,
                        "whole" => Look::Whole,
                        _ => Look::Houses,
                    }
                }
                "version" => notes.versions.extend(Words::read(value)),
                _ => {}
            }
        }
        notes
    }

    pub fn of(&self, number: u32) -> Option<&Words> {
        self.versions
            .iter()
            .find(|version| version.number == number)
    }
}

impl Words {
    fn read(line: &str) -> Option<Words> {
        let mut parts = line.splitn(4, ' ');
        let number = parts.next()?.parse().ok()?;
        let (day, time, words) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Words {
            number,
            made: day_and_time(day, time)?,
            words: words.into(),
        })
    }
}

/// `26 Dec, 14:05` from `2026-12-26` and `14:05`.
fn day_and_time(day: &str, time: &str) -> Option<String> {
    let mut parts = day.split('-').skip(1).map(str::parse::<usize>);
    let (month, day) = (parts.next()?.ok()?, parts.next()?.ok()?);
    let month = MONTHS.get(month.checked_sub(1)?)?;
    Some(alloc::format!("{day} {month}, {time}"))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_isnt_understood_is_skipped() {
        let notes = Notes::read(
            "# Doma\nscale 150\nwait soon\nversion 12 2026-12-06 14:05 Remote sign-in, at last\n\
             version x 2026-12-06 14:05 No number\nversion 3 2026-13-06 14:05 No such month\nversion 4\nlook new\n",
        );
        assert_eq!(
            (notes.scale, notes.wait, notes.look),
            (Some(150), 1000, Look::Houses)
        );
        let twelve = notes.of(12).unwrap();
        assert_eq!(twelve.made, "6 Dec, 14:05");
        assert_eq!(twelve.words, "Remote sign-in, at last");
        assert_eq!(notes.versions.len(), 1);
    }
}
