//! Times and days, in the words of the approved pictures.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

fn at_home(at: Timestamp, now: &ZonedDateTime) -> ZonedDateTime {
    at.to_zoned_datetime(now.time_zone().clone())
}

/// `14:02`
pub fn clock(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(zone.clone());
    at.strftime("%H:%M").to_string()
}

/// `Today 14:02`, `Yesterday 17:30`, and only the day for what is older.
pub fn last(at: Timestamp, now: &ZonedDateTime) -> String {
    let then = at_home(at, now);
    let time = then.strftime("%H:%M");
    match days_between(then.date(), now.date()) {
        0 => format!("Today {time}"),
        1 => format!("Yesterday {time}"),
        _ => date(then.date(), now),
    }
}

/// The same, with the time for older ones, too: `27 December 19:12`.
pub fn last_with_time(at: Timestamp, now: &ZonedDateTime) -> String {
    let then = at_home(at, now);
    match days_between(then.date(), now.date()) {
        0 | 1 => last(at, now),
        _ => format!("{} {}", date(then.date(), now), then.strftime("%H:%M")),
    }
}

/// `12 November`, and `3 May 2024` for another year.
pub fn day(at: Timestamp, now: &ZonedDateTime) -> String {
    date(at_home(at, now).date(), now)
}

pub fn date(day: Date, now: &ZonedDateTime) -> String {
    let form = match day.year() == now.year() {
        true => "%-d %B",
        false => "%-d %B %Y",
    };
    day.strftime(form).to_string()
}

/// `14:02` for today, and with the day for the rest.
pub fn in_a_log(at: Timestamp, now: &ZonedDateTime) -> String {
    let then = at_home(at, now);
    let form = match (then.date() == now.date(), then.year() == now.year()) {
        (true, _) => "%H:%M",
        (_, true) => "%-d %b %H:%M",
        _ => "%Y-%m-%d",
    };
    then.strftime(form).to_string()
}

/// `28 Dec`, and the time for today.
pub fn short_day(at: Timestamp, now: &ZonedDateTime) -> String {
    let then = at_home(at, now);
    match then.date() == now.date() {
        true => in_a_log(at, now),
        false if then.year() == now.year() => then.strftime("%-d %b").to_string(),
        false => then.strftime("%Y-%m-%d").to_string(),
    }
}

pub fn is_same_day(a: Timestamp, b: Timestamp, zone: &TimeZone) -> bool {
    let day = |at: Timestamp| at.to_zoned_datetime(zone.clone()).date();
    day(a) == day(b)
}

/// The heading above the lines of a day: `Yesterday`, `27 December`. None for today.
pub fn day_name(at: Timestamp, now: &ZonedDateTime) -> Option<String> {
    let then = at_home(at, now).date();
    match days_between(then, now.date()) {
        ..=0 => None,
        1 => Some("Yesterday".into()),
        _ => Some(date(then, now)),
    }
}

/// `17:40`, and `tomorrow 01:40` for the other side of midnight.
pub fn until(at: Timestamp, now: &ZonedDateTime) -> String {
    let then = at_home(at, now);
    let time = then.strftime("%H:%M");
    match days_between(now.date(), then.date()) {
        1 => format!("tomorrow {time}"),
        _ => time.to_string(),
    }
}

/// How many days `later` is after `earlier`.
pub fn days_between(earlier: Date, later: Date) -> i32 {
    earlier.until(later).map_or(0, |span| span.get_days())
}

/// `today`, `tomorrow`, `in 12 days`, `yesterday`, `9 days ago`
pub fn in_days(day: Date, now: &ZonedDateTime) -> String {
    match days_between(now.date(), day) {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        days @ 2.. => format!("in {days} days"),
        days => format!("{} days ago", days.unsigned_abs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> ZonedDateTime {
        let now = jiff::civil::datetime(2026, 12, 30, 14, 5, 12, 0);
        now.to_zoned_datetime(TimeZone::UTC).unwrap()
    }

    #[test]
    fn times_read_as_in_the_pictures() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let (now, today, yesterday) = (
            now(),
            at("2026-12-30T14:02:00Z"),
            at("2026-12-29T17:30:00Z"),
        );
        assert_eq!(last(today, &now), "Today 14:02");
        assert_eq!(last(yesterday, &now), "Yesterday 17:30");
        assert_eq!(last(at("2026-12-27T19:12:00Z"), &now), "27 December");
        assert_eq!(day(at("2024-05-03T09:00:00Z"), &now), "3 May 2024");
        assert_eq!(in_a_log(today, &now), "14:02");
        assert_eq!(in_a_log(yesterday, &now), "29 Dec 17:30");
        assert_eq!(in_a_log(at("2025-12-29T17:30:00Z"), &now), "2025-12-29");
        assert_eq!(day_name(today, &now), None);
        assert_eq!(day_name(yesterday, &now).as_deref(), Some("Yesterday"));
        let older = at("2026-12-27T19:12:00Z");
        assert_eq!(day_name(older, &now).as_deref(), Some("27 December"));
        assert!(!is_same_day(older, today, now.time_zone()));
        assert_eq!(until(at("2026-12-30T17:40:00Z"), &now), "17:40");
        assert_eq!(until(at("2026-12-31T01:40:00Z"), &now), "tomorrow 01:40");
        let ends = |day| in_days(day, &now);
        assert_eq!(ends(jiff::civil::date(2027, 1, 11)), "in 12 days");
        assert_eq!(ends(jiff::civil::date(2026, 12, 31)), "tomorrow");
        assert_eq!(ends(jiff::civil::date(2026, 12, 21)), "9 days ago");
    }
}
