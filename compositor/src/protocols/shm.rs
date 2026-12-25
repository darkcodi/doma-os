//! `wl_shm`: pictures in memory that an app shares with the compositor.

use smithay::{
    reexports::wayland_server::{
        DisplayHandle,
        protocol::{wl_buffer::WlBuffer, wl_shm::Format},
    },
    wayland::{
        buffer::BufferHandler,
        shm::{ShmHandler, ShmState},
    },
};

use crate::state::State;

pub(super) fn announce(display: &DisplayHandle) -> ShmState {
    // Besides the two that are always there. Doma's own apps draw in this order of colors.
    ShmState::new::<State>(display, [Format::Abgr8888, Format::Xbgr8888])
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _: &WlBuffer) {}
}
