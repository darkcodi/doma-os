//! The pointer: what is under it, and what a click means.

use smithay::{
    backend::input::{ButtonState, InputTime},
    desktop::{
        WindowSurfaceType,
        utils::{bbox_from_surface_tree, under_from_surface_tree},
    },
    input::pointer::{
        AxisFrame, ButtonEvent, CursorIcon, GestureHoldBeginEvent, GestureHoldEndEvent,
        GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
        GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, MotionEvent,
        RelativeMotionEvent,
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::shell::wlr_layer::{KeyboardInteractivity, Layer},
};

use super::{Gesture, LEFT, RIGHT, drags::Holder};
use crate::{
    clients,
    decor::{Act, Answer, Pointer, Spot},
    desktop::is_ask,
    scene::Item,
    state::State,
    wm::{self, Edges, WindowId},
};

/// Where a click gives an app more rights: the dialogs of the portal, Control Panel, and the prompt of Doma.
const WITH_RIGHTS: [&str; 3] = ["portal", "settings", "confirm"];

/// What is at a spot on the desktop.
#[derive(Debug, Clone, PartialEq)]
pub enum Under {
    /// A surface that takes the pointer there, and where its corner is.
    Surface {
        surface: WlSurface,
        corner: Point<f64, Logical>,
        of: Owner,
    },
    /// The frame of a window.
    Decor(Spot),
    /// The open menu of a window.
    Menu(WindowId),
    Nothing,
}

/// Whose surface it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Owner {
    Window(WindowId),
    /// The root surface of a part of the desktop.
    Layer(WlSurface),
    Cover,
}

/// The frame under the pointer, and the surface it was last sent to.
#[derive(Debug, Default)]
pub(super) struct Hover {
    decor: Option<Spot>,
    surface: Option<(WlSurface, Point<f64, Logical>)>,
    /// The pointer moved while the app had too much waiting for it.
    missed_motion: bool,
    /// Buttons whose press didn't go to an app.
    pub(super) swallowed: Vec<u32>,
}

/// Counts clicks on frames. Apps count for themselves.
#[derive(Debug, Default)]
pub(super) struct Clicks {
    last: Option<(u32, WindowId, Point<f64, Logical>, InputTime)>,
    count: u32,
}

impl Clicks {
    const NEAR: f64 = 4.0;

    /// Two clicks belong together if no more than `pause` milliseconds are between them.
    fn count(
        &mut self,
        button: u32,
        window: WindowId,
        at: Point<f64, Logical>,
        time: InputTime,
        pause: u32,
    ) -> u32 {
        let again = self.last.is_some_and(|(other, on, before, when)| {
            let way = at - before;
            other == button
                && on == window
                && way.x.abs().max(way.y.abs()) <= Self::NEAR
                && time.millis().wrapping_sub(when.millis()) <= pause
        });
        self.count = if again { self.count + 1 } else { 1 };
        self.last = Some((button, window, at, time));
        self.count
    }
}

impl State {
    /// What would get a click here.
    pub fn under(&self, at: Point<f64, Logical>) -> Under {
        if self.sharing_at(at).is_some() {
            return Under::Nothing;
        }
        if let Some(menu) = &self.seat.menu
            && menu.area().contains(wm::Point::floor(at.x, at.y))
        {
            return Under::Menu(menu.window);
        }
        let hits = self.decor_hits(at);
        // A window or a menu of an app in a room that shows here and lets clicks through.
        let mut passed = None;
        for piece in self.pile() {
            let item = &*piece.item;
            if let Some((popup, corner)) = &piece.popup {
                if let Some(under) = surface_under(item, popup.wl_surface(), at, *corner) {
                    return self.as_it_looks(under, passed);
                }
                passed = passed.or_else(|| shown_by_a_room(item, popup.wl_surface(), at, *corner));
                continue;
            }
            if let Item::Window(shown) = item
                && let Some((window, part)) = hits.iter().copied().find(|(id, _)| *id == shown.id)
            {
                return Under::Decor(Spot {
                    window,
                    part,
                    at: at - shown.content.loc.to_f64(),
                });
            }
            if let Some((root, corner)) = item.root() {
                if let Some(under) = surface_under(item, &root, at, corner) {
                    return self.as_it_looks(under, passed);
                }
                passed = passed.or_else(|| shown_by_a_room(item, &root, at, corner));
            }
            if let Item::Window(shown) = item
                && shown
                    .fullscreen
                    .is_some_and(|area| area.to_f64().contains(at))
            {
                // The black space around a picture that is smaller than the display.
                return Under::Nothing;
            }
            // What is in the dark waits for the answer.
            if matches!(item, Item::Layer { layer, .. } if is_ask(layer)) {
                return Under::Nothing;
            }
        }
        Under::Nothing
    }

    /// In some windows a click gives an app in a room more rights. Such an app could lay a picture of its own over them that lets clicks
    /// through. So what shows there gets the click, whatever its app says.
    fn as_it_looks(&self, under: Under, passed: Option<Under>) -> Under {
        let gives_rights = |window: WindowId| {
            let about = self.windows.info(window);
            let client = self.windows.surface(window).and_then(|it| it.client());
            about.is_some_and(|about| WITH_RIGHTS.contains(&&*about.app))
                && client.is_some_and(|client| !clients::is_sandboxed(&client))
        };
        match (&under, passed) {
            (
                Under::Surface {
                    of: Owner::Window(window),
                    ..
                },
                Some(passed),
            ) if gives_rights(*window) => passed,
            _ => under,
        }
    }

    pub(super) fn pointer_moved_by(
        &mut self,
        delta: Point<f64, Logical>,
        unaccelerated: Point<f64, Logical>,
        time: InputTime,
    ) {
        let pointer = self.seat.pointer.clone();
        let focus = self.seat.hover.surface.clone();
        if focus
            .as_ref()
            .is_some_and(|(surface, _)| !self.has_room(surface, true))
        {
            let to = self.pointer_way(delta);
            if let Some(to) = crate::thirdparty::hold_pointer(self, to) {
                self.pointer_moved_to(to, time);
            }
            return;
        }
        pointer.relative_motion(
            self,
            focus,
            &RelativeMotionEvent {
                delta,
                delta_unaccel: unaccelerated,
                time,
            },
        );
        let to = self.pointer_way(delta);
        match crate::thirdparty::hold_pointer(self, to) {
            Some(to) => self.pointer_moved_to(to, time),
            None => pointer.frame(self),
        }
    }

    fn pointer_way(&self, delta: Point<f64, Logical>) -> Point<f64, Logical> {
        let from = self.seat.pointer_location();
        self.displays.slide(from, from + delta)
    }

    pub(super) fn pointer_moved_to(&mut self, at: Point<f64, Logical>, time: InputTime) {
        if !(at.x.is_finite() && at.y.is_finite()) {
            return;
        }
        let at = self.displays.confine(at);
        if self.cursor.visible && at == self.seat.pointer_location() {
            return;
        }
        self.redraw_pointer();
        self.cursor.visible = true;
        self.move_pointer(at, time);
        self.redraw_pointer();
        if self.dragged.is_some() {
            self.layout_changed();
        }
    }

    /// Moves the pointer without a word about how it got there.
    pub(super) fn move_pointer(&mut self, at: Point<f64, Logical>, time: InputTime) {
        self.move_pointer_for(at, time, None);
    }

    fn move_pointer_for(
        &mut self,
        at: Point<f64, Logical>,
        time: InputTime,
        button: Option<ButtonState>,
    ) {
        let pointer = self.seat.pointer.clone();
        let dragging = self.drag_moved(Holder::Pointer, at);
        self.hover_menu(at);
        let under = if dragging || self.seat.menu.is_some() {
            Under::Nothing
        } else {
            self.under(at)
        };
        let focus = match &under {
            Under::Surface {
                surface, corner, ..
            } => Some((surface.clone(), *corner)),
            _ => None,
        };
        // An app that is stuck has enough to read. The pointer moves all the same.
        let stays = focus.as_ref().map(|(surface, _)| surface) == pointer.current_focus().as_ref();
        let to = pointer
            .current_focus()
            .filter(|_| stays || pointer.is_grabbed());
        // An accepted press must be released. Its last move fits in the same frame as the release,
        // even if there is no room for another press.
        let releasing = button == Some(ButtonState::Released);
        if !releasing && to.is_some_and(|surface| !self.has_room(&surface, button.is_none())) {
            self.seat.hover.missed_motion = true;
            pointer.set_location(at);
            return;
        }
        self.seat.hover.missed_motion = false;
        self.seat.hover.surface = focus.clone();
        // While a button or a menu holds the pointer, frames don't hear of it.
        if !pointer.is_grabbed() && !dragging {
            self.hover_decor(&under);
        }
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location: at,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        if !releasing {
            pointer.frame(self);
        }
    }

    /// Something moved under the pointer. Part of [`State::settle`].
    pub(crate) fn update_pointer_focus(&mut self) {
        if !self.cursor.visible || self.seat.drag.is_some() || self.seat.menu.is_some() {
            return;
        }
        let at = self.seat.pointer_location();
        let focus = match self.under(at) {
            Under::Surface {
                surface, corner, ..
            } => Some((surface, corner)),
            Under::Decor(_) if self.seat.hover.decor.is_none() => {
                let time = self.now();
                return self.move_pointer(at, time);
            }
            _ => None,
        };
        if focus != self.seat.hover.surface {
            let time = self.now();
            self.move_pointer(at, time);
        }
    }

    fn hover_decor(&mut self, under: &Under) {
        let now = match under {
            Under::Decor(spot) => Some(*spot),
            _ => None,
        };
        let before = std::mem::replace(&mut self.seat.hover.decor, now);
        if let Some(spot) = before
            && now.is_none_or(|other| other.window != spot.window)
        {
            self.tell_decor(spot, Pointer::Leave);
            self.force_cursor(None);
        }
        if let Some(spot) = now {
            let answer = self.tell_decor(spot, Pointer::Move);
            self.force_cursor(answer.cursor);
        }
    }

    /// The pointer is no longer on any frame, wherever it is.
    pub(super) fn leave_decor(&mut self) {
        self.hover_decor(&Under::Nothing);
    }

    pub(super) fn tell_decor(&mut self, spot: Spot, event: Pointer) -> Answer {
        let Some(dress) = self.dress(spot.window) else {
            return Answer::default();
        };
        let answer = self.decor.pointer(&dress, spot, event);
        if answer.repaint {
            self.redraw_frame(spot.window);
        }
        answer
    }

    pub(super) fn button(&mut self, button: u32, pressed: bool, time: InputTime) {
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        // A Wayland button has no coordinates. Use the room reserved for clicks to send the last
        // skipped position before the press or release, or it acts on the wrong control.
        if self.seat.hover.missed_motion && !self.seat.hover.swallowed.contains(&button) {
            self.move_pointer_for(self.seat.pointer_location(), time, Some(state));
        }
        self.seat.nothing_was_tapped();
        let pointer = self.seat.pointer.clone();
        let mut event = ButtonEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time,
            button,
            state,
        };
        if !pressed {
            if button == LEFT
                && let Some(window) = self.seat.raise.take()
                && self.windows.wm.active() == Some(window)
            {
                self.activate_window(window);
            }
            let dragged = self.drag_released(Holder::Pointer, button);
            let swallowed = &mut self.seat.hover.swallowed;
            let count = swallowed.len();
            swallowed.retain(|other| *other != button);
            if swallowed.len() < count {
                if let Some(spot) = self.seat.hover.decor {
                    let answer = self.tell_decor(spot, Pointer::Release { button });
                    self.act(answer.acts, Holder::Pointer, button);
                }
            } else {
                pointer.button(self, &event);
                pointer.frame(self);
            }
            // While the button was down, everything went to one window. What is under the pointer now hears about it.
            let under = self.seat.hover.surface.as_ref().map(|(surface, _)| surface);
            if dragged || !pointer.is_grabbed() && pointer.current_focus().as_ref() != under {
                let at = self.seat.pointer_location();
                self.move_pointer(at, time);
            }
            return;
        }
        if self.click_sharing(self.seat.pointer_location(), button == LEFT)
            || self.click_windows(self.seat.pointer_location())
        {
            // Letting go of the button belongs to it.
            self.seat.hover.swallowed.push(button);
            return;
        }

        if !self.cursor.visible {
            // A finger was used in between.
            self.cursor.visible = true;
            self.redraw_pointer();
        }
        let at = self.seat.pointer_location();
        let under = self.under(at);
        // A menu that is open closes with a click elsewhere, and Smithay sees to that. The click then goes on.
        if let Under::Surface { surface, .. } = &under
            && !self.has_room(surface, false)
        {
            self.click(&under);
            self.seat.hover.swallowed.push(button);
            return;
        }
        let held = pointer.is_grabbed() && self.popup_grab.is_none();
        if held {
            pointer.button(self, &event);
            return pointer.frame(self);
        }
        match &under {
            Under::Decor(spot) => {
                self.dismiss_popups();
                self.seat.hover.swallowed.push(button);
                self.press_decor(*spot, Holder::Pointer, button, time);
            }
            Under::Surface {
                of: Owner::Window(window),
                ..
            } if self.starts_a_drag(*window, button, at) => {
                self.seat.hover.swallowed.push(button);
            }
            _ => {
                // A file that is dragged from one window to another would lose its goal if the first one covered it.
                match &under {
                    Under::Surface {
                        of: Owner::Window(window),
                        ..
                    } if button == LEFT && self.windows.wm.activate_in_place(*window) => {
                        self.seat.raise = Some(*window);
                        self.focused_layer = None;
                        self.windows_changed();
                    }
                    _ => self.click(&under),
                }
                self.focus_before_press();
                event.serial = SERIAL_COUNTER.next_serial();
                pointer.button(self, &event);
                pointer.frame(self);
                if let Under::Surface {
                    of: Owner::Window(window),
                    ..
                } = &under
                {
                    self.ask_for_answer(*window);
                }
            }
        }
    }

    /// `Super` and a button inside a window: the left one moves it, the right one resizes it by the nearest corner.
    fn starts_a_drag(&mut self, window: WindowId, button: u32, at: Point<f64, Logical>) -> bool {
        let held = self.seat.keyboard.modifier_state();
        let only_super = held.logo && !held.ctrl && !held.alt && !held.shift;
        if !only_super || self.is_covered() || crate::thirdparty::wants_every_key(self) {
            return false;
        }
        match button {
            LEFT => {
                self.activate_window(window);
                self.start_move(window, Holder::Pointer, button, at);
                true
            }
            RIGHT => {
                let Some(content) = self.window_content(window) else {
                    return false;
                };
                let middle = content.loc.to_f64() + content.size.to_f64().downscale(2.0).to_point();
                let edges = Edges {
                    left: at.x < middle.x,
                    right: at.x >= middle.x,
                    top: at.y < middle.y,
                    bottom: at.y >= middle.y,
                };
                self.activate_window(window);
                self.start_resize(window, edges, Holder::Pointer, button, at);
                true
            }
            _ => false,
        }
    }

    /// Something on a frame was pressed, with a button or a finger.
    pub(super) fn press_decor(&mut self, spot: Spot, holder: Holder, button: u32, time: InputTime) {
        self.focused_layer = None;
        let at = self.holder_location(holder);
        let pause = self.desktop.double_click();
        let count = self.seat.clicks.count(button, spot.window, at, time, pause);
        self.seat.hover.decor = Some(spot);
        let answer = self.tell_decor(spot, Pointer::Press { button, count });
        self.act(answer.acts, holder, button);
    }

    /// Does what the frame asks for.
    pub(super) fn act(&mut self, acts: Vec<Act>, holder: Holder, button: u32) {
        let at = self.holder_location(holder);
        for act in acts {
            match act {
                Act::Activate(window) => self.activate_window(window),
                Act::Move(window) => self.start_move(window, holder, button, at),
                Act::Resize(window, edges) => {
                    self.start_resize(window, edges, holder, button, at);
                }
                Act::Close(window) => self.close_window(window),
                Act::Maximize(window) => self.toggle_maximized(window),
                Act::Minimize(window) => self.minimize_window(window),
                // From the icon, it hangs below the title.
                Act::Menu(window) if button == LEFT => {
                    if let Some(content) = self.window_content(window) {
                        self.open_window_menu(window, content.loc.to_f64());
                    }
                }
                Act::Menu(window) => self.open_window_menu(window, at),
            }
        }
    }

    /// Gives the keyboard to whoever was just clicked, before they hear of the click.
    ///
    /// GTK 3, and Firefox with it, starts a drag with the last serial number it got, whatever that was for. Only the one of
    /// the press begins a drag.
    pub(super) fn focus_before_press(&mut self) {
        if self.popup_grab.is_none() {
            self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        }
    }

    /// A press on this spot makes its window active, or gives a part of the desktop the keyboard.
    pub(super) fn click(&mut self, under: &Under) {
        if !matches!(under, Under::Surface { of: Owner::Layer(root), .. } if self.is_list(root)) {
            self.leave_list();
        }
        match under {
            Under::Surface { of, .. } => match of {
                Owner::Window(window) => {
                    self.focused_layer = None;
                    self.activate_window(*window);
                }
                Owner::Layer(root) => {
                    let layer = self.items().iter().find_map(|item| match item {
                        Item::Layer { layer, .. } if layer.wl_surface() == root => {
                            Some(layer.cached_state())
                        }
                        _ => None,
                    });
                    // The wallpaper is the desktop, so no window is active after a click on it.
                    if layer.is_some_and(|layer| layer.layer == Layer::Background) {
                        self.focused_layer = None;
                        self.activate_desktop();
                    }
                    if layer.is_some_and(|layer| {
                        layer.keyboard_interactivity != KeyboardInteractivity::None
                    }) {
                        self.focus_layer(Some(root.clone()));
                    }
                }
                Owner::Cover => {}
            },
            Under::Decor(_) | Under::Menu(_) => {}
            // Beside a question. The window that was active stays it.
            Under::Nothing if self.is_asking() => {}
            Under::Nothing => {
                self.focused_layer = None;
                self.activate_desktop();
            }
        }
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    pub(super) fn scroll(&mut self, frame: AxisFrame) {
        self.seat.nothing_was_tapped();
        let pointer = self.seat.pointer.clone();
        if let Some(surface) = pointer.current_focus()
            && !self.has_room(&surface, true)
        {
            return;
        }
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    pub(super) fn gesture(&mut self, gesture: Gesture) {
        self.seat.nothing_was_tapped();
        let pointer = self.seat.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        match gesture {
            Gesture::SwipeBegin { fingers, time } => pointer.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::SwipeUpdate { delta, time } => {
                pointer.gesture_swipe_update(self, &GestureSwipeUpdateEvent { time, delta });
            }
            Gesture::SwipeEnd { cancelled, time } => pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::PinchBegin { fingers, time } => pointer.gesture_pinch_begin(
                self,
                &GesturePinchBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::PinchUpdate {
                delta,
                scale,
                rotation,
                time,
            } => pointer.gesture_pinch_update(
                self,
                &GesturePinchUpdateEvent {
                    time,
                    delta,
                    scale,
                    rotation,
                },
            ),
            Gesture::PinchEnd { cancelled, time } => pointer.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::HoldBegin { fingers, time } => pointer.gesture_hold_begin(
                self,
                &GestureHoldBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::HoldEnd { cancelled, time } => pointer.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
        }
    }

    /// The pointer's picture changed, or it is about to move away.
    pub(crate) fn redraw_pointer(&mut self) {
        if !self.cursor.visible {
            return;
        }
        if self.dragged.is_some() {
            // What hangs on the pointer can be as large as it wants.
            return self.redraw_all();
        }
        // No cursor is larger than this. One that touches two displays is drawn on both.
        const REACH: i32 = 256;
        let at = self.seat.pointer_location().to_i32_round();
        self.redraw_area(Rectangle::new(
            at - Point::from((REACH, REACH)),
            (2 * REACH, 2 * REACH).into(),
        ));
    }

    /// Shows this picture instead of the one the app wants, until it is taken back with `None`.
    pub(super) fn force_cursor(&mut self, icon: Option<CursorIcon>) {
        if self.cursor.forced != icon {
            self.cursor.forced = icon;
            self.redraw_pointer();
        }
    }
}

/// A surface of an app in a room that shows at this spot, whether it takes clicks there or not.
fn shown_by_a_room(
    item: &Item,
    root: &WlSurface,
    at: Point<f64, Logical>,
    corner: Point<i32, Logical>,
) -> Option<Under> {
    let Item::Window(shown) = item else {
        return None;
    };
    let is_there = root
        .client()
        .is_some_and(|client| clients::is_sandboxed(&client))
        && bbox_from_surface_tree(root, corner).to_f64().contains(at);
    is_there.then(|| Under::Surface {
        surface: root.clone(),
        corner: corner.to_f64(),
        of: Owner::Window(shown.id),
    })
}

fn surface_under(
    item: &Item,
    root: &WlSurface,
    at: Point<f64, Logical>,
    corner: Point<i32, Logical>,
) -> Option<Under> {
    let of = match item {
        // It hangs on the pointer and would always be in the way.
        Item::Dragged { .. } => return None,
        Item::Cover { .. } => Owner::Cover,
        Item::Layer { layer, .. } => Owner::Layer(layer.wl_surface().clone()),
        Item::Window(shown) => Owner::Window(shown.id),
    };
    let (surface, corner) = under_from_surface_tree(root, at, corner, WindowSurfaceType::ALL)?;
    Some(Under::Surface {
        surface,
        corner: corner.to_f64(),
        of,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSE: u32 = 400;

    #[test]
    fn clicks_count_only_if_they_belong_together() {
        let mut clicks = Clicks::default();
        let time = InputTime::from_millis;
        let (one, two) = (WindowId(1), WindowId(2));
        let here = Point::from((5.0, 5.0));
        assert_eq!(clicks.count(LEFT, one, here, time(1000), PAUSE), 1);
        assert_eq!(clicks.count(LEFT, one, here, time(1300), PAUSE), 2);
        assert_eq!(clicks.count(LEFT, one, here, time(1600), PAUSE), 3);
        assert_eq!(
            clicks.count(LEFT, one, here, time(2001), PAUSE),
            1,
            "too late"
        );
        assert_eq!(
            clicks.count(LEFT, two, here, time(2002), PAUSE),
            1,
            "another window"
        );
        assert_eq!(clicks.count(RIGHT, two, here, time(2003), PAUSE), 1);
        let there = Point::from((50.0, 5.0));
        assert_eq!(
            clicks.count(RIGHT, two, there, time(2004), PAUSE),
            1,
            "too far"
        );
    }

    #[test]
    fn clicks_survive_the_end_of_the_clock() {
        let mut clicks = Clicks::default();
        let here = Point::from((5.0, 5.0));
        clicks.count(
            LEFT,
            WindowId(1),
            here,
            InputTime::from_millis(u32::MAX),
            PAUSE,
        );
        let after = InputTime::from_millis(100);
        assert_eq!(clicks.count(LEFT, WindowId(1), here, after, PAUSE), 2);
    }
}
