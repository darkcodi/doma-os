//! The caller of a service. Only the launcher creates groups at the root of
//! the hierarchy and writes registrations, before starting any code of the app.
//! An app's name, launcher PID or membership of a user scope proves nothing.
//! See docs/PROOF_IDENTITY.md.

pub mod group;
pub mod launch;
pub mod picker;

use rustix::{
    event::{PollFd, PollFlags, poll},
    process::{Pid, PidfdFlags, pidfd_open},
    time::Timespec,
};
use std::{
    fs,
    io::{self, ErrorKind},
    os::{
        fd::{AsRawFd, BorrowedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
};

pub const GROUPS: &str = "/sys/fs/cgroup/doma-managed";
pub const RECORDS: &str = "/run/doma-launch";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    pub app: String,
    /// The cgroup v2 ID, also used by the kernel programs.
    pub group: u64,
}

fn refused() -> io::Error {
    io::Error::new(
        ErrorKind::PermissionDenied,
        "no verified app for this caller",
    )
}

/// For an already authenticated, live caller. If a request may wait in a
/// queue, hold the peer pidfd at receipt and use [`registered`] instead.
pub fn registered_pid(pid: i32) -> io::Result<Option<Identity>> {
    if pid <= 0 {
        return Err(refused());
    }
    let held = pidfd_open(Pid::from_raw(pid).ok_or_else(refused)?, PidfdFlags::empty())?;
    use std::os::fd::AsFd;
    registered(held.as_fd())
}

fn number(caller: BorrowedFd<'_>) -> io::Result<i32> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", caller.as_raw_fd()))?;
    info.lines()
        .find_map(|line| line.strip_prefix("Pid:"))
        .and_then(|s| s.trim().parse().ok())
        .filter(|&pid| pid > 0)
        .ok_or_else(refused)
}

fn slot(group: &str) -> io::Result<Option<&str>> {
    let Some(path) = group.strip_prefix("/doma-managed") else {
        return Ok(None);
    };
    if !path.is_empty() && !path.starts_with('/') {
        return Ok(None);
    }
    let name = path.strip_prefix('/').ok_or_else(refused)?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err(refused());
    }
    Ok(Some(name))
}

/// All ancestors from the root of the machine must be protected. Never
/// follow an untrusted component, even when the final file belongs to root.
pub fn protected(path: &Path) -> io::Result<fs::Metadata> {
    if !path.is_absolute() {
        return Err(refused());
    }
    let mut here = Path::new("/").to_owned();
    let mut metadata = fs::metadata(&here)?;
    for piece in path.components() {
        here.push(piece);
        metadata = fs::symlink_metadata(&here)?;
        if metadata.uid() != 0
            || metadata.is_symlink()
            || metadata.mode() & 0o022 != 0
                && !(here == Path::new("/nix/store") && metadata.mode() & 0o1000 != 0)
        {
            return Err(refused());
        }
    }
    Ok(metadata)
}

fn record(text: &str, group: u64, owner: u32) -> io::Result<Identity> {
    let mut parts = text.splitn(3, ' ');
    let id = parts.next().and_then(|s| s.parse::<u64>().ok());
    let uid = parts.next().and_then(|s| s.parse::<u32>().ok());
    let app = parts
        .next()
        .filter(|s| doma_permissions::is_app(s))
        .ok_or_else(refused)?;
    if group == 0 || id != Some(group) || owner == 0 || uid != Some(owner) {
        return Err(refused());
    }
    Ok(Identity {
        app: app.to_owned(),
        group,
    })
}

/// Use with a pidfd from the kernel, e.g. SO_PEERPIDFD. `Ok(None)` means
/// outside the managed subtree. A stale, missing or incomplete registration
/// inside it is always an error. Never treat an error as an unmanaged caller.
/// The service runs in the launcher's mount, PID and cgroup namespaces.
pub fn registered(caller: BorrowedFd<'_>) -> io::Result<Option<Identity>> {
    Ok(lookup(caller, None)?.map(|(who, _)| who))
}

/// D-Bus supplies both ProcessFD and ProcessID. Check that the original
/// process is the one whose files the service will look up by number.
pub fn registered_peer(caller: BorrowedFd<'_>, pid: u32) -> io::Result<Option<Identity>> {
    Ok(lookup(caller, Some(pid))?.map(|(who, _)| who))
}

/// A service with a lasting grant watches this file and checks the identity
/// again after installing the watch. Only managed callers have a registration.
pub fn registration(caller: BorrowedFd<'_>) -> io::Result<PathBuf> {
    lookup(caller, None)?
        .map(|(_, path)| path)
        .ok_or_else(refused)
}

fn lookup(
    caller: BorrowedFd<'_>,
    expected: Option<u32>,
) -> io::Result<Option<(Identity, PathBuf)>> {
    let pid = number(caller)?;
    if expected.is_some_and(|wanted| wanted != pid.cast_unsigned()) {
        return Err(refused());
    }
    let membership = || fs::read_to_string(format!("/proc/{pid}/cgroup"));
    let before = membership()?;
    let group = before
        .lines()
        .find_map(|s| s.strip_prefix("0::"))
        .ok_or_else(refused)?;
    let identity = if let Some(name) = slot(group)? {
        let folder = Path::new(GROUPS).join(name);
        let registration = Path::new(RECORDS).join(name);
        let here = protected(&folder)?;
        let file = protected(&registration)?;
        if !here.is_dir() || !file.is_file() || file.len() > 256 {
            return Err(refused());
        }
        for control in ["cgroup.procs", "cgroup.threads"] {
            protected(&folder.join(control))?;
        }
        let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
        let users = status
            .lines()
            .find_map(|s| s.strip_prefix("Uid:"))
            .ok_or_else(refused)?;
        let users = users
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| refused())?;
        if users.len() != 4 || !users.iter().all(|user| *user == users[0]) {
            return Err(refused());
        }
        let who = record(&fs::read_to_string(&registration)?, here.ino(), users[0])?;
        Some((who, registration))
    } else {
        None
    };
    // The original may have exited and the number may have been reused
    // during the lookup. Also reject zombies and a concurrent group change.
    let mut exit = [PollFd::from_borrowed_fd(caller, PollFlags::IN)];
    if membership()? != before
        || number(caller)? != pid
        || poll(&mut exit, Some(&Timespec::default()))? != 0
    {
        return Err(refused());
    }
    Ok(identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_a_name_nor_an_unregistered_subgroup_is_an_app() {
        assert_eq!(slot("/user.slice/doma-managed/10-2").unwrap(), None);
        assert_eq!(slot("/doma-managed-copy/10-2").unwrap(), None);
        assert_eq!(slot("/doma-managed/10-2").unwrap(), Some("10-2"));
        for path in [
            "/doma-managed",
            "/doma-managed/",
            "/doma-managed/10-2/sub",
            "/doma-managed/..",
            "/doma-managed/firefox",
        ] {
            assert!(slot(path).is_err());
        }
        assert_eq!(record("64 1000 app.one", 64, 1000).unwrap().app, "app.one");
        for line in [
            "65 1000 app.one",
            "64 1001 app.one",
            "64 1000 ../app",
            "64 1000 app\nother",
            "64 1000",
        ] {
            assert!(record(line, 64, 1000).is_err());
        }
        assert!(protected(Path::new("/tmp")).is_err());
    }

    #[test]
    fn the_bus_pid_must_match_the_original_process() {
        use std::os::fd::AsFd;
        let pid = std::process::id();
        let held = pidfd_open(
            Pid::from_raw(pid.cast_signed()).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        assert_eq!(registered_peer(held.as_fd(), pid).unwrap(), None);
        assert!(registration(held.as_fd()).is_err());
        for wrong in [0, pid + 1, u32::MAX] {
            assert!(registered_peer(held.as_fd(), wrong).is_err());
        }
    }

    #[test]
    fn reject_non_process_handles_and_exited_peers() {
        use std::os::fd::AsFd;
        use std::process::Command;
        let file = fs::File::open("/dev/null").unwrap();
        assert!(registered(file.as_fd()).is_err());
        let mut child = Command::new("true").spawn().unwrap();
        let fd = pidfd_open(
            Pid::from_raw(child.id() as i32).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        child.wait().unwrap();
        assert!(registered(fd.as_fd()).is_err());
        assert!(registered_pid(0).is_err());
        assert!(registered_pid(-1).is_err());
    }
}

/// In the normal session there are no managed clients. A lookup failure is
/// never evidence that the launcher is absent. All peers must use the same
/// mount and cgroup namespaces as the launcher.
pub fn active() -> bool {
    !matches!(Path::new(GROUPS).try_exists(), Ok(false))
}

/// Check the kernel's original peer at accept, before handing off the socket.
pub fn peer(socket: BorrowedFd<'_>) -> io::Result<Option<Identity>> {
    use std::os::fd::AsFd;
    if !active() {
        return Ok(None);
    }
    registered(doma_who::other_end(socket)?.as_fd())
}

impl Identity {
    /// Separate from all room names (app IDs can't contain a slash). A new
    /// launch never inherits a paste gesture or a pending one-time answer.
    pub fn clipboard(&self) -> String {
        format!("/doma-managed/{}", self.group)
    }
}
