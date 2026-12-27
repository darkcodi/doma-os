//! One wake-up a minute, and one whenever somebody sets the clock.

use super::Tell;
use crate::model::News;
use crate::model::clock::next_minute;
use doma_platform::region::RegionState;
use doma_toolkit::{local_time, local_zone};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::OwnedFd;
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;

/// The time at which the clock stands still on a virtual screen, so that pictures repeat.
pub fn fixed(get: impl Fn(&str) -> Option<String>) -> Option<ZonedDateTime> {
    get("DOMA_SCREEN").filter(|name| !name.is_empty())?;
    parse(&get("DOMA_CLOCK")?)
}

/// RFC 3339, with or without the name of a time zone.
fn parse(text: &str) -> Option<ZonedDateTime> {
    text.parse()
        .or_else(|_| ZonedDateTime::strptime("%Y-%m-%dT%H:%M:%S%:z", text))
        .ok()
}

/// Says what time it is, now and at the beginning of every minute.
pub async fn follow(
    fixed: Option<ZonedDateTime>,
    mut region: watch::Receiver<RegionState>,
    tell: Tell,
) {
    if let Some(time) = fixed {
        tell(News::Time(time));
        return;
    }
    let timer = match Timer::new() {
        Ok(timer) => timer,
        Err(e) => {
            tracing::error!("the clock stands still, because there is no timer: {e}");
            tell(News::Time(local_time()));
            return;
        }
    };
    let mut region_there = true;
    loop {
        let zone = zone(region.borrow_and_update().time_zone.as_deref());
        let now = Timestamp::now().to_zoned_datetime(zone);
        // Before the owner sees it, so that the wait is never longer than a minute.
        if let Err(e) = timer.set(next_minute(&now).timestamp()) {
            tracing::error!("the clock stands still, because its timer can't be set: {e}");
            return;
        }
        tell(News::Time(now));
        tokio::select! {
            () = timer.rings() => {}
            changed = region.changed(), if region_there => region_there = changed.is_ok(),
        }
    }
}

fn zone(name: Option<&str>) -> TimeZone {
    name.and_then(|name| TimeZone::get(name).ok())
        .unwrap_or_else(local_zone)
}

/// A timer on the clock on the wall. Unlike a wait of some seconds, it is right after the computer has slept, and it says when
/// the clock is set.
struct Timer(AsyncFd<OwnedFd>);

impl Timer {
    fn new() -> std::io::Result<Timer> {
        let flags = TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC;
        let timer = timerfd_create(TimerfdClockId::Realtime, flags)?;
        Ok(Timer(super::readable(timer)?))
    }

    fn set(&self, at: Timestamp) -> std::io::Result<()> {
        let time = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec {
                tv_sec: at.as_second(),
                tv_nsec: at.subsec_nanosecond().into(),
            },
        };
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        timerfd_settime(self.0.get_ref(), flags, &time)?;
        Ok(())
    }

    /// Returns when the time has come, or when the clock was set.
    async fn rings(&self) {
        loop {
            let Ok(mut ready) = self.0.readable().await else {
                return;
            };
            let mut count = [0u8; 8];
            match ready.try_io(|timer| Ok(rustix::io::read(timer.get_ref(), &mut count)?)) {
                // An error says that the clock was set.
                Ok(_) => return,
                Err(_would_block) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc;

    #[test]
    fn the_clock_stands_still_only_on_a_virtual_screen() {
        let with = |screen: &'static str, clock: &'static str| {
            fixed(move |name| match name {
                "DOMA_SCREEN" => Some(screen.into()),
                "DOMA_CLOCK" => Some(clock.into()),
                _ => None,
            })
        };
        let time = |fixed: Option<ZonedDateTime>| fixed.map(|t| crate::model::clock::time(&t));
        assert_eq!(
            time(with("test", "2026-12-24T14:05:00+01:00")).as_deref(),
            Some("14:05")
        );
        assert_eq!(
            time(with("test", "2026-12-24T14:05:00+01:00[Europe/Berlin]")).as_deref(),
            Some("14:05")
        );
        assert_eq!(time(with("", "2026-12-24T14:05:00+01:00")), None);
        assert_eq!(time(with("test", "nonsense")), None);
    }

    #[tokio::test]
    async fn a_timer_rings_at_its_time() {
        let timer = Timer::new().unwrap();
        timer.set(Timestamp::now()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), timer.rings())
            .await
            .unwrap();
        timer.set("2100-01-01T00:00:00Z".parse().unwrap()).unwrap();
        let early = tokio::time::timeout(Duration::from_millis(50), timer.rings()).await;
        assert!(early.is_err(), "nothing wakes up before");
    }

    #[tokio::test]
    async fn another_time_zone_shows_at_once() {
        let (region, state) = watch::channel(RegionState {
            time_zone: Some("Etc/GMT-1".into()),
            ..RegionState::default()
        });
        let (send, mut heard) = mpsc::unbounded_channel();
        let tell: Tell = Arc::new(move |news| drop(send.send(news)));
        let task = tokio::spawn(follow(None, state, tell));
        let mut next = async || {
            let wait = tokio::time::timeout(Duration::from_secs(5), heard.recv());
            match wait.await.unwrap().unwrap() {
                News::Time(time) => time.offset().seconds() / 3600,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(next().await, 1);
        region.send_modify(|state| state.time_zone = Some("Etc/GMT-5".into()));
        // A minute may have ended in between.
        while next().await != 5 {}
        task.abort();
    }
}
