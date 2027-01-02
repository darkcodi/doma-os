//! The guest's parent stands in for the compositor. No desktop, protocol
//! implementation or session data is needed to check the kernel hooks.
use super::{Child, Projects, refused, start, subject, wait};
use rustix::{
    fs::{MemfdFlags, Mode, SealFlags, fcntl_add_seals, memfd_create, mkfifoat},
    net::{
        RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
        SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
    },
    pipe::pipe,
    process::{PidfdFlags, getpid, pidfd_open},
};
use std::{
    fs::{self, File},
    io::{self, IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            fs::FileExt,
            fs::MetadataExt,
            fs::chown,
            net::{UnixDatagram, UnixListener, UnixStream},
        },
    },
    path::Path,
    time::Duration,
};

fn memory(sealed: bool) -> io::Result<File> {
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let mut file = File::from(memfd_create("keyboard", flags)?);
    file.write_all(b"keys")?;
    if sealed {
        let seals = SealFlags::SEAL | SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK;
        fcntl_add_seals(&file, seals)?;
    }
    Ok(file)
}

fn send(socket: &UnixStream, fd: impl AsFd) -> io::Result<()> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = SendAncillaryBuffer::new(&mut space);
    let files = [fd.as_fd()];
    if !along.push(SendAncillaryMessage::ScmRights(&files))
        || sendmsg(
            socket,
            &[IoSlice::new(b"f")],
            &mut along,
            SendFlags::NOSIGNAL,
        )? != 1
    {
        return Err(io::Error::other("could not send the test descriptor"));
    }
    Ok(())
}

fn receive(socket: &UnixStream) -> io::Result<File> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    let got = recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut byte)],
        &mut along,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    if got.bytes != 1 || byte != *b"f" {
        return Err(io::Error::other("missing test message"));
    }
    // When file_receive refuses, Linux delivers the byte without the descriptor.
    match along.drain().next() {
        Some(RecvAncillaryMessage::ScmRights(mut fds)) => fds
            .next()
            .map(File::from)
            .ok_or_else(|| io::Error::other("missing descriptor")),
        None if got.flags.contains(ReturnFlags::CTRUNC) => {
            Err(io::ErrorKind::PermissionDenied.into())
        }
        _ => Err(io::Error::other("unexpected ancillary data")),
    }
}

pub(super) fn without(group: &Path, home: &Path) -> io::Result<Child> {
    let (server, client) = UnixStream::pair()?;
    send(&server, memory(true)?)?;
    send(&server, pipe()?.1)?;
    start(group, home, client, |socket| {
        refused(receive(socket))?;
        refused(receive(socket))?;
        let (reader, _) = pipe()?;
        refused(File::from(reader).read(&mut [0]))?;
        subject()
    })
}

fn keymap(file: File) -> io::Result<()> {
    let mut bytes = [0; 4];
    file.read_exact_at(&mut bytes, 0)?;
    refused(file.write_at(b"x", 0))?;
    // SAFETY: This is the sealed four-byte fixture. Check for failure before
    // reading. The mapping is ours until the matching munmap below.
    let (same, changed) = unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            4,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        );
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let same = std::slice::from_raw_parts(ptr.cast::<u8>(), 4) == b"keys";
        let changed = libc::mprotect(ptr, 4, libc::PROT_READ | libc::PROT_WRITE);
        libc::munmap(ptr, 4);
        (same, changed)
    };
    if !same || changed != -1 || bytes != *b"keys" {
        return Err(io::Error::other("wrong keymap or writable mapping"));
    }
    Ok(())
}

pub(super) async fn with(policy: &mut Projects, group: &Path, home: &Path) -> io::Result<()> {
    let compositor = pidfd_open(getpid(), PidfdFlags::empty())?;
    policy.display(fs::metadata(group)?.ino(), compositor.as_fd())?;
    let (server, client) = UnixStream::pair()?;
    let build = home.join("build");
    let service = UnixListener::bind(&build)?;
    chown(&build, Some(super::OWNER), None)?;
    let id = fs::metadata(group)?.ino();
    policy.build_channel(id, service.as_fd(), Some(client.as_fd()))?;
    refused(policy.build_channel(id, service.as_fd(), Some(client.as_fd())))?;
    // The grant follows the actual listener. Swap the old name before
    // admission and give both listeners the same filesystem permissions.
    fs::rename(&build, home.join("moved"))?;
    let replacement = UnixListener::bind(&build)?;
    chown(&build, Some(super::OWNER), None)?;
    replacement.set_nonblocking(true)?;
    server.set_read_timeout(Some(Duration::from_secs(2)))?;
    let (copy, writer) = pipe()?;
    let fifo = home.join("work/fifo");
    mkfifoat(rustix::fs::CWD, &fifo, Mode::RUSR | Mode::WUSR)?;
    let _reader = File::options().read(true).write(true).open(&fifo)?;
    let refused_files = [
        File::open(home.join("other/private"))?,
        File::open("/dev/null")?,
        File::from(std::os::fd::OwnedFd::from(UnixStream::pair()?.0)),
        memory(false)?,
        File::from(pipe()?.0),
        File::options().write(true).open(&fifo)?,
    ];
    let count = refused_files.len();
    for file in refused_files {
        send(&server, file)?;
    }
    send(&server, memory(true)?)?;
    send(&server, writer)?;
    let child = start(group, home, client, |socket| {
        for _ in 0..count {
            refused(receive(socket))?;
        }
        keymap(receive(socket)?)?;
        receive(socket)?.write_all(b"copy")?;
        let (reader, writer) = pipe()?;
        send(socket, writer)?;
        let mut bytes = [0; 5];
        File::from(reader).read_exact(&mut bytes)?;
        if bytes != *b"paste" {
            return Err(io::Error::other("wrong paste"));
        }
        refused(UnixDatagram::unbound())?;
        refused(UnixStream::connect("build"))?;
        let mut line = UnixStream::connect("moved")?;
        refused(send(&line, socket))?;
        refused(receive(&line))?;
        let mut reply = [0];
        line.read_exact(&mut reply)?;
        if reply != *b"f" {
            return Err(io::Error::other("lost the service reply"));
        }
        line.write_all(b"b")?;
        refused(File::open("/dev/null"))?;
        refused(fs::read("other/private"))
    })?;
    receive(&server)?.write_all(b"paste")?;
    let mut ready = [rustix::event::PollFd::new(
        &service,
        rustix::event::PollFlags::IN,
    )];
    if rustix::event::poll(
        &mut ready,
        Some(&Duration::from_secs(2).try_into().unwrap()),
    )? != 1
    {
        return Err(io::Error::other("no build connection"));
    }
    service.set_nonblocking(true)?;
    let (mut line, _) = service.accept()?;
    // An otherwise permitted clipboard writer must not arrive over this line.
    send(&line, pipe()?.1)?;
    wait(child).await?;
    let mut request = [0];
    line.read_exact(&mut request)?;
    if request != *b"b"
        || rustix::net::sockopt::socket_peercred(&line)?.uid.as_raw() != super::OWNER
        || !matches!(replacement.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    {
        return Err(io::Error::other("wrong build connection"));
    }
    println!("The group reached only the pinned build listener, without descriptor transfer.");
    let mut bytes = [0; 4];
    File::from(copy).read_exact(&mut bytes)?;
    if bytes != *b"copy" {
        return Err(io::Error::other("wrong copy"));
    }
    println!(
        "The sealed map and both clipboard directions passed. Unrelated descriptors were refused."
    );
    Ok(())
}
