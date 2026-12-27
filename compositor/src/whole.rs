//! A display only goes from one whole picture to the next one.
//!
//! Somebody else had the display before: the screen for the passphrase, the greeter, or a session. Their last picture is still
//! there ([`crate::backend`], `drm/stay.rs`), so nothing here shows a half-finished desktop in place of it.
//!
//! | When | What stays | Until |
//! | --- | --- | --- |
//! | The session begins | The picture of the greeter | The wallpaper and the taskbar are there |
//! | The greeter begins | The screen for the passphrase, or the session before | Its dialog is there |
//! | The greeter ends | Its dialog | The next program shows something |
//! | The session ends | The desktop as it was ([`doma_desktop::ToCompositor::Stay`]) | The same |
//!
//! None of it lasts for ever: if a part of the desktop doesn't come, the display shows what there is after a few seconds. And a
//! covered session is always drawn, because its cover matters more than a calm picture.

use std::time::Duration;

use smithay::{
    desktop::layer_map_for_output,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    wayland::shell::wlr_layer::Layer,
};

use crate::{desktop::is_taskbar, state::State};

#[derive(Debug)]
pub(crate) struct Whole {
    /// How long to wait for the first whole picture.
    within: Duration,
    /// That time is over.
    waited: bool,
    /// The session ends, and nothing changes any more.
    ends: bool,
}

impl Whole {
    pub fn new(within: Duration) -> Self {
        Whole {
            within,
            waited: within.is_zero(),
            ends: false,
        }
    }
}

impl State {
    /// Called once the displays belong to this program.
    pub(crate) fn wait_for_whole_pictures(&mut self) {
        if self.whole.waited {
            return;
        }
        let over = Timer::from_duration(self.whole.within);
        let armed = self.loop_handle.insert_source(over, |_, _, state| {
            state.whole.waited = true;
            state.redraw_all();
            TimeoutAction::Drop
        });
        if let Err(error) = armed {
            tracing::warn!("Nobody waits for the whole desktop: {error}");
            self.whole.waited = true;
        }
    }

    /// Nothing that happens from now on shows, because the session ends.
    pub(crate) fn keep_pictures(&mut self) {
        self.whole.ends = true;
    }

    /// Whether a new picture may take the place of the one that is on this display. `own` says that this one is from here, too.
    pub(crate) fn may_replace(&self, output: &Output, own: bool) -> bool {
        if self.is_covered() {
            return true;
        }
        if self.whole.ends {
            return false;
        }
        if self.greeter {
            // Without its dialog there is only a blue display, which looks as if nothing goes on.
            return self.has_part(output, |layer, _| layer == Layer::Overlay)
                || (self.whole.waited && !own);
        }
        let has_taskbar = || {
            let mut outputs = self.displays.outputs();
            outputs.any(|output| self.has_part(output, |_, is_taskbar| is_taskbar))
        };
        own || self.whole.waited
            || (self.has_part(output, |layer, _| layer == Layer::Background) && has_taskbar())
    }

    /// Whether such a part of the desktop shows on a display.
    fn has_part(&self, output: &Output, like: impl Fn(Layer, bool) -> bool) -> bool {
        layer_map_for_output(output).layers().any(|layer| {
            like(layer.layer(), is_taskbar(layer)) && self.has_picture(layer.wl_surface())
        })
    }
}
