//! Real focus, keymap and clipboard messages on an isolated headless display.
//! A Wayland security context supplies each app identity for this unprivileged
//! check. The kernel and managed-group checks run separately.
use super::window::{Events, Window};
use super::*;
use rustix::net::{recvmsg, sendmsg};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixDatagram,
    sync::Arc,
};
use wayland_client::{Connection, globals::registry_queue_init};
use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1;
const TEST: &str = "launch::display::tests::transfer::keymap_and_clipboard_under_the_child_filter";

#[test]
#[ignore = "needs the installed Doma compositor on a private headless display"]
fn keymap_and_clipboard_under_the_child_filter() -> io::Result<()> {
    if let Ok(role) = std::env::var("DOMA_TEST_CLIENT") {
        return client(&role);
    }
    let folder = tempfile::tempdir()?;
    let (compositor, display, mut input) = headless(folder.path())?;
    // End even a stalled registry round trip by closing the private display.
    let (send, ready) = std::sync::mpsc::channel();
    let path = folder.path().to_owned();
    let setup = std::thread::spawn(move || -> io::Result<_> {
        let apps = (
            room(&display, &path, "first")?,
            room(&display, &path, "second")?,
            room(&display, &path, "third")?,
        );
        send.send(()).unwrap();
        Ok(apps)
    });
    if let Err(error) = ready.recv_timeout(Duration::from_secs(10)) {
        drop(compositor);
        setup.join().unwrap()?;
        return Err(io::Error::other(error));
    }
    let ((app, _first), (other, _second), (third, _third)) = setup.join().unwrap()?;
    let (source, ready) = start(app.clone(), folder.path(), "copy")?;
    ready.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut byte = [0];
    assert_eq!(ready.recv(&mut byte)?, 1);
    assert_eq!(&byte, b"r");
    // The focused app saw both offers and got empty pipes for both.
    // Have the private screen deliver Ctrl+V through the compositor.
    let (reader, status) = start(other, folder.path(), "gesture")?;
    status.set_read_timeout(Some(Duration::from_secs(10)))?;
    assert_eq!(status.recv(&mut byte)?, 1);
    assert_eq!(&byte, b"g");
    input.set_read_timeout(Some(Duration::from_secs(5)))?;
    input.write_all(
        b"{\"version\":1,\"id\":1,\"steps\":[{\"do\":\"press\",\"keys\":\"Ctrl+V\"}]}\n",
    )?;
    let mut line = String::new();
    BufReader::new(input).read_line(&mut line)?;
    let reply: serde_json::Value = serde_json::from_str(&line)?;
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["ok"], true, "{reply}");
    status.send(b"p")?;
    finished(reader)?;
    // The gesture does not grant another app access. A connection of
    // the first app can still read both of its own selections.
    finished(start(third, folder.path(), "denied")?.0)?;
    finished(start(app, folder.path(), "paste")?.0)?;
    finished(source)
}

fn room(display: &Display, folder: &Path, app: &str) -> io::Result<(Arc<Display>, io::PipeWriter)> {
    let connection = Connection::from_socket(display.connect(&display.wayland)?.into()).unwrap();
    let (globals, mut queue) = registry_queue_init::<Events>(&connection).unwrap();
    let handle = queue.handle();
    let manager: WpSecurityContextManagerV1 = globals.bind(&handle, 1..=1, ()).unwrap();
    let (listener, wayland) = listen(folder, app)?;
    let (read, write) = io::pipe()?;
    let context = manager.create_listener(listener.as_fd(), read.as_fd(), &handle, ());
    context.set_sandbox_engine("os.doma.Room".into());
    context.set_app_id(app.into());
    context.commit();
    queue.roundtrip(&mut Events::default()).unwrap();
    let desktop = Node::new(display.desktop._pin.try_clone()?, display.owner)?;
    let mut child = fixture(wayland, desktop)?;
    child.compositor = display.compositor.try_clone()?;
    Ok((Arc::new(child), write))
}

fn start(display: Arc<Display>, folder: &Path, role: &str) -> io::Result<(Running, UnixDatagram)> {
    let (server, mut slot) = channel()?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .env_clear()
        .current_dir(folder)
        .env("DOMA_TEST_CLIENT", role)
        .env("WAYLAND_SOCKET", slot.as_raw_fd().to_string())
        .args(["--ignored", "--exact", TEST, "--nocapture"])
        .stdin(Stdio::from(slot.try_clone()?));
    let parent = getpid().as_raw_pid();
    // SAFETY: only raw syscalls and the launcher's stack-only connection.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent
            {
                return Err(io::ErrorKind::Interrupted.into());
            }
            display.install(&mut slot)?;
            Ok(())
        });
    }
    Ok((Running(command.spawn()?), server))
}

fn finished(mut child: Running) -> io::Result<()> {
    let pid = Pid::from_raw(child.0.id() as i32).unwrap();
    let exit = pidfd_open(pid, PidfdFlags::empty())?;
    let deadline = Timespec {
        tv_sec: 10,
        tv_nsec: 0,
    };
    assert_eq!(
        poll(&mut [PollFd::new(&exit, PollFlags::IN)], Some(&deadline))?,
        1
    );
    assert!(child.0.wait()?.success());
    Ok(())
}

fn client(role: &str) -> io::Result<()> {
    let fd = std::env::var("WAYLAND_SOCKET").unwrap().parse().unwrap();
    assert!(calls(Some(fd), false, false)?.install());
    let status = io::stdin();
    assert_eq!(
        sendmsg(&status, &[], &mut Default::default(), SendFlags::empty()),
        Err(Errno::PERM)
    );
    assert_eq!(
        recvmsg(
            &status,
            &mut [],
            &mut Default::default(),
            RecvFlags::DONTWAIT
        )
        .unwrap_err(),
        Errno::PERM
    );
    assert_eq!(
        UnixStream::pair().unwrap_err().raw_os_error(),
        Some(libc::EPERM)
    );
    assert_eq!(
        UnixStream::connect("desktop.sock")
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EPERM)
    );
    let connection = Connection::connect_to_env().unwrap();
    let mut window = Window::open(connection, true)?;
    if role == "copy" {
        window.copy(|| {
            send(status, b"r", SendFlags::empty())
                .map(|_| ())
                .map_err(Into::into)
        })?;
        window.serve()
    } else if role == "gesture" {
        window.paste(false)?;
        send(&status, b"g", SendFlags::empty())?;
        let mut byte = [0];
        assert_eq!(recv(&status, &mut byte, RecvFlags::empty())?.0, 1);
        assert_eq!(&byte, b"p");
        window.paste(true)
    } else {
        window.paste(role == "paste")
    }
}
