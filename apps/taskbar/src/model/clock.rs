//! The clock, and the month behind it.

use jiff::civil::Date;
use jiff::{RoundMode, ToSpan, Unit, ZonedDateTime, ZonedDateTimeRound};

/// `14:05`.
pub fn time(now: &ZonedDateTime) -> String {
    now.strftime("%H:%M").to_string()
}

/// `24 Dec`.
pub fn day(now: &ZonedDateTime) -> String {
    now.strftime("%-d %b").to_string()
}

/// `Thursday, 24 December 2026`.
pub fn date(now: &ZonedDateTime) -> String {
    now.strftime("%A, %-d %B %Y").to_string()
}

/// How long ago something was, as short as it can be said: `14:05`, `Yesterday`, `Monday`, `24 December`.
pub fn when(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let days = then
        .date()
        .until((Unit::Day, now.date()))
        .map_or(0, |span| span.get_days());
    match days {
        ..=0 => time(then),
        1 => "Yesterday".into(),
        2..=6 => then.strftime("%A").to_string(),
        _ => then.strftime("%-d %B").to_string(),
    }
}

/// When something will be: `15:05`, `tomorrow, 14:05`, `Monday, 00:30`.
pub fn ahead(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let clock = time(then);
    let span = now.date().until((Unit::Day, then.date()));
    match span.map_or(0, |span| span.get_days()) {
        ..=0 => clock,
        1 => format!("tomorrow, {clock}"),
        _ => then.strftime("%A, %H:%M").to_string(),
    }
}

/// The month being browsed lives only as long as the popup. Without a choice it follows the clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Calendar {
    first: Option<Date>,
}

impl Calendar {
    /// Only the arrows and the date link stay in the calendar. The command below goes to Control Panel.
    pub fn browse(&mut self, now: &ZonedDateTime, id: &str) -> bool {
        let by = match id {
            "taskbar.clock.previous" => (-1).month(),
            "taskbar.clock.next" => 1.month(),
            "taskbar.date" => {
                self.first = None;
                return true;
            }
            _ => return false,
        };
        let current = now.date().first_of_month();
        if let Ok(first) = self.first.unwrap_or(current).checked_add(by) {
            self.first = (first != current).then_some(first);
        }
        true
    }
}

/// The month in view, in weeks that begin on Monday.
#[derive(Debug, Clone, PartialEq)]
pub struct Month {
    pub title: String,
    /// Today's full date, even when another month is in view.
    pub date: String,
    /// Days of the month. The first and the last week have empty places.
    pub weeks: Vec<[Option<i8>; 7]>,
    pub today: Option<i8>,
}

pub const WEEKDAYS: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];

pub fn month(now: &ZonedDateTime, calendar: Calendar) -> Month {
    let current = now.date().first_of_month();
    let first = calendar.first.unwrap_or(current);
    let before = usize::from(first.weekday().to_monday_zero_offset().unsigned_abs());
    let mut weeks = vec![[None; 7]];
    for day in 1..=first.days_in_month() {
        let place = before + usize::try_from(day).unwrap_or(1) - 1;
        if place / 7 == weeks.len() {
            weeks.push([None; 7]);
        }
        weeks[place / 7][place % 7] = Some(day);
    }
    Month {
        title: first.strftime("%B %Y").to_string(),
        date: date(now),
        weeks,
        today: (first == current).then_some(now.day()),
    }
}

/// The moment at which the clock shows something else.
pub fn next_minute(now: &ZonedDateTime) -> ZonedDateTime {
    now.round(
        ZonedDateTimeRound::new()
            .smallest(Unit::Minute)
            .mode(RoundMode::Trunc),
    )
    .and_then(|minute| minute.checked_add(1.minute()))
    // Only at the end of time, or with a broken time zone.
    .unwrap_or_else(|_| now.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    #[test]
    fn says_the_time_and_the_date_as_the_mock_does() {
        let now = at("2026-12-24T14:05:59+01:00[Europe/Berlin]");
        assert_eq!(time(&now), "14:05");
        assert_eq!(date(&now), "Thursday, 24 December 2026");
        assert_eq!(time(&at("2026-01-02T03:04:00[UTC]")), "03:04");
        assert_eq!(
            date(&at("2026-01-02T03:04:00[UTC]")),
            "Friday, 2 January 2026"
        );
    }

    #[test]
    fn a_month_begins_on_its_weekday() {
        let calendar = Calendar::default();
        let december = month(&at("2026-12-24T14:05:00[UTC]"), calendar);
        assert_eq!(december.today, Some(24));
        assert_eq!(december.weeks.len(), 5);
        assert_eq!(
            december.weeks[0],
            [None, Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)]
        );
        assert_eq!(december.weeks[4][3], Some(31));
        assert_eq!(december.weeks[4][4], None);
        // Four full weeks, and six begun ones.
        assert_eq!(
            month(&at("2027-02-10T00:00:00[UTC]"), calendar).weeks.len(),
            4
        );
        assert_eq!(
            month(&at("2026-08-10T00:00:00[UTC]"), calendar).weeks.len(),
            6
        );
    }

    #[test]
    fn the_calendar_can_show_a_leap_day_from_the_end_of_march() {
        let now = at("2028-03-31T14:05:00[UTC]");
        let mut calendar = Calendar::default();
        assert!(calendar.browse(&now, "taskbar.clock.previous"));
        let february = month(&now, calendar);
        assert_eq!(february.title, "February 2028");
        assert_eq!(february.weeks[4][1], Some(29));
        assert_eq!(february.weeks[4][2], None);
        assert_eq!(february.today, None);
        assert!(calendar.browse(&now, "taskbar.clock.next"));
        assert_eq!(month(&now, calendar).today, Some(31));
    }

    #[test]
    fn the_next_minute_is_never_the_present_one() {
        for (now, next) in [
            ("2026-12-24T14:05:00[UTC]", "2026-12-24T14:06:00[UTC]"),
            ("2026-12-24T14:05:59.999[UTC]", "2026-12-24T14:06:00[UTC]"),
            ("2026-12-31T23:59:30[UTC]", "2027-01-01T00:00:00[UTC]"),
            // The clocks go back at three.
            (
                "2026-10-25T02:59:30+02:00[Europe/Berlin]",
                "2026-10-25T02:00:00+01:00[Europe/Berlin]",
            ),
        ] {
            assert_eq!(next_minute(&at(now)), at(next), "{now}");
        }
    }

    #[test]
    fn says_when_something_was() {
        let now = at("2026-12-24T14:05:00[UTC]");
        for (then, words) in [
            ("2026-12-24T09:12:00[UTC]", "09:12"),
            ("2026-12-23T23:59:00[UTC]", "Yesterday"),
            ("2026-12-21T10:00:00[UTC]", "Monday"),
            ("2026-12-17T10:00:00[UTC]", "17 December"),
            // The clock was set back since.
            ("2026-12-25T10:00:00[UTC]", "10:00"),
        ] {
            assert_eq!(when(&at(then), &now), words, "{then}");
        }
    }
}
