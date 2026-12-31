//! systemd keeps the protection while this service is gone. Each service that starts puts a new one beside the old one, and lets go of that
//! once the new one knows everything.

use doma_protected::Protection;
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::net::{
    AddressFamily, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix,
    SocketType, sendmsg_addr, socket,
};
use std::collections::BTreeSet;
use std::io::{self, IoSlice};
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;

/// The first descriptor that systemd hands over.
const FIRST: RawFd = 3;

/// What an earlier service has left. It protects until this is dropped **and** systemd has let go of it.
#[derive(Debug, Default)]
pub struct Before {
    held: Vec<OwnedFd>,
    /// Such as `files-12-hook`.
    names: BTreeSet<String>,
}

impl Before {
    /// Takes them from systemd. **Call this first in `main`,** before anything else has opened or started something: a window or a command
    /// of Nix that inherits one of these would keep the old protection.
    pub fn take() -> Before {
        let number = |name: &str| std::env::var(name).ok()?.parse::<i32>().ok();
        let own = i32::try_from(std::process::id()).ok();
        let many = number("LISTEN_FDS").filter(|_| number("LISTEN_PID") == own);
        let names = std::env::var("LISTEN_FDNAMES").unwrap_or_default();
        let held = (0..many.unwrap_or(0).max(0)).filter_map(|at| {
            let fd = FIRST + at;
            // SAFETY: systemd has opened these for this process, and nobody else knows of them. One that isn't open is only asked about.
            unsafe {
                fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::CLOEXEC).ok()?;
                Some(OwnedFd::from_raw_fd(fd))
            }
        });
        Before {
            held: held.collect(),
            names: names
                .split(':')
                .filter(|name| name.starts_with("files-"))
                .map(String::from)
                .collect(),
        }
    }

    /// One that a service before this one could have left.
    #[cfg(test)]
    pub fn made_up() -> Before {
        let held = std::fs::File::open("/dev/null").map(OwnedFd::from);
        Before {
            held: held.into_iter().collect(),
            names: BTreeSet::from(["files-1-hook".into()]),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The number of the last protection that systemd has.
    fn last(&self) -> u64 {
        let numbers = self
            .names
            .iter()
            .filter_map(|name| name.split('-').nth(1)?.parse().ok());
        numbers.max().unwrap_or(0)
    }
}

/// Hands the new protection to systemd, and lets go of the one before.
pub fn change(before: Before, now: &Protection) -> io::Result<()> {
    let number = before.last() + 1;
    for (name, fd) in now.descriptors() {
        // Without `FDPOLL`, systemd would look at each of them again and again.
        tell(
            &format!("FDSTORE=1\nFDPOLL=0\nFDNAME=files-{number}-{name}"),
            Some(fd),
        )?;
    }
    for name in &before.names {
        tell(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), None)?;
    }
    Ok(())
}

/// Ends the protection of an earlier service, without a new one.
pub fn let_go(before: Before) -> io::Result<()> {
    for name in &before.names {
        tell(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), None)?;
    }
    Ok(())
}

/// `sd_notify`, with or without a descriptor. Without systemd, nothing happens.
fn tell(what: &str, fd: Option<BorrowedFd>) -> io::Result<()> {
    let Some(place) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    let socket = socket(AddressFamily::UNIX, SocketType::DGRAM, None)?;
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = SendAncillaryBuffer::new(&mut room);
    let fds: Vec<BorrowedFd> = fd.into_iter().collect();
    if !fds.is_empty() {
        along.push(SendAncillaryMessage::ScmRights(&fds));
    }
    let place = SocketAddrUnix::new(Path::new(&place))?;
    let text = [IoSlice::new(what.as_bytes())];
    sendmsg_addr(&socket, &place, &text, &mut along, SendFlags::empty())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_protection_has_a_number_of_its_own() {
        let mut before = Before::default();
        assert_eq!(before.last(), 0);
        // One that was cut off while it changed them has left two.
        before.names = ["files-9-hook", "files-10-hook", "files-10-watch", "files-x"]
            .map(String::from)
            .into();
        assert_eq!(before.last(), 10);
    }
}
