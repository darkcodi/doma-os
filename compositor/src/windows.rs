//! Between the apps and [`crate::wm`]. That module knows where every window is and nothing about Wayland. This one tells it
//! what apps do, and tells apps, displays and frames what came out of it.
//!
//! Whoever wants something of a window calls a method here, such as [`State::activate_window`]. They all take a
//! [`WindowId`], and one that is gone changes nothing.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::{PopupManager, Window},
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::State as Told,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::{
    clients,
    decor::{Decor, Dress, Fill},
    notice::Notice,
    scene::Shown,
    state::State,
    thirdparty::icon::Icon,
    wm::{self, Ask, Direction, Hints, Info, NewWindow, Part, StackId, WindowId, Wm},
};

/// What an app asked for before its window had a picture.
#[derive(Debug, Clone, Default)]
struct Wishes {
    zoomed: bool,
    fullscreen: bool,
    /// The display it wants to fill.
    display: Option<String>,
    minimized: bool,
    key: Option<String>,
    modal: bool,
    /// From the app proxy, see `wm::NewWindow::number`.
    number: Option<u32>,
}

/// A window of an app, with or without a picture.
#[derive(Debug)]
struct Entry {
    window: Window,
    /// `None` until it shows something.
    id: Option<WindowId>,
    wishes: Wishes,
    /// The latest thing it was told. A picture that comes after its answer is up to date.
    told: Option<Serial>,
    /// It asked for something and has to be answered, even if nothing changes.
    owed: bool,
    /// What the app said about sizes last.
    hints: Hints,
    /// The outline of everything it draws, and how many surfaces that takes.
    shape: (Rectangle<i32, Logical>, usize),
    /// Behind a picture that is smaller than the display it fills.
    black: Fill,
}

impl Entry {
    fn toplevel(&self) -> Option<&ToplevelSurface> {
        self.window.toplevel()
    }

    fn is(&self, surface: &WlSurface) -> bool {
        self.toplevel()
            .is_some_and(|toplevel| toplevel.wl_surface() == surface)
    }
}

/// Going through the windows with `Super+Tab`, in the order they had when it began.
#[derive(Debug)]
struct Switch {
    windows: Vec<WindowId>,
    at: usize,
}

/// All windows.
#[derive(Debug, Default)]
pub struct Windows {
    /// Where they are and which one is active. Read from it whatever you like. To change something, use the methods of
    /// [`State`], or call [`State::windows_changed`] afterwards.
    pub wm: Wm,
    entries: Vec<Entry>,
    styles: HashMap<WindowId, String>,
    labels: HashMap<WindowId, String>,
    /// Icons that windows brought themselves.
    icons: HashMap<WindowId, Arc<Icon>>,
    switch: Option<Switch>,
    drop: Option<wm::Drop>,
    /// Stacks whose frame was laid out.
    framed: HashSet<StackId>,
    changed: bool,
}

impl Windows {
    fn entry(&self, id: WindowId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == Some(id))
    }

    fn entry_of(&mut self, surface: &WlSurface) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.is(surface))
    }

    /// The window a toplevel surface belongs to, once it shows something.
    pub fn of_surface(&self, surface: &WlSurface) -> Option<WindowId> {
        self.entries.iter().find(|entry| entry.is(surface))?.id
    }

    pub fn surface(&self, id: WindowId) -> Option<WlSurface> {
        let toplevel = self.entry(id)?.toplevel()?;
        Some(toplevel.wl_surface().clone())
    }

    /// Smithay's side of a window: its surfaces, popups and sizes.
    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.entry(id).map(|entry| &entry.window)
    }

    pub fn info(&self, id: WindowId) -> Option<Info> {
        self.wm.info(id)
    }
}

pub(crate) fn from_rect(rect: wm::Rect) -> Rectangle<i32, Logical> {
    Rectangle::new((rect.x, rect.y).into(), (rect.width, rect.height).into())
}

/// What the app says about sizes.
fn hints(toplevel: &ToplevelSurface) -> Hints {
    let (min, max) = with_states(toplevel.wl_surface(), |states| {
        let mut state = states.cached_state.get::<SurfaceCachedState>();
        let state = state.current();
        (state.min_size, state.max_size)
    });
    Hints {
        min: wm::Size::new(min.w, min.h),
        max: wm::Size::new(max.w, max.h),
        ..Hints::default()
    }
}

/// Title and app ID, as far as the app has said them.
fn names(toplevel: &ToplevelSurface) -> (String, String) {
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let Some(role) = data.and_then(|data| data.lock().ok()) else {
            return Default::default();
        };
        (
            role.title.clone().unwrap_or_default(),
            role.app_id.clone().unwrap_or_default(),
        )
    })
}

fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

/// Opening, closing and pictures: what `xdg_shell` reports.
impl State {
    pub(crate) fn window_created(&mut self, toplevel: ToplevelSurface) {
        self.windows.entries.push(Entry {
            window: Window::new_wayland_window(toplevel),
            id: None,
            wishes: Wishes::default(),
            told: None,
            owed: false,
            hints: Hints::default(),
            shape: Default::default(),
            black: Fill::new(Rectangle::default(), [0.0, 0.0, 0.0, 1.0]),
        });
    }

    pub(crate) fn window_destroyed(&mut self, toplevel: &ToplevelSurface) {
        let gone = |entry: &Entry| entry.toplevel() == Some(toplevel);
        if let Some(index) = self.windows.entries.iter().position(gone) {
            let entry = self.windows.entries.remove(index);
            if let Some(id) = entry.id {
                self.forget_window(id);
            }
        }
    }

    fn forget_window(&mut self, id: WindowId) {
        crate::desktop::window_closes(self, id);
        self.windows.styles.remove(&id);
        self.windows.icons.remove(&id);
        self.windows.labels.remove(&id);
        self.windows.wm.close(id);
        self.windows_changed();
    }

    /// A window has committed, or something in it. `root` is its own surface. Returns whether it was a window.
    pub(crate) fn toplevel_committed(&mut self, root: &WlSurface, surface: &WlSurface) -> bool {
        let Some(entry) = self.windows.entry_of(root) else {
            return false;
        };
        let window = entry.window.clone();
        let (id, told) = (entry.id, entry.told);
        window.on_commit();
        let mut surfaces = 0;
        window.with_surfaces(|_, _| surfaces += 1);
        let shape = (window.bbox(), surfaces);
        let changed_shape = std::mem::replace(&mut entry.shape, shape) != shape;
        let Some(toplevel) = window.toplevel().cloned() else {
            return true;
        };
        match (id, has_picture(root)) {
            (None, false) => {
                if !toplevel.is_initial_configure_sent() {
                    self.tell_first_size(root);
                }
            }
            (None, true) => self.open_window(root, &toplevel),
            (Some(id), false) => {
                // It took its picture away, which closes the window. The app can show it again as a new one.
                if let Some(entry) = self.windows.entry_of(root) {
                    entry.id = None;
                    entry.told = None;
                    entry.wishes = Wishes::default();
                }
                self.forget_window(id);
            }
            (Some(id), true) => {
                if surface == root {
                    let answered = toplevel
                        .with_cached_state(|state| state.last_acked.as_ref().map(|ack| ack.serial));
                    let up_to_date = match (told, answered) {
                        (Some(told), Some(answered)) => answered.is_no_older_than(&told),
                        _ => true,
                    };
                    let size = window.geometry().size;
                    let hints = hints(&toplevel);
                    if let Some(entry) = self.windows.entry_of(root)
                        && std::mem::replace(&mut entry.hints, hints) != hints
                    {
                        self.windows.wm.set_hints(id, hints);
                    }
                    self.windows
                        .wm
                        .committed(id, wm::Size::new(size.w, size.h), up_to_date);
                    self.windows_changed();
                }
                if changed_shape {
                    self.layout_changed();
                }
                self.redraw_window(id);
            }
        }
        true
    }

    fn new_window(&self, surface: &WlSurface, toplevel: &ToplevelSurface) -> Option<NewWindow> {
        let entry = self
            .windows
            .entries
            .iter()
            .find(|entry| entry.is(surface))?;
        let (title, app) = names(toplevel);
        let size = entry.window.geometry().size;
        Some(NewWindow {
            app,
            key: entry.wishes.key.clone(),
            number: entry.wishes.number,
            title,
            pid: surface
                .client()
                .and_then(|client| clients::pid(&client))
                .and_then(|pid| u32::try_from(pid).ok()),
            parent: toplevel
                .parent()
                .and_then(|parent| self.windows.of_surface(&parent)),
            modal: entry.wishes.modal,
            hints: hints(toplevel),
            size: wm::Size::new(size.w, size.h),
            // Otherwise the display with the active window, and without one the display with the pointer.
            display: entry.wishes.display.clone().or_else(|| {
                let nothing_active = self.windows.wm.active().is_none();
                let output = self.displays.near(self.seat.pointer_location());
                output.filter(|_| nothing_active).map(Output::name)
            }),
            beside: self.window_beside(surface, entry.wishes.key.as_deref()),
            quiet: false,
            zoomed: entry.wishes.zoomed,
            fullscreen: entry.wishes.fullscreen,
        })
    }

    /// Before the first picture, the app hears which size it should have.
    fn tell_first_size(&mut self, surface: &WlSurface) {
        let Some(toplevel) = self
            .windows
            .entry_of(surface)
            .and_then(|entry| entry.toplevel().cloned())
        else {
            return;
        };
        let Some(new) = self.new_window(surface, &toplevel) else {
            return;
        };
        let ask = self.windows.wm.first_ask(&new);
        self.apply(&toplevel, &ask);
        let serial = toplevel.send_configure();
        if let Some(entry) = self.windows.entry_of(surface) {
            entry.told = Some(serial);
            entry.owed = false;
        }
    }

    fn open_window(&mut self, surface: &WlSurface, toplevel: &ToplevelSurface) {
        let Some(new) = self.new_window(surface, toplevel) else {
            return;
        };
        let id = self.windows.wm.open(new);
        let Some(entry) = self.windows.entry_of(surface) else {
            return;
        };
        entry.id = Some(id);
        if std::mem::take(&mut entry.wishes.minimized) {
            self.windows.wm.minimize(id);
        }
        self.leave_layer_for_new_window();
        self.windows_changed();
    }

    /// Puts what the app should know into the next configure.
    fn apply(&self, toplevel: &ToplevelSurface, ask: &Ask) {
        toplevel.with_pending_state(|state| {
            state.size = ask.size.map(|size| (size.width, size.height).into());
            state.bounds =
                (!ask.bounds.is_empty()).then(|| (ask.bounds.width, ask.bounds.height).into());
            for (told, on) in [
                (Told::Activated, ask.active),
                (Told::Maximized, ask.zoomed),
                (Told::Fullscreen, ask.fullscreen),
                (Told::Resizing, ask.resizing),
                (Told::Suspended, ask.hidden),
            ] {
                if on {
                    state.states.set(told);
                } else {
                    state.states.unset(told);
                }
            }
            if !ask.fullscreen {
                state.fullscreen_output = None;
            }
        });
    }
}

/// What came out of it.
impl State {
    /// Something in [`Windows::wm`] was changed. The rest follows at the end of this turn.
    pub fn windows_changed(&mut self) {
        self.windows.changed = true;
    }

    pub(crate) fn windows_pending(&self) -> bool {
        self.windows.changed
    }

    /// Tells apps, frames, displays and listeners what is different. Part of [`State::settle`].
    pub(crate) fn settle_windows(&mut self) {
        if !std::mem::take(&mut self.windows.changed) {
            return;
        }
        // A frame that was laid out again can move a window, and that can't go on forever.
        const ROUNDS: usize = 8;
        for _ in 0..ROUNDS {
            let changes = self.windows.wm.take_changes();
            let dropped = self.settle_drop();
            if changes.is_empty() && !dropped {
                break;
            }
            for stack in &changes.frames {
                self.lay_out(*stack);
            }
            for (id, ask) in &changes.asks {
                self.tell_window(*id, ask);
            }
            for rect in &changes.damage {
                self.redraw_area(from_rect(*rect));
            }
            let elsewhere = [&changes.shown, &changes.hidden, &changes.moved];
            if elsewhere
                .into_iter()
                .flatten()
                .any(|id| self.has_popup(*id))
            {
                // A menu can reach onto a display that its window isn't on.
                self.redraw_all();
            }
            self.announce(&changes);
            self.layout_changed();
        }
        self.answer_debts();
        self.forget_lost_drag();
    }

    fn announce(&mut self, changes: &wm::Changes) {
        for id in &changes.opened {
            self.tell(Notice::WindowOpened(*id));
        }
        for id in &changes.closed {
            self.tell(Notice::WindowClosed(*id));
        }
        // Also when a window has joined another stack.
        let Windows { framed, wm, .. } = &mut self.windows;
        for stack in framed.extract_if(|stack| wm.stack_info(*stack).is_none()) {
            self.decor.forget(stack);
        }
        for id in &changes.changed {
            if !changes.opened.contains(id) {
                self.tell(Notice::WindowChanged(*id));
            }
        }
        if let Some((_, now)) = changes.active {
            self.tell(Notice::ActiveChanged(now));
            self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        }
        if let Some((_, now)) = changes.workspace {
            self.tell(Notice::WorkspaceChanged(now));
        }
        if changes.places {
            self.tell(Notice::PlacesChanged);
        }
    }

    fn tell_window(&mut self, id: WindowId, ask: &Ask) {
        let Some(toplevel) = self
            .windows
            .entry(id)
            .and_then(|entry| entry.toplevel().cloned())
        else {
            return;
        };
        self.apply(&toplevel, ask);
        let serial = toplevel.send_pending_configure();
        if let Some(entry) = self
            .windows
            .entries
            .iter_mut()
            .find(|entry| entry.id == Some(id))
            && serial.is_some()
        {
            entry.told = serial;
            entry.owed = false;
        }
    }

    /// The protocol wants an answer to some requests, also if nothing comes of them.
    fn answer_debts(&mut self) {
        for entry in &mut self.windows.entries {
            if std::mem::take(&mut entry.owed)
                && let Some(toplevel) = entry.window.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                entry.told = Some(toplevel.send_configure());
            }
        }
    }

    fn lay_out(&mut self, stack: StackId) {
        if let Some(dress) = self.dress(stack)
            && !dress.stack.fullscreen
        {
            self.windows.framed.insert(stack);
            let frame = self.decor.layout(&dress);
            self.windows.wm.set_frame(stack, frame);
        }
    }

    /// A window that is held over the tabs of another one: both frames may show it.
    fn settle_drop(&mut self) -> bool {
        let now = self.windows.wm.drop_target();
        let before = std::mem::replace(&mut self.windows.drop, now);
        if now == before {
            return false;
        }
        for drop in [before, now].into_iter().flatten() {
            self.lay_out(drop.onto);
            self.redraw_stack(drop.onto);
        }
        true
    }

    /// What the frame around a stack has to know.
    pub fn dress(&self, stack: StackId) -> Option<Dress> {
        let info = self.windows.wm.stack_info(stack)?;
        let apps = info
            .tabs
            .iter()
            .map(|tab| {
                let info = self.windows.wm.info(tab.window);
                info.map(|info| info.app.to_string()).unwrap_or_default()
            })
            .collect();
        let style = self.windows.styles.get(&info.front);
        let label = self.windows.labels.get(&info.front);
        Some(Dress {
            apps,
            drop: self
                .windows
                .drop
                .filter(|drop| drop.onto == stack)
                .map(|drop| drop.index),
            style: style.cloned().unwrap_or_default(),
            label: label.cloned().unwrap_or_default(),
            dialog: self
                .windows
                .wm
                .info(info.front)
                .is_some_and(|info| info.parent.is_some() || info.modal),
            icon: self.windows.icons.get(&info.front).cloned(),
            stack: info,
        })
    }

    /// Puts another module in charge of tabs and frames.
    pub fn set_decor(&mut self, decor: Box<dyn Decor>) {
        self.decor = decor;
        self.dress_all();
    }

    /// Reads colors, fonts and sizes again.
    pub fn reload_decor(&mut self) {
        self.decor.reload();
        self.dress_all();
    }

    fn dress_all(&mut self) {
        let (frame, tab) = self.decor.usual();
        self.windows.wm.set_usual_frame(frame, tab);
        let stacks: Vec<StackId> = self.windows.wm.windows().map(|info| info.stack).collect();
        for stack in stacks {
            self.lay_out(stack);
        }
        self.windows_changed();
        self.redraw_all();
    }

    /// The displays have changed, or how much of them is taken.
    pub(crate) fn arrange_windows(&mut self) {
        let displays = self
            .displays
            .outputs()
            .map(|output| {
                let display = crate::displays::describe(output);
                let area = crate::displays::geometry(output);
                let free = smithay::desktop::layer_map_for_output(output).non_exclusive_zone();
                wm::Display {
                    name: display.name,
                    x: display.x,
                    y: display.y,
                    width: display.width,
                    height: display.height,
                    scale: display.scale,
                    rotation: display.rotation,
                    reserved: wm::Insets::new(
                        free.loc.x,
                        free.loc.y,
                        area.size.w - free.loc.x - free.size.w,
                        area.size.h - free.loc.y - free.size.h,
                    ),
                }
            })
            .collect();
        self.windows.wm.set_displays(displays);
        self.windows_changed();
    }
}

/// What is where.
impl State {
    /// Every window that shows, from front to back.
    pub fn shown_windows(&self) -> Vec<Shown> {
        self.windows
            .wm
            .drawn()
            .into_iter()
            .rev()
            .filter_map(|drawn| {
                let entry = self.windows.entry(drawn.window)?;
                let dress = match drawn.fullscreen {
                    Some(_) => None,
                    None => self.dress(drawn.stack),
                };
                Some(Shown {
                    id: drawn.window,
                    stack: drawn.stack,
                    window: entry.window.clone(),
                    content: from_rect(drawn.content),
                    whole: drawn
                        .pieces()
                        .map(from_rect)
                        .reduce(Rectangle::merge)
                        .unwrap_or_default(),
                    fullscreen: drawn.fullscreen.map(from_rect),
                    black: entry.black.clone(),
                    dress,
                })
            })
            .collect()
    }

    /// Tabs and frames at this spot, from front to back.
    pub(crate) fn decor_hits(&self, at: Point<f64, Logical>) -> Vec<(StackId, WindowId, Part)> {
        if self.is_covered() {
            return Vec::new();
        }
        self.windows
            .wm
            .hits(wm::Point::floor(at.x, at.y))
            .filter(|hit| hit.part != Part::Content)
            .filter_map(|hit| {
                Some((
                    self.windows.wm.info(hit.window)?.stack,
                    hit.window,
                    hit.part,
                ))
            })
            .collect()
    }

    pub fn window_content(&self, id: WindowId) -> Option<Rectangle<i32, Logical>> {
        Some(from_rect(self.windows.wm.info(id)?.content))
    }

    /// The surface of the active window.
    pub(crate) fn active_surface(&self) -> Option<WlSurface> {
        self.windows
            .surface(self.windows.wm.active()?)
            .filter(IsAlive::alive)
    }

    /// The display a window will most likely open on. It draws for that scale from the start.
    pub(crate) fn expected_display(&self, root: &WlSurface) -> Option<Output> {
        let placed = self
            .items()
            .iter()
            .find(|item| item.root().is_some_and(|(surface, _)| surface == *root))
            .and_then(|item| self.main_display(item));
        placed
            .or_else(|| {
                let active = self.windows.wm.active()?;
                let display = self.windows.wm.display_of(active)?;
                self.displays.named(&display.name).cloned()
            })
            .or_else(|| self.displays.near(self.seat.pointer_location()).cloned())
    }

    /// The surfaces of windows that can't be seen, with their popups.
    pub(crate) fn hidden_surfaces(&self) -> Vec<(WlSurface, Vec<WlSurface>)> {
        self.windows
            .entries
            .iter()
            .filter(|entry| {
                self.is_covered()
                    || !entry
                        .id
                        .and_then(|id| self.windows.wm.info(id))
                        .is_some_and(|info| info.visible)
            })
            .filter_map(|entry| {
                let surface = entry.toplevel()?.wl_surface().clone();
                let popups = PopupManager::popups_for_surface(&surface)
                    .map(|(popup, _)| popup.wl_surface().clone())
                    .collect();
                Some((surface, popups))
            })
            .collect()
    }

    /// Whether this surface is a window's own, or one below it or a popup of it.
    pub(crate) fn belongs_to(&self, surface: Option<&WlSurface>, id: WindowId) -> bool {
        match (surface, self.windows.surface(id)) {
            (Some(surface), Some(window)) => surface.id().same_client_as(&window.id()),
            _ => false,
        }
    }

    fn has_popup(&self, id: WindowId) -> bool {
        let surface = self.windows.surface(id);
        surface.is_some_and(|surface| PopupManager::popups_for_surface(&surface).next().is_some())
    }

    fn redraw_window(&mut self, id: WindowId) {
        let area = self
            .shown_windows()
            .into_iter()
            .find(|shown| shown.id == id)
            .map(|shown| {
                let mut whole = shown.window.bbox();
                whole.loc += shown.content.loc - shown.window.geometry().loc;
                whole.merge(shown.whole)
            });
        if let Some(area) = area {
            self.redraw_area(area);
        }
    }

    pub(crate) fn redraw_stack(&mut self, stack: StackId) {
        let area = self
            .windows
            .wm
            .drawn()
            .into_iter()
            .find(|drawn| drawn.stack == stack)
            .and_then(|drawn| drawn.pieces().map(from_rect).reduce(Rectangle::merge));
        if let Some(area) = area {
            self.redraw_area(area);
        }
    }
}

/// What people and other programs want of a window.
impl State {
    /// Brings it to the front and gives it the keyboard, from whatever workspace it is on.
    pub fn activate_window(&mut self, id: WindowId) {
        self.windows.wm.activate(id);
        self.windows_changed();
    }

    /// No window is active until one is picked again.
    pub fn activate_desktop(&mut self) {
        self.windows.wm.activate_desktop();
        self.windows_changed();
    }

    /// Asks the app to close it.
    pub fn close_window(&mut self, id: WindowId) {
        if let Some(toplevel) = self.windows.entry(id).and_then(Entry::toplevel) {
            toplevel.send_close();
        }
    }

    pub fn zoom_window(&mut self, id: WindowId) {
        self.windows.wm.zoom(id);
        self.windows_changed();
    }

    pub fn minimize_window(&mut self, id: WindowId) {
        self.windows.wm.minimize(id);
        self.windows_changed();
    }

    pub fn send_window_to_back(&mut self, id: WindowId) {
        self.windows.wm.send_to_back(id);
        self.windows_changed();
    }

    /// Another word for [`Dress::style`]. An empty one is the usual frame.
    pub fn set_window_style(&mut self, id: WindowId, style: &str) {
        self.dress_window(id, style, |windows| &mut windows.styles);
    }

    /// Reads the icon that a window brought, for its title.
    pub(crate) fn dress_icon(&mut self, id: WindowId) {
        let icon = self.window_icon(id);
        self.set_window_icon(id, icon);
    }

    /// The icon in the title of this window. Without one, it is the icon of its app.
    pub fn set_window_icon(&mut self, id: WindowId, icon: Option<Icon>) {
        if self.windows.icons.get(&id).map(|icon| &**icon) == icon.as_ref() {
            return;
        }
        match icon {
            Some(icon) => self.windows.icons.insert(id, Arc::new(icon)),
            None => self.windows.icons.remove(&id),
        };
        if let Some(info) = self.windows.wm.info(id) {
            self.redraw_stack(info.stack);
        }
    }

    /// Another text for [`Dress::label`]. An empty one takes it away.
    pub fn set_window_label(&mut self, id: WindowId, label: &str) {
        self.dress_window(id, label, |windows| &mut windows.labels);
    }

    fn dress_window(
        &mut self,
        id: WindowId,
        word: &str,
        words: impl Fn(&mut Windows) -> &mut HashMap<WindowId, String>,
    ) {
        let Some(info) = self.windows.wm.info(id) else {
            return;
        };
        let words = words(&mut self.windows);
        if words.get(&id).map_or("", String::as_str) == word {
            return;
        }
        if word.is_empty() {
            words.remove(&id);
        } else {
            words.insert(id, word.to_owned());
        }
        self.lay_out(info.stack);
        self.windows_changed();
        self.redraw_stack(info.stack);
    }

    pub fn go_to_workspace(&mut self, workspace: u32) -> Result<(), wm::Refusal> {
        self.windows.wm.switch_workspace(workspace)?;
        self.windows_changed();
        Ok(())
    }

    pub(crate) fn go_to_workspace_beside(&mut self, direction: Direction) {
        if let Some(workspace) = self.windows.wm.neighbor(direction)
            && let Err(refusal) = self.go_to_workspace(workspace)
        {
            tracing::debug!("{refusal}");
        }
    }

    /// `Super+Tab`: the window used before this one, then the one before that, for as long as `Super` is held.
    pub(crate) fn switch_window(&mut self, back: bool) {
        let mut switch = self.windows.switch.take().unwrap_or_else(|| Switch {
            windows: self.windows.wm.by_use(),
            // Without an active window, the first press goes to the one used last.
            at: match self.windows.wm.active() {
                Some(_) => 0,
                None => usize::MAX,
            },
        });
        switch
            .windows
            .retain(|id| self.windows.wm.info(*id).is_some());
        let count = switch.windows.len();
        if count == 0 {
            return;
        }
        switch.at = match (switch.at, back) {
            (usize::MAX, false) => 0,
            (usize::MAX, true) => count - 1,
            (at, false) => (at + 1) % count,
            (at, true) => (at.min(count) + count - 1) % count,
        };
        let id = switch.windows[switch.at];
        self.windows.switch = Some(switch);
        self.activate_window(id);
    }

    pub(crate) fn end_window_switch(&mut self) {
        self.windows.switch = None;
    }
}

/// What an app asks for its own window.
impl State {
    /// Changes the window of a surface, or what is remembered for it as long as it has no picture.
    fn ask_for(
        &mut self,
        toplevel: &ToplevelSurface,
        now: impl FnOnce(&mut Wm, WindowId),
        later: impl FnOnce(&mut Wishes),
    ) {
        let surface = toplevel.wl_surface().clone();
        let Some(entry) = self.windows.entry_of(&surface) else {
            return;
        };
        entry.owed = true;
        match entry.id {
            Some(id) => now(&mut self.windows.wm, id),
            None => {
                later(&mut entry.wishes);
                if toplevel.is_initial_configure_sent() {
                    self.tell_first_size(&surface);
                }
            }
        }
        self.windows_changed();
    }

    pub(crate) fn app_zooms(&mut self, toplevel: &ToplevelSurface, on: bool) {
        self.ask_for(
            toplevel,
            |wm, id| wm.set_zoomed(id, on),
            |wishes| wishes.zoomed = on,
        );
    }

    pub(crate) fn app_fills(
        &mut self,
        toplevel: &ToplevelSurface,
        on: bool,
        output: Option<Output>,
    ) {
        let display = output.map(|output| output.name());
        let name = display.clone();
        self.ask_for(
            toplevel,
            move |wm, id| wm.set_fullscreen(id, on, name.as_deref()),
            move |wishes| {
                wishes.fullscreen = on;
                wishes.display = display;
            },
        );
    }

    pub(crate) fn app_minimizes(&mut self, toplevel: &ToplevelSurface) {
        self.ask_for(
            toplevel,
            |wm, id| wm.minimize(id),
            |wishes| wishes.minimized = true,
        );
    }

    pub(crate) fn app_sets_key(&mut self, surface: &WlSurface, key: String) {
        let Some(entry) = self.windows.entry_of(surface) else {
            return;
        };
        entry.wishes.key = Some(key.clone());
        if let Some(id) = entry.id {
            self.windows.wm.set_key(id, Some(&key));
            self.windows_changed();
        }
    }

    /// The app proxy says which window this is. It does so before anything else is known about it.
    pub(crate) fn proxy_numbers(&mut self, surface: &WlSurface, number: u32) {
        if let Some(entry) = self.windows.entry_of(surface) {
            entry.wishes.number = Some(number);
        }
    }

    pub(crate) fn app_sets_modal(&mut self, surface: &WlSurface, modal: bool) {
        let Some(entry) = self.windows.entry_of(surface) else {
            return;
        };
        entry.wishes.modal = modal;
        if let Some(id) = entry.id {
            self.windows.wm.set_modal(id, modal);
            self.windows_changed();
        }
    }

    pub(crate) fn app_renames(&mut self, toplevel: &ToplevelSurface) {
        let Some(id) = self.windows.of_surface(toplevel.wl_surface()) else {
            return;
        };
        let (title, app) = names(toplevel);
        self.windows.wm.set_title(id, &title);
        self.windows.wm.set_app(id, &app);
        self.windows_changed();
    }

    pub(crate) fn app_sets_parent(&mut self, toplevel: &ToplevelSurface) {
        let Some(id) = self.windows.of_surface(toplevel.wl_surface()) else {
            return;
        };
        let parent = toplevel
            .parent()
            .and_then(|parent| self.windows.of_surface(&parent));
        self.windows.wm.set_parent(id, parent);
        self.windows_changed();
    }
}
