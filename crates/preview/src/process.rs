//! Starting programs and noticing their end.

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open};
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Instant;

/// A program that runs. It ends when this is dropped, together with everything it has started.
#[derive(Debug)]
pub(crate) struct Program {
    child: Child,
    pub end: OwnedFd,
    status: Option<ExitStatus>,
}

impl Program {
    /// Starts a program that gets these descriptors under their own numbers, and no others. What it prints goes to
    /// `messages`.
    ///
    /// With `belongs_to_us` it is asked to end when this program dies. The kernel ties that to the **thread** that calls
    /// this, so it has to be one that stays until the end.
    pub fn start(
        path: &Path,
        arguments: &[OsString],
        descriptors: &[BorrowedFd<'_>],
        messages: &OwnedFd,
        belongs_to_us: bool,
    ) -> io::Result<Program> {
        let descriptors: Vec<RawFd> = descriptors.iter().map(|fd| fd.as_raw_fd()).collect();
        let us = rustix::process::getpid();
        let prepare = move || {
            for fd in &descriptors {
                // SAFETY: the descriptor is borrowed until this function returns, and this process is a copy of ours
                // from a moment before that.
                let fd = unsafe { BorrowedFd::borrow_raw(*fd) };
                fcntl_setfd(fd, FdFlags::empty())?;
            }
            if belongs_to_us {
                rustix::process::set_parent_process_death_signal(Some(Signal::TERM))?;
                // We may have died before that took effect.
                if rustix::process::getppid() != Some(us) {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
            }
            Ok(())
        };
        let mut command = Command::new(path);
        command
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(messages.try_clone()?)
            .stderr(messages.try_clone()?)
            // So that everything it starts can be ended together with it.
            .process_group(0);
        // SAFETY: between fork and exec, only system calls are allowed. `prepare` makes nothing else: `rustix` calls the
        // kernel directly, the vector is only read, and an error without a message allocates nothing.
        unsafe { command.pre_exec(prepare) };
        let mut child = command.spawn()?;
        let pid = Pid::from_child(&child);
        match pidfd_open(pid, PidfdFlags::empty()) {
            Ok(end) => Ok(Program {
                child,
                end,
                status: None,
            }),
            Err(error) => {
                // Without this nobody would notice its end. It is better not to have it.
                _ = child.kill();
                _ = child.wait();
                Err(error.into())
            }
        }
    }

    pub fn wait(&mut self, deadline: Instant) -> Option<ExitStatus> {
        while self.status.is_none() {
            if !ready(&self.end, Some(deadline)) {
                return None;
            }
            self.status = self.child.wait().ok();
        }
        self.status
    }

    /// Ends the program and what it has started, without asking.
    pub fn kill(&mut self) {
        if self.status.is_none() {
            // It can't have been given away yet, because nobody has collected the process.
            _ = rustix::process::kill_process_group(Pid::from_child(&self.child), Signal::KILL);
            self.status = self.child.wait().ok();
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Waits until there is something to read. `false` if that takes too long.
pub(crate) fn ready(fd: &impl std::os::fd::AsFd, deadline: Option<Instant>) -> bool {
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        let left = deadline.map(|d| timespec(d.saturating_duration_since(Instant::now())));
        match poll(&mut fds, left.as_ref()) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

pub(crate) fn timespec(time: std::time::Duration) -> rustix::event::Timespec {
    rustix::event::Timespec {
        tv_sec: time.as_secs() as _,
        tv_nsec: time.subsec_nanos() as _,
    }
}
