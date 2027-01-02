//! A normal exit leaves the app's tools running under the same supervision.
use super::{Broker, LIMIT};
use anyhow::Result;
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::retry_on_intr,
    process::{Signal, WaitId, WaitIdOptions, WaitIdStatus, pidfd_send_signal, waitid},
    time::Timespec,
};
use std::{
    os::fd::{AsFd, OwnedFd},
    time::Instant,
};
use tokio::io::{Interest, unix::AsyncFd};

impl Broker {
    /// Inside `run` or `run_in`, pass the pidfd returned by this broker's
    /// launch. Reap that child promptly, but keep its status, profile and
    /// live permission checks until the last descendant has left.
    pub fn wait_for_exit(&self, pid: OwnedFd) -> impl Future<Output = Result<WaitIdStatus>> + '_ {
        let leader = Leader(pid);
        async move {
            let status = leader.reap().await?;
            let interest = Interest::PRIORITY | Interest::ERROR;
            // SAFETY: Events owns the same cgroup.events file until deregistration.
            let events =
                unsafe { AsyncFd::register_with_interest(self.group.events()?, interest)? };
            while !events.get_ref().empty()? {
                events.ready(interest).await?.clear_ready();
            }
            Ok(status)
        }
    }
}

// Supervision can cancel the wait before Running stops the group. Never
// leave a blocking task waiting for the very shutdown it would prevent.
struct Leader(OwnedFd);

impl Leader {
    fn collect(&self) -> rustix::io::Result<Option<WaitIdStatus>> {
        retry_on_intr(|| {
            waitid(
                WaitId::PidFd(self.0.as_fd()),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
            )
        })
    }

    async fn reap(self) -> Result<WaitIdStatus> {
        // SAFETY: self owns the pidfd until after the registration drops.
        let exit = unsafe { AsyncFd::register_with_interest(self.0.as_fd(), Interest::READABLE) }
            .map_err(|e| e.into_parts().1)?;
        loop {
            if let Some(status) = self.collect()? {
                return Ok(status);
            }
            exit.readable().await?.clear_ready();
        }
    }
}

impl Drop for Leader {
    fn drop(&mut self) {
        // Only a still-live, waitable child. An already collected child or
        // an unrelated pidfd gives ECHILD. Never signal by process number.
        if matches!(self.collect(), Ok(None)) {
            let _ = pidfd_send_signal(&self.0, Signal::KILL);
            let mut exit = [PollFd::new(&self.0, PollFlags::IN)];
            let deadline = Instant::now() + LIMIT;
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let timeout = Timespec::try_from(left).unwrap();
                if poll(&mut exit, Some(&timeout)) != Err(rustix::io::Errno::INTR) {
                    break;
                }
            }
            let _ = self.collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    use std::process::{Child, Command, Stdio};

    fn reader() -> Result<(Child, Leader)> {
        let child = Command::new("cat").stdin(Stdio::piped()).spawn()?;
        let fd = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
        Ok((child, Leader(fd)))
    }

    #[tokio::test]
    async fn cancelling_the_wait_reaps_just_the_original_child() -> Result<()> {
        let (mut child, leader) = reader()?;
        let (mut other, independent) = reader()?;
        let mut waiting = Box::pin(leader.reap());
        assert!(futures_util::poll!(&mut waiting).is_pending());
        drop(waiting);
        assert_eq!(
            child.try_wait().unwrap_err().raw_os_error(),
            Some(libc::ECHILD)
        );
        assert!(other.try_wait()?.is_none());
        drop(other.stdin.take());
        let status = tokio::time::timeout(LIMIT, independent.reap()).await??;
        assert_eq!(status.exit_status(), Some(0));
        Ok(())
    }
}
