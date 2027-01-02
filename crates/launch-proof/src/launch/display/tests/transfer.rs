//! Real focus, keymap and clipboard messages on an isolated headless display.
//! A Wayland security context supplies each app identity for this unprivileged
//! check. The kernel and managed-group checks run separately.
use super::*;
use rustix::{
    fs::{SealFlags, fcntl_get_seals},
    net::{recvmsg, sendmsg},
};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::{fs::FileExt, net::UnixDatagram},
    sync::Arc,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
        wl_data_source, wl_keyboard, wl_registry, wl_seat, wl_surface,
    },
};
use wayland_protocols::{
    wp::{
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

const TEXT: &[u8] = b"private clipboard";
const TEST: &str = "launch::display::tests::transfer::keymap_and_clipboard_under_the_child_filter";

#[test]
#[ignore = "needs the installed Doma compositor on a private headless display"]
fn keymap_and_clipboard_under_the_child_filter() -> io::Result<()> {
    if let Ok(role) = std::env::var("DOMA_TEST_CLIENT") {
        return client(&role);
    }
    let folder = tempfile::tempdir()?;
    let (compositor, display) = headless(folder.path())?;
    // End even a stalled registry round trip by closing the private display.
    let (send, ready) = std::sync::mpsc::channel();
    let path = folder.path().to_owned();
    let setup = std::thread::spawn(move || -> io::Result<_> {
        let apps = (
            room(&display, &path, "first")?,
            room(&display, &path, "second")?,
        );
        send.send(()).unwrap();
        Ok(apps)
    });
    if let Err(error) = ready.recv_timeout(Duration::from_secs(10)) {
        drop(compositor);
        setup.join().unwrap()?;
        return Err(io::Error::other(error));
    }
    let ((app, _first), (other, _second)) = setup.join().unwrap()?;
    let (source, ready) = start(app.clone(), folder.path(), "copy")?;
    ready.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut byte = [0];
    assert_eq!(ready.recv(&mut byte)?, 1);
    assert_eq!(&byte, b"r");
    // Nobody granted the second app a paste. Another connection of
    // the first app can still read the very same selection.
    finished(start(other, folder.path(), "denied")?.0)?;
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
    assert!(calls(Some(fd))?.install());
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
    let (globals, mut queue) = registry_queue_init::<Events>(&connection).unwrap();
    let h = queue.handle();
    assert!(
        globals
            .bind::<WpSecurityContextManagerV1, _, _>(&h, 1..=1, ())
            .is_err()
    );
    let seat: wl_seat::WlSeat = globals.bind(&h, 7..=9, ()).unwrap();
    seat.get_keyboard(&h, ());
    let manager: wl_data_device_manager::WlDataDeviceManager = globals.bind(&h, 1..=3, ()).unwrap();
    let device = manager.get_data_device(&seat, &h, ());
    let compositor: wl_compositor::WlCompositor = globals.bind(&h, 4..=6, ()).unwrap();
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&h, 1..=6, ()).unwrap();
    let pixels: WpSinglePixelBufferManagerV1 = globals.bind(&h, 1..=1, ()).unwrap();
    let surface = compositor.create_surface(&h, ());
    let xdg = wm.get_xdg_surface(&surface, &h, ());
    let window = xdg.get_toplevel(&h, ());
    window.set_title(role.into());
    surface.commit();
    let mut events = Events::default();
    while !events.configured {
        queue.blocking_dispatch(&mut events).unwrap();
    }
    let pixel = pixels.create_u32_rgba_buffer(0, 0, 0, u32::MAX, &h, ());
    surface.attach(Some(&pixel), 0, 0);
    surface.damage_buffer(0, 0, 1, 1);
    surface.commit();
    while events.focus.is_none() {
        queue.blocking_dispatch(&mut events).unwrap();
    }
    assert!(events.keymap);
    if role == "copy" {
        let source = manager.create_data_source(&h, ());
        source.offer("text/plain".into());
        device.set_selection(Some(&source), events.focus.unwrap());
        queue.roundtrip(&mut events).unwrap();
        send(status, b"r", SendFlags::empty())?;
        while !events.sent {
            queue.blocking_dispatch(&mut events).unwrap();
        }
    } else {
        while events.offer.is_none() {
            queue.blocking_dispatch(&mut events).unwrap();
        }
        let (mut read, write) = io::pipe()?;
        events
            .offer
            .unwrap()
            .receive("text/plain".into(), write.as_fd());
        drop(write);
        connection.flush().unwrap();
        let mut received = Vec::new();
        read.read_to_end(&mut received)?;
        assert_eq!(received, if role == "paste" { TEXT } else { b"" });
    }
    Ok(())
}

#[derive(Default)]
struct Events {
    keymap: bool,
    configured: bool,
    focus: Option<u32>,
    offer: Option<wl_data_offer::WlDataOffer>,
    sent: bool,
}

macro_rules! hear {
    ($interface:ty, $data:ty, |$state:ident, $proxy:ident, $event:ident| $body:block) => {
        impl Dispatch<$interface, $data> for Events {
            fn event(
                $state: &mut Self, $proxy: &$interface, $event: <$interface as Proxy>::Event,
                _: &$data, _: &Connection, _: &QueueHandle<Self>,
            ) $body
        }
    };
}

hear!(wl_registry::WlRegistry, GlobalListContents, |_s, _p, _e| {});
hear!(xdg_wm_base::XdgWmBase, (), |_s, wm, event| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        wm.pong(serial);
    }
});
hear!(xdg_surface::XdgSurface, (), |s, xdg, event| {
    if let xdg_surface::Event::Configure { serial } = event {
        xdg.ack_configure(serial);
        s.configured = true;
    }
});
hear!(wl_keyboard::WlKeyboard, (), |s, _keyboard, event| {
    match event {
        wl_keyboard::Event::Enter { serial, .. } => s.focus = Some(serial),
        wl_keyboard::Event::Keymap { format, fd, size } => {
            assert_eq!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1));
            let info = fstat(&fd).unwrap();
            assert_eq!(info.st_mode & libc::S_IFMT, libc::S_IFREG);
            assert_eq!(info.st_nlink, 0);
            assert_eq!(info.st_size, i64::from(size));
            let seals = fcntl_get_seals(&fd).unwrap();
            assert!(seals.contains(
                SealFlags::SEAL | SealFlags::WRITE | SealFlags::SHRINK | SealFlags::GROW
            ));
            assert_eq!(fcntl_getfl(&fd).unwrap() & OFlags::RWMODE, OFlags::RDWR);
            let file = File::from(fd);
            let mut bytes = vec![0; size as usize];
            file.read_exact_at(&mut bytes, 0).unwrap();
            assert!(bytes.starts_with(b"xkb_keymap"));
            assert_eq!(bytes.last(), Some(&0));
            assert!(rustix::io::write(&file, b"x").is_err());
            // SAFETY: the verified seals keep this exact range immutable,
            // including its size. Drop the slice before unmapping it.
            unsafe {
                let address = libc::mmap(
                    std::ptr::null_mut(),
                    bytes.len(),
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                );
                assert_ne!(address, libc::MAP_FAILED);
                assert_eq!(
                    std::slice::from_raw_parts(address.cast::<u8>(), bytes.len()),
                    bytes
                );
                assert_eq!(libc::munmap(address, bytes.len()), 0);
            }
            s.keymap = true;
        }
        _ => {}
    }
});
hear!(wl_data_source::WlDataSource, (), |s, _source, event| {
    if let wl_data_source::Event::Send { mime_type, fd } = event {
        assert_eq!(mime_type, "text/plain");
        let info = fstat(&fd).unwrap();
        assert_eq!(info.st_mode & libc::S_IFMT, libc::S_IFIFO);
        assert_eq!(fcntl_getfl(&fd).unwrap() & OFlags::RWMODE, OFlags::WRONLY);
        assert_eq!(info.st_nlink, 1);
        File::from(fd).write_all(TEXT).unwrap();
        s.sent = true;
    }
});

impl Dispatch<wl_data_device::WlDataDevice, ()> for Events {
    fn event(
        s: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_device::Event::Selection { id } = event {
            s.offer = id;
        }
    }

    event_created_child!(Events, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

delegate_noop!(Events: WpSecurityContextManagerV1);
delegate_noop!(Events: WpSecurityContextV1);
delegate_noop!(Events: WpSinglePixelBufferManagerV1);
delegate_noop!(Events: wl_compositor::WlCompositor);
delegate_noop!(Events: ignore wl_seat::WlSeat);
delegate_noop!(Events: ignore wl_surface::WlSurface);
delegate_noop!(Events: ignore wl_buffer::WlBuffer);
delegate_noop!(Events: ignore wl_data_offer::WlDataOffer);
delegate_noop!(Events: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Events: ignore xdg_toplevel::XdgToplevel);
