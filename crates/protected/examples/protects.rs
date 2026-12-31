//! A service as small as it can be: `protects FOLDER FILE` protects a folder, and lets systemd keep the protection. If the file
//! is there, it dies at once. `tests/kernel/service.rs` starts it in the small virtual machine.

use std::io::{self, IoSlice};
use std::mem::MaybeUninit;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};

use doma_protected::Protection;
use rustix::net::{
    AddressFamily, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix,
    SocketType, sendmsg_addr, socket,
};

fn main() -> io::Result<()> {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(folder), Some(dies)) = (arguments.next(), arguments.next()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if dies.exists() {
        return Err(io::Error::other("as it was told"));
    }
    // Whatever an earlier one has left protects until this one does. Its names say which one it was.
    let before = std::env::var("LISTEN_FDNAMES").unwrap_or_default();
    let before: Vec<&str> = before.split(':').filter(|name| !name.is_empty()).collect();
    let generation = match before.first() {
        Some(name) if name.starts_with("even") => "odd",
        _ => "even",
    };
    let mut protection = Protection::start()?;
    protection.protect(&folder, 1, false)?;
    for (name, fd) in protection.descriptors() {
        tell(
            &format!("FDSTORE=1\nFDPOLL=0\nFDNAME={generation}-{name}"),
            Some(fd),
        )?;
    }
    for name in before.iter().filter(|name| !name.starts_with(generation)) {
        tell(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), None)?;
    }
    tell("READY=1", None)?;
    loop {
        std::thread::park();
    }
}

/// `sd_notify`, with or without a descriptor.
fn tell(what: &str, fd: Option<BorrowedFd>) -> io::Result<()> {
    let Some(place) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    let socket = socket(AddressFamily::UNIX, SocketType::DGRAM, None)?;
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = SendAncillaryBuffer::new(&mut room);
    let fds: Vec<BorrowedFd> = fd.into_iter().collect();
    if !fds.is_empty() {
        more.push(SendAncillaryMessage::ScmRights(&fds));
    }
    let place = SocketAddrUnix::new(Path::new(&place))?;
    sendmsg_addr(
        &socket,
        &place,
        &[IoSlice::new(what.as_bytes())],
        &mut more,
        SendFlags::empty(),
    )?;
    Ok(())
}
