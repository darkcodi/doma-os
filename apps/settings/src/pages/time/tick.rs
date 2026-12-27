//! One wake-up a minute while the page is open, and one whenever somebody sets the clock.

use jiff::Timestamp;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::OwnedFd;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// Tells at the beginning of every minute, until it is dropped.
pub async fn minutes(tell: impl Fn()) {
    if let Err(e) = ring(&tell, next_minute).await {
        tracing::error!("the time in Control Panel stands still, because there is no timer: {e}");
    }
}

/// Every zone begins its minutes at the same moment.
fn next_minute(now: Timestamp) -> i64 {
    (now.as_second().div_euclid(60) + 1) * 60
}

async fn ring(tell: &impl Fn(), next: impl Fn(Timestamp) -> i64) -> std::io::Result<()> {
    // On the clock on the wall: unlike a wait of some seconds, it is right after the computer has slept.
    let flags = TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC;
    let timer: OwnedFd = timerfd_create(TimerfdClockId::Realtime, flags)?;
    // SAFETY: the timer owns its descriptor. It is the same one for as long as it exists, and it moves into the `AsyncFd`, which
    // lets go of it before it drops it.
    let timer = unsafe { AsyncFd::register_with_interest(timer, Interest::READABLE) };
    let timer = timer.map_err(std::io::Error::from)?;
    loop {
        let zero = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let at = Itimerspec {
            it_interval: zero,
            it_value: Timespec {
                tv_sec: next(Timestamp::now()),
                tv_nsec: 0,
            },
        };
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        timerfd_settime(timer.get_ref(), flags, &at)?;
        loop {
            let mut ready = timer.readable().await?;
            let mut count = [0u8; 8];
            // An error says that the clock was set.
            let read = ready.try_io(|timer| Ok(rustix::io::read(timer.get_ref(), &mut count)?));
            if read.is_ok() {
                break;
            }
        }
        tell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn it_rings_again_and_again() {
        let (tell, mut told) = mpsc::unbounded_channel();
        // A second instead of a minute, so that nobody has to wait for one.
        let ringing = tokio::spawn(async move {
            let tell = move || {
                let _ = tell.send(Timestamp::now());
            };
            ring(&tell, |now| now.as_second() + 1).await
        });
        let mut next = async || {
            let next = tokio::time::timeout(Duration::from_secs(10), told.recv()).await;
            next.expect("it rings in time").expect("it goes on")
        };
        let (first, second) = (next().await, next().await);
        assert!(second.as_second() > first.as_second());
        ringing.abort();
    }

    #[test]
    fn a_minute_begins_when_its_seconds_are_over() {
        let next = |now: &str| {
            let at = next_minute(now.parse().unwrap());
            Timestamp::from_second(at).unwrap().to_string()
        };
        assert_eq!(next("2026-12-24T13:05:00.5Z"), "2026-12-24T13:06:00Z");
        assert_eq!(next("2026-12-24T23:59:59.9Z"), "2026-12-25T00:00:00Z");
    }
}
