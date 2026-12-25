//! `wp_cursor_shape_v1`, and what an app puts on its own cursor surface.
//!
//! Names go to the theme in [`crate::cursor`]. Requests from an app that doesn't have the pointer never get here.

use smithay::{
    backend::input::TabletToolDescriptor,
    input::{
        pointer::{CursorImageStatus, CursorImageSurfaceData},
        tablet::TabletSeatHandler,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::compositor::{SurfaceAttributes, with_states},
};

use crate::state::State;

impl State {
    /// The app under the pointer wants another picture. Smithay can be holding the pointer here, and asking where it is would
    /// wait forever. So it is drawn at the end of the turn.
    pub(super) fn cursor_wanted(&mut self, image: CursorImageStatus) {
        if self.cursor.wanted != image {
            self.cursor.wanted = image;
            self.cursor.changed = true;
        }
    }

    /// A new picture on a cursor surface can move the spot it points with.
    pub(super) fn cursor_committed(&mut self, surface: &WlSurface) {
        if !matches!(&self.cursor.wanted, CursorImageStatus::Surface(current) if current == surface)
        {
            return;
        }
        with_states(surface, |states| {
            let moved = states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .buffer_delta
                .take();
            if let Some(moved) = moved
                && let Some(data) = states.data_map.get::<CursorImageSurfaceData>()
                && let Ok(mut attributes) = data.lock()
            {
                attributes.hotspot -= moved;
            }
        });
        self.redraw_pointer();
    }
}

impl TabletSeatHandler for State {
    type ToolFocus = WlSurface;

    fn tablet_tool_image(&mut self, _: &TabletToolDescriptor, image: CursorImageStatus) {
        self.cursor_wanted(image);
    }
}
