//! `xdg_popup`: menus, lists and tooltips. Placed by a positioner, and closed by a click elsewhere if they hold a grab.

use smithay::{
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab, PopupUngrabStrategy,
        find_popup_root_surface, get_popup_toplevel_coords, layer_map_for_output,
    },
    input::pointer::Focus,
    output::Output,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::shell::xdg::{PopupSurface, PositionerState},
};

use smithay::wayland::shell::wlr_layer::Layer;

use crate::{desktop::is_taskbar, scene::Item, state::State};

impl State {
    pub(super) fn open_popup(&mut self, popup: PopupSurface) {
        self.place_popup(&popup);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(popup)) {
            tracing::debug!("A popup was gone before it could open: {error}");
        }
    }

    pub(super) fn reposition_popup(
        &mut self,
        popup: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        popup.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.place_popup(&popup);
        popup.send_repositioned(token);
    }

    /// Finds the place its positioner asks for, moved as far as it allows so that all of it is on one display. Returns that one.
    pub(crate) fn place_popup(&self, popup: &PopupSurface) -> Option<Output> {
        let kind = PopupKind::Xdg(popup.clone());
        let root = find_popup_root_surface(&kind).ok()?;
        let (origin, below_the_taskbar) = self.popup_origin(&root)?;
        let parent = origin + get_popup_toplevel_coords(&kind);
        popup.with_pending_state(|state| {
            // The display with the menu entry or button it belongs to. That needn't be the one with most of the window.
            let anchor = parent + state.positioner.get_anchor_point();
            let output = self.displays.near(anchor.to_f64())?;
            let mut area = crate::displays::geometry(output);
            if below_the_taskbar {
                // Its last entries would lie behind it.
                let free = layer_map_for_output(output).non_exclusive_zone();
                area = Rectangle::new(area.loc + free.loc, free.size);
            }
            area.loc -= parent;
            state.geometry = state.positioner.get_unconstrained_geometry(area);
            Some(output.clone())
        })
    }

    /// Where the popups of this surface count from, and whether the taskbar lies over them.
    fn popup_origin(&self, root: &WlSurface) -> Option<(Point<i32, Logical>, bool)> {
        self.items().iter().find_map(|item| {
            let (surface, _) = item.root()?;
            (surface == *root).then(|| match item {
                Item::Window(shown) => (shown.content.loc, shown.fullscreen.is_none()),
                Item::Layer { area, .. } => (area.loc, false),
                Item::Cover { output, .. } => (output.current_location(), false),
                Item::Dragged { at, .. } => (*at, false),
            })
        })
    }

    /// Popups that asked for it stay on the display while their window moves. Part of [`State::settle`].
    pub(crate) fn follow_with_popups(&self) {
        for item in self.items() {
            for (popup, _) in item.popups() {
                let popup = match popup {
                    PopupKind::Xdg(popup) => popup,
                    PopupKind::InputMethod(popup) => {
                        self.place_input_method_popup(&popup);
                        continue;
                    }
                };
                let reactive = popup.with_pending_state(|state| state.positioner.reactive);
                if !reactive || !popup.is_initial_configure_sent() {
                    continue;
                }
                self.place_popup(&popup);
                if popup.has_pending_changes()
                    && let Err(error) = popup.send_pending_configure()
                {
                    tracing::debug!("A popup can't follow its window: {error}");
                }
            }
        }
    }

    /// Something new on a popup, or its first commit. Returns whether it was one.
    pub(super) fn popup_committed(&mut self, surface: &WlSurface) -> bool {
        let Some(popup) = self.popups.find_popup(surface) else {
            return false;
        };
        if let PopupKind::Xdg(popup) = &popup
            && !popup.is_initial_configure_sent()
        {
            // Once more, because a popup of a layer has no parent before this.
            let placed = self.place_popup(popup);
            let root = || find_popup_root_surface(&PopupKind::Xdg(popup.clone())).ok();
            // The app hears the scale before the place, or a menu would count that at another scale and draw its first picture
            // twice. The active window can be on another display than the taskbar.
            if let Some(output) = placed.or_else(|| self.expected_display(&root()?)) {
                crate::displays::set_scale(popup.wl_surface(), &output);
            }
            if let Err(error) = popup.send_configure() {
                tracing::debug!("A popup couldn't be configured: {error}");
            }
            return true;
        }
        self.layout_changed();
        self.redraw_all();
        true
    }

    pub(super) fn popup_closed(&mut self) {
        self.layout_changed();
        self.redraw_all();
    }

    /// The popup wants all clicks and keys until it closes, as a menu does.
    pub(super) fn grab_popup(&mut self, popup: PopupSurface, serial: Serial) {
        let kind = PopupKind::Xdg(popup.clone());
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        if !self.may_grab(&root) {
            tracing::debug!("A program in the background tried to open a menu.");
            let _ = PopupManager::dismiss_popup(&root, &kind);
            return;
        }
        let seat = self.seat.handle().clone();
        // Smithay sends the error that belongs to it, or closes the popup.
        let Ok(mut grab) = self.popups.grab_popup(root, kind, &seat, serial) else {
            return;
        };
        let keyboard = self.seat.keyboard().clone();
        let pointer = self.seat.pointer().clone();
        let previous = grab.previous_serial().unwrap_or(serial);
        let taken = (keyboard.is_grabbed()
            && !(keyboard.has_grab(serial) || keyboard.has_grab(previous)))
            || (pointer.is_grabbed() && !(pointer.has_grab(serial) || pointer.has_grab(previous)));
        if taken {
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }
        // The pointer lets go of the menu before, and that would end the hold on the keyboard, too: usually both menus come with
        // the number of the same click. So the keyboard is free while that happens.
        if keyboard.is_grabbed() {
            keyboard.unset_grab(self);
        }
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        keyboard.set_focus(self, grab.current_grab(), serial);
        keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        self.popup_grab = Some(grab);
        self.menu_is_ready();
    }

    /// Only a program that is being used may take the keyboard and the pointer, and nobody while the owner is asked what an app may do.
    fn may_grab(&self, root: &WlSurface) -> bool {
        if self.is_asking() {
            return false;
        }
        [
            self.seat.keyboard().current_focus(),
            self.seat.pointer().current_focus(),
            self.seat.touched.clone(),
        ]
        .into_iter()
        .flatten()
        .any(|surface| surface.id().same_client_as(&root.id()))
    }

    /// Closes the menu that is open, with everything it opened.
    pub fn dismiss_popups(&mut self) {
        if let Some(grab) = &mut self.popup_grab {
            grab.ungrab(PopupUngrabStrategy::All);
            self.end_popup_grab();
        }
    }

    /// Gives pointer and keyboard back once a menu is closed. Part of [`State::settle`].
    pub(crate) fn end_popup_grab(&mut self) {
        let Some(grab) = &self.popup_grab else {
            return;
        };
        if !grab.has_ended() {
            // One that hung on another menu gives the keyboard back to it at once. An app that hears that the keyboard is gone,
            // and nothing about where it is now, closes that one as well.
            let (menu, keyboard) = (grab.current_grab(), self.seat.keyboard().clone());
            if menu.is_some() && keyboard.current_focus() != menu {
                keyboard.set_focus(self, menu, SERIAL_COUNTER.next_serial());
            }
            return;
        }
        self.popup_grab = None;
        let serial = SERIAL_COUNTER.next_serial();
        let pointer = self.seat.pointer().clone();
        if pointer.with_grab(|_, grab| grab.is::<PopupPointerGrab<State>>()) == Some(true) {
            pointer.unset_grab(self, serial, self.now());
        }
        let keyboard = self.seat.keyboard().clone();
        if keyboard.with_grab(|_, grab| grab.is::<PopupKeyboardGrab<State>>()) == Some(true) {
            keyboard.unset_grab(self);
        }
        // A click on the taskbar gave it the keyboard for its menu. The next key is for the window again.
        if let Some(bar) = self.focused_layer.clone()
            && self
                .layer_of(&bar)
                .is_some_and(|(_, bar)| bar.layer() == Layer::Top || is_taskbar(&bar))
        {
            self.focused_layer = None;
        }
        self.layout_changed();
        self.update_keyboard_focus(serial);
    }
}
