use super::*;
use crate::launch::{calls, channel};
use rustix::{
    fs::{Mode, open},
    io::{FdFlags, fcntl_getfd, fcntl_setfd},
    net::{RecvFlags, SendFlags, recv, send, sendto},
    process::{Pid, PidfdFlags, getpid, getuid, pidfd_open},
};
use std::{
    fs,
    os::unix::{net::UnixListener, process::CommandExt},
    process::{Child, Command, Stdio},
    time::Duration,
};

mod transfer;
mod window;

// Private displays without the kernel file hooks can verify in the child.
impl Display {
    fn install(&self, target: &mut OwnedFd) -> rustix::io::Result<()> {
        let socket = self.connect(&self.wayland)?;
        fcntl_setfl(&socket, OFlags::empty())?;
        dup2(socket, target)
    }
}

fn listen(folder: &Path, name: &str) -> io::Result<(UnixListener, Node)> {
    let path = folder.join(name);
    let listener = UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    let file = open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?;
    Ok((listener, Node::new(file, getuid().as_raw())?))
}

fn fixture(wayland: Node, desktop: Node) -> io::Result<Display> {
    let listener = pidfd_open(getpid(), PidfdFlags::empty())?;
    Ok(Display {
        owner: getuid().as_raw(),
        pid: getpid().as_raw_pid(),
        compositor: listener.try_clone()?,
        listener,
        wayland,
        desktop,
    })
}

#[test]
fn only_the_child_connects_and_the_pinned_socket_survives_a_swap() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let (apps, direct) = listen(folder.path(), "wayland-direct")?;
    let (control, desktop) = listen(folder.path(), "desktop.sock")?;
    let display = fixture(direct, desktop)?;
    fs::remove_file(folder.path().join("wayland-direct"))?;
    let (impostor, _) = listen(folder.path(), "wayland-direct")?;
    let _clipboard = display.clipboard()?;
    let (peer, _) = control.accept()?;
    assert_eq!(socket_peercred(peer)?.pid, getpid());

    let (_, mut slot) = channel()?;
    let mut command = Command::new("true");
    // SAFETY: same stack-only connection as the child of clone_in.
    unsafe {
        command.pre_exec(move || {
            display.install(&mut slot)?;
            if fcntl_getfd(&slot)?.contains(FdFlags::CLOEXEC) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    assert!(child.wait()?.success());
    let (peer, _) = apps.accept()?;
    assert_eq!(socket_peercred(peer)?.pid.as_raw_pid(), child.id() as i32);
    assert_eq!(
        impostor.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn no_wrong_listener_or_dead_compositor_and_no_other_unix_service() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let (apps, direct) = listen(folder.path(), "wayland-direct")?;
    let (_control, desktop) = listen(folder.path(), "desktop.sock")?;
    let mut display = fixture(direct, desktop)?;
    assert!(installed(&display.listener, "doma-compositor", display.owner).is_err());
    let mut child = Command::new("cat").stdin(Stdio::piped()).spawn()?;
    let other = Pid::from_raw(child.id() as i32).unwrap();
    let pin = pidfd_open(other, PidfdFlags::empty())?;
    display.pid = other.as_raw_pid();
    let listener = std::mem::replace(&mut display.listener, pin);
    let wrong = display.clipboard();
    child.wait()?;
    assert!(wrong.is_err());
    display.pid = getpid().as_raw_pid();
    display.compositor = std::mem::replace(&mut display.listener, listener);
    let (_server, mut slot) = channel()?;
    assert!(display.install(&mut slot).is_err());
    display.compositor = display.listener.try_clone()?;
    drop(apps);
    assert!(display.install(&mut slot).is_err());

    let path = folder.path().join("other");
    let other = std::os::unix::net::UnixDatagram::bind(&path)?;
    other.set_nonblocking(true)?;
    let address = SocketAddrUnix::new(path)?;
    assert!(connect(&slot, &address).is_err());
    // A destination may be ignored or refused. Nothing can arrive there.
    let _ = sendto(&slot, b"x", SendFlags::empty(), &address);
    assert_eq!(
        other.recv(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn the_worker_still_sends_and_receives_each_status_on_standard_input() -> io::Result<()> {
    let (server, slot) = channel()?;
    server.send(b"g")?;
    server.send(b"x")?;
    let mut command = Command::new("true");
    command.stdin(Stdio::from(slot));
    // SAFETY: Command installs the status descriptor as stdin before
    // pre_exec. Use only stack data and the worker's two syscalls.
    unsafe {
        command.pre_exec(|| {
            let line = BorrowedFd::borrow_raw(0);
            for (say, expect) in [(b"r", b"g"), (b"e", b"x")] {
                let mut byte = [0];
                if send(line, say, SendFlags::empty())? != 1
                    || recv(line, &mut byte, RecvFlags::DONTWAIT)?.0 != 1
                    || &byte != expect
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            Ok(())
        });
    }
    assert!(command.status()?.success());
    server.set_nonblocking(true)?;
    for expected in [b"r", b"e"] {
        let mut reply = [0];
        assert_eq!(server.recv(&mut reply)?, 1);
        assert_eq!(&reply, expected);
    }
    Ok(())
}

#[test]
fn only_a_display_client_can_create_the_clipboard_pipe() -> io::Result<()> {
    let (_server, slot) = channel()?;
    for wayland in [None, Some(slot.as_raw_fd())] {
        let filter = calls(wayland, false, false)?;
        std::thread::spawn(move || -> io::Result<()> {
            assert!(filter.install());
            if wayland.is_none() {
                assert_eq!(io::pipe().unwrap_err().raw_os_error(), Some(libc::EPERM));
            } else {
                let (read, write) = io::pipe()?;
                for fd in [read.as_fd(), write.as_fd()] {
                    assert!(fcntl_getfd(fd)?.contains(FdFlags::CLOEXEC));
                }
            }
            Ok(())
        })
        .join()
        .unwrap()?;
    }
    Ok(())
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn headless(folder: &Path) -> io::Result<(Running, Display, UnixStream)> {
    let (apps, direct) = listen(folder, "wayland-direct")?;
    let (control, desktop) = listen(folder, "desktop.sock")?;
    // Only the test driver can inject input. Unlink the private endpoint
    // before starting the compositor or any of the Wayland clients.
    let (screen, _) = listen(folder, "screen.sock")?;
    let input = UnixStream::connect(folder.join("screen.sock"))?;
    fs::remove_file(folder.join("screen.sock"))?;
    let mut display = fixture(direct, desktop)?;
    let mut command = Command::new("/run/current-system/sw/bin/doma-compositor");
    command
        .env_clear()
        .env("XDG_RUNTIME_DIR", folder)
        .env("HOME", folder)
        .args([
            "--backend",
            "headless",
            "--display",
            "640x480",
            "--satellite",
            "off",
        ])
        .args(["--wayland-fd", &apps.as_raw_fd().to_string()])
        .args(["--desktop-fd", &control.as_raw_fd().to_string()])
        .args(["--screen-fd", &screen.as_raw_fd().to_string()])
        .stdin(Stdio::null());
    let parent = getpid().as_raw_pid();
    // SAFETY: set a death signal and preserve only our private listeners.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent
            {
                return Err(io::ErrorKind::Interrupted.into());
            }
            fcntl_setfd(&apps, FdFlags::empty())?;
            fcntl_setfd(&control, FdFlags::empty())?;
            fcntl_setfd(&screen, FdFlags::empty())?;
            Ok(())
        });
    }
    let child = Running(command.spawn()?);
    drop(command);
    let pid = Pid::from_raw(child.0.id() as i32).unwrap();
    display.compositor = pidfd_open(pid, PidfdFlags::empty())?;
    installed(&display.compositor, "doma-compositor", display.owner)?;
    Ok((child, display, input))
}

#[test]
#[ignore = "needs the installed Doma compositor on a private headless display"]
fn a_wayland_sync_reaches_the_private_compositor_under_the_child_filter() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let (child, display, _input) = headless(folder.path())?;
    let (finished, wait) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || -> io::Result<()> {
        let (_, mut slot) = channel()?;
        display.install(&mut slot)?;
        let filter = calls(Some(slot.as_raw_fd()), false, false)?;
        assert!(filter.install());
        assert!(UnixStream::pair().is_err());
        assert!(
            UnixStream::connect("/no-such-socket")
                .is_err_and(|e| e.raw_os_error() == Some(libc::EPERM))
        );
        let connection =
            wayland_client::Connection::from_socket(slot.into()).map_err(io::Error::other)?;
        connection.roundtrip().map_err(io::Error::other)?;
        finished.send(()).unwrap();
        Ok(())
    });
    let result = wait.recv_timeout(Duration::from_secs(5));
    drop(child);
    worker.join().unwrap()?;
    result.map_err(io::Error::other)
}

#[test]
fn the_launcher_releases_only_the_verified_wayland_connection() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let (apps, direct) = listen(folder.path(), "wayland-direct")?;
    let (_control, desktop) = listen(folder.path(), "desktop.sock")?;
    let mut display = fixture(direct, desktop)?;
    for trusted in [true, false] {
        if !trusted {
            display.pid = -1;
        }
        let parent = display.prepare()?;
        let child = Setup {
            display: &display,
            socket: parent.socket.try_clone()?,
        };
        let (server, mut target) = channel()?;
        let released = std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                child.install(&mut target)?;
                Ok::<_, Errno>(target)
            });
            let result = parent.verify(server.as_fd());
            drop(server);
            assert_eq!(result.is_ok(), trusted);
            worker.join().unwrap()
        });
        let (peer, _) = apps.accept()?;
        if trusted {
            let fd = released?;
            assert!(!fcntl_getfd(&fd)?.contains(FdFlags::CLOEXEC));
            tell(fd.as_fd(), b'w')?;
            expect(peer.as_fd(), b'w')?;
        } else {
            assert!(released.is_err());
        }
    }
    Ok(())
}
