//! The night light: from when to when the displays are warmer.
//!
//! The compositor knows no times of day. It hears a color from here when one of the two times has come, and nothing wakes up in
//! between.

use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use rustix::fs::inotify;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use serde::{Deserialize, Serialize};
use std::io;
use std::os::fd::OwnedFd;
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;

/// A night light that is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NightLight {
    /// In kelvin.
    pub warmth: u32,
    pub from: Time,
    pub to: Time,
}

impl NightLight {
    /// Reads `night-light` of the profile. `None` if it is off.
    pub fn parse(value: &serde_json::Value) -> Option<NightLight> {
        if !value.get("on")?.as_bool()? {
            return None;
        }
        let time = |key: &str| Time::strptime("%H:%M", value.get(key)?.as_str()?).ok();
        Some(NightLight {
            warmth: value.get("warmth")?.as_u64()?.try_into().ok()?,
            from: time("from")?,
            to: time("to")?,
        })
    }

    /// The warmth at this time, and when that changes. If both times are the same, it is always night.
    fn at(&self, now: &ZonedDateTime) -> (Option<u32>, Option<Timestamp>) {
        if self.from == self.to {
            return (Some(self.warmth), None);
        }
        let time = now.time();
        let night = if self.from < self.to {
            self.from <= time && time < self.to
        } else {
            self.from <= time || time < self.to
        };
        let next = [now.date(), now.date().saturating_add(1.day())]
            .iter()
            .flat_map(|date| [self.from, self.to].map(|time| date.to_datetime(time)))
            // On the day the clocks change, a time that is left out comes later instead.
            .filter_map(|time| time.to_zoned_datetime(now.time_zone().clone()).ok())
            .map(|time| time.timestamp())
            .filter(|time| *time > now.timestamp())
            .min();
        (night.then_some(self.warmth), next)
    }
}

/// The time at which the clock of a virtual screen stands still, in RFC 3339, with or without the name of a time zone.
pub fn fixed(clock: &str) -> Option<ZonedDateTime> {
    clock
        .parse()
        .or_else(|_| ZonedDateTime::strptime("%Y-%m-%dT%H:%M:%S%:z", clock))
        .ok()
}

/// Says how warm the displays have to be, every time that changes. They are ordinary at first. `clock` stands still if there is
/// one.
pub async fn follow(
    mut light: watch::Receiver<Option<NightLight>>,
    clock: Option<ZonedDateTime>,
    tell: impl Fn(Option<u32>),
) {
    let mut told = None;
    loop {
        let wanted = light.borrow_and_update().clone();
        // Before the time is read, so that nothing is missed in between.
        let alarm = if wanted.is_some() && clock.is_none() {
            Alarm::new()
                .inspect_err(|e| tracing::error!("the night light doesn't change by itself: {e}"))
                .ok()
        } else {
            None
        };
        let now = clock
            .clone()
            .unwrap_or_else(|| Timestamp::now().to_zoned_datetime(zone()));
        let (warmth, next) = wanted.map_or((None, None), |light| light.at(&now));
        if warmth != told {
            told = warmth;
            tell(warmth);
        }
        let change = async {
            match (&alarm, next) {
                (Some(alarm), Some(next)) => alarm.rings(next).await,
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = light.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            rang = change => {
                if let Err(e) = rang {
                    tracing::error!("the night light doesn't change by itself: {e}");
                    if light.changed().await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// The time zone that is set right now. jiff alone goes on using the last one for some minutes.
fn zone() -> TimeZone {
    if std::env::var_os("TZ").is_some() {
        return TimeZone::system();
    }
    let name = std::fs::read_link("/etc/localtime").ok();
    name.as_ref()
        .and_then(|path| path.to_str()?.rsplit_once("/zoneinfo/"))
        .and_then(|(_, name)| TimeZone::get(name).ok())
        .unwrap_or_else(TimeZone::system)
}

/// Rings at a time on the clock on the wall, which is right after the computer has slept, and also when somebody sets the clock
/// or changes the time zone. It is used once.
struct Alarm {
    timer: AsyncFd<OwnedFd>,
    zone: AsyncFd<OwnedFd>,
}

impl Alarm {
    fn new() -> io::Result<Alarm> {
        let timer = timerfd_create(
            TimerfdClockId::Realtime,
            TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
        )?;
        let zone = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)?;
        // The folder, because the file is a link that is replaced.
        let changes = inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::CREATE;
        inotify::add_watch(&zone, "/etc", changes)?;
        // SAFETY: each descriptor belongs to its `AsyncFd` from here on, which is the only one to close it.
        unsafe {
            Ok(Alarm {
                timer: AsyncFd::register(timer)?,
                zone: AsyncFd::register(zone)?,
            })
        }
    }

    async fn rings(&self, at: Timestamp) -> io::Result<()> {
        let nothing = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let time = Itimerspec {
            it_interval: nothing,
            it_value: Timespec {
                tv_sec: at.as_second(),
                ..nothing
            },
        };
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        timerfd_settime(self.timer.get_ref(), flags, &time)?;
        tokio::select! {
            ready = self.timer.readable() => ready.map(drop),
            ready = self.zone.readable() => ready.map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn light(from: &str, to: &str) -> NightLight {
        NightLight::parse(&json!({"on": true, "warmth": 3400, "from": from, "to": to})).unwrap()
    }

    fn at(light: &NightLight, now: &str) -> (bool, String) {
        let now: ZonedDateTime = format!("{now}[Europe/Berlin]").parse().unwrap();
        let (warmth, next) = light.at(&now);
        let next = next.map(|next| next.to_zoned_datetime(now.time_zone().clone()));
        let next = next.map(|next| next.strftime("%d. %H:%M").to_string());
        (warmth.is_some(), next.unwrap_or_default())
    }

    #[test]
    fn it_is_warm_from_one_time_to_the_other() {
        let night = light("20:00", "07:00");
        for (now, warm, next) in [
            ("2026-12-24T19:59:59", false, "24. 20:00"),
            ("2026-12-24T20:00:00", true, "25. 07:00"),
            ("2026-12-25T00:30:00", true, "25. 07:00"),
            ("2026-12-25T07:00:00", false, "25. 20:00"),
        ] {
            assert_eq!(at(&night, now), (warm, next.into()), "{now}");
        }
        let early = light("01:00", "05:00");
        assert_eq!(
            at(&early, "2026-12-24T06:00:00"),
            (false, "25. 01:00".into())
        );
        assert_eq!(
            at(&early, "2026-12-24T03:00:00"),
            (true, "24. 05:00".into())
        );
        assert_eq!(
            at(&light("20:00", "20:00"), "2026-12-24T03:00:00"),
            (true, "".into())
        );
        // There is no half past two on this day.
        let gap = light("20:00", "02:30");
        assert_eq!(at(&gap, "2026-03-29T01:00:00"), (true, "29. 03:30".into()));
    }

    #[test]
    fn what_is_off_or_strange_is_no_night_light() {
        for value in [
            json!(null),
            json!({"on": false, "warmth": 3400, "from": "20:00", "to": "07:00"}),
            json!({"on": true, "warmth": 3400, "from": "25:00", "to": "07:00"}),
            json!({"on": true, "warmth": -1, "from": "20:00", "to": "07:00"}),
        ] {
            assert_eq!(NightLight::parse(&value), None, "{value}");
        }
    }

    #[tokio::test]
    async fn an_alarm_rings_at_its_time() {
        let alarm = Alarm::new().unwrap();
        tokio::time::timeout(Duration::from_secs(5), alarm.rings(Timestamp::now()))
            .await
            .unwrap()
            .unwrap();
        let alarm = Alarm::new().unwrap();
        let far = "2100-01-01T00:00:00Z".parse().unwrap();
        let early = tokio::time::timeout(Duration::from_millis(50), alarm.rings(far)).await;
        assert!(early.is_err(), "nothing wakes up before");
    }

    #[tokio::test]
    async fn every_change_is_told_once() {
        let (set, wanted) = watch::channel(None);
        let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
        let clock = fixed("2026-12-24T21:00:00+01:00");
        assert!(clock.is_some());
        let task = tokio::spawn(follow(wanted, clock, move |warmth| {
            tell.send(warmth).unwrap()
        }));
        set.send_replace(Some(light("20:00", "07:00")));
        assert_eq!(told.recv().await, Some(Some(3400)));
        // Still night, so there is nothing to say.
        set.send_replace(Some(light("19:00", "07:00")));
        tokio::task::yield_now().await;
        set.send_replace(Some(light("22:00", "07:00")));
        assert_eq!(told.recv().await, Some(None));
        drop(set);
        task.await.unwrap();
        assert_eq!(told.recv().await, None);
    }
}
