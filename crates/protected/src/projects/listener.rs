//! fanotify only asks the question. The separate post-open program allows the
//! operation only after an explicit answer for that exact opening.

use super::{ASK, Access, Maps, Projects, denied, hold, name, request};
use doma_permissions::{Gate, Request, Verdict};
use rustix::fs::{FileType, Mode, OFlags, ResolveFlags, fstat, openat2};
use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::{Instant, timeout_at};

/// The trusted launcher designates an ordinary folder before admission.
/// Pinning it grants nothing and does not yet intercept anybody's opens.
pub struct ReadFolder {
    home: PathBuf,
    path: PathBuf,
    dir: OwnedFd,
}

const BELOW: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_XDEV);

impl ReadFolder {
    pub fn open(home: &Path, path: &Path, owner: u32) -> io::Result<Self> {
        let relative = path.strip_prefix(home).map_err(|_| denied())?;
        if matches!(owner, 0 | u32::MAX)
            || home.parent().is_none()
            || relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."))
        {
            return Err(denied());
        }
        request(path, home, true, Access::Read)?;
        let root = hold(home)?;
        let dir = openat2(
            &root,
            relative,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::DIRECTORY,
            Mode::empty(),
            BELOW,
        )?;
        let info = fstat(&dir)?;
        if fstat(&root)?.st_uid != owner
            || info.st_uid != owner
            || info.st_mode & 0o022 != 0
            || name(dir.as_fd())?.as_os_str() != path.as_os_str()
        {
            return Err(denied());
        }
        Ok(Self {
            home: home.into(),
            path: path.into(),
            dir,
        })
    }

    // The folder can be moved while the question is on screen. Never ask
    // under its new name or use an old answer after a rename or replacement.
    fn child(&self, fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
        let path = name(fd)?;
        let leaf = path.file_name().ok_or_else(denied)?;
        if path.parent() != Some(self.path.as_path())
            || leaf.as_encoded_bytes().starts_with(b".")
            || name(self.dir.as_fd())? != self.path
        {
            return Err(denied());
        }
        let pin = openat2(
            &self.dir,
            leaf,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            BELOW,
        )?;
        let info = fstat(fd)?;
        let current = fstat(pin)?;
        if !FileType::from_raw_mode(info.st_mode).is_file()
            || info.st_nlink != 1
            || (info.st_dev, info.st_ino) != (current.st_dev, current.st_ino)
        {
            return Err(denied());
        }
        Ok(path)
    }
}

pub struct Listener<'a> {
    queue: AsyncFd<OwnedFd>,
    maps: Arc<Maps>,
    folder: &'a ReadFolder,
}

impl<'a> Listener<'a> {
    /// Mark only this inode's direct children, never a mount or filesystem.
    /// The broker keeps the pins independently of the lifetime of the queue.
    pub fn watch(projects: &mut Projects, folder: &'a ReadFolder) -> io::Result<Self> {
        let dir = &folder.dir;
        let inode = projects.maps.inode(dir.as_fd())?;
        if name(dir.as_fd())? != folder.path
            || !matches!(projects.maps.rules.get::<_, 1>(&inode), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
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
        projects.maps.rules.put(&inode, &[ASK as u64])?;
        Ok(Self {
            queue,
            maps: projects.maps.clone(),
            folder,
        })
    }

    /// Wait without consuming the event. Dropping the last listener here tests
    /// what happens to a still pending permission event when its reader dies.
    pub async fn ready(&self) -> io::Result<()> {
        self.queue.readable().await?.retain_ready();
        Ok(())
    }

    /// Reading and answering are separate so other opens can keep flowing.
    pub async fn next(&self) -> io::Result<Opening<'_>> {
        loop {
            let mut ready = self.queue.readable().await?;
            if let Ok(result) = ready.try_io(|_| Opening::read(self)) {
                return result;
            }
        }
    }
}

pub struct Opening<'a> {
    listener: &'a Listener<'a>,
    file: OwnedFd,
    thread: u64,
    since: Instant,
    answered: bool,
}

impl<'a> Opening<'a> {
    /// Only the service can remember a choice. A timeout never writes a grant.
    pub async fn answer(mut self, gate: &dyn Gate, patience: Duration) -> io::Result<()> {
        let deadline = self.since + patience;
        let maps = &self.listener.maps;
        let pending = match maps.pending.get::<_, 3>(&self.thread) {
            // Somebody outside this app also opened a watched file. There is
            // no ticket for that. The kernel still checks every managed caller.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return self.reply(true),
            other => other?,
        };
        let [inode, time, _] = pending;
        let fd = self.file.as_fd();
        let folder = self.listener.folder;
        let allowed = if maps.inode(fd)? == inode
            && let Ok(path) = folder.child(fd)
            && let Ok(query) = request(&path, &folder.home, false, Access::Read)
            && approved(gate, query, deadline).await
            && folder.child(fd).is_ok_and(|now| now == path)
            && maps.pending.get::<_, 3>(&self.thread)? == pending
            && Instant::now() < deadline
        {
            maps.answers.put(&self.thread, &[time])?;
            true
        } else {
            maps.pending.remove(&self.thread)?;
            false
        };
        self.reply(allowed)
    }

    fn read(listener: &'a Listener<'a>) -> io::Result<Self> {
        // FAN_REPORT_TID, without any variable-length information records.
        let mut bytes = [0u8; 24];
        let n = rustix::io::read(listener.queue.get_ref(), &mut bytes)?;
        let word = |at| i32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
        if n != bytes.len() || word(16) < 0 {
            return Err(io::Error::other("fanotify lost an event"));
        }
        // SAFETY: On a permission event the kernel sends a newly opened fd.
        let file = unsafe { OwnedFd::from_raw_fd(word(16)) };
        let event = Self {
            listener,
            file,
            thread: word(20) as u64,
            since: Instant::now(),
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
        if rustix::io::write(self.listener.queue.get_ref(), &bytes)? != bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.answered = true;
        Ok(())
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        if !self.answered {
            let _ = self.reply(false);
        }
    }
}

pub(super) async fn approved(gate: &dyn Gate, query: Request, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let answer = match gate.look(&query) {
        Verdict::Ask => timeout_at(deadline, gate.ask_until(query.clone(), deadline.into_std()))
            .await
            .unwrap_or(Verdict::No),
        verdict => verdict,
    };
    answer == Verdict::Yes
        && matches!(gate.peek(&query), Verdict::Yes | Verdict::Ask)
        && Instant::now() < deadline
}

#[test]
fn only_the_same_visible_child_of_the_pinned_folder_can_resume() -> io::Result<()> {
    use std::{fs, os::unix::fs::DirBuilderExt};
    let home = std::env::temp_dir().join(format!("doma-open-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&home)?;
    let check = || -> io::Result<()> {
        let inbox = home.join("Inbox");
        fs::create_dir(&inbox)?;
        let folder = ReadFolder::open(&home, &inbox, rustix::process::geteuid().as_raw())?;
        let path = inbox.join("note");
        fs::write(&path, "original")?;
        let file = hold(&path)?;
        let check = || folder.child(file.as_fd());
        assert_eq!(check()?, path);
        let alias = inbox.join(".private");
        fs::hard_link(&path, &alias)?;
        assert!(check().is_err());
        fs::remove_file(&alias)?;
        fs::rename(&path, &alias)?;
        assert!(check().is_err());
        fs::rename(&alias, &path)?;
        assert_eq!(check()?, path);
        fs::rename(&inbox, home.join(".private"))?;
        fs::create_dir(&inbox)?;
        fs::write(&path, "replacement")?;
        assert!(check().is_err());
        assert!(folder.child(hold(&path)?.as_fd()).is_err());
        Ok(())
    };
    let result = check();
    fs::remove_dir_all(home)?;
    result
}
