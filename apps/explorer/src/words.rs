//! Sizes, days and lists of names, as Explorer says them.

use jiff::civil::Date;
use jiff::{Timestamp, ZonedDateTime};

/// `1 KB`, `6.2 MB`, `81 MB`. In steps of a thousand, like the labels on disks and the limits of Git hosts.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes == 0 {
        return "0 KB".into();
    }
    // Below a thousand kilobytes, whole ones are enough. Rounded up, because a file with something in it isn't empty.
    if bytes <= 999_000 {
        return format!("{} KB", bytes.div_ceil(1000));
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// `1 item`, `3,204 items`.
pub fn items(count: u64) -> String {
    counted(count, "item", "items")
}

/// `3 items selected, 48 KB`. Without the size if nobody knows it, as for folders.
pub fn selected(sizes: impl IntoIterator<Item = Option<u64>>) -> Option<String> {
    let sizes: Vec<Option<u64>> = sizes.into_iter().collect();
    let count = Some(sizes.len() as u64).filter(|count| *count > 0)?;
    let selected = format!("{} selected", items(count));
    Some(match sizes.into_iter().sum::<Option<u64>>() {
        Some(bytes) => format!("{selected}, {}", size(bytes)),
        None => selected,
    })
}

pub fn counted(count: u64, one: &str, many: &str) -> String {
    format!("{} {}", number(count), if count == 1 { one } else { many })
}

/// `3,204`
pub fn number(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// The clock and the calendar on the wall. The toolkit gives the time, and tests stop it.
#[derive(Debug, Clone)]
pub struct Now(pub ZonedDateTime);

impl Now {
    pub fn is(time: &str) -> Option<Now> {
        time.parse::<ZonedDateTime>()
            .ok()
            .or_else(|| {
                let time: Timestamp = time.parse().ok()?;
                Some(time.to_zoned_datetime(doma_toolkit::local_zone()))
            })
            .map(Now)
    }

    fn local(&self, time: Timestamp) -> ZonedDateTime {
        time.to_zoned_datetime(self.0.time_zone().clone())
    }

    /// `Today 13:20`, `Yesterday`, `2 December`, `2 December 2025`: for a column.
    pub fn day(&self, seconds: i64) -> String {
        let Ok(time) = Timestamp::from_second(seconds) else {
            return String::new();
        };
        let time = self.local(time);
        match self.days_ago(time.date()) {
            0 => format!("Today {}", time.strftime("%H:%M")),
            1 => "Yesterday".into(),
            _ => self.plain_day(time.date()),
        }
    }

    /// `Today 11:06`, `Monday 18:40`, `12 Dec 21:17`, `12 Dec 2025`: where the hour tells versions apart.
    pub fn moment(&self, time: Timestamp) -> String {
        let time = self.local(time);
        let ago = self.days_ago(time.date());
        let day = match ago {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            2..=6 => time.strftime("%A").to_string(),
            _ if time.year() != self.0.year() => return time.strftime("%-d %b %Y").to_string(),
            _ => time.strftime("%-d %b").to_string(),
        };
        format!("{day} {}", time.strftime("%H:%M"))
    }

    /// The same after other words of a sentence: `today 13:20`.
    pub fn day_in_sentence(&self, at: i64) -> String {
        let day = self.day(at);
        match day.as_bytes().first() {
            Some(b'T' | b'Y') => day[..1].to_lowercase() + &day[1..],
            _ => day,
        }
    }

    /// `Today 09:12`, `Yesterday 16:30`, `19 December 16:30`, `19 December 2025`: where there is room for it.
    pub fn whole(&self, time: Timestamp) -> String {
        let time = self.local(time);
        let day = match self.days_ago(time.date()) {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            _ => self.plain_day(time.date()),
        };
        match time.year() == self.0.year() {
            true => format!("{day} {}", time.strftime("%H:%M")),
            false => day,
        }
    }

    /// `Yesterday`, `Monday`, `12 December`: a day without its hour.
    pub fn just_day(&self, time: Timestamp) -> String {
        let time = self.local(time);
        match self.days_ago(time.date()) {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            2..=6 => time.strftime("%A").to_string(),
            _ => self.plain_day(time.date()),
        }
    }

    /// `6 days`, `1 day`, `less than a day`: how long until then.
    pub fn until(&self, time: Timestamp) -> String {
        let seconds = time.as_second() - self.0.timestamp().as_second();
        match seconds / 86_400 {
            _ if seconds <= 0 => "soon".into(),
            0 => "less than a day".into(),
            days => counted(days as u64, "day", "days"),
        }
    }

    fn plain_day(&self, date: Date) -> String {
        let this_year = date.year() == self.0.year();
        date.strftime(if this_year { "%-d %B" } else { "%-d %B %Y" })
            .to_string()
    }

    /// Negative for the future: a clock can be wrong, and a file can come from a computer in another time.
    fn days_ago(&self, date: Date) -> i32 {
        date.until(self.0.date())
            .map_or(i32::MAX, |span| span.get_days())
    }
}

/// `a`, `a and b`, `a, b and c`, `a, b and 3 more`: at most four names, because a sentence has to end.
pub fn names<S: AsRef<str>>(all: &[S]) -> String {
    let all: Vec<&str> = all.iter().map(AsRef::as_ref).collect();
    match all.as_slice() {
        [] => String::new(),
        [one] => (*one).into(),
        [most @ .., last] if all.len() <= 4 => format!("{} and {last}", most.join(", ")),
        [a, b, c, rest @ ..] => format!("{a}, {b}, {c} and {} more", rest.len()),
        _ => all.join(", "),
    }
}

/// `Scratch`, or `3 items` for several.
pub fn those<S: AsRef<str>>(all: &[S]) -> String {
    match all {
        [one] => one.as_ref().into(),
        all => items(all.len() as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Now {
        Now::is("2026-12-24T14:05:00+01:00[Europe/Berlin]").unwrap()
    }

    #[test]
    fn sizes_are_those_of_the_mock() {
        let all = [
            (0, "0 KB"),
            (1, "1 KB"),
            (3_000, "3 KB"),
            (48_000, "48 KB"),
            (999_000, "999 KB"),
            (999_001, "999 KB"),
            (999_600, "1.0 MB"),
            (2_100_000, "2.1 MB"),
            (6_200_000, "6.2 MB"),
            (9_960_000, "10 MB"),
            (81_000_000, "81 MB"),
            (999_600_000, "1.0 GB"),
            (1_100_000_000, "1.1 GB"),
            (u64::MAX, "18447 PB"),
        ];
        for (bytes, words) in all {
            assert_eq!(size(bytes), words, "{bytes}");
        }
    }

    #[test]
    fn days_are_those_of_the_mock() {
        let now = now();
        let at = |text: &str| text.parse::<Timestamp>().unwrap().as_second();
        assert_eq!(now.day(at("2026-12-24T13:20:00+01:00")), "Today 13:20");
        assert_eq!(now.day(at("2026-12-23T23:59:00+01:00")), "Yesterday");
        assert_eq!(now.day(at("2026-12-02T09:00:00+01:00")), "2 December");
        assert_eq!(now.day(at("2025-12-02T09:00:00+01:00")), "2 December 2025");
        // From the future, but not wrong.
        assert_eq!(now.day(at("2026-12-25T09:00:00+01:00")), "25 December");
        assert_eq!(now.day(i64::MAX), "");
    }

    #[test]
    fn versions_say_the_hour() {
        let now = now();
        let at = |text: &str| now.moment(text.parse().unwrap());
        assert_eq!(at("2026-12-24T11:06:00+01:00"), "Today 11:06");
        assert_eq!(at("2026-12-21T18:40:00+01:00"), "Monday 18:40");
        assert_eq!(at("2026-12-12T21:17:00+01:00"), "12 Dec 21:17");
        assert_eq!(at("2025-12-12T21:17:00+01:00"), "12 Dec 2025");
    }

    #[test]
    fn time_left_counts_down_to_soon() {
        let now = now();
        let until = |text: &str| now.until(text.parse().unwrap());
        assert_eq!(until("2026-12-30T14:06:00+01:00"), "6 days");
        assert_eq!(until("2026-12-25T15:00:00+01:00"), "1 day");
        assert_eq!(until("2026-12-24T15:00:00+01:00"), "less than a day");
        assert_eq!(until("2026-12-20T15:00:00+01:00"), "soon");
    }

    #[test]
    fn lists_end() {
        assert_eq!(names(&["a"]), "a");
        assert_eq!(names(&["a", "b"]), "a and b");
        assert_eq!(names(&["a", "b", "c", "d"]), "a, b, c and d");
        assert_eq!(names(&["a", "b", "c", "d", "e"]), "a, b, c and 2 more");
        assert_eq!(items(3204), "3,204 items");
        assert_eq!(selected([]), None);
        let some = |sizes: &[Option<u64>]| selected(sizes.iter().copied()).unwrap();
        assert_eq!(some(&[Some(3_000)]), "1 item selected, 3 KB");
        assert_eq!(some(&[Some(3_000), None]), "2 items selected");
        assert_eq!(number(1_000_000), "1,000,000");
    }
}
