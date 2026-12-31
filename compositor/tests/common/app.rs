//! A small app for tests. It speaks Wayland itself, opens windows in one color, and remembers what it is told.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    event_created_child,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager,
        wl_data_offer, wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface, wl_touch,
    },
};
use wayland_protocols::{
    wp::{
        cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1},
        fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
        presentation_time::client::{wp_presentation, wp_presentation_feedback},
        primary_selection::zv1::client::{
            zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1,
            zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1,
        },
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1,
        viewporter::client::{wp_viewport, wp_viewporter},
    },
    xdg::{
        decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1},
        shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base},
        xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1},
    },
};

use super::{PATIENCE, readable};

/// Two sides or two coordinates.
type Pair = (i32, i32);

/// Something the compositor told the app. `on` is the name of a window or popup.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    /// A window should have this size, 0 where the app may choose, and be in these states.
    Window {
        on: String,
        size: (i32, i32),
        states: Vec<xdg_toplevel::State>,
    },
    CloseWindow(String),
    /// Counted from the parent.
    Popup {
        on: String,
        at: (i32, i32),
        size: (i32, i32),
    },
    PopupDone(String),
    PopupMoved(String, u32),
    Decoration(zxdg_toplevel_decoration_v1::Mode),
    /// A display shows the surface, or doesn't any more.
    Enter(String, String),
    Leave(String, String),
    BufferScale(String, i32),
    Scale(String, f64),
    Frame(String),
    Presented(String, u64),
    Discarded(String),
    PointerEnter {
        on: String,
        at: (f64, f64),
    },
    PointerLeave(String),
    PointerMove(f64, f64),
    Button(u32, bool),
    Scroll(f64, f64),
    KeyboardEnter(String),
    KeyboardLeave(String),
    Key(u32, bool),
    Modifiers {
        depressed: u32,
        group: u32,
    },
    Repeat(i32, i32),
    /// The names of all layouts.
    Keymap(String),
    FingerDown {
        on: String,
        finger: i32,
        at: (f64, f64),
    },
    FingerMove(i32, f64, f64),
    FingerUp(i32),
    FingerCancel,
    /// What is on the clipboard, by the kinds of data, or that there is nothing.
    Clipboard(Option<Vec<String>>),
    Primary(Option<Vec<String>>),
    /// Somebody wants what this app has copied.
    Asked(String),
    DragEnter(String),
    DragMove(f64, f64),
    DragLeave,
    Dropped,
    DragDone,
    DragCancelled,
    /// Something of a protocol that only one test speaks, in its own words.
    Other(String),
}

#[derive(Default)]
struct Offer {
    kinds: Vec<String>,
}

struct Toplevel {
    surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
}

struct Popup {
    surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    popup: xdg_popup::XdgPopup,
}

/// A surface and how it is drawn.
#[derive(Clone)]
struct Look {
    /// Its own size, wherever the compositor lets it choose.
    size: (i32, i32),
    color: [u8; 4],
    /// Draws again whenever it is configured.
    follows: bool,
}

/// What the app knows. Kept apart from the connection, because events arrive while that is borrowed.
pub struct Notes {
    pub seen: Vec<Seen>,
    /// The latest serial of each kind that an app needs again.
    pub press: u32,
    pub key: u32,
    pub enter: u32,
    pub touch: u32,
    /// When the pointer's button went down, in milliseconds, for every time.
    pub presses: Vec<u32>,
    names: HashMap<u32, String>,
    looks: HashMap<String, Look>,
    /// The size of the next picture, from the last configure.
    asked: HashMap<String, (i32, i32)>,
    outputs: Vec<(wl_output::WlOutput, String, i32)>,
    logical: HashMap<u32, (Pair, Pair)>,
    offers: HashMap<u32, Offer>,
    clipboard: Option<wl_data_offer::WlDataOffer>,
    primary: Option<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1>,
    dragged: Option<wl_data_offer::WlDataOffer>,
    copied: String,
    buffers: Vec<(String, [u8; 4], (i32, i32))>,
    redraw: Vec<String>,
}

impl Notes {
    fn name(&self, surface: &impl Proxy) -> String {
        let id = surface.id().protocol_id();
        self.names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("#{id}"))
    }
}

pub struct App {
    connection: Connection,
    queue: EventQueue<Notes>,
    handle: QueueHandle<Notes>,
    globals: GlobalList,
    pub notes: Notes,
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    wm: xdg_wm_base::XdgWmBase,
    seat: wl_seat::WlSeat,
    pointer: wl_pointer::WlPointer,
    data_device: wl_data_device::WlDataDevice,
    primary_device: zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    windows: HashMap<String, Toplevel>,
    popups: HashMap<String, Popup>,
}

/// Where a popup goes: next to this rectangle in its parent.
#[derive(Clone, Copy)]
pub struct Place {
    pub anchor: (i32, i32, i32, i32),
    pub size: (i32, i32),
    pub reactive: bool,
}

impl App {
    pub fn connect(path: &Path) -> App {
        App::on(UnixStream::connect(path).expect("the socket of the compositor"))
    }

    /// With a connection that is there already.
    pub fn on(stream: UnixStream) -> App {
        let connection = Connection::from_socket(stream).expect("a connection");
        let (globals, queue) =
            registry_queue_init::<Notes>(&connection).expect("the list of globals");
        let handle = queue.handle();
        let bind = "a protocol every app needs";
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=9, ()).expect(bind);
        let outputs = globals
            .contents()
            .with_list(|list| {
                list.iter()
                    .filter(|global| global.interface == "wl_output")
                    .map(|global| global.name)
                    .collect::<Vec<_>>()
            })
            .into_iter()
            .map(|name| {
                let output: wl_output::WlOutput = globals.registry().bind(name, 4, &handle, ());
                (output, String::new(), 1)
            })
            .collect();
        let data_manager: wl_data_device_manager::WlDataDeviceManager =
            globals.bind(&handle, 1..=3, ()).expect(bind);
        let primary_manager: zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1 =
            globals.bind(&handle, 1..=1, ()).expect(bind);
        let _keyboard = seat.get_keyboard(&handle, ());
        let _touch = seat.get_touch(&handle, ());
        let mut app = App {
            compositor: globals.bind(&handle, 1..=6, ()).expect(bind),
            shm: globals.bind(&handle, 1..=2, ()).expect(bind),
            wm: globals.bind(&handle, 1..=6, ()).expect(bind),
            pointer: seat.get_pointer(&handle, ()),
            data_device: data_manager.get_data_device(&seat, &handle, ()),
            primary_device: primary_manager.get_device(&seat, &handle, ()),
            seat,
            notes: Notes {
                seen: Vec::new(),
                press: 0,
                key: 0,
                enter: 0,
                touch: 0,
                presses: Vec::new(),
                names: HashMap::new(),
                looks: HashMap::new(),
                asked: HashMap::new(),
                outputs,
                logical: HashMap::new(),
                offers: HashMap::new(),
                clipboard: None,
                primary: None,
                dragged: None,
                copied: String::new(),
                buffers: Vec::new(),
                redraw: Vec::new(),
            },
            windows: HashMap::new(),
            popups: HashMap::new(),
            connection,
            handle,
            globals,
            queue: {
                queue.flush().expect("the connection");
                queue
            },
        };
        app.roundtrip();
        app
    }

    pub fn has_global(&self, interface: &str) -> bool {
        self.globals
            .contents()
            .with_list(|list| list.iter().any(|global| global.interface == interface))
    }

    /// Every protocol that it sees.
    pub fn interfaces(&self) -> Vec<String> {
        self.globals
            .contents()
            .with_list(|list| list.iter().map(|global| global.interface.clone()).collect())
    }

    /// For protocols that only one test speaks. It implements `Dispatch` for [`Notes`] itself.
    pub fn handle(&self) -> &QueueHandle<Notes> {
        &self.handle
    }

    pub fn pointer(&self) -> &wl_pointer::WlPointer {
        &self.pointer
    }

    pub fn output(&self, index: usize) -> &wl_output::WlOutput {
        &self.notes.outputs[index].0
    }

    pub fn flush(&self) {
        self.queue.flush().expect("the connection");
    }

    /// Readable when the compositor has said something. For an app that waits for something else at the same time.
    pub fn descriptor(&self) -> OwnedFd {
        let backend = self.connection.backend();
        let descriptor = backend.poll_fd().try_clone_to_owned();
        descriptor.expect("the connection")
    }

    /// A surface without a role yet.
    pub fn bare_surface(&mut self, name: &str) -> wl_surface::WlSurface {
        self.surface_named(name)
    }

    pub fn bind<I>(&self) -> I
    where
        I: Proxy + 'static,
        Notes: Dispatch<I, ()>,
    {
        self.bind_with(())
    }

    /// `data` goes to the test's own `Dispatch` with every event.
    pub fn bind_with<I, U>(&self, data: U) -> I
    where
        I: Proxy + 'static,
        U: Send + Sync + 'static,
        Notes: Dispatch<I, U>,
    {
        self.globals
            .bind(&self.handle, 1..=I::interface().version, data)
            .unwrap_or_else(|_| panic!("{} isn't offered", I::interface().name))
    }

    /// Everything sent so far has been handled, and all answers are here.
    pub fn roundtrip(&mut self) {
        self.try_roundtrip()
            .expect("the compositor cut the app off");
    }

    /// The same for an app that breaks rules.
    pub fn try_roundtrip(&mut self) -> Result<(), String> {
        let result = self.queue.roundtrip(&mut self.notes);
        self.redraw();
        match result {
            Ok(_) => Ok(()),
            Err(error) => Err(match self.connection.protocol_error() {
                Some(error) => error.to_string(),
                None => error.to_string(),
            }),
        }
    }

    /// Handles events until this is true.
    pub fn until(&mut self, what: &str, mut done: impl FnMut(&App) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.queue
                .dispatch_pending(&mut self.notes)
                .expect("the compositor cut the app off");
            self.redraw();
            if done(self) {
                return;
            }
            if !self.wait(deadline) {
                panic!("waited in vain until {what}. Seen: {:#?}", self.notes.seen);
            }
        }
    }

    /// Waits for this long and says whether anything came.
    pub fn hears_nothing_for(&mut self, time: Duration) -> bool {
        self.roundtrip();
        let before = self.notes.seen.len();
        let deadline = Instant::now() + time;
        while self.wait(deadline) {
            self.queue
                .dispatch_pending(&mut self.notes)
                .expect("the compositor cut the app off");
        }
        self.notes.seen.len() == before
    }

    fn wait(&mut self, deadline: Instant) -> bool {
        self.queue.flush().expect("the connection");
        let Some(guard) = self.queue.prepare_read() else {
            return true;
        };
        if !readable(guard.connection_fd(), deadline) {
            return false;
        }
        guard.read().is_ok()
    }

    /// Forgets what it has seen and gives it back.
    pub fn take(&mut self) -> Vec<Seen> {
        std::mem::take(&mut self.notes.seen)
    }

    pub fn saw(&self, wanted: &Seen) -> bool {
        self.notes.seen.contains(wanted)
    }

    pub fn count(&self, wanted: impl Fn(&Seen) -> bool) -> usize {
        self.notes.seen.iter().filter(|seen| wanted(seen)).count()
    }

    pub fn last<T>(&self, wanted: impl Fn(&Seen) -> Option<T>) -> Option<T> {
        self.notes.seen.iter().rev().find_map(wanted)
    }

    fn surface_named(&mut self, name: &str) -> wl_surface::WlSurface {
        let surface = self.compositor.create_surface(&self.handle, ());
        self.notes
            .names
            .insert(surface.id().protocol_id(), name.to_owned());
        surface
    }

    pub fn buffer(&self, (width, height): (i32, i32), color: [u8; 4]) -> wl_buffer::WlBuffer {
        let [red, green, blue, alpha] = color;
        let dark = |part: u8| (u16::from(part) * u16::from(alpha) / 255) as u8;
        let pixel = [dark(blue), dark(green), dark(red), alpha];
        let bytes = pixel.repeat((width * height) as usize);
        self.buffer_from((width, height), &bytes)
    }

    /// Bytes in the order blue, green, red, opacity.
    pub fn buffer_from(&self, (width, height): (i32, i32), bytes: &[u8]) -> wl_buffer::WlBuffer {
        let memory = rustix::fs::memfd_create("picture", rustix::fs::MemfdFlags::CLOEXEC)
            .expect("memory for a picture");
        let mut file = File::from(memory);
        file.write_all(bytes).expect("memory for a picture");
        let pool = self
            .shm
            .create_pool(file.as_fd(), bytes.len() as i32, &self.handle, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Argb8888,
            &self.handle,
            (),
        );
        pool.destroy();
        buffer
    }

    /// Opens a window and waits until it shows its first picture.
    pub fn window(&mut self, title: &str, size: (i32, i32), color: [u8; 4]) {
        self.prepare_window(title, size, color);
        self.show_window(title);
    }

    /// Only the first half: the window exists, and nothing was committed.
    pub fn prepare_window(&mut self, title: &str, size: (i32, i32), color: [u8; 4]) {
        let surface = self.surface_named(title);
        let xdg = self
            .wm
            .get_xdg_surface(&surface, &self.handle, title.to_owned());
        let toplevel = xdg.get_toplevel(&self.handle, title.to_owned());
        toplevel.set_title(title.to_owned());
        // Places are remembered by app, so every window here is an app of its own.
        toplevel.set_app_id(title.to_owned());
        self.notes.looks.insert(
            title.to_owned(),
            Look {
                size,
                color,
                follows: true,
            },
        );
        self.windows.insert(
            title.to_owned(),
            Toplevel {
                surface,
                xdg,
                toplevel,
            },
        );
    }

    /// The second half.
    pub fn show_window(&mut self, title: &str) {
        self.surface(title).commit();
        let name = title.to_owned();
        self.until("the window has a picture", |app| {
            app.notes.buffers.iter().any(|(on, ..)| *on == name)
        });
        self.roundtrip();
    }

    pub fn surface(&self, name: &str) -> &wl_surface::WlSurface {
        self.windows
            .get(name)
            .map(|window| &window.surface)
            .or_else(|| self.popups.get(name).map(|popup| &popup.surface))
            .unwrap_or_else(|| panic!("no surface is called {name}"))
    }

    pub fn toplevel(&self, name: &str) -> &xdg_toplevel::XdgToplevel {
        &self.windows[name].toplevel
    }

    pub fn xdg_surface(&self, name: &str) -> &xdg_surface::XdgSurface {
        self.windows
            .get(name)
            .map(|window| &window.xdg)
            .unwrap_or_else(|| &self.popups[name].xdg)
    }

    #[allow(dead_code, reason = "not every test has menus of layers")]
    pub fn keep_popup(
        &mut self,
        name: &str,
        surface: wl_surface::WlSurface,
        xdg: xdg_surface::XdgSurface,
        popup: xdg_popup::XdgPopup,
    ) {
        let popup = Popup {
            surface,
            xdg,
            popup,
        };
        self.popups.insert(name.to_owned(), popup);
    }

    pub fn close(&mut self, name: &str) {
        if let Some(window) = self.windows.remove(name) {
            window.toplevel.destroy();
            window.xdg.destroy();
            window.surface.destroy();
        }
        if let Some(popup) = self.popups.remove(name) {
            popup.popup.destroy();
            popup.xdg.destroy();
            popup.surface.destroy();
        }
        self.notes.looks.remove(name);
        self.roundtrip();
    }

    /// From now on, the app doesn't draw by itself when it is asked for another size.
    pub fn stops_following(&mut self, name: &str) {
        self.notes.looks.get_mut(name).expect("a surface").follows = false;
    }

    /// Draws all of a surface in another color.
    pub fn paint(&mut self, name: &str, color: [u8; 4]) {
        let look = self.notes.looks.get_mut(name).expect("a surface");
        look.color = color;
        let size = self.size(name);
        self.attach(name, size, color);
        self.roundtrip();
    }

    /// After it took its picture away. The next one is the first one again.
    pub fn forget_picture(&mut self, name: &str) {
        self.notes.buffers.retain(|(on, ..)| on != name);
        self.notes.asked.remove(name);
    }

    /// Changes only one rectangle of a surface.
    pub fn paint_part(&mut self, name: &str, (x, y, w, h): (i32, i32, i32, i32), color: [u8; 4]) {
        let (width, height) = self.size(name);
        let old = self.notes.looks[name].color;
        let mut bytes = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            for column in 0..width {
                let inside = (x..x + w).contains(&column) && (y..y + h).contains(&row);
                let [red, green, blue, alpha] = if inside { color } else { old };
                bytes.extend([blue, green, red, alpha]);
            }
        }
        let buffer = self.buffer_from((width, height), &bytes);
        let surface = self.surface(name);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(x, y, w, h);
        surface.commit();
        self.roundtrip();
    }

    /// The size a surface has right now.
    pub fn size(&self, name: &str) -> (i32, i32) {
        self.notes
            .buffers
            .iter()
            .rev()
            .find(|(on, ..)| on == name)
            .map_or(self.notes.looks[name].size, |(.., size)| *size)
    }

    fn attach(&mut self, name: &str, size: (i32, i32), color: [u8; 4]) {
        let buffer = self.buffer(size, color);
        let surface = self.surface(name);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        self.notes.buffers.push((name.to_owned(), color, size));
    }

    fn redraw(&mut self) {
        for name in std::mem::take(&mut self.notes.redraw) {
            let Some(look) = self.notes.looks.get(&name).cloned() else {
                continue;
            };
            let first = !self.notes.buffers.iter().any(|(on, ..)| *on == name);
            if !first && !look.follows {
                continue;
            }
            let (width, height) = self.notes.asked.get(&name).copied().unwrap_or_default();
            let size = (
                if width > 0 { width } else { look.size.0 },
                if height > 0 { height } else { look.size.1 },
            );
            if first || self.size(&name) != size {
                self.attach(&name, size, look.color);
            } else {
                self.surface(&name).commit();
            }
        }
        self.queue.flush().ok();
    }

    /// Asks to be told when it is time for the next picture, without drawing one.
    pub fn ask_for_frame(&mut self, name: &str) {
        let surface = self.surface(name);
        surface.frame(&self.handle, name.to_owned());
        surface.commit();
        self.queue.flush().expect("the connection");
    }

    pub fn positioner(&self, place: Place) -> xdg_positioner::XdgPositioner {
        use xdg_positioner::{Anchor, ConstraintAdjustment, Gravity};
        let positioner = self.wm.create_positioner(&self.handle, ());
        let (x, y, width, height) = place.anchor;
        positioner.set_anchor_rect(x, y, width, height);
        positioner.set_size(place.size.0, place.size.1);
        positioner.set_anchor(Anchor::BottomLeft);
        positioner.set_gravity(Gravity::BottomRight);
        positioner.set_constraint_adjustment(
            ConstraintAdjustment::SlideX
                | ConstraintAdjustment::SlideY
                | ConstraintAdjustment::FlipY,
        );
        if place.reactive {
            positioner.set_reactive();
        }
        positioner
    }

    /// Opens a popup. With a serial, it takes all clicks and keys like a menu.
    pub fn popup(
        &mut self,
        name: &str,
        parent: &str,
        place: Place,
        color: [u8; 4],
        grab: Option<u32>,
    ) {
        let surface = self.surface_named(name);
        let xdg = self
            .wm
            .get_xdg_surface(&surface, &self.handle, name.to_owned());
        let positioner = self.positioner(place);
        let parent = self.xdg_surface(parent).clone();
        let popup = xdg.get_popup(Some(&parent), &positioner, &self.handle, name.to_owned());
        positioner.destroy();
        if let Some(serial) = grab {
            popup.grab(&self.seat, serial);
        }
        self.notes.looks.insert(
            name.to_owned(),
            Look {
                size: place.size,
                color,
                follows: true,
            },
        );
        self.popups.insert(
            name.to_owned(),
            Popup {
                surface,
                xdg,
                popup,
            },
        );
        self.surface(name).commit();
        self.roundtrip();
        self.roundtrip();
    }

    pub fn reposition(&mut self, name: &str, place: Place, token: u32) {
        let positioner = self.positioner(place);
        self.popups[name].popup.reposition(&positioner, token);
        positioner.destroy();
        self.roundtrip();
    }

    pub fn seat(&self) -> &wl_seat::WlSeat {
        &self.seat
    }

    /// Something small on top of a surface that moves with it.
    pub fn subsurface(
        &mut self,
        name: &str,
        parent: &str,
        at: (i32, i32),
        size: (i32, i32),
        color: [u8; 4],
    ) -> wl_subsurface::WlSubsurface {
        let subcompositor: wl_subcompositor::WlSubcompositor = self.bind();
        let surface = self.surface_named(name);
        let subsurface =
            subcompositor.get_subsurface(&surface, self.surface(parent), &self.handle, ());
        subsurface.set_position(at.0, at.1);
        let buffer = self.buffer(size, color);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, size.0, size.1);
        surface.commit();
        self.surface(parent).commit();
        self.roundtrip();
        subsurface
    }

    /// Says that nothing behind this part of a surface can be seen.
    pub fn opaque(&mut self, surface: &wl_surface::WlSurface, size: (i32, i32)) {
        let region = self.compositor.create_region(&self.handle, ());
        region.add(0, 0, size.0, size.1);
        surface.set_opaque_region(Some(&region));
        region.destroy();
        // It counts together with a new picture.
        let name = self.notes.name(surface);
        let color = self.notes.looks[&name].color;
        self.paint(&name, color);
    }

    /// Where a surface takes clicks. Elsewhere they go through.
    pub fn takes_input(&mut self, name: &str, (x, y, width, height): (i32, i32, i32, i32)) {
        let region = self.compositor.create_region(&self.handle, ());
        region.add(x, y, width, height);
        self.surface(name).set_input_region(Some(&region));
        region.destroy();
        self.surface(name).commit();
        self.roundtrip();
    }

    pub fn viewport(&mut self, name: &str) -> wp_viewport::WpViewport {
        let viewporter: wp_viewporter::WpViewporter = self.bind();
        viewporter.get_viewport(self.surface(name), &self.handle, ())
    }

    /// Shows one color without any memory for a picture.
    pub fn single_pixel(&mut self, name: &str, [red, green, blue, alpha]: [u8; 4]) {
        let manager: wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1 = self.bind();
        let wide = |part: u8| u32::from(part) * 0x0101_0101;
        let buffer = manager.create_u32_rgba_buffer(
            wide(red),
            wide(green),
            wide(blue),
            wide(alpha),
            &self.handle,
            (),
        );
        let surface = self.surface(name);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 1, 1);
        surface.commit();
        self.roundtrip();
    }

    pub fn watch_scale(&mut self, name: &str) {
        let manager: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 = self.bind();
        manager.get_fractional_scale(self.surface(name), &self.handle, name.to_owned());
        self.queue.flush().expect("the connection");
    }

    /// Asks when the next picture of a surface is on the screen.
    pub fn watch_presentation(&mut self, name: &str) {
        let presentation: wp_presentation::WpPresentation = self.bind();
        presentation.feedback(self.surface(name), &self.handle, name.to_owned());
    }

    pub fn decorate(
        &mut self,
        name: &str,
    ) -> zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1 {
        let manager: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 = self.bind();
        manager.get_toplevel_decoration(self.toplevel(name), &self.handle, ())
    }

    /// The name, scale, place and size of every display, as an app sees them.
    pub fn outputs(&mut self) -> Vec<(String, i32, Pair, Pair)> {
        let manager: zxdg_output_manager_v1::ZxdgOutputManagerV1 = self.bind();
        for (output, ..) in &self.notes.outputs {
            let id = output.id().protocol_id();
            manager.get_xdg_output(output, &self.handle, id);
        }
        self.roundtrip();
        self.notes
            .outputs
            .iter()
            .map(|(output, name, scale)| {
                let (at, size) = self.notes.logical[&output.id().protocol_id()];
                (name.clone(), *scale, at, size)
            })
            .collect()
    }

    /// A pointer of the app's own, in one color.
    pub fn set_cursor(&mut self, size: (i32, i32), hotspot: (i32, i32), color: [u8; 4]) {
        let surface = self.surface_named("cursor");
        self.pointer
            .set_cursor(self.notes.enter, Some(&surface), hotspot.0, hotspot.1);
        let buffer = self.buffer(size, color);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, size.0, size.1);
        surface.commit();
        self.roundtrip();
    }

    pub fn hide_cursor(&mut self) {
        self.pointer.set_cursor(self.notes.enter, None, 0, 0);
        self.roundtrip();
    }

    /// Offers a text to other apps, as after Ctrl+C.
    pub fn copy(&mut self, text: &str, serial: u32) {
        self.notes.copied = text.to_owned();
        let manager: wl_data_device_manager::WlDataDeviceManager = self.bind();
        let source = manager.create_data_source(&self.handle, ());
        source.offer("text/plain".into());
        self.data_device.set_selection(Some(&source), serial);
        self.roundtrip();
    }

    /// Offers it for the middle button.
    pub fn select(&mut self, text: &str, serial: u32) {
        self.notes.copied = text.to_owned();
        let manager: zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1 =
            self.bind();
        let source = manager.create_source(&self.handle, ());
        source.offer("text/plain".into());
        self.primary_device.set_selection(Some(&source), serial);
        self.roundtrip();
    }

    /// Reads what another app has copied. That app has to handle its events meanwhile.
    pub fn paste(&mut self, from: &mut App) -> String {
        let offer = self.notes.clipboard.clone().expect("something to paste");
        self.read(from, |writer| {
            offer.receive("text/plain".into(), writer.as_fd())
        })
    }

    /// Asks for what is on the clipboard, without waiting for it.
    #[allow(dead_code)]
    pub fn pastes(&mut self) -> OwnedFd {
        let (reader, writer) = rustix::pipe::pipe().expect("a pipe");
        let offer = self.notes.clipboard.clone().expect("something to paste");
        offer.receive("text/plain".into(), writer.as_fd());
        drop(writer);
        self.roundtrip();
        reader
    }

    /// The same for what the middle button pastes.
    pub fn pastes_primary(&mut self) -> OwnedFd {
        let (reader, writer) = rustix::pipe::pipe().expect("a pipe");
        let offer = self.notes.primary.clone().expect("something to paste");
        offer.receive("text/plain".into(), writer.as_fd());
        drop(writer);
        self.roundtrip();
        reader
    }

    /// The same for what is dragged over it.
    pub fn looks_at_drag(&mut self) -> OwnedFd {
        let (reader, writer) = rustix::pipe::pipe().expect("a pipe");
        let offer = self.notes.dragged.clone().expect("something is dragged");
        offer.receive("text/plain".into(), writer.as_fd());
        drop(writer);
        self.roundtrip();
        reader
    }

    pub fn paste_primary(&mut self, from: &mut App) -> String {
        let offer = self.notes.primary.clone().expect("something to paste");
        self.read(from, |writer| {
            offer.receive("text/plain".into(), writer.as_fd())
        })
    }

    /// Reads what was dropped on this app.
    pub fn read_drop(&mut self, from: &mut App) -> String {
        let offer = self.notes.dragged.clone().expect("something was dropped");
        let text = self.read(from, |writer| {
            offer.receive("text/plain".into(), writer.as_fd());
        });
        offer.finish();
        self.roundtrip();
        text
    }

    pub fn read(&mut self, from: &mut App, ask: impl FnOnce(&OwnedFd)) -> String {
        let (reader, writer) = rustix::pipe::pipe().expect("a pipe");
        ask(&writer);
        drop(writer);
        self.roundtrip();
        from.until("somebody asks for the data", |app| {
            app.count(|seen| matches!(seen, Seen::Asked(_))) > 0
        });
        let mut text = String::new();
        assert!(readable(&reader, Instant::now() + PATIENCE));
        File::from(reader)
            .read_to_string(&mut text)
            .expect("the data");
        text
    }

    /// Starts to drag a text out of a window. `icon` hangs on the pointer.
    pub fn drag(&mut self, from: &str, text: &str, icon: Option<((i32, i32), [u8; 4])>) {
        self.notes.copied = text.to_owned();
        let manager: wl_data_device_manager::WlDataDeviceManager = self.bind();
        let source = manager.create_data_source(&self.handle, ());
        source.offer("text/plain".into());
        source.set_actions(wl_data_device_manager::DndAction::Copy);
        let icon = icon.map(|(size, color)| {
            let surface = self.surface_named("dragged");
            (surface, size, color)
        });
        self.data_device.start_drag(
            Some(&source),
            self.surface(from),
            icon.as_ref().map(|(surface, ..)| surface),
            self.notes.press,
        );
        if let Some((surface, size, color)) = icon {
            let buffer = self.buffer(size, color);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);
            surface.commit();
        }
        self.roundtrip();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Notes {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// Most handlers only write down what they are told.
macro_rules! hears {
    ($interface:ty, $data:ty, |$notes:ident, $proxy:ident, $event:ident, $user:ident| $body:block) => {
        impl Dispatch<$interface, $data> for Notes {
            fn event(
                $notes: &mut Self,
                $proxy: &$interface,
                $event: <$interface as Proxy>::Event,
                $user: &$data,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                $body
            }
        }
    };
}

hears!(xdg_wm_base::XdgWmBase, (), |_notes, proxy, event, _user| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        proxy.pong(serial);
    }
});

hears!(
    xdg_surface::XdgSurface,
    String,
    |notes, proxy, event, name| {
        if let xdg_surface::Event::Configure { serial } = event {
            proxy.ack_configure(serial);
            notes.redraw.push(name.clone());
        }
    }
);

hears!(
    xdg_toplevel::XdgToplevel,
    String,
    |notes, _proxy, event, name| {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                notes.asked.insert(name.clone(), (width, height));
                let states = states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter_map(|bytes| u32::from_ne_bytes(*bytes).try_into().ok())
                    .collect();
                notes.seen.push(Seen::Window {
                    on: name.clone(),
                    size: (width, height),
                    states,
                });
            }
            xdg_toplevel::Event::Close => notes.seen.push(Seen::CloseWindow(name.clone())),
            _ => {}
        }
    }
);

hears!(xdg_popup::XdgPopup, String, |notes, _proxy, event, name| {
    match event {
        xdg_popup::Event::Configure {
            x,
            y,
            width,
            height,
        } => {
            notes.asked.insert(name.clone(), (width, height));
            notes.seen.push(Seen::Popup {
                on: name.clone(),
                at: (x, y),
                size: (width, height),
            });
        }
        xdg_popup::Event::PopupDone => notes.seen.push(Seen::PopupDone(name.clone())),
        xdg_popup::Event::Repositioned { token } => {
            notes.seen.push(Seen::PopupMoved(name.clone(), token));
        }
        _ => {}
    }
});

hears!(wl_surface::WlSurface, (), |notes, surface, event, _user| {
    let on = notes.name(surface);
    let display = |notes: &Notes, output: &wl_output::WlOutput| {
        let known = notes.outputs.iter().find(|(other, ..)| other == output);
        known.map(|(_, name, _)| name.clone()).unwrap_or_default()
    };
    match event {
        wl_surface::Event::Enter { output } => {
            let display = display(notes, &output);
            notes.seen.push(Seen::Enter(on, display));
        }
        wl_surface::Event::Leave { output } => {
            let display = display(notes, &output);
            notes.seen.push(Seen::Leave(on, display));
        }
        wl_surface::Event::PreferredBufferScale { factor } => {
            notes.seen.push(Seen::BufferScale(on, factor));
        }
        _ => {}
    }
});

hears!(
    wl_callback::WlCallback,
    String,
    |notes, _proxy, event, name| {
        if let wl_callback::Event::Done { .. } = event {
            notes.seen.push(Seen::Frame(name.clone()));
        }
    }
);

hears!(
    wp_presentation_feedback::WpPresentationFeedback,
    String,
    |notes, _proxy, event, name| {
        match event {
            wp_presentation_feedback::Event::Presented { seq_lo, seq_hi, .. } => {
                let sequence = u64::from(seq_hi) << 32 | u64::from(seq_lo);
                notes.seen.push(Seen::Presented(name.clone(), sequence));
            }
            wp_presentation_feedback::Event::Discarded => {
                notes.seen.push(Seen::Discarded(name.clone()));
            }
            _ => {}
        }
    }
);

hears!(
    wp_fractional_scale_v1::WpFractionalScaleV1,
    String,
    |notes, _proxy, event, name| {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = f64::from(scale) / 120.0;
            notes.seen.push(Seen::Scale(name.clone(), scale));
        }
    }
);

hears!(
    zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
    (),
    |notes, _proxy, event, _user| {
        if let zxdg_toplevel_decoration_v1::Event::Configure {
            mode: WEnum::Value(mode),
        } = event
        {
            notes.seen.push(Seen::Decoration(mode));
        }
    }
);

hears!(wl_output::WlOutput, (), |notes, output, event, _user| {
    if let Some((_, name, scale)) = notes.outputs.iter_mut().find(|(other, ..)| other == output) {
        match event {
            wl_output::Event::Name { name: new } => *name = new,
            wl_output::Event::Scale { factor } => *scale = factor,
            _ => {}
        }
    }
});

hears!(
    zxdg_output_v1::ZxdgOutputV1,
    u32,
    |notes, _proxy, event, id| {
        let entry = notes.logical.entry(*id).or_default();
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => entry.0 = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => entry.1 = (width, height),
            _ => {}
        }
    }
);

hears!(wl_pointer::WlPointer, (), |notes, _proxy, event, _user| {
    match event {
        wl_pointer::Event::Enter {
            serial,
            surface,
            surface_x,
            surface_y,
        } => {
            notes.enter = serial;
            let on = notes.name(&surface);
            notes.seen.push(Seen::PointerEnter {
                on,
                at: (surface_x, surface_y),
            });
        }
        wl_pointer::Event::Leave { surface, .. } => {
            let on = notes.name(&surface);
            notes.seen.push(Seen::PointerLeave(on));
        }
        wl_pointer::Event::Motion {
            surface_x,
            surface_y,
            ..
        } => notes.seen.push(Seen::PointerMove(surface_x, surface_y)),
        wl_pointer::Event::Button {
            serial,
            button,
            state,
            time,
        } => {
            let pressed = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
            if pressed {
                notes.press = serial;
                notes.presses.push(time);
            }
            notes.seen.push(Seen::Button(button, pressed));
        }
        wl_pointer::Event::Axis { axis, value, .. } => {
            let across = axis == WEnum::Value(wl_pointer::Axis::HorizontalScroll);
            notes.seen.push(match across {
                true => Seen::Scroll(value, 0.0),
                false => Seen::Scroll(0.0, value),
            });
        }
        _ => {}
    }
});

hears!(
    wl_keyboard::WlKeyboard,
    (),
    |notes, _proxy, event, _user| {
        match event {
            wl_keyboard::Event::Enter { surface, .. } => {
                let on = notes.name(&surface);
                notes.seen.push(Seen::KeyboardEnter(on));
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                let on = notes.name(&surface);
                notes.seen.push(Seen::KeyboardLeave(on));
            }
            wl_keyboard::Event::Key {
                serial, key, state, ..
            } => {
                notes.key = serial;
                let pressed = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                notes.seen.push(Seen::Key(key, pressed));
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                group,
                ..
            } => notes.seen.push(Seen::Modifiers {
                depressed: mods_depressed,
                group,
            }),
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                notes.seen.push(Seen::Repeat(rate, delay));
            }
            wl_keyboard::Event::Keymap { fd, size, .. } => {
                let mut text = vec![0; size as usize];
                use std::os::unix::fs::FileExt;
                File::from(fd)
                    .read_exact_at(&mut text, 0)
                    .expect("the keymap");
                let text = String::from_utf8_lossy(&text).into_owned();
                let names: Vec<&str> = text
                    .lines()
                    .filter(|line| line.trim_start().starts_with("name["))
                    .collect();
                notes.seen.push(Seen::Keymap(names.join("\n")));
            }
            _ => {}
        }
    }
);

hears!(wl_touch::WlTouch, (), |notes, _proxy, event, _user| {
    match event {
        wl_touch::Event::Down {
            serial,
            surface,
            id,
            x,
            y,
            ..
        } => {
            notes.touch = serial;
            let on = notes.name(&surface);
            notes.seen.push(Seen::FingerDown {
                on,
                finger: id,
                at: (x, y),
            });
        }
        wl_touch::Event::Motion { id, x, y, .. } => notes.seen.push(Seen::FingerMove(id, x, y)),
        wl_touch::Event::Up { id, .. } => notes.seen.push(Seen::FingerUp(id)),
        wl_touch::Event::Cancel => notes.seen.push(Seen::FingerCancel),
        _ => {}
    }
});

hears!(
    wl_data_offer::WlDataOffer,
    (),
    |notes, offer, event, _user| {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            let id = offer.id().protocol_id();
            notes.offers.entry(id).or_default().kinds.push(mime_type);
        }
    }
);

hears!(
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    (),
    |notes, offer, event, _user| {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            let id = offer.id().protocol_id();
            notes.offers.entry(id).or_default().kinds.push(mime_type);
        }
    }
);

hears!(
    wl_data_source::WlDataSource,
    (),
    |notes, _proxy, event, _user| {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                File::from(fd)
                    .write_all(notes.copied.as_bytes())
                    .expect("somebody reads it");
                notes.seen.push(Seen::Asked(mime_type));
            }
            wl_data_source::Event::DndFinished => notes.seen.push(Seen::DragDone),
            wl_data_source::Event::Cancelled => notes.seen.push(Seen::DragCancelled),
            _ => {}
        }
    }
);

hears!(
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
    (),
    |notes, _proxy, event, _user| {
        if let zwp_primary_selection_source_v1::Event::Send { mime_type, fd } = event {
            File::from(fd)
                .write_all(notes.copied.as_bytes())
                .expect("somebody reads it");
            notes.seen.push(Seen::Asked(mime_type));
        }
    }
);

impl Dispatch<wl_data_device::WlDataDevice, ()> for Notes {
    fn event(
        notes: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Selection { id } => {
                let kinds = id.as_ref().map(|offer| {
                    let offer = notes.offers.remove(&offer.id().protocol_id());
                    offer.unwrap_or_default().kinds
                });
                notes.clipboard = id;
                notes.seen.push(Seen::Clipboard(kinds));
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                id,
                ..
            } => {
                let on = notes.name(&surface);
                if let Some(offer) = &id {
                    offer.accept(serial, Some("text/plain".into()));
                    let copy = wl_data_device_manager::DndAction::Copy;
                    offer.set_actions(copy, copy);
                }
                notes.dragged = id;
                notes.seen.push(Seen::DragEnter(on));
            }
            wl_data_device::Event::Motion { x, y, .. } => notes.seen.push(Seen::DragMove(x, y)),
            wl_data_device::Event::Leave => notes.seen.push(Seen::DragLeave),
            wl_data_device::Event::Drop => notes.seen.push(Seen::Dropped),
            _ => {}
        }
    }

    event_created_child!(Notes, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for Notes {
    fn event(
        notes: &mut Self,
        _: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_device_v1::Event::Selection { id } = event {
            let kinds = id.as_ref().map(|offer| {
                let offer = notes.offers.remove(&offer.id().protocol_id());
                offer.unwrap_or_default().kinds
            });
            notes.primary = id;
            notes.seen.push(Seen::Primary(kinds));
        }
    }

    event_created_child!(Notes, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE
            => (zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()),
    ]);
}

delegate_noop!(Notes: ignore wl_seat::WlSeat);
delegate_noop!(Notes: ignore wl_shm::WlShm);
delegate_noop!(Notes: ignore wl_buffer::WlBuffer);
delegate_noop!(Notes: ignore wp_presentation::WpPresentation);
delegate_noop!(Notes: wl_compositor::WlCompositor);
delegate_noop!(Notes: wl_region::WlRegion);
delegate_noop!(Notes: wl_shm_pool::WlShmPool);
delegate_noop!(Notes: wl_subcompositor::WlSubcompositor);
delegate_noop!(Notes: wl_subsurface::WlSubsurface);
delegate_noop!(Notes: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Notes: xdg_positioner::XdgPositioner);
delegate_noop!(Notes: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(Notes: zxdg_output_manager_v1::ZxdgOutputManagerV1);
delegate_noop!(Notes: wp_viewporter::WpViewporter);
delegate_noop!(Notes: wp_viewport::WpViewport);
delegate_noop!(Notes: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Notes: wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1);
delegate_noop!(Notes: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Notes: wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(Notes: zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1);
