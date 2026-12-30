//! polkit asks an agent about a session only if a process of that session has registered it, and the guard is in none. So a short-lived
//! copy of this program goes into the session, opens a connection to the message bus there, and hands it back. For the bus and for
//! polkit, whoever has opened a connection is the one at its end.

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use std::io::{self, IoSlice, IoSliceMut, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

/// The bus of the system. Nobody but root can put another one there.
const BUS: &str = "/run/dbus/system_bus_socket";
const PATIENCE: Duration = Duration::from_secs(10);

/// What the copy does: `doma-guard-service visit GROUP`. `group` is the folder of the session's group of the kernel, and the standard
/// input a socket to whoever wants the connection. It stays there until that one is closed.
pub fn visit(group: &Path) -> io::Result<()> {
    std::fs::write(group.join("cgroup.procs"), "0")?;
    let bus = UnixStream::connect(BUS)?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = SendAncillaryBuffer::new(&mut space);
    let fds = [bus.as_fd()];
    along.push(SendAncillaryMessage::ScmRights(&fds));
    let stdin = io::stdin();
    sendmsg(
        &stdin,
        &[IoSlice::new(b"!")],
        &mut along,
        SendFlags::empty(),
    )?;
    stdin.lock().read_to_end(&mut Vec::new()).map(drop)
}

/// A connection that was opened inside of the session. The visitor has to be there until polkit has looked, so keep both until then.
pub struct Visit {
    pub bus: std::os::unix::net::UnixStream,
    _door: UnixStream,
    _visitor: Child,
}

pub async fn send(group: &Path) -> io::Result<Visit> {
    let (own, theirs) = UnixStream::pair()?;
    let visitor = Command::new(std::env::current_exe()?)
        .arg("visit")
        .arg(group)
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    own.set_read_timeout(Some(PATIENCE))?;
    let door = own.try_clone()?;
    let got = tokio::task::spawn_blocking(move || receive(&own)).await;
    let bus = got.map_err(io::Error::other)??;
    Ok(Visit {
        bus,
        _door: door,
        _visitor: visitor,
    })
}

fn receive(from: &UnixStream) -> io::Result<UnixStream> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    recvmsg(
        from,
        &mut [IoSliceMut::new(&mut byte)],
        &mut along,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let fds = along.drain().find_map(|message| match message {
        RecvAncillaryMessage::ScmRights(mut fds) => fds.next(),
        _ => None,
    });
    let fd = fds.ok_or_else(|| io::Error::other("the visitor brought nothing back"))?;
    Ok(fd.into())
}
