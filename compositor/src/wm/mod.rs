//! Windows and displays: who is where, who is in front and who is active. No Wayland, no drawing, no clock.
//!
//! # How it is used
//!
//! 1. Tell [`Wm`] what happened: an app opened a window ([`Wm::open`]), it drew another size ([`Wm::committed`]), a person
//!    clicked ([`Wm::hit`], then [`Wm::activate`] or [`Wm::begin_move`]), a display is gone ([`Wm::set_displays`]).
//! 2. Once per turn of the loop, take what came out of it with [`Wm::take_changes`]: which windows appeared, went, moved or
//!    changed, what to tell the apps, and which parts of the screen look different. Two changes that cancel each other out
//!    leave nothing.
//! 3. Draw [`Wm::drawn`], from the back to the front.
//!
//! An ID whose window is gone changes nothing: an app may close a window at any moment, also while a click on it is on its way.
//!
//! # The rules
//!
//! - **Every window stands alone**, with a frame and a title bar of its own. How large they are says [`Wm::set_frames`].
//! - **A window is in its place, maximized, minimized or fills the display.** Maximized, it takes all the room that the taskbar
//!   leaves. Minimized, only the taskbar shows it. Out of each of these it goes back to where it was.
//! - **A window can have half of a display,** the left or the right one of what the taskbar leaves. It has its frame then, and
//!   gets more if it needs that. Out of there it goes back to where it was, too. Once an edge of it is dragged, it is a window
//!   in its place again. Let go at either side of a display, even where two meet, and it gets such a half. At an exposed upper
//!   edge it gets all of it.
//! - **A dialog belongs to its parent.** It is directly in front of it, and visible only while the parent is. It can't be
//!   minimized, maximized or put onto a half. While a modal dialog is open, its parent can't become active: the dialog does
//!   instead.
//! - **At most one window is active**, and it is visible. If it goes away, the next one takes over: the parent of a dialog, else
//!   the one in front. No window is active only if there is none, or after a click on the desktop.
//! - **A window has a spot on a display**, and its place on the screen follows from that and the displays that are there. When a
//!   display goes, its windows move to another one, and when it comes back, so do they, unless somebody moved them.
//! - **Part of the title bar stays within reach** on some display, whatever happens.

mod changes;
mod check;
mod display;
mod drag;
mod focus;
mod frame;
mod geometry;
mod half;
mod place;
mod remember;
mod saved;
mod view;
mod window;

use std::collections::BTreeMap;
use std::sync::Arc;

pub use changes::Changes;
pub use display::{Display, Side, Spot};
pub use frame::{Drawn, Frame, Frames};
pub use geometry::{Edges, Insets, Point, Rect, Size};
pub use half::Half;
pub use remember::{SavedPlace, SavedPlaces};
pub use saved::{SavedSpot, SavedWindow, SavedWindows};
pub use window::{Ask, Hints, Hit, Info, NewWindow, Part, WindowId};

use changes::Seen;
use display::Layout;
use drag::Drag;
use frame::Limits;
use remember::Places;
use window::{Fullscreen, Window};

/// A dialog can have dialogs of its own, but no app needs more levels than this. Deeper ones become siblings.
const DEEPEST: usize = 16;

/// Why something can't be done, in words for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("This window is closed already.")]
    Gone,
    #[error("This display isn't connected.")]
    NoDisplay,
}

/// All windows of a session.
#[derive(Debug, Clone)]
pub struct Wm {
    windows: BTreeMap<WindowId, Window>,
    /// From the back to the front. A window and its dialogs are always next to each other.
    order: Vec<WindowId>,
    active: Option<WindowId>,
    /// The owner clicked the desktop. No window is active until one is picked or opened.
    desk: bool,
    /// Minimized to show the desktop. The same key brings them back.
    set_aside: Vec<WindowId>,
    /// After a restart: the window that was active and gets the focus when it is back, unless the owner picks another one.
    waking: Option<WindowId>,
    layout: Layout,
    /// The lock screen lies over everything.
    covered: bool,
    places: Places,
    frames: Frames,
    drag: Option<Drag>,
    next_window: u64,
    clock: u64,
    seen: Seen,
    touched: bool,
}

impl Default for Wm {
    fn default() -> Self {
        Wm {
            windows: BTreeMap::new(),
            order: Vec::new(),
            active: None,
            desk: false,
            set_aside: Vec::new(),
            waking: None,
            layout: Layout::default(),
            covered: false,
            places: Places::default(),
            frames: Frames::default(),
            drag: None,
            next_window: 1,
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
        let ask = trial.ask(id).unwrap_or_default();
        // An app that is told to rest may never draw its first picture. It hears that right after it.
        Ask {
            hidden: false,
            ..ask
        }
    }

    /// Opens a window, usually when its first picture is there. It comes to the front and becomes active, unless
    /// [`NewWindow::quiet`] says otherwise. A dialog of a window that isn't visible is always quiet: it mustn't bring back a
    /// parent that was minimized.
    ///
    /// If the desktop was replaced, a window of the same app with the same key takes its old place.
    pub fn open(&mut self, new: NewWindow) -> WindowId {
        let app: Arc<str> = new.app.into();
        let key: Option<Arc<str>> = new.key.map(Into::into);
        let title: Arc<str> = new.title.into();
        let parent = new.parent.filter(|parent| self.here(*parent).is_some());
        let size = new.size.limited();
        let told = Ask {
            size: (!size.is_empty()).then_some(size),
            ..Ask::default()
        };

        if let Some(id) = self.expected(&app, &key, new.number, &title) {
            if let Some(window) = self.windows.get_mut(&id) {
                window.title = title;
                window.number = new.number;
                window.pid = new.pid;
                window.hints = new.hints.sensible();
                window.size = size;
                window.told = told;
                window.here = true;
            }
            if parent.is_some() {
                self.adopt(id, parent);
            }
            if let Some(window) = self.windows.get_mut(&id)
                && window.spot.size.is_empty()
                && !window.maximized
                && window.half.is_none()
            {
                // The saved state didn't say where it was.
                window.spot.size = size;
                self.find_place(id, new.display.as_deref());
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
                size,
                unanswered: false,
                told,
                spot: Spot {
                    size,
                    ..Spot::default()
                },
                minimized: false,
                maximized: false,
                half: None,
                fullscreen: new.fullscreen.then_some(Fullscreen { display: None }),
                hold_right: false,
                hold_bottom: false,
                centered: false,
                sent: None,
                attention: false,
                silent: false,
                here: true,
                used: self.clock,
            },
        );
        self.order.push(id);
        self.adopt(id, parent);

        let remembered = match self.windows[&id].parent {
            Some(_) => None,
            None => self.places.get(&app, &key).cloned(),
        };
        let mut maximized = new.maximized;
        let mut half = None;
        if let Some(place) = remembered {
            maximized |= place.maximized;
            let display = &self.layout.find(&place.spot).0.name;
            half = place
                .half
                .filter(|half| !maximized && self.is_free(&app, *half, display));
            // An app that fills the display or half of it has drawn in that size, which isn't the one to go back to.
            let size = if size.is_empty() || maximized || half.is_some() || new.fullscreen {
                place.spot.size
            } else {
                size
            };
            self.place(id, Spot { size, ..place.spot });
            if key.is_none() {
                self.step_aside(id);
            }
        } else {
            if maximized || new.fullscreen {
                self.place(id, Spot::default());
            }
            self.find_place(id, new.display.as_deref());
        }
        if maximized && self.can_maximize(id) {
            self.windows
                .entry(id)
                .and_modify(|window| window.maximized = true);
        } else if half.is_some() && self.can_halve(id) {
            self.windows
                .entry(id)
                .and_modify(|window| window.half = half);
        }

        let parent_hidden = self.windows[&id]
            .parent
            .is_some_and(|parent| !self.is_shown(parent));
        if new.quiet || parent_hidden {
            self.windows
                .entry(id)
                .and_modify(|window| window.attention = true);
            self.slip_behind(id);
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
        let parent = self.windows[&id].parent;
        let next = parent.filter(|parent| self.active == Some(id) && self.is_shown(*parent));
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
        let held = self.drag.as_ref().filter(|drag| drag.window == id);
        let resizing = held.is_some_and(Drag::resizes);
        let before = self.windows.get(&id).map(|window| self.outer(window));
        let Some(window) = self.windows.get_mut(&id).filter(|window| window.here) else {
            return;
        };
        if size == window.size && !(window.unanswered && up_to_date) {
            return;
        }
        window.size = size;
        let answered = up_to_date && std::mem::take(&mut window.unanswered);
        let own_wish = up_to_date && !answered && !resizing;
        if !window.is_placed() && up_to_date && !resizing {
            if window.spot.size.is_empty() {
                // It was asked to choose a size, and here it is.
                self.place(
                    id,
                    Spot {
                        size,
                        ..Spot::default()
                    },
                );
                self.find_place(id, None);
                self.knows_size(id);
            } else {
                self.let_go(id);
                if own_wish {
                    self.windows
                        .entry(id)
                        .and_modify(|window| window.spot.size = size);
                    self.knows_size(id);
                    match self.drag.as_mut().filter(|drag| drag.window == id) {
                        // Such as an app that has another size at the scale of the next display. Whoever moves it goes on
                        // with that one.
                        Some(drag) => drag.has_size(size),
                        None => {
                            self.center(id);
                            self.grow_inwards(id, before.unwrap_or_default());
                        }
                    }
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

    /// Its app is late with an answer, or has given it after all.
    pub fn set_silent(&mut self, id: WindowId, silent: bool) {
        self.with(id, |window| replace(&mut window.silent, silent));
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

/// Places and states.
impl Wm {
    /// How large the frames are.
    pub fn set_frames(&mut self, frames: Frames) {
        self.frames = Frames {
            normal: frames.normal.limited(),
            maximized: frames.maximized.limited(),
        };
        self.settle();
    }

    /// Maximizes the window, or takes it back to where it was.
    pub fn toggle_maximized(&mut self, id: WindowId) {
        if let Some(window) = self.here(id) {
            let maximized = window.maximized;
            self.set_maximized(id, !maximized);
        }
    }

    /// Maximized, it takes all the room that is free. A dialog and a window of a fixed size can't.
    pub fn set_maximized(&mut self, id: WindowId, maximized: bool) {
        if maximized && !self.can_maximize(id) {
            return;
        }
        let Some(window) = self.windows.get_mut(&id).filter(|window| window.here) else {
            return;
        };
        let mut other = replace(&mut window.maximized, maximized);
        if maximized {
            other |= window.half.take().is_some();
        }
        if other {
            window.hold_right = false;
            window.hold_bottom = false;
            self.end_resize(id);
            self.remember(id);
        }
        self.settle();
    }

    /// Lets a window fill a whole display, without a frame.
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

    /// Puts the corner of the content here. Nothing happens while the display decides about that.
    pub fn move_to(&mut self, id: WindowId, corner: Point) {
        if let Some(window) = self.here(id).filter(|window| !window.is_placed()) {
            let size = self.target(window).size();
            self.put(id, Rect::at(corner.limited(), size));
            self.remember(id);
            self.settle();
        }
    }

    /// Resizes the content, within the limits of the window. The corner at the top left stays. Nothing happens while the
    /// display decides about that.
    pub fn resize_to(&mut self, id: WindowId, size: Size) {
        if let Some(window) = self.here(id).filter(|window| !window.is_placed()) {
            let size = self.limits(window).clamp(size.limited());
            let corner = self.content(window).origin();
            self.put(id, Rect::at(corner, size));
            self.remember(id);
            self.settle();
        }
    }

    /// Moves the window to another display, to the same part of it and with the same part of its size. One that fills its
    /// display fills the other one. Its dialogs come along, and a dialog takes its window along, as far as they are on the same
    /// display.
    pub fn send_to_display(&mut self, id: WindowId, display: &str) -> Result<(), Refusal> {
        let from = self.display_of(id).ok_or(Refusal::Gone)?.clone();
        let to = self
            .layout
            .named(display)
            .ok_or(Refusal::NoDisplay)?
            .clone();
        if from.name == to.name {
            return Ok(());
        }
        let root = self.root(id);
        let together: Vec<WindowId> = self
            .order
            .iter()
            .copied()
            .filter(|other| self.root(*other) == root)
            .filter(|other| {
                let display = self.display_of(*other);
                display.is_some_and(|display| display.name == from.name)
            })
            .collect();
        // From the back to the front, so that a window is there before its dialog looks for the middle of it.
        for id in together {
            self.carry(id, &from, &to);
            self.remember(id);
        }
        self.settle();
        Ok(())
    }

    fn carry(&mut self, id: WindowId, from: &Display, to: &Display) {
        self.end_resize(id);
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let followed = window
            .parent
            .and_then(|parent| self.display_of(parent))
            .is_some_and(|display| display.name == to.name);
        if window.centered && followed {
            return self.find_place(id, None);
        }
        let own = window.spot.clone();
        // What fills one display can have its place on another one.
        let belongs = window.fullscreen.is_none() || self.layout.find(&own).0.name == from.name;
        // Nobody has touched it since it came from there, so it goes back to exactly where it was.
        let back = window.sent.as_ref().filter(|(before, after)| {
            *after == own && before.display == to.name && before.area == to.size()
        });
        let spot = if !belongs {
            own.clone()
        } else if let Some((before, _)) = back {
            before.clone()
        } else if own.size.is_empty() {
            Spot {
                display: to.name.clone(),
                ..own.clone()
            }
        } else {
            let border = self.frames.normal.border;
            let limits = self.limits(window);
            let room = to.usable().shrunk(border).size();
            let home = self.home(window);
            let fit = |outer: Size| {
                let size = match limits.fixed() {
                    true => home.size(),
                    false => Rect::at(Point::default(), outer).shrunk(border).size(),
                };
                let size = limits.clamp(size.min(room));
                Rect::at(Point::default(), size).grown(border).size()
            };
            let outer = place::carried(home.grown(border), from.usable(), to.usable(), fit);
            let content = outer.shrunk(border);
            Spot {
                display: to.name.clone(),
                offset: content.origin().minus(to.area().origin()).limited(),
                size: content.size(),
                area: to.size(),
            }
        };
        self.place(id, spot.clone());
        if let Some(window) = self.windows.get_mut(&id) {
            window.centered = false;
            window.sent = belongs.then_some((own, spot));
            if let Some(fullscreen) = &mut window.fullscreen {
                fullscreen.display = Some(to.name.clone());
            }
        }
    }

    /// The display on this side of the one that the window is on.
    pub fn display_beside(&self, id: WindowId, side: Side) -> Option<&Display> {
        self.layout.beside(self.display_of(id)?, side)
    }

    /// Where **Move to the other display** leads: to the next one in their order, and from the last one to the first.
    pub fn other_display(&self, id: WindowId) -> Option<&Display> {
        let here = self.display_of(id)?;
        let all = self.layout.all();
        let at = all.iter().position(|display| display.name == here.name)?;
        let next = &all[(at + 1) % all.len()];
        (next.name != here.name).then_some(next)
    }

    /// Whether anybody can maximize it.
    fn can_maximize(&self, id: WindowId) -> bool {
        self.here(id)
            .is_some_and(|window| window.parent.is_none() && !self.limits(window).fixed())
    }

    /// Keeps the place of a window for the next time that it opens.
    fn remember(&mut self, id: WindowId) {
        if let Some(window) = self.windows.get(&id)
            && window.parent.is_none()
            && window.here
        {
            self.places.put(
                &window.app,
                &window.key,
                window.spot.clone(),
                window.maximized,
                window.half,
            );
        }
    }

    /// Gives a window this content rectangle, as a person or an app wants it.
    fn put(&mut self, id: WindowId, content: Rect) {
        let outer = content.grown(self.frames.normal.border);
        self.place(id, self.layout.spot(content, outer));
        if let Some(window) = self.windows.get_mut(&id) {
            window.centered = false;
        }
    }

    fn place(&mut self, id: WindowId, spot: Spot) {
        if let Some(window) = self.windows.get_mut(&id) {
            window.spot = spot;
            window.hold_right = false;
            window.hold_bottom = false;
        }
    }

    /// Finds a place for a window that has none.
    fn find_place(&mut self, id: WindowId, display: Option<&str>) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        if let Some(parent) = window.parent.and_then(|parent| self.here(parent)) {
            // Its app may not have drawn it yet in the size that it has now.
            let over = match parent.fullscreen {
                Some(_) => self.outer(parent),
                None if parent.half.is_some() => {
                    self.target(parent).grown(self.frames.normal.border)
                }
                None => {
                    let size = self.target(parent).size();
                    let border = self.frame(parent).border;
                    Rect::at(self.content(parent).origin(), size).grown(border)
                }
            };
            let room = self.layout.showing(over).usable();
            let size = self.new_size(window, room);
            self.settle_in(id, place::inside(place::centered(size, over), room));
            if let Some(window) = self.windows.get_mut(&id) {
                window.centered = true;
            }
            return;
        }

        let display = display
            .and_then(|name| self.layout.named(name))
            .or_else(|| {
                let active = self.here(self.active?)?;
                Some(self.layout.showing(self.outer(active)))
            })
            .unwrap_or(self.layout.main());
        let room = display.usable();
        let size = self.new_size(window, room);
        let corners = self.corners(id, &display.name);
        // A question that belongs to no window stands in the middle, not beside one that it has nothing to do with.
        let near = corners
            .iter()
            .find(|(other, _)| self.active == Some(*other))
            .or(corners.last())
            .filter(|_| !window.modal);
        let rect = match near {
            None => place::alone(size, room, self.limits(window).fixed()),
            Some((_, near)) => {
                let taken: Vec<Point> = corners.iter().map(|(_, corner)| *corner).collect();
                place::beside(size, *near, self.frames.normal.border.top, &taken, room)
            }
        };
        self.settle_in(id, rect);
    }

    /// Moves a window a little if another one is on exactly the same spot, which would hide it.
    fn step_aside(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let border = self.frames.normal.border;
        let outer = self.target(window).grown(border);
        let display = self.layout.showing(outer);
        let taken: Vec<Point> = self
            .corners(id, &display.name)
            .into_iter()
            .map(|(_, corner)| corner)
            .collect();
        if taken.contains(&outer.origin()) {
            let rect = place::beside(
                outer.size(),
                outer.origin(),
                border.top,
                &taken,
                display.usable(),
            );
            let spot = self.layout.spot(rect.shrunk(border), rect);
            let size = window.spot.size;
            self.place(id, Spot { size, ..spot });
        }
    }

    /// The corners of everything visible on a display except this window, from the back to the front. One that is
    /// maximized or on a half counts with the place that it goes back to.
    fn corners(&self, except: WindowId, display: &str) -> Vec<(WindowId, Point)> {
        self.order
            .iter()
            .filter(|id| **id != except && self.is_shown(**id))
            .filter_map(|id| self.windows.get(id))
            .map(|window| {
                match (window.maximized || window.half.is_some()) && !window.spot.size.is_empty() {
                    true => (
                        window.id,
                        self.home(window).grown(self.frames.normal.border),
                    ),
                    false => (window.id, self.outer(window)),
                }
            })
            .filter(|(_, outer)| self.layout.showing(*outer).name == display)
            .map(|(id, outer)| (id, outer.origin()))
            .collect()
    }

    /// The size with its frame of a window that is about to be placed. It is made to fit if it can be.
    fn new_size(&self, window: &Window, room: Rect) -> Size {
        let border = self.frames.normal.border;
        let wanted = match window.spot.size {
            size if size.is_empty() => Size::new(room.width / 2, room.height / 2),
            size => size,
        };
        let size = self
            .limits(window)
            .clamp(wanted.min(room.shrunk(border).size()));
        Rect::at(Point::default(), size).grown(border).size()
    }

    /// `outer` is where it goes, with its frame. If the app hasn't chosen a size yet, it still may.
    fn settle_in(&mut self, id: WindowId, outer: Rect) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let open = window.spot.size.is_empty();
        let mut spot = self
            .layout
            .spot(outer.shrunk(self.frames.normal.border), outer);
        if open {
            spot.size = Size::default();
        }
        self.place(id, spot);
    }

    /// Keeps a dialog in the middle of its parent, as long as nobody has moved it.
    fn center(&mut self, id: WindowId) {
        if self.windows.get(&id).is_some_and(|window| window.centered) {
            self.find_place(id, None);
        }
    }

    /// A window that has made itself larger moves away from the edge of the display, so that no more of it is out of sight than
    /// `before`. Its upper left corner stays in sight in any case.
    fn grow_inwards(&mut self, id: WindowId, before: Rect) {
        let Some(window) = self.windows.get(&id).filter(|window| !window.centered) else {
            return;
        };
        let outer = self.outer(window);
        let room = self.layout.showing(before).usable();
        let side = |at: i32, end: i32, before: i32, from: i32, to: i32| {
            let over = end - before.max(to);
            if over > 0 {
                at.min(from).max(at - over)
            } else {
                at
            }
        };
        let corner = Point::new(
            side(outer.x, outer.right(), before.right(), room.x, room.right()),
            side(
                outer.y,
                outer.bottom(),
                before.bottom(),
                room.y,
                room.bottom(),
            ),
        );
        if corner != outer.origin() {
            self.settle_in(id, Rect::at(corner, outer.size()));
        }
    }

    /// An app has caught up with a resize. From here on, the top left corner counts again.
    fn let_go(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        if !(window.hold_right || window.hold_bottom) {
            return;
        }
        let content = self.content(window);
        let size = window.spot.size;
        let spot = self
            .layout
            .spot(content, content.grown(self.frames.normal.border));
        self.place(id, Spot { size, ..spot });
    }

    /// The app chose its size by itself. It needn't be told.
    fn knows_size(&mut self, id: WindowId) {
        let Some(size) = self.windows.get(&id).map(|window| self.target(window)) else {
            return;
        };
        if let Some(window) = self.windows.get_mut(&id)
            && window.size == size.size()
        {
            window.told.size = Some(window.size);
        }
    }
}

/// Displays.
impl Wm {
    /// The displays that are connected and switched on. The first one is the main one: windows without a display go there.
    ///
    /// Every window goes back to its spot if that is there again, and is moved into sight if it isn't.
    pub fn set_displays(&mut self, displays: Vec<Display>) {
        let resized = |wm: &Wm| {
            let drag = wm.drag.as_ref().filter(|drag| drag.resizes())?;
            Some(wm.layout.find(&wm.here(drag.window)?.spot).0.area())
        };
        let before = resized(self);
        self.layout.set(displays);
        self.forget_goal();
        // The edge isn't where the pointer holds it any more.
        if before != resized(self) {
            self.end_drag();
        }
        self.settle();
    }

    /// Whether something lies over all windows, such as the lock screen. They stay where they are, and rest meanwhile.
    pub fn set_covered(&mut self, covered: bool) {
        self.covered = covered;
        self.touched = true;
    }

    /// Room along the edges of a display that new and maximized windows keep free.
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
        let windows = self
            .order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .map(|window| SavedWindow {
                id: window.id.0,
                app: window.app.to_string(),
                key: window.key.as_deref().map(str::to_owned),
                number: window.number,
                title: window.title.to_string(),
                parent: window.parent.map(|parent| parent.0),
                modal: window.modal,
                minimized: window.minimized,
                maximized: window.maximized,
                half: window.half,
                fullscreen: window.fullscreen.is_some(),
                fullscreen_display: window
                    .fullscreen
                    .as_ref()
                    .and_then(|fullscreen| fullscreen.display.clone()),
                spot: Some(SavedSpot::from(&window.spot)),
                attention: window.attention,
                used: window.used,
            })
            .collect();
        let active = self.waking.or(self.active).map(|id| id.0);
        SavedWindows::new(windows, active, self.next_window)
    }

    /// Starts with the windows of the compositor before this one. None of them is visible until its app has connected again
    /// and [`Wm::open`] recognizes it. Displays aren't part of it, because only this compositor knows which ones are there.
    pub fn restore(saved: SavedWindows) -> Self {
        // Larger numbers than this aren't IDs that anybody gave out.
        const LAST: u64 = 1 << 53;
        let mut wm = Wm::new();
        let (active, next) = (saved.active, saved.next);
        let windows = saved.all();
        let highest = windows
            .iter()
            .map(|window| window.id)
            .filter(|id| *id < LAST)
            .max();
        wm.next_window = highest.map_or(1, |id| id + 1).max(next.clamp(1, LAST));

        let mut parents = Vec::new();
        for window in windows {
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
                    spot: window.spot.map(Spot::from).unwrap_or_default(),
                    minimized: window.minimized,
                    maximized: window.maximized,
                    half: window.half.filter(|_| !window.maximized),
                    fullscreen: window.fullscreen.then_some(Fullscreen {
                        display: window.fullscreen_display,
                    }),
                    hold_right: false,
                    hold_bottom: false,
                    centered: false,
                    sent: None,
                    attention: window.attention,
                    silent: false,
                    here: false,
                    used: window.used.min(LAST),
                },
            );
            wm.order.push(id);
            if let Some(parent) = window.parent {
                parents.push((id, WindowId(parent)));
            }
        }
        for (id, parent) in parents {
            if wm.windows.contains_key(&parent) {
                wm.adopt(id, Some(parent));
            }
        }
        wm.waking = active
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
        let stands_in = self.waking.take().and(self.active);
        for id in missing {
            self.remove(id);
        }
        self.settle();
        // The one that was active stays away, so this one is used now.
        if let Some(active) = self.active.filter(|active| Some(*active) == stands_in) {
            self.focus(active);
        }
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

    /// The window itself, then its parent, the parent of that and so on.
    fn lineage(&self, id: WindowId) -> impl Iterator<Item = &Window> {
        std::iter::successors(self.windows.get(&id), |window| {
            self.windows.get(&window.parent?)
        })
    }

    /// The window whose state counts for this one: itself, or the one its dialog belongs to in the end.
    fn root(&self, id: WindowId) -> Option<WindowId> {
        self.lineage(id).last().map(|window| window.id)
    }

    fn is_minimized(&self, id: WindowId) -> bool {
        self.lineage(id)
            .last()
            .is_some_and(|window| window.minimized)
    }

    /// Everybody can see it, unless another window covers it.
    fn is_shown(&self, id: WindowId) -> bool {
        self.here(id).is_some() && !self.is_minimized(id)
    }

    /// Changes the parent. Sees to it that there are no circles, and that a window that is no dialog any more stays as it is.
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
        let minimized = self.is_minimized(id);
        if let Some(window) = self.windows.get_mut(&id) {
            window.parent = parent;
            if parent.is_some() {
                window.maximized = false;
                window.half = None;
            } else {
                window.minimized = minimized;
                window.centered = false;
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
        self.windows.remove(&id);
        self.order.retain(|other| *other != id);
        self.set_aside.retain(|other| *other != id);
        if self.active == Some(id) {
            self.active = None;
        }
        if self.waking == Some(id) {
            self.waking = None;
        }
    }

    /// The frame it has now. In full screen it has none, and this is the one it goes back to.
    fn frame(&self, window: &Window) -> &Frame {
        if window.maximized {
            &self.frames.maximized
        } else {
            &self.frames.normal
        }
    }

    /// The smallest and the largest content. One that is smaller by itself than a person could make it stays so.
    fn limits(&self, window: &Window) -> Limits {
        let hints = window.hints;
        let mut smallest = self.frames.normal.smallest;
        if !window.size.is_empty() {
            smallest = smallest.min(window.size);
        }
        let side = |max: i32| if max > 0 { max } else { geometry::LARGEST };
        let min = smallest.max(hints.min).max(Size::new(1, 1));
        let max = Size::new(side(hints.max.width), side(hints.max.height));
        Limits {
            min,
            max: max.max(min),
        }
    }

    /// Where the content belongs while its display doesn't decide about that, and how large it should be, whatever its app draws
    /// right now.
    fn home(&self, window: &Window) -> Rect {
        let spot = &window.spot;
        let limits = self.limits(window);
        let (display, same) = self.layout.find(spot);
        let room = display.usable().shrunk(self.frames.normal.border);
        let corner = display.area().origin().plus(spot.offset);
        let size = match spot.size {
            // Not chosen yet, so take what the app has drawn.
            size if size.is_empty() => window.size,
            size => size,
        };
        if same {
            Rect::at(corner, limits.clamp(size))
        } else {
            let size = limits.clamp(size.min(room.size()));
            place::inside(Rect::at(corner, size), room)
        }
    }

    /// Where the content belongs now and how large it should be, but for full screen.
    fn target(&self, window: &Window) -> Rect {
        if !(window.maximized || window.half.is_some()) {
            return self.home(window);
        }
        let (display, _) = self.layout.find(&window.spot);
        if let Some(half) = window.half {
            let outer = self.outer_half(window, half, display.usable());
            return outer.shrunk(self.frames.normal.border);
        }
        let room = display.usable().shrunk(self.frames.maximized.border);
        Rect::at(room.origin(), self.limits(window).clamp(room.size()))
    }

    /// The display that a window would fill.
    fn screen(&self, window: &Window, fullscreen: &Fullscreen) -> &Display {
        fullscreen
            .display
            .as_deref()
            .and_then(|name| self.layout.named(name))
            .unwrap_or_else(|| self.layout.find(&window.spot).0)
    }

    /// Where its content is on the screen.
    fn content(&self, window: &Window) -> Rect {
        if let Some(fullscreen) = &window.fullscreen {
            let area = self.screen(window, fullscreen).area();
            return match window.size {
                size if size.is_empty() => area,
                size => place::centered(size, area),
            };
        }
        let target = self.target(window);
        let mut content = match window.size {
            size if size.is_empty() => target,
            size => Rect::at(target.origin(), size),
        };
        if window.hold_right {
            content.x = target.right() - content.width;
        } else if window.half == Some(Half::Right) {
            // Whatever its app draws, it keeps to its edge of the display.
            let room = self.layout.find(&window.spot).0.usable();
            let first = room.shrunk(self.frames.normal.border).x;
            content.x = (target.right() - content.width).max(first);
        }
        if window.hold_bottom {
            content.y = target.bottom() - content.height;
        }
        if self.is_carried(window.id) {
            return content;
        }
        let handle = self.frame(window).handle(content);
        content.moved(place::reach(
            handle,
            self.layout.all().iter().map(Display::usable),
        ))
    }

    /// The content with its frame, as it is on the screen.
    fn outer(&self, window: &Window) -> Rect {
        let content = self.content(window);
        if window.fullscreen.is_some() {
            content
        } else {
            content.grown(self.frame(window).border)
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
