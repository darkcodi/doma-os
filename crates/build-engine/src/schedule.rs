//! The line before a job starts and the shared slots while compilers run. Both wait
//! for events. The kernel releases a slot if a compiler or its sandbox dies.

use crate::Config;
use crate::cold::Key;
use anyhow::{Context, Result};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Cancellation(Arc<Signal>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.wake();
    }
    pub fn cancelled(&self) -> bool {
        self.0.ready.load(Ordering::Acquire)
    }
    pub(crate) fn fd(&self) -> Result<&OwnedFd> {
        self.0.fd()
    }
}

struct Signal {
    ready: AtomicBool,
    fd: Option<OwnedFd>,
}

impl Default for Signal {
    fn default() -> Self {
        Self {
            ready: AtomicBool::new(false),
            fd: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok(),
        }
    }
}

impl Signal {
    fn fd(&self) -> Result<&OwnedFd> {
        self.fd
            .as_ref()
            .context("No descriptor left to stop the build")
    }
    fn wake(&self) {
        if !self.ready.swap(true, Ordering::AcqRel)
            && let Some(fd) = &self.fd
        {
            while rustix::io::write(fd, &1u64.to_ne_bytes()) == Err(Errno::INTR) {}
        }
    }
}

pub(crate) struct Queue {
    pub processors: usize,
    parallel: usize,
    line: Mutex<Line>,
}

#[derive(Default)]
struct Line {
    running: Vec<Option<Key>>,
    waiting: VecDeque<Waiting>,
    warm: VecDeque<Key>,
    bypasses: usize,
}

struct Waiting {
    interactive: bool,
    cold: Option<Key>,
    ticket: Arc<Signal>,
}

pub(crate) struct Permit<'a> {
    queue: &'a Queue,
    cold: Option<Key>,
    pub warm: bool,
    pub threads: usize,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.queue.release(self.cold, self.warm);
    }
}

impl Queue {
    pub fn new(config: &Config, slots: &Path) -> Result<Self> {
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        let processors = match config.processors {
            0 => (cpus * 9 / 10).max(1),
            n => n.min(cpus),
        };
        let memory = fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|line| {
                    line.strip_prefix("MemTotal:")?
                        .split_whitespace()
                        .next()?
                        .parse::<usize>()
                        .ok()
                })
            })
            .unwrap_or_default();
        let parallel = match config.parallel {
            0 => (memory / 100 * usize::from(config.memory_percent) / 4_000_000)
                .min(processors / 2)
                .max(1),
            n => n.min(processors),
        };
        fs::create_dir_all(slots)?;
        for index in 0..processors {
            File::options()
                .append(true)
                .create(true)
                .open(slots.join(index.to_string()))?;
        }
        Ok(Self {
            processors,
            parallel,
            line: Mutex::default(),
        })
    }

    pub fn enter(
        &self,
        interactive: bool,
        cold: Option<Key>,
        stop: &Cancellation,
    ) -> Result<Option<Permit<'_>>> {
        if stop.cancelled() {
            return Ok(None);
        }
        let ticket = Arc::new(Signal::default());
        let mut fds = [
            PollFd::new(ticket.fd()?, PollFlags::IN),
            PollFd::new(stop.fd()?, PollFlags::IN),
        ];
        let mut line = self.line.lock().unwrap();
        if line.running.len() < self.parallel {
            line.running.push(cold);
        } else {
            line.waiting.push_back(Waiting {
                interactive,
                cold,
                ticket: ticket.clone(),
            });
            drop(line);
            let result = loop {
                match poll(&mut fds, None) {
                    Err(Errno::INTR) => continue,
                    result => break result,
                }
            };
            line = self.line.lock().unwrap();
            if stop.cancelled() || result.is_err() {
                if let Some(index) = line
                    .waiting
                    .iter()
                    .position(|item| Arc::ptr_eq(&item.ticket, &ticket))
                {
                    line.waiting.remove(index);
                } else {
                    // The previous worker handed the place to us at the same instant.
                    drop(line);
                    self.release(cold, false);
                }
                result?;
                return Ok(None);
            }
        }
        Ok(Some(Permit {
            queue: self,
            cold,
            warm: false,
            threads: (self.processors / line.running.len()).max(1),
        }))
    }

    fn release(&self, cold: Option<Key>, warm: bool) {
        let mut line = self.line.lock().unwrap();
        let index = line.running.iter().position(|key| *key == cold).unwrap();
        line.running.swap_remove(index);
        if warm && let Some(key) = cold {
            // A bounded hint, never a substitute for sccache checking its keys.
            line.warm.retain(|entry| *entry != key);
            if line.warm.len() == 512 {
                line.warm.pop_front();
            }
            line.warm.push_back(key);
        }
        let first = line.next();
        if let Some(next) = line.waiting.remove(first) {
            if first > 0 {
                line.bypasses += 1;
            } else {
                line.bypasses = 0;
            }
            line.running.push(next.cold);
            next.ticket.wake();
        }
    }
}

impl Line {
    fn next(&self) -> usize {
        // Never leave a place idle. When the queue is full, give a matching
        // cold build a chance to publish while another waiting job goes ahead.
        // Both preferences share the existing limit on passing the oldest job.
        if self.bypasses >= 3 {
            return 0;
        }
        self.waiting
            .iter()
            .position(|job| job.interactive)
            .or_else(|| {
                self.waiting.iter().position(|job| {
                    job.cold.is_none_or(|key| {
                        !self.running.contains(&Some(key)) || self.warm.contains(&key)
                    })
                })
            })
            .unwrap_or(0)
    }
}

/// All sandboxes see the same set of read-only files. A newly arrived job can use
/// idle capacity without waiting for a long-running Cargo invocation to finish.
pub(crate) fn compiler_slot() -> Result<File> {
    let count: u32 = std::env::var("DOMA_BUILD_SLOTS")?.parse()?;
    let first = std::process::id() % count;
    for offset in 0..count {
        let slot = File::open(format!("/slots/{}", (first + offset) % count))?;
        match flock(&slot, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(slot),
            Err(Errno::WOULDBLOCK) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let slot = File::open(format!("/slots/{first}"))?;
    flock(&slot, FlockOperation::LockExclusive)?;
    Ok(slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_places() -> Queue {
        Queue {
            processors: 4,
            parallel: 2,
            line: Mutex::default(),
        }
    }

    // Put a request directly in line to control the exact order without
    // depending on how quickly a waiting thread starts.
    fn waiting(queue: &Queue, cold: Option<Key>, interactive: bool) -> Arc<Signal> {
        let ticket = Arc::new(Signal::default());
        queue.line.lock().unwrap().waiting.push_back(Waiting {
            interactive,
            cold,
            ticket: ticket.clone(),
        });
        ticket
    }

    #[test]
    fn cold_duplicates_yield_only_when_another_job_is_waiting() {
        let queue = two_places();
        let key = Some([1; 32]);
        let stop = Cancellation::default();
        let first = queue.enter(false, key, &stop).unwrap().unwrap();
        let second = queue.enter(false, None, &stop).unwrap().unwrap();
        let duplicate = waiting(&queue, key, false);
        let unrelated = waiting(&queue, Some([2; 32]), false);
        drop(second);
        assert!(unrelated.ready.load(Ordering::Acquire));
        assert!(!duplicate.ready.load(Ordering::Acquire));
        // Failure, cancellation or disconnect drops the permit without
        // recording a successful publication. Its old place is usable now.
        let later = waiting(&queue, None, false);
        drop(first);
        assert!(duplicate.ready.load(Ordering::Acquire));
        assert!(!later.ready.load(Ordering::Acquire));
        assert!(queue.line.lock().unwrap().warm.is_empty());
    }

    #[test]
    fn cold_duplicates_fill_free_places_and_publication_restores_fifo() {
        let queue = two_places();
        let key = Some([1; 32]);
        let stop = Cancellation::default();
        let mut first = queue.enter(false, key, &stop).unwrap().unwrap();
        let second = queue.enter(false, key, &stop).unwrap().unwrap();
        let duplicate = waiting(&queue, key, false);
        first.warm = true;
        let later = waiting(&queue, None, false);
        drop(first);
        assert!(duplicate.ready.load(Ordering::Acquire));
        assert!(!later.ready.load(Ordering::Acquire));
        drop(second);
        assert!(later.ready.load(Ordering::Acquire));
    }

    #[test]
    fn cold_duplicate_never_waits_for_publication_in_an_empty_line() {
        let queue = two_places();
        let key = Some([1; 32]);
        let stop = Cancellation::default();
        let _leader = queue.enter(false, key, &stop).unwrap().unwrap();
        let other = queue.enter(false, None, &stop).unwrap().unwrap();
        let duplicate = waiting(&queue, key, false);
        drop(other);
        assert!(duplicate.ready.load(Ordering::Acquire));
    }

    #[test]
    fn cold_priority_keeps_interactive_precedence_and_the_three_pass_limit() {
        let queue = two_places();
        let key = Some([1; 32]);
        let stop = Cancellation::default();
        let _leader = queue.enter(false, key, &stop).unwrap().unwrap();
        let running = queue.enter(false, None, &stop).unwrap().unwrap();
        let oldest = waiting(&queue, key, false);
        let warm = waiting(&queue, None, false);
        let urgent = waiting(&queue, key, true);
        let other = waiting(&queue, None, false);
        let last = waiting(&queue, None, false);
        drop(running);
        assert!(urgent.ready.load(Ordering::Acquire));
        queue.release(key, false);
        assert!(warm.ready.load(Ordering::Acquire));
        queue.release(None, false);
        assert!(other.ready.load(Ordering::Acquire));
        queue.release(None, false);
        assert!(oldest.ready.load(Ordering::Acquire));
        assert!(!last.ready.load(Ordering::Acquire));
    }

    #[test]
    fn cancellation_wakes_a_queued_job_and_releases_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::new(
            &Config {
                parallel: 1,
                ..Config::default()
            },
            dir.path(),
        )
        .unwrap();
        let key = Some([1; 32]);
        let first = queue
            .enter(false, key, &Cancellation::default())
            .unwrap()
            .unwrap();
        let stop = Cancellation::default();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| queue.enter(true, key, &stop).unwrap().is_none());
            stop.cancel();
            assert!(waiting.join().unwrap());
        });
        drop(first);
        assert!(queue.line.lock().unwrap().running.is_empty());
        let next = queue.enter(false, None, &Cancellation::default()).unwrap();
        assert!(next.is_some());
    }
}
