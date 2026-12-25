//! What goes along with a piece of work: who hears about progress, who can stop it, and where a test cuts the power.

use rustix::event::EventfdFlags;
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::io;
use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering};

/// Where a move is. The names are those of the `Moving` signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Files are copied. `done` and `total` are bytes.
    Copying,
    /// The copy is compared with the original.
    Checking,
    /// Programs have files open in the folder. Their names are in the detail.
    Waiting,
    /// The copy takes the place of the original.
    Switching,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Copying => "copying",
            Phase::Checking => "checking",
            Phase::Waiting => "waiting",
            Phase::Switching => "switching",
        }
    }
}

/// Hears how a move is going.
pub trait Report: Send + Sync {
    fn moving(&self, path: &str, phase: Phase, done: u64, total: u64, detail: &str);
}

/// Nobody is listening.
pub struct Quiet;

impl Report for Quiet {
    fn moving(&self, _: &str, _: Phase, _: u64, _: u64, _: &str) {}
}

/// Why a move has to end early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The owner doesn't want it any more: put everything back.
    Stopped,
    /// Nobody waits for the answer any more, or the helper has to end. The owner still wants the folder kept, so the
    /// note stays and the next boot finishes the move.
    Interrupted,
}

/// Ends a move from another thread, also while it waits for a program to close.
pub struct Cancel {
    state: AtomicU8,
    wake: OwnedFd,
}

impl Cancel {
    pub fn new() -> io::Result<Self> {
        Ok(Cancel {
            state: AtomicU8::new(0),
            wake: rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
        })
    }

    /// Asks the move to end. [`Why::Stopped`] wins over [`Why::Interrupted`], whichever comes first.
    pub fn cancel(&self, why: Why) {
        let bit = match why {
            Why::Stopped => 1,
            Why::Interrupted => 2,
        };
        self.state.fetch_or(bit, Ordering::SeqCst);
        // The counter can only fail by being full, and then it is readable anyway.
        let _ = io::write(&self.wake, &1u64.to_ne_bytes());
    }

    pub fn why(&self) -> Option<Why> {
        match self.state.load(Ordering::SeqCst) {
            0 => None,
            2 => Some(Why::Interrupted),
            _ => Some(Why::Stopped),
        }
    }
}

impl AsFd for Cancel {
    /// Readable once [`Cancel::cancel`] was called.
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }
}

macro_rules! steps {
    ($($(#[$doc:meta])* $step:ident $name:literal,)*) => {
        /// The places where a power cut or an error can hit. Tests stop at each one and look at the files afterwards.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Step { $($(#[$doc])* $step,)* }

        impl Step {
            pub const ALL: &[Step] = &[$(Step::$step,)*];
            pub fn name(self) -> &'static str {
                match self { $(Step::$step => $name,)* }
            }
        }
    };
}

steps! {
    /// A small file of the helper's own was written under another name and hasn't got its own name yet.
    Saving "saving",
    /// It has its name now.
    Saved "saved",
    /// The note about the move is on the disk.
    Noted "noted",
    /// A file, folder or link was copied.
    Copying "copying",
    /// Everything was compared. Nothing is certain to be on the disk yet.
    Checked "checked",
    /// The complete copy is on the disk, and the note says so.
    Copied "copied",
    /// One part of the copy moved to its final place.
    Placing "placing",
    /// The whole copy is in its final place.
    Placed "placed",
    /// The note says that the mount comes next.
    Switching "switching",
    /// The copy is mounted over the original.
    Mounted "mounted",
    /// A file that was saved at the last moment was copied again.
    Late "late",
    /// The original was compared once more, and the note says so.
    Compared "compared",
    /// The folder is on the helper's list.
    Listed "listed",
    /// The note is gone.
    Finished "finished",
    /// After a rule went away: the files are on their way to a previous root.
    Clearing "clearing",
    /// They are complete there, and the note says so.
    Cleared "cleared",
    /// One of them was removed from persistent storage.
    Removing "removing",
    /// They are all removed from persistent storage.
    Removed "removed",
    /// A copy of a cleared or carried file is complete, next to its final place.
    Returning "returning",
    /// It has its place in the home folder.
    Returned "returned",
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Step {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        Step::ALL
            .iter()
            .copied()
            .find(|s| s.name() == text)
            .ok_or_else(|| {
                let names: Vec<_> = Step::ALL.iter().map(|s| s.name()).collect();
                format!("there is no step {text:?}. Steps: {}", names.join(", "))
            })
    }
}

/// Runs at every [`Step`]. An error is treated like an error of the disk at that place.
pub trait Steps: Send + Sync {
    fn at(&self, step: Step) -> io::Result<()>;
}

/// What runs outside of tests.
pub struct NoSteps;

impl Steps for NoSteps {
    fn at(&self, _: Step) -> io::Result<()> {
        Ok(())
    }
}

/// Stops for good at one step, so that a test in a virtual machine can cut the power there.
pub struct PauseAt(pub Step);

impl Steps for PauseAt {
    fn at(&self, step: Step) -> io::Result<()> {
        if step == self.0 {
            // The test waits for this line in the journal.
            eprintln!("doma-folder-helper: paused at {step}");
            loop {
                std::thread::park();
            }
        }
        Ok(())
    }
}

/// Everything a piece of work needs to know about its surroundings.
#[derive(Clone, Copy)]
pub struct Job<'a> {
    pub report: &'a dyn Report,
    pub cancel: &'a Cancel,
    pub steps: &'a dyn Steps,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_wins_over_an_interruption() {
        let cancel = Cancel::new().unwrap();
        assert_eq!(cancel.why(), None);
        cancel.cancel(Why::Interrupted);
        assert_eq!(cancel.why(), Some(Why::Interrupted));
        cancel.cancel(Why::Stopped);
        cancel.cancel(Why::Interrupted);
        assert_eq!(cancel.why(), Some(Why::Stopped));
    }

    #[test]
    fn steps_are_found_by_name() {
        for step in Step::ALL {
            assert_eq!(step.name().parse::<Step>().unwrap(), *step);
        }
        assert!("nonsense".parse::<Step>().unwrap_err().contains("mounted"));
    }
}
