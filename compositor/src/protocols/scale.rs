//! `wp_fractional_scale_v1`, `wp_viewporter` and `wp_single_pixel_buffer_v1`: pictures that aren't one buffer pixel per
//! logical pixel. The last two have no events and are handled by Smithay alone.

use smithay::{
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::{compositor::get_parent, fractional_scale::FractionalScaleHandler},
};

use crate::{displays::set_scale, state::State};

impl FractionalScaleHandler for State {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        // Told at once and not with the first frame, or every window would draw its first picture twice.
        let mut root = surface;
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        if let Some(output) = self.expected_display(&root) {
            set_scale(&root, &output);
        }
    }
}
