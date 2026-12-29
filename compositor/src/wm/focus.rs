//! Who is in front, and who is active.

use std::collections::BTreeMap;

use super::Wm;
use super::window::WindowId;

impl Wm {
    /// Brings a window to the front and makes it active: a click on it, or a choice in the taskbar. A minimized window comes
    /// back. If a modal dialog of it is open, the dialog becomes active.
    pub fn activate(&mut self, id: WindowId) {
        if self.here(id).is_some() {
            self.waking = None;
            self.bring(id);
            self.settle();
        }
    }

    /// Makes a window active that others cover, and leaves it behind them. Returns whether it did: there has to be something in
    /// front of it, and nothing else may be in the way, such as a dialog.
    pub fn activate_in_place(&mut self, id: WindowId) -> bool {
        if !self.is_covered(id) || self.past_modals(id) != id {
            return false;
        }
        self.waking = None;
        self.focus(id);
        self.settle();
        true
    }

    /// Whether any other window that isn't its own dialog lies over a part of it. False if it can't be seen at all.
    fn is_covered(&self, id: WindowId) -> bool {
        let drawn = self.drawn();
        let mut above = drawn.iter().skip_while(|drawn| drawn.window != id);
        let Some(own) = above.next() else {
            return false;
        };
        let root = self.root(id);
        above
            .filter(|other| self.root(other.window) != root)
            .any(|other| own.whole().common(other.whole()).is_some())
    }

    /// A click on the desktop: no window is active, and all stay where they are.
    pub fn activate_desktop(&mut self) {
        self.waking = None;
        self.active = None;
        self.desk = true;
        self.settle();
    }

    /// Hides a window with its dialogs, so that only the taskbar shows it. [`Wm::activate`] brings it back.
    pub fn minimize(&mut self, id: WindowId) {
        if self.here(id).is_some()
            && let Some(root) = self.root(id)
            && let Some(window) = self.windows.get_mut(&root)
        {
            window.minimized = true;
            self.settle();
        }
    }

    /// Takes a minimized window back to how it was before, and one that is maximized or on a half to its place.
    pub fn restore_window(&mut self, id: WindowId) {
        if self.is_minimized(id) {
            self.activate(id);
        } else {
            self.set_half(id, None);
            self.set_maximized(id, false);
        }
    }

    /// Minimizes every window, or brings back those that this has minimized before if none is left to see.
    pub fn toggle_desktop(&mut self) {
        self.waking = None;
        let shown: Vec<WindowId> = self
            .windows
            .values()
            .filter(|window| window.parent.is_none() && self.is_shown(window.id))
            .map(|window| window.id)
            .collect();
        if shown.is_empty() {
            let back = std::mem::take(&mut self.set_aside);
            for id in &back {
                if let Some(window) = self.windows.get_mut(id) {
                    window.minimized = false;
                }
            }
            if !back.is_empty() {
                self.desk = false;
            }
        } else {
            let mut aside = std::mem::take(&mut self.set_aside);
            aside.retain(|id| self.is_minimized(*id));
            for id in &shown {
                if let Some(window) = self.windows.get_mut(id) {
                    window.minimized = true;
                }
            }
            aside.extend(shown);
            self.set_aside = aside;
            self.active = None;
            self.desk = true;
        }
        self.settle();
    }

    pub fn active(&self) -> Option<WindowId> {
        self.active
    }

    /// All windows but dialogs, the one used last comes first. This is the order for switching with the keyboard. A window counts
    /// as used when one of its dialogs was.
    pub fn by_use(&self) -> Vec<WindowId> {
        let mut used: BTreeMap<WindowId, u64> = BTreeMap::new();
        for window in self.windows.values() {
            if let Some(root) = self
                .root(window.id)
                .filter(|root| self.here(*root).is_some())
            {
                let last = used.entry(root).or_default();
                *last = window.used.max(*last);
            }
        }
        let mut windows: Vec<_> = used.into_iter().collect();
        windows.sort_by_key(|(id, used)| (std::cmp::Reverse(*used), *id));
        windows.into_iter().map(|(id, _)| id).collect()
    }

    /// The switcher shows one entry for a window and its dialogs. Go back to the one that had the keyboard.
    /// XWayland can give a dialog a parent without telling us the parent can't be used.
    pub(crate) fn switch_target(&self, root: WindowId) -> WindowId {
        let first = self.past_modals(root);
        self.windows
            .values()
            .filter(|window| {
                window.here && self.lineage(window.id).any(|parent| parent.id == first)
            })
            .max_by_key(|window| window.used)
            .map_or(first, |window| window.id)
    }

    /// All windows and their dialogs, the one used last comes first.
    pub fn all_by_use(&self) -> Vec<WindowId> {
        let mut windows: Vec<_> = self
            .windows
            .values()
            .filter(|window| window.here)
            .map(|window| (std::cmp::Reverse(window.used), window.id))
            .collect();
        windows.sort();
        windows.into_iter().map(|(_, id)| id).collect()
    }

    /// The windows of an app, the one used last comes first. That one is meant by the name of the app.
    pub fn windows_of(&self, app: &str) -> Vec<WindowId> {
        let mut windows: Vec<_> = self
            .windows
            .values()
            .filter(|window| window.here && &*window.app == app)
            .map(|window| (std::cmp::Reverse(window.used), window.id))
            .collect();
        windows.sort();
        windows.into_iter().map(|(_, id)| id).collect()
    }

    /// Makes a window visible, puts it in front and gives it the focus. A modal dialog of it goes first.
    pub(super) fn bring(&mut self, id: WindowId) {
        let id = self.past_modals(id);
        let lineage: Vec<WindowId> = self.lineage(id).map(|window| window.id).collect();
        // From the root to the window itself, so that it ends up in front.
        for id in lineage.iter().rev() {
            self.order.retain(|other| other != id);
            self.order.push(*id);
        }
        if let Some(root) = lineage.last().and_then(|root| self.windows.get_mut(root)) {
            root.minimized = false;
        }
        self.focus(id);
    }

    pub(super) fn focus(&mut self, id: WindowId) {
        self.clock += 1;
        self.desk = false;
        if let Some(window) = self.windows.get_mut(&id) {
            window.used = self.clock;
            window.attention = false;
            self.active = Some(id);
        }
    }

    /// The window that can be used in place of this one: itself, or the modal dialog in front of it.
    fn past_modals(&self, id: WindowId) -> WindowId {
        let mut at = id;
        // Dialogs aren't nested deeper than this, so it ends.
        for _ in 0..super::DEEPEST {
            let modal = self
                .order
                .iter()
                .rev()
                .filter_map(|id| self.here(*id))
                .find(|window| window.modal && window.parent == Some(at));
            match modal {
                Some(modal) => at = modal.id,
                None => break,
            }
        }
        at
    }

    /// Puts a new window behind the active one instead of in front of it.
    pub(super) fn slip_behind(&mut self, id: WindowId) {
        let Some(root) = self
            .active
            .and_then(|active| self.root(active))
            .filter(|root| *root != id)
        else {
            return;
        };
        self.order.retain(|other| *other != id);
        let at = self.order.iter().position(|other| *other == root);
        self.order.insert(at.unwrap_or(0), id);
    }

    /// Puts every dialog directly in front of its parent. A family is where the member in front is.
    pub(super) fn settle_order(&mut self) {
        // From the front to the back: the first member of a family that comes up says where all of it goes.
        let mut below: BTreeMap<Option<WindowId>, Vec<WindowId>> = BTreeMap::new();
        let mut placed = std::collections::BTreeSet::new();
        for id in self.order.iter().rev() {
            for window in self.lineage(*id) {
                if !placed.insert(window.id) {
                    break;
                }
                below.entry(window.parent).or_default().push(window.id);
            }
        }
        // Every list starts with the front now. Taking from the end of `open` turns that around.
        let mut order = Vec::with_capacity(self.order.len());
        let mut open = below.remove(&None).unwrap_or_default();
        while let Some(id) = open.pop() {
            order.push(id);
            open.extend(below.remove(&Some(id)).unwrap_or_default());
        }
        self.order = order;
    }

    /// Sees to it that the active window can be seen and used, or finds another one.
    pub(super) fn settle_focus(&mut self) {
        let next = match (self.active, self.waking) {
            _ if self.desk && self.active.is_none() => None,
            (_, Some(waking)) if self.is_shown(waking) => Some(waking),
            (Some(active), _) if self.is_shown(active) => Some(active),
            _ => self
                .order
                .iter()
                .rev()
                .copied()
                .find(|id| self.is_shown(*id)),
        }
        .map(|id| self.past_modals(id));
        if self.waking.is_some_and(|waking| self.is_shown(waking)) {
            // It is back. From here on it is a window like any other.
            self.waking = None;
        }
        if next != self.active {
            self.active = None;
            let used = next
                .and_then(|next| self.windows.get(&next))
                .map(|next| next.used);
            if let Some(next) = next {
                self.focus(next);
            }
            // Until the one that was active is back, another one stands in for it. Nobody has used that one.
            if self.waking.is_some()
                && let Some(window) = next.and_then(|next| self.windows.get_mut(&next))
                && let Some(used) = used
            {
                window.used = used;
            }
        }
    }
}
