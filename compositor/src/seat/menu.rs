//! The menu of a window, and moving and resizing with the keyboard, which it leads to.
//!
//! The menu belongs to the compositor, so that it also opens for an app that hangs. While it is open, it has the pointer and
//! every key. A click beside it closes it and goes on to what is there.

use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point},
};

use super::{Input, drags::Holder};
use crate::{
    frame::menu::{Choice, Offers},
    state::State,
    wm::{self, Edges, Rect, WindowId},
};

/// How far an arrow key moves a window or its edge.
const STEP: f64 = 10.0;

impl State {
    /// Opens the menu of a window at this spot, also if the window is minimized. It leads to the properties of the app, if somebody is
    /// there who opens them. A dialog has none, because its window does.
    pub fn open_window_menu(&mut self, window: WindowId, at: Point<f64, Logical>) {
        let info = self.windows.wm.info(window);
        let is_first = info.is_some_and(|info| info.parent.is_none());
        let offers = Offers {
            properties: is_first && self.has_taskbar(),
            ..Offers::default()
        };
        self.window_menu_at(window, at, offers);
    }

    /// The same with what a button in the taskbar offers.
    pub fn window_menu_at(&mut self, window: WindowId, at: Point<f64, Logical>, offers: Offers) {
        self.close_window_menu();
        if self.is_covered() {
            return;
        }
        let Some(info) = self.windows.wm.info(window) else {
            return;
        };
        let Some(dress) = self.dress(window) else {
            return;
        };
        let Some(mut menu) = self.decor.menu(&dress, info.minimized, offers) else {
            return;
        };
        self.dismiss_popups();
        let spot = self.displays.confine(at);
        let display = self
            .displays
            .near(spot)
            .map(crate::displays::geometry)
            .unwrap_or_default();
        let display = Rect::new(display.loc.x, display.loc.y, display.size.w, display.size.h);
        menu.place(wm::Point::floor(at.x, at.y), display);
        self.seat.menu = Some(menu);
        self.redraw_menu();
        self.layout_changed();
        // Whoever is under the pointer doesn't have it any more.
        let (at, time) = (self.seat.pointer_location(), self.now());
        self.move_pointer(at, time);
    }

    /// Closes the menu of a window. Nothing is chosen.
    pub fn close_window_menu(&mut self) {
        if self.seat.menu.is_some() {
            self.redraw_menu();
            self.seat.menu = None;
            self.seat.menu_finger = None;
            self.layout_changed();
        }
    }

    /// This window is gone, and its menu with it.
    pub(crate) fn forget_window_menu(&mut self, window: WindowId) {
        if self
            .seat
            .menu
            .as_ref()
            .is_some_and(|menu| menu.window == window)
        {
            self.close_window_menu();
        }
    }

    fn redraw_menu(&mut self) {
        if let Some(menu) = &self.seat.menu {
            self.redraw_area(crate::windows::from_rect(menu.area()));
        }
    }

    /// Takes what is for the menu or for a window that is held without a button. The rest goes on as always.
    pub(super) fn beside_apps(&mut self, input: Input) -> Option<Input> {
        if self.seat.menu.is_none() && !self.is_loose() {
            return Some(input);
        }
        match input {
            Input::Button {
                button,
                pressed: true,
                ..
            } => {
                let at = self.seat.pointer_location();
                if self.is_loose() {
                    self.end_loose();
                } else if !self.is_on_menu(at) {
                    self.close_window_menu();
                    // What is under the pointer has to know before it is clicked.
                    let time = self.now();
                    self.move_pointer(at, time);
                    return Some(input);
                }
                self.seat.hover.swallowed.push(button);
                None
            }
            Input::Button {
                button,
                pressed: false,
                time,
            } => {
                self.button(button, false, time);
                self.choose_at(self.seat.pointer_location());
                None
            }
            Input::FingerDown { finger, at, .. } => {
                self.end_loose();
                if !self.is_on_menu(at) {
                    self.close_window_menu();
                    return Some(input);
                }
                self.seat.menu_finger = Some(finger);
                self.hover_menu(at);
                None
            }
            Input::FingerMove { finger, at, .. } if self.seat.menu_finger == Some(finger) => {
                self.seat.finger = at;
                self.hover_menu(at);
                None
            }
            Input::FingerUp { finger, .. } if self.seat.menu_finger == Some(finger) => {
                self.seat.menu_finger = None;
                if let Some(hot) = self.seat.menu.as_ref().and_then(|menu| menu.hot) {
                    self.choose(hot);
                }
                None
            }
            Input::Scroll(_) => None,
            _ => Some(input),
        }
    }

    fn is_on_menu(&self, at: Point<f64, Logical>) -> bool {
        let at = wm::Point::floor(at.x, at.y);
        let menu = self.seat.menu.as_ref();
        menu.is_some_and(|menu| menu.area().contains(at))
    }

    /// The line under the pointer lights up.
    pub(super) fn hover_menu(&mut self, at: Point<f64, Logical>) {
        let at = wm::Point::floor(at.x, at.y);
        if let Some(menu) = &self.seat.menu {
            self.light(menu.line_at(at));
        }
    }

    fn light(&mut self, line: Option<usize>) {
        if let Some(menu) = &mut self.seat.menu
            && menu.hot != line
        {
            menu.hot = line;
            self.redraw_menu();
        }
    }

    fn choose_at(&mut self, at: Point<f64, Logical>) {
        let at = wm::Point::floor(at.x, at.y);
        let line = self.seat.menu.as_ref().and_then(|menu| menu.line_at(at));
        if let Some(line) = line {
            self.choose(line);
        }
    }

    fn choose(&mut self, line: usize) {
        let Some(menu) = &self.seat.menu else { return };
        let (window, choice) = (menu.window, menu.choice(line));
        self.close_window_menu();
        self.focused_layer = None;
        match choice {
            Some(Choice::Restore) => {
                self.restore_window(window);
                self.activate_window(window);
            }
            Some(Choice::Move) => self.start_loose(window, None),
            Some(Choice::Size) => {
                let corner = Edges {
                    right: true,
                    bottom: true,
                    ..Edges::default()
                };
                self.start_loose(window, Some(corner));
            }
            Some(Choice::Go) => {
                self.activate_window(window);
                self.send_window_on(window);
            }
            Some(Choice::Minimize) => self.minimize_window(window),
            Some(Choice::Maximize) => self.maximize_window(window),
            Some(Choice::Close) => self.close_window(window),
            Some(Choice::Pin(pinned)) => self.tell_pin_app(window, pinned),
            Some(Choice::Explorer) => self.tell_app_properties(window, true),
            Some(Choice::Properties) => self.tell_app_properties(window, false),
            None => {}
        }
    }

    /// Whether keys go to a menu or a window that is held, and not to an app.
    pub(super) fn has_every_key(&self) -> bool {
        self.seat.menu.is_some() || self.is_loose()
    }

    /// A key for the menu, or for a window that is held without a button.
    pub(super) fn menu_key(&mut self, key: Keysym) {
        if self.seat.switch.is_some() {
            match key {
                Keysym::Right | Keysym::Down | Keysym::Tab => self.switch_window(false),
                Keysym::Left | Keysym::Up | Keysym::ISO_Left_Tab => self.switch_window(true),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => self.end_window_switch(),
                _ => {}
            }
            return;
        }
        let Some(menu) = &self.seat.menu else {
            let step = |x: f64, y: f64| Some(Point::from((x * STEP, y * STEP)));
            let by = match key {
                Keysym::Left => step(-1.0, 0.0),
                Keysym::Right => step(1.0, 0.0),
                Keysym::Up => step(0.0, -1.0),
                Keysym::Down => step(0.0, 1.0),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => None,
                _ => return,
            };
            match by {
                Some(by) => {
                    let (to, time) = (self.holder_location(Holder::Pointer) + by, self.now());
                    self.pointer_moved_to(to, time);
                }
                None => self.end_loose(),
            }
            return;
        };
        match key {
            Keysym::Escape => self.close_window_menu(),
            Keysym::Down => self.light(menu.next(false)),
            Keysym::Up => self.light(menu.next(true)),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(hot) = menu.hot {
                    self.choose(hot);
                }
            }
            _ => {
                let letter = key.key_char().map(|letter| letter.to_ascii_lowercase());
                if let Some(line) = letter.and_then(|letter| menu.line_of(letter)) {
                    self.choose(line);
                }
            }
        }
    }
}
