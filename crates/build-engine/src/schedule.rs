//! The line before a job starts and the shared slots while compilers run. Both wait
//! for events. The kernel releases a slot if a compiler or its sandbox dies.

use crate::Config;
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
    running: usize,
    waiting: VecDeque<(bool, Arc<Signal>)>,
    urgent_in_a_row: usize,
}

pub(crate) struct Permit<'a> {
    queue: &'a Queue,
    pub threads: usize,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.queue.release();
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

    pub fn enter(&self, interactive: bool, stop: &Cancellation) -> Result<Option<Permit<'_>>> {
        if stop.cancelled() {
            return Ok(None);
        }
        let ticket = Arc::new(Signal::default());
        let mut fds = [
            PollFd::new(ticket.fd()?, PollFlags::IN),
            PollFd::new(stop.fd()?, PollFlags::IN),
        ];
        let mut line = self.line.lock().unwrap();
        if line.running < self.parallel {
            line.running += 1;
        } else {
            line.waiting.push_back((interactive, ticket.clone()));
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
                    .position(|(_, item)| Arc::ptr_eq(item, &ticket))
                {
                    line.waiting.remove(index);
                } else {
                    // The previous worker handed the place to us at the same instant.
                    drop(line);
                    self.release();
                }
                result?;
                return Ok(None);
            }
        }
        Ok(Some(Permit {
            queue: self,
            threads: (self.processors / line.running).max(1),
        }))
    }

    fn release(&self) {
        let mut line = self.line.lock().unwrap();
        // Interactive work can pass the oldest job only three times.
        let first = if line.urgent_in_a_row < 3 {
            line.waiting
                .iter()
                .position(|(urgent, _)| *urgent)
                .unwrap_or(0)
        } else {
            0
        };
        if let Some((_, next)) = line.waiting.remove(first) {
            if first > 0 {
                line.urgent_in_a_row += 1;
            } else {
                line.urgent_in_a_row = 0;
            }
            next.wake();
        } else {
            line.running -= 1;
        }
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
        let first = queue
            .enter(false, &Cancellation::default())
            .unwrap()
            .unwrap();
        let stop = Cancellation::default();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| queue.enter(true, &stop).unwrap().is_none());
            stop.cancel();
            assert!(waiting.join().unwrap());
        });
        drop(first);
        let next = queue.enter(false, &Cancellation::default()).unwrap();
        assert!(next.is_some());
    }
}
