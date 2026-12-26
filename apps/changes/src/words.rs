//! Numbers, names and times as the owner reads them.

use jiff::civil::Date;
use jiff::{Timestamp, ZonedDateTime};

/// `1 version`, `2 versions`
pub fn count(number: usize, what: &str) -> String {
    match number {
        1 => format!("1 {what}"),
        _ => format!("{number} {what}s"),
    }
}

/// `desktop`, `desktop and laptop`, `desktop, laptop and thinkpad`
pub fn and<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [] => String::new(),
        [one] => one.as_ref().into(),
        [more @ .., last] => {
            let more: Vec<&str> = more.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", more.join(", "), last.as_ref())
        }
    }
}

/// Like [`and`], but no longer than `most` names: `Firefox, GIMP and 5 more`.
pub fn some_of<S: AsRef<str>>(names: &[S], most: usize) -> String {
    if names.len() <= most {
        return and(names);
    }
    let shown: Vec<&str> = names.iter().take(most.max(1)).map(AsRef::as_ref).collect();
    format!(
        "{} and {} more",
        shown.join(", "),
        names.len() - shown.len()
    )
}

/// One line without anything invisible in it, for text that came from outside. Line breaks could fake another line of a
/// question, and characters that change the writing direction could make a name look like a different one.
pub fn plain(text: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let line: String = text.chars().map(|c| if odd(c) { ' ' } else { c }).collect();
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Up to this many characters, with an ellipsis for what is left out.
pub fn short(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let kept: String = text.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// Lets a line break inside of long words, such as an address or a command without spaces. Text only breaks between words,
/// and what doesn't fit into a line would be cut off.
pub fn breakable(text: &str) -> String {
    /// About a quarter of the narrowest list.
    const PIECE: usize = 8;
    let words = text.split(' ').map(|word| {
        let letters: Vec<char> = word.chars().collect();
        if letters.len() <= PIECE * 2 {
            return word.to_owned();
        }
        let pieces = letters.chunks(PIECE).map(|piece| piece.iter().collect());
        pieces.collect::<Vec<String>>().join("\u{200b}")
    });
    words.collect::<Vec<_>>().join(" ")
}

/// The first line of a version's message.
pub fn title(message: &str) -> String {
    let first = message.lines().map(str::trim).find(|line| !line.is_empty());
    first
        .map(plain)
        .filter(|line| !line.is_empty())
        .unwrap_or_else(|| "Without a name".into())
}

/// A title inside a sentence: `Night light` becomes `night light`, and `DNS servers` stays.
pub fn inside(title: &str) -> String {
    let mut letters = title.chars();
    match (letters.next(), letters.next()) {
        (Some(first), Some(second)) if !second.is_uppercase() => {
            let rest = &title[first.len_utf8()..];
            format!("{}{rest}", first.to_lowercase())
        }
        _ => title.into(),
    }
}

/// A name for a control: `Super+B` becomes `Super-B`.
pub fn slug(text: &str) -> String {
    let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
    words
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn local(time: &str, now: &ZonedDateTime) -> Option<ZonedDateTime> {
    let time: Timestamp = time.parse().ok()?;
    Some(time.to_zoned_datetime(now.time_zone().clone()))
}

/// How many days ago. A clock that is a little off never makes something happen tomorrow.
fn days_ago(day: Date, now: &ZonedDateTime) -> i32 {
    day.until(now.date())
        .map_or(0, |span| span.get_days())
        .max(0)
}

/// `Today`, `Yesterday`, `Monday`, `12 December`, `12 Dec 2025`
pub fn day(time: &str, now: &ZonedDateTime) -> String {
    let Some(time) = local(time, now) else {
        return String::new();
    };
    match days_ago(time.date(), now) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => time.strftime("%A").to_string(),
        _ if time.year() == now.year() => time.strftime("%-d %B").to_string(),
        _ => time.strftime("%-d %b %Y").to_string(),
    }
}

/// `Today 09:12`, `Monday 18:40`
pub fn day_and_time(when: &str, now: &ZonedDateTime) -> String {
    match local(when, now) {
        Some(time) => format!("{} {}", day(when, now), time.strftime("%H:%M")),
        None => String::new(),
    }
}

/// Behind a verb: `pushed yesterday`, `pushed on Monday`.
pub fn on_day(time: &str, now: &ZonedDateTime) -> String {
    let day = day(time, now);
    match day.as_str() {
        "Today" => "today".into(),
        "Yesterday" => "yesterday".into(),
        _ => format!("on {day}"),
    }
}

/// Behind "Checked": `just now`, `20 minutes ago`, `at 09:12`, `yesterday at 22:30`, `on Monday`.
///
/// Nothing wakes up only to keep a text true. So minutes are counted while somebody is there, and once the window has
/// come to `rest`, it says the time instead.
pub fn since(time: &str, now: &ZonedDateTime, rest: bool) -> String {
    let Some(then) = local(time, now) else {
        return String::new();
    };
    let minutes = now
        .timestamp()
        .duration_since(then.timestamp())
        .as_mins()
        .max(0);
    let clock = then.strftime("%H:%M");
    match (minutes, days_ago(then.date(), now)) {
        (0, _) if !rest => "just now".into(),
        (1, _) if !rest => "1 minute ago".into(),
        (2..=59, _) if !rest => format!("{minutes} minutes ago"),
        (_, 0) => format!("at {clock}"),
        (_, 1) => format!("yesterday at {clock}"),
        _ => on_day(time, now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> ZonedDateTime {
        "2026-12-24T14:05:00+01:00[Europe/Vienna]".parse().unwrap()
    }

    #[test]
    fn names_and_numbers_read_like_a_sentence() {
        assert_eq!(count(1, "version"), "1 version");
        assert_eq!(count(2, "version"), "2 versions");
        assert_eq!(and(&["a"]), "a");
        assert_eq!(and(&["a", "b"]), "a and b");
        assert_eq!(and(&["a", "b", "c"]), "a, b and c");
        assert_eq!(some_of(&["a", "b", "c"], 3), "a, b and c");
        assert_eq!(some_of(&["a", "b", "c", "d"], 2), "a, b and 2 more");
    }

    #[test]
    fn days_are_named_from_here() {
        for (time, said) in [
            ("2026-12-24T09:12:00+01:00", "Today 09:12"),
            // It was still Wednesday in London, but not here.
            ("2026-12-23T23:30:00Z", "Today 00:30"),
            ("2026-12-23T22:30:00+01:00", "Yesterday 22:30"),
            ("2026-12-21T18:40:00+01:00", "Monday 18:40"),
            ("2026-12-18T18:40:00+01:00", "Friday 18:40"),
            ("2026-12-17T18:40:00+01:00", "17 December 18:40"),
            ("2025-11-30T14:02:00+01:00", "30 Nov 2025 14:02"),
            // Another computer's clock runs ahead.
            ("2026-12-25T01:00:00+01:00", "Today 01:00"),
            ("nonsense", ""),
        ] {
            assert_eq!(day_and_time(time, &now()), said, "{time}");
        }
    }

    #[test]
    fn a_time_stays_true_at_rest() {
        let since = |time, rest| since(time, &now(), rest);
        assert_eq!(since("2026-12-24T14:04:30+01:00", false), "just now");
        assert_eq!(since("2026-12-24T14:04:30+01:00", true), "at 14:04");
        assert_eq!(since("2026-12-24T14:04:00+01:00", false), "1 minute ago");
        assert_eq!(since("2026-12-24T13:45:00+01:00", false), "20 minutes ago");
        assert_eq!(since("2026-12-24T13:45:00+01:00", true), "at 13:45");
        assert_eq!(since("2026-12-24T09:12:00+01:00", false), "at 09:12");
        assert_eq!(
            since("2026-12-23T22:30:00+01:00", false),
            "yesterday at 22:30"
        );
        assert_eq!(since("2026-12-21T22:30:00+01:00", false), "on Monday");
        assert_eq!(on_day("2026-12-23T22:30:00+01:00", &now()), "yesterday");
        assert_eq!(
            on_day("2026-12-12T22:30:00+01:00", &now()),
            "on 12 December"
        );
    }

    #[test]
    fn text_from_outside_cant_pretend() {
        assert_eq!(plain("a\nb\u{202e}c  d"), "a b c d");
        assert_eq!(title("\n\nWarmer evenings\n\nAnd more"), "Warmer evenings");
        assert_eq!(title(" \n"), "Without a name");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(short("äöü", 3), "äöü");
        assert_eq!(slug("shortcut.Super+B"), "shortcut-Super-B");
        assert_eq!(
            slug("keep.folders.~/Projects/film"),
            "keep-folders-Projects-film"
        );
    }
}
