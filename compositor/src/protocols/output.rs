//! `wl_output` and `xdg-output`: which displays there are. [`crate::displays`] does the work.

use smithay::{
    output::Output, reexports::wayland_server::protocol::wl_output::WlOutput,
    wayland::output::OutputHandler,
};

use crate::state::State;

impl OutputHandler for State {
    fn output_bound(&mut self, _: Output, _: WlOutput) {
        // Its surfaces hear now that they are on it.
        self.layout_changed();
    }
}
