//! The clipboard, the selection that the middle button pastes, and drag and drop.
//!
//! The compositor only introduces two programs to each other. The data goes from one to the other and never through here.

use std::os::fd::{AsFd, OwnedFd};

use smithay::{
    input::{
        Seat,
        dnd::{DnDGrab, DndGrabHandler, DndTarget, GrabType, Source},
        pointer::Focus,
    },
    reexports::{
        wayland_protocols::ext::data_control::v1::server::ext_data_control_source_v1::ExtDataControlSourceV1,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Serial},
    wayland::{
        compositor::{SurfaceAttributes, with_states},
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler},
            ext_data_control::{DataControlHandler, DataControlState},
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
        },
    },
};

use super::drops::Guarded;
use crate::{state::State, thirdparty::proxy::Restored};

/// The original app still serves the bytes, including when another connection requested the copy.
#[derive(Debug, Clone)]
pub enum Provider {
    Restored(Restored),
    Helper(ExtDataControlSourceV1),
}

/// The picture that follows the pointer during a drag between apps.
#[derive(Debug, Clone)]
pub struct Dragged {
    pub surface: WlSurface,
    /// From the pointer to its corner.
    pub offset: Point<i32, Logical>,
}

impl SelectionHandler for State {
    type SelectionUserData = Provider;

    fn new_selection(
        &mut self,
        kind: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        // Only the app with the keyboard can do this, or a part of the desktop with data control.
        let types = source.map(|source| source.mime_types()).unwrap_or_default();
        let by = self.seat.keyboard().current_focus();
        let by = by.filter(|_| !self.protocols.with_control);
        self.note_copied(kind, types, by.and_then(|surface| surface.client()));
        if matches!(kind, SelectionTarget::Clipboard) {
            self.thirdparty.proxy.somebody_copied();
            self.protocols.helpers.cancel();
        }
    }

    fn send_selection(
        &mut self,
        _: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _: Seat<Self>,
        source: &Provider,
    ) {
        match source {
            Provider::Restored(source) => source.send(mime_type, fd),
            Provider::Helper(source) if self.protocols.helpers.current(source) => {
                source.send(mime_type, fd.as_fd())
            }
            Provider::Helper(_) => {}
        }
    }
}

impl DataDeviceHandler for State {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        self.protocols.with_control = false;
        &mut self.protocols.data_device
    }
}

impl DataControlHandler for State {
    fn data_control_state(&mut self) -> &mut DataControlState {
        self.protocols.with_control = true;
        &mut self.protocols.data_control
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        self.protocols.with_control = false;
        &mut self.protocols.primary_selection
    }
}

impl WaylandDndGrabHandler for State {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        self.seat.raise = None;
        // What an app in a room may read of it. An app can always read what it drags itself.
        let (source, drag) = Guarded::new(source);
        // Smithay has checked that the app holds the button or the finger this comes from.
        match kind {
            GrabType::Pointer => {
                let pointer = self.seat.pointer().clone();
                let Some(start) = pointer.grab_start_data() else {
                    return source.cancel();
                };
                let grab = DnDGrab::new_pointer(&self.display_handle, start, source, seat);
                pointer.set_grab(self, grab, serial, Focus::Keep);
                self.protocols.drag = Some(drag);
            }
            GrabType::Touch => {
                let touch = self.seat.touch().clone();
                let Some(start) = touch.grab_start_data() else {
                    return source.cancel();
                };
                let grab = DnDGrab::new_touch(&self.display_handle, start, source, seat);
                touch.set_grab(self, grab, serial);
                self.protocols.drag = Some(drag);
            }
        }
        self.dragged = icon.map(|surface| Dragged {
            surface,
            offset: Point::default(),
        });
        self.layout_changed();
        self.redraw_pointer();
    }
}

impl DndGrabHandler for State {
    fn dropped(
        &mut self,
        _: Option<DndTarget<'_, Self>>,
        _: bool,
        _: Seat<Self>,
        _: Point<f64, Logical>,
    ) {
        self.drag_ended();
    }

    fn cancelled(&mut self, _: Seat<Self>, _: Point<f64, Logical>) {
        self.drag_ended();
    }
}

impl State {
    fn drag_ended(&mut self) {
        self.protocols.drag = None;
        if self.dragged.take().is_some() {
            self.layout_changed();
            self.redraw_all();
        }
    }

    /// A new picture on the dragged surface can move it against the pointer.
    pub(super) fn dragged_committed(&mut self, surface: &WlSurface) {
        let Some(dragged) = &mut self.dragged else {
            return;
        };
        if dragged.surface != *surface {
            return;
        }
        let moved = with_states(surface, |states| {
            states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .buffer_delta
                .take()
        });
        dragged.offset += moved.unwrap_or_default();
        self.redraw_all();
    }
}
