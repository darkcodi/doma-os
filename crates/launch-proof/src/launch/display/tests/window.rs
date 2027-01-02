//! One real Wayland window for both the filtered client test and the
//! verified launch in the managed guest.
use rustix::fs::{OFlags, SealFlags, fcntl_get_seals, fcntl_getfl, fstat};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::{fs::FileExt, net::UnixStream},
    },
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager,
        wl_data_offer, wl_data_source, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols::{
    wp::{
        primary_selection::zv1::client::{
            zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1 as PrimaryManager,
            zwp_primary_selection_device_v1 as primary_device,
            zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1 as PrimaryOffer,
            zwp_primary_selection_source_v1 as primary_source,
        },
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

const TEXT: &[u8] = b"private clipboard";
const PRIMARY: &[u8] = b"private primary selection";

/// Only the driver has the connection made before unlinking the screen socket.
pub fn ctrl_v(mut input: UnixStream) -> io::Result<()> {
    input.set_read_timeout(Some(Duration::from_secs(5)))?;
    input.write_all(
        b"{\"version\":1,\"id\":1,\"steps\":[{\"do\":\"press\",\"keys\":\"Ctrl+V\"}]}\n",
    )?;
    let mut line = String::new();
    BufReader::new(input).read_line(&mut line)?;
    let reply: serde_json::Value = serde_json::from_str(&line)?;
    if reply["id"] != 1 || reply["ok"] != true {
        return Err(io::Error::other(format!("Ctrl+V failed: {reply}")));
    }
    Ok(())
}

pub struct Window {
    queue: wayland_client::EventQueue<Events>,
    events: Events,
    manager: wl_data_device_manager::WlDataDeviceManager,
    device: wl_data_device::WlDataDevice,
    primary: PrimaryManager,
    selection: primary_device::ZwpPrimarySelectionDeviceV1,
}

impl Window {
    pub fn open(connection: Connection, restricted: bool) -> io::Result<Self> {
        Self::show(connection, restricted, None)
    }

    pub(super) fn show(
        connection: Connection,
        restricted: bool,
        bitmap: Option<(BorrowedFd<'_>, i32, i32)>,
    ) -> io::Result<Self> {
        let (globals, mut queue) =
            registry_queue_init::<Events>(&connection).map_err(io::Error::other)?;
        let h = queue.handle();
        if restricted {
            assert!(
                globals
                    .bind::<WpSecurityContextManagerV1, _, _>(&h, 1..=1, ())
                    .is_err()
            );
        }
        let seat: wl_seat::WlSeat = globals.bind(&h, 7..=9, ()).map_err(io::Error::other)?;
        seat.get_keyboard(&h, ());
        let manager: wl_data_device_manager::WlDataDeviceManager =
            globals.bind(&h, 1..=3, ()).map_err(io::Error::other)?;
        let device = manager.get_data_device(&seat, &h, ());
        let primary: PrimaryManager = globals.bind(&h, 1..=1, ()).map_err(io::Error::other)?;
        let selection = primary.get_device(&seat, &h, ());
        let compositor: wl_compositor::WlCompositor =
            globals.bind(&h, 4..=6, ()).map_err(io::Error::other)?;
        let wm: xdg_wm_base::XdgWmBase = globals.bind(&h, 1..=6, ()).map_err(io::Error::other)?;
        let surface = compositor.create_surface(&h, ());
        let xdg = wm.get_xdg_surface(&surface, &h, ());
        let window = xdg.get_toplevel(&h, ());
        window.set_title("Clipboard check".into());
        surface.commit();
        let mut events = Events::default();
        while !events.configured {
            queue
                .blocking_dispatch(&mut events)
                .map_err(io::Error::other)?;
        }
        let (buffer, width, height) = if let Some((fd, width, height)) = bitmap {
            let shm: wl_shm::WlShm = globals.bind(&h, 1..=1, ()).map_err(io::Error::other)?;
            let stride = width * 4;
            let pool = shm.create_pool(fd, stride * height, &h, ());
            let buffer =
                pool.create_buffer(0, width, height, stride, wl_shm::Format::Xrgb8888, &h, ());
            pool.destroy();
            surface.frame(&h, ());
            (buffer, width, height)
        } else {
            let pixels: WpSinglePixelBufferManagerV1 =
                globals.bind(&h, 1..=1, ()).map_err(io::Error::other)?;
            (
                pixels.create_u32_rgba_buffer(0, 0, 0, u32::MAX, &h, ()),
                1,
                1,
            )
        };
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, width, height);
        surface.commit();
        while events.focus.is_none() || (bitmap.is_some() && !events.frame) {
            queue
                .blocking_dispatch(&mut events)
                .map_err(io::Error::other)?;
        }
        assert!(events.keymap);
        if bitmap.is_some() {
            // Only the private XDG drawing worker also binds GTK 3's seat
            // version. Keep the modern keyboard and its seal checks above.
            let legacy: wl_seat::WlSeat = globals.bind(&h, 5..=5, ()).map_err(io::Error::other)?;
            let keyboard = legacy.get_keyboard(&h, Legacy);
            queue.roundtrip(&mut events).map_err(io::Error::other)?;
            assert!(events.legacy_keymap);
            keyboard.release();
            legacy.release();
            // The compositor can hold the current buffer until it is replaced.
            surface.attach(None, 0, 0);
            surface.commit();
            while !events.released {
                queue
                    .blocking_dispatch(&mut events)
                    .map_err(io::Error::other)?;
            }
            buffer.destroy();
        }
        Ok(Self {
            queue,
            events,
            manager,
            device,
            primary,
            selection,
        })
    }

    pub fn copy(&mut self, ready: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let source = self.manager.create_data_source(&self.queue.handle(), ());
        source.offer("text/plain".into());
        self.device
            .set_selection(Some(&source), self.events.focus.unwrap());
        let selection = self.primary.create_source(&self.queue.handle(), ());
        selection.offer("text/plain".into());
        self.selection
            .set_selection(Some(&selection), self.events.focus.unwrap());
        self.queue
            .roundtrip(&mut self.events)
            .map_err(io::Error::other)?;
        ready()?;
        self.serve()
    }

    pub fn serve(&mut self) -> io::Result<()> {
        while self.events.sent != [true; 2] {
            self.queue
                .blocking_dispatch(&mut self.events)
                .map_err(io::Error::other)?;
        }
        self.events.sent = [false; 2];
        Ok(())
    }

    pub fn paste_after_key(&mut self) -> io::Result<()> {
        self.queue
            .roundtrip(&mut self.events)
            .map_err(io::Error::other)?;
        if !self.events.ctrl_v {
            return Err(io::Error::other("The window did not receive Ctrl+V"));
        }
        self.paste(true)
    }

    pub fn paste(&mut self, allowed: bool) -> io::Result<()> {
        while self.events.offer.is_none() || self.events.selection.is_none() {
            self.queue
                .blocking_dispatch(&mut self.events)
                .map_err(io::Error::other)?;
        }
        let read = |expected: &[u8], receive: &dyn Fn(BorrowedFd<'_>)| -> io::Result<()> {
            let (mut read, write) = io::pipe()?;
            receive(write.as_fd());
            drop(write);
            self.queue.flush().map_err(io::Error::other)?;
            let mut received = Vec::new();
            read.read_to_end(&mut received)?;
            if received != if allowed { expected } else { b"" } {
                return Err(io::Error::other("Unexpected selection contents"));
            }
            Ok(())
        };
        let offer = self.events.offer.as_ref().unwrap();
        read(TEXT, &|fd| offer.receive("text/plain".into(), fd))?;
        let selection = self.events.selection.as_ref().unwrap();
        read(PRIMARY, &|fd| selection.receive("text/plain".into(), fd))?;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Events {
    keymap: bool,
    legacy_keymap: bool,
    configured: bool,
    frame: bool,
    released: bool,
    focus: Option<u32>,
    ctrl: bool,
    ctrl_v: bool,
    offer: Option<wl_data_offer::WlDataOffer>,
    selection: Option<PrimaryOffer>,
    sent: [bool; 2],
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
hear!(wl_callback::WlCallback, (), |s, _p, event| {
    if let wl_callback::Event::Done { .. } = event {
        s.frame = true;
    }
});
hear!(wl_buffer::WlBuffer, (), |s, _p, event| {
    if let wl_buffer::Event::Release = event {
        s.released = true;
    }
});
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
        wl_keyboard::Event::Key { key, state, .. } => {
            // Wayland sends Linux key codes for left Control and V.
            let pressed = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
            match key {
                29 => s.ctrl = pressed,
                47 if s.ctrl && pressed => s.ctrl_v = true,
                _ => {}
            }
        }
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
struct Legacy;

hear!(wl_keyboard::WlKeyboard, Legacy, |s, keyboard, event| {
    if let wl_keyboard::Event::Keymap { format, fd, size } = event {
        assert_eq!(keyboard.version(), 5);
        assert_eq!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1));
        let info = fstat(&fd).unwrap();
        assert_eq!(info.st_mode & (libc::S_IFMT | 0o111), libc::S_IFREG);
        assert_eq!(info.st_nlink, 0);
        assert_eq!(info.st_size, i64::from(size));
        let flags = fcntl_getfl(&fd).unwrap();
        assert!(flags.contains(OFlags::TMPFILE));
        assert_eq!(flags & OFlags::RWMODE, OFlags::RDWR);
        let file = File::from(fd);
        assert!((1..=4 * 1024 * 1024).contains(&size));
        let mut bytes = vec![0; size as usize];
        file.read_exact_at(&mut bytes, 0).unwrap();
        assert!(bytes.starts_with(b"xkb_keymap"));
        assert_eq!(bytes.last(), Some(&0));
        assert!(matches!(
            rustix::io::write(&file, b"x"),
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM)
        ));
        assert!(matches!(
            rustix::fs::ftruncate(&file, u64::from(size) + 1),
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM)
        ));
        let denied = || {
            assert!(matches!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::EACCES | libc::EPERM)
            ))
        };
        // SAFETY: only the disposable compositor's per-client file, with
        // its size checked above. Never borrow an unsealed mapping as a slice.
        unsafe {
            let map = |prot, kind| {
                libc::mmap(
                    std::ptr::null_mut(),
                    bytes.len(),
                    prot,
                    kind,
                    file.as_raw_fd(),
                    0,
                )
            };
            let address = map(libc::PROT_READ, libc::MAP_SHARED);
            assert_ne!(address, libc::MAP_FAILED);
            for i in [0, bytes.len() - 1] {
                assert_eq!(address.cast::<u8>().add(i).read_volatile(), bytes[i]);
            }
            for bit in [libc::PROT_WRITE, libc::PROT_EXEC] {
                let prot = libc::PROT_READ | bit;
                for kind in [libc::MAP_SHARED, libc::MAP_PRIVATE] {
                    assert_eq!(map(prot, kind), libc::MAP_FAILED);
                    denied();
                }
                assert_eq!(libc::mprotect(address, bytes.len(), prot), -1);
                denied();
            }
            assert_eq!(libc::munmap(address, bytes.len()), 0);
        }
        s.legacy_keymap = true;
    }
});

fn send(mime_type: String, fd: OwnedFd, bytes: &[u8]) {
    assert_eq!(mime_type, "text/plain");
    let info = fstat(&fd).unwrap();
    assert_eq!(info.st_mode & libc::S_IFMT, libc::S_IFIFO);
    assert_eq!(fcntl_getfl(&fd).unwrap() & OFlags::RWMODE, OFlags::WRONLY);
    assert_eq!(info.st_nlink, 1);
    File::from(fd).write_all(bytes).unwrap();
}
hear!(wl_data_source::WlDataSource, (), |s, _source, event| {
    if let wl_data_source::Event::Send { mime_type, fd } = event {
        send(mime_type, fd, TEXT);
        s.sent[0] = true;
    }
});
hear!(
    primary_source::ZwpPrimarySelectionSourceV1,
    (),
    |s, _source, event| {
        if let primary_source::Event::Send { mime_type, fd } = event {
            send(mime_type, fd, PRIMARY);
            s.sent[1] = true;
        }
    }
);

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

impl Dispatch<primary_device::ZwpPrimarySelectionDeviceV1, ()> for Events {
    fn event(
        s: &mut Self,
        _: &primary_device::ZwpPrimarySelectionDeviceV1,
        event: primary_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let primary_device::Event::Selection { id } = event {
            s.selection = id;
        }
    }
    event_created_child!(Events, primary_device::ZwpPrimarySelectionDeviceV1, [
        primary_device::EVT_DATA_OFFER_OPCODE => (PrimaryOffer, ()),
    ]);
}

delegate_noop!(Events: PrimaryManager);
delegate_noop!(Events: ignore PrimaryOffer);
delegate_noop!(Events: WpSecurityContextManagerV1);
delegate_noop!(Events: WpSecurityContextV1);
delegate_noop!(Events: WpSinglePixelBufferManagerV1);
delegate_noop!(Events: wl_compositor::WlCompositor);
delegate_noop!(Events: ignore wl_seat::WlSeat);
delegate_noop!(Events: ignore wl_surface::WlSurface);
delegate_noop!(Events: ignore wl_shm::WlShm);
delegate_noop!(Events: wl_shm_pool::WlShmPool);
delegate_noop!(Events: ignore wl_data_offer::WlDataOffer);
delegate_noop!(Events: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Events: ignore xdg_toplevel::XdgToplevel);
