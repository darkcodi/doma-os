//! When a picture was really on the screen, and when the computer slept.

use std::{os::fd::OwnedFd, time::Duration};

use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, clock_gettime,
    timerfd_create, timerfd_settime,
};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};

use crate::state::State;

/// Remembers when the last picture came.
///
/// A display of a virtual machine has no beam that goes from top to bottom, and its driver may say at once that a picture is on
/// the screen. Without a rhythm of its own, the compositor would then draw as fast as it can.
#[derive(Debug, Default)]
pub struct Rhythm {
    last: Option<Duration>,
}

impl Rhythm {
    /// How long a picture that is said to be there at `time` came too early.
    pub fn early(&self, time: Duration, refresh: Duration) -> Option<Duration> {
        let since = time.saturating_sub(self.last?);
        let left = refresh.saturating_sub(since);
        // Real displays are never exact.
        (left > refresh / 2).then_some(left)
    }

    pub fn shown(&mut self, time: Duration) {
        self.last = Some(time);
    }
}

fn clock(id: ClockId) -> Duration {
    Duration::try_from(clock_gettime(id)).unwrap_or_default()
}

/// How long the computer has slept since it was started.
fn slept() -> Duration {
    clock(ClockId::Boottime).saturating_sub(clock(ClockId::Monotonic))
}

/// Calls `woken` after the computer slept. The kernel tells, so nothing has to look at a clock: it cancels a timer that is never
/// due whenever the time of day jumps, and waking up is such a jump.
pub fn on_waking(
    state: &State,
    mut woken: impl FnMut(&mut State) + 'static,
) -> Result<smithay::reexports::calloop::RegistrationToken, String> {
    let timer = timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
    )
    .map_err(|error| error.to_string())?;
    let never = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            // The year 2255.
            tv_sec: 9_000_000_000,
            tv_nsec: 0,
        },
    };
    timerfd_settime(
        &timer,
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        &never,
    )
    .map_err(|error| error.to_string())?;
    let mut before = slept();
    let source = Generic::new(timer, Interest::READ, Mode::Level);
    state
        .loop_handle
        .insert_source(source, move |_, timer, state| {
            let timer: &OwnedFd = timer.as_ref();
            // Fails with "canceled", and that is the news.
            let _ = rustix::io::read(timer, &mut [0_u8; 8]);
            let now = slept();
            // Setting the clock isn't sleeping.
            if now.saturating_sub(before) > Duration::from_millis(100) {
                before = now;
                woken(state);
            }
            Ok(PostAction::Continue)
        })
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: Duration = Duration::from_millis(10);

    fn at(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn a_driver_that_answers_at_once_is_slowed_down() {
        let mut rhythm = Rhythm::default();
        assert_eq!(rhythm.early(at(1000), REFRESH), None);
        rhythm.shown(at(1000));
        assert_eq!(rhythm.early(at(1000), REFRESH), Some(at(10)));
        assert_eq!(rhythm.early(at(1001), REFRESH), Some(at(9)));
    }

    #[test]
    fn a_real_display_is_believed() {
        let mut rhythm = Rhythm::default();
        rhythm.shown(at(1000));
        for time in [1005, 1009, 1010, 1011, 9000] {
            assert_eq!(rhythm.early(at(time), REFRESH), None, "{time}");
        }
        // A clock that goes backwards doesn't hold anything up for longer than one picture.
        assert!(rhythm.early(at(10), REFRESH).unwrap() <= REFRESH);
    }
}
