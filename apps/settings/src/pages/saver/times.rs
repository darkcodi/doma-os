//! What happens when nobody is there, and in which order.

use doma_profile::{Away, AwayOnBattery, Minutes};

/// After how many minutes each of the four things happens, while the computer is plugged in or while it isn't. `None` is
/// never.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    /// Always `None` if no screen saver is chosen.
    pub picture: Option<u32>,
    pub password: Option<u32>,
    pub off: Option<u32>,
    pub sleep: Option<u32>,
}

/// What one sees of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Desktop,
    Saver,
    /// The dialog that asks for the password, without a picture over it.
    SignIn,
    Off,
    Asleep,
}

pub fn number(minutes: Minutes) -> Option<u32> {
    match minutes {
        Minutes::After(minutes) => Some(minutes),
        Minutes::Never => None,
    }
}

impl Times {
    pub fn plugged_in(away: &Away) -> Times {
        Times {
            picture: number(away.picture),
            password: number(away.password),
            off: number(away.displays_off),
            sleep: number(away.sleep),
        }
    }

    pub fn on_battery(away: &AwayOnBattery) -> Times {
        Times {
            picture: number(away.picture),
            password: number(away.password),
            off: number(away.displays_off),
            sleep: number(away.sleep),
        }
    }

    /// What is on the display after this many minutes. What comes later covers what was there: a display that is off shows no
    /// picture any more, and a computer that sleeps shows nothing.
    fn at(&self, minute: u32) -> Seen {
        let is_over = |after: Option<u32>| after.is_some_and(|after| after <= minute);
        if is_over(self.sleep) {
            Seen::Asleep
        } else if is_over(self.off) {
            Seen::Off
        } else if is_over(self.picture) {
            Seen::Saver
        } else if is_over(self.password) {
            Seen::SignIn
        } else {
            Seen::Desktop
        }
    }

    /// What one sees, and from which minute on.
    pub fn seen(&self) -> Vec<(u32, Seen)> {
        let moments = [self.picture, self.password, self.off, self.sleep];
        let mut minutes: Vec<u32> = [Some(0)].into_iter().chain(moments).flatten().collect();
        minutes.sort_unstable();
        let mut seen: Vec<_> = minutes.iter().map(|at| (*at, self.at(*at))).collect();
        seen.dedup_by_key(|(_, seen)| *seen);
        seen
    }

    /// From when on nobody gets in without the password. `after_sleep`: a computer that has slept asks for it, too. Only one that
    /// never needs a password doesn't, whether it is plugged in or not.
    pub fn locks(&self, after_sleep: bool) -> Option<u32> {
        let sleep = self.sleep.filter(|_| after_sleep);
        [self.password, sleep].into_iter().flatten().min()
    }

    /// The screen saver is chosen, and nobody ever sees it here.
    pub fn hides_picture(&self) -> bool {
        self.picture.is_some() && self.seen().iter().all(|(_, seen)| *seen != Seen::Saver)
    }
}

/// As short as on a clock: `5 min`, `1 hour`, `90 min`.
pub fn short(minutes: u32) -> String {
    match minutes {
        60 => "1 hour".into(),
        minutes if minutes >= 60 && minutes % 60 == 0 => format!("{} hours", minutes / 60),
        minutes => format!("{minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times([picture, password, off, sleep]: [u32; 4]) -> Times {
        let some = |minutes: u32| (minutes > 0).then_some(minutes);
        Times {
            picture: some(picture),
            password: some(password),
            off: some(off),
            sleep: some(sleep),
        }
    }

    /// `Desktop, 5 Saver, 15 Off; 10`: what one sees, and from when on the password is needed.
    fn told(times: Times) -> String {
        let seen: Vec<String> = times
            .seen()
            .iter()
            .map(|(at, seen)| match at {
                0 => format!("{seen:?}"),
                at => format!("{at} {seen:?}"),
            })
            .collect();
        let locks = times.locks(times.password.is_some());
        let locks = locks.map_or("never".into(), |at| at.to_string());
        format!("{}; {locks}", seen.join(", "))
    }

    /// The minutes are those of the picture, the password, the display and the sleep.
    #[test]
    fn every_order_of_the_four_moments() {
        for (minutes, expected) in [
            ([1, 2, 3, 4], "Desktop, 1 Saver, 3 Off, 4 Asleep; 2"),
            ([1, 2, 4, 3], "Desktop, 1 Saver, 3 Asleep; 2"),
            ([1, 3, 2, 4], "Desktop, 1 Saver, 2 Off, 4 Asleep; 3"),
            ([1, 4, 2, 3], "Desktop, 1 Saver, 2 Off, 3 Asleep; 3"),
            ([1, 3, 4, 2], "Desktop, 1 Saver, 2 Asleep; 2"),
            ([1, 4, 3, 2], "Desktop, 1 Saver, 2 Asleep; 2"),
            (
                [2, 1, 3, 4],
                "Desktop, 1 SignIn, 2 Saver, 3 Off, 4 Asleep; 1",
            ),
            ([2, 1, 4, 3], "Desktop, 1 SignIn, 2 Saver, 3 Asleep; 1"),
            ([3, 1, 2, 4], "Desktop, 1 SignIn, 2 Off, 4 Asleep; 1"),
            ([4, 1, 2, 3], "Desktop, 1 SignIn, 2 Off, 3 Asleep; 1"),
            ([3, 1, 4, 2], "Desktop, 1 SignIn, 2 Asleep; 1"),
            ([4, 1, 3, 2], "Desktop, 1 SignIn, 2 Asleep; 1"),
            ([2, 3, 1, 4], "Desktop, 1 Off, 4 Asleep; 3"),
            ([2, 4, 1, 3], "Desktop, 1 Off, 3 Asleep; 3"),
            ([3, 2, 1, 4], "Desktop, 1 Off, 4 Asleep; 2"),
            ([4, 2, 1, 3], "Desktop, 1 Off, 3 Asleep; 2"),
            ([3, 4, 1, 2], "Desktop, 1 Off, 2 Asleep; 2"),
            ([4, 3, 1, 2], "Desktop, 1 Off, 2 Asleep; 2"),
            ([2, 3, 4, 1], "Desktop, 1 Asleep; 1"),
            ([2, 4, 3, 1], "Desktop, 1 Asleep; 1"),
            ([3, 2, 4, 1], "Desktop, 1 Asleep; 1"),
            ([4, 2, 3, 1], "Desktop, 1 Asleep; 1"),
            ([3, 4, 2, 1], "Desktop, 1 Asleep; 1"),
            ([4, 3, 2, 1], "Desktop, 1 Asleep; 1"),
        ] {
            assert_eq!(told(times(minutes)), expected, "{minutes:?}");
        }
    }

    #[test]
    fn what_never_happens_and_what_happens_at_once() {
        for (minutes, expected) in [
            ([0, 0, 0, 0], "Desktop; never"),
            // As it is at first, plugged in and on battery.
            ([5, 10, 15, 0], "Desktop, 5 Saver, 15 Off; 10"),
            ([5, 10, 10, 20], "Desktop, 5 Saver, 10 Off, 20 Asleep; 10"),
            // Without a password, nothing locks before sleep either.
            ([5, 0, 15, 20], "Desktop, 5 Saver, 15 Off, 20 Asleep; never"),
            ([0, 10, 15, 0], "Desktop, 10 SignIn, 15 Off; 10"),
            // In the same minute, the picture lies over the dialog, and the dark over both.
            ([5, 5, 0, 0], "Desktop, 5 Saver; 5"),
            ([5, 5, 5, 0], "Desktop, 5 Off; 5"),
            ([5, 5, 5, 5], "Desktop, 5 Asleep; 5"),
        ] {
            assert_eq!(told(times(minutes)), expected, "{minutes:?}");
        }
    }

    #[test]
    fn a_picture_that_comes_too_late_is_noticed() {
        assert!(times([5, 10, 3, 30]).hides_picture());
        assert!(times([5, 10, 5, 0]).hides_picture());
        assert!(times([5, 10, 0, 2]).hides_picture());
        assert!(!times([5, 10, 6, 0]).hides_picture());
        assert!(!times([0, 10, 3, 0]).hides_picture(), "none is chosen");
    }

    #[test]
    fn minutes_are_short() {
        assert_eq!(
            [1, 59, 60, 90, 120, 1440].map(short),
            ["1 min", "59 min", "1 hour", "90 min", "2 hours", "24 hours"]
        );
    }
}
