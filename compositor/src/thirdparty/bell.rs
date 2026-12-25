//! `xdg_system_bell_v1`: an app wants to be heard, such as a terminal that has finished.
//!
//! The compositor makes no sound. It marks the window, unless somebody is using it already, and tells the parts of the desktop.

use smithay::{
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::{compositor::get_parent, xdg_system_bell::XdgSystemBellHandler},
};

use crate::{notice::Notice, state::State};

impl XdgSystemBellHandler for State {
    fn ring(&mut self, surface: Option<WlSurface>) {
        let window = surface.and_then(|surface| {
            let mut root = surface;
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            self.windows.of_surface(&root)
        });
        if let Some(window) = window {
            self.windows.wm.want_attention(window);
            self.windows_changed();
        }
        self.tell(Notice::Bell { window });
    }
}
