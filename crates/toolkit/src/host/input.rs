//! Pointer and keyboard: who gets what.

use std::time::Duration;

use super::{Alarm, Content, Held, HeldBy, Host, Mark, Press, Request, WinId};
use crate::{
    app::{Holds, MenuItem, Told},
    collections::{Carried, Items, taken},
    control::{Ask, Cursor, Input, InputCx, MenuPlace, px},
    controls::{BarHit, along, bar_hit, bar_parts},
    event::{Key, KeyPress, Mods, MouseButton, What},
    geometry::{Point, Rect},
    layout::{children, hit_of},
};

/// Two presses within this distance are a double-click, if they are also [quick enough](doma_desktop::Clicks::double_click).
const DOUBLE_CLICK_PX: f32 = 4.0;
/// How long an arrow of a scroll bar is held before it goes on by itself, and how fast it then goes.
const REPEAT_AFTER: Duration = Duration::from_millis(300);
const REPEAT_EVERY: Duration = Duration::from_millis(50);

impl Host {
    /// The window has this size now, in logical pixels, and is shown at this scale.
    pub fn configure(&mut self, id: WinId, size: (f32, f32), scale: f32, by_person: bool) {
        let Some(at) = self.at(id) else { return };
        let win = &mut self.wins[at];
        let first = !win.opened;
        win.opened = true;
        if !first && win.size == size && win.scale == scale {
            return;
        }
        let (other_size, other_scale) = (win.size != size, win.scale != scale);
        win.size = size;
        win.scale = scale;
        win.resized |= by_person;
        if other_scale {
            // It counts in pixels, and those are others now.
            win.glide = None;
        }
        // Views can count in physical pixels, as lists do for their rows.
        if other_scale || win.told.contains(&Told::Size) || matches!(win.content, Content::Menu) {
            win.needs(Mark::State);
        }
        win.needs(Mark::Layout);
        self.damage_all(id);
        if other_size && !first && matches!(self.wins[at].content, Content::App) {
            let (width, height) = size;
            self.tell(at, "", "", What::Resized { width, height });
        }
    }

    /// The compositor says so together with the new size, which draws everything again.
    pub fn set_maximized(&mut self, id: WinId, maximized: bool) {
        if let Some(at) = self.at(id) {
            self.wins[at].maximized = maximized;
        }
    }

    /// The window has the keyboard, or doesn't have it any more.
    pub fn set_active(&mut self, id: WinId, active: bool) {
        let Some(at) = self.at(id) else { return };
        if self.wins[at].active == active {
            return;
        }
        self.wins[at].active = active;
        self.wins[at].tree_changed = true;
        let mark = if self.wins[at].told.contains(&Told::Active) {
            Mark::State
        } else {
            Mark::Paint
        };
        self.wins[at].needs(mark);
        if !active && self.menus.iter().any(|menu| menu.owner == id) {
            self.close_menus();
        }
        let Some(at) = self.at(id) else { return };
        let focus = self.wins[at]
            .focus
            .and_then(|key| self.wins[at].element(key));
        if let Some(element) = focus {
            let input = if active { Input::Focus } else { Input::Blur };
            self.dispatch_one(at, element, &input);
        }
        if matches!(self.wins[at].content, Content::App) {
            self.tell(at, "", "", What::Active(active));
        }
    }

    /// The keys that are held along with others are these now, and this window has the keyboard.
    pub fn holds(&mut self, id: WinId, mods: Mods) {
        self.mods = mods;
        if let Some(at) = self.at(id)
            && self.wins[at].spec.tells_held
        {
            self.tell(at, "", "", What::Held(mods));
        }
    }

    /// Somebody can see the window again, or nobody can any more.
    pub fn set_shown(&mut self, id: WinId, shown: bool) {
        if let Some(at) = self.at(id)
            && matches!(self.wins[at].content, Content::App)
        {
            self.tell(at, "", "", What::Shown(shown));
        }
    }

    /// The person wants to close the window. The app decides.
    pub fn close_wanted(&mut self, id: WinId) {
        self.close_menus();
        if let Some(at) = self.at(id) {
            self.tell(at, "", "", What::Close);
        }
    }

    /// The controls at a place, the innermost first.
    pub(super) fn chain_at(&self, win: usize, at: Point) -> Vec<usize> {
        let elements = &self.wins[win].elements;
        let mut chain = Vec::new();
        let mut inside = (!elements.is_empty()).then_some(0);
        while let Some(element) = inside {
            // Beside the name of an item is the list, but what else is in the row can be used.
            if hit_of(elements, element).contains(at) {
                chain.push(element);
            }
            // Of those that lie on top of each other, the last one is in front.
            inside = children(elements, element)
                .filter(|child| {
                    let child = &elements[*child];
                    child.rect.contains(at) && child.clip.contains(at)
                })
                .last();
        }
        chain.reverse();
        chain
    }

    pub(super) fn to_canvas(&self, win: usize, x: f64, y: f64) -> Point {
        let scale = f64::from(self.wins[win].scale);
        let corner = self.wins[win].corner();
        Point::new(
            (x * scale).floor() as i32 + corner.x,
            (y * scale).floor() as i32 + corner.y,
        )
    }

    /// The pointer is at this place of the content, in logical pixels.
    pub fn pointer_moved(&mut self, id: WinId, x: f64, y: f64) {
        let Some(win) = self.at(id) else { return };
        let at = self.to_canvas(win, x, y);
        if self.wins[win].pointer == Some(at) {
            return;
        }
        self.wins[win].pointer = Some(at);
        if self.drag.is_some() {
            self.drag_is_at(id, at);
            return;
        }
        if let Some(depth) = self.menu_depth(id) {
            self.menu_moved(depth, at);
            return;
        }
        if let Some(held) = self.wins[win].held {
            let Some(element) = self.wins[win].element(held.key) else {
                return;
            };
            match held.by {
                HeldBy::Button(_) => {
                    let origin = self.wins[win].elements[element].rect.origin();
                    let at = at.offset(-origin.x, -origin.y);
                    self.dispatch_one(win, element, &Input::Move { at });
                }
                HeldBy::Thumb { across, from } => {
                    let at = if across { at.x } else { at.y };
                    self.drag_thumb(win, element, across, at - from);
                }
                HeldBy::Bar { .. } => {}
            }
            self.wins[win].needs(Mark::Paint);
            return;
        }
        self.under_pointer(win);
        let chain = self.chain_at(win, at);
        self.dispatch(win, &chain, |at| Input::Move { at }, at);
    }

    /// Finds out again which controls are under the pointer, because it moved or they did.
    pub(super) fn under_pointer(&mut self, win: usize) {
        if !matches!(self.wins[win].content, Content::App) || self.wins[win].held.is_some() {
            return;
        }
        let chain = match self.wins[win].pointer {
            Some(at) => self.chain_at(win, at),
            None => Vec::new(),
        };
        let elements = &self.wins[win].elements;
        let keys: Vec<u64> = chain.iter().map(|at| elements[*at].key).collect();
        let cursor = chain
            .iter()
            .filter(|at| !elements[**at].disabled)
            .filter_map(|at| elements[*at].view.control.as_ref())
            .map(|control| control.cursor())
            .find(|cursor| *cursor != Cursor::Default)
            .unwrap_or_default();
        let old = std::mem::replace(&mut self.wins[win].hover, keys.clone());
        if cursor != self.wins[win].cursor {
            self.wins[win].cursor = cursor;
            let id = self.wins[win].id;
            self.requests.push(Request::Cursor(id, cursor));
        }
        self.follow_tip(win);
        if old == keys {
            return;
        }
        self.wins[win].needs(Mark::Paint);
        for key in old.into_iter().filter(|key| !keys.contains(key)) {
            if let Some(element) = self.wins[win].element(key) {
                self.dispatch_one(win, element, &Input::Leave);
            }
        }
    }

    pub fn pointer_left(&mut self, id: WinId) {
        let Some(win) = self.at(id) else { return };
        self.wins[win].pointer = None;
        if let Some(depth) = self.menu_depth(id) {
            self.menu_left(depth);
        } else {
            self.under_pointer(win);
        }
    }

    pub fn pointer_pressed(&mut self, id: WinId, button: MouseButton, time: u32) {
        self.stop_gliding(id);
        self.hide_tip();
        let Some(mut win) = self.at(id) else { return };
        if let Some(keys) = button.keys() {
            self.close_menus();
            if let Some(win) = self.at(id).filter(|_| self.drag.is_none()) {
                self.use_shortcut(win, &keys);
            }
            return;
        }
        let Some(at) = self.wins[win].pointer else {
            return;
        };
        if self.menu_depth(id).is_some() {
            return;
        }
        let near = px(DOUBLE_CLICK_PX, self.wins[win].scale);
        let count = match self.wins[win].last_press {
            Some(last)
                if last.button == button
                    && time.wrapping_sub(last.time)
                        <= self.clicks.double_click.clamp(100, 2000)
                    && (last.at.x - at.x).abs() <= near
                    && (last.at.y - at.y).abs() <= near =>
            {
                last.count + 1
            }
            _ => 1,
        };
        self.wins[win].last_press = Some(Press {
            time,
            at,
            button,
            count,
        });
        self.stop_helping();
        let Some(now) = self.at(id) else { return };
        win = now;
        let mut chain = self.chain_at(win, at);
        if self.menus_open() {
            // The titles of a menu bar and the button of an open menu decide themselves.
            let knows_menus = chain.iter().any(|element| {
                let element = &self.wins[win].elements[*element];
                self.menu_button(id) == Some(element.view.id.as_str())
                    || element
                        .view
                        .control
                        .as_ref()
                        .is_some_and(|control| control.menu().is_some())
            });
            if !knows_menus {
                self.close_menus();
                // Another right-click opens the menu of what is there now.
                let Some(now) = self.at(id).filter(|_| button == MouseButton::Right) else {
                    return;
                };
                win = now;
                chain = self.chain_at(win, at);
            }
        }
        if button == MouseButton::Left && self.press_bar(win, &chain, at) {
            return;
        }
        let focus = chain.iter().copied().find(|element| {
            let element = &self.wins[win].elements[*element];
            !element.disabled
                && element
                    .view
                    .control
                    .as_ref()
                    .is_some_and(|control| control.focusable() && control.focus_by_click())
        });
        if let Some(element) = focus {
            self.focus(win, Some(element), false);
        }
        let taken = self.dispatch(win, &chain, |at| Input::Press { button, at, count }, at);
        if let Some(win) = self.at(id) {
            if let Some(key) = taken {
                let hears_all = self.wins[win].element(key).is_some_and(|element| {
                    let control = self.wins[win].elements[element].view.control.as_ref();
                    control.is_some_and(|control| control.hears_all_buttons())
                });
                let also = match self.wins[win].held {
                    Some(Held {
                        key: same,
                        by: HeldBy::Button(other),
                        ..
                    }) if hears_all && same == key && other != button => Some(other),
                    _ => None,
                };
                self.wins[win].held = Some(Held {
                    key,
                    by: HeldBy::Button(button),
                    also,
                });
            }
            self.wins[win].needs(Mark::Paint);
        }
        if button == MouseButton::Right {
            self.context_menu(id, &chain, at);
        }
    }

    /// Opens the menu of the innermost control that has one.
    fn context_menu(&mut self, id: WinId, chain: &[usize], at: Point) {
        let Some(win) = self.at(id) else { return };
        let found = chain.iter().copied().find(|element| {
            let element = &self.wins[win].elements[*element];
            element.view.has_menu && !element.disabled
        });
        if let Some(element) = found {
            self.wins[win].held = None;
            let origin = self.wins[win].elements[element].rect.origin();
            let place = MenuPlace::At(at.offset(-origin.x, -origin.y));
            self.open_menu(win, element, None, place);
        }
    }

    pub fn pointer_released(&mut self, id: WinId, button: MouseButton) {
        if button.keys().is_some() {
            return;
        }
        if self.drag.is_some() {
            self.drop_here();
            return;
        }
        if let Some(depth) = self.menu_depth(id) {
            // The press may have been on the title of the menu, in another window.
            for win in &mut self.wins {
                win.held = None;
            }
            if let Some(at) = self.at(id).and_then(|win| self.wins[win].pointer) {
                self.menu_released(depth, at, button);
            }
            return;
        }
        let Some(win) = self.at(id) else { return };
        let Some(held) = self.wins[win].held else {
            return;
        };
        // The one that is still down holds it from now on.
        let rest = match held.by {
            HeldBy::Button(last) if last == button => held.also,
            HeldBy::Button(last) if held.also == Some(button) => Some(last),
            HeldBy::Button(_) => return,
            _ => None,
        };
        self.wins[win].held = rest.map(|rest| Held {
            by: HeldBy::Button(rest),
            also: None,
            ..held
        });
        self.wins[win].needs(Mark::Paint);
        self.alarms.retain(|(_, alarm)| *alarm != Alarm::Bar(id));
        let at = self.wins[win].pointer.unwrap_or(Point::new(-1, -1));
        if let HeldBy::Button(_) = held.by
            && let Some(element) = self.wins[win].element(held.key)
        {
            let own = &self.wins[win].elements[element];
            let inside = own.rect.intersect(own.clip).contains(at);
            let at = at.offset(-own.rect.x, -own.rect.y);
            if !own.disabled {
                self.dispatch_one(win, element, &Input::Release { button, at, inside });
            }
        }
        if let Some(win) = self.at(id) {
            self.under_pointer(win);
        }
    }

    /// The wheel, in logical pixels.
    pub fn scrolled(&mut self, id: WinId, dx: f64, dy: f64) {
        self.stop_gliding(id);
        self.scroll(id, dx, dy);
    }

    /// The wheel or two fingers, in logical pixels.
    pub(super) fn scroll(&mut self, id: WinId, dx: f64, dy: f64) {
        self.hide_tip();
        let Some(win) = self.at(id) else { return };
        let Some(at) = self.wins[win].pointer else {
            return;
        };
        let scale = f64::from(self.wins[win].scale);
        // Slow fingers send many parts of a pixel. None of them is lost.
        let whole = |far: f64, rest: &mut f64| {
            let all = far * scale + *rest;
            *rest = all - all.round();
            all.round() as i32
        };
        let rest = &mut self.wins[win].scroll_rest;
        let (dx, dy) = (whole(dx, &mut rest.0), whole(dy, &mut rest.1));
        if (dx, dy) == (0, 0) {
            return;
        }
        let chain = self.chain_at(win, at);
        let fingers = self.wins[win].fingers.is_some();
        let wheel = |at| Input::Wheel {
            dx,
            dy,
            at,
            fingers,
        };
        if self.dispatch(win, &chain, wheel, at).is_some() {
            // What it does with that doesn't glide.
            if let Some(win) = self.at(id) {
                self.wins[win].fingers = None;
            }
            return;
        }
        for element in chain {
            let line = self.wins[win].elements[element].view.scroll;
            let dy = match line.and_then(|scroll| scroll.line) {
                // One notch of a wheel is three lines, whatever their height. Fingers go as far as they go.
                Some(line) if self.wins[win].fingers.is_none() => {
                    let notch = px(self.look.size.row * 3.0, self.wins[win].scale);
                    (f64::from(dy) / f64::from(notch) * 3.0).round() as i32 * line
                }
                _ => dy,
            };
            if self.scroll_by(win, element, dx, dy) {
                let own = &mut self.wins[win];
                if let Some(fingers) = &mut own.fingers {
                    fingers.key = Some(own.elements[element].key);
                }
                // Another line of a menu is under the pointer now.
                if let Some(depth) = self.menu_depth(id) {
                    self.lay_out(win);
                    self.menu_moved(depth, at);
                }
                return;
            }
        }
    }

    /// Two fingers moved apart or together on the touchpad, since the last time by this much.
    pub fn pinched(&mut self, id: WinId, by: f64) {
        self.stop_gliding(id);
        self.hide_tip();
        let Some(win) = self.at(id) else { return };
        let Some(at) = self.wins[win].pointer else {
            return;
        };
        if by.is_finite() && by > 0.0 && by != 1.0 {
            let chain = self.chain_at(win, at);
            self.dispatch(win, &chain, |at| Input::Pinch { by, at }, at);
        }
    }

    fn scroll_by(&mut self, win: usize, element: usize, dx: i32, dy: i32) -> bool {
        let own = &self.wins[win].elements[element];
        let (Some(scrolled), Some(scroll)) = (own.scroll, own.view.scroll) else {
            return false;
        };
        // A wheel also turns what only goes to the right.
        let dx = if scroll.down || dx != 0 { dx } else { dy };
        let x = scrolled.at.x + if scroll.across { dx } else { 0 };
        let y = scrolled.at.y + if scroll.down { dy } else { 0 };
        self.scroll_to(win, element, x, y)
    }

    fn bar_of(
        &self,
        win: usize,
        element: usize,
        across: bool,
    ) -> Option<crate::controls::BarParts> {
        let own = &self.wins[win].elements[element];
        let scrolled = own.scroll.as_ref()?;
        let (_, bar) = scrolled.bars().find(|(other, _)| *other == across)?;
        let scale = self.wins[win].scale;
        Some(bar_parts(across, bar, scrolled, &self.look, scale))
    }

    fn press_bar(&mut self, win: usize, chain: &[usize], at: Point) -> bool {
        for element in chain.iter().copied() {
            let own = &self.wins[win].elements[element];
            let bar = own.scroll.and_then(|scrolled| {
                let found = scrolled.bars().find(|(_, bar)| bar.contains(at));
                found.map(|(across, _)| across)
            });
            let Some(across) = bar else { continue };
            let key = own.key;
            let Some(parts) = self.bar_of(win, element, across) else {
                return true;
            };
            let by = match (bar_hit(&parts, at), parts.thumb) {
                (Some(BarHit::Step { on, page }), _) => HeldBy::Bar { across, on, page },
                (Some(BarHit::Thumb), Some(thumb)) => HeldBy::Thumb {
                    across,
                    from: if across {
                        at.x - thumb.x
                    } else {
                        at.y - thumb.y
                    },
                },
                _ => return true,
            };
            self.wins[win].held = Some(Held {
                key,
                by,
                also: None,
            });
            self.wins[win].needs(Mark::Paint);
            if let HeldBy::Bar { .. } = by {
                self.step_bar(win, element, by);
                let id = self.wins[win].id;
                self.alarm(REPEAT_AFTER, Alarm::Bar(id));
            }
            return true;
        }
        false
    }

    fn step_bar(&mut self, win: usize, element: usize, by: HeldBy) {
        let HeldBy::Bar { across, on, page } = by else {
            return;
        };
        let Some(scrolled) = self.wins[win].elements[element].scroll else {
            return;
        };
        let port = scrolled.port;
        let see = if across { port.width } else { port.height };
        let line = self.wins[win].elements[element].view.scroll;
        let line = line.and_then(|scroll| scroll.line).filter(|_| !across);
        let far = match (page, line) {
            (true, Some(line)) => (see / line - 1).max(1) * line,
            (true, None) => (see * 9 / 10).max(1),
            (false, line) => {
                line.unwrap_or_else(|| px(self.look.size.scroll.step, self.wins[win].scale))
            }
        };
        let far = if on { far } else { -far };
        let (x, y) = if across { (far, 0) } else { (0, far) };
        self.scroll_to(win, element, scrolled.at.x + x, scrolled.at.y + y);
    }

    /// The button is still held on an arrow or beside the thumb.
    pub(super) fn repeat_bar(&mut self, id: WinId) {
        let Some(win) = self.at(id) else { return };
        let Some(held) = self.wins[win].held else {
            return;
        };
        let Some(element) = self.wins[win].element(held.key) else {
            return;
        };
        let HeldBy::Bar { across, on, page } = held.by else {
            return;
        };
        let parts = self.bar_of(win, element, across);
        let hit = parts.and_then(|parts| bar_hit(&parts, self.wins[win].pointer?));
        if hit == Some(BarHit::Step { on, page }) {
            self.step_bar(win, element, held.by);
        } else if page {
            // A page at a time, and only until the thumb is at the pointer.
            return;
        }
        self.alarm(REPEAT_EVERY, Alarm::Bar(id));
    }

    /// Moves the thumb of a bar until it begins at this place of the window.
    fn drag_thumb(&mut self, win: usize, element: usize, across: bool, to: i32) {
        let Some(parts) = self.bar_of(win, element, across) else {
            return;
        };
        let (Some(thumb), Some(scrolled)) = (parts.thumb, self.wins[win].elements[element].scroll)
        else {
            return;
        };
        let ((start, length), (_, long)) = (along(across, parts.track), along(across, thumb));
        let room = i64::from((length - long).max(1));
        let far = i64::from((to - start).max(0)).min(room);
        let most = scrolled.most();
        let most = if across { most.x } else { most.y };
        let at = ((far * i64::from(most) + room / 2) / room) as i32;
        let (x, y) = if across {
            (at, scrolled.at.y)
        } else {
            (scrolled.at.x, at)
        };
        self.scroll_to(win, element, x, y);
    }

    /// Gives input to the innermost control that wants it. Returns the key of the one that took it.
    pub(super) fn dispatch(
        &mut self,
        win: usize,
        chain: &[usize],
        make: impl Fn(Point) -> Input,
        at: Point,
    ) -> Option<u64> {
        let id = self.wins[win].id;
        let keys: Vec<u64> = chain
            .iter()
            .map(|element| self.wins[win].elements[*element].key)
            .collect();
        for key in keys {
            // The app may have closed the window or changed it in between.
            let win = self.at(id)?;
            let Some(element) = self.wins[win].element(key) else {
                continue;
            };
            let own = &self.wins[win].elements[element];
            if own.disabled || own.view.control.is_none() {
                continue;
            }
            let own_at = at.offset(-own.rect.x, -own.rect.y);
            if self.dispatch_one(win, element, &make(own_at)) {
                return Some(key);
            }
        }
        None
    }

    /// Gives input to one control, and does what it asks for. True if it took the input.
    pub(super) fn dispatch_one(&mut self, win: usize, element: usize, input: &Input) -> bool {
        let id = self.wins[win].id;
        let key = self.wins[win].elements[element].key;
        let Some(control) = self.wins[win].elements[element].view.control.clone() else {
            return false;
        };
        let (taken, asks) = self.with_input_cx(win, element, |cx| control.input(input, cx));
        if taken && !matches!(input, Input::Move { .. }) {
            self.wins[win].needs(Mark::Paint);
        }
        self.carry_out(id, key, asks);
        taken
    }

    pub(super) fn with_input_cx<T>(
        &mut self,
        win: usize,
        element: usize,
        work: impl FnOnce(&mut InputCx) -> T,
    ) -> (T, Vec<Ask>) {
        let window = &mut self.wins[win];
        let own = &window.elements[element];
        let is_list = own
            .view
            .control
            .as_ref()
            .is_some_and(|control| control.as_any().is::<Items>());
        let items = match is_list {
            true => items_in(&window.elements, element),
            false => Vec::new(),
        };
        let menu_of = self
            .menus
            .first()
            .filter(|menu| menu.owner == window.id)
            .map(|menu| menu.owner_id.as_str());
        let mut cx = InputCx {
            look: &self.look,
            texts: &mut self.texts,
            art: &mut self.art,
            memory: &mut window.memory,
            scale: window.scale,
            key: own.key,
            id: &own.view.id,
            rect: own.rect,
            mods: self.mods,
            focused: window.active && window.focus == Some(own.key),
            active: window.active,
            disabled: own.disabled,
            text_style: own.text_style,
            scrolled: own.scroll,
            items,
            menu_of,
            own_drag: self
                .drag
                .as_ref()
                .is_some_and(|drag| drag.from == Some((window.id, own.key))),
            clicks: self.clicks,
            asks: Vec::new(),
        };
        let result = work(&mut cx);
        let asks = cx.asks;
        (result, asks)
    }

    pub(super) fn carry_out(&mut self, id: WinId, key: u64, asks: Vec<Ask>) {
        for ask in asks {
            let Some(win) = self.at(id) else { return };
            let Some(element) = self.wins[win].element(key) else {
                return;
            };
            match ask {
                Ask::Tell(what) => {
                    let own = self.wins[win].elements[element].view.id.clone();
                    self.tell(win, &own, "", what);
                }
                Ask::TellFor(other, what) => self.tell(win, &other, "", what),
                Ask::Focus => self.focus(win, Some(element), self.wins[win].ring),
                Ask::FocusOn(other) => {
                    self.wins[win].wants_focus = Some(other);
                    self.wins[win].wish_shown = false;
                    self.wins[win].needs(Mark::Paint);
                }
                Ask::OpenMenu { items, at } => self.open_menu(win, element, items, at),
                Ask::OpenMenuOf(other) => {
                    let found = self.wins[win]
                        .elements
                        .iter()
                        .position(|element| element.view.id == other);
                    if let Some(other) = found {
                        self.open_menu_at(win, other);
                    }
                }
                Ask::CloseMenus => self.close_menus(),
                Ask::Copy(text) => {
                    self.requests.push(Request::Copy(Carried::text(text)));
                }
                Ask::Paste => {
                    self.pasting.push((id, key, false));
                    self.requests.push(Request::Paste);
                }
                Ask::PasteMarked => {
                    self.pasting_marked = Some((id, key));
                    self.requests.push(Request::PasteMarked);
                }
                Ask::Reveal(part) => {
                    self.reveal_part(win, element, part);
                    // What it wrote may have made it larger. That is known after the next layout.
                    self.wins[win].reveal_parts.push((key, part));
                }
                Ask::ScrollBy { dx, dy } => {
                    let mut around = Some(element);
                    while let Some(at) = around {
                        if self.scroll_by(win, at, dx, dy) {
                            break;
                        }
                        around = self.wins[win].elements[at].parent;
                    }
                }
                Ask::Wake(after) => self.alarm(after, Alarm::Control(id, key)),
                Ask::Accept(kind) => {
                    if let Some(drag) = &mut self.drag {
                        drag.accepted = Some(kind);
                    }
                }
                Ask::AllKeys(all) => self.requests.push(Request::AllKeys(id, all)),
                Ask::TextArea(area) => {
                    let origin = self.wins[win].elements[element].rect.origin();
                    let area = area.map(|mut area| {
                        area.cursor = area.cursor.translate(origin.x, origin.y);
                        area
                    });
                    self.requests.push(Request::TextArea(id, area));
                }
            }
        }
    }

    /// Opens the menu of a menu title or drop-down below it.
    pub(super) fn open_menu_at(&mut self, win: usize, element: usize) -> bool {
        let own = &self.wins[win].elements[element];
        let items = own
            .view
            .control
            .as_ref()
            .and_then(|control| control.menu())
            .map(|menu| menu.items.clone());
        if items.is_none() && !own.view.has_menu {
            return false;
        }
        let below = MenuPlace::Below(Rect::from_size(own.rect.size()));
        self.open_menu(win, element, items, below);
        true
    }

    /// Scrolls until this part of a control shows. In a control that scrolls its own content, it is a part of that.
    pub(super) fn reveal_part(&mut self, win: usize, element: usize, part: Rect) {
        if self.wins[win].elements[element].scroll.is_some() {
            self.scroll_until(win, element, part);
        } else {
            self.reveal_in_others(win, element, part);
        }
    }

    /// Scrolls what is around a control until the control shows. What it scrolls itself stays where it is.
    pub(super) fn reveal_whole(&mut self, win: usize, element: usize) {
        let whole = Rect::from_size(self.wins[win].elements[element].rect.size());
        self.reveal_in_others(win, element, whole);
    }

    fn reveal_in_others(&mut self, win: usize, element: usize, part: Rect) {
        let own = &self.wins[win].elements[element];
        let on_canvas = part.translate(own.rect.x, own.rect.y);
        let (mut around, mut stays) = (own.parent, own.view.sticky);
        while let Some(at) = around {
            if let Some(scrolled) = self.wins[win].elements[at].scroll {
                let mut part = on_canvas.translate(
                    scrolled.at.x - scrolled.port.x,
                    scrolled.at.y - scrolled.port.y,
                );
                if stays {
                    // The names of the columns are always at the top, and the rows below them stay where they are.
                    (part.y, part.height) = (scrolled.at.y, 0);
                }
                self.scroll_until(win, at, part);
                return;
            }
            let element = &self.wins[win].elements[at];
            (around, stays) = (element.parent, element.view.sticky);
        }
    }

    pub(super) fn wake_control(&mut self, id: WinId, key: u64) {
        if let Some(win) = self.at(id)
            && let Some(element) = self.wins[win].element(key)
        {
            self.dispatch_one(win, element, &Input::Wake);
            if let Some(win) = self.at(id) {
                self.wins[win].needs(Mark::Paint);
            }
        }
    }

    /// The files from the clipboard are here, in one of the forms of [`TAKES`](crate::collections::TAKES).
    pub fn pasted_files(&mut self, kind: &str, data: &[u8]) {
        let (files, cut) = taken(kind, data);
        for id in std::mem::take(&mut self.pasting_files) {
            if let Some(win) = self.at(id)
                && !files.is_empty()
            {
                let files = files.clone();
                self.tell(win, "", "", What::PasteFiles { files, cut });
            }
        }
    }

    /// Something else is on the clipboard.
    pub fn clipboard(&mut self, holds: Holds) {
        if self.holds == holds {
            return;
        }
        self.holds = holds;
        let time = self.clock.time();
        let wanted = self.app.clipboard(holds, time);
        self.changed();
        self.grant(wanted);
    }

    /// There is no text on the clipboard.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn nothing_pasted(&mut self) {
        self.pasting.clear();
        self.pasting_as.clear();
    }

    /// The clipboard is here in one of the forms that somebody asked for, or in none of them.
    pub fn pasted_as(&mut self, found: Option<(&str, Vec<u8>)>) {
        let waiting = std::mem::take(&mut self.pasting_as);
        let Some((form, data)) = found else { return };
        let data: std::sync::Arc<[u8]> = data.into();
        for (id, key) in waiting {
            if let Some(win) = self.at(id)
                && let Some(element) = self.wins[win].element(key)
            {
                let own = self.wins[win].elements[element].view.id.clone();
                let (form, data) = (form.to_string(), data.clone());
                self.tell(win, &own, "", What::PasteAs { form, data });
            }
        }
    }

    /// The text from the clipboard is here.
    pub fn pasted(&mut self, text: &str) {
        for (id, key, for_app) in std::mem::take(&mut self.pasting) {
            let Some(win) = self.at(id) else { continue };
            let Some(element) = self.wins[win].element(key) else {
                continue;
            };
            if for_app {
                let own = self.wins[win].elements[element].view.id.clone();
                self.tell(win, &own, "", What::Paste(text.to_string()));
            } else {
                self.dispatch_one(win, element, &Input::Paste(text.to_string()));
            }
        }
    }

    /// What is selected somewhere is here, or nothing is.
    pub fn pasted_marked(&mut self, text: Option<&str>) {
        let Some((id, key)) = self.pasting_marked.take() else {
            return;
        };
        if let Some(text) = text
            && let Some(win) = self.at(id)
            && let Some(element) = self.wins[win].element(key)
        {
            self.dispatch_one(win, element, &Input::Paste(text.to_string()));
        }
    }

    /// Whether the control with the keyboard wants to know of keys that are let go.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn hears_key_up(&self, id: WinId) -> bool {
        let focused = self.at(id).and_then(|win| {
            let win = &self.wins[win];
            win.elements[win.element(win.focus?)?].view.control.clone()
        });
        focused.is_some_and(|control| control.hears_key_up())
    }

    /// Gives other input to the control with the keyboard, such as text from an input method.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn tell_focused(&mut self, id: WinId, input: &Input) -> bool {
        self.at(id)
            .and_then(|win| Some((win, self.wins[win].element(self.wins[win].focus?)?)))
            .is_some_and(|(win, element)| self.dispatch_one(win, element, input))
    }

    pub(super) fn focus(&mut self, win: usize, element: Option<usize>, ring: bool) {
        let window = &mut self.wins[win];
        let key = element.map(|element| window.elements[element].key);
        window.ring = ring;
        window.wants_focus = None;
        window.needs(Mark::Paint);
        if window.focus == key {
            return;
        }
        let old = std::mem::replace(&mut window.focus, key);
        window.tree_changed = true;
        let (id, active) = (window.id, window.active);
        self.worth_saving();
        if !active {
            return;
        }
        match old.map(|old| self.wins[win].element(old)) {
            Some(Some(old)) => {
                self.dispatch_one(win, old, &Input::Blur);
            }
            // It is gone from the view, so it can't give back any more what it had asked for.
            Some(None) => self
                .requests
                .extend([Request::AllKeys(id, false), Request::TextArea(id, None)]),
            None => {}
        }
        if let Some(win) = self.at(id)
            && let Some(new) = key.and_then(|key| self.wins[win].element(key))
        {
            self.dispatch_one(win, new, &Input::Focus);
        }
    }

    /// After a layout: gives the keyboard to who should have it, and takes it from who is gone.
    pub(super) fn settle_focus(&mut self, win: usize) {
        if !matches!(self.wins[win].content, Content::App) {
            return;
        }
        let window = &self.wins[win];
        if let Some(wanted) = &window.wants_focus {
            let found = window
                .elements
                .iter()
                .position(|element| element.view.id == *wanted);
            // Its service may still be on the way to say that it can be used. Until then the wish stays, unless somebody
            // clicks something else or goes there with a key.
            let waits = found.filter(|element| {
                let element = &window.elements[*element];
                let control = element.view.control.as_ref();
                element.disabled && control.is_some_and(|control| control.focusable())
            });
            if let Some(element) = waits {
                if !window.wish_shown {
                    self.wins[win].wish_shown = true;
                    self.reveal_whole(win, element);
                }
            } else if let Some(element) = found {
                let ring = window.ring;
                self.focus(win, Some(element), ring);
                self.reveal_whole(win, element);
                return;
            }
        }
        let window = &self.wins[win];
        let still = window
            .focus
            .and_then(|key| window.element(key))
            .is_some_and(|element| can_focus(&window.elements[element]));
        if still {
            return;
        }
        let first = window
            .elements
            .iter()
            .position(|element| element.view.first_focus && can_focus(element));
        if window.focus.is_some() || first.is_some() {
            self.focus(win, first, false);
        }
    }

    /// The next control that can have the keyboard, in the order of the view.
    fn next_focus(&self, win: usize, back: bool) -> Option<usize> {
        let window = &self.wins[win];
        let stops: Vec<usize> = (0..window.elements.len())
            .filter(|at| can_focus(&window.elements[*at]))
            .collect();
        let now = window
            .focus
            .and_then(|key| stops.iter().position(|at| window.elements[*at].key == key));
        let count = stops.len();
        let next = match (now, back) {
            (_, _) if count == 0 => return None,
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(now), false) => (now + 1) % count,
            (Some(now), true) => (now + count - 1) % count,
        };
        Some(stops[next])
    }

    /// A key was pressed or repeats, while this window has the keyboard.
    pub fn key(&mut self, id: WinId, press: &KeyPress) {
        self.stop_gliding(id);
        self.hide_tip();
        self.mods = press.mods;
        if self.drag.is_some() {
            if press.is(Key::Escape) {
                self.drag_ended();
                self.requests.push(Request::DragOver);
            }
            return;
        }
        if self.menus.first().is_some_and(|menu| menu.helps.is_some()) {
            if self.help_key(press) {
                return;
            }
        } else if self.menus_open() {
            self.menu_key(press);
            return;
        }
        let Some(win) = self.at(id) else { return };
        if press.key == Key::Modifier {
            self.tell_focused(id, &Input::Key(press.clone()));
            return;
        }
        // The control with the keyboard first, then whatever is around it.
        let mut around = self.wins[win]
            .focus
            .and_then(|key| self.wins[win].element(key));
        let mut chain = Vec::new();
        while let Some(element) = around {
            chain.push(element);
            around = self.wins[win].elements[element].parent;
        }
        if self
            .dispatch(win, &chain, |_| Input::Key(press.clone()), Point::default())
            .is_some()
        {
            // Who opens a menu with a key goes on with keys.
            if self.menus_open() {
                self.mark_first();
            }
            return;
        }
        let Some(win) = self.at(id) else { return };
        if !press.repeat && self.use_shortcut(win, press) {
            return;
        }
        self.window_key(win, &chain, press);
    }

    /// Alt went down and came up again, and nothing else happened in between: the way into the menus, and out of them.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn alt_tapped(&mut self, id: WinId) {
        if self.menus_open() {
            self.close_menus();
        } else if let Some(win) = self.at(id) {
            self.open_menu_bar(win);
        }
    }

    /// Opens the first menu of the menu bar, with its first item marked.
    fn open_menu_bar(&mut self, win: usize) {
        let is_title = |element: &crate::layout::Element| {
            let control = element.view.control.as_ref();
            control.is_some_and(|control| control.as_any().is::<crate::controls::MenuTitle>())
        };
        let title = self.wins[win].elements.iter().position(is_title);
        if let Some(title) = title
            && self.open_menu_at(win, title)
        {
            self.mark_first();
        }
    }

    /// Keys that mean the same in every window.
    fn window_key(&mut self, win: usize, chain: &[usize], press: &KeyPress) {
        let id = self.wins[win].id;
        let shift_only = press.mods == Mods::SHIFT;
        match press.key {
            Key::Tab if press.mods.is_none() || shift_only => {
                if let Some(next) = self.next_focus(win, shift_only) {
                    self.focus(win, Some(next), true);
                    self.reveal_whole(win, next);
                }
                return;
            }
            Key::Return if press.mods.is_none() && !press.repeat => {
                if self.use_first(win, |view| view.is_default)
                    || self.tell_focused(id, &Input::Unused(press.clone()))
                {
                    return;
                }
            }
            Key::Escape if press.mods.is_none() && !press.repeat => {
                if !self.use_first(win, |view| view.is_cancel)
                    && !self.tell_focused(id, &Input::Unused(press.clone()))
                {
                    self.tell(win, "", "", What::Cancel);
                }
                return;
            }
            Key::Menu => {
                self.menu_by_key(win, chain);
                return;
            }
            Key::F(10) if shift_only => {
                self.menu_by_key(win, chain);
                return;
            }
            Key::F(10) if press.mods.is_none() => {
                self.open_menu_bar(win);
                return;
            }
            _ => {}
        }
        if press.mods.is_none() && self.scroll_by_key(win, chain, press.key) {
            return;
        }
        if let Some(win) = self.at(id) {
            self.tell(win, "", "", What::Key(press.clone()));
        }
    }

    fn scroll_by_key(&mut self, win: usize, chain: &[usize], key: Key) -> bool {
        let elements = &self.wins[win].elements;
        let around = chain
            .iter()
            .copied()
            .find(|at| elements[*at].scroll.is_some());
        let Some(element) =
            around.or_else(|| elements.iter().position(|element| element.scroll.is_some()))
        else {
            return false;
        };
        // Where everything shows, these keys are free for the app.
        let scrolled = elements[element].scroll;
        let Some(scrolled) = scrolled.filter(|scrolled| scrolled.most().y > 0) else {
            return false;
        };
        let line = px(self.look.size.scroll.step, self.wins[win].scale);
        let page = (scrolled.port.height * 9 / 10).max(1);
        let y = match key {
            Key::Up => scrolled.at.y - line,
            Key::Down => scrolled.at.y + line,
            Key::PageUp => scrolled.at.y - page,
            Key::PageDown => scrolled.at.y + page,
            Key::Home => 0,
            Key::End => i32::MAX,
            _ => return false,
        };
        self.scroll_to(win, element, scrolled.at.x, y);
        true
    }

    fn menu_by_key(&mut self, win: usize, chain: &[usize]) {
        // In a list, the menu belongs to the selected row.
        let elements = &self.wins[win].elements;
        let row = chain.first().and_then(|focus| {
            // Of several, the one the keyboard is at.
            let is_lead = |at: usize| {
                let mut parts = elements[at..elements[at].end].iter();
                parts.any(|part| part.view.lead == Some(true))
            };
            let rows = (*focus..elements[*focus].end).filter(|at| {
                let view = &elements[*at].view;
                view.item.is_some() && view.selected && view.has_menu
            });
            rows.min_by_key(|at| !is_lead(*at))
        });
        let found = row.or_else(|| {
            chain
                .iter()
                .copied()
                .find(|element| elements[*element].view.has_menu)
        });
        if let Some(element) = found {
            let corner = elements[element].rect.origin();
            let rect = hit_of(elements, element).translate(-corner.x, -corner.y);
            self.open_menu(win, element, None, MenuPlace::Below(rect));
            self.mark_first();
        }
    }

    /// Clicks the first control that can be used and fits.
    fn use_first(&mut self, win: usize, fits: impl Fn(&crate::view::View) -> bool) -> bool {
        let found = self.wins[win]
            .elements
            .iter()
            .position(|element| fits(&element.view) && !element.disabled);
        match found {
            Some(element) => {
                self.click(win, element);
                true
            }
            None => false,
        }
    }

    fn use_shortcut(&mut self, win: usize, press: &KeyPress) -> bool {
        let fits = |view: &crate::view::View| {
            view.shortcut
                .is_some_and(|shortcut| shortcut.matches(press))
        };
        if self.use_first(win, fits) {
            return true;
        }
        let item = self.wins[win]
            .elements
            .iter()
            .filter_map(|element| element.view.control.as_ref()?.menu())
            .find_map(|menu| find_item(&menu.items, press));
        let Some(item) = item else { return false };
        // A shortcut of an item that is turned off does nothing, but it isn't free for others.
        if !item.disabled {
            let item = item.clone();
            self.use_item(win, &item, "");
        }
        true
    }

    /// A press and a release in the middle of a control, wherever the pointer is.
    pub(super) fn click(&mut self, win: usize, element: usize) {
        let id = self.wins[win].id;
        let rect = hit_of(&self.wins[win].elements, element);
        let at = Point::new(rect.x + rect.width / 2, rect.y + rect.height / 2);
        let mut chain = vec![element];
        while let Some(parent) = self.wins[win].elements[chain[chain.len() - 1]].parent {
            chain.push(parent);
        }
        let button = MouseButton::Left;
        let taken = self.dispatch(
            win,
            &chain,
            |at| Input::Press {
                button,
                at,
                count: 1,
            },
            at,
        );
        if let Some(taken) = taken
            && let Some(win) = self.at(id)
            && let Some(element) = self.wins[win].element(taken)
        {
            let origin = self.wins[win].elements[element].rect.origin();
            self.dispatch_one(
                win,
                element,
                &Input::Release {
                    button,
                    at: at.offset(-origin.x, -origin.y),
                    inside: true,
                },
            );
        }
    }
}

/// The items that a list or an icon view shows, and where each can be pointed at, in its content.
fn items_in(elements: &[crate::layout::Element], list: usize) -> Vec<(usize, Rect)> {
    let own = &elements[list];
    let (from, at) = own
        .scroll
        .map_or((own.rect.origin(), Point::default()), |scrolled| {
            (scrolled.port.origin(), scrolled.at)
        });
    (list + 1..own.end)
        .filter_map(|element| {
            let item = elements[element].view.item?;
            let hit = hit_of(elements, element);
            Some((item, hit.translate(at.x - from.x, at.y - from.y)))
        })
        .collect()
}

fn can_focus(element: &crate::layout::Element) -> bool {
    !element.disabled
        && element
            .view
            .control
            .as_ref()
            .is_some_and(|control| control.focusable())
}

fn find_item<'a>(items: &'a [MenuItem], press: &KeyPress) -> Option<&'a MenuItem> {
    items.iter().find_map(|item| {
        if item.keys.is_some_and(|keys| keys.matches(press)) {
            Some(item)
        } else {
            find_item(&item.children, press)
        }
    })
}
