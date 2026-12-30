//! The threads that answer, and what happens when an answer takes too long.
//!
//! Whatever decides may get stuck, for example because it reads something about a process that doesn't want that. Nobody may
//! wait for ever then, and least of all everybody else. So one thread reads one opening, decides and answers. Another one
//! looks at the clock, but only while something is being decided. When that takes too long, it gives the answer for the late,
//! and a new thread goes on with the next opening.

use std::io;
use std::os::fd::RawFd;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};

use crate::{Answer, Group, Opening};

type Decide = dyn Fn(&Opening) -> Answer + Send + Sync;

/// With so many threads that never came back, a fresh start is better.
const LOST: usize = 16;

struct Doorman {
    group: Arc<Group>,
    decide: Box<Decide>,
    limit: Duration,
    late: Answer,
    now: Mutex<Now>,
    begun: Condvar,
}

#[derive(Default)]
struct Now {
    /// Which thread answers. One that comes back too late finds another number here, and ends.
    turn: usize,
    /// What it decides, and since when.
    deciding: Option<(RawFd, Instant)>,
    /// Nothing was being decided when the other thread looked, so it waits for a word.
    asleep: bool,
}

/// Answers every opening with `decide`, and with `late` whatever takes longer than `limit`.
///
/// `decide` mustn't open files that could be marked, and shouldn't wait for others. This process may open everything.
/// Nothing wakes up while nobody opens anything. If too many threads get stuck, the process ends, for systemd to start it again.
pub fn answer_all(
    group: Arc<Group>,
    limit: Duration,
    late: Answer,
    decide: impl Fn(&Opening) -> Answer + Send + Sync + 'static,
) -> io::Result<()> {
    let doorman = Arc::new(Doorman {
        group,
        decide: Box::new(decide),
        limit,
        late,
        now: Mutex::default(),
        begun: Condvar::new(),
    });
    doorman.clone().take_turn(0)?;
    thread::Builder::new()
        .name("late".into())
        .spawn(move || doorman.look_at_the_clock())?;
    Ok(())
}

impl Doorman {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_turn(self: Arc<Self>, turn: usize) -> io::Result<()> {
        let answers = move || {
            let own = std::process::id() as i32;
            loop {
                _ = poll(&mut [PollFd::new(&*self.group, PollFlags::IN)], None);
                let opening = match self.group.read_one() {
                    Ok(Some(opening)) => opening,
                    // Its file or its process can't be shown, and the kernel has refused it already.
                    _ => continue,
                };
                let number = opening.number();
                if opening.pid == own {
                    _ = self.group.answer(number, Answer::Allow);
                    continue;
                }
                let mut now = self.now();
                now.deciding = Some((number, Instant::now()));
                if std::mem::take(&mut now.asleep) {
                    self.begun.notify_one();
                }
                drop(now);
                let answer = (self.decide)(&opening);
                let mut now = self.now();
                if now.turn != turn {
                    // The late answer was given, and somebody else has gone on.
                    return;
                }
                now.deciding = None;
                // Before anybody else gets this number for another file, which happens as soon as the opening is dropped.
                _ = self.group.answer(number, answer);
            }
        };
        thread::Builder::new()
            .name("answers".into())
            .spawn(answers)?;
        Ok(())
    }

    fn look_at_the_clock(self: Arc<Self>) {
        let mut now = self.now();
        loop {
            let Some((number, since)) = now.deciding else {
                now.asleep = true;
                now = self.begun.wait(now).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let left = self.limit.saturating_sub(since.elapsed());
            if !left.is_zero() {
                let woken = self.begun.wait_timeout(now, left);
                now = woken.unwrap_or_else(PoisonError::into_inner).0;
                continue;
            }
            _ = self.group.answer(number, self.late);
            now.deciding = None;
            now.turn += 1;
            if now.turn >= LOST || self.clone().take_turn(now.turn).is_err() {
                std::process::abort();
            }
        }
    }
}
