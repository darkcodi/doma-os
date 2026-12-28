//! Covering the session, for the lock screen and the greeter.
//!
//! While the session is covered, [`State::items`] lists the surfaces of the cover and nothing else. Drawing, pictures, the
//! pointer, the keyboard and frame callbacks all go through that list, so there is no second place that could show or reach
//! something behind it. A display without a surface shows the plain backdrop. Windows are told that nobody sees them, so that
//! one that listens to a microphone stops.
//!
//! Who may cover and uncover is decided in [`crate::desktop`]. The compositor never uncovers by itself, also not when the
//! program that drew the cover is gone.
//!
//! [`State::items`]: crate::state::State::items

use smithay::{
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, SERIAL_COUNTER},
};

use crate::{notice::Notice, state::State};

/// The surfaces that lie over everything, one per display.
#[derive(Debug, Default)]
pub struct Cover {
    pub(crate) surfaces: Vec<(Output, WlSurface)>,
}

impl State {
    /// Hides everything at once. The next frame of every display shows only the cover.
    pub fn cover(&mut self) {
        if self.cover.is_some() {
            return;
        }
        self.cover = Some(Cover::default());
        self.windows.wm.set_covered(true);
        self.windows_changed();
        self.cancel_input();
        self.displays.forget_cover();
        self.layout_changed();
        self.redraw_all();
        self.tell(Notice::Covered(true));
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    /// Shows the session again.
    pub fn uncover(&mut self) {
        if self.cover.take().is_none() {
            return;
        }
        self.windows.wm.set_covered(false);
        self.windows_changed();
        self.layout_changed();
        self.redraw_all();
        self.tell(Notice::Covered(false));
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    pub fn is_covered(&self) -> bool {
        self.cover.is_some()
    }

    /// Puts a surface over one display, in place of the one that was there. Does nothing while the session isn't covered.
    pub fn set_cover_surface(&mut self, output: &Output, surface: WlSurface) {
        let Some(cover) = &mut self.cover else {
            return;
        };
        cover
            .surfaces
            .retain(|(other, old)| other != output && old.alive());
        cover.surfaces.push((output.clone(), surface));
        self.layout_changed();
        self.redraw(output);
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    /// Takes all surfaces of the cover away. The session stays covered.
    pub(crate) fn clear_cover(&mut self) {
        if let Some(cover) = &mut self.cover {
            cover.surfaces.clear();
            self.layout_changed();
            self.redraw_all();
        }
    }

    /// A surface of the cover has a new picture.
    pub(crate) fn cover_committed(&mut self, surface: &WlSurface) {
        let output = self.cover.as_ref().and_then(|cover| {
            let (output, _) = cover.surfaces.iter().find(|(_, other)| other == surface)?;
            Some(output.clone())
        });
        if let Some(output) = output {
            self.layout_changed();
            self.redraw(&output);
        }
    }

    /// Whether every display shows the cover already, and not only will with its next frame.
    pub fn is_cover_shown(&self) -> bool {
        self.is_covered() && self.displays.all_show_the_cover()
    }
}
