//! The clock over the card, in words.

use jiff::ZonedDateTime;
use std::time::Duration;

/// What the big clock shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clock {
    /// `14:05`
    pub time: String,
    /// `Thursday, 24 December`
    pub date: String,
}

impl Clock {
    pub fn at(now: &ZonedDateTime) -> Clock {
        Clock {
            time: now.strftime("%H:%M").to_string(),
            date: now.strftime("%A, %-d %B").to_string(),
        }
    }
}

/// How long the clock stays right. Nothing has to wake up before that.
pub fn until_next_minute(now: &ZonedDateTime) -> Duration {
    let into =
        u64::from(now.second().unsigned_abs()) * 1000 + u64::from(now.millisecond().unsigned_abs());
    // A little late rather than a little early, which would need a second timer for the same minute.
    Duration::from_millis(60_000 - into.min(59_999) + 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    #[test]
    fn the_words_are_those_of_the_mock() {
        let clock = Clock::at(&at("2026-12-24T14:05:00+01:00[Europe/Berlin]"));
        assert_eq!(clock.time, "14:05");
        assert_eq!(clock.date, "Thursday, 24 December");
    }

    #[test]
    fn small_numbers_are_written_like_everywhere() {
        let clock = Clock::at(&at("2026-03-01T07:03:00+01:00[Europe/Berlin]"));
        assert_eq!(clock.time, "07:03");
        assert_eq!(clock.date, "Sunday, 1 March");
    }

    #[test]
    fn it_wakes_up_once_a_minute_and_after_the_turn() {
        let wait = until_next_minute(&at("2026-12-24T14:05:00+01:00[Europe/Berlin]"));
        assert_eq!(wait, Duration::from_millis(60_020));
        let wait = until_next_minute(&at("2026-12-24T14:05:59.990+01:00[Europe/Berlin]"));
        assert_eq!(wait, Duration::from_millis(30));
    }
}
