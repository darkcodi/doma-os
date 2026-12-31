//! Everything the compositor knows, and what happens at the end of every turn of its loop.
//!
//! One turn: something wakes the loop, such as a request from an app, a key or a timer. Handlers note what changed and return.
//! Then [`State::settle`] works out what follows from it, draws the displays that need it, tells whoever listens and sends
//! everything off. After that the loop sleeps until the next event, with no timer running unless something is about to change
//! on the screen.

use std::{collections::VecDeque, ffi::OsString};

use smithay::{
    backend::{input::InputTime, renderer::Color32F},
    desktop::{PopupGrab, PopupManager},
    reexports::{
        calloop::{LoopHandle, LoopSignal, RegistrationToken},
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Clock, IsAlive, Monotonic, SERIAL_COUNTER},
};

use crate::{
    backend::{Backend, trial::Trials},
    clients,
    cover::Cover,
    cursor::Cursor,
    decor::{Bare, Decor},
    desktop, displays,
    displays::Displays,
    notice::{Notice, Observer},
    options::Options,
    protocols::{Protocols, selection::Dragged},
    screen,
    seat::{NoSuchLayout, Seat},
    thirdparty,
    whole::Whole,
    windows::Windows,
};

/// Counts that hardly differ between two runs of the same thing. Tests compare them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Pictures that differed from the one before, on all displays.
    pub frames: u64,
    /// How much of them was drawn.
    pub damaged_pixels: u64,
    /// How often the loop woke up.
    pub wakeups: u64,
}

/// The compositor.
pub struct State {
    pub display_handle: DisplayHandle,
    pub loop_handle: LoopHandle<'static, State>,
    pub(crate) loop_signal: LoopSignal,
    pub clock: Clock<Monotonic>,
    pub stats: Stats,

    /// Empty while it is drawing.
    pub backend: Option<Box<dyn Backend>>,
    pub displays: Displays,
    /// A layout that nobody has confirmed yet.
    pub(crate) trials: Trials,
    pub windows: Windows,
    pub decor: Box<dyn Decor>,
    pub seat: Seat,
    pub cursor: Cursor,
    pub rings: crate::rings::Rings,
    pub protocols: Protocols,
    pub popups: PopupManager,

    /// Set while the session is covered.
    pub(crate) cover: Option<Cover>,
    /// The menu that has all clicks and keys.
    pub(crate) popup_grab: Option<PopupGrab<State>>,
    /// What hangs on the pointer while something is dragged between apps.
    pub(crate) dragged: Option<Dragged>,
    /// The part of the desktop that has the keyboard because it was clicked or asked for it.
    pub(crate) focused_layer: Option<WlSurface>,

    /// What the owners of these modules keep.
    pub desktop: desktop::Desktop,
    pub screen: screen::Screen,
    pub thirdparty: thirdparty::ThirdParty,
    pub answers: crate::answers::Answers,

    /// `WAYLAND_DISPLAY` for apps that are started from here. `None` if only the session manager knows it.
    pub app_socket: Option<OsString>,
    /// The same for parts of the desktop.
    pub part_socket: Option<OsString>,
    /// Nobody has signed in yet: no shortcuts, and no apps.
    pub(crate) greeter: bool,
    /// Which pictures may replace the ones that are on the displays.
    pub(crate) whole: Whole,
    /// See [`Options::app_proxy`].
    pub(crate) app_proxy: Option<i32>,
    /// Whether a program that comes through the door for the parts may see everything. Tests have an answer of their own.
    pub(crate) sees_the_screen: fn(i32) -> bool,
    pub(crate) left: clients::Left,
    /// Sockets that programs connect to. They are closed first when the compositor stops.
    pub(crate) listeners: Vec<RegistrationToken>,
    backdrop: Color32F,
    layout_changed: bool,
    notices: VecDeque<Notice>,
    observers: Vec<Observer>,
    pub(crate) after_turn: Vec<Task>,
    stopping: bool,
}

type Task = Box<dyn FnOnce(&mut State)>;

impl State {
    pub(crate) fn new(
        display_handle: DisplayHandle,
        loop_handle: LoopHandle<'static, State>,
        loop_signal: LoopSignal,
        options: &Options,
    ) -> Result<Self, NoSuchLayout> {
        let clock = displays::clock();
        let [red, green, blue] = options.backdrop;
        let seat = Seat::new(&display_handle, &options.keyboard)?;
        let mut windows = Windows::default();
        windows.wm.set_covered(options.locked);
        Ok(State {
            thirdparty: thirdparty::ThirdParty::new(&display_handle, &loop_handle, seat.handle()),
            answers: Default::default(),
            seat,
            protocols: Protocols::new(&display_handle, &clock),
            cursor: Cursor::new(options.cursor.clone()),
            rings: Default::default(),
            display_handle,
            loop_handle,
            loop_signal,
            clock,
            stats: Stats::default(),
            backend: None,
            displays: Displays::default(),
            trials: Trials::default(),
            windows,
            decor: Box::new(Bare),
            popups: PopupManager::default(),
            // From the very first frame.
            cover: options.locked.then(Cover::default),
            popup_grab: None,
            dragged: None,
            focused_layer: None,
            desktop: desktop::Desktop::default(),
            screen: screen::Screen::default(),
            app_socket: None,
            part_socket: None,
            greeter: options.greeter,
            whole: Whole::new(options.whole_within),
            app_proxy: options.app_proxy,
            sees_the_screen: doma_who::sees_the_screen,
            left: clients::Left::default(),
            listeners: Vec::new(),
            backdrop: Color32F::new(red, green, blue, 1.0),
            layout_changed: false,
            notices: VecDeque::new(),
            observers: Vec::new(),
            after_turn: Vec::new(),
            stopping: false,
        })
    }

    /// The present time, for events that no device sent.
    pub fn now(&self) -> InputTime {
        InputTime::from_micros(self.clock.now().as_micros())
    }

    /// What is behind everything.
    pub fn backdrop(&self) -> Color32F {
        self.backdrop
    }

    pub fn set_backdrop(&mut self, [red, green, blue]: [f32; 3]) {
        self.backdrop = Color32F::new(red, green, blue, 1.0);
        self.redraw_all();
    }

    /// Something is in another place than before, appeared or went. The pointer, the keyboard, popups and the scale of
    /// surfaces follow at the end of this turn.
    pub fn layout_changed(&mut self) {
        self.layout_changed = true;
    }

    /// Leaves a notice for everybody who listens. They get it at the end of this turn.
    pub fn tell(&mut self, notice: Notice) {
        self.notices.push_back(notice);
    }

    /// Calls this with every notice from now on.
    pub fn observe(&mut self, observer: impl FnMut(&mut State, &Notice) + 'static) {
        self.observers.push(Box::new(observer));
    }

    /// Runs this once everything has followed from what happened in this turn: windows have moved, displays have drawn, notices
    /// were delivered and apps have got their events. For answers like "done". What it changes belongs to the next turn, so it
    /// should change nothing.
    pub fn after_turn(&mut self, task: impl FnOnce(&mut State) + 'static) {
        self.after_turn.push(Box::new(task));
    }

    /// Ends the loop after this turn. Everybody hears [`Notice::Stopping`] before.
    pub fn stop(&mut self) {
        if !std::mem::replace(&mut self.stopping, true) {
            self.tell(Notice::Stopping);
        }
    }

    /// The end of a turn.
    pub(crate) fn settle(&mut self) {
        self.stats.wakeups += 1;
        self.notice_who_left();
        // What one part does can matter to another one. This ends by itself, unless two of them argue.
        const ROUNDS: usize = 16;
        for round in 0.. {
            self.settle_windows();
            self.popups.cleanup();
            self.end_popup_grab();
            self.settle_layout();
            if std::mem::take(&mut self.cursor.changed) {
                self.redraw_pointer();
            }
            self.draw_queued();
            if !self.unsettled() {
                break;
            }
            if round == ROUNDS {
                tracing::warn!("Something changes again and again. The rest has to wait a moment.");
                break;
            }
            self.deliver();
        }
        if let Some(leds) = self.seat.leds.take()
            && let Some(backend) = &mut self.backend
        {
            backend.set_leds(leds);
        }
        desktop::settled(self);
        screen::settled(self);
        self.follow_drag();
        self.tell_reader();
        if let Err(error) = self.display_handle.flush_clients() {
            tracing::warn!("Programs didn't get their events: {error}");
        }
        for task in std::mem::take(&mut self.after_turn) {
            task(self);
        }
        if self.unsettled() {
            // One of them did change something. Without this, it would wait for the next event.
            self.loop_signal.wakeup();
        }
        if self.stopping {
            self.loop_signal.stop();
        }
    }

    /// Whether something that happened hasn't been followed up yet.
    pub(crate) fn unsettled(&self) -> bool {
        !self.notices.is_empty()
            || self.windows_pending()
            || self.layout_changed
            || self.cursor.changed
            || self.displays.any_queued()
    }

    fn notice_who_left(&mut self) {
        let left = match self.left.lock() {
            Ok(mut left) => std::mem::take(&mut *left),
            Err(_) => return,
        };
        if !left.is_empty() {
            self.protocols.helpers.remove_departed(&self.display_handle);
        }
        for pid in left {
            self.tell(Notice::ClientLeft { pid });
        }
        self.forget_dead_clipboard();
    }

    fn settle_layout(&mut self) {
        if !std::mem::take(&mut self.layout_changed) {
            return;
        }
        self.sights_may_differ();
        if self
            .focused_layer
            .as_ref()
            .is_some_and(|surface| !surface.alive())
        {
            self.focused_layer = None;
        }
        self.follow_with_popups();
        self.update_surface_displays();
        self.update_pointer_focus();
        if self.popup_grab.is_none() {
            self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        }
    }

    fn deliver(&mut self) {
        // Only what is there now. An answer to it is delivered in the next round.
        for notice in std::mem::take(&mut self.notices) {
            desktop::notice(self, &notice);
            screen::notice(self, &notice);
            thirdparty::notice(self, &notice);
            let mut observers = std::mem::take(&mut self.observers);
            for observer in &mut observers {
                observer(self, &notice);
            }
            // Somebody may have begun to listen meanwhile.
            observers.append(&mut self.observers);
            self.observers = observers;
        }
    }

    /// A surface is gone, whatever it was.
    pub(crate) fn surface_gone(&mut self, surface: &WlSurface) {
        if self.focused_layer.as_ref() == Some(surface) {
            self.focused_layer = None;
        }
        if self
            .dragged
            .as_ref()
            .is_some_and(|dragged| dragged.surface == *surface)
        {
            self.dragged = None;
        }
        if let Some(cover) = &mut self.cover {
            cover.surfaces.retain(|(_, other)| other != surface);
        }
        self.layout_changed();
        self.redraw_all();
    }
}
