//! What Doma has written down for the menu, in `EFI/doma/menu.conf`: when each version was made and what it is called, and
//! how large things are.
//!
//! ```text
//! scale 150
//! wait 1000
//! version 12 2026-12-26 14:05 Remote sign-in
//! version 13 2026-12-26 17:48
//! ```
//!
//! Nothing in here decides what can be started. A line that isn't understood is skipped, and nothing is private but the names
//! (docs/SECURITY.md, "What anybody can read").
//!
//! A name is text that somebody else may have written: whoever can write to the repository. So it is cleaned here, although
//! the program that writes the file has done that already (`services/activation-helper/src/names.rs`).

use crate::entries::lines;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notes {
    /// In hundredths. Without it, the display decides.
    pub scale: Option<u32>,
    /// How long the quiet picture waits for a key, in milliseconds.
    pub wait: u32,
    pub versions: Vec<Words>,
}

/// How a version is called in History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub number: u32,
    /// The day and the time, for people.
    pub made: String,
    /// Empty if nobody has given it a name.
    pub words: String,
}

/// More letters than there is ever room for.
const LONGEST: usize = 100;
/// More versions than there ever are.
const MOST: usize = 200;

impl Notes {
    pub fn read(content: &str) -> Notes {
        let mut notes = Notes {
            scale: None,
            wait: 1000,
            versions: Vec::new(),
        };
        for (key, value) in lines(content) {
            match key {
                "scale" => notes.scale = value.parse().ok(),
                // Longer than that, and the watchdog would take it for a menu that hangs.
                "wait" => notes.wait = value.parse().unwrap_or(notes.wait).min(10_000),
                "version" if notes.versions.len() < MOST => {
                    notes.versions.extend(Words::read(value));
                }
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
        let made = day_and_time(parts.next()?, parts.next()?)?;
        Some(Words {
            number,
            made,
            words: one_line(parts.next().unwrap_or_default()),
        })
    }
}

/// `26 Dec, 14:05` from `2026-12-26` and `14:05`.
fn day_and_time(day: &str, time: &str) -> Option<String> {
    let (hour, minute) = time.split_once(':')?;
    let (hour, minute): (u8, u8) = (hour.parse().ok()?, minute.parse().ok()?);
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(alloc::format!("{}, {hour:02}:{minute:02}", self::day(day)?))
}

/// `26 Dec` from `2026-12-26`.
pub fn day(day: &str) -> Option<String> {
    let mut parts = day.trim().split('-').skip(1).map(str::parse::<usize>);
    let (month, day) = (parts.next()?.ok()?, parts.next()?.ok()?);
    let month = MONTHS.get(month.checked_sub(1)?)?;
    (1..=31)
        .contains(&day)
        .then(|| alloc::format!("{day} {month}"))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A text as a single line that can't do anything but be read: without control characters, without marks that turn the
/// direction around or can't be seen, and not longer than there is ever room for.
pub fn one_line(text: &str) -> String {
    let mut line = String::new();
    let mut long = 0;
    for letter in text.chars() {
        let letter = match letter {
            letter if letter.is_whitespace() || letter.is_control() => ' ',
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}'
            | '\u{17b5}' => {
                continue;
            }
            '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' => continue,
            '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => continue,
            '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}' => continue,
            letter => letter,
        };
        if letter == ' ' && (line.is_empty() || line.ends_with(' ')) {
            continue;
        }
        if long == LONGEST {
            break;
        }
        line.push(letter);
        long += 1;
    }
    line.truncate(line.trim_end().len());
    line
}

/// The same with only those letters that `has` knows, because the font of the menu doesn't have every script. Three dots
/// stand for a word that can't be shown, and a picture is just left out. Nothing if there is no word left.
pub fn readable(text: &str, has: impl Fn(char) -> bool) -> Option<String> {
    let mut shown = String::new();
    for letter in one_line(text).chars() {
        if has(letter) {
            if letter != ' ' || !(shown.is_empty() || shown.ends_with(' ')) {
                shown.push(letter);
            }
        } else if letter.is_alphanumeric() && !shown.ends_with('…') {
            shown.push('…');
        }
    }
    shown.truncate(shown.trim_end().len());
    shown.chars().any(char::is_alphanumeric).then_some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_isnt_understood_is_skipped() {
        let notes = Notes::read(
            "# Doma\nscale 150\nwait soon\nversion 12 2026-12-06 14:05 Remote sign-in, at last\n\
             version x 2026-12-06 14:05 No number\nversion 3 2026-13-06 14:05 No such month\nversion 4\n\
             version 5 2026-12-06 99:05 No such time\nversion 6 2026-12-06 9:05\ncomputer thinkpad\n\u{0}\u{1}\n",
        );
        assert_eq!((notes.scale, notes.wait), (Some(150), 1000));
        let twelve = notes.of(12).unwrap();
        assert_eq!(twelve.made, "6 Dec, 14:05");
        assert_eq!(twelve.words, "Remote sign-in, at last");
        let six = notes.of(6).unwrap();
        assert_eq!((&*six.made, &*six.words), ("6 Dec, 09:05", ""));
        assert_eq!(notes.versions.len(), 2);
        assert_eq!(Notes::read("wait 4000000000").wait, 10_000);
        assert_eq!(Notes::read("wait 99999999999999").wait, 1000);
        assert!(Notes::read("").versions.is_empty());
    }

    #[test]
    fn a_hostile_name_is_only_text() {
        assert_eq!(
            one_line("Add\u{1b}[31m\tBlender\r\n\u{0}\u{85}"),
            "Add [31m Blender"
        );
        // "gpj.exe" that reads as "exe.jpg", and marks that nobody sees.
        assert_eq!(
            one_line("\u{202e}gpj.exe\u{202c}\u{2066}x\u{200b}\u{feff}"),
            "gpj.exex"
        );
        assert_eq!(one_line(" \n\u{200f} "), "");
        assert_eq!(one_line(&"ä".repeat(70_000)).chars().count(), LONGEST);
        let many = "version 1 2026-12-06 14:05 x\n".repeat(5000);
        assert_eq!(Notes::read(&many).versions.len(), MOST);
    }

    #[test]
    fn letters_that_the_font_doesnt_have() {
        let has = |letter: char| letter.is_ascii();
        let of = |text: &str| readable(text, has);
        assert_eq!(of("Add Blender").as_deref(), Some("Add Blender"));
        assert_eq!(of("🎉 Add Blender 🎨🎨").as_deref(), Some("Add Blender"));
        assert_eq!(of("Add ブレンダー now").as_deref(), Some("Add … now"));
        // Nothing to read is no name.
        for nothing in ["ブレンダーを追加", "🎉", "…", "--", ""] {
            assert_eq!(of(nothing), None, "{nothing}");
        }
    }
}
