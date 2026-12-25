//! Who is in front, and who is active.

use std::collections::BTreeMap;

use super::Wm;
use super::stack::StackId;
use super::window::WindowId;

/// To the workspace next to this one, when they are laid out in rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Wm {
    /// Brings a window to the front and makes it active: a click on it or its tab, or a choice in the Deskbar. A minimized window
    /// comes back, and if it is on another workspace, that one is shown. If a modal dialog of it is open, the dialog becomes
    /// active.
    pub fn activate(&mut self, id: WindowId) {
        if self.here(id).is_some() {
            self.waking = None;
            self.bring(id);
            self.settle();
        }
    }

    /// Makes a window active that others cover, and leaves it behind them. Returns whether it did: there has to be something in
    /// front of it, and nothing else may be in the way, such as a dialog or a minimized stack.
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
        let root = self.root_stack(id).map(|root| root.id);
        above
            .filter(|other| self.root_stack(other.window).map(|root| root.id) != root)
            .any(|other| {
                let mut pieces = other.pieces();
                pieces.any(|piece| own.pieces().any(|own| own.common(piece).is_some()))
            })
    }

    /// A click on the desktop: no window is active, and all stay where they are.
    pub fn activate_desktop(&mut self) {
        self.waking = None;
        self.active = None;
        self.desk = true;
        self.settle();
    }

    /// Puts a window behind all others, together with its stack and dialogs. If it was active, the one in front takes over.
    pub fn send_to_back(&mut self, id: WindowId) {
        if self.here(id).is_none() {
            return;
        }
        let Some(root) = self.root_stack(id).map(|stack| stack.id) else {
            return;
        };
        let family = self.family(root);
        self.order.retain(|stack| !family.contains(stack));
        self.order.splice(0..0, family.iter().copied());
        if self
            .active
            .is_some_and(|active| family.iter().any(|stack| self.is_in(active, *stack)))
        {
            self.active = None;
        }
        self.settle();
    }

    /// Hides a stack with its dialogs, so that only the Deskbar shows it. [`Wm::activate`] brings it back.
    pub fn minimize(&mut self, id: WindowId) {
        if self.here(id).is_some()
            && let Some(stack) = self.root_stack_mut(id)
        {
            stack.minimized = true;
            self.settle();
        }
    }

    /// Minimizes all windows of an app.
    pub fn minimize_app(&mut self, app: &str) {
        for id in self.windows_of(app) {
            if let Some(stack) = self.root_stack_mut(id) {
                stack.minimized = true;
            }
        }
        self.settle();
    }

    /// Brings back all windows of an app that are minimized, and makes the one active that was used last.
    pub fn restore_app(&mut self, app: &str) {
        let windows = self.windows_of(app);
        for id in &windows {
            if let Some(stack) = self.root_stack_mut(*id) {
                stack.minimized = false;
            }
        }
        if let Some(id) = windows.first() {
            self.activate(*id);
        }
    }

    pub fn active(&self) -> Option<WindowId> {
        self.active
    }

    /// The workspace in this direction. There is none beyond the edge.
    pub fn neighbor(&self, direction: Direction) -> Option<u32> {
        let (at, columns) = (self.workspace, self.columns);
        let to = match direction {
            Direction::Left => (!at.is_multiple_of(columns)).then(|| at - 1),
            Direction::Right => ((at + 1) % columns != 0).then_some(at + 1),
            Direction::Up => at.checked_sub(columns),
            Direction::Down => Some(at + columns),
        };
        to.filter(|to| *to < self.workspaces)
    }

    /// All windows, the one used last comes first. This is the order for switching with the keyboard.
    pub fn by_use(&self) -> Vec<WindowId> {
        self.sorted(|_| true)
    }

    /// The windows of an app, the one used last comes first. That one is meant by the name of the app.
    pub fn windows_of(&self, app: &str) -> Vec<WindowId> {
        self.sorted(|name| name == app)
    }

    fn sorted(&self, wanted: impl Fn(&str) -> bool) -> Vec<WindowId> {
        let mut windows: Vec<_> = self
            .windows
            .values()
            .filter(|window| window.here && wanted(&window.app))
            .map(|window| (std::cmp::Reverse(window.used), window.id))
            .collect();
        windows.sort();
        windows.into_iter().map(|(_, id)| id).collect()
    }

    /// Makes a window visible, puts it in front and gives it the focus. A modal dialog of it goes first.
    pub(super) fn bring(&mut self, id: WindowId) {
        let id = self.past_modals(id);
        let lineage: Vec<(WindowId, StackId)> = self
            .lineage(id)
            .map(|window| (window.id, window.stack))
            .collect();
        // From the root to the window itself, so that it ends up in front.
        for (window, stack) in lineage.iter().rev() {
            if self.here(*window).is_some()
                && let Some(stack) = self.stacks.get_mut(stack)
            {
                stack.front = *window;
            }
            self.order.retain(|other| other != stack);
            self.order.push(*stack);
        }
        if let Some(root) = self.root_stack_mut(id) {
            root.minimized = false;
            self.workspace = root.workspace;
        }
        self.focus(id);
    }

    fn focus(&mut self, id: WindowId) {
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
                .filter_map(|stack| self.stacks.get(stack))
                .flat_map(|stack| &stack.windows)
                .filter_map(|id| self.here(*id))
                .find(|window| window.modal && window.parent == Some(at));
            match modal {
                Some(modal) => at = modal.id,
                None => break,
            }
        }
        at
    }

    /// Who takes over when this window closes.
    pub(super) fn after(&self, id: WindowId) -> Option<WindowId> {
        let window = self.here(id)?;
        if let Some(parent) = window.parent
            && self.is_shown(parent)
        {
            return Some(parent);
        }
        self.stacks
            .get(&window.stack)?
            .windows
            .iter()
            .filter(|other| **other != id)
            .filter_map(|other| self.here(*other))
            .max_by_key(|other| other.used)
            .map(|other| other.id)
    }

    /// Puts a new stack behind the active one instead of in front of it.
    pub(super) fn slip_behind(&mut self, stack: StackId) {
        let Some(root) = self
            .active
            .and_then(|active| self.root_stack(active))
            .map(|root| root.id)
            .filter(|root| *root != stack)
        else {
            return;
        };
        self.order.retain(|other| *other != stack);
        let at = self.order.iter().position(|other| *other == root);
        self.order.insert(at.unwrap_or(0), stack);
    }

    /// The stack in front of which this one has to be.
    fn above(&self, stack: StackId) -> Option<StackId> {
        let window = self.stacks.get(&stack)?.windows.first()?;
        let parent = self.windows.get(window)?.parent?;
        Some(self.windows.get(&parent)?.stack)
    }

    /// A stack with the dialogs of all its windows, from the back to the front.
    fn family(&self, root: StackId) -> Vec<StackId> {
        self.order
            .iter()
            .copied()
            .filter(|stack| {
                std::iter::successors(Some(*stack), |stack| self.above(*stack)).last() == Some(root)
            })
            .collect()
    }

    /// Puts every dialog directly in front of its parent. A family is where the member in front is.
    pub(super) fn settle_order(&mut self) {
        // From the front to the back: the first member of a family that comes up says where all of it goes.
        let mut below: BTreeMap<Option<StackId>, Vec<StackId>> = BTreeMap::new();
        let mut placed = std::collections::BTreeSet::new();
        for stack in self.order.iter().rev() {
            let mut at = Some(*stack);
            while let Some(stack) = at
                && placed.insert(stack)
            {
                let above = self.above(stack);
                below.entry(above).or_default().push(stack);
                at = above;
            }
        }
        // Every list starts with the front now. Taking from the end of `open` turns that around.
        let mut order = Vec::with_capacity(self.order.len());
        let mut open = below.remove(&None).unwrap_or_default();
        while let Some(stack) = open.pop() {
            order.push(stack);
            open.extend(below.remove(&Some(stack)).unwrap_or_default());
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
                .filter_map(|stack| self.stacks.get(stack))
                .map(|stack| self.front_of(stack))
                .find(|id| self.is_shown(*id)),
        }
        .map(|id| self.past_modals(id));
        if self.waking.is_some_and(|waking| self.is_shown(waking)) {
            // It is back. From here on it is a window like any other.
            self.waking = None;
        }
        if next != self.active {
            self.active = None;
            if let Some(next) = next {
                self.focus(next);
            }
        }
    }
}
