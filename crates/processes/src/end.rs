//! Ending a program.
//!
//! The kernel gives the number of a process that has ended to another one. A question can be open for minutes, so a process is
//! named by its number and by when it started, and everything goes through a descriptor that never means another one.

use crate::Stat;
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::Duration;

/// How long a program has to end by itself after it was asked to.
const PATIENCE: Timespec = Timespec {
    tv_sec: 3,
    tv_nsec: 0,
};

/// How somebody wants it to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// It can still save something. If it hasn't ended after three seconds, it is ended.
    First,
    /// At once. For a program that doesn't answer anyway.
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It had gone already.
    Before,
    ByItself,
    Killed,
}

/// A process that can't be mistaken for another one any more.
#[derive(Debug)]
pub struct Held(OwnedFd);

impl Held {
    /// `None` if the process that started then has gone.
    pub fn new(pid: i32, start: u64) -> io::Result<Option<Held>> {
        let number = Pid::from_raw(pid)
            .filter(|_| pid > 1)
            .ok_or(io::ErrorKind::InvalidInput)?;
        let held = pidfd_open(number, PidfdFlags::empty());
        // Read after that: if it still has its number now, it had it when the descriptor was opened.
        let now = Stat::read(Path::new(&format!("/proc/{pid}/stat")));
        if now.is_none_or(|now| now.start != start) {
            return Ok(None);
        }
        Ok(Some(Held(held?)))
    }

    /// `false` if it has gone.
    fn send(&self, signal: Signal) -> io::Result<bool> {
        match pidfd_send_signal(&self.0, signal) {
            Ok(()) => Ok(true),
            Err(Errno::SRCH) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether it has ended, or does so within this time.
    fn ends_within(&self, time: Timespec) -> bool {
        let mut ended = [PollFd::new(&self.0, PollFlags::IN)];
        loop {
            match rustix::event::poll(&mut ended, Some(&time)) {
                Err(Errno::INTR) => {}
                done => return done.is_ok_and(|ready| ready > 0),
            }
        }
    }

    pub fn has_ended(&self) -> bool {
        self.ends_within(Timespec::try_from(Duration::ZERO).unwrap_or(PATIENCE))
    }

    /// Stops it where it is, or lets it go on.
    pub fn hold(&self, on: bool) -> io::Result<bool> {
        self.send(if on { Signal::STOP } else { Signal::CONT })
    }

    /// Asks it to end, and waits up to three seconds for that. `false` if it is still there.
    pub fn ask(&self) -> io::Result<bool> {
        if self.has_ended() || !self.send(Signal::TERM)? {
            return Ok(true);
        }
        // One that is held can't hear it.
        self.hold(false)?;
        Ok(self.ends_within(PATIENCE))
    }

    /// Waits up to three seconds.
    pub fn end(&self, asked: Asked) -> io::Result<Ended> {
        if self.has_ended() {
            return Ok(Ended::Before);
        }
        if asked == Asked::First && self.ask()? {
            return Ok(Ended::ByItself);
        }
        match self.send(Signal::KILL)? {
            true => Ok(Ended::Killed),
            false => Ok(Ended::ByItself),
        }
    }
}

/// Ends the process with this number that started then. Waits up to three seconds.
pub fn end(pid: i32, start: u64, asked: Asked) -> io::Result<Ended> {
    match Held::new(pid, start)? {
        Some(held) => held.end(asked),
        None => Ok(Ended::Before),
    }
}
