//! A part of the desktop for tests: the taskbar, Search, a lock screen. It is an [`App`] that came through the other door, and
//! draws everything in one color.

use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    path::Path,
};

use wayland_client::{Connection, Dispatch, QueueHandle, protocol::wl_surface::WlSurface};
use wayland_protocols::{
    ext::session_lock::v1::client::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
        ext_session_lock_v1::{self, ExtSessionLockV1},
    },
    xdg::shell::client::xdg_wm_base::XdgWmBase,
};
pub use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use super::app::{App, Notes, Place, Seen};

/// To a lock screen: nothing of the session is visible any more.
pub fn locked() -> Seen {
    Seen::Other("locked".into())
}

/// To a lock screen: it hasn't locked the session, or somebody else does so now.
pub fn lock_finished() -> Seen {
    Seen::Other("lock finished".into())
}

/// Where a layer goes.
#[derive(Clone, Copy)]
pub struct Spot {
    pub layer: Layer,
    pub sides: Anchor,
    pub size: (u32, u32),
    pub keys: KeyboardInteractivity,
    /// Windows leave this much room for it.
    pub keeps_free: i32,
    /// A display by its number, or the one the compositor chooses.
    pub display: Option<usize>,
}

impl Spot {
    /// In the middle of a display.
    pub fn new(layer: Layer, size: (u32, u32)) -> Spot {
        Spot {
            layer,
            sides: Anchor::empty(),
            size,
            keys: KeyboardInteractivity::None,
            keeps_free: 0,
            display: None,
        }
    }

    pub fn at(self, sides: Anchor) -> Spot {
        Spot { sides, ..self }
    }

    pub fn with_keys(self) -> Spot {
        Spot {
            keys: KeyboardInteractivity::OnDemand,
            ..self
        }
    }

    /// It gets every key, and nobody else does.
    pub fn with_all_keys(self) -> Spot {
        Spot {
            keys: KeyboardInteractivity::Exclusive,
            ..self
        }
    }

    pub fn on(self, display: usize) -> Spot {
        Spot {
            display: Some(display),
            ..self
        }
    }
}

pub struct Part {
    app: App,
    layers: HashMap<String, (WlSurface, ZwlrLayerSurfaceV1)>,
    covers: HashMap<String, (WlSurface, ExtSessionLockSurfaceV1)>,
    lock: Option<ExtSessionLockV1>,
}

impl Deref for Part {
    type Target = App;

    fn deref(&self) -> &App {
        &self.app
    }
}

impl DerefMut for Part {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

impl Part {
    pub fn connect(path: &Path) -> Part {
        Part {
            app: App::connect(path),
            layers: HashMap::new(),
            covers: HashMap::new(),
            lock: None,
        }
    }

    /// Asks for a place and waits for the size, without a picture yet.
    pub fn prepare_layer(&mut self, name: &str, spot: Spot) {
        let surface = self.app.bare_surface(name);
        let shell: ZwlrLayerShellV1 = self.app.bind();
        let display = spot.display.map(|index| self.app.output(index).clone());
        let handle = self.app.handle().clone();
        let layer = shell.get_layer_surface(
            &surface,
            display.as_ref(),
            spot.layer,
            name.into(),
            &handle,
            name.to_owned(),
        );
        layer.set_size(spot.size.0, spot.size.1);
        layer.set_anchor(spot.sides);
        layer.set_exclusive_zone(spot.keeps_free);
        layer.set_keyboard_interactivity(spot.keys);
        surface.commit();
        self.layers.insert(name.into(), (surface, layer));
        let name = name.to_owned();
        self.app.until("the layer has a size or is closed", |app| {
            app.last(|seen| match seen {
                Seen::Window { on, .. } | Seen::CloseWindow(on) if *on == name => Some(()),
                _ => None,
            })
            .is_some()
        });
    }

    /// Shows a layer.
    pub fn layer(&mut self, name: &str, spot: Spot, color: [u8; 4]) {
        self.prepare_layer(name, spot);
        self.fill(name, color);
    }

    fn root(&self, name: &str) -> &WlSurface {
        let layer = self.layers.get(name).map(|(surface, _)| surface);
        layer
            .or_else(|| self.covers.get(name).map(|(surface, _)| surface))
            .unwrap_or_else(|| panic!("nothing is called {name}"))
    }

    /// The size it was asked to have last.
    pub fn asked_size(&self, name: &str) -> (i32, i32) {
        self.app
            .last(|seen| match seen {
                Seen::Window { on, size, .. } if on == name => Some(*size),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name} has no size"))
    }

    /// Draws it in the size it was asked to have.
    pub fn fill(&mut self, name: &str, color: [u8; 4]) {
        let buffer = self.app.buffer(self.asked_size(name), color);
        let surface = self.root(name);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        self.app.roundtrip();
    }

    /// Takes its picture away. The place stays its own.
    pub fn hide(&mut self, name: &str) {
        let surface = self.root(name);
        surface.attach(None, 0, 0);
        surface.commit();
        self.app.roundtrip();
    }

    /// Asks for its place again, after [`Part::hide`].
    pub fn ask_again(&mut self, name: &str, spot: Spot) {
        let (surface, layer) = &self.layers[name];
        layer.set_size(spot.size.0, spot.size.1);
        layer.set_anchor(spot.sides);
        layer.set_keyboard_interactivity(spot.keys);
        surface.commit();
        self.app.roundtrip();
    }

    pub fn close_layer(&mut self, name: &str) {
        if let Some((surface, layer)) = self.layers.remove(name) {
            layer.destroy();
            surface.destroy();
        }
        self.app.roundtrip();
    }

    /// Opens a menu of a layer, which holds the keyboard and the pointer until it closes.
    pub fn menu(&mut self, name: &str, layer: &str, place: Place, serial: u32, color: [u8; 4]) {
        let surface = self.app.bare_surface(name);
        let shell: XdgWmBase = self.app.bind();
        let handle = self.app.handle().clone();
        let xdg = shell.get_xdg_surface(&surface, &handle, name.to_owned());
        let positioner = self.app.positioner(place);
        let popup = xdg.get_popup(None, &positioner, &handle, name.to_owned());
        self.layers[layer].1.get_popup(&popup);
        popup.grab(self.app.seat(), serial);
        surface.commit();
        let wanted = name.to_owned();
        let is_there = |seen: &Seen| match seen {
            Seen::Popup { on, size, .. } if *on == wanted => Some(*size),
            _ => None,
        };
        self.app
            .until("the menu has a place", |app| app.last(is_there).is_some());
        let size = self.app.last(is_there).unwrap_or(place.size);
        let buffer = self.app.buffer(size, color);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        self.app.keep_popup(name, surface, xdg, popup);
        self.app.roundtrip();
    }

    /// Asks to lock the session, and doesn't wait for the answer.
    pub fn lock(&mut self) {
        let manager: ExtSessionLockManagerV1 = self.app.bind();
        let handle = self.app.handle().clone();
        self.lock = Some(manager.lock(&handle, ()));
        self.app.flush();
    }

    /// Lies over a display once it is locked.
    pub fn cover(&mut self, name: &str, display: usize, color: [u8; 4]) {
        let surface = self.app.bare_surface(name);
        let handle = self.app.handle().clone();
        let lock = self.lock.as_ref().expect("it has asked to lock");
        let display = self.app.output(display).clone();
        let cover = lock.get_lock_surface(&surface, &display, &handle, name.to_owned());
        self.covers.insert(name.into(), (surface, cover));
        let wanted = name.to_owned();
        self.app.until("the cover has a size", |app| {
            app.last(|seen| match seen {
                Seen::Window { on, .. } if *on == wanted => Some(()),
                _ => None,
            })
            .is_some()
        });
        self.fill(name, color);
    }

    /// Locks and covers every display.
    pub fn lock_and_cover(&mut self, displays: usize, color: [u8; 4]) {
        self.lock();
        for display in 0..displays {
            self.cover(&format!("cover {display}"), display, color);
        }
        self.app
            .until("the session is locked", |app| app.saw(&locked()));
    }

    /// The owner has signed in.
    pub fn unlock(&mut self) {
        let lock = self.lock.take().expect("it has locked");
        lock.unlock_and_destroy();
        for (_, (surface, cover)) in self.covers.drain() {
            cover.destroy();
            surface.destroy();
        }
        self.app.roundtrip();
    }

    /// After a no.
    pub fn give_up(&mut self) {
        self.lock.take().expect("it has asked to lock").destroy();
        self.app.roundtrip();
    }

    /// Changes its mind before it hears that the session is locked. Both arrive together, because afterwards it couldn't.
    pub fn lock_and_give_up(&mut self) {
        let manager: ExtSessionLockManagerV1 = self.app.bind();
        let handle = self.app.handle().clone();
        manager.lock(&handle, ()).destroy();
        self.app.roundtrip();
    }
}

macro_rules! ignores {
    ($($interface:ty),*) => {$(
        impl Dispatch<$interface, ()> for Notes {
            fn event(
                _: &mut Self,
                _: &$interface,
                _: <$interface as wayland_client::Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
ignores!(ZwlrLayerShellV1, ExtSessionLockManagerV1);

impl Dispatch<ZwlrLayerSurfaceV1, String> for Notes {
    fn event(
        notes: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        name: &String,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                notes.seen.push(Seen::Window {
                    on: name.clone(),
                    size: (width as i32, height as i32),
                    states: Vec::new(),
                });
            }
            zwlr_layer_surface_v1::Event::Closed => {
                notes.seen.push(Seen::CloseWindow(name.clone()));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockV1, ()> for Notes {
    fn event(
        notes: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => notes.seen.push(locked()),
            ext_session_lock_v1::Event::Finished => notes.seen.push(lock_finished()),
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, String> for Notes {
    fn event(
        notes: &mut Self,
        cover: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        name: &String,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            cover.ack_configure(serial);
            notes.seen.push(Seen::Window {
                on: name.clone(),
                size: (width as i32, height as i32),
                states: Vec::new(),
            });
        }
    }
}
