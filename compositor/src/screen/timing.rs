//! What each frame cost, while somebody measures. At all other times, nothing here reads a clock.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use doma_screens::{FrameTime, processor_time};
use rustix::{thread::ClockId, time::clock_gettime};

#[derive(Debug, Default)]
pub(super) struct Timing {
    /// Frames are written down until then.
    until: Option<Instant>,
    /// Pictures of the compositor up to the last turn.
    frames: u64,
    /// What each process had used when its last frame was done.
    used: BTreeMap<u32, (Duration, Duration)>,
    times: BTreeMap<u32, Vec<FrameTime>>,
}

impl Timing {
    /// Measures these processes until then. Somebody else may be measuring already, and loses nothing.
    pub fn start(&mut self, until: Instant, frames: u64, pids: &[u32]) {
        if self.until.is_none_or(|end| end < Instant::now()) {
            *self = Timing {
                frames,
                ..Timing::default()
            };
        }
        self.until = self.until.max(Some(until));
        for pid in pids {
            if !self.used.contains_key(pid)
                && let Some(used) = used(*pid)
            {
                self.used.insert(*pid, used);
            }
        }
    }

    /// The end of a turn, in which these processes have drawn. `frames` are the pictures of the compositor so far.
    pub fn turn(&mut self, drew: &BTreeSet<u32>, frames: u64) {
        let Some(until) = self.until else { return };
        let now = Instant::now();
        if now > until {
            // Whoever measures has yet to fetch the times. They go when the next one starts.
            self.until = None;
            return;
        }
        for pid in drew {
            self.drew(*pid, now);
        }
        if std::mem::replace(&mut self.frames, frames) != frames {
            self.drew(std::process::id(), now);
        }
    }

    /// Everything a process did since its last frame belongs to this one.
    fn drew(&mut self, pid: u32, at: Instant) {
        let Some(now) = used(pid) else { return };
        // Without a time before, this one would hold everything since the program started.
        if let Some(before) = self.used.insert(pid, now) {
            self.times.entry(pid).or_default().push(FrameTime {
                at,
                ran: now.0.saturating_sub(before.0),
                waited: now.1.saturating_sub(before.1),
            });
        }
    }

    pub fn of(&self, pid: u32) -> Vec<FrameTime> {
        self.times.get(&pid).cloned().unwrap_or_default()
    }
}

/// How long a process has run, and how long it was ready and had to wait for a processor.
fn used(pid: u32) -> Option<(Duration, Duration)> {
    let (mut ran, waited) = processor_time(pid)?;
    if pid == std::process::id() {
        // The kernel's file is up to a tick behind for whoever is running, and that is us.
        ran = Duration::try_from(clock_gettime(ClockId::ProcessCPUTime)).ok()?;
    }
    Some((ran, waited))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_written_down_only_while_somebody_measures() {
        let own = std::process::id();
        let nobody = BTreeSet::new();
        let mut timing = Timing::default();
        timing.turn(&nobody, 1);
        assert!(timing.of(own).is_empty(), "nobody asked");

        timing.start(Instant::now() + Duration::from_secs(60), 1, &[own]);
        timing.turn(&nobody, 1);
        assert!(timing.of(own).is_empty(), "there was no picture");
        let work = Instant::now();
        while work.elapsed() < Duration::from_millis(5) {}
        timing.turn(&nobody, 2);
        timing.turn(&nobody, 3);
        let times = timing.of(own);
        assert_eq!(times.len(), 2);
        assert!(times[0].ran > times[1].ran, "{times:?}");

        timing.until = Some(Instant::now() - Duration::from_millis(1));
        timing.turn(&nobody, 4);
        assert_eq!(timing.of(own).len(), 2, "the time is over");
        timing.start(Instant::now() + Duration::from_secs(60), 4, &[own]);
        assert!(timing.of(own).is_empty(), "a new measurement begins empty");
    }
}
