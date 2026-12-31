//! Words about keys. Names of files come from strangers.

use crate::Key;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

/// A path can be as long as somebody likes. So many letters show.
const LONGEST: usize = 90;

/// Kinds are named as in the middle of a sentence. npm writes itself small, always.
pub(crate) fn at_the_start(name: &str) -> String {
    let mut letters = name.chars();
    match letters.next() {
        Some(first) if !name.starts_with("npm") => first.to_uppercase().chain(letters).collect(),
        _ => name.into(),
    }
}

/// What a key is called in the list. A service key of Google is a whole file, and the only one that is just a `Google key`.
pub(crate) fn kind(kind: doma_key_finder::Kind) -> String {
    match kind {
        doma_key_finder::Kind::Google => "Google API key".into(),
        kind => at_the_start(kind.name()),
    }
}

/// `Password` in the middle of a sentence. `AWS key` stays.
fn in_the_middle(name: &str) -> String {
    match name.split(' ').next() {
        Some("Password" | "Token" | "Secret" | "Private") => name[..1].to_lowercase() + &name[1..],
        _ => name.into(),
    }
}

/// `AWS key`, `3 Stripe keys`, `Old SSH key`.
pub fn name(key: &Key, now: &ZonedDateTime) -> String {
    let what = clean(&key.what);
    if key.count > 1 {
        return format!("{} {}s", key.count, in_the_middle(&what));
    }
    match is_old(key, now) {
        true => format!("Old {}", in_the_middle(&what)),
        false => what,
    }
}

/// An SSH key that somebody has put away long ago. One that is in use can be as old as it likes.
fn is_old(key: &Key, now: &ZonedDateTime) -> bool {
    const YEAR: i64 = 365 * 24 * 60 * 60;
    key.what == "SSH key"
        && !key.path.starts_with(".ssh/")
        && now.timestamp().as_second() - key.since > YEAR
}

/// `~/Projects/shop/.env`, without anything that turns the words around. What is too long loses its middle.
pub fn place(path: &str) -> String {
    let path = clean(path);
    let count = path.chars().count();
    if count <= LONGEST {
        return format!("~/{path}");
    }
    let front: String = path.chars().take(30).collect();
    let back: String = path.chars().skip(count - (LONGEST - 31)).collect();
    format!("~/{front}…{back}")
}

/// One line in which everything can be seen. A question mark stands for what can't be.
pub fn clean(text: &str) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffd}' | '\u{e000}'..='\u{f8ff}'
                | '\u{e0000}'..='\u{10ffff}')
    };
    text.chars()
        .map(|c| if is_odd(c) { '?' } else { c })
        .collect()
}

/// `Today 09:26`, `Yesterday 18:02`, `2 December`, `3 March 2024`: when the file was changed last.
pub fn since(seconds: i64, now: &ZonedDateTime) -> String {
    let Ok(time) = Timestamp::from_second(seconds) else {
        return String::new();
    };
    let time = time.to_zoned_datetime(now.time_zone().clone());
    let ago = time
        .date()
        .until(now.date())
        .map_or(0, |span| span.get_days());
    match ago {
        0 => time.strftime("Today %H:%M").to_string(),
        1 => time.strftime("Yesterday %H:%M").to_string(),
        _ => day(time.date(), now.date()),
    }
}

/// `30 December`, and with its year if it is another one.
fn day(day: Date, today: Date) -> String {
    match day.year() == today.year() {
        true => day.strftime("%-d %B").to_string(),
        false => day.strftime("%-d %B %Y").to_string(),
    }
}

/// `30 December 2026`, for what is read years later.
pub(crate) fn today() -> String {
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    now.strftime("%-d %B %Y").to_string()
}

/// `Doma found 4 keys that every program can read.`
pub fn sum(keys: &[Key]) -> String {
    match keys.iter().map(|key| key.count).sum() {
        0usize => "Doma found no keys that every program can read.".into(),
        1 => "Doma found a key that every program can read.".into(),
        count => format!("Doma found {count} keys that every program can read."),
    }
}

/// The title and the text of the balloon about these keys. At the first time there can be many.
pub fn balloon(keys: &[Key], is_first: bool, now: &ZonedDateTime) -> (String, String) {
    let count: usize = keys.iter().map(|key| key.count).sum();
    match keys {
        [key] => {
            let title = if is_first {
                "A key lies in your files"
            } else {
                "A new key lies in your files"
            };
            (
                title.into(),
                format!(
                    "{} in {}. Every program can read it.",
                    name(key, now),
                    place(&key.path)
                ),
            )
        }
        _ => {
            let new = if is_first { "" } else { "new " };
            let names: Vec<String> = keys
                .iter()
                .take(3)
                .map(|key| in_the_middle(&name(key, now)))
                .collect();
            let more = match keys.len() - names.len() {
                0 => String::new(),
                _ => " and more".into(),
            };
            let names = match (&names[..], more.is_empty()) {
                ([first @ .., last], true) => format!("{} and {last}", first.join(", ")),
                _ => names.join(", "),
            };
            (
                format!("{count} {new}keys lie in your files"),
                format!(
                    "{}{more}. Every program can read them.",
                    at_the_start(&names)
                ),
            )
        }
    }
}

/// The list for a terminal and for agents. No key is in it.
pub fn table(keys: &[Key], now: &ZonedDateTime) -> String {
    let rows: Vec<[String; 3]> = keys
        .iter()
        .map(|key| [name(key, now), place(&key.path), since(key.since, now)])
        .collect();
    let wide = |at: usize| {
        rows.iter()
            .map(|row| row[at].chars().count())
            .max()
            .unwrap_or(0)
    };
    let (what, place) = (wide(0), wide(1));
    let lines = rows
        .iter()
        .map(|row| format!("  {:what$}  {:place$}  {}\n", row[0], row[1], row[2]));
    format!("{}\n{}", sum(keys), lines.collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(what: &str, path: &str, count: usize, since: &str) -> Key {
        let since = since.parse::<Timestamp>().unwrap().as_second();
        Key {
            path: path.into(),
            what: what.into(),
            count,
            since,
            marks: Vec::new(),
            tracked: false,
            told: false,
        }
    }

    fn now() -> ZonedDateTime {
        "2026-12-30T12:00:00+01:00[Europe/Berlin]".parse().unwrap()
    }

    #[test]
    fn a_row_says_what_and_since_when() {
        let now = now();
        let old = "2024-03-03T10:00:00Z";
        assert_eq!(
            name(&key("SSH key", "Backup/id_rsa", 1, old), &now),
            "Old SSH key"
        );
        assert_eq!(
            name(&key("SSH key", ".ssh/id_rsa", 1, old), &now),
            "SSH key"
        );
        assert_eq!(name(&key("AWS key", "a", 1, old), &now), "AWS key");
        assert_eq!(name(&key("Password", "a", 3, old), &now), "3 passwords");
        for (time, said) in [
            ("2026-12-30T08:26:00Z", "Today 09:26"),
            ("2026-12-29T17:02:00Z", "Yesterday 18:02"),
            ("2026-12-02T10:00:00Z", "2 December"),
            (old, "3 March 2024"),
        ] {
            assert_eq!(
                since(time.parse::<Timestamp>().unwrap().as_second(), &now),
                said
            );
        }
        assert_eq!(since(i64::MAX, &now), "");
    }

    #[test]
    fn a_name_of_a_file_turns_nothing_around() {
        assert_eq!(place("a\u{202e}vne.\n/.env"), "~/a?vne.?/.env");
        assert_eq!(place(&"x".repeat(5000)).chars().count(), LONGEST + 2);
        assert!(place(&format!("{}/shop/.env", "x".repeat(500))).ends_with("/shop/.env"));
    }

    #[test]
    fn the_balloon_names_a_few() {
        let day = "2026-12-02T10:00:00Z";
        let all = [
            key("npm token", ".npmrc", 1, day),
            key("AWS key", "Projects/shop/.env", 2, day),
            key("Password", "a/.env", 1, day),
            key("SSH key", "Backup/id_rsa", 1, day),
        ];
        let say = |keys: &[Key], first| balloon(keys, first, &now());
        let words = |title: &str, text: &str| (title.to_owned(), text.to_owned());
        assert_eq!(
            say(&all, true),
            words(
                "5 keys lie in your files",
                "npm token, 2 AWS keys, password and more. Every program can read them."
            )
        );
        assert_eq!(
            say(&all[..2], false),
            words(
                "3 new keys lie in your files",
                "npm token and 2 AWS keys. Every program can read them."
            )
        );
        assert_eq!(
            say(&all[3..], false),
            words(
                "A new key lies in your files",
                "SSH key in ~/Backup/id_rsa. Every program can read it."
            )
        );
    }

    #[test]
    fn the_table_is_for_a_terminal() {
        let keys = [
            key("AWS key", "Projects/shop/.env", 1, "2026-12-30T08:26:00Z"),
            key("SSH key", "a\u{1b}[2J", 1, "2026-12-02T10:00:00Z"),
        ];
        let text = "Doma found 2 keys that every program can read.\n  AWS key  ~/Projects/shop/.env  Today 09:26\n  SSH key  ~/a?[2J               2 December\n";
        assert_eq!(table(&keys, &now()), text);
    }
}
