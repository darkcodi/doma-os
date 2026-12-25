//! The desktop around the nested mode, seen as one of its apps: globals, windows, and what the person does in them.
//!
//! Events only leave a note here. [`super::Nested`] acts on the notes afterwards, when nothing of Wayland is borrowed any more.

use std::{
    collections::HashMap,
    os::fd::{AsFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use smithay::{
    backend::{
        allocator::{Format, Fourcc, Modifier},
        input::{Axis, AxisRelativeDirection, AxisSource, InputTime},
    },
    input::pointer::AxisFrame,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_surface, wl_touch,
    },
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
        keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1 as inhibit_manager,
            zwp_keyboard_shortcuts_inhibitor_v1 as inhibitor,
        },
        linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
        },
        pointer_gestures::zv1::client::{
            zwp_pointer_gesture_hold_v1, zwp_pointer_gesture_pinch_v1,
            zwp_pointer_gesture_swipe_v1, zwp_pointer_gestures_v1,
        },
        viewporter::client::{wp_viewport, wp_viewporter},
    },
    xdg::{
        decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1},
        shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
    },
};

use crate::seat::Gesture;

/// Which window. A number is never used twice, so a late event of a window that is gone reaches nobody.
pub type Key = u32;

/// What the outer desktop reported. Positions are parts of the window, from 0 to 1.
#[derive(Debug, Clone)]
pub enum Event {
    /// The window has to have this size, or may choose it.
    Configured(Key, Option<(i32, i32)>),
    Scale(Key, f64),
    Closed(Key),
    /// The last picture is on the screen, and another one may come.
    Shown(Key),
    KeyboardLeft,
    PointerLeft,
    Key {
        key: u32,
        pressed: bool,
    },
    Pointer {
        window: Key,
        at: (f64, f64),
    },
    Button {
        button: u32,
        pressed: bool,
    },
    Scroll(AxisFrame),
    FingerDown {
        window: Key,
        finger: u32,
        at: (f64, f64),
    },
    FingerMove {
        window: Key,
        finger: u32,
        at: (f64, f64),
    },
    FingerUp(u32),
    FingerFrame,
    FingerCancel,
    Gesture(Gesture),
}

/// A window on the outer desktop.
#[derive(Debug)]
pub struct Window {
    pub key: Key,
    pub surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
    viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    decoration: Option<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1>,
    /// Every key goes to this window while it has the keyboard.
    grab: Option<inhibitor::ZwpKeyboardShortcutsInhibitorV1>,
}

/// What the graphics card of the outer desktop can show.
#[derive(Debug, Default, Clone)]
pub struct Feedback {
    pub device: Option<u64>,
    pub formats: Vec<Format>,
    table: Vec<Format>,
    pub done: bool,
}

/// Everything the outer desktop offers.
pub struct Outer {
    handle: QueueHandle<Outer>,
    compositor: wl_compositor::WlCompositor,
    pub shm: wl_shm::WlShm,
    wm: xdg_wm_base::XdgWmBase,
    viewporter: Option<wp_viewporter::WpViewporter>,
    fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    decorations: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
    inhibitors: Option<inhibit_manager::ZwpKeyboardShortcutsInhibitManagerV1>,
    gestures: Option<zwp_pointer_gestures_v1::ZwpPointerGesturesV1>,
    pub dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,
    pub feedback: Feedback,

    next: Key,
    /// Which window a surface is, and how large it is there.
    surfaces: HashMap<u32, (Key, (i32, i32))>,
    /// The size a window got with the next configure.
    asked: HashMap<Key, Option<(i32, i32)>>,
    under: Option<Key>,
    fingers: HashMap<i32, Key>,
    scroll: Option<AxisFrame>,
    /// For the end of a gesture, which doesn't say anything itself.
    pub events: Vec<Event>,
}

impl Outer {
    pub fn new(globals: &GlobalList, handle: &QueueHandle<Outer>) -> Result<Self, String> {
        let missing =
            |what: &str| format!("The desktop around it doesn't offer {what}, which windows need.");
        let seat: Option<wl_seat::WlSeat> = globals.bind(handle, 5..=9, ()).ok();
        Ok(Outer {
            handle: handle.clone(),
            compositor: globals
                .bind(handle, 4..=6, ())
                .map_err(|_| missing("wl_compositor"))?,
            shm: globals
                .bind(handle, 1..=1, ())
                .map_err(|_| missing("wl_shm"))?,
            wm: globals
                .bind(handle, 1..=6, ())
                .map_err(|_| missing("xdg_wm_base"))?,
            viewporter: globals.bind(handle, 1..=1, ()).ok(),
            fractional: globals.bind(handle, 1..=1, ()).ok(),
            decorations: globals.bind(handle, 1..=1, ()).ok(),
            inhibitors: globals.bind(handle, 1..=1, ()).ok(),
            gestures: globals.bind(handle, 1..=3, ()).ok(),
            dmabuf: globals.bind(handle, 4..=5, ()).ok(),
            seat,
            keyboard: None,
            pointer: None,
            touch: None,
            feedback: Feedback::default(),
            next: 1,
            surfaces: HashMap::new(),
            asked: HashMap::new(),
            under: None,
            fingers: HashMap::new(),
            scroll: None,
            events: Vec::new(),
        })
    }

    pub fn handle(&self) -> &QueueHandle<Outer> {
        &self.handle
    }

    /// Whether a window can have another size than its picture.
    pub fn can_scale(&self) -> bool {
        self.viewporter.is_some()
    }

    pub fn ask_for_feedback(&self) -> bool {
        let Some(dmabuf) = &self.dmabuf else {
            return false;
        };
        dmabuf.get_default_feedback(&self.handle, ());
        true
    }

    pub fn open(&mut self, title: &str) -> Window {
        let key = self.next;
        self.next += 1;
        let handle = &self.handle;
        let surface = self.compositor.create_surface(handle, key);
        let xdg = self.wm.get_xdg_surface(&surface, handle, key);
        let toplevel = xdg.get_toplevel(handle, key);
        toplevel.set_title(title.into());
        toplevel.set_app_id("doma-compositor".into());
        let decoration = self.decorations.as_ref().map(|manager| {
            let decoration = manager.get_toplevel_decoration(&toplevel, handle, ());
            decoration.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            decoration
        });
        let window = Window {
            key,
            viewport: self
                .viewporter
                .as_ref()
                .map(|viewporter| viewporter.get_viewport(&surface, handle, ())),
            fractional: self
                .fractional
                .as_ref()
                .map(|manager| manager.get_fractional_scale(&surface, handle, key)),
            decoration,
            grab: None,
            surface,
            xdg,
            toplevel,
        };
        self.surfaces
            .insert(window.surface.id().protocol_id(), (key, (1, 1)));
        // The first commit has no picture. The answer is the first size.
        window.surface.commit();
        window
    }

    /// The window's size on the outer desktop, whatever its picture has.
    pub fn resize(&mut self, window: &Window, size: (i32, i32)) {
        if let Some(viewport) = &window.viewport {
            viewport.set_destination(size.0.max(1), size.1.max(1));
        }
        if let Some(entry) = self.surfaces.get_mut(&window.surface.id().protocol_id()) {
            entry.1 = size;
        }
    }

    pub fn close(&mut self, window: Window) {
        self.surfaces.remove(&window.surface.id().protocol_id());
        self.asked.remove(&window.key);
        self.fingers.retain(|_, key| *key != window.key);
        if self.under == Some(window.key) {
            self.under = None;
        }
        if let Some(grab) = window.grab {
            grab.destroy();
        }
        if let Some(fractional) = window.fractional {
            fractional.destroy();
        }
        if let Some(viewport) = window.viewport {
            viewport.destroy();
        }
        if let Some(decoration) = window.decoration {
            decoration.destroy();
        }
        window.toplevel.destroy();
        window.xdg.destroy();
        window.surface.destroy();
    }

    /// Whether every key goes to this window while it has the keyboard, also the ones of the outer desktop.
    pub fn grab(&self, window: &mut Window, on: bool) {
        if !on {
            if let Some(grab) = window.grab.take() {
                grab.destroy();
            }
        } else if window.grab.is_none()
            && let (Some(manager), Some(seat)) = (&self.inhibitors, &self.seat)
        {
            window.grab = Some(manager.inhibit_shortcuts(&window.surface, seat, &self.handle, ()));
        }
    }

    /// Where in a window this is, as a part of it.
    fn part(&self, key: Key, x: f64, y: f64) -> (f64, f64) {
        let size = self
            .surfaces
            .values()
            .find(|(other, _)| *other == key)
            .map_or((1, 1), |(_, size)| *size);
        (x / f64::from(size.0.max(1)), y / f64::from(size.1.max(1)))
    }

    fn window_of(&self, surface: &wl_surface::WlSurface) -> Option<Key> {
        self.surfaces
            .get(&surface.id().protocol_id())
            .map(|(key, _)| *key)
    }

    fn scrolled(&mut self) -> &mut AxisFrame {
        self.scroll
            .get_or_insert_with(|| AxisFrame::new(InputTime::now()))
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Outer {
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

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Outer {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, Key> for Outer {
    fn event(
        outer: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        key: &Key,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                let size = (width > 0 && height > 0).then_some((width, height));
                outer.asked.insert(*key, size);
            }
            xdg_toplevel::Event::Close => outer.events.push(Event::Closed(*key)),
            _ => {}
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, Key> for Outer {
    fn event(
        outer: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        key: &Key,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            let size = outer.asked.remove(key).flatten();
            outer.events.push(Event::Configured(*key, size));
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, Key> for Outer {
    fn event(
        outer: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        key: &Key,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = f64::from(scale) / 120.0;
            outer.events.push(Event::Scale(*key, scale.clamp(0.5, 8.0)));
        }
    }
}

/// The answer to `wl_surface.frame`.
impl Dispatch<wl_callback::WlCallback, Key> for Outer {
    fn event(
        outer: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        key: &Key,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            outer.events.push(Event::Shown(*key));
        }
    }
}

/// Whether the outer desktop still reads a picture.
pub type Busy = Arc<AtomicBool>;

impl Dispatch<wl_buffer::WlBuffer, Busy> for Outer {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        busy: &Busy,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Relaxed);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Outer {
    fn event(
        outer: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(can),
        } = event
        else {
            return;
        };
        if !can.contains(wl_seat::Capability::Keyboard) {
            if let Some(keyboard) = outer.keyboard.take() {
                keyboard.release();
                outer.events.push(Event::KeyboardLeft);
            }
        } else if outer.keyboard.is_none() {
            outer.keyboard = Some(seat.get_keyboard(handle, ()));
        }
        if !can.contains(wl_seat::Capability::Pointer) {
            if let Some(pointer) = outer.pointer.take() {
                pointer.release();
                outer.events.push(Event::PointerLeft);
            }
        } else if outer.pointer.is_none() {
            let pointer = seat.get_pointer(handle, ());
            if let Some(gestures) = &outer.gestures {
                gestures.get_swipe_gesture(&pointer, handle, ());
                gestures.get_pinch_gesture(&pointer, handle, ());
                if gestures.version() >= 3 {
                    gestures.get_hold_gesture(&pointer, handle, ());
                }
            }
            outer.pointer = Some(pointer);
        }
        if !can.contains(wl_seat::Capability::Touch) {
            if let Some(touch) = outer.touch.take() {
                touch.release();
                outer.events.push(Event::FingerCancel);
            }
        } else if outer.touch.is_none() {
            outer.touch = Some(seat.get_touch(handle, ()));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Outer {
    fn event(
        outer: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Leave { .. } => outer.events.push(Event::KeyboardLeft),
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(state),
                ..
            } if state != wl_keyboard::KeyState::Repeated => outer.events.push(Event::Key {
                key,
                pressed: state == wl_keyboard::KeyState::Pressed,
            }),
            // Layouts and modifiers are this desktop's own business.
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Outer {
    fn event(
        outer: &mut Self,
        pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                // The desktop inside draws its own.
                pointer.set_cursor(serial, None, 0, 0);
                outer.under = outer.window_of(&surface);
                outer.pointer_at(surface_x, surface_y);
            }
            wl_pointer::Event::Leave { .. } => {
                outer.under = None;
                outer.events.push(Event::PointerLeft);
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => outer.pointer_at(surface_x, surface_y),
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(state),
                ..
            } => outer.events.push(Event::Button {
                button,
                pressed: state == wl_pointer::ButtonState::Pressed,
            }),
            wl_pointer::Event::Axis {
                axis: WEnum::Value(axis),
                value,
                ..
            } => {
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.value(from_outer(axis), value);
            }
            wl_pointer::Event::AxisSource {
                axis_source: WEnum::Value(source),
            } => {
                let source = match source {
                    wl_pointer::AxisSource::Finger => AxisSource::Finger,
                    wl_pointer::AxisSource::Continuous => AxisSource::Continuous,
                    wl_pointer::AxisSource::WheelTilt => AxisSource::WheelTilt,
                    _ => AxisSource::Wheel,
                };
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.source(source);
            }
            wl_pointer::Event::AxisStop {
                axis: WEnum::Value(axis),
                ..
            } => {
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.stop(from_outer(axis));
            }
            wl_pointer::Event::AxisDiscrete {
                axis: WEnum::Value(axis),
                discrete,
            } => {
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.v120(from_outer(axis), discrete.saturating_mul(120));
            }
            wl_pointer::Event::AxisValue120 {
                axis: WEnum::Value(axis),
                value120,
            } => {
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.v120(from_outer(axis), value120);
            }
            wl_pointer::Event::AxisRelativeDirection {
                axis: WEnum::Value(axis),
                direction: WEnum::Value(direction),
            } => {
                let direction = match direction {
                    wl_pointer::AxisRelativeDirection::Inverted => AxisRelativeDirection::Inverted,
                    _ => AxisRelativeDirection::Identical,
                };
                let frame = *outer.scrolled();
                *outer.scrolled() = frame.relative_direction(from_outer(axis), direction);
            }
            wl_pointer::Event::Frame => {
                if let Some(frame) = outer.scroll.take() {
                    outer.events.push(Event::Scroll(frame));
                }
            }
            _ => {}
        }
    }
}

impl Outer {
    fn pointer_at(&mut self, x: f64, y: f64) {
        if let Some(window) = self.under {
            let at = self.part(window, x, y);
            self.events.push(Event::Pointer { window, at });
        }
    }
}

fn from_outer(axis: wl_pointer::Axis) -> Axis {
    match axis {
        wl_pointer::Axis::HorizontalScroll => Axis::Horizontal,
        _ => Axis::Vertical,
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for Outer {
    fn event(
        outer: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                surface, id, x, y, ..
            } => {
                if let Some(window) = outer.window_of(&surface) {
                    outer.fingers.insert(id, window);
                    let at = outer.part(window, x, y);
                    outer.events.push(Event::FingerDown {
                        window,
                        finger: id.max(0) as u32,
                        at,
                    });
                }
            }
            wl_touch::Event::Motion { id, x, y, .. } => {
                if let Some(window) = outer.fingers.get(&id).copied() {
                    let at = outer.part(window, x, y);
                    outer.events.push(Event::FingerMove {
                        window,
                        finger: id.max(0) as u32,
                        at,
                    });
                }
            }
            wl_touch::Event::Up { id, .. } => {
                if outer.fingers.remove(&id).is_some() {
                    outer.events.push(Event::FingerUp(id.max(0) as u32));
                }
            }
            wl_touch::Event::Frame => outer.events.push(Event::FingerFrame),
            wl_touch::Event::Cancel => {
                outer.fingers.clear();
                outer.events.push(Event::FingerCancel);
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1, ()> for Outer {
    fn event(
        outer: &mut Self,
        _: &zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
        event: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_swipe_v1::Event as Swipe;
        let time = InputTime::now();
        let gesture = match event {
            Swipe::Begin { fingers, .. } => Gesture::SwipeBegin { fingers, time },
            Swipe::Update { dx, dy, .. } => Gesture::SwipeUpdate {
                delta: (dx, dy).into(),
                time,
            },
            Swipe::End { cancelled, .. } => Gesture::SwipeEnd {
                cancelled: cancelled != 0,
                time,
            },
            _ => return,
        };
        outer.events.push(Event::Gesture(gesture));
    }
}

impl Dispatch<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1, ()> for Outer {
    fn event(
        outer: &mut Self,
        _: &zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as Pinch;
        let time = InputTime::now();
        let gesture = match event {
            Pinch::Begin { fingers, .. } => Gesture::PinchBegin { fingers, time },
            Pinch::Update {
                dx,
                dy,
                scale,
                rotation,
                ..
            } => Gesture::PinchUpdate {
                delta: (dx, dy).into(),
                scale,
                rotation,
                time,
            },
            Pinch::End { cancelled, .. } => Gesture::PinchEnd {
                cancelled: cancelled != 0,
                time,
            },
            _ => return,
        };
        outer.events.push(Event::Gesture(gesture));
    }
}

impl Dispatch<zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, ()> for Outer {
    fn event(
        outer: &mut Self,
        _: &zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1,
        event: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_hold_v1::Event as Hold;
        let time = InputTime::now();
        let gesture = match event {
            Hold::Begin { fingers, .. } => Gesture::HoldBegin { fingers, time },
            Hold::End { cancelled, .. } => Gesture::HoldEnd {
                cancelled: cancelled != 0,
                time,
            },
            _ => return,
        };
        outer.events.push(Event::Gesture(gesture));
    }
}

impl Dispatch<zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, ()> for Outer {
    fn event(
        outer: &mut Self,
        feedback: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_linux_dmabuf_feedback_v1::Event as Told;
        let known = &mut outer.feedback;
        match event {
            Told::FormatTable { fd, size } => known.table = read_table(&fd, size as usize),
            Told::MainDevice { device } => {
                known.device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            Told::TrancheFormats { indices } => {
                let indices = indices.as_chunks::<2>().0.iter();
                for index in indices.map(|bytes| usize::from(u16::from_ne_bytes(*bytes))) {
                    if let Some(format) = known.table.get(index)
                        && !known.formats.contains(format)
                    {
                        known.formats.push(*format);
                    }
                }
            }
            Told::Done => {
                known.done = true;
                feedback.destroy();
            }
            _ => {}
        }
    }
}

/// 16 bytes for each format: its code, nothing, and its modifier.
fn read_table(file: &OwnedFd, size: usize) -> Vec<Format> {
    // More than any graphics card has.
    let mut bytes = vec![0; size.min(1 << 20)];
    let mut read = 0;
    while read < bytes.len() {
        match rustix::io::pread(file.as_fd(), &mut bytes[read..], read as u64) {
            Ok(0) | Err(_) => break,
            Ok(count) => read += count,
        }
    }
    bytes[..read]
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|entry| {
            let code = u32::from_ne_bytes(entry[..4].try_into().ok()?);
            let modifier = u64::from_ne_bytes(entry[8..].try_into().ok()?);
            Some(Format {
                code: Fourcc::try_from(code).ok()?,
                modifier: Modifier::from(modifier),
            })
        })
        .collect()
}

// These say nothing that matters here.
delegate_noop!(Outer: wl_compositor::WlCompositor);
delegate_noop!(Outer: ignore wl_shm::WlShm);
delegate_noop!(Outer: wl_shm_pool::WlShmPool);
delegate_noop!(Outer: wp_viewporter::WpViewporter);
delegate_noop!(Outer: wp_viewport::WpViewport);
delegate_noop!(Outer: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Outer: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(Outer: ignore zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1);
delegate_noop!(Outer: inhibit_manager::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Outer: ignore inhibitor::ZwpKeyboardShortcutsInhibitorV1);
delegate_noop!(Outer: zwp_pointer_gestures_v1::ZwpPointerGesturesV1);
delegate_noop!(Outer: ignore zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1);
delegate_noop!(Outer: ignore zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1);

impl Dispatch<wl_surface::WlSurface, Key> for Outer {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &Key,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
