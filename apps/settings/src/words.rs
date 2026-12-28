//! Times, sizes and lists in plain words.

use jiff::civil::Date;
use jiff::{Timestamp, ZonedDateTime};

/// Tells the time. On a virtual screen it stands still, so that pictures repeat.
#[derive(Debug, Clone, Default)]
pub struct Clock {
    fixed: Option<ZonedDateTime>,
}

impl Clock {
    /// Reads `DOMA_CLOCK`, which only counts on a virtual screen.
    pub fn from_env() -> Clock {
        let on_a_screen = std::env::var_os("DOMA_SCREEN").is_some();
        let fixed = std::env::var("DOMA_CLOCK").ok().filter(|_| on_a_screen);
        fixed.as_deref().map(Clock::fixed).unwrap_or_default()
    }

    /// Stands still at an RFC 3339 time, in the time zone that is written in it.
    pub fn fixed(time: &str) -> Clock {
        Clock { fixed: read(time) }
    }

    pub fn now(&self) -> ZonedDateTime {
        self.fixed.clone().unwrap_or_else(doma_toolkit::local_time)
    }

    pub fn stands_still(&self) -> bool {
        self.fixed.is_some()
    }
}

/// An RFC 3339 time, in its own offset.
fn read(time: &str) -> Option<ZonedDateTime> {
    let at: Timestamp = time.parse().ok()?;
    let pieces = jiff::fmt::temporal::Pieces::parse(time).ok()?;
    let zone = match pieces.to_numeric_offset() {
        Some(offset) => offset.to_time_zone(),
        None => jiff::tz::TimeZone::UTC,
    };
    Some(at.to_zoned_datetime(zone))
}

/// `15:40`, from seconds since 1970.
pub fn clock(at: i64, now: &ZonedDateTime) -> Option<String> {
    let at = Timestamp::from_second(at).ok()?;
    let at = at.to_zoned_datetime(now.time_zone().clone());
    Some(format!("{:02}:{:02}", at.hour(), at.minute()))
}

/// When something will be: `15:40`, `tomorrow, 14:05`, `Monday, 00:30`.
pub fn ahead(at: i64, now: &ZonedDateTime) -> Option<String> {
    let clock = clock(at, now)?;
    let at = Timestamp::from_second(at).ok()?;
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let tomorrow = now.date().tomorrow().ok()?;
    Some(match at.date() {
        day if day < tomorrow => clock,
        day if day == tomorrow => format!("tomorrow, {clock}"),
        _ => at.strftime("%A, %H:%M").to_string(),
    })
}

/// `today 09:14`, `yesterday 22:31`, `2 December`, `2 December 2025`. `None` if it isn't a time.
pub fn when(time: &str, now: &ZonedDateTime) -> Option<String> {
    let at = time.parse::<Timestamp>().ok()?;
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let (day, today) = (at.date(), now.date());
    let clock = clock(at.timestamp().as_second(), now)?;
    Some(if day == today {
        format!("today {clock}")
    } else if day.tomorrow().is_ok_and(|next| next == today) {
        format!("yesterday {clock}")
    } else {
        date(day, today)
    })
}

/// The same without the time of day: `today`, `30 November`.
pub fn day(time: &str, now: &ZonedDateTime) -> Option<String> {
    let at = time.parse::<Timestamp>().ok()?;
    let day = at.to_zoned_datetime(now.time_zone().clone()).date();
    Some(if day == now.date() {
        "today".into()
    } else if day.tomorrow().is_ok_and(|next| next == now.date()) {
        "yesterday".into()
    } else {
        date(day, now.date())
    })
}

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn month(day: Date) -> &'static str {
    MONTHS[(day.month() as usize - 1) % 12]
}

fn date(day: Date, today: Date) -> String {
    if day.year() == today.year() {
        format!("{} {}", day.day(), month(day))
    } else {
        whole_date(day)
    }
}

/// `24 December 2026`, whatever year it is.
pub fn whole_date(day: Date) -> String {
    format!("{} {} {}", day.day(), month(day), day.year())
}

/// `1 KB`, `154 MB`, `1.9 GB`: as disks are sold, in thousands.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes == 0 {
        return "0 KB".into();
    }
    let mut size = (bytes as f64 / 1000.0).max(1.0);
    let mut unit = 0;
    // 999.5 would be written as 1000.
    while size >= 999.5 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    let tenths = (size * 10.0).round() / 10.0;
    if tenths < 10.0 && tenths.fract() != 0.0 {
        format!("{tenths:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// With a large first letter, for a word that stands alone.
pub fn large(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `1 day`, `7 days`.
pub fn days(days: u32) -> String {
    if days == 1 {
        "1 day".into()
    } else {
        format!("{days} days")
    }
}

/// `a`, `a and b`, `a, b and c`.
pub fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// With a small first letter, for the middle of a sentence.
pub fn small(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> ZonedDateTime {
        Clock::fixed("2026-12-24T14:05:00+01:00").now()
    }

    #[test]
    fn times_are_told_as_people_do() {
        let when = |time| when(time, &now());
        assert_eq!(when("2026-12-24T09:14:00+01:00").unwrap(), "today 09:14");
        assert_eq!(
            when("2026-12-23T22:31:00+01:00").unwrap(),
            "yesterday 22:31"
        );
        // Still the 24th here, although it is the 23rd in Greenwich.
        assert_eq!(when("2026-12-23T23:30:00Z").unwrap(), "today 00:30");
        assert_eq!(when("2026-12-02T18:00:00+01:00").unwrap(), "2 December");
        assert_eq!(
            when("2025-12-24T18:00:00+01:00").unwrap(),
            "24 December 2025"
        );
        assert_eq!(when("never"), None);
        assert_eq!(
            day("2026-11-30T14:05:00+01:00", &now()).unwrap(),
            "30 November"
        );
        assert_eq!(day("2026-12-24T01:00:00+01:00", &now()).unwrap(), "today");
        assert_eq!(
            day("2026-12-23T01:00:00+01:00", &now()).unwrap(),
            "yesterday"
        );
    }

    #[test]
    fn a_clock_that_stands_still_does() {
        let clock = Clock::fixed("2026-12-24T14:05:00+01:00");
        assert_eq!(clock.now(), clock.now());
        assert_eq!((clock.now().hour(), clock.now().minute()), (14, 5));
        // A typo gives the real time and not a crash.
        assert!(Clock::fixed("soon").fixed.is_none());
    }

    #[test]
    fn sizes_have_two_digits_at_least_where_it_matters() {
        for (bytes, words) in [
            (0, "0 KB"),
            (1, "1 KB"),
            (1_000, "1 KB"),
            (1_900, "1.9 KB"),
            (154_200_000, "154 MB"),
            (999_600_000, "1 GB"),
            (1_940_000_000, "1.9 GB"),
            (9_960_000_000, "10 GB"),
            (12_400_000_000, "12 GB"),
            (418_000_000_000, "418 GB"),
            (1_900_000_000_000, "1.9 TB"),
            (u64::MAX, "18447 PB"),
        ] {
            assert_eq!(size(bytes), words);
        }
    }

    #[test]
    fn lists_and_days() {
        let of = |items: &[&str]| list(&items.iter().map(|i| i.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&[]), "");
        assert_eq!(of(&["a"]), "a");
        assert_eq!(of(&["a", "b"]), "a and b");
        assert_eq!(of(&["a", "b", "c"]), "a, b and c");
        assert_eq!((days(1), days(7)), ("1 day".into(), "7 days".into()));
        assert_eq!(small("Opens Explorer"), "opens Explorer");
    }
}
