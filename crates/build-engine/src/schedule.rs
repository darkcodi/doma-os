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
use std::time::{Duration, Instant};

// A build script that depends on another job must not deadlock the queue.
// This is a single deadline, with no periodic checks while waiting.
const MAX_WARMUP_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Default)]
pub struct Cancellation(Arc<Signal>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.wake();
    }
    pub fn cancelled(&self) -> bool {
        self.0.ready.load(Ordering::Acquire)
    }
    pub fn fd(&self) -> Result<&OwnedFd> {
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
    running: Vec<Running>,
    waiting: VecDeque<Waiting>,
    warm: VecDeque<Key>,
    bypasses: usize,
}

struct Running {
    cold: Option<Key>,
    ticket: Arc<Signal>,
    deadline: Instant,
}

struct Waiting {
    interactive: bool,
    cold: Option<Key>,
    ticket: Arc<Signal>,
    wait_for_cache: bool,
}

pub(crate) struct Permit<'a> {
    queue: &'a Queue,
    ticket: Arc<Signal>,
    pub threads: usize,
}

impl Permit<'_> {
    /// Return the dependency work to the queue before running any of the
    /// project's own code. Keep our place for the actual Cargo command.
    pub fn prepared(&mut self, warm: bool) {
        let mut line = self.queue.line.lock().unwrap();
        let job = line
            .running
            .iter_mut()
            .find(|job| Arc::ptr_eq(&job.ticket, &self.ticket))
            .unwrap();
        let Some(key) = job.cold.take() else { return };
        line.warm.retain(|entry| *entry != key);
        if warm {
            if line.warm.len() == 512 {
                line.warm.pop_front();
            }
            line.warm.push_back(key);
        }
        line.admit(self.queue.parallel);
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.queue.release(&self.ticket);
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
        let wait_for_cache = !interactive && cold.is_some();
        line.waiting.push_back(Waiting {
            interactive,
            cold: cold.clone(),
            ticket: ticket.clone(),
            wait_for_cache,
        });
        line.admit(self.parallel);
        if !ticket.ready.load(Ordering::Acquire) {
            // A late arrival shares the first build's deadline. It must
            // never start a fresh two-minute wait for a stalled job.
            let mut until = wait_for_cache.then(|| {
                cold.as_ref()
                    .and_then(|key| line.blocked_until(key))
                    .unwrap_or_else(|| Instant::now() + MAX_WARMUP_WAIT)
            });
            drop(line);
            let result = loop {
                let timeout = until.map(|end| {
                    rustix::event::Timespec::try_from(end.saturating_duration_since(Instant::now()))
                        .expect("A two-minute deadline fits in a timespec")
                });
                match poll(&mut fds, timeout.as_ref()) {
                    Err(Errno::INTR) => continue,
                    Ok(0) => {
                        until = None;
                        let mut line = self.line.lock().unwrap();
                        if let Some(item) = line
                            .waiting
                            .iter_mut()
                            .find(|item| Arc::ptr_eq(&item.ticket, &ticket))
                        {
                            item.wait_for_cache = false;
                            line.admit(self.parallel);
                        }
                    }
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
                    self.release(&ticket);
                }
                result?;
                return Ok(None);
            }
        }
        Ok(Some(Permit {
            queue: self,
            ticket,
            threads: (self.processors / line.running.len()).max(1),
        }))
    }

    fn release(&self, ticket: &Arc<Signal>) {
        let mut line = self.line.lock().unwrap();
        let index = line
            .running
            .iter()
            .position(|job| Arc::ptr_eq(&job.ticket, ticket))
            .unwrap();
        line.running.swap_remove(index);
        line.admit(self.parallel);
    }
}

impl Line {
    fn blocked_until(&self, key: &Key) -> Option<Instant> {
        let deadline = self
            .running
            .iter()
            .filter_map(|job| {
                key.benefits_from(job.cold.as_ref()?)
                    .then_some(job.deadline)
            })
            .min()?;
        // Once the common dependencies have been prepared, other packages
        // using them can start together, including jobs that arrive later.
        (!self.warm.iter().rev().any(|warm| key.benefits_from(warm))).then_some(deadline)
    }

    fn ready(&self, job: &Waiting) -> bool {
        !job.wait_for_cache
            || job
                .cold
                .as_ref()
                .is_none_or(|key| self.blocked_until(key).is_none())
    }

    fn admit(&mut self, parallel: usize) {
        // A publication can free many followers at once. Interactive requests
        // may pass the oldest ready job at most three times.
        while self.running.len() < parallel {
            let Some(first) = self.waiting.iter().position(|job| self.ready(job)) else {
                break;
            };
            let index = if self.bypasses < 3 {
                self.waiting
                    .iter()
                    .position(|job| job.interactive)
                    .unwrap_or(first)
            } else {
                first
            };
            self.bypasses = if index == first { 0 } else { self.bypasses + 1 };
            let next = self.waiting.remove(index).unwrap();
            next.ticket.wake();
            self.running.push(Running {
                cold: next.cold,
                ticket: next.ticket,
                deadline: Instant::now() + MAX_WARMUP_WAIT,
            });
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
            wait_for_cache: !interactive && cold.is_some(),
            cold,
            ticket: ticket.clone(),
        });
        ticket
    }

    #[test]
    fn one_warmup_releases_many_followers_before_the_real_build_finishes() {
        let queue = Queue {
            parallel: 4,
            ..two_places()
        };
        let key = Some(Key::example(1, 1));
        let stop = Cancellation::default();
        let mut leader = queue.enter(false, key.clone(), &stop).unwrap().unwrap();
        let followers: Vec<_> = (0..32)
            .map(|_| waiting(&queue, key.clone(), false))
            .collect();
        let unrelated = queue
            .enter(false, Some(Key::example(2, 1)), &stop)
            .unwrap()
            .unwrap();
        let warm = queue.enter(false, None, &stop).unwrap().unwrap();
        assert_eq!(queue.line.lock().unwrap().running.len(), 3);
        drop((unrelated, warm));
        assert!(followers.iter().all(|f| !f.ready.load(Ordering::Acquire)));
        leader.prepared(true);
        assert!(
            followers[..3]
                .iter()
                .all(|f| f.ready.load(Ordering::Acquire))
        );
        assert!(!followers[3].ready.load(Ordering::Acquire));
        drop(leader);
        assert!(followers[3].ready.load(Ordering::Acquire));
    }

    #[test]
    fn overlapping_packages_can_start_together_after_the_common_dependencies_are_ready() {
        let queue = Queue {
            parallel: 3,
            ..two_places()
        };
        let stop = Cancellation::default();
        let mut leader = queue
            .enter(false, Some(Key::example(1, 0b0011)), &stop)
            .unwrap()
            .unwrap();
        leader.prepared(true);
        let _second = queue
            .enter(false, Some(Key::example(1, 0b0111)), &stop)
            .unwrap()
            .unwrap();
        let late = waiting(&queue, Some(Key::example(1, 0b1011)), false);
        queue.line.lock().unwrap().admit(queue.parallel);
        assert!(late.ready.load(Ordering::Acquire));
    }

    #[test]
    fn failure_or_disconnect_admits_a_replacement_without_marking_it_warm() {
        let queue = two_places();
        let key = Some(Key::example(1, 1));
        let stop = Cancellation::default();
        let first = queue.enter(false, key.clone(), &stop).unwrap().unwrap();
        let second = waiting(&queue, key.clone(), false);
        let third = waiting(&queue, key.clone(), false);
        drop(first);
        assert!(second.ready.load(Ordering::Acquire));
        assert!(!third.ready.load(Ordering::Acquire));
        assert!(queue.line.lock().unwrap().warm.is_empty());
        queue.release(&second);
        assert!(third.ready.load(Ordering::Acquire));
    }

    #[test]
    fn importing_an_unrelated_unit_after_failure_leaves_one_follower_to_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (seed, target, file) = crate::seed::tests::partial(dir.path())?;
        assert!(!seed.ready());
        let queue = Queue {
            parallel: 3,
            ..two_places()
        };
        let key = Some(Key::example(1, 1));
        let stop = Cancellation::default();
        let mut leader = queue.enter(false, key.clone(), &stop)?.unwrap();
        let first = waiting(&queue, key.clone(), false);
        let second = waiting(&queue, key, false);
        crate::restore_dependencies(&mut leader, Some(seed), &target, &stop);
        assert_eq!(fs::read_to_string(file)?, "original");
        assert!(queue.line.lock().unwrap().warm.is_empty());
        assert!(first.ready.load(Ordering::Acquire));
        assert!(!second.ready.load(Ordering::Acquire));
        Ok(())
    }

    #[test]
    fn a_stalled_warmup_cannot_hold_an_open_place_past_the_deadline() {
        let queue = two_places();
        let key = Some(Key::example(1, 1));
        let stop = Cancellation::default();
        let _leader = queue.enter(false, key.clone(), &stop).unwrap().unwrap();
        queue.line.lock().unwrap().running[0].deadline = Instant::now();
        let follower = queue.enter(false, key, &stop).unwrap();
        assert!(follower.is_some());
    }

    #[test]
    fn interactive_requests_can_pass_the_oldest_ready_job_only_three_times() {
        let queue = two_places();
        let key = Some(Key::example(1, 1));
        let stop = Cancellation::default();
        let _leader = queue.enter(false, key.clone(), &stop).unwrap().unwrap();
        let running = queue.enter(false, None, &stop).unwrap().unwrap();
        let oldest = waiting(&queue, None, false);
        let urgent: Vec<_> = (0..4).map(|_| waiting(&queue, key.clone(), true)).collect();
        drop(running);
        for ticket in &urgent[..3] {
            assert!(ticket.ready.load(Ordering::Acquire));
            assert!(!oldest.ready.load(Ordering::Acquire));
            queue.release(ticket);
        }
        assert!(oldest.ready.load(Ordering::Acquire));
        assert!(!urgent[3].ready.load(Ordering::Acquire));
    }

    #[test]
    fn cancellation_wakes_a_queued_job_and_releases_its_place() {
        let queue = two_places();
        let key = Some(Key::example(1, 1));
        let first = queue
            .enter(false, key.clone(), &Cancellation::default())
            .unwrap()
            .unwrap();
        let stop = Cancellation::default();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| queue.enter(false, key, &stop).unwrap().is_none());
            stop.cancel();
            assert!(waiting.join().unwrap());
        });
        drop(first);
        assert!(queue.line.lock().unwrap().running.is_empty());
        let next = queue.enter(false, None, &Cancellation::default()).unwrap();
        assert!(next.is_some());
    }
}
