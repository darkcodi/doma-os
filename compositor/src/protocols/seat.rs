//! `wl_seat`: the pointer, the keyboard and touch, as apps see them. [`crate::seat`] decides what they get.
//!
//! These handlers run while Smithay holds the lock of the device in question. They must not ask the pointer or the keyboard
//! for anything.

use smithay::{
    input::{Seat, SeatHandler, SeatState, keyboard::LedState, pointer::CursorImageStatus},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::selection::{
        data_device::set_data_device_focus, primary_selection::set_primary_focus,
    },
};

use crate::state::State;

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        self.seat.state_mut()
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        // Only the app with the keyboard sees the clipboard.
        let client = focused.and_then(|surface| surface.client());
        // An app in a room is told by Doma itself, see [`super::paste`].
        let client = self.reader_changed(client);
        set_data_device_focus(&self.display_handle, seat, client.clone());
        set_primary_focus(&self.display_handle, seat, client);
    }

    fn cursor_image(&mut self, _: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_wanted(image);
    }

    fn led_state_changed(&mut self, _: &Seat<Self>, leds: LedState) {
        self.seat.leds = Some(leds);
    }
}
