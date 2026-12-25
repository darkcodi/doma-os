//! `xdg_wm_base`: windows. What an app asks for goes to [`crate::windows`], popups to `xdg_popup.rs`.

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::{
            ResizeEdge, WmCapabilities, XdgToplevel,
        },
        wayland_server::{
            DisplayHandle,
            protocol::{wl_output::WlOutput, wl_seat::WlSeat},
        },
    },
    utils::{Logical, Point, Serial},
    wayland::{
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            dialog::{ToplevelDialogHint, XdgDialogHandler},
        },
        xdg_toplevel_tag::XdgToplevelTagHandler,
    },
};

use crate::{notice::Notice, state::State, wm::Edges};

pub(super) fn announce(display: &DisplayHandle) -> XdgShellState {
    XdgShellState::new_with_capabilities::<State>(
        display,
        [
            WmCapabilities::Maximize,
            WmCapabilities::Minimize,
            WmCapabilities::Fullscreen,
            WmCapabilities::WindowMenu,
        ],
    )
}

fn edges(edge: ResizeEdge) -> Edges {
    use ResizeEdge as E;
    Edges {
        left: matches!(edge, E::Left | E::TopLeft | E::BottomLeft),
        right: matches!(edge, E::Right | E::TopRight | E::BottomRight),
        top: matches!(edge, E::Top | E::TopLeft | E::TopRight),
        bottom: matches!(edge, E::Bottom | E::BottomLeft | E::BottomRight),
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.xdg_shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.window_created(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.window_destroyed(&surface);
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.app_renames(&surface);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.app_renames(&surface);
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        self.app_sets_parent(&surface);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.app_zooms(&surface, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.app_zooms(&surface, false);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        let output = output.as_ref().and_then(Output::from_resource);
        self.app_fills(&surface, true, output);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.app_fills(&surface, false, None);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        self.app_minimizes(&surface);
    }

    fn move_request(&mut self, surface: ToplevelSurface, _: WlSeat, serial: Serial) {
        if let Some(window) = self.windows.of_surface(surface.wl_surface()) {
            self.drag_for_app(window, None, serial);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _: WlSeat,
        serial: Serial,
        edge: ResizeEdge,
    ) {
        if let Some(window) = self.windows.of_surface(surface.wl_surface()) {
            self.drag_for_app(window, Some(edges(edge)), serial);
        }
    }

    fn show_window_menu(
        &mut self,
        surface: ToplevelSurface,
        _: WlSeat,
        _: Serial,
        location: Point<i32, Logical>,
    ) {
        if let Some(window) = self.windows.of_surface(surface.wl_surface())
            && let Some(content) = self.window_content(window)
        {
            let at = content.loc + location;
            self.tell(Notice::WindowMenu {
                window,
                at: (at.x, at.y),
            });
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _: PositionerState) {
        self.open_popup(surface);
    }

    fn grab(&mut self, surface: PopupSurface, _: WlSeat, serial: Serial) {
        self.grab_popup(surface, serial);
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        self.reposition_popup(surface, positioner, token);
    }

    fn popup_destroyed(&mut self, _: PopupSurface) {
        self.popup_closed();
    }
}

impl XdgDialogHandler for State {
    fn dialog_hint_changed(&mut self, toplevel: ToplevelSurface, hint: ToplevelDialogHint) {
        self.app_sets_modal(toplevel.wl_surface(), hint == ToplevelDialogHint::Modal);
    }
}

/// What a window shows, such as the path of a folder. App and tag together find its place again.
impl XdgToplevelTagHandler for State {
    fn set_tag(&mut self, toplevel: XdgToplevel, tag: String) {
        if let Some(surface) = self
            .protocols
            .xdg_shell
            .get_toplevel(&toplevel)
            .map(|toplevel| toplevel.wl_surface().clone())
        {
            self.app_sets_key(&surface, tag);
        }
    }
}
