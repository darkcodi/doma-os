//! fanotify only asks the question. The separate post-open program allows the
//! operation only after an explicit answer for that exact opening.

use super::{ASK, Access, Projects, denied, hold, name, request};
use doma_permissions::{Gate, Request, Verdict};
use rustix::fs::{FileType, fstat};
use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::{Instant, timeout_at};

pub struct Listener {
    queue: AsyncFd<OwnedFd>,
    group: u64,
}

impl Listener {
    /// A question may arise for an unanticipated file directly in this folder.
    /// Mark only the test folder, never all opens on the system. The trusted
    /// broker owns the listener, and the launcher owns the independent links.
    pub fn watch(projects: &mut Projects, folder: &Path) -> io::Result<Self> {
        let dir = hold(folder)?;
        if !FileType::from_raw_mode(fstat(&dir)?.st_mode).is_dir() {
            return Err(denied());
        }
        let flags =
            libc::FAN_CLOEXEC | libc::FAN_NONBLOCK | libc::FAN_CLASS_CONTENT | libc::FAN_REPORT_TID;
        // SAFETY: No pointers, and the returned descriptor is owned by us.
        let queue = unsafe { libc::fanotify_init(flags, (libc::O_RDONLY | libc::O_CLOEXEC) as _) };
        if queue < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The successful call above returned a fresh descriptor.
        let queue = unsafe { AsyncFd::register(OwnedFd::from_raw_fd(queue))? };
        let path = CString::new(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
        let mask = libc::FAN_OPEN_PERM | libc::FAN_EVENT_ON_CHILD;
        // SAFETY: Both descriptors and the terminated path stay alive through the call.
        if unsafe {
            libc::fanotify_mark(
                queue.as_raw_fd(),
                libc::FAN_MARK_ADD,
                mask,
                libc::AT_FDCWD,
                path.as_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        let inode = projects.maps.inode(dir.as_fd())?;
        if projects.held.contains_key(&inode) {
            return Err(denied());
        }
        projects.maps.rules.put(&inode, &[ASK as u64])?;
        projects.held.insert(inode, dir);
        Ok(Self {
            queue,
            group: projects.group,
        })
    }

    /// Wait without consuming the event. Dropping the last listener here tests
    /// what happens to a still pending permission event when its reader dies.
    pub async fn ready(&self) -> io::Result<()> {
        self.queue.readable().await?.retain_ready();
        Ok(())
    }

    /// Process one event. The service deduplicates equal questions. Only the
    /// service can remember a choice. A timeout never writes a grant.
    pub async fn answer(
        &self,
        projects: &Projects,
        gate: &dyn Gate,
        home: &Path,
        patience: Duration,
    ) -> io::Result<()> {
        if projects.group != self.group {
            return Err(denied());
        }
        let mut event = loop {
            let mut ready = self.queue.readable().await?;
            if let Ok(result) = ready.try_io(|queue| Event::read(queue.get_ref())) {
                break result?;
            }
        };
        let deadline = Instant::now() + patience;
        let maps = &projects.maps;
        let pending = match maps.pending.get::<_, 3>(&event.thread) {
            // Somebody outside this app also opened a watched file. There is
            // no ticket for that. The kernel still checks every managed caller.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return event.reply(true),
            other => other?,
        };
        let [inode, time, _] = pending;
        let fd = event.file.as_fd();
        let path = name(fd)?;
        if maps.inode(fd)? != inode || fstat(fd)?.st_nlink != 1 {
            return event.reply(false);
        }
        let query = request(&path, home, false, Access::Read)?;
        if !approved(gate, query, deadline).await
            || name(fd)? != path
            || fstat(fd)?.st_nlink != 1
            || maps.pending.get::<_, 3>(&event.thread)? != pending
        {
            return event.reply(false);
        }
        maps.answers.put(&event.thread, &[time])?;
        event.reply(true)
    }
}

pub(super) async fn approved(gate: &dyn Gate, query: Request, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let answer = match gate.look(&query) {
        Verdict::Ask => timeout_at(deadline, gate.ask_until(query, deadline.into_std()))
            .await
            .unwrap_or(Verdict::No),
        verdict => verdict,
    };
    answer == Verdict::Yes && Instant::now() < deadline
}

struct Event<'a> {
    queue: &'a OwnedFd,
    file: OwnedFd,
    thread: u64,
    answered: bool,
}

impl<'a> Event<'a> {
    fn read(queue: &'a OwnedFd) -> io::Result<Self> {
        // FAN_REPORT_TID, without any variable-length information records.
        let mut bytes = [0u8; 24];
        let n = rustix::io::read(queue, &mut bytes)?;
        let word = |at| i32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
        if n != bytes.len() || word(16) < 0 {
            return Err(io::Error::other("fanotify lost an event"));
        }
        // SAFETY: On a permission event the kernel sends a newly opened fd.
        let file = unsafe { OwnedFd::from_raw_fd(word(16)) };
        let event = Self {
            queue,
            file,
            thread: word(20) as u64,
            answered: false,
        };
        let mask = u64::from_ne_bytes(bytes[8..16].try_into().unwrap());
        if word(0) != 24 || bytes[4] != 3 || mask != libc::FAN_OPEN_PERM || word(20) <= 0 {
            return Err(denied());
        }
        Ok(event)
    }

    fn reply(&mut self, allow: bool) -> io::Result<()> {
        let response = if allow {
            libc::FAN_ALLOW
        } else {
            libc::FAN_DENY
        };
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&self.file.as_raw_fd().to_ne_bytes());
        bytes[4..].copy_from_slice(&response.to_ne_bytes());
        if rustix::io::write(self.queue, &bytes)? != bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.answered = true;
        Ok(())
    }
}

impl Drop for Event<'_> {
    fn drop(&mut self) {
        if !self.answered {
            let _ = self.reply(false);
        }
    }
}
