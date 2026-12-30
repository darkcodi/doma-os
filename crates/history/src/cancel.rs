//! Stopping something slow.

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use std::os::fd::OwnedFd;
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Stops a push or a look at the repository from another thread. Clones stop the same work.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    cancelled: bool,
    /// Process groups that are running. A number is only in here while the process hasn't been waited for, so it can't
    /// belong to somebody else by now.
    running: Vec<Pid>,
    /// Somebody waits for these to close.
    waiting: Vec<OwnedFd>,
}

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        let mut state = self.state();
        state.cancelled = true;
        state.waiting.clear();
        for &group in &state.running {
            // It may just have ended. Then there is nothing to stop.
            let _ = kill_process_group(group, Signal::TERM);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state().cancelled
    }

    /// Its other end closes when this is cancelled, for whoever waits for something else at the same time.
    pub fn closes(&self) -> std::io::Result<OwnedFd> {
        let (read, write) = std::io::pipe()?;
        let mut state = self.state();
        if !state.cancelled {
            state.waiting.push(write.into());
        }
        Ok(read.into())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `child` has to lead a process group of its own. Stops it at once if this was cancelled before.
    pub(crate) fn watch(&self, child: &Child) {
        let group = Pid::from_child(child);
        let mut state = self.state();
        state.running.push(group);
        if state.cancelled {
            let _ = kill_process_group(group, Signal::TERM);
        }
    }

    /// Waits for a child that [`Cancel::watch`] has seen.
    pub(crate) fn wait(&self, child: &mut Child) -> std::io::Result<ExitStatus> {
        let pid = Pid::from_child(child);
        // Wait without collecting the process, so that its number stays taken until it is off the list.
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        while let Err(rustix::io::Errno::INTR) = waitid(WaitId::Pid(pid), options) {}
        self.state().running.retain(|&p| p != pid);
        child.wait()
    }
}
