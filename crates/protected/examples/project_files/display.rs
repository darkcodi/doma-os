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
    let listen = |name: &str| -> io::Result<_> {
        let path = home.join(name);
        let listener = UnixListener::bind(&path)?;
        chown(&path, Some(super::OWNER), None)?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    };
    let build = listen("build")?;
    let ssh = listen("ssh")?;
    let capture = listen("capture")?;
    let id = fs::metadata(group)?.ino();
    let mut register = |agent: &UnixListener| {
        policy.channels(
            id,
            Some(build.as_fd()),
            Some(agent.as_fd()),
            Some(capture.as_fd()),
            Some(client.as_fd()),
            None,
        )
    };
    refused(register(&build.try_clone()?))?;
    refused(register(&capture.try_clone()?))?;
    register(&ssh)?;
    refused(register(&ssh))?;
    // Replace every name before admission. All listeners have the same owner.
    fs::rename(home.join("build"), home.join("moved-build"))?;
    fs::rename(home.join("ssh"), home.join("moved-ssh"))?;
    fs::rename(home.join("capture"), home.join("moved-capture"))?;
    let replacements = [
        listen("build")?,
        listen("ssh")?,
        listen("capture")?,
        listen("secret")?,
    ];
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
        for name in ["build", "ssh", "capture", "secret"] {
            refused(UnixStream::connect(name))?;
        }
        for (path, request) in [
            ("moved-build", b"b"),
            ("moved-ssh", b"s"),
            ("moved-capture", b"c"),
        ] {
            let mut line = UnixStream::connect(path)?;
            refused(send(&line, socket))?;
            refused(receive(&line))?;
            let mut reply = [0];
            line.read_exact(&mut reply)?;
            if reply != *b"f" {
                return Err(io::Error::other("lost the service reply"));
            }
            line.write_all(request)?;
        }
        refused(File::open("/dev/null"))?;
        refused(fs::read("other/private"))
    })?;
    receive(&server)?.write_all(b"paste")?;
    for (service, expected) in [(build, b'b'), (ssh, b's'), (capture, b'c')] {
        let mut ready = [rustix::event::PollFd::new(
            &service,
            rustix::event::PollFlags::IN,
        )];
        if rustix::event::poll(
            &mut ready,
            Some(&Duration::from_secs(2).try_into().unwrap()),
        )? != 1
        {
            return Err(io::Error::other("no service connection"));
        }
        let (mut line, _) = service.accept()?;
        line.set_read_timeout(Some(Duration::from_secs(2)))?;
        // An otherwise permitted clipboard writer must not arrive over this line.
        send(&line, pipe()?.1)?;
        let mut request = [0];
        line.read_exact(&mut request)?;
        if request != [expected]
            || rustix::net::sockopt::socket_peercred(&line)?.uid.as_raw() != super::OWNER
        {
            return Err(io::Error::other("wrong service connection"));
        }
    }
    wait(child).await?;
    for replacement in replacements {
        if !matches!(replacement.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
            return Err(io::Error::other(
                "unregistered socket received a connection",
            ));
        }
    }
    println!(
        "Only the pinned build, SSH and capture listeners received connections, without descriptors."
    );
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
