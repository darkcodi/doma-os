//! When nobody is there: which moment comes next, and what has happened already.
//!
//! ```text
//! last touch ──────► picture ──────► password ──────► displays off ──────► sleep
//!      ▲                                                                     │
//!      └──────────────────────── a movement or a key ◄──────────────────────┘
//! ```
//!
//! There are four moments, and each comes so long after the last touch. A fifth one is only for a session that is locked: the dialog for
//! the password goes away again if nobody uses it, [`Moment::PictureAgain`]. They don't know of each other, so they can come in any
//! order, and each of them can be missing. **There is one clock and one timer,** which is set for the next moment and for
//! nothing else. Without a moment to come there is no timer.
//!
//! Each of them comes once. **Only sleep comes again,** because it can fail: a driver refuses, or a mouse moves in the last
//! moment. Then a laptop would run until its battery is empty. So it is time again once nobody has been there for twice as long,
//! and after [`TRIES`] it stays awake until somebody comes.
//!
//! This file only counts. What a moment does to the session is in [`crate::desktop`] (`nobody.rs`), and who may open the
//! session again is in its `lock.rs`.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// What happens when nobody is there. If two are due at once, they come in this order: **whatever hides or locks the session
/// goes before everything else.**
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moment {
    /// From now on, nobody gets in without the password.
    Password,
    /// The picture covers the displays.
    Picture,
    DisplaysOff,
    /// The picture comes back in front of the dialog for the password. Whoever has brought that up has gone again.
    PictureAgain,
    /// The computer may sleep.
    Sleep,
}

const ALL: [Moment; 5] = [
    Moment::Password,
    Moment::Picture,
    Moment::DisplaysOff,
    Moment::PictureAgain,
    Moment::Sleep,
];

/// How long the dialog for the password stays without a key or the mouse. Nobody types slower than that.
const DIALOG: Duration = Duration::from_secs(30);

/// How often the computer is sent to sleep before somebody comes. After 30 minutes, for example, and if it is still awake then,
/// after 60, 120 and 240.
const TRIES: u32 = 4;

/// How long after the last touch each moment comes. `None`: never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Times {
    pub picture: Option<Duration>,
    pub password: Option<Duration>,
    pub displays_off: Option<Duration>,
    pub sleep: Option<Duration>,
}

impl Times {
    fn of(&self, moment: Moment) -> Option<Duration> {
        match moment {
            Moment::Password => self.password,
            Moment::Picture => self.picture,
            Moment::DisplaysOff => self.displays_off,
            Moment::Sleep => self.sleep,
            Moment::PictureAgain => Some(DIALOG),
        }
    }
}

/// What keeps the computer awake at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    /// Nothing happens, as during a video.
    pub everything: bool,
    /// All but sleeping happens, as with music.
    pub sleep: bool,
}

/// See the [module documentation](self). Times are those of a clock that only goes forward, also while the computer sleeps.
#[derive(Debug, Clone, Default)]
pub struct Away {
    times: Times,
    held: Held,
    /// The session is locked, so there is a dialog for the password.
    locked: bool,
    /// Since when nobody has been there, and nothing has kept the computer awake.
    since: Duration,
    /// The same for sleeping, which has reasons of its own to wait.
    sleep_since: Duration,
    /// What has happened since the last touch. Sleep is counted in `tries`.
    passed: Vec<Moment>,
    /// How often it was time to sleep. A computer that has slept begins again, see [`Away::touch`].
    tries: u32,
}

impl Away {
    pub fn has_passed(&self, moment: Moment) -> bool {
        self.passed.contains(&moment)
    }

    fn due(&self, moment: Moment) -> Option<Duration> {
        let (held, since) = match moment {
            Moment::Sleep => (self.held.everything || self.held.sleep, self.sleep_since),
            _ => (self.held.everything, self.since),
        };
        let has_no_dialog = moment == Moment::PictureAgain && !self.locked;
        if held || has_no_dialog || self.has_passed(moment) {
            return None;
        }
        let after = self.times.of(moment)?;
        let after = match moment {
            Moment::Sleep if self.tries >= TRIES => return None,
            Moment::Sleep => after.saturating_mul(1 << self.tries),
            _ => after,
        };
        Some(since.saturating_add(after))
    }

    /// The session is locked from now on, or isn't any more.
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }

    /// This moment has come by now, before its time: somebody wants it.
    pub fn pass(&mut self, moment: Moment) {
        if !self.has_passed(moment) {
            self.passed.push(moment);
        }
    }

    /// It came before its time, and nobody wants that any more. It comes when it is due.
    pub fn take_back(&mut self, moment: Moment) {
        self.passed.retain(|passed| *passed != moment);
    }

    /// Whether this moment comes at all.
    pub fn has(&self, moment: Moment) -> bool {
        self.times.of(moment).is_some()
    }

    /// When the next moment comes. This is what the timer is set for.
    pub fn next(&self) -> Option<Duration> {
        ALL.into_iter().filter_map(|moment| self.due(moment)).min()
    }

    /// The moments that have come by now.
    pub fn take_due(&mut self, now: Duration) -> Vec<Moment> {
        let is_due = |moment: &Moment| self.due(*moment).is_some_and(|due| due <= now);
        let due: Vec<Moment> = ALL.into_iter().filter(is_due).collect();
        let once = due.iter().filter(|moment| **moment != Moment::Sleep);
        self.passed.extend(once);
        // One that comes late counts for all that it has missed.
        while self.due(Moment::Sleep).is_some_and(|due| due <= now) {
            self.tries += 1;
        }
        due
    }

    /// Somebody is there. Everything counts from now on.
    pub fn touch(&mut self, now: Duration) {
        self.passed.clear();
        self.tries = 0;
        self.since = now;
        self.sleep_since = now;
    }

    /// Other times, because the profile or the plug is different. They count from the last touch, too, so something can be due
    /// at once. What has happened already isn't taken back: only a touch does that.
    pub fn set_times(&mut self, times: Times) {
        self.times = times;
    }

    /// Something begins or ends to keep the computer awake. After its end everything counts from there: whoever has watched a
    /// video was there until then.
    pub fn hold(&mut self, held: Held, now: Duration) {
        let before = std::mem::replace(&mut self.held, held);
        if before.everything && !held.everything {
            self.since = now;
        }
        let slept_before = before.everything || before.sleep;
        let sleeps = !(held.everything || held.sleep);
        if slept_before && sleeps {
            self.sleep_since = now;
        }
        if !sleeps {
            // It may have been due, and this was in the way. Then it is due again afterwards.
            self.tries = 0;
        }
    }
}

/// The time since the computer was started, and the hours that it slept are in there. Timers go by one that stands still
/// meanwhile, so they come too late after that.
pub(crate) fn clock() -> Duration {
    read(ClockId::Boottime)
}

/// How long the computer has slept since it was started.
pub(crate) fn slept() -> Duration {
    clock().saturating_sub(read(ClockId::Monotonic))
}

fn read(clock: ClockId) -> Duration {
    Duration::try_from(clock_gettime(clock)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Moment::*;

    fn minutes(minutes: u64) -> Duration {
        Duration::from_secs(60 * minutes)
    }

    fn times([picture, password, displays_off, sleep]: [u64; 4]) -> Times {
        let time = |time: u64| (time > 0).then(|| minutes(time));
        Times {
            picture: time(picture),
            password: time(password),
            displays_off: time(displays_off),
            sleep: time(sleep),
        }
    }

    /// Everything that happens if nobody comes, with the minute. Of the times to sleep only the first one.
    fn all(away: &mut Away) -> Vec<(u64, Moment)> {
        let mut all: Vec<(u64, Moment)> = Vec::new();
        while let Some(next) = away.next() {
            let due = away.take_due(next);
            assert!(!due.is_empty(), "the timer rang for nothing");
            for moment in due {
                if moment != Sleep || all.iter().all(|(_, before)| *before != Sleep) {
                    all.push((next.as_secs() / 60, moment));
                }
            }
        }
        all
    }

    fn after(order: [u64; 4]) -> Away {
        let mut away = Away::default();
        away.set_times(times(order));
        away
    }

    #[test]
    fn each_moment_comes_once_in_every_order() {
        for picture in 0..5 {
            for password in 0..5 {
                for displays_off in 0..5 {
                    for sleep in 0..5 {
                        let mut away = after([picture, password, displays_off, sleep]);
                        let mut wanted = vec![
                            (password, Password),
                            (picture, Picture),
                            (displays_off, DisplaysOff),
                            (sleep, Sleep),
                        ];
                        wanted.retain(|(minute, _)| *minute > 0);
                        // Among those of the same minute, locking goes first.
                        wanted.sort();
                        assert_eq!(all(&mut away), wanted);
                        assert_eq!(away.next(), None, "a timer goes on for nothing");
                    }
                }
            }
        }
    }

    #[test]
    fn a_computer_that_doesnt_fall_asleep_is_asked_a_few_times_more() {
        let mut away = after([5, 10, 15, 30]);
        away.take_due(minutes(15));
        for minute in [30, 60, 120, 240] {
            assert_eq!(away.next(), Some(minutes(minute)));
            assert_eq!(away.take_due(minutes(minute)), [Sleep]);
        }
        assert_eq!(away.next(), None, "it goes on forever");
        // Somebody was there, or it has slept after all.
        away.touch(minutes(1000));
        away.take_due(minutes(1015));
        assert_eq!(away.next(), Some(minutes(1030)));

        // One that comes late, or without any time between, doesn't come several times at once.
        assert_eq!(away.take_due(minutes(1100)), [Sleep]);
        assert_eq!(away.next(), Some(minutes(1120)));
        let mut away = Away::default();
        away.set_times(Times {
            sleep: Some(Duration::ZERO),
            ..Times::default()
        });
        assert_eq!(away.take_due(minutes(1)), [Sleep]);
        assert_eq!(away.next(), None);
    }

    #[test]
    fn without_times_there_is_no_timer() {
        let mut away = Away::default();
        away.touch(minutes(3));
        assert_eq!(away.next(), None);
        assert_eq!(away.take_due(minutes(1_000_000)), []);
    }

    #[test]
    fn a_touch_starts_everything_again() {
        let mut away = after([5, 10, 15, 30]);
        assert_eq!(away.take_due(minutes(12)), [Password, Picture]);
        assert!(away.has_passed(Picture));
        away.touch(minutes(12));
        assert!(!away.has_passed(Picture));
        assert_eq!(away.next(), Some(minutes(17)));
        assert_eq!(all(&mut away)[0], (17, Picture));
    }

    #[test]
    fn the_plug_counts_at_once() {
        let mut away = after([5, 10, 15, 0]);
        assert_eq!(away.take_due(minutes(20)).len(), 3);
        assert_eq!(away.next(), None);
        // On battery, the computer sleeps after 30 minutes: ten from now.
        away.set_times(times([5, 10, 15, 30]));
        assert_eq!(away.next(), Some(minutes(30)));
        // Plugged in again in the last moment.
        away.set_times(times([5, 10, 15, 0]));
        assert_eq!(away.next(), None);
        // After 40 minutes it is due at once. What has happened doesn't happen again.
        away.set_times(times([1, 2, 3, 30]));
        assert_eq!(away.take_due(minutes(40)), [Sleep]);
    }

    #[test]
    fn the_dialog_goes_away_again_if_nobody_uses_it() {
        let mut away = after([0, 0, 15, 0]);
        assert_eq!(
            all(&mut away),
            [(15, DisplaysOff)],
            "without a lock there is none"
        );
        away.set_locked(true);
        away.touch(minutes(20));
        assert_eq!(away.next(), Some(minutes(20) + DIALOG));
        assert_eq!(away.take_due(minutes(20) + DIALOG), [PictureAgain]);
        assert_eq!(all(&mut away), [(35, DisplaysOff)]);
        // Whoever locks the session wants the picture at once.
        away.touch(minutes(40));
        away.pass(PictureAgain);
        away.pass(PictureAgain);
        assert_eq!(away.next(), Some(minutes(55)));
    }

    #[test]
    fn a_longer_time_takes_nothing_back() {
        let mut away = after([5, 0, 0, 0]);
        assert_eq!(away.take_due(minutes(5)), [Picture]);
        away.set_times(times([20, 30, 0, 0]));
        assert!(away.has_passed(Picture));
        assert_eq!(all(&mut away), [(30, Password)]);
    }

    #[test]
    fn nothing_happens_during_a_video_and_everything_counts_from_its_end() {
        let mut away = after([5, 10, 15, 30]);
        let video = Held {
            everything: true,
            sleep: false,
        };
        away.hold(video, minutes(4));
        assert_eq!(away.next(), None);
        assert_eq!(away.take_due(minutes(100)), []);
        away.hold(Held::default(), minutes(100));
        assert_eq!(
            all(&mut away),
            [
                (105, Picture),
                (110, Password),
                (115, DisplaysOff),
                (130, Sleep)
            ]
        );
    }

    #[test]
    fn music_only_keeps_the_computer_from_sleeping() {
        let mut away = after([5, 10, 15, 30]);
        let music = Held {
            everything: false,
            sleep: true,
        };
        away.hold(music, minutes(1));
        assert_eq!(
            all(&mut away),
            [(5, Picture), (10, Password), (15, DisplaysOff)]
        );
        away.hold(Held::default(), minutes(60));
        assert_eq!(all(&mut away), [(90, Sleep)]);
    }

    #[test]
    fn a_video_that_ends_while_music_plays_still_keeps_it_from_sleeping() {
        let mut away = after([5, 0, 0, 30]);
        let both = Held {
            everything: true,
            sleep: true,
        };
        away.hold(both, minutes(1));
        let music = Held {
            everything: false,
            sleep: true,
        };
        away.hold(music, minutes(50));
        assert_eq!(all(&mut away), [(55, Picture)]);
        away.hold(Held::default(), minutes(70));
        assert_eq!(all(&mut away), [(100, Sleep)]);
    }
}
