//! `xdg_wm_dialog_v1`: an app says that a window is a dialog, and whether the window it belongs to has to wait for it.
//!
//! Smithay has this protocol, too. But there, a window and its dialog object hold on to each other, and only an app that takes
//! the object back ends that. GTK doesn't when it exits: every dialog would stay in memory, with its icons and their files.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use smithay::{
    reexports::{
        wayland_protocols::xdg::dialog::v1::server::{
            xdg_dialog_v1::{self, XdgDialogV1},
            xdg_wm_dialog_v1::{self, XdgWmDialogV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, Weak, protocol::wl_surface::WlSurface,
        },
    },
    wayland::{Dispatch2, GlobalDispatch2, compositor::with_states},
};

use crate::state::State;

pub(super) fn announce(display: &DisplayHandle) {
    display.create_global::<State, XdgWmDialogV1, _>(1, Dialogs);
}

/// Belongs to the global and to its objects.
#[derive(Debug)]
struct Dialogs;

/// The window that a dialog object is about.
#[derive(Debug)]
struct Dialog(Option<Weak<WlSurface>>);

/// This window has a dialog object. Goes with its surface.
#[derive(Debug, Default)]
struct IsDialog(AtomicBool);

fn set_dialog(surface: &WlSurface, is: bool) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .insert_if_missing_threadsafe(IsDialog::default);
        let known = states.data_map.get::<IsDialog>();
        known.is_some_and(|known| known.0.swap(is, Relaxed))
    })
}

impl GlobalDispatch2<XdgWmDialogV1, State> for Dialogs {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        new: New<XdgWmDialogV1>,
        data: &mut DataInit<'_, State>,
    ) {
        data.init(new, Dialogs);
    }
}

impl Dispatch2<XdgWmDialogV1, State> for Dialogs {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        manager: &XdgWmDialogV1,
        request: xdg_wm_dialog_v1::Request,
        _: &DisplayHandle,
        data: &mut DataInit<'_, State>,
    ) {
        if let xdg_wm_dialog_v1::Request::GetXdgDialog { id, toplevel } = request {
            let toplevel = state.protocols.xdg_shell.get_toplevel(&toplevel);
            let surface = toplevel.map(|toplevel| toplevel.wl_surface().clone());
            data.init(id, Dialog(surface.as_ref().map(Resource::downgrade)));
            if surface.is_some_and(|surface| set_dialog(&surface, true)) {
                manager.post_error(
                    xdg_wm_dialog_v1::Error::AlreadyUsed,
                    "this toplevel has an xdg_dialog_v1 already",
                );
            }
        }
    }
}

impl Dispatch2<XdgDialogV1, State> for Dialog {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &XdgDialogV1,
        request: xdg_dialog_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        let Some(surface) = self.0.as_ref().and_then(|surface| surface.upgrade().ok()) else {
            return;
        };
        match request {
            xdg_dialog_v1::Request::SetModal => state.app_sets_modal(&surface, true),
            xdg_dialog_v1::Request::UnsetModal => state.app_sets_modal(&surface, false),
            xdg_dialog_v1::Request::Destroy => {
                set_dialog(&surface, false);
                state.app_sets_modal(&surface, false);
            }
            _ => {}
        }
    }
}
