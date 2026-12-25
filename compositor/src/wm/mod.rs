//! Windows, stacks, workspaces and displays: who is where, who is in front and who is active. No Wayland, no drawing, no clock.
//!
//! # How it is used
//!
//! 1. Tell [`Wm`] what happened: an app opened a window ([`Wm::open`]), it drew another size ([`Wm::committed`]), a person
//!    clicked ([`Wm::hit`], then [`Wm::activate`] or [`Wm::begin_move`]), a display is gone ([`Wm::set_displays`]).
//! 2. Once per turn of the loop, take what came out of it with [`Wm::take_changes`]: which windows appeared, went, moved or
//!    changed, what to tell the apps, and which parts of the screen look different. Two changes that cancel each other out
//!    leave nothing.
//! 3. Lay out the frame of every stack in [`Changes::frames`] and report its sizes with [`Wm::set_frame`]. Then take the
//!    changes once more, because a wider border can move something.
//! 4. Draw [`Wm::drawn`], from the back to the front.
//!
//! An ID whose window is gone changes nothing: an app may close a window at any moment, also while a click on it is on its way.
//!
//! # The rules
//!
//! - **Every window is in a stack**, usually alone. A stack has one place, one frame and one window in front. The others are
//!   tabs. Moving, resizing, zooming and minimizing concern the whole stack, as in Haiku.
//! - **A dialog belongs to its parent.** It is directly in front of it, on its workspace, and visible only while the parent is.
//!   While a modal dialog is open, its parent can't become active: the dialog does instead.
//! - **At most one window is active.** It is in front in its stack and visible. If it goes away, the next one takes over: the
//!   parent of a dialog, else the window that was used last in the same stack, else the one in front. No window is active only
//!   if there is none, or after a click on the desktop.
//! - **A window has a spot on a display**, and its place on the screen follows from that and the displays that are there. When a
//!   display goes, its windows move to another one, and when it comes back, so do they, unless somebody moved them.
//! - **Part of the tab stays within reach** on some display, whatever happens.
//! - **There is one set of workspaces** for all displays together.

mod changes;
mod check;
mod display;
mod drag;
mod focus;
mod geometry;
mod place;
mod remember;
mod saved;
mod stack;
mod view;
mod window;

use std::collections::BTreeMap;
use std::sync::Arc;

pub use changes::Changes;
pub use display::{Display, Spot};
pub use drag::Take;
pub use focus::Direction;
pub use geometry::{Edges, Insets, Point, Rect, Size};
pub use remember::{SavedPlace, SavedPlaces};
pub use saved::{SavedSpot, SavedStack, SavedWindow, SavedWindows};
pub use stack::{Drawn, Drop, Frame, StackId, StackInfo, Tab};
pub use window::{Ask, Hints, Hit, Info, NewWindow, Part, WindowId};

use changes::Seen;
use display::Layout;
use drag::Drag;
use remember::Places;
use stack::{Limits, Stack, Zoom};
use window::{Fullscreen, Window};

/// As in Haiku.
const WORKSPACES: u32 = 4;
const MOST_WORKSPACES: u32 = 32;

/// A dialog can have dialogs of its own, but no app needs more levels than this. Deeper ones become siblings.
const DEEPEST: usize = 16;

/// Why something can't be done, in words for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("This window is closed already.")]
    Gone,
    #[error("A dialog stays with its window and can't be stacked. Stack the window it belongs to.")]
    Dialog,
    #[error("These windows are in one stack already.")]
    Same,
    #[error("There is no such workspace.")]
    NoWorkspace,
    #[error("This display isn't connected.")]
    NoDisplay,
}

/// All windows of a session.
#[derive(Debug, Clone)]
pub struct Wm {
    windows: BTreeMap<WindowId, Window>,
    stacks: BTreeMap<StackId, Stack>,
    /// All stacks, from the back to the front. The stacks of a window and its dialogs are always next to each other.
    order: Vec<StackId>,
    active: Option<WindowId>,
    /// The owner clicked the desktop. No window is active until one is picked or opened.
    desk: bool,
    /// After a restart: the window that was active and gets the focus when it is back, unless the owner picks another one.
    waking: Option<WindowId>,
    workspace: u32,
    workspaces: u32,
    columns: u32,
    layout: Layout,
    places: Places,
    /// The frame of a window that is alone, without its tab. Used until its own is reported.
    usual: Frame,
    usual_tab: Rect,
    drag: Option<Drag>,
    next_window: u64,
    next_stack: u64,
    clock: u64,
    seen: Seen,
    touched: bool,
}

impl Default for Wm {
    fn default() -> Self {
        Wm {
            windows: BTreeMap::new(),
            stacks: BTreeMap::new(),
            order: Vec::new(),
            active: None,
            desk: false,
            waking: None,
            workspace: 0,
            workspaces: WORKSPACES,
            columns: 2,
            layout: Layout::default(),
            places: Places::default(),
            usual: Frame::default(),
            usual_tab: Rect::default(),
            drag: None,
            next_window: 1,
            next_stack: 1,
            clock: 0,
            seen: Seen::default(),
            touched: true,
        }
    }
}

/// Opening, closing and what an app says.
impl Wm {
    pub fn new() -> Self {
        Self::default()
    }

    /// What to tell an app before its window has a picture, so that the first picture already has the right size. `new.size` can
    /// be empty. Nothing is opened yet.
    pub fn first_ask(&self, new: &NewWindow) -> Ask {
        let mut trial = self.clone();
        let id = trial.open(new.clone());
        trial.ask(id).unwrap_or_default()
    }

    /// Opens a window, usually when its first picture is there. It comes to the front and becomes active, unless
    /// [`NewWindow::quiet`] says otherwise. A dialog of a window that isn't visible is always quiet: it mustn't pull its parent
    /// from another workspace.
    ///
    /// If the desktop was replaced, a window of the same app with the same key takes its old place in its old stack.
    pub fn open(&mut self, new: NewWindow) -> WindowId {
        let app: Arc<str> = new.app.into();
        let key: Option<Arc<str>> = new.key.map(Into::into);
        let title: Arc<str> = new.title.into();
        let parent = new.parent.filter(|parent| self.here(*parent).is_some());
        let fullscreen = new.fullscreen.then_some(Fullscreen { display: None });
        let told = Ask {
            size: (!new.size.is_empty()).then(|| new.size.limited()),
            ..Ask::default()
        };

        if let Some(id) = self.expected(&app, &key, new.number, &title) {
            if let Some(window) = self.windows.get_mut(&id) {
                window.title = title;
                window.number = new.number;
                window.pid = new.pid;
                window.hints = new.hints.sensible();
                window.size = new.size.limited();
                window.told = told;
                window.here = true;
            }
            if parent.is_some() {
                self.adopt(id, parent);
            }
            if let Some(stack) = self.stack_of(id)
                && stack.spot.size.is_empty()
                && stack.zoom.is_none()
            {
                // The saved state didn't say where it was.
                let stack = stack.id;
                let spot = Spot {
                    size: new.size.limited(),
                    ..Spot::default()
                };
                self.place(stack, spot);
                self.find_place(stack, new.display.as_deref());
            }
            self.settle();
            return id;
        }

        let id = WindowId(self.next_window);
        self.next_window += 1;
        self.clock += 1;
        self.windows.insert(
            id,
            Window {
                id,
                app: app.clone(),
                key: key.clone(),
                number: new.number,
                title,
                pid: new.pid,
                parent: None,
                modal: new.modal,
                hints: new.hints.sensible(),
                size: new.size.limited(),
                unanswered: false,
                told,
                fullscreen,
                attention: false,
                here: true,
                stack: StackId(0),
                used: self.clock,
            },
        );
        let stack = self.new_stack(id, self.workspace, Spot::default());
        self.adopt(id, parent);

        let remembered = match self.windows[&id].parent {
            Some(_) => None,
            None if new.beside.is_some() => None,
            None => self.places.get(&app, &key).cloned(),
        };
        let mut spot = Spot {
            size: new.size.limited(),
            ..Spot::default()
        };
        let mut zoomed = new.zoomed;
        if let Some(place) = remembered {
            zoomed |= place.zoomed;
            // An app that fills the display has drawn in that size, which isn't the one to go back to.
            let size = if new.size.is_empty() || zoomed || new.fullscreen {
                place.spot.size
            } else {
                spot.size
            };
            spot = Spot { size, ..place.spot };
            self.place(stack, spot);
            if key.is_none() {
                self.step_aside(stack);
            }
        } else {
            if zoomed || new.fullscreen {
                spot.size = Size::default();
            }
            self.place(stack, spot);
            match new.beside.and_then(|other| self.stack_of(other)) {
                Some(other) => {
                    let other = self.outer(other);
                    let room = self.layout.showing(other).usable();
                    let size = self.new_size(&self.stacks[&stack], room);
                    self.settle_in(stack, place::next_to(size, other, room));
                }
                None => self.find_place(stack, new.display.as_deref()),
            }
        }
        if zoomed && let Some(stack) = self.stacks.get_mut(&stack) {
            stack.zoom = Some(Zoom {
                fit: new.hints.sensible().fit,
                moved: None,
            });
        }

        let parent_hidden = self.windows[&id]
            .parent
            .is_some_and(|parent| !self.is_shown(parent));
        if new.quiet || parent_hidden {
            self.windows
                .entry(id)
                .and_modify(|window| window.attention = true);
            self.slip_behind(stack);
        } else {
            self.waking = None;
            self.bring(id);
        }
        self.settle();
        id
    }

    /// The window is gone. Its dialogs go on as dialogs of its parent, or as windows of their own.
    pub fn close(&mut self, id: WindowId) {
        if self.here(id).is_none() {
            return;
        }
        self.remember(id);
        let next = (self.active == Some(id)).then(|| self.after(id)).flatten();
        self.remove(id);
        if let Some(next) = next {
            self.bring(next);
        }
        self.settle();
    }

    /// The app has drawn its content in this size. Call it for every picture. `up_to_date` says that the app had acknowledged
    /// the latest [`Ask`] by then. Without that, the size is only what an app that is a little late has just drawn.
    pub fn committed(&mut self, id: WindowId, size: Size, up_to_date: bool) {
        let size = size.limited();
        let resizing = self.drag.as_ref().is_some_and(|drag| {
            drag.resizes()
                && self
                    .here(id)
                    .is_some_and(|w| self.is_in(drag.window, w.stack))
        });
        let Some(window) = self.windows.get_mut(&id).filter(|window| window.here) else {
            return;
        };
        let before = window.size;
        if size == before && !(window.unanswered && up_to_date) {
            return;
        }
        window.size = size;
        let answered = up_to_date && std::mem::take(&mut window.unanswered);
        let own_wish = up_to_date && !answered && !resizing;
        let (stack, fullscreen) = (window.stack, window.fullscreen.is_some());
        let Some(state) = self.stacks.get(&stack) else {
            return;
        };
        let in_front = self.front_of(state) == id;
        if in_front && !fullscreen && state.zoom.is_none() && up_to_date && !resizing {
            if state.spot.size.is_empty() {
                // It was asked to choose a size, and here it is.
                let spot = Spot {
                    size,
                    ..Spot::default()
                };
                self.place(stack, spot);
                self.find_place(stack, None);
                self.knows_size(id);
            } else {
                self.let_go(stack);
                if own_wish {
                    if let Some(state) = self.stacks.get_mut(&stack) {
                        state.spot.size = size;
                    }
                    self.knows_size(id);
                    self.center(stack);
                }
            }
        }
        self.settle();
    }

    pub fn set_title(&mut self, id: WindowId, title: &str) {
        self.with(id, |window| {
            let other = &*window.title != title;
            if other {
                window.title = title.into();
            }
            other
        });
    }

    /// The app has another name than it had when the window opened.
    pub fn set_app(&mut self, id: WindowId, app: &str) {
        self.with(id, |window| {
            let other = &*window.app != app;
            if other {
                window.app = app.into();
            }
            other
        });
    }

    /// The window shows something else now, such as another folder. From now on, its place is remembered for that.
    pub fn set_key(&mut self, id: WindowId, key: Option<&str>) {
        self.with(id, |window| {
            let other = window.key.as_deref() != key;
            if other {
                window.key = key.map(Into::into);
            }
            other
        });
    }

    /// A folder was renamed or moved. Its place goes along, together with those of all folders in it.
    pub fn rename_key(&mut self, app: &str, from: &str, to: &str) {
        self.places.rename(app, from, to);
        for window in self.windows.values_mut() {
            if &*window.app == app
                && let Some(key) = &window.key
                && let Some(key) = remember::renamed(key, from, to)
            {
                window.key = Some(key.into());
            }
        }
        self.settle();
    }

    pub fn set_hints(&mut self, id: WindowId, hints: Hints) {
        self.with(id, |window| replace(&mut window.hints, hints.sensible()));
    }

    /// Makes it a dialog of another window, or a window of its own. Circles are ignored.
    pub fn set_parent(&mut self, id: WindowId, parent: Option<WindowId>) {
        if self.here(id).is_none() || parent.is_some_and(|parent| self.here(parent).is_none()) {
            return;
        }
        self.adopt(id, parent);
        self.settle();
    }

    pub fn set_modal(&mut self, id: WindowId, modal: bool) {
        self.with(id, |window| replace(&mut window.modal, modal));
    }

    /// The app wants its window to be looked at, but nobody asked for it. It is only marked. Being active clears the mark.
    pub fn want_attention(&mut self, id: WindowId) {
        let active = self.active;
        self.with(id, |window| {
            replace(&mut window.attention, active != Some(id))
        });
    }

    /// Apps repeat themselves, some of them with every picture. `change` says whether something is different, and only then
    /// there is anything to do.
    fn with(&mut self, id: WindowId, change: impl FnOnce(&mut Window) -> bool) {
        if let Some(window) = self.windows.get_mut(&id).filter(|window| window.here)
            && change(window)
        {
            self.settle();
        }
    }
}

/// Stacks.
impl Wm {
    /// Puts a window into the stack of another one. It takes over place and size of that stack and becomes active. `index` is
    /// the tab it goes before. Without one, it goes last.
    pub fn stack(
        &mut self,
        id: WindowId,
        onto: WindowId,
        index: Option<usize>,
    ) -> Result<(), Refusal> {
        let window = self.here(id).ok_or(Refusal::Gone)?;
        let onto = self.here(onto).ok_or(Refusal::Gone)?;
        if window.parent.is_some() || onto.parent.is_some() {
            return Err(Refusal::Dialog);
        }
        if window.stack == onto.stack {
            return Err(Refusal::Same);
        }
        let onto = onto.stack;
        self.join(&[id], onto, index.unwrap_or(usize::MAX));
        self.waking = None;
        self.bring(id);
        self.settle();
        Ok(())
    }

    /// Takes a window out of its stack. It opens next to it in the same size and becomes active.
    pub fn unstack(&mut self, id: WindowId) {
        let Some((stack, alone)) = self
            .here(id)
            .and_then(|window| self.stacks.get(&window.stack))
            .map(|stack| (stack.id, stack.windows.len() == 1))
        else {
            return;
        };
        if alone {
            return;
        }
        let new = self.split(id, stack);
        self.step_aside(new);
        self.waking = None;
        self.bring(id);
        self.settle();
    }

    /// Puts the tab in another place in its stack. `index` is where it is afterwards.
    pub fn move_tab(&mut self, id: WindowId, index: usize) {
        if let Some(window) = self.here(id)
            && let Some(stack) = self.stacks.get_mut(&window.stack.clone())
        {
            stack.windows.retain(|other| *other != id);
            let index = index.min(stack.windows.len());
            stack.windows.insert(index, id);
            self.settle();
        }
    }

    /// The sizes of the frame around a stack, after it was laid out.
    pub fn set_frame(&mut self, stack: StackId, frame: Frame) {
        if let Some(stack) = self.stacks.get_mut(&stack) {
            stack.frame = frame.limited();
            self.settle();
        }
    }

    /// The frame that a window has until its own is reported. New windows are placed so that it fits on the display. `tab` is the
    /// tab of a window that is alone, and `frame` has none.
    pub fn set_usual_frame(&mut self, frame: Frame, tab: Rect) {
        self.usual = Frame {
            tabs: Vec::new(),
            ..frame.limited()
        };
        self.usual_tab = tab.limited();
        self.settle();
    }

    /// A stack of its own for this window. It goes to the front.
    fn new_stack(&mut self, window: WindowId, workspace: u32, spot: Spot) -> StackId {
        let id = StackId(self.next_stack);
        self.next_stack += 1;
        self.stacks.insert(
            id,
            Stack {
                id,
                windows: vec![window],
                front: window,
                workspace,
                minimized: false,
                spot,
                zoom: None,
                hold_right: false,
                hold_bottom: false,
                centered: false,
                slide: 0,
                frame: Frame {
                    tabs: vec![(window, self.usual_tab)],
                    ..self.usual.clone()
                },
            },
        );
        self.order.push(id);
        if let Some(window) = self.windows.get_mut(&window) {
            window.stack = id;
        }
        id
    }

    /// Takes a window out of a stack that has others. The new stack is on the same spot.
    fn split(&mut self, id: WindowId, from: StackId) -> StackId {
        let (workspace, minimized, spot, zoom) = match self.stacks.get(&from) {
            Some(stack) => (
                stack.workspace,
                stack.minimized,
                stack.spot.clone(),
                stack.zoom.clone(),
            ),
            None => (self.workspace, false, Spot::default(), None),
        };
        self.leave(id);
        let new = self.new_stack(id, workspace, spot);
        if let Some(stack) = self.stacks.get_mut(&new) {
            stack.minimized = minimized;
            stack.zoom = zoom;
        }
        new
    }

    /// Takes a window out of its stack without giving it another one. An empty stack is gone.
    fn leave(&mut self, id: WindowId) {
        let Some(stack) = self
            .windows
            .get(&id)
            .and_then(|window| self.stacks.get_mut(&window.stack))
        else {
            return;
        };
        stack.windows.retain(|other| *other != id);
        stack.frame.tabs.retain(|(other, _)| *other != id);
        let (gone, front) = (stack.id, stack.front);
        if stack.windows.is_empty() {
            self.stacks.remove(&gone);
            self.order.retain(|other| *other != gone);
        } else if front == id {
            let windows = stack.windows.clone();
            let next = windows
                .iter()
                .copied()
                .max_by_key(|other| self.windows.get(other).map(|w| (w.here, w.used)));
            if let (Some(next), Some(stack)) = (next, self.stacks.get_mut(&gone)) {
                stack.front = next;
            }
        }
    }

    /// Moves windows into a stack, side by side. None of them is a dialog, and none is in it already.
    fn join(&mut self, ids: &[WindowId], onto: StackId, index: usize) {
        let index = index.min(
            self.stacks
                .get(&onto)
                .map_or(0, |stack| stack.windows.len()),
        );
        for (index, id) in (index..).zip(ids) {
            let own = self
                .windows
                .get(id)
                .and_then(|window| self.stacks.get(&window.stack)?.frame.tab(*id));
            self.leave(*id);
            let Some(stack) = self.stacks.get_mut(&onto) else {
                return;
            };
            stack.windows.insert(index, *id);
            // Until the frame is laid out again, the new tab is at the end.
            let tabs = stack.frame.tabs.iter().map(|(_, tab)| *tab);
            if let Some(last) = tabs.max_by_key(|tab| tab.right())
                && let Some(own) = own
            {
                let next = Rect::new(last.right(), last.y, own.width, last.height);
                stack.frame.tabs.push((*id, next));
            }
            if let Some(window) = self.windows.get_mut(id) {
                window.stack = onto;
            }
        }
    }
}

/// Places and states of a stack. Each of them takes the ID of any window in it.
impl Wm {
    /// Zooms the stack, or takes it back to where it was.
    pub fn zoom(&mut self, id: WindowId) {
        if let Some(stack) = self.stack_of(id) {
            let zoomed = stack.zoom.is_some();
            self.set_zoomed(id, !zoomed);
        }
    }

    /// Zooming shows everything, if the app said how large that is ([`Hints::fit`]), and else fills the display. It leaves free what
    /// is reserved.
    pub fn set_zoomed(&mut self, id: WindowId, zoomed: bool) {
        let fit = self.stack_of(id).and_then(|stack| {
            self.windows
                .get(&self.front_of(stack))
                .and_then(|window| window.hints.fit)
        });
        let Some(stack) = self.stack_mut(id) else {
            return;
        };
        if stack.zoom.is_some() != zoomed {
            stack.zoom = zoomed.then_some(Zoom { fit, moved: None });
            stack.hold_right = false;
            stack.hold_bottom = false;
            self.end_resize(id);
            self.remember(id);
        }
        self.settle();
    }

    /// Lets one window fill a whole display, without a frame. The other windows of its stack keep their size.
    pub fn set_fullscreen(&mut self, id: WindowId, on: bool, display: Option<&str>) {
        let wish = on.then(|| Fullscreen {
            display: display.map(str::to_owned),
        });
        if self
            .here(id)
            .is_some_and(|window| window.fullscreen != wish)
        {
            self.end_resize(id);
            self.with(id, |window| replace(&mut window.fullscreen, wish));
        }
    }

    /// Puts the corner of the content here. Nothing happens while it fills the display.
    pub fn move_to(&mut self, id: WindowId, corner: Point) {
        if let Some(stack) = self.stack_of(id).filter(|stack| !self.fills(stack)) {
            let (stack, size) = (stack.id, self.target(stack).size());
            self.put(stack, Rect::at(corner.limited(), size));
            self.remember(id);
            self.settle();
        }
    }

    /// Resizes the content, within the limits of all windows in the stack. The corner at the top left stays. Nothing happens
    /// while it fills the display.
    pub fn resize_to(&mut self, id: WindowId, size: Size) {
        if let Some(stack) = self.stack_of(id).filter(|stack| !self.fills(stack)) {
            let size = self.limits(stack).clamp(size.limited());
            let corner = self.content(stack, self.front_of(stack)).origin();
            let stack = stack.id;
            if let Some(stack) = self.stacks.get_mut(&stack) {
                stack.zoom = None;
            }
            self.put(stack, Rect::at(corner, size));
            self.remember(id);
            self.settle();
        }
    }

    /// Moves the stack to another display, to the same place on it. A dialog goes alone.
    pub fn send_to_display(&mut self, id: WindowId, display: &str) -> Result<(), Refusal> {
        let stack = self.stack_of(id).ok_or(Refusal::Gone)?;
        let content = self.target(stack);
        let from = self.layout.showing(self.outer(stack));
        let to = self.layout.named(display).ok_or(Refusal::NoDisplay)?;
        let spot = match stack.zoom {
            Some(_) => Spot {
                display: to.name.clone(),
                ..stack.spot.clone()
            },
            None => Spot {
                display: to.name.clone(),
                offset: content.origin().minus(from.area().origin()).limited(),
                size: content.size(),
                area: from.size(),
            },
        };
        let (stack, front) = (stack.id, self.front_of(stack));
        self.place(stack, spot);
        if let Some(stack) = self.stacks.get_mut(&stack) {
            if let Some(zoom) = &mut stack.zoom {
                zoom.moved = None;
            }
            stack.centered = false;
        }
        if let Some(window) = self.windows.get_mut(&front)
            && let Some(fullscreen) = &mut window.fullscreen
        {
            fullscreen.display = Some(display.to_owned());
        }
        self.remember(id);
        self.settle();
        Ok(())
    }

    /// The window in front fills the display.
    fn fills(&self, stack: &Stack) -> bool {
        self.windows
            .get(&self.front_of(stack))
            .is_some_and(|window| window.fullscreen.is_some())
    }

    /// Keeps the place of a stack for the next time that one of its windows opens.
    fn remember(&mut self, id: WindowId) {
        let stack = self.windows.get(&id).map(|window| window.stack);
        let Some(stack) = stack.and_then(|stack| self.stacks.get(&stack)) else {
            return;
        };
        let (spot, zoomed) = match &stack.zoom {
            Some(Zoom {
                moved: Some(spot), ..
            }) => (spot.clone(), false),
            zoom => (stack.spot.clone(), zoom.is_some()),
        };
        for id in &stack.windows {
            if let Some(window) = self.windows.get(id)
                && window.parent.is_none()
                && window.here
            {
                self.places
                    .put(&window.app, &window.key, spot.clone(), zoomed);
            }
        }
    }

    /// Gives a stack this content rectangle, as a person or an app wants it.
    fn put(&mut self, stack: StackId, content: Rect) {
        let Some(state) = self.stacks.get(&stack) else {
            return;
        };
        let spot = self.layout.spot(content, content.grown(state.frame.room()));
        if let Some(state) = self.stacks.get_mut(&stack) {
            match &mut state.zoom {
                Some(zoom) => zoom.moved = Some(spot),
                None => state.spot = spot,
            }
            state.centered = false;
            state.hold_right = false;
            state.hold_bottom = false;
        }
    }

    fn place(&mut self, stack: StackId, spot: Spot) {
        if let Some(stack) = self.stacks.get_mut(&stack) {
            stack.spot = spot;
            stack.hold_right = false;
            stack.hold_bottom = false;
        }
    }

    /// Finds a place for a window that has none.
    fn find_place(&mut self, id: StackId, display: Option<&str>) {
        let Some(stack) = self.stacks.get(&id) else {
            return;
        };
        let parent = self
            .windows
            .get(&stack.front)
            .and_then(|window| window.parent)
            .and_then(|parent| self.stack_of(parent));
        if let Some(parent) = parent {
            let room = self.layout.showing(self.outer(parent)).usable();
            let rect = self.new_size(stack, room);
            let rect = place::inside(place::centered(rect, self.outer(parent)), room);
            self.settle_in(id, rect);
            if let Some(stack) = self.stacks.get_mut(&id) {
                stack.centered = true;
            }
            return;
        }

        let display = display
            .and_then(|name| self.layout.named(name))
            .or_else(|| {
                let active = self.stack_of(self.active?)?;
                Some(self.layout.showing(self.outer(active)))
            })
            .unwrap_or(self.layout.main());
        let room = display.usable();
        let size = self.new_size(stack, room);
        let corners = self.corners(id, &display.name);
        let near = corners
            .iter()
            .find(|(other, _)| self.active.is_some_and(|active| self.is_in(active, *other)))
            .or(corners.last());
        let rect = match near {
            None => place::alone(size, room, self.limits(stack).fixed()),
            Some((_, near)) => {
                let taken: Vec<Point> = corners.iter().map(|(_, corner)| *corner).collect();
                place::beside(size, *near, stack.frame.room().top, &taken, room)
            }
        };
        self.settle_in(id, rect);
    }

    /// Moves a stack a little if another one is on exactly the same spot, which would hide it.
    fn step_aside(&mut self, id: StackId) {
        let Some(stack) = self.stacks.get(&id) else {
            return;
        };
        let content = self.target(stack);
        let outer = content.grown(stack.frame.room());
        let display = self.layout.showing(outer);
        let taken: Vec<Point> = self
            .corners(id, &display.name)
            .into_iter()
            .map(|(_, corner)| corner)
            .collect();
        if taken.contains(&outer.origin()) && stack.zoom.is_none() {
            let step = stack.frame.room().top;
            let rect = place::beside(outer.size(), outer.origin(), step, &taken, display.usable());
            let spot = self.layout.spot(rect.shrunk(stack.frame.room()), rect);
            let size = stack.spot.size;
            self.place(id, Spot { size, ..spot });
        }
    }

    /// The corners of everything visible on a display except this stack, from the back to the front.
    fn corners(&self, except: StackId, display: &str) -> Vec<(StackId, Point)> {
        self.order
            .iter()
            .filter(|id| **id != except)
            .filter_map(|id| self.stacks.get(id))
            .filter(|stack| self.is_shown(self.front_of(stack)))
            .map(|stack| (stack.id, self.outer(stack)))
            .filter(|(_, outer)| self.layout.showing(*outer).name == display)
            .map(|(id, outer)| (id, outer.origin()))
            .collect()
    }

    /// The size with its frame of a window that is about to be placed. It is made to fit if it can be.
    fn new_size(&self, stack: &Stack, room: Rect) -> Size {
        let frame = stack.frame.room();
        let wanted = match stack.spot.size {
            size if size.is_empty() => Size::new(room.width / 2, room.height / 2),
            size => size,
        };
        let size = self
            .limits(stack)
            .clamp(wanted.min(room.shrunk(frame).size()));
        Rect::at(Point::default(), size).grown(frame).size()
    }

    /// `outer` is where it goes, with its frame. If the app hasn't chosen a size yet, it still may.
    fn settle_in(&mut self, id: StackId, outer: Rect) {
        let Some(stack) = self.stacks.get(&id) else {
            return;
        };
        let open = stack.spot.size.is_empty();
        let mut spot = self.layout.spot(outer.shrunk(stack.frame.room()), outer);
        if open {
            spot.size = Size::default();
        }
        self.place(id, spot);
    }

    /// Keeps a dialog in the middle of its parent, as long as nobody has moved it.
    fn center(&mut self, id: StackId) {
        if self.stacks.get(&id).is_some_and(|stack| stack.centered) {
            self.find_place(id, None);
        }
    }

    /// An app has caught up with a resize. From here on, the top left corner counts again.
    fn let_go(&mut self, id: StackId) {
        let Some(stack) = self.stacks.get(&id) else {
            return;
        };
        if !(stack.hold_right || stack.hold_bottom) {
            return;
        }
        let content = self.content(stack, self.front_of(stack));
        let size = stack.spot.size;
        let spot = self.layout.spot(content, content.grown(stack.frame.room()));
        self.place(id, Spot { size, ..spot });
    }

    /// The app chose its size by itself. It needn't be told.
    fn knows_size(&mut self, id: WindowId) {
        let size = self
            .stack_of(id)
            .map(|stack| self.target(stack).size())
            .zip(self.windows.get(&id).map(|window| window.size))
            .filter(|(target, own)| target == own);
        if let (Some((size, _)), Some(window)) = (size, self.windows.get_mut(&id)) {
            window.told.size = Some(size);
        }
    }
}

/// Workspaces.
impl Wm {
    /// How many there are, and how many of them are in a row. The windows of one that goes away move to the last one that stays.
    pub fn set_workspaces(&mut self, count: u32, columns: u32) {
        self.workspaces = count.clamp(1, MOST_WORKSPACES);
        self.columns = columns.clamp(1, self.workspaces);
        let last = self.workspaces - 1;
        self.workspace = self.workspace.min(last);
        for stack in self.stacks.values_mut() {
            stack.workspace = stack.workspace.min(last);
        }
        self.settle();
    }

    /// Goes to another workspace. A window that is being moved comes along, as in Haiku.
    pub fn switch_workspace(&mut self, to: u32) -> Result<(), Refusal> {
        if to >= self.workspaces {
            return Err(Refusal::NoWorkspace);
        }
        if to == self.workspace {
            return Ok(());
        }
        self.workspace = to;
        let carried = self
            .drag
            .as_ref()
            .filter(|drag| !drag.resizes())
            .map(|drag| drag.window);
        if let Some(stack) = carried.and_then(|id| self.root_stack_mut(id)) {
            stack.workspace = to;
        }
        self.desk = false;
        self.settle();
        Ok(())
    }

    /// Moves the window with its stack and dialogs to another workspace, and stays here.
    pub fn send_to_workspace(&mut self, id: WindowId, to: u32) -> Result<(), Refusal> {
        if to >= self.workspaces {
            return Err(Refusal::NoWorkspace);
        }
        self.here(id).ok_or(Refusal::Gone)?;
        if let Some(stack) = self.root_stack_mut(id) {
            stack.workspace = to;
        }
        self.settle();
        Ok(())
    }
}

/// Displays.
impl Wm {
    /// The displays that are connected and switched on. The first one is the main one: windows without a display go there.
    ///
    /// Every window goes back to its spot if that is there again, and is moved into sight if it isn't.
    pub fn set_displays(&mut self, displays: Vec<Display>) {
        self.layout.set(displays);
        self.settle();
    }

    /// Room along the edges of a display that new and zoomed windows keep free.
    pub fn reserve(&mut self, display: &str, insets: Insets) {
        if let Some(display) = self.layout.named_mut(display) {
            display.reserved = insets.limited();
            self.settle();
        }
    }
}

/// Replacing the desktop in place.
impl Wm {
    /// All remembered places, to be written to a file. [`Changes::places`] says when that is needed.
    pub fn save_places(&self) -> SavedPlaces {
        self.places.save()
    }

    pub fn restore_places(&mut self, saved: SavedPlaces) {
        self.places = Places::restore(saved);
    }

    /// Everything the next compositor needs to put the windows back.
    pub fn save(&self) -> SavedWindows {
        let window = |id: &WindowId| {
            let window = self.windows.get(id)?;
            Some(SavedWindow {
                id: id.0,
                app: window.app.to_string(),
                key: window.key.as_deref().map(str::to_owned),
                number: window.number,
                title: window.title.to_string(),
                parent: window.parent.map(|parent| parent.0),
                modal: window.modal,
                fullscreen: window.fullscreen.is_some(),
                fullscreen_display: window
                    .fullscreen
                    .as_ref()
                    .and_then(|fullscreen| fullscreen.display.clone()),
                attention: window.attention,
                used: window.used,
            })
        };
        SavedWindows {
            version: saved::VERSION,
            workspace: self.workspace,
            workspaces: self.workspaces,
            columns: self.columns,
            stacks: self
                .order
                .iter()
                .filter_map(|id| self.stacks.get(id))
                .map(|stack| SavedStack {
                    windows: stack.windows.iter().filter_map(window).collect(),
                    front: stack.front.0,
                    workspace: stack.workspace,
                    minimized: stack.minimized,
                    spot: Some(SavedSpot::from(&stack.spot)),
                    zoomed: stack.zoom.is_some(),
                    zoomed_spot: stack
                        .zoom
                        .as_ref()
                        .and_then(|zoom| zoom.moved.as_ref())
                        .map(SavedSpot::from),
                    slide: stack.slide,
                })
                .collect(),
            active: self.waking.or(self.active).map(|id| id.0),
            next: self.next_window,
        }
    }

    /// Starts with the windows of the compositor before this one. None of them is visible until its app has connected again
    /// and [`Wm::open`] recognizes it. Displays aren't part of it, because only this compositor knows which ones are there.
    pub fn restore(saved: SavedWindows) -> Self {
        // Larger numbers than this aren't IDs that anybody gave out.
        const LAST: u64 = 1 << 53;
        let mut wm = Wm::new();
        if saved.workspaces > 0 {
            wm.set_workspaces(saved.workspaces, saved.columns);
        }
        wm.workspace = saved.workspace.min(wm.workspaces - 1);

        let all = saved.stacks.iter().flat_map(|stack| &stack.windows);
        let highest = all.map(|window| window.id).filter(|id| *id < LAST).max();
        wm.next_window = highest
            .map_or(1, |id| id + 1)
            .max(saved.next.clamp(1, LAST));

        let mut parents = Vec::new();
        for stack in saved.stacks {
            let mut onto = None;
            for window in stack.windows {
                let mut id = WindowId(window.id);
                if window.id == 0 || window.id >= LAST || wm.windows.contains_key(&id) {
                    id = WindowId(wm.next_window);
                    wm.next_window += 1;
                }
                wm.clock = wm.clock.max(window.used.min(LAST));
                wm.windows.insert(
                    id,
                    Window {
                        id,
                        app: window.app.into(),
                        key: window.key.map(Into::into),
                        number: window.number,
                        title: window.title.into(),
                        pid: None,
                        parent: None,
                        modal: window.modal,
                        hints: Hints::default(),
                        size: Size::default(),
                        unanswered: false,
                        told: Ask::default(),
                        fullscreen: window.fullscreen.then_some(Fullscreen {
                            display: window.fullscreen_display,
                        }),
                        attention: window.attention,
                        here: false,
                        stack: StackId(0),
                        used: window.used.min(LAST),
                    },
                );
                if let Some(parent) = window.parent {
                    parents.push((id, WindowId(parent)));
                }
                let new = wm.new_stack(id, stack.workspace.min(wm.workspaces - 1), Spot::default());
                match onto {
                    None => onto = Some(new),
                    Some(onto) => wm.join(&[id], onto, usize::MAX),
                }
            }
            if let Some(state) = onto.and_then(|id| wm.stacks.get_mut(&id)) {
                let front = WindowId(stack.front);
                if state.windows.contains(&front) {
                    state.front = front;
                }
                state.minimized = stack.minimized;
                state.spot = stack.spot.map(Spot::from).unwrap_or_default();
                state.slide = stack.slide.max(0);
                state.zoom = stack.zoomed.then(|| Zoom {
                    fit: None,
                    moved: stack.zoomed_spot.map(Spot::from),
                });
            }
        }
        for (id, parent) in parents {
            if wm.windows.contains_key(&parent) {
                wm.adopt(id, Some(parent));
            }
        }
        wm.waking = saved
            .active
            .map(WindowId)
            .filter(|id| wm.windows.contains_key(id));
        wm.settle();
        wm
    }

    /// The windows from before the restart whose app isn't back yet.
    pub fn missing(&self) -> impl Iterator<Item = WindowId> {
        self.windows
            .values()
            .filter(|window| !window.here)
            .map(|window| window.id)
    }

    /// Stops waiting for them: every app that is still running has connected again.
    pub fn forget_missing(&mut self) {
        let missing: Vec<WindowId> = self.missing().collect();
        for id in missing {
            self.remove(id);
        }
        self.waking = None;
        self.settle();
    }

    /// The window from before the restart that this one is. The proxy's number says it for sure. Without one, the title decides
    /// between several of the same app and key.
    fn expected(
        &self,
        app: &str,
        key: &Option<Arc<str>>,
        number: Option<u32>,
        title: &str,
    ) -> Option<WindowId> {
        let missing = || self.windows.values().filter(|window| !window.here);
        let same = |window: &&Window| number.is_some() && window.number == number;
        if let Some(window) = missing().find(same) {
            return Some(window.id);
        }
        missing()
            .filter(|window| &*window.app == app && window.key == *key)
            .max_by_key(|window| (&*window.title == title, std::cmp::Reverse(window.id)))
            .map(|window| window.id)
    }
}

/// What everything above is built from.
impl Wm {
    fn here(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id).filter(|window| window.here)
    }

    fn stack_of(&self, id: WindowId) -> Option<&Stack> {
        self.stacks.get(&self.here(id)?.stack)
    }

    fn stack_mut(&mut self, id: WindowId) -> Option<&mut Stack> {
        let stack = self.here(id)?.stack;
        self.stacks.get_mut(&stack)
    }

    fn is_in(&self, id: WindowId, stack: StackId) -> bool {
        self.windows
            .get(&id)
            .is_some_and(|window| window.stack == stack)
    }

    /// The window that is seen: the one in front, or the next best while that one is still missing.
    fn front_of(&self, stack: &Stack) -> WindowId {
        if self.here(stack.front).is_some() {
            return stack.front;
        }
        stack
            .windows
            .iter()
            .filter_map(|id| self.here(*id))
            .max_by_key(|window| window.used)
            .map_or(stack.front, |window| window.id)
    }

    /// The window itself, then its parent, the parent of that and so on.
    fn lineage(&self, id: WindowId) -> impl Iterator<Item = &Window> {
        std::iter::successors(self.windows.get(&id), |window| {
            self.windows.get(&window.parent?)
        })
    }

    /// The stack whose workspace and state count for this window.
    fn root_stack(&self, id: WindowId) -> Option<&Stack> {
        self.stacks.get(&self.lineage(id).last()?.stack)
    }

    fn root_stack_mut(&mut self, id: WindowId) -> Option<&mut Stack> {
        let id = self.root_stack(id)?.id;
        self.stacks.get_mut(&id)
    }

    /// On the current workspace, not minimized, in front in its stack, and so is its parent.
    fn is_shown(&self, id: WindowId) -> bool {
        let in_front = |window: &Window| {
            self.stacks
                .get(&window.stack)
                .is_some_and(|stack| self.front_of(stack) == window.id)
        };
        self.here(id).is_some()
            && self
                .root_stack(id)
                .is_some_and(|root| root.workspace == self.workspace && !root.minimized)
            && self
                .lineage(id)
                .all(|window| in_front(window) || !window.here)
    }

    /// Changes the parent. Sees to it that dialogs are alone in their stack, that there are no circles, and that a window that
    /// is no dialog any more stays where it is.
    fn adopt(&mut self, id: WindowId, parent: Option<WindowId>) {
        let old = self.windows.get(&id).and_then(|window| window.parent);
        let mut parent = parent.filter(|parent| {
            self.windows.contains_key(parent) && self.lineage(*parent).all(|window| window.id != id)
        });
        // An app could nest its dialogs without end.
        let below = self
            .windows
            .keys()
            .filter_map(|other| self.lineage(*other).position(|window| window.id == id))
            .max()
            .unwrap_or(0);
        while let Some(above) = parent
            && self.lineage(above).count() + below >= DEEPEST
        {
            parent = self.windows.get(&above).and_then(|window| window.parent);
        }
        if parent == old {
            return;
        }
        let root = self
            .root_stack(id)
            .map(|root| (root.workspace, root.minimized));
        if parent.is_some()
            && let Some(stack) = self.windows.get(&id).map(|window| window.stack)
            && self.stacks.get(&stack).is_some_and(|s| s.windows.len() > 1)
        {
            self.split(id, stack);
        }
        if let Some(window) = self.windows.get_mut(&id) {
            window.parent = parent;
            let stack = window.stack;
            if parent.is_none()
                && let Some((workspace, minimized)) = root
                && let Some(stack) = self.stacks.get_mut(&stack)
            {
                stack.workspace = workspace;
                stack.minimized = minimized;
                stack.centered = false;
            }
        }
    }

    /// Takes a window out of all lists.
    fn remove(&mut self, id: WindowId) {
        let Some(parent) = self.windows.get(&id).map(|window| window.parent) else {
            return;
        };
        let children: Vec<WindowId> = self
            .windows
            .values()
            .filter(|window| window.parent == Some(id))
            .map(|window| window.id)
            .collect();
        for child in children {
            self.adopt(child, parent);
        }
        self.leave(id);
        self.windows.remove(&id);
        if self.active == Some(id) {
            self.active = None;
        }
        if self.waking == Some(id) {
            self.waking = None;
        }
    }

    /// The smallest and the largest content that suits all windows of a stack.
    fn limits(&self, stack: &Stack) -> Limits {
        let mut limits = Limits {
            min: stack.frame.smallest.max(Size::new(1, 1)),
            max: Size::new(geometry::LARGEST, geometry::LARGEST),
        };
        for window in stack.windows.iter().filter_map(|id| self.here(*id)) {
            let max = window.hints.max;
            let side = |max: i32| if max > 0 { max } else { geometry::LARGEST };
            limits.min = limits.min.max(window.hints.min);
            limits.max = limits.max.min(Size::new(side(max.width), side(max.height)));
        }
        limits.max = limits.max.max(limits.min);
        limits
    }

    /// Where the content of a stack belongs and how large it should be, whatever its app draws right now.
    fn target(&self, stack: &Stack) -> Rect {
        let spot = match &stack.zoom {
            Some(Zoom {
                moved: Some(spot), ..
            }) => spot,
            _ => &stack.spot,
        };
        let limits = self.limits(stack);
        let (display, same) = self.layout.find(spot);
        let frame = stack.frame.room();
        let room = display.usable().shrunk(frame);
        let corner = display.area().origin().plus(spot.offset);
        let front = self.windows.get(&self.front_of(stack));
        let size = match spot.size {
            // Not chosen yet, so take what the app has drawn.
            size if size.is_empty() => front.map_or(size, |window| window.size),
            size => size,
        };
        match &stack.zoom {
            Some(zoom @ Zoom { moved: None, .. }) => {
                let size = limits.clamp(zoom.fit.unwrap_or(room.size()).min(room.size()));
                // It stays as near to its old place as it can.
                place::inside(Rect::at(corner, size), room)
            }
            _ if same => Rect::at(corner, limits.clamp(size)),
            _ => {
                let size = limits.clamp(size.min(room.size()));
                place::inside(Rect::at(corner, size), room)
            }
        }
    }

    /// The display that a window would fill.
    fn screen(&self, stack: &Stack, fullscreen: &Fullscreen) -> &Display {
        fullscreen
            .display
            .as_deref()
            .and_then(|name| self.layout.named(name))
            .unwrap_or_else(|| self.layout.find(&stack.spot).0)
    }

    /// Where the content of a stack is on the screen if this window is in front.
    fn content(&self, stack: &Stack, id: WindowId) -> Rect {
        let Some(window) = self.windows.get(&id) else {
            return self.target(stack);
        };
        if let Some(fullscreen) = &window.fullscreen {
            let area = self.screen(stack, fullscreen).area();
            return match window.size {
                size if size.is_empty() => area,
                size => place::centered(size, area),
            };
        }
        let target = self.target(stack);
        let mut content = match window.size {
            size if size.is_empty() => target,
            size => Rect::at(target.origin(), size),
        };
        if stack.hold_right {
            content.x = target.right() - content.width;
        }
        if stack.hold_bottom {
            content.y = target.bottom() - content.height;
        }
        let handle = Drawn::handle(content, &stack.frame, id);
        content.moved(place::reach(
            handle,
            self.layout.all().iter().map(Display::usable),
        ))
    }

    /// The content with border and tabs, as it is on the screen.
    fn outer(&self, stack: &Stack) -> Rect {
        let front = self.front_of(stack);
        let content = self.content(stack, front);
        if self.fills(stack) {
            content
        } else {
            content.grown(stack.frame.room())
        }
    }

    /// Puts everything back in order after a change. Every public method that changes something ends here.
    fn settle(&mut self) {
        self.touched = true;
        self.settle_order();
        self.settle_focus();
        self.settle_drag();
        debug_assert_eq!(self.check(), Ok(()));
    }
}

/// Whether the new value is another one.
fn replace<T: PartialEq>(old: &mut T, new: T) -> bool {
    let other = *old != new;
    *old = new;
    other
}
