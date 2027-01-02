//! The launcher can die without running Drop. Re-exec before admission so
//! this process keeps neither the launcher's memory nor its other handles.
use super::{Events, GROUPS, RECORDS, protected};
use crate::{number, refused};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{OFlags, fcntl_getfl, fstat, fstatfs},
    net::sockopt::socket_peercred,
    process::{Pid, PidfdFlags, geteuid, getpid, getppid, pidfd_open},
    time::Timespec,
};
use std::{
    fs::{self, File},
    io::{self, Read},
    net::Shutdown,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const MODE: &str = "--watch-managed-group";
const LIMIT: Duration = Duration::from_secs(3);

pub(super) struct Watch {
    child: Child,
    control: UnixStream,
    kill: File,
    record: File,
}

impl Watch {
    pub(super) fn start(folder: &Path, registration: &Path) -> io::Result<Self> {
        let kill = File::options()
            .write(true)
            .open(folder.join("cgroup.kill"))?;
        let record = File::open(registration)?;
        let (mut control, socket) = UnixStream::pair()?;
        control.set_read_timeout(Some(LIMIT))?;
        let mut command = Command::new("/proc/self/exe");
        command
            .arg(MODE)
            .env_clear()
            .current_dir("/")
            .stdin(kill.try_clone()?)
            .stdout(Stdio::from(OwnedFd::from(socket)))
            .stderr(record.try_clone()?);
        // SAFETY: only async-signal-safe system calls between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        3u32,
                        u32::MAX,
                        libc::CLOSE_RANGE_CLOEXEC,
                    ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        drop(command);
        let mut ready = [0];
        if control.read_exact(&mut ready).is_err() || ready != [1] {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("managed group watch failed to start"));
        }
        Ok(Self {
            child,
            control,
            kill,
            record,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Explicit shutdown works even if a concurrent fork copied the socket.
        let _ = self.control.shutdown(Shutdown::Write);
        let ended = pidfd_open(Pid::from_child(&self.child), PidfdFlags::empty());
        if !ended.is_ok_and(|fd| wait(&fd, PollFlags::IN, Instant::now() + LIMIT + LIMIT).is_ok()) {
            let _ = self.child.kill();
        }
        if !self.child.wait().is_ok_and(|status| status.success()) {
            // Even a failed helper cannot leave a live group on normal exit.
            let _ = finish(self.kill.as_fd(), self.record.as_fd(), getpid());
        }
    }
}

/// Call at the start of each launcher, before handling any other arguments.
pub fn watch_group() {
    if std::env::args_os().skip(1).eq([MODE]) {
        std::process::exit(i32::from(run().is_err()));
    }
}

fn run() -> io::Result<()> {
    let (kill, control, record) = (io::stdin(), io::stdout(), io::stderr());
    let peer = socket_peercred(&control)?;
    let owner = doma_who::other_end(control.as_fd())?;
    if !geteuid().is_root()
        || !peer.uid.is_root()
        || getppid() != Some(peer.pid)
        || number(owner.as_fd())? != peer.pid.as_raw_pid()
    {
        return Err(refused());
    }
    let kill = kill.as_fd();
    let record = record.as_fd();
    paths(kill, record, peer.pid)?;
    // A fork may hold the control socket open. The pidfd still reports
    // the death of the original launcher.
    let mut fds = [
        PollFd::new(&owner, PollFlags::IN),
        PollFd::new(&control, PollFlags::IN),
    ];
    if rustix::io::write(&control, &[1]) == Ok(1) {
        while poll(&mut fds, None) == Err(rustix::io::Errno::INTR) {}
    }
    finish(kill, record, peer.pid)
}

fn name(path: &Path, launcher: Pid) -> io::Result<&str> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(refused)?;
    if path.parent() != Some(Path::new(RECORDS))
        || !name.split_once('-').is_some_and(|(pid, slot)| {
            pid == launcher.as_raw_pid().to_string()
                && slot.parse::<usize>().is_ok_and(|n| n.to_string() == slot)
        })
    {
        return Err(refused());
    }
    Ok(name)
}

fn same(fd: BorrowedFd<'_>, path: &Path) -> io::Result<()> {
    let here = protected(path)?;
    let held = fstat(fd)?;
    if !here.is_file() || (held.st_dev, held.st_ino) != (here.dev(), here.ino()) {
        return Err(refused());
    }
    Ok(())
}

// Both names come from pinned kernel objects. No target argument or writable
// selector. Recheck both inodes before unlinking, even on the fallback path.
fn paths(
    kill: BorrowedFd<'_>,
    record: BorrowedFd<'_>,
    launcher: Pid,
) -> io::Result<(PathBuf, PathBuf)> {
    let registration = fs::read_link(format!("/proc/self/fd/{}", record.as_raw_fd()))?;
    let folder = Path::new(GROUPS).join(name(&registration, launcher)?);
    same(record, &registration)?;
    same(kill, &folder.join("cgroup.kill"))?;
    if fstatfs(kill)?.f_type != 0x63677270
        || !fcntl_getfl(kill)?.contains(OFlags::WRONLY)
        || fcntl_getfl(record)?.intersects(OFlags::WRONLY | OFlags::RDWR | OFlags::PATH)
        || !fs::read_to_string(&registration)?
            .starts_with(&format!("{} ", protected(&folder)?.ino()))
    {
        return Err(refused());
    }
    Ok((folder, registration))
}

fn wait(fd: &impl AsFd, flags: PollFlags, deadline: Instant) -> io::Result<()> {
    let mut fds = [PollFd::new(fd, flags)];
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        let timeout = Timespec::try_from(left).unwrap();
        match poll(&mut fds, Some(&timeout)) {
            Err(rustix::io::Errno::INTR) => continue,
            Ok(1) if fds[0].revents().intersects(flags) => return Ok(()),
            _ => return Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl super::Group {
    /// After closing admission and issuing cgroup.kill, retain the pinned
    /// policies until the last exiting child has actually left the group.
    pub fn wait_until_empty(&self) -> io::Result<()> {
        wait_until_empty(self.events()?)
    }
}

fn wait_until_empty(events: Events) -> io::Result<()> {
    let deadline = Instant::now() + LIMIT;
    while !events.empty()? {
        wait(&events, PollFlags::PRI, deadline)?;
    }
    Ok(())
}

fn finish(kill: BorrowedFd<'_>, record: BorrowedFd<'_>, launcher: Pid) -> io::Result<()> {
    // Only this descriptor can terminate anything, even if a name has gone.
    if rustix::io::write(kill, b"1")? != 1 {
        return Err(refused());
    }
    let (folder, registration) = paths(kill, record, launcher)?;
    wait_until_empty(Events::open(&folder)?)?;
    paths(kill, record, launcher)?;
    fs::remove_dir(folder)?;
    fs::remove_file(registration)
}

#[test]
fn only_the_launchers_own_registration_names_its_group() {
    let launcher = Pid::from_raw(123).unwrap();
    assert_eq!(
        name(Path::new("/run/doma-launch/123-7"), launcher).unwrap(),
        "123-7"
    );
    for path in [
        "/run/doma-launch/124-7",
        "/run/doma-launch/123-07",
        "/run/doma-launch/123-7/sub",
        "/run/doma-launch/123-7 (deleted)",
        "/tmp/123-7",
        "/run/doma-launch/123-",
    ] {
        assert!(name(Path::new(path), launcher).is_err());
    }
}
