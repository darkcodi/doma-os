//! What can be shared, and pictures of it, from Doma's compositor.
//!
//! The compositor offers this only on the socket for the parts of the desktop. It leaves out the lock screen and everything
//! that asks for a password, and it sends a new picture only when something has changed.
//!
//! ```no_run
//! # fn main() -> Result<(), doma_portal::screen::ScreenError> {
//! let mut screen = doma_portal::screen::Screen::connect()?;
//! for source in screen.sources()? {
//!     println!("{} is {}", source.id, source.name);
//! }
//! # Ok(()) }
//! ```

use std::{
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{fs::FileExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer::WlBuffer, wl_output, wl_registry, wl_shm, wl_shm_pool::WlShmPool},
};
use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
            ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
        },
        image_capture_source::v1::client::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::{
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
    },
    xdg::xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};

use crate::dialogs::share::{Kind, Source};
use doma_desktop::sight::{self, SightError};

/// The compositor answers at once, or something is wrong with it.
const PATIENCE: Duration = Duration::from_secs(5);

/// Longer sides than this don't exist, and a wrong number must not take all memory.
const LARGEST: u32 = 16_384;

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error(
        "Doma's desktop doesn't answer on {path}: {why}. Only a program inside Doma can share a screen."
    )]
    NoDesktop { path: PathBuf, why: String },
    #[error("This desktop can't share screens: {0} is missing.")]
    Missing(&'static str),
    #[error("\"{0}\" isn't there any more.")]
    Gone(String),
    #[error("The desktop sent no picture in time.")]
    Late,
    #[error("The connection to the desktop broke: {0}")]
    Broken(String),
    /// What the desktop has said.
    #[error("{0}")]
    Refused(String),
}

/// In which order the four bytes of a pixel are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl Order {
    fn shm(self) -> wl_shm::Format {
        match self {
            Order::Bgrx => wl_shm::Format::Xrgb8888,
            Order::Bgra => wl_shm::Format::Argb8888,
            Order::Rgbx => wl_shm::Format::Xbgr8888,
            Order::Rgba => wl_shm::Format::Abgr8888,
        }
    }
}

/// A display, in the numbers that apps know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Display {
    pub name: String,
    /// On the whole desktop, in logical pixels.
    pub at: (i32, i32),
    pub size: (i32, i32),
}

#[derive(Debug)]
struct Window {
    handle: ExtForeignToplevelHandleV1,
    id: String,
    title: String,
    app: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picture {
    None,
    Asked,
    Ready,
    /// The size was wrong. The right one is known by now.
    Again,
    Failed,
}

/// What the compositor has said.
#[derive(Debug)]
struct Seen {
    displays: Vec<(wl_output::WlOutput, ZxdgOutputV1, Display)>,
    windows: Vec<Window>,
    /// Something is different since [`Screen::changed`] was asked.
    changed: bool,
    size: Option<(u32, u32)>,
    /// The size is about to change, until `done`.
    next: Option<(u32, u32)>,
    stopped: bool,
    picture: Picture,
}

#[derive(Debug)]
struct Buffer {
    memory: File,
    buffer: WlBuffer,
    size: (u32, u32),
    order: Order,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

#[derive(Debug)]
struct Shared {
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    buffer: Option<Buffer>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

/// A connection to the compositor. It can share one thing at a time.
pub struct Screen {
    connection: Connection,
    queue: EventQueue<Seen>,
    seen: Seen,
    shm: wl_shm::WlShm,
    displays: ExtOutputImageCaptureSourceManagerV1,
    windows: ExtForeignToplevelImageCaptureSourceManagerV1,
    copies: ExtImageCopyCaptureManagerV1,
    shared: Option<Shared>,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screen")
            .field("seen", &self.seen)
            .finish_non_exhaustive()
    }
}

/// The socket for the parts of the desktop. Whoever the session manager starts has it in `WAYLAND_DISPLAY`. The bus starts
/// this program, with the socket for apps in there, so it looks in the usual place.
pub(crate) fn socket() -> PathBuf {
    let given = std::env::var_os("WAYLAND_DISPLAY").map(PathBuf::from);
    if let Some(given) = given.filter(|path| path.is_absolute()) {
        return given;
    }
    let folder = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    Path::new(&folder).join("doma/wayland-shell")
}

/// A connection to this socket that sees every window and what somebody copies. This program has to prove that it is its own, see
/// [`doma_desktop::sight`].
pub fn door(path: &Path) -> Result<UnixStream, ScreenError> {
    sight::open(path, env!("CARGO_PKG_VERSION")).map_err(|error| match error {
        SightError::Refused(why) => ScreenError::Refused(why),
        SightError::Late | SightError::Broken(_) => ScreenError::NoDesktop {
            path: path.to_owned(),
            why: error.to_string(),
        },
    })
}

/// The name of a display in [`Source::id`].
fn display_id(name: &str) -> String {
    format!("screen-{name}")
}

impl Screen {
    pub fn connect() -> Result<Screen, ScreenError> {
        Screen::connect_to(&socket())
    }

    pub fn connect_to(path: &Path) -> Result<Screen, ScreenError> {
        let nobody = |why: String| ScreenError::NoDesktop {
            path: path.to_owned(),
            why,
        };
        let stream = door(path)?;
        let connection =
            Connection::from_socket(stream).map_err(|error| nobody(error.to_string()))?;
        let (globals, queue) =
            registry_queue_init::<Seen>(&connection).map_err(|error| nobody(error.to_string()))?;
        let handle = queue.handle();
        let missing = |what| move |_| ScreenError::Missing(what);
        let names: ZxdgOutputManagerV1 = globals
            .bind(&handle, 2..=3, ())
            .map_err(missing("zxdg_output_manager_v1"))?;
        let _list: ExtForeignToplevelListV1 = globals
            .bind(&handle, 1..=1, ())
            .map_err(missing("ext_foreign_toplevel_list_v1"))?;
        let displays = globals.contents().with_list(|list| {
            list.iter()
                .filter(|global| global.interface == wl_output::WlOutput::interface().name)
                .map(|global| (global.name, global.version.min(4)))
                .collect::<Vec<_>>()
        });
        let displays = displays
            .into_iter()
            .map(|(name, version)| {
                let output: wl_output::WlOutput =
                    globals.registry().bind(name, version, &handle, ());
                let place = names.get_xdg_output(&output, &handle, output.clone());
                (output, place, Display::default())
            })
            .collect();
        let mut screen = Screen {
            shm: globals
                .bind(&handle, 1..=1, ())
                .map_err(missing("wl_shm"))?,
            displays: globals
                .bind(&handle, 1..=1, ())
                .map_err(missing("ext_output_image_capture_source_manager_v1"))?,
            windows: globals.bind(&handle, 1..=1, ()).map_err(missing(
                "ext_foreign_toplevel_image_capture_source_manager_v1",
            ))?,
            copies: globals
                .bind(&handle, 1..=1, ())
                .map_err(missing("ext_image_copy_capture_manager_v1"))?,
            seen: Seen {
                displays,
                windows: Vec::new(),
                changed: false,
                size: None,
                next: None,
                stopped: false,
                picture: Picture::None,
            },
            connection,
            queue,
            shared: None,
        };
        // Once for the names of the displays and the list of windows, and once more for what they say about themselves.
        screen.roundtrip()?;
        screen.roundtrip()?;
        screen.seen.changed = false;
        Ok(screen)
    }

    fn roundtrip(&mut self) -> Result<(), ScreenError> {
        self.queue
            .roundtrip(&mut self.seen)
            .map(drop)
            .map_err(|error| ScreenError::Broken(error.to_string()))
    }

    /// Displays first, then windows, the oldest one first.
    pub fn sources(&mut self) -> Result<Vec<Source>, ScreenError> {
        self.roundtrip()?;
        let displays = self.seen.displays.iter().map(|(.., display)| Source {
            id: display_id(&display.name),
            kind: Kind::Screen,
            name: display.name.clone(),
            detail: format!("{} × {}", display.size.0, display.size.1),
        });
        let windows = self.seen.windows.iter().map(|window| Source {
            id: window.id.clone(),
            kind: Kind::Window,
            name: window.title.clone(),
            detail: window.app.clone(),
        });
        Ok(displays.chain(windows).collect())
    }

    /// Whether [`Screen::sources`] would say something else than the last time this was asked.
    pub fn changed(&mut self) -> bool {
        std::mem::take(&mut self.seen.changed)
    }

    /// The display behind a source, if it is one.
    pub fn display(&self, id: &str) -> Option<Display> {
        let displays = self.seen.displays.iter();
        let mut displays = displays.map(|(.., display)| display);
        displays
            .find(|display| display_id(&display.name) == id)
            .cloned()
    }

    /// Begins to share a source. The size of its pictures is known when this returns.
    pub fn share(&mut self, id: &str, cursor: bool) -> Result<(u32, u32), ScreenError> {
        self.stop();
        let handle = self.queue.handle();
        let display = self.seen.displays.iter();
        let mut display = display.filter(|(.., display)| display_id(&display.name) == id);
        let mut window = self.seen.windows.iter().filter(|window| window.id == id);
        let source = if let Some((output, ..)) = display.next() {
            self.displays.create_source(output, &handle, ())
        } else if let Some(window) = window.next() {
            self.windows.create_source(&window.handle, &handle, ())
        } else {
            return Err(ScreenError::Gone(id.into()));
        };
        let options = if cursor {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session = self.copies.create_session(&source, options, &handle, ());
        self.shared = Some(Shared {
            source,
            session,
            frame: None,
            buffer: None,
        });
        self.roundtrip()?;
        match self.seen.size {
            Some(size) if !self.seen.stopped => Ok(size),
            _ => {
                self.stop();
                Err(ScreenError::Gone(id.into()))
            }
        }
    }

    pub fn stop(&mut self) {
        self.shared = None;
        self.seen.size = None;
        self.seen.next = None;
        self.seen.stopped = false;
        self.seen.picture = Picture::None;
    }

    /// The size of the next picture. A window can change it at any time.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.seen.size
    }

    /// The window was closed, or the display is gone.
    pub fn is_over(&self) -> bool {
        self.shared.is_none() || self.seen.stopped
    }

    /// Asks for the next picture. The first one comes at once, every other one when something has changed.
    pub fn ask(&mut self, order: Order) -> Result<(), ScreenError> {
        let Some(size) = self.seen.size else {
            return Ok(());
        };
        let Some(shared) = &mut self.shared else {
            return Ok(());
        };
        if self.seen.picture == Picture::Asked {
            return Ok(());
        }
        let handle = self.queue.handle();
        if let Some(frame) = shared.frame.take() {
            frame.destroy();
        }
        let fits = |buffer: &Buffer| buffer.size == size && buffer.order == order;
        if !shared.buffer.as_ref().is_some_and(fits) {
            // The old one goes first, so that there are never two big ones.
            shared.buffer = None;
            shared.buffer = Some(buffer(&self.shm, &handle, size, order)?);
        }
        let Some(buffer) = &shared.buffer else {
            return Ok(());
        };
        let frame = shared.session.create_frame(&handle, ());
        frame.attach_buffer(&buffer.buffer);
        frame.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        frame.capture();
        shared.frame = Some(frame);
        self.seen.picture = Picture::Asked;
        self.flush()
    }

    /// Whether the picture that was asked for is there. `None` means that it is still on its way, and `Some(false)` that it
    /// has to be asked for again.
    pub fn arrived(&self) -> Option<bool> {
        match self.seen.picture {
            Picture::Asked => None,
            Picture::Ready => Some(true),
            Picture::None | Picture::Again | Picture::Failed => Some(false),
        }
    }

    /// Copies the picture, row by row without a gap. Returns its size. `into` has to have room for all of it.
    pub fn copy(&self, into: &mut [u8], stride: usize) -> Result<(u32, u32), ScreenError> {
        let buffer = self
            .shared
            .as_ref()
            .and_then(|shared| shared.buffer.as_ref());
        let buffer = buffer.filter(|_| self.seen.picture == Picture::Ready);
        let buffer = buffer.ok_or(ScreenError::Late)?;
        let (width, height) = (buffer.size.0 as usize * 4, buffer.size.1 as usize);
        let too_small = || ScreenError::Broken("there is no room for the picture".into());
        let end = stride.checked_mul(height.saturating_sub(1));
        let end = end.and_then(|end| end.checked_add(width));
        if stride < width || end.is_none_or(|end| end > into.len()) {
            return Err(too_small());
        }
        let read = |into: &mut [u8], from: usize| {
            let read = buffer.memory.read_exact_at(into, from as u64);
            read.map_err(|error| ScreenError::Broken(error.to_string()))
        };
        if stride == width {
            read(&mut into[..width * height], 0)?;
        } else {
            for (row, line) in into.chunks_mut(stride).take(height).enumerate() {
                read(&mut line[..width], row * width)?;
            }
        }
        Ok(buffer.size)
    }

    /// One picture, with red first and opacity last. Waits for it.
    pub fn picture(&mut self) -> Result<((u32, u32), Vec<u8>), ScreenError> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.ask(Order::Rgba)?;
            while self.arrived().is_none() {
                if !self.wait(deadline)? {
                    return Err(ScreenError::Late);
                }
            }
            if self.is_over() {
                return Err(ScreenError::Gone("What you share".into()));
            }
            if self.arrived() == Some(true) {
                break;
            }
            if self.seen.picture == Picture::Failed || Instant::now() > deadline {
                return Err(ScreenError::Late);
            }
        }
        let (width, height) = self.seen.size.unwrap_or_default();
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let size = self.copy(&mut pixels, width as usize * 4)?;
        Ok((size, pixels))
    }

    fn flush(&self) -> Result<(), ScreenError> {
        use wayland_client::backend::WaylandError;
        match self.connection.flush() {
            Ok(()) => Ok(()),
            // It is sent with the next event. The compositor has plenty to read already.
            Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {
                Ok(())
            }
            Err(error) => Err(ScreenError::Broken(error.to_string())),
        }
    }

    /// Waits for news until `deadline`. Returns whether there were any.
    pub fn wait(&mut self, deadline: Instant) -> Result<bool, ScreenError> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        loop {
            if self.dispatch()? {
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let timeout = Timespec::try_from(left).unwrap_or(Timespec {
                tv_sec: 1,
                tv_nsec: 0,
            });
            let mut fds = [PollFd::new(&self.connection, PollFlags::IN)];
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) => return Ok(false),
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(ScreenError::Broken(error.to_string())),
            }
        }
    }

    /// Handles what is there, without waiting. Call it when [`Screen::as_fd`] has something to read. Returns whether there was
    /// anything.
    pub fn dispatch(&mut self) -> Result<bool, ScreenError> {
        use wayland_client::backend::WaylandError;
        let broken = |error: &dyn std::fmt::Display| ScreenError::Broken(error.to_string());
        self.flush()?;
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(broken(&error)),
            }
        }
        let count = self
            .queue
            .dispatch_pending(&mut self.seen)
            .map_err(|error| broken(&error))?;
        self.flush()?;
        Ok(count > 0)
    }
}

impl AsFd for Screen {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }
}

fn buffer(
    shm: &wl_shm::WlShm,
    handle: &QueueHandle<Seen>,
    (width, height): (u32, u32),
    order: Order,
) -> Result<Buffer, ScreenError> {
    let possible = 1..=LARGEST;
    let length = width as u64 * height as u64 * 4;
    let (true, true, Ok(bytes)) = (
        possible.contains(&width),
        possible.contains(&height),
        i32::try_from(length),
    ) else {
        return Err(ScreenError::Broken(format!(
            "a picture of {width} × {height} pixels can't exist"
        )));
    };
    let no_memory = |error: rustix::io::Errno| ScreenError::Broken(error.to_string());
    let memory = rustix::fs::memfd_create("doma-portal", rustix::fs::MemfdFlags::CLOEXEC)
        .map_err(no_memory)?;
    rustix::fs::ftruncate(&memory, length).map_err(no_memory)?;
    let pool = shm.create_pool(memory.as_fd(), bytes, handle, ());
    let (width, height) = (width as i32, height as i32);
    let buffer = pool.create_buffer(0, width, height, width * 4, order.shm(), handle, ());
    pool.destroy();
    Ok(Buffer {
        memory: memory.into(),
        buffer,
        size: (width as u32, height as u32),
        order,
    })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Seen {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // A display that is plugged in later isn't offered. Whoever wants it asks again, with a new connection.
    }
}

impl Dispatch<ZxdgOutputV1, wl_output::WlOutput> for Seen {
    fn event(
        seen: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        output: &wl_output::WlOutput,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some((.., display)) = seen.displays.iter_mut().find(|(other, ..)| other == output)
        else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => display.at = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => display.size = (width, height),
            zxdg_output_v1::Event::Name { name } => display.name = name,
            _ => return,
        }
        seen.changed = true;
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            seen.windows.push(Window {
                handle: toplevel,
                id: String::new(),
                title: String::new(),
                app: String::new(),
            });
            seen.changed = true;
        }
    }

    event_created_child!(Seen, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        let Some(index) = seen
            .windows
            .iter()
            .position(|window| window.handle == *handle)
        else {
            return;
        };
        let window = &mut seen.windows[index];
        match event {
            Event::Identifier { identifier } => window.id = identifier,
            Event::Title { title } => window.title = title,
            Event::AppId { app_id } => window.app = app_id,
            Event::Closed => {
                seen.windows.remove(index).handle.destroy();
            }
            _ => return,
        }
        seen.changed = true;
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        match event {
            Event::BufferSize { width, height } => seen.next = Some((width, height)),
            Event::Done => {
                if let Some(size) = seen.next.take() {
                    seen.size = Some(size);
                }
            }
            Event::Stopped => seen.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Ready => seen.picture = Picture::Ready,
            Event::Failed {
                reason: WEnum::Value(FailureReason::BufferConstraints),
            } => seen.picture = Picture::Again,
            Event::Failed { .. } => seen.picture = Picture::Failed,
            _ => {}
        }
    }
}

delegate_noop!(Seen: ignore wl_output::WlOutput);
delegate_noop!(Seen: ignore wl_shm::WlShm);
delegate_noop!(Seen: ignore WlBuffer);
delegate_noop!(Seen: WlShmPool);
delegate_noop!(Seen: ZxdgOutputManagerV1);
delegate_noop!(Seen: ExtImageCaptureSourceV1);
delegate_noop!(Seen: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Seen: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Seen: ExtImageCopyCaptureManagerV1);
