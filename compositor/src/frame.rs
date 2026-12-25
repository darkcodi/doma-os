//! When a display draws. No Smithay, no clock: whoever calls says what time it is.
//!
//! A display is at rest until something asks for a frame. After a drawing it waits for the tick, the moment the picture is on
//! the screen, and only remembers what is asked for in between. That is the whole rule: no program can cause more than one
//! drawing per refresh, and nothing happens at all while nobody asks.
//!
//! | Phase | Asked for a frame | Drawn | Tick |
//! | --- | --- | --- | --- |
//! | Rest | → Queued | | |
//! | Queued | | Something is on its way: → Waiting. Otherwise → Rest | |
//! | Waiting | Remembered | | Remembered: → Queued. Otherwise → Rest |

use std::time::Duration;

/// What a display is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Rest,
    Queued,
    /// A picture is on its way to the screen, or programs were told to go on.
    Waiting {
        /// Something changed meanwhile.
        again: bool,
    },
}

/// What came out of a drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    /// There is a new picture.
    Picture,
    /// Nothing had changed, but a program waits to be told that it may draw again. It is told at most once per refresh.
    Answered,
    /// Nothing had changed, and nobody waits.
    Nothing,
    /// It didn't work.
    Failed,
}

/// How often a drawing is tried again before the display waits for the next change.
const TRIES: u32 = 5;
/// How long after a failure.
const PAUSE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct Pace {
    phase: Phase,
    refresh: Duration,
    due: Option<Duration>,
    failures: u32,
}

impl Pace {
    /// `refresh` in millihertz, as Wayland and the profile count it.
    pub fn new(refresh: u32) -> Self {
        Pace {
            phase: Phase::Rest,
            refresh: interval(refresh),
            due: None,
            failures: 0,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The time between two pictures.
    pub fn refresh(&self) -> Duration {
        self.refresh
    }

    pub fn set_refresh(&mut self, refresh: u32) {
        self.refresh = interval(refresh);
    }

    /// Something on this display looks different, or a program wants to know when to draw.
    pub fn ask(&mut self) {
        self.phase = match self.phase {
            Phase::Rest | Phase::Queued => Phase::Queued,
            Phase::Waiting { .. } => Phase::Waiting { again: true },
        };
    }

    pub fn is_queued(&self) -> bool {
        self.phase == Phase::Queued
    }

    /// A drawing is done. Returns when the tick is due if somebody has to make one: a display that reports its own ticks only
    /// needs that for [`Drawn::Answered`] and [`Drawn::Failed`].
    pub fn drawn(&mut self, drawn: Drawn, now: Duration) -> Option<Duration> {
        if drawn != Drawn::Failed {
            self.failures = 0;
        }
        match drawn {
            Drawn::Picture | Drawn::Answered => {
                self.phase = Phase::Waiting { again: false };
                // Keep the rhythm while frames follow each other, and start a new one after a rest.
                let due = match self.due {
                    Some(last) if last + self.refresh > now => last + self.refresh,
                    _ => now + self.refresh,
                };
                self.due = Some(due);
                Some(due)
            }
            Drawn::Nothing => {
                self.phase = Phase::Rest;
                None
            }
            Drawn::Failed => {
                self.failures += 1;
                if self.failures >= TRIES {
                    self.failures = 0;
                    self.phase = Phase::Rest;
                    return None;
                }
                self.phase = Phase::Waiting { again: true };
                self.due = None;
                Some(now + PAUSE)
            }
        }
    }

    /// The last picture is on the screen, or would be.
    pub fn tick(&mut self) {
        if let Phase::Waiting { again } = self.phase {
            self.phase = if again { Phase::Queued } else { Phase::Rest };
        }
    }

    /// Forgets what it waited for, because no tick will come. Used when a display goes away for a while.
    pub fn reset(&mut self) {
        self.phase = Phase::Rest;
        self.due = None;
        self.failures = 0;
    }
}

fn interval(refresh: u32) -> Duration {
    // A display that claims less than 1 Hz has no rate worth keeping.
    Duration::from_nanos(1_000_000_000_000_u64.div_ceil(refresh.max(1_000).into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Duration = Duration::from_secs(100);

    fn hz60() -> Pace {
        Pace::new(60_000)
    }

    #[test]
    fn rests_until_asked() {
        let mut pace = hz60();
        assert_eq!(pace.phase(), Phase::Rest);
        pace.tick();
        assert_eq!(pace.phase(), Phase::Rest);
        pace.ask();
        assert!(pace.is_queued());
    }

    #[test]
    fn a_picture_is_followed_by_rest() {
        let mut pace = hz60();
        pace.ask();
        assert_eq!(
            pace.drawn(Drawn::Picture, START),
            Some(START + pace.refresh())
        );
        assert!(!pace.is_queued());
        pace.tick();
        assert_eq!(pace.phase(), Phase::Rest);
    }

    #[test]
    fn many_requests_become_one_drawing() {
        let mut pace = hz60();
        pace.ask();
        pace.drawn(Drawn::Picture, START);
        for _ in 0..1000 {
            pace.ask();
            assert!(!pace.is_queued(), "draws again only after the tick");
        }
        pace.tick();
        assert!(pace.is_queued());
        pace.drawn(Drawn::Picture, START + pace.refresh());
        pace.tick();
        assert_eq!(pace.phase(), Phase::Rest);
    }

    #[test]
    fn nothing_changed_means_no_timer() {
        let mut pace = hz60();
        pace.ask();
        assert_eq!(pace.drawn(Drawn::Nothing, START), None);
        assert_eq!(pace.phase(), Phase::Rest);
    }

    #[test]
    fn a_program_that_only_asks_is_held_to_the_refresh() {
        let mut pace = hz60();
        let mut now = START;
        let mut ticks = 0;
        while now < START + Duration::from_secs(1) {
            pace.ask();
            now = pace
                .drawn(Drawn::Answered, now)
                .expect("a tick has to follow");
            pace.tick();
            ticks += 1;
        }
        assert_eq!(ticks, 60);
    }

    #[test]
    fn the_rhythm_holds_although_drawing_takes_time() {
        let mut pace = hz60();
        pace.ask();
        let first = pace.drawn(Drawn::Picture, START).unwrap();
        pace.ask();
        pace.tick();
        let second = pace
            .drawn(Drawn::Picture, first + Duration::from_millis(4))
            .unwrap();
        assert_eq!(second, first + pace.refresh());
    }

    #[test]
    fn a_failure_is_tried_again_and_then_left_alone() {
        let mut pace = hz60();
        pace.ask();
        for _ in 1..TRIES {
            assert_eq!(pace.drawn(Drawn::Failed, START), Some(START + PAUSE));
            pace.tick();
            assert!(pace.is_queued());
        }
        assert_eq!(pace.drawn(Drawn::Failed, START), None);
        assert_eq!(pace.phase(), Phase::Rest);
        pace.ask();
        assert_eq!(pace.drawn(Drawn::Failed, START), Some(START + PAUSE));
    }

    #[test]
    fn odd_rates_do_no_harm() {
        assert_eq!(Pace::new(0).refresh(), Duration::from_secs(1));
        assert!(Pace::new(u32::MAX).refresh() > Duration::ZERO);
    }
}
