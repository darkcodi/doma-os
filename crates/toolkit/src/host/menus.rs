//! Menus: opening, moving through them, choosing.

use std::time::Duration;

use accesskit::Role as Kit;

use super::{Alarm, Content, Host, Mark, OpenMenu, Win, WinId};
use crate::{
    app::{Extent, Kind, MenuItem, MenuKind, WindowSpec},
    control::{Input, MenuPlace, px},
    event::{Key, KeyPress, Mods, MouseButton, What},
    geometry::{Point, Rect},
    memory::Memory,
};

/// So long a line under the pointer waits while that seems to be on its way to a submenu.
const WAITS: Duration = Duration::from_millis(250);
/// Where the pointer goes is told by so many places, and so many logical pixels are between two of them.
const STEPS: usize = 4;
const STEP: f32 = 3.0;

impl Host {
    /// Opens the menu of a control. `items` is `None` if the app knows what is in it.
    pub(super) fn open_menu(
        &mut self,
        win: usize,
        element: usize,
        items: Option<Vec<MenuItem>>,
        place: MenuPlace,
    ) {
        let owner = &self.wins[win];
        let (owner_win, owner_key) = (owner.id, owner.elements[element].key);
        let owner_id = owner.elements[element].view.id.clone();
        let from_app = items.is_none();
        let items = items.unwrap_or_else(|| self.app.menu(&owner.spec.key, &owner_id));
        self.close_menus();
        if items.is_empty() {
            return;
        }
        let Some(win) = self.at(owner_win) else {
            return;
        };
        // The menu of a drop-down opens where its choice is, however long it is.
        let reveal = items.iter().position(|item| item.checked == Some(true));
        let own = &self.wins[win].elements[element];
        let corner = own.rect.origin();
        let is_arrow = |control: &std::rc::Rc<dyn crate::control::Control>| {
            control.as_any().is::<crate::controls::DropButton>()
        };
        let below_field = own.view.control.as_ref().is_some_and(is_arrow);
        let list = below_field || own.view.role == Kit::ComboBox.into();
        let field = own.parent.filter(|_| below_field);
        let anchor = match place {
            // The arrow at the end of a field opens a list below all of it.
            _ if let Some(field) = field => self.wins[win].elements[field].rect,
            MenuPlace::At(at) => Rect::new(corner.x + at.x, corner.y + at.y, 1, 1),
            MenuPlace::Below(part) | MenuPlace::Beside(part) => part.translate(corner.x, corner.y),
        };
        self.add_menu(
            win,
            anchor,
            OpenMenu {
                win: 0,
                items,
                // What is chosen is marked from the start.
                hot: reveal.filter(|_| list),
                reveal,
                owner: owner_win,
                owner_key,
                owner_id,
                from_app,
                list,
                at_pointer: matches!(place, MenuPlace::At(_)),
                by_key: false,
                helps: None,
                more: false,
                trail: Vec::new(),
            },
        );
        self.wins[win].needs(Mark::Paint);
        self.wins[win].tree_changed = true;
    }

    /// `anchor` is in the canvas of the window at `parent`.
    fn add_menu(&mut self, parent: usize, anchor: Rect, mut menu: OpenMenu) {
        let above = &self.wins[parent];
        let (parent_id, scale, key) = (above.id, above.scale, above.spec.key.clone());
        let content = above.content_rect().origin();
        // The list of a drop-down is at least as wide as the drop-down.
        let least = if menu.list {
            anchor.width as f32 / scale
        } else {
            0.0
        };
        let spec = WindowSpec {
            title: String::new(),
            kind: Kind::Popup {
                parent: key.clone(),
                anchor: menu.owner_id.clone(),
            },
            size: Extent::Fit,
            min_size: (least, 0.0),
            resizable: false,
            ..WindowSpec::new(key, "", 0.0, 0.0)
        };
        let mut win = self.new_win(spec, Content::Menu, Memory::default());
        win.scale = scale;
        win.owner = Some(menu.owner);
        win.parent = Some(parent_id);
        win.anchor = anchor.translate(-content.x, -content.y);
        win.active = true;
        menu.win = win.id;
        self.menus.push(menu);
        let id = win.id;
        self.wins.push(win);
        self.requests.push(super::Request::Open(id));
    }

    /// What is in the innermost open menu.
    pub fn open_items(&self) -> Vec<MenuItem> {
        self.menus
            .last()
            .map(|menu| menu.items.clone())
            .unwrap_or_default()
    }

    pub fn menus_open(&self) -> bool {
        !self.menus.is_empty()
    }

    /// The windows of the open menus, the innermost last, and that of a tooltip.
    pub fn menu_windows(&self) -> impl Iterator<Item = WinId> + '_ {
        let tip = self.shown_tip();
        self.menus.iter().map(|menu| menu.win).chain(tip)
    }

    /// The control whose menu is open, if it is in this window.
    pub(super) fn menu_owner(&self, win: WinId) -> Option<&str> {
        self.menus
            .first()
            .filter(|menu| menu.owner == win)
            .map(|menu| menu.owner_id.as_str())
    }

    /// The button that opened the menu which is open, if it did. Another click on it is its own business.
    pub(super) fn menu_button(&self, win: WinId) -> Option<&str> {
        let at_pointer = self.menus.first().is_some_and(|menu| menu.at_pointer);
        self.menu_owner(win).filter(|_| !at_pointer)
    }

    pub fn close_menus(&mut self) {
        self.close_menus_from(0);
    }

    // The list below a field that somebody types in.

    /// Whether this window is such a list. It never holds the keyboard.
    pub fn only_helps(&self, id: WinId) -> bool {
        let menu = self.menus.first();
        menu.is_some_and(|menu| menu.win == id && menu.helps.is_some())
    }

    /// Something was typed, so the app may know what fits. What was marked before is about other words.
    pub(super) fn has_typed(&mut self, win: usize, field: &str) {
        let own = &self.wins[win];
        let focus = own.focus.and_then(|key| own.element(key));
        let helps = focus.is_some_and(|focus| {
            let view = &own.elements[focus].view;
            let control = view.control.as_ref();
            let control =
                control.and_then(|c| c.as_any().downcast_ref::<crate::text_input::Field>());
            view.id == field && control.is_some_and(|control| control.guesses)
        });
        if !helps {
            return;
        }
        self.typing = Some((own.id, field.to_owned()));
        if self.menus.first().is_some_and(|menu| menu.helps.is_some()) {
            self.mark_by_key(0, None);
        }
    }

    /// Nobody types there any more, or wants no help.
    pub(super) fn stop_helping(&mut self) {
        self.typing = None;
        if self.menus.first().is_some_and(|menu| menu.helps.is_some()) {
            self.close_menus();
        }
    }

    /// Opens the list if something fits what is being typed. While it is open, [`Host::refresh_menus`] keeps it up to date.
    pub(super) fn help_typing(&mut self) {
        let Some((id, field)) = self.typing.clone() else {
            return;
        };
        let Some(win) = self.at(id) else {
            return self.stop_helping();
        };
        let own = &self.wins[win];
        let focus = own.focus.and_then(|key| own.element(key));
        let Some(focus) = focus.filter(|at| own.elements[*at].view.id == field && own.active)
        else {
            return self.stop_helping();
        };
        if self.menus_open() {
            return;
        }
        let owner_id = format!("{field}.guess");
        let items = self.app.menu(&own.spec.key, &owner_id);
        // The list is as wide as the whole field, with its icon and its arrow.
        let Some(whole) = own.elements[focus].parent.filter(|_| !items.is_empty()) else {
            return;
        };
        let (anchor, owner_key) = (own.elements[whole].rect, own.elements[whole].key);
        self.add_menu(
            win,
            anchor,
            OpenMenu {
                win: 0,
                items,
                hot: None,
                reveal: None,
                owner: id,
                owner_key,
                owner_id,
                from_app: true,
                list: true,
                at_pointer: false,
                by_key: false,
                helps: Some(field),
                more: false,
                trail: Vec::new(),
            },
        );
    }

    /// A key while the list is open. False if it is for the field.
    pub(super) fn help_key(&mut self, press: &KeyPress) -> bool {
        let menu = &self.menus[0];
        let (owner, Some(field)) = (menu.owner, menu.helps.clone()) else {
            return false;
        };
        // What lies under a pointer that nobody moves isn't chosen.
        let marked = menu.hot.filter(|_| menu.by_key);
        match press.key {
            _ if !press.mods.is_none() => false,
            Key::Up | Key::Down => {
                self.menu_key(press);
                true
            }
            Key::Escape => {
                self.stop_helping();
                true
            }
            Key::Return => {
                let used = marked.filter(|_| !press.repeat);
                if let Some(item) = used {
                    self.choose(0, item);
                }
                self.stop_helping();
                used.is_some()
            }
            Key::Tab => {
                let first = menu.items.iter().position(MenuItem::can_be_chosen);
                let item = marked.or(first).map(|item| menu.items[item].id.clone());
                if let (Some(item), Some(win)) = (item, self.at(owner)) {
                    self.mark_by_key(0, None);
                    if let Some(key) = self.wins[win].focus {
                        crate::text_input::will_complete(&mut self.wins[win].memory, key);
                    }
                    self.tell(win, &field, "", What::Complete(item));
                }
                true
            }
            _ => false,
        }
    }

    /// Closes the menu at this depth and all that hang on it, the innermost first.
    pub(super) fn close_menus_from(&mut self, depth: usize) {
        let mut owner = None;
        while self.menus.len() > depth {
            let Some(menu) = self.menus.pop() else { break };
            if self.menus.is_empty() {
                owner = Some((menu.owner, menu.owner_key));
            }
            self.close(menu.win);
        }
        if let Some((win, key)) = owner
            && let Some(at) = self.at(win)
        {
            self.wins[at].needs(Mark::Paint);
            self.wins[at].tree_changed = true;
            if let Some(element) = self.wins[at].element(key) {
                self.dispatch_one(at, element, &Input::MenuClosed);
            }
        }
    }

    /// The compositor closed a menu, because something else was clicked.
    pub fn menu_gone(&mut self, id: WinId) {
        if let Some(depth) = self.menus.iter().position(|menu| menu.win == id) {
            self.close_menus_from(depth);
        } else if self.tip_loses(id) {
            // Nobody has to know.
        } else if let Some(at) = self.at(id) {
            self.tell(at, "", "", What::Close);
        }
    }

    /// Asks the app again what is in an open menu, and in those that hang on it.
    pub(super) fn refresh_menus(&mut self) {
        let Some(menu) = self.menus.first().filter(|menu| menu.from_app) else {
            return;
        };
        let Some(owner) = self.win(menu.owner) else {
            return;
        };
        let mut items = self.app.menu(&owner.spec.key, &menu.owner_id);
        for depth in 0.. {
            // The line that this menu hangs on is gone, or has nothing behind it any more.
            if items.is_empty() {
                return self.close_menus_from(depth);
            }
            let more = self.menus.get(depth + 1).is_some_and(|next| next.more);
            let Some(menu) = self.menus.get_mut(depth) else {
                return;
            };
            if items == menu.items {
                return;
            }
            let marked = menu.hot.and_then(|hot| menu.items.get(hot));
            menu.hot = marked.and_then(|marked| items.iter().position(|item| item.id == marked.id));
            let below = menu.hot.map(|hot| match more {
                true => items[hot].more.clone(),
                false => items[hot].children.clone(),
            });
            menu.items = items;
            items = below.unwrap_or_default();
            let win = menu.win;
            if let Some(at) = self.at(win) {
                self.wins[at].needs(Mark::State);
            }
        }
    }

    pub(super) fn menu_depth(&self, win: WinId) -> Option<usize> {
        self.menus.iter().position(|menu| menu.win == win)
    }

    /// The item at this place of a menu's canvas.
    fn item_at(&self, depth: usize, at: Point) -> Option<usize> {
        let win = self.win(self.menus.get(depth)?.win)?;
        // The menu itself is the first element, and its lines follow in their order.
        win.elements
            .iter()
            .skip(1)
            .position(|line| line.rect.intersect(line.clip).contains(at))
    }

    fn set_hot(&mut self, depth: usize, hot: Option<usize>) {
        self.menus[depth].by_key = false;
        if self.menus[depth].hot != hot {
            self.menus[depth].hot = hot;
            let win = self.menus[depth].win;
            if let Some(at) = self.at(win) {
                self.wins[at].needs(Mark::State);
            }
        }
    }

    /// What the keyboard marks also has to show. What the pointer marks does so anyway.
    fn mark_by_key(&mut self, depth: usize, hot: Option<usize>) {
        self.menus[depth].reveal = hot;
        self.set_hot(depth, hot);
        self.menus[depth].by_key = hot.is_some();
    }

    pub(super) fn menu_moved(&mut self, depth: usize, at: Point) {
        let item = self
            .item_at(depth, at)
            .filter(|item| self.menus[depth].items[*item].can_be_chosen());
        let stays = item.is_none() && self.menus[depth].list;
        if stays || item == self.menus[depth].hot && self.menus.len() > depth + 1 {
            self.follow_pointer(depth, at);
            return;
        }
        if self.is_on_the_way(depth, at) {
            self.follow_pointer(depth, at);
            self.alarm(WAITS, Alarm::Menu(self.menus[depth].win));
            return;
        }
        self.menus[depth].trail = vec![at];
        self.set_hot(depth, item);
        self.close_menus_from(depth + 1);
        if let Some(item) = item {
            self.open_submenu(depth, item);
        }
    }

    /// The pointer goes over other lines on its way to the submenu that is open: from the line it hangs on, straight to
    /// anywhere in it. These lines have to wait then, or nobody would get to the lower ones of a submenu.
    fn is_on_the_way(&self, depth: usize, at: Point) -> bool {
        let menu = &self.menus[depth];
        let next = self
            .menus
            .get(depth + 1)
            .and_then(|next| self.win(next.win));
        let (Some(next), Some(own), Some(from)) = (next, self.win(menu.win), menu.trail.first())
        else {
            return false;
        };
        let place = Rect::from_size(next.content_size());
        let place = place.translate(own.corner().x, own.corner().y);
        let place = place.translate(next.shown_at.x, next.shown_at.y);
        let edge = if place.x >= from.x {
            place.x
        } else {
            place.right()
        };
        let (gone, far) = (at.x - from.x, edge - from.x);
        // The other way, or not sideways at all.
        if gone.signum() * far.signum() <= 0 {
            return false;
        }
        let there = from.y as f32 + (at.y - from.y) as f32 * far as f32 / gone as f32;
        // Nobody aims at a pixel.
        let about = self.menu_px(depth, self.look.size.menu.app_item) as f32;
        there > place.y as f32 - about && there < place.bottom() as f32 + about
    }

    fn follow_pointer(&mut self, depth: usize, at: Point) {
        let step = self.menu_px(depth, STEP);
        let trail = &mut self.menus[depth].trail;
        let is_far = |last: &Point| (at.x - last.x).abs() + (at.y - last.y).abs() >= step;
        if trail.last().is_none_or(is_far) {
            trail.push(at);
            if trail.len() > STEPS {
                trail.remove(0);
            }
        }
    }

    /// The pointer hasn't moved for a while. If it is still over another line, it means that one.
    pub(super) fn menu_waited(&mut self, id: WinId) {
        let (Some(depth), Some(win)) = (self.menu_depth(id), self.win(id)) else {
            return;
        };
        if let Some(at) = win.pointer {
            self.menus[depth].trail.clear();
            self.menu_moved(depth, at);
        }
    }

    pub(super) fn menu_left(&mut self, depth: usize) {
        self.menus[depth].trail.clear();
        // On the way to a submenu, the line it belongs to stays marked.
        if self.menus.len() == depth + 1 && !self.menus[depth].list {
            self.set_hot(depth, None);
        }
    }

    pub(super) fn menu_released(&mut self, depth: usize, at: Point, button: MouseButton) {
        let Some(item) = self.item_at(depth, at) else {
            return;
        };
        let about_it = button == MouseButton::Right && self.open_more(depth, item, Some(at));
        if !about_it {
            self.choose(depth, item);
        }
    }

    fn open_submenu(&mut self, depth: usize, item: usize) -> bool {
        let menu = &self.menus[depth];
        let items = menu.items[item].children.clone();
        let Some(own) = self.line_of(depth, item) else {
            return false;
        };
        // Its first line stands beside this one, so its edge is a little higher.
        let edge = self.menu_px(depth, self.look.size.menu.padding);
        let anchor = Rect::new(own.x, own.y - edge, own.width, own.height + edge);
        self.open_from(depth, items, anchor, false)
    }

    /// Opens what a right-click on a line is for, at the pointer or below the line's icon. False if there is nothing.
    fn open_more(&mut self, depth: usize, item: usize, at: Option<Point>) -> bool {
        let line = &self.menus[depth].items[item];
        let items = line.more.clone();
        let Some(own) = self.line_of(depth, item) else {
            return false;
        };
        if items.is_empty() || !line.can_be_chosen() {
            return false;
        }
        self.close_menus_from(depth + 1);
        self.set_hot(depth, Some(item));
        let below = own.x + self.menu_px(depth, self.look.size.menu.app_mark);
        let at = at.unwrap_or(Point::new(below, own.bottom() - 1));
        self.open_from(depth, items, Rect::new(at.x, at.y, 1, 1), true)
    }

    fn menu_px(&self, depth: usize, length: f32) -> i32 {
        let scale = self.win(self.menus[depth].win).map_or(1.0, |win| win.scale);
        px(length, scale)
    }

    /// Where a line of an open menu is, in the canvas of the menu.
    fn line_of(&self, depth: usize, item: usize) -> Option<Rect> {
        let win = self.win(self.menus[depth].win)?;
        win.elements.get(item + 1).map(|line| line.rect)
    }

    /// Opens a menu that hangs on this one, at a place in its canvas.
    fn open_from(&mut self, depth: usize, items: Vec<MenuItem>, anchor: Rect, more: bool) -> bool {
        let menu = &self.menus[depth];
        let (owner, owner_key, owner_id) = (menu.owner, menu.owner_key, menu.owner_id.clone());
        let Some(parent) = self.at(menu.win).filter(|_| !items.is_empty()) else {
            return false;
        };
        self.add_menu(
            parent,
            anchor,
            OpenMenu {
                win: 0,
                items,
                hot: None,
                reveal: None,
                owner,
                owner_key,
                owner_id,
                from_app: false,
                list: false,
                at_pointer: false,
                by_key: false,
                helps: None,
                more,
                trail: Vec::new(),
            },
        );
        true
    }

    /// Uses an item: tells the app, or opens the menu behind it.
    pub(super) fn choose(&mut self, depth: usize, item: usize) {
        let menu = &self.menus[depth];
        let Some(chosen) = menu.items.get(item).filter(|item| item.can_be_chosen()) else {
            return;
        };
        if !chosen.children.is_empty() {
            // The pointer has opened it already on its way here.
            if menu.hot == Some(item) && self.menus.len() > depth + 1 {
                return;
            }
            self.close_menus_from(depth + 1);
            self.set_hot(depth, Some(item));
            self.open_submenu(depth, item);
            return;
        }
        let chosen = chosen.clone();
        let (owner, owner_id, owner_key) = (menu.owner, menu.owner_id.clone(), menu.owner_key);
        // A menu bar is only a place to find commands. What they work on is the app's business.
        let from_bar = !menu.from_app
            && self.win(owner).is_some_and(|win| {
                win.element(menu.owner_key).is_some_and(|element| {
                    let control = &win.elements[element].view.control;
                    control
                        .as_ref()
                        .is_some_and(|control| control.menu().is_some())
                })
            });
        self.close_menus();
        // A drop-down makes its own choice of it.
        if depth == 0
            && let Some(at) = self.at(owner)
            && let Some(element) = self.wins[at].element(owner_key)
            && self.dispatch_one(at, element, &Input::Chosen(item))
        {
            return;
        }
        if let Some(at) = self.at(owner) {
            let target = if from_bar { "" } else { &owner_id };
            self.use_item(at, &chosen, target);
        }
    }

    /// The menu with a stripe.
    fn is_main_menu(&self) -> bool {
        self.menus.first().is_some_and(|menu| {
            let first = menu.items.first();
            first.is_some_and(|item| item.kind == MenuKind::Stripe)
        })
    }

    /// A key while a menu is open. Nothing else gets keys then.
    pub(super) fn menu_key(&mut self, press: &KeyPress) {
        let Some(depth) = self.menus.len().checked_sub(1) else {
            return;
        };
        let menu = &self.menus[depth];
        let choices: Vec<usize> = (0..menu.items.len())
            .filter(|item| menu.items[*item].can_be_chosen())
            .collect();
        let at = menu
            .hot
            .and_then(|hot| choices.iter().position(|item| *item == hot));
        let count = choices.len();
        let next = match press.key {
            Key::Escape => {
                self.close_menus_from(depth);
                return;
            }
            // A menu goes round, and a list ends.
            Key::Down if count > 0 => Some(match at {
                Some(at) if menu.list => (at + 1).min(count - 1),
                Some(at) => (at + 1) % count,
                None => 0,
            }),
            Key::Up if count > 0 => Some(match at {
                Some(at) if menu.list => at.saturating_sub(1),
                Some(at) => (at + count - 1) % count,
                None => count - 1,
            }),
            Key::Home if count > 0 => Some(0),
            Key::End if count > 0 => Some(count - 1),
            Key::Return | Key::Char(' ') if !press.repeat => {
                if let Some(at) = at {
                    self.choose(depth, choices[at]);
                    self.mark_first();
                }
                return;
            }
            Key::Right => {
                if let Some(at) = at
                    && self.open_submenu(depth, choices[at])
                {
                    self.mark_first();
                } else {
                    self.key_to_owner(press);
                }
                return;
            }
            key if key == Key::Menu || key == Key::F(10) && press.mods == Mods::SHIFT => {
                if let Some(at) = at
                    && self.open_more(depth, choices[at], None)
                {
                    self.mark_first();
                }
                return;
            }
            Key::Left => {
                if depth > 0 {
                    self.close_menus_from(depth);
                } else {
                    self.key_to_owner(press);
                }
                return;
            }
            // In the main menu, typing means searching. The app hears the letter and opens Search with it.
            Key::Char(letter)
                if letter != ' ' && !press.mods.is_command() && self.is_main_menu() =>
            {
                let menu = &self.menus[0];
                let (owner, id) = (menu.owner, menu.owner_id.clone());
                self.close_menus();
                if let Some(at) = self.at(owner) {
                    self.tell(at, &id, "", What::Key(press.clone()));
                }
                return;
            }
            Key::Char(letter) if !press.mods.is_command() => {
                let starts = |item: &usize| {
                    let text = &self.menus[depth].items[*item].text;
                    text.chars()
                        .next()
                        .is_some_and(|first| first.to_lowercase().eq(letter.to_lowercase()))
                };
                let from = at.map_or(0, |at| at + 1);
                (0..count)
                    .map(|step| (from + step) % count)
                    .find(|at| starts(&choices[*at]))
            }
            _ => None,
        };
        if let Some(next) = next {
            self.mark_by_key(depth, Some(choices[next]));
        }
    }

    /// The first item of the innermost menu, after it was opened by a key.
    pub(super) fn mark_first(&mut self) {
        if let Some(depth) = self.menus.len().checked_sub(1)
            && self.menus[depth].hot.is_none()
        {
            let items = &self.menus[depth].items;
            let first = items.iter().position(MenuItem::can_be_chosen);
            self.mark_by_key(depth, first);
        }
    }

    /// Left and right go to the neighbor in a menu bar.
    fn key_to_owner(&mut self, press: &KeyPress) {
        let Some(menu) = self.menus.first() else {
            return;
        };
        let (win, key) = (menu.owner, menu.owner_key);
        if let Some(at) = self.at(win)
            && let Some(element) = self.wins[at].element(key)
        {
            self.dispatch_one(at, element, &Input::Key(press.clone()));
            self.mark_first();
        }
    }

    /// The menu of a control as it is now, in the state it would open in. For the tree.
    pub(super) fn menus_of(&self, win: WinId) -> impl Iterator<Item = (&OpenMenu, &Win)> + '_ {
        self.menus
            .iter()
            .filter(move |menu| menu.owner == win)
            .filter_map(|menu| Some((menu, self.win(menu.win)?)))
    }
}
