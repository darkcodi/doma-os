//! What systemd holds for this service while it is replaced or after a crash (`FDSTORE`): pieces of memory that nobody can change any more.
//! They are on no disk, and root is the only one who gets at them.

use rustix::fs::{MemfdFlags, SealFlags};
use rustix::net::{
    SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, sendmsg_addr,
};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, IoSlice, Read, Seek, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixDatagram;
use zeroize::Zeroizing;

/// More than any of these is.
const MOST: u64 = 1 << 20;

/// Where to send it. Without one, nothing is kept, and a restart asks for the password.
#[derive(Debug, Clone, Default)]
pub struct Shelf(Option<OsString>);

impl Shelf {
    pub fn of_systemd() -> Shelf {
        Shelf(std::env::var_os("NOTIFY_SOCKET"))
    }

    pub fn at(socket: impl Into<OsString>) -> Shelf {
        Shelf(Some(socket.into()))
    }

    /// Takes the place of what had this name.
    pub fn put(&self, name: &str, bytes: &[u8]) {
        let put = || {
            let memory =
                rustix::fs::memfd_create(name, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
            let mut memory = File::from(memory);
            memory.write_all(bytes)?;
            let all = SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL;
            rustix::fs::fcntl_add_seals(&memory, all)?;
            self.say(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), &[])?;
            self.say(&format!("FDSTORE=1\nFDNAME={name}"), &[memory.as_fd()])
        };
        if let Err(e) = put() {
            tracing::warn!("A restart of this service will ask for the password: {e}");
        }
    }

    pub fn take_away(&self, name: &str) {
        if let Err(e) = self.say(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), &[]) {
            tracing::error!("systemd still holds \"{name}\": {e}");
        }
    }

    /// For the start of the service: from now on it answers.
    pub fn is_ready(&self) {
        let _ = self.say("READY=1", &[]);
    }

    fn say(&self, line: &str, files: &[BorrowedFd<'_>]) -> io::Result<()> {
        let Some(socket) = &self.0 else {
            return Ok(());
        };
        let address = match socket.as_bytes() {
            [b'@', name @ ..] => SocketAddrUnix::new_abstract_name(name)?,
            path => SocketAddrUnix::new(path)?,
        };
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut along = SendAncillaryBuffer::new(&mut space);
        if !files.is_empty() {
            along.push(SendAncillaryMessage::ScmRights(files));
        }
        let from = UnixDatagram::unbound()?;
        let line = [IoSlice::new(line.as_bytes())];
        sendmsg_addr(&from, &address, &line, &mut along, SendFlags::NOSIGNAL)?;
        Ok(())
    }
}

/// What was kept, from its beginning.
pub fn read(file: OwnedFd) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut file = File::from(file);
    file.rewind()?;
    let length = file.metadata()?.len().min(MOST);
    // It never grows, so that no copy stays behind.
    let mut bytes = Zeroizing::new(vec![0; length as usize]);
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The sockets of this service and what was on the shelf, by their names. Only once, at the very start.
pub fn from_systemd() -> Vec<(String, OwnedFd)> {
    let variable = |name| std::env::var(name).ok();
    let own = std::process::id().to_string();
    if variable("LISTEN_PID").is_some_and(|process| process != own) {
        return Vec::new();
    }
    let count: i32 = variable("LISTEN_FDS")
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    let names = variable("LISTEN_FDNAMES").unwrap_or_default();
    // SAFETY: systemd hands over these numbers, and nothing else in this program has touched them yet.
    let files = (3..3 + count).map(|number| unsafe { OwnedFd::from_raw_fd(number) });
    let files: Vec<_> = names.split(':').map(String::from).zip(files).collect();
    for (_, file) in &files {
        let _ = rustix::io::fcntl_setfd(file, rustix::io::FdFlags::CLOEXEC);
    }
    files
}
