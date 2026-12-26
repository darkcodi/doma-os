//! Going through the windows with `Alt+Tab`. A box shows them for as long as `Alt` is held, and the window that is chosen then
//! comes to the front. `Super+Tab` does the same.

use smithay::utils::SERIAL_COUNTER;

use crate::{
    frame::switch::{Entry, SwitchBox},
    state::State,
    wm::{Rect, WindowId},
};

/// The windows in the order they had when it began.
#[derive(Debug)]
pub(crate) struct Switch {
    windows: Vec<WindowId>,
    at: usize,
    /// `None` if nobody draws one.
    pub shown: Option<SwitchBox>,
}

impl State {
    /// Chooses the window used before this one, then the one before that, or goes `back`.
    pub(super) fn switch_window(&mut self, back: bool) {
        let begins = self.seat.switch.is_none();
        let mut switch = self.seat.switch.take().unwrap_or_else(|| Switch {
            windows: self.windows.wm.by_use(),
            // Without an active window, the first press goes to the one used last.
            at: match self.windows.wm.active() {
                Some(_) => 0,
                None => usize::MAX,
            },
            shown: None,
        });
        let count = switch.windows.len();
        if count == 0 {
            return;
        }
        switch.at = match (switch.at, back) {
            (usize::MAX, false) => 0,
            (usize::MAX, true) => count - 1,
            (at, false) => (at + 1) % count,
            (at, true) => (at + count - 1) % count,
        };
        self.seat.switch = Some(switch);
        self.show_switch();
        if begins {
            // An app that saw `Alt` go down and come up again would open its menu.
            self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        }
    }

    /// Draws the box as it has to be now.
    fn show_switch(&mut self) {
        let Some(switch) = &self.seat.switch else {
            return;
        };
        let entry = |id: &WindowId| {
            let dress = self.dress(*id)?;
            Some(Entry {
                window: *id,
                app: dress.app,
                title: dress.title,
                icon: dress.icon,
            })
        };
        let entries = switch.windows.iter().filter_map(entry).collect();
        let before = switch.shown.as_ref().map(SwitchBox::area);
        let mut shown = self.decor.switch_box(entries, switch.at);
        if let Some(shown) = &mut shown {
            let near = self.displays.near(self.seat.pointer_location());
            let display = near.map(crate::displays::geometry).unwrap_or_default();
            shown.place(Rect::new(
                display.loc.x,
                display.loc.y,
                display.size.w,
                display.size.h,
            ));
        }
        let now = shown.as_ref().map(SwitchBox::area);
        if let Some(switch) = &mut self.seat.switch {
            switch.shown = shown;
        }
        for area in [before, now].into_iter().flatten() {
            self.redraw_area(crate::windows::from_rect(area));
        }
    }

    /// `Alt` is up: the chosen window comes to the front.
    pub(super) fn end_window_switch(&mut self) {
        let chosen = self
            .seat
            .switch
            .as_ref()
            .and_then(|switch| switch.windows.get(switch.at).copied());
        self.cancel_window_switch();
        if let Some(window) = chosen {
            self.focused_layer = None;
            self.activate_window(window);
        }
    }

    /// Closes the box, and all stays as it was. Returns whether there was one.
    pub(super) fn cancel_window_switch(&mut self) -> bool {
        let Some(switch) = self.seat.switch.take() else {
            return false;
        };
        if let Some(shown) = switch.shown {
            self.redraw_area(crate::windows::from_rect(shown.area()));
        }
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        true
    }

    /// This window is gone, and its icon in the box with it.
    pub(crate) fn forget_switched_window(&mut self, window: WindowId) {
        let Some(switch) = &mut self.seat.switch else {
            return;
        };
        let Some(gone) = switch.windows.iter().position(|id| *id == window) else {
            return;
        };
        switch.windows.remove(gone);
        if switch.windows.is_empty() {
            self.cancel_window_switch();
            return;
        }
        if gone < switch.at || switch.at == switch.windows.len() {
            switch.at -= 1;
        }
        self.show_switch();
    }
}
