//! The clock over the card, in words.

use doma_platform::region::{Region, SystemRegion};
use jiff::ZonedDateTime;
use std::time::Duration;

/// What the big clock shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clock {
    /// `14:05`
    pub time: String,
    /// `Thursday, 24 December`
    pub date: String,
    /// The minutes since midnight, for a picture that looks different in the evening.
    pub minutes: u16,
    /// The day of the year, from 1 on, and how many minutes this clock is ahead of the time of the world. The sun goes by them.
    pub day: u16,
    pub ahead: i32,
    /// `Europe/Berlin`
    pub zone: Option<String>,
}

impl Clock {
    pub fn at(now: &ZonedDateTime) -> Clock {
        Clock {
            time: now.strftime("%H:%M").to_string(),
            date: now.strftime("%A, %-d %B").to_string(),
            minutes: 60 * u16::from(now.hour().unsigned_abs())
                + u16::from(now.minute().unsigned_abs()),
            day: now.day_of_year().unsigned_abs(),
            ahead: now.offset().seconds() / 60,
            zone: now.time_zone().iana_name().map(str::to_owned),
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

/// Tells whenever the computer gets another time zone, so that the clock is right before the minute is over.
pub async fn listen(tell: impl Fn() + Send + 'static) {
    match zbus::Connection::system().await {
        Ok(bus) => follow(&SystemRegion::start(&bus), tell).await,
        Err(e) => tracing::info!(
            "There is no system bus, so another time zone only shows with the next minute: {e}"
        ),
    }
}

/// [`listen`], for any [`Region`].
pub async fn follow(region: &dyn Region, tell: impl Fn()) {
    let mut state = region.state();
    let mut zone = state.borrow_and_update().time_zone.clone();
    while state.changed().await.is_ok() {
        let now = state.borrow_and_update().time_zone.clone();
        if zone != now {
            zone = now;
            tell();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::region::FakeRegion;
    use std::cell::Cell;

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

    #[tokio::test]
    async fn another_time_zone_is_heard_and_nothing_else() {
        let region = FakeRegion::new();
        let heard = Cell::new(0);
        let follow = follow(&region, || heard.set(heard.get() + 1));
        tokio::pin!(follow);
        assert!(futures_util::poll!(&mut follow).is_pending());
        for (zone, language, times) in [
            ("Asia/Tokyo", "en_US.UTF-8", 1),
            // Only the language.
            ("Asia/Tokyo", "de_DE.UTF-8", 1),
            ("UTC", "de_DE.UTF-8", 2),
        ] {
            region.change(zone, language);
            assert!(futures_util::poll!(&mut follow).is_pending());
            assert_eq!(heard.get(), times, "{zone} {language}");
        }
    }

    #[test]
    fn it_wakes_up_once_a_minute_and_after_the_turn() {
        let wait = until_next_minute(&at("2026-12-24T14:05:00+01:00[Europe/Berlin]"));
        assert_eq!(wait, Duration::from_millis(60_020));
        let wait = until_next_minute(&at("2026-12-24T14:05:59.990+01:00[Europe/Berlin]"));
        assert_eq!(wait, Duration::from_millis(30));
    }
}
