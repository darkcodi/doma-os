//! Runs an app without knowing where its windows are shown. The shell gives it input from Wayland and shows its
//! pictures. The harness does the same in memory.

mod build;
mod drag;
mod glide;
mod input;
mod menus;
mod records;
mod tips;
mod tree;
mod trial;
mod windows;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use doma_desktop::{ToCompositor, WindowAction};
use doma_look::LookPlace;
use serde_json::{Value, json};

use records::Records;

use crate::{
    app::{
        App, AppInfo, Cx, Extent, Holds, Keyboard, Kind, MenuItem, Start, Told, Waker, WindowSpec,
    },
    art::Art,
    collections::Carried,
    control::{Cursor, MenuPlace, TextArea},
    draw::Drawn,
    event::{Event, Mods, MouseButton, What},
    geometry::{Point, Rect, Region, Size},
    layout::Element,
    look::Look,
    memory::Memory,
    paint::{Canvas, Painter},
    preferences::Preferences,
    runner::{AnyApp, Runner, Wanted},
    text::TextEngine,
};

pub(crate) type WinId = u64;

/// Travels with the data so two replies can arrive in either order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PasteTo {
    window: WinId,
    key: u64,
    target: String,
}

/// What the host wants from whoever shows its windows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Request {
    /// Show this window. Its size is [`Host::wanted_size`].
    Open(WinId),
    Close(WinId),
    /// The title, or something else in its spec, is different.
    Changed(WinId),
    /// Its content wants another size.
    Resize(WinId),
    Cursor(WinId, Cursor),
    Copy(Carried),
    CopyPrivate(crate::app::PrivateText),
    ForgetPrivate,
    /// Something was selected, for the middle button.
    OfferMarked(String),
    /// This window wants to be seen.
    Ring(WinId),
    /// The button is down on the title of this window. The desktop moves it from here on.
    MoveWindow(WinId),
    /// Tell the session that this has happened. It may play something.
    Sound(&'static str),
    /// Answer with [`Host::pasted_marked`].
    PasteMarked,
    /// Answer with [`Host::pasted_files`].
    PasteFiles,
    /// Answer with [`Host::pasted`].
    Paste,
    /// Answer with [`Host::pasted_as`].
    PasteAs(&'static [&'static str], PasteTo, u64),
    /// Answer with [`Host::token`]: the name by which other programs know this window.
    Handle(WinId, u64),
    TextArea(WinId, Option<TextArea>),
    /// The control that something is dragged over would take it in this form, or wouldn't.
    Accept(WinId, Option<String>),
    /// Something is dragged out of this window. See [`Host::drag`].
    Drag(WinId),
    /// The person thought better of it.
    DragOver,
    /// Answer with [`Host::token`].
    Token(u64),
    /// This window wants every key, also those of the desktop, or doesn't want them any more.
    AllKeys(WinId, bool),
    /// Do this to a window on the desktop.
    Window(WinId, WindowAction),
    Desktop(Box<ToCompositor>),
    /// Write [`Host::saved`] to the disk.
    Save,
    Quit,
}

/// How often things happened, to prove that nothing happens at rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub wakeups: u64,
    pub views: u64,
    pub layouts: u64,
    /// Texts laid out for the first time.
    pub texts: u64,
    pub frames: u64,
    pub damaged_pixels: u64,
}

/// What has to be made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Mark {
    #[default]
    Nothing,
    /// Something looks different in its place: hover, focus.
    Paint,
    /// Sizes or places are different: window size, scrolling, the look.
    Layout,
    /// The app's state is different.
    State,
}

/// A display, in logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Display {
    pub name: String,
    pub size: (f32, f32),
}

pub(crate) enum Content {
    App,
    /// An open menu. What it shows is in [`Host::menus`].
    Menu,
    /// The words of a tooltip.
    Tip(String),
}

/// A window, or a menu.
pub(crate) struct Win {
    pub id: WinId,
    pub spec: WindowSpec,
    pub content: Content,
    /// For menus: the window whose control opened them.
    pub owner: Option<WinId>,
    /// For menus: the window or menu they hang on, and where, in physical pixels of its content.
    pub parent: Option<WinId>,
    pub anchor: Rect,
    /// For menus: where the content ended up, in physical pixels from the content of the window it hangs on.
    pub shown_at: Point,
    /// The display it is on, if that is known.
    pub display: Option<String>,
    pub scale: f32,
    /// The content in logical pixels.
    pub size: (f32, f32),
    /// Room around the content for its shadow, in logical pixels: top, right, bottom, left.
    pub around: [i32; 4],
    pub elements: Vec<Element>,
    pub drawn: Vec<Drawn>,
    /// Different from what was shown last.
    pub damage: Region,
    pub mark: Mark,
    /// Sizes or places are different, whether or not the app shows something else now.
    pub unlaid: bool,
    pub told: Vec<Told>,
    pub memory: Memory,
    /// The person chose the size.
    pub resized: bool,
    pub active: bool,
    pub maximized: bool,

    pub pointer: Option<Point>,
    /// The controls under the pointer, the innermost first.
    pub hover: Vec<u64>,
    pub held: Option<Held>,
    pub last_press: Option<Press>,
    /// How far two fingers went that was less than a pixel.
    pub scroll_rest: (f64, f64),
    /// Two fingers that scroll, and what goes on by itself after them.
    pub fingers: Option<glide::Fingers>,
    pub glide: Option<glide::Glide>,
    /// The controls that move by themselves, and when the last picture of them was made.
    pub again: Vec<u64>,
    pub again_since: Option<Instant>,
    pub focus: Option<u64>,
    /// The ID that should get the keyboard once it exists.
    pub wants_focus: Option<String>,
    /// That control is still turned off, but it was scrolled to.
    pub wish_shown: bool,
    /// The keyboard was used to get there, so the ring shows.
    pub ring: bool,
    pub cursor: Cursor,
    pub reveal: Vec<(String, usize)>,
    /// Where scroll views should be after the next layout.
    pub scroll_wishes: Vec<(String, Point)>,
    /// Parts of controls that should show after the next layout, by the key of the control.
    pub reveal_parts: Vec<(u64, Rect)>,
    /// Somebody reads the tree, and it is different.
    pub tree_changed: bool,
    pub opened: bool,
    /// Its message has had its sound.
    pub sounded: bool,
    /// It is only laid out to look for mistakes, and nobody sees it.
    pub trial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Held {
    pub key: u64,
    pub by: HeldBy,
    /// Another button that is still down, for a control that [wants to know](crate::Control::hears_all_buttons).
    pub also: Option<MouseButton>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HeldBy {
    Button(MouseButton),
    /// The thumb of a scroll bar, this far from its beginning.
    Thumb {
        across: bool,
        from: i32,
    },
    /// An arrow or the track of a scroll bar, that goes on while it is held.
    Bar {
        across: bool,
        /// Down or to the right.
        on: bool,
        page: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Press {
    pub time: u32,
    pub at: Point,
    pub button: MouseButton,
    pub count: u32,
}

/// An open menu.
pub(crate) struct OpenMenu {
    pub win: WinId,
    pub items: Vec<MenuItem>,
    pub hot: Option<usize>,
    /// This line has to show the next time the menu is laid out. A menu longer than the display scrolls.
    pub reveal: Option<usize>,
    /// The window and control it belongs to.
    pub owner: WinId,
    pub owner_key: u64,
    pub owner_id: String,
    /// Asked from the app, so ask again when the state changes.
    pub from_app: bool,
    /// The list of a drop-down.
    pub list: bool,
    /// It opened where the pointer was, and not at a button that would close it again.
    pub at_pointer: bool,
    /// A key has marked `hot`, and not a pointer that may only lie there.
    pub by_key: bool,
    /// It helps somebody who types in this field, which keeps the keyboard.
    pub helps: Option<String>,
    /// A right-click on a line of the menu above opened it: these are the line's `more`, and not its `children`.
    pub more: bool,
    /// The way of the pointer in here, a few pixels from place to place, the latest last.
    pub trail: Vec<Point>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Alarm {
    App(u64),
    Control(WinId, u64),
    Bar(WinId),
    /// What glides is at the next pixel.
    Glide(WinId),
    /// The picture of what moves by itself should have come.
    Again(WinId),
    Tip,
    /// The pointer has stopped on its way to a submenu.
    Menu(WinId),
    Save,
    /// Something changes all the time, and somebody reads the window meanwhile.
    Look,
}

/// Where the time comes from. Tests hold it still.
#[derive(Debug, Clone)]
pub(crate) enum Clock {
    Real,
    /// For a virtual screen: it is always the same time of day, so that pictures repeat, and everything else goes on.
    Screen(jiff::ZonedDateTime),
    Still {
        at: Instant,
        time: jiff::ZonedDateTime,
    },
}

impl Clock {
    /// What `DOMA_CLOCK` says on a virtual screen, and the real one everywhere else.
    pub fn of(get: impl Fn(&str) -> Option<String>) -> Clock {
        let screen = get("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
        let fixed = get("DOMA_CLOCK").filter(|_| screen).and_then(|text| {
            text.parse()
                .or_else(|_| jiff::ZonedDateTime::strptime("%Y-%m-%dT%H:%M:%S%:z", &text))
                .ok()
        });
        fixed.map_or(Clock::Real, Clock::Screen)
    }

    pub fn now(&self) -> Instant {
        match self {
            Clock::Real | Clock::Screen(_) => Instant::now(),
            Clock::Still { at, .. } => *at,
        }
    }

    pub fn time(&self) -> jiff::ZonedDateTime {
        match self {
            Clock::Real => crate::local_time(),
            Clock::Screen(time) | Clock::Still { time, .. } => time.clone(),
        }
    }
}

pub(crate) struct Host {
    pub info: AppInfo,
    app: Box<dyn AnyApp>,
    pub preferences: Preferences,
    place: LookPlace,
    pub look: Arc<Look>,
    texts: TextEngine,
    art: Art,
    painter: Painter,
    pub clock: Clock,
    pub wins: Vec<Win>,
    menus: Vec<OpenMenu>,
    tip: Option<tips::Tip>,
    /// The window and the field in which somebody types, if a list below it can help.
    typing: Option<(WinId, String)>,
    alarms: Vec<(Instant, Alarm)>,
    requests: Vec<Request>,
    next_id: WinId,
    /// The app's state may have changed since the windows were last asked for.
    stale: bool,
    /// What a click does, as the desktop says it.
    pub clicks: doma_desktop::Clicks,
    pub mods: Mods,
    /// Who asked for the clipboard: a control, or the app in the name of one.
    pasting: Vec<(WinId, u64, bool)>,
    /// The windows that asked for files.
    pasting_files: Vec<WinId>,
    /// Who waits for what is selected somewhere.
    pasting_marked: Option<(WinId, u64)>,
    holds: Holds,
    /// Names and sizes in logical pixels.
    displays: Vec<Display>,
    keyboard: Keyboard,
    /// What is known of windows that are closed now.
    records: Records,
    last_saved: Value,
    pub counts: Counts,
    /// Somebody wants to read the trees.
    pub describing: bool,
    wants_lock: bool,
    /// Rows to show in windows that are about to open: the window, the list and the row.
    reveals: Vec<(String, String, usize)>,
    /// Bars whose display is gone.
    homeless: Vec<WinId>,
    drag: Option<drag::Drag>,
    quitting: bool,
}

/// The folder of the look has no font of the name the look asks for, or no look at all.
pub(crate) type StartError = crate::text::MissingFont;

impl Host {
    #[allow(clippy::too_many_arguments)]
    pub fn new<A: App>(
        info: AppInfo,
        place: LookPlace,
        painter: Painter,
        clock: Clock,
        displays: Vec<Display>,
        saved: Value,
        args: Vec<String>,
        preferences: Preferences,
        make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A,
    ) -> Result<Host, StartError> {
        let (look, problem) = place.load();
        if let Some(problem) = problem {
            tracing::error!("{problem}");
        }
        let mut texts = TextEngine::new(&place, &look)?;
        texts.cells.repeatable = painter.is_repeatable;
        let start = Start {
            saved: saved.get("app").filter(|app| !app.is_null()).cloned(),
            args,
        };
        let (app, wanted) = Runner::start(make, start, preferences.value(), clock.time());
        let records = Records::read(&saved);
        let mut host = Host {
            info,
            app: Box::new(app),
            preferences,
            art: Art::new(&look, &place),
            place,
            look,
            texts,
            painter,
            clock,
            wins: Vec::new(),
            menus: Vec::new(),
            tip: None,
            typing: None,
            alarms: Vec::new(),
            requests: Vec::new(),
            next_id: 1,
            stale: true,
            clicks: doma_desktop::Clicks::default(),
            mods: Mods::NONE,
            pasting: Vec::new(),
            pasting_files: Vec::new(),
            pasting_marked: None,
            holds: Holds::default(),
            displays,
            keyboard: Keyboard::default(),
            records,
            last_saved: saved,
            counts: Counts::default(),
            describing: false,
            wants_lock: false,
            reveals: Vec::new(),
            homeless: Vec::new(),
            drag: None,
            quitting: false,
        };
        host.grant(wanted);
        Ok(host)
    }

    pub fn set_waker(&self, wake: Waker) {
        self.preferences.set_waker(&wake);
        self.app.set_waker(wake);
    }

    pub fn choices(&self) -> &Value {
        self.app.preferences()
    }

    pub fn load_preferences(&mut self) {
        let wanted = self
            .app
            .set_preferences(self.preferences.value(), self.clock.time());
        self.stale = true;
        self.grant(wanted);
    }

    pub fn win(&self, id: WinId) -> Option<&Win> {
        self.wins.iter().find(|win| win.id == id)
    }

    pub(crate) fn at(&self, id: WinId) -> Option<usize> {
        self.wins.iter().position(|win| win.id == id)
    }

    /// The window with this key of the app.
    pub fn by_key(&self, key: &str) -> Option<&Win> {
        self.wins
            .iter()
            .find(|win| matches!(win.content, Content::App) && win.spec.key == key)
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// Whether there are requests to take.
    pub fn wants_something(&self) -> bool {
        !self.requests.is_empty()
    }

    /// How much slow work runs.
    pub fn running(&self) -> usize {
        self.app.running()
    }

    /// Whether there is nothing to do right now, without waiting for anybody.
    pub fn is_settled(&self) -> bool {
        self.is_settled_but(|win| win.mark == Mark::Nothing && win.damage.is_empty())
    }

    /// The same, if somebody else decides about each window.
    pub fn is_settled_but(&self, is_done: impl Fn(&Win) -> bool) -> bool {
        !self.stale && self.app.waiting() == 0 && self.wins.iter().all(is_done)
    }

    /// When [`Host::settle`] has to be called next even if nothing happens.
    pub fn next_alarm(&self) -> Option<Instant> {
        self.alarms.iter().map(|(at, _)| *at).min()
    }

    fn alarm(&mut self, after: Duration, alarm: Alarm) {
        self.alarms.retain(|(_, other)| *other != alarm);
        self.alarms.push((self.clock.now() + after, alarm));
    }

    /// Several keys and clicks can arrive between two pictures. Each is about what the one before it has left: the
    /// second `Down` starts at the row that the first one selected. So this comes before each of them.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn catch_up(&mut self, id: WinId) {
        // A click is about what is seen, and not about what would be there by now.
        self.stop_gliding(id);
        if self.stale {
            self.settle();
        }
        let windows: Vec<WinId> = std::iter::once(id).chain(self.menu_windows()).collect();
        for id in windows {
            self.build(id);
        }
    }

    /// Hands out messages, does what is due, and opens and closes windows. Pictures are made in [`Host::build`].
    pub fn settle(&mut self) {
        if self.preferences.refresh() {
            self.load_preferences();
        }
        let now = self.clock.now();
        let mut due = Vec::new();
        self.alarms.retain(|(at, alarm)| {
            let later = *at > now;
            if !later {
                due.push(*alarm);
            }
            later
        });
        for alarm in due {
            self.ring_alarm(alarm);
        }
        // Only as many as there are now: work that always answers at once shouldn't stop everything else.
        for _ in 0..self.app.waiting() {
            let time = self.clock.time();
            let Some(wanted) = self.app.deliver(time) else {
                break;
            };
            self.changed();
            self.grant(wanted);
        }
        if self.stale {
            self.stale = false;
            self.reconcile();
            for win in &mut self.wins {
                win.mark = Mark::State;
            }
            self.refresh_menus();
            self.help_typing();
        }
    }

    fn ring_alarm(&mut self, alarm: Alarm) {
        match alarm {
            Alarm::App(token) => self.app.due(token),
            Alarm::Control(win, key) => self.wake_control(win, key),
            Alarm::Bar(win) => self.repeat_bar(win),
            // The next picture moves it.
            Alarm::Glide(_) | Alarm::Again(_) => {}
            Alarm::Look => {}
            Alarm::Tip => self.show_tip(),
            Alarm::Menu(win) => self.menu_waited(win),
            Alarm::Save => self.requests.push(Request::Save),
        }
    }

    /// The app may be in another state now.
    pub(crate) fn changed(&mut self) {
        self.stale = true;
        self.worth_saving();
    }

    pub(crate) fn worth_saving(&mut self) {
        if !self.alarms.iter().any(|(_, alarm)| *alarm == Alarm::Save) {
            self.alarm(Duration::from_secs(2), Alarm::Save);
        }
    }

    pub(crate) fn tell(&mut self, at: usize, id: &str, target: &str, what: What) {
        let event = Event {
            window: self.wins[at].spec.key.clone(),
            id: id.to_string(),
            target: target.to_string(),
            mods: self.mods,
            what,
        };
        tracing::trace!(window = event.window, id, target, what = ?event.what.without_words());
        if matches!(event.what, What::Change(crate::Value::Text(_))) {
            self.has_typed(at, id);
        }
        let time = self.clock.time();
        let wanted = self.app.event(event, time);
        self.changed();
        self.grant(wanted);
    }

    fn grant(&mut self, wanted: Vec<Wanted>) {
        for wish in wanted {
            match wish {
                Wanted::After { time, token } => self.alarm(time, Alarm::App(token)),
                Wanted::Copy(carried) => self.requests.push(Request::Copy(carried)),
                Wanted::CopyPrivate(text) => self.requests.push(Request::CopyPrivate(text)),
                Wanted::OfferMarked(text) => self.requests.push(Request::OfferMarked(text)),
                Wanted::Sound(event) => self.requests.push(Request::Sound(event)),
                Wanted::MoveWindow(window) => {
                    if let Some(at) = self.with_key(&window) {
                        self.requests.push(Request::MoveWindow(self.wins[at].id));
                    }
                }
                Wanted::Ring(window) => {
                    if let Some(at) = self.with_key(&window) {
                        self.requests.push(Request::Ring(self.wins[at].id));
                    }
                }
                Wanted::PasteFiles { window } => {
                    if let Some(at) = self.with_key(&window) {
                        self.pasting_files.push(self.wins[at].id);
                        self.requests.push(Request::PasteFiles);
                    }
                }
                Wanted::Paste { window, id } => {
                    if let Some((win, element)) = self.find(&window, &id) {
                        let entry = (
                            self.wins[win].id,
                            self.wins[win].elements[element].key,
                            true,
                        );
                        self.pasting.push(entry);
                        self.requests.push(Request::Paste);
                    }
                }
                Wanted::PasteAs {
                    window,
                    id,
                    forms,
                    target,
                    limit,
                } => {
                    if let Some((win, element)) = self.find(&window, &id) {
                        let to = PasteTo {
                            window: self.wins[win].id,
                            key: self.wins[win].elements[element].key,
                            target,
                        };
                        self.requests.push(Request::PasteAs(forms, to, limit));
                    }
                }
                Wanted::ScrollBy { window, id, by } => {
                    let found = self.find(&window, &id);
                    if let Some((win, element)) = found
                        && let Some(scrolled) = self.wins[win].elements[element].scroll
                    {
                        let to = |at: i32, by: i32| at.saturating_add(by).max(0);
                        let place = Point::new(to(scrolled.at.x, by.x), to(scrolled.at.y, by.y));
                        self.wins[win].scroll_wishes.push((id, place));
                        self.wins[win].needs(Mark::Layout);
                    }
                }
                Wanted::Handle { window, token } => {
                    let id = self.with_key(&window).map(|at| self.wins[at].id);
                    self.requests.push(match id {
                        Some(id) => Request::Handle(id, token),
                        None => Request::Token(token),
                    });
                }
                Wanted::Focus { window, id } => {
                    if let Some(at) = self.with_key(&window) {
                        self.wins[at].wants_focus = Some(id);
                        self.wins[at].wish_shown = false;
                        self.wins[at].mark = self.wins[at].mark.max(Mark::Paint);
                    } else {
                        // It gets the keyboard when it opens.
                        self.records.focus(&window, id);
                    }
                }
                Wanted::Reveal { window, list, row } => {
                    if let Some(at) = self.with_key(&window) {
                        self.wins[at].reveal.push((list, row));
                        self.wins[at].needs(Mark::Layout);
                    } else {
                        self.reveals.push((window, list, row));
                    }
                }
                Wanted::OpenMenu { window, id } => {
                    if let Some((win, element)) = self.find(&window, &id) {
                        let rect = self.wins[win].elements[element].rect;
                        let below = MenuPlace::Below(Rect::from_size(rect.size()));
                        self.open_menu(win, element, None, below);
                    }
                }
                Wanted::CloseMenus => self.close_menus(),
                Wanted::Carry(carried) => self.carry(carried),
                Wanted::Token { token } => self.requests.push(Request::Token(token)),
                Wanted::Window { window, action } => {
                    if let Some(at) = self.with_key(&window) {
                        let id = self.wins[at].id;
                        self.requests.push(Request::Window(id, action));
                    }
                }
                Wanted::Desktop(line) => self.say(line),
                Wanted::Preferences(before, after) => self.preferences.write(before, after),
                Wanted::Quit => self.quit(),
            }
        }
    }

    /// The activation token somebody asked for.
    pub fn token(&mut self, asked: u64, token: String) {
        self.app.token(asked, token);
    }

    pub fn keyboard(&self) -> &Keyboard {
        &self.keyboard
    }

    /// Caps Lock or the keyboard layout is different.
    pub fn set_keyboard(&mut self, keyboard: Keyboard) {
        if self.keyboard == keyboard {
            return;
        }
        self.keyboard = keyboard;
        for win in &mut self.wins {
            if win.told.contains(&Told::Keyboard) {
                win.needs(Mark::State);
            }
        }
    }

    pub fn quit(&mut self) {
        if !self.quitting {
            self.quitting = true;
            self.requests.push(Request::Save);
            self.requests.push(Request::Quit);
        }
    }

    pub(crate) fn with_key(&self, key: &str) -> Option<usize> {
        self.wins
            .iter()
            .position(|win| matches!(win.content, Content::App) && win.spec.key == key)
    }

    /// Opens, changes and closes windows until they are the ones the app wants.
    fn reconcile(&mut self) {
        let mut specs = Vec::new();
        let wanted = self.app.windows();
        self.wants_lock = wanted.iter().any(|spec| spec.kind == Kind::Lock);
        let none = wanted.is_empty();
        for spec in wanted {
            if spec.kind == Kind::Lock {
                specs.extend(self.displays.iter().map(|display| WindowSpec {
                    key: format!("{}@{}", spec.key, display.name),
                    ..spec.clone()
                }));
            } else {
                specs.push(spec);
            }
        }
        let gone: Vec<WinId> = self
            .wins
            .iter()
            .filter(|win| {
                matches!(win.content, Content::App)
                    && !specs.iter().any(|spec| spec.key == win.spec.key)
            })
            .map(|win| win.id)
            .collect();
        for id in gone {
            self.close(id);
        }
        for spec in specs {
            match self.with_key(&spec.key) {
                Some(at) => {
                    let win = &mut self.wins[at];
                    if win.spec == spec {
                        continue;
                    }
                    let resize = win.spec.size != spec.size && !win.resized;
                    win.spec = spec;
                    let id = win.id;
                    self.requests.push(Request::Changed(id));
                    if resize {
                        let size = self.wanted_size(id);
                        self.wins[at].size = size;
                        // Whoever shows it says so with this size, which is no news by then.
                        self.wins[at].needs(Mark::Layout);
                        self.damage_all(id);
                        self.requests.push(Request::Resize(id));
                    }
                }
                None => {
                    self.open(spec);
                }
            }
        }
        // Whatever isn't open now was a mistake.
        self.reveals.clear();
        if none && !self.app.stays() {
            self.quit();
        }
    }

    fn open(&mut self, spec: WindowSpec) -> WinId {
        let record = self.records.take(&spec.key).unwrap_or_default();
        let controls = record.get("controls").cloned().unwrap_or_default();
        let mut win = self.new_win(spec, Content::App, Memory::restored(&controls));
        win.wants_focus = record
            .get("focus")
            .and_then(Value::as_str)
            .map(str::to_string);
        win.size = match win.spec.size {
            Extent::Fixed(width, height) => (width, height),
            Extent::FitHeight(width) => (width, 0.0),
            Extent::Fit => (0.0, 0.0),
        };
        let saved: Option<(f32, f32)> = record
            .get("size")
            .and_then(|size| serde_json::from_value(size.clone()).ok());
        if let Some((width, height)) = saved
            && win.spec.resizable
            && width.is_finite()
            && height.is_finite()
        {
            let least = win.spec.min_size;
            win.size = (
                width.clamp(least.0.max(1.0), 16_000.0),
                height.clamp(least.1.max(1.0), 16_000.0),
            );
            win.resized = true;
        }
        if let Kind::Popup { parent, .. } = &win.spec.kind {
            win.parent = self.with_key(parent).map(|at| self.wins[at].id);
        }
        let id = win.id;
        for (window, list, row) in std::mem::take(&mut self.reveals) {
            if window == win.spec.key {
                win.reveal.push((list, row));
            } else {
                self.reveals.push((window, list, row));
            }
        }
        self.wins.push(win);
        self.requests.push(Request::Open(id));
        id
    }

    pub(crate) fn new_win(&mut self, spec: WindowSpec, content: Content, memory: Memory) -> Win {
        let id = self.next_id;
        self.next_id += 1;
        Win {
            id,
            spec,
            content,
            owner: None,
            parent: None,
            anchor: Rect::EMPTY,
            shown_at: Point::default(),
            display: None,
            scale: 1.0,
            size: (1.0, 1.0),
            around: [0; 4],
            elements: Vec::new(),
            drawn: Vec::new(),
            damage: Region::new(),
            mark: Mark::State,
            unlaid: true,
            told: Vec::new(),
            memory,
            resized: false,
            active: false,
            maximized: false,
            pointer: None,
            hover: Vec::new(),
            held: None,
            last_press: None,
            scroll_rest: (0.0, 0.0),
            fingers: None,
            glide: None,
            again: Vec::new(),
            again_since: None,
            focus: None,
            wants_focus: None,
            wish_shown: false,
            ring: false,
            cursor: Cursor::Default,
            reveal: Vec::new(),
            scroll_wishes: Vec::new(),
            reveal_parts: Vec::new(),
            tree_changed: true,
            opened: false,
            sounded: false,
            trial: false,
        }
    }

    fn close(&mut self, id: WinId) {
        if self.menus.iter().any(|menu| menu.owner == id) {
            self.close_menus();
        }
        self.tip_loses(id);
        let Some(at) = self.at(id) else { return };
        let win = self.wins.remove(at);
        if matches!(win.content, Content::App) {
            let mut record = record_of(&win);
            // A question or a property sheet begins anew. `Return` must not choose what somebody has clicked the last time.
            if !win.spec.resizable
                && let Some(fields) = record.as_object_mut()
            {
                fields.remove("focus");
            }
            self.records.put(win.spec.key.clone(), record);
        }
        self.alarms.retain(
            |(_, alarm)| !matches!(alarm, Alarm::Control(win, _) | Alarm::Bar(win) | Alarm::Glide(win) | Alarm::Again(win) if *win == id),
        );
        self.requests.push(Request::Close(id));
    }

    /// Everything worth keeping, as it goes into the app's file.
    pub fn saved(&mut self) -> Value {
        let open = self
            .wins
            .iter()
            .filter(|win| matches!(win.content, Content::App))
            .map(record_of);
        let windows: Vec<Value> = open.chain(self.records.newest_first().cloned()).collect();
        json!({
            "saved-by": env!("CARGO_PKG_VERSION"),
            "windows": windows,
            "app": self.app.save(),
        })
    }

    /// What has to be written, if anything is different from last time.
    pub fn unsaved(&mut self) -> Option<Value> {
        let saved = self.saved();
        (saved != self.last_saved).then(|| {
            self.last_saved = saved.clone();
            saved
        })
    }

    /// Whether the app wants the session locked. Never true before it said so once, and never false because a display
    /// or the app is gone.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn wants_lock(&self) -> bool {
        self.wants_lock
    }

    pub fn set_displays(&mut self, displays: Vec<Display>) {
        if displays != self.displays {
            self.displays = displays;
            self.stale = true;
            self.house();
        }
    }

    /// Wakes up after this time to describe a window that has no picture yet.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn look_again(&mut self, after: Duration) {
        if !self.alarms.iter().any(|(_, alarm)| *alarm == Alarm::Look) {
            self.alarm(after, Alarm::Look);
        }
    }

    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn outlives_desktop(&self) -> bool {
        self.app.outlives_desktop() && !self.quitting
    }

    /// The desktop is gone, and there is another one. All windows open there as they were.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn open_again(&mut self) {
        self.hide_tip();
        self.close_menus();
        self.drag = None;
        self.mods = Mods::NONE;
        self.describing = false;
        self.pasting.clear();
        self.pasting_files.clear();
        self.pasting_marked = None;
        // What the last one was asked for is of no use to this one.
        self.requests.clear();
        for at in 0..self.wins.len() {
            let id = self.wins[at].id;
            self.stop_gliding(id);
            self.pointer_left(id);
            self.set_active(id, false);
            let win = &mut self.wins[at];
            win.opened = false;
            win.held = None;
            win.fingers = None;
            win.display = None;
            // It isn't a new window, so it stays as large as it was.
            win.resized = win.spec.resizable;
            win.needs(Mark::State);
            self.damage_all(id);
            self.requests.push(Request::Open(id));
        }
    }

    /// A bar lost its display. It opens again where there is one.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn shown_elsewhere(&mut self, id: WinId) {
        let Some(at) = self.at(id) else { return };
        self.wins[at].opened = false;
        self.wins[at].display = None;
        self.homeless.push(id);
        self.house();
    }

    /// A bar asks for a display that isn't there, or not yet: an app can hear of a new one before Wayland says so. It
    /// opens as soon as the display is there, and never on another one.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn waits_for_display(&mut self, id: WinId) {
        self.homeless.push(id);
    }

    /// Opens what has no display, if there is one for it now.
    fn house(&mut self) {
        for id in std::mem::take(&mut self.homeless) {
            let Some(win) = self.win(id) else { continue };
            let wanted = match &win.spec.kind {
                Kind::Bar(bar) => bar.display.as_deref(),
                _ => None,
            };
            let is_there = match wanted {
                Some(name) => self.displays.iter().any(|display| display.name == name),
                None => !self.displays.is_empty(),
            };
            if is_there {
                self.requests.push(Request::Open(id));
            } else {
                self.homeless.push(id);
            }
        }
    }

    /// The size of the display a window is on.
    pub(crate) fn display_of(&self, win: &Win) -> (f32, f32) {
        let named = match &win.spec.kind {
            Kind::Bar(bar) => bar.display.as_deref(),
            Kind::Lock => win.spec.key.rsplit_once('@').map(|(_, name)| name),
            _ => None,
        };
        let on = win.display.as_deref().or(named);
        self.displays
            .iter()
            .find(|display| Some(display.name.as_str()) == on)
            .or(self.displays.first())
            .map_or((1440.0, 900.0), |display| display.size)
    }

    /// Reads the look again. The old one stays if the new one is broken.
    pub fn reload_look(&mut self) -> Result<(), String> {
        let look = self.place.read().map_err(|problem| problem.to_string())?;
        let texts = TextEngine::new(&self.place, &look).map_err(|problem| problem.to_string())?;
        self.art = Art::new(&look, &self.place);
        self.look = Arc::new(look);
        self.texts = texts;
        // Sizes of the look are in the views too.
        for win in &mut self.wins {
            win.mark = Mark::State;
            win.elements.clear();
        }
        Ok(())
    }

    /// Paints what is different, and what `behind` says that this canvas missed. Returns what is different.
    pub fn paint(&mut self, id: WinId, canvas: &mut Canvas, behind: &Region) -> Region {
        let Some(at) = self.at(id) else {
            return Region::new();
        };
        let win = &mut self.wins[at];
        let damage = std::mem::take(&mut win.damage);
        let mut region = damage.clone();
        region.add_all(behind);
        self.painter
            .paint(&win.drawn, &region, canvas, win.is_see_through());
        self.counts.frames += 1;
        self.counts.damaged_pixels += damage.area().max(0) as u64;
        damage
    }

    /// Paints everything, without counting it. For checks and pictures.
    pub fn paint_all(&mut self, id: WinId) -> Option<(Size, Vec<u8>)> {
        let at = self.at(id)?;
        let win = &self.wins[at];
        let size = win.canvas_size();
        let mut pixels = vec![0; (size.width * size.height * 4) as usize];
        self.painter.paint(
            &win.drawn,
            &Region::of(Rect::from_size(size)),
            &mut Canvas {
                pixels: &mut pixels,
                size,
            },
            win.is_see_through(),
        );
        Some((size, pixels))
    }
}

fn record_of(win: &Win) -> Value {
    let mut record = json!({ "key": win.spec.key, "controls": win.memory.save() });
    if let Some(fields) = record.as_object_mut() {
        if win.resized {
            fields.insert("size".into(), json!([win.size.0, win.size.1]));
        }
        let focus = win.focus_id().or(win.wants_focus.as_deref());
        if let Some(focus) = focus.filter(|id| !id.is_empty()) {
            fields.insert("focus".into(), json!(focus));
        }
    }
    record
}

impl Win {
    /// The content with the room around it, in physical pixels.
    pub fn canvas_size(&self) -> Size {
        let (width, height) = self.canvas_logical();
        Size::new(self.px(width), self.px(height))
    }

    /// The same in logical pixels.
    pub fn canvas_logical(&self) -> (f32, f32) {
        let [top, right, bottom, left] = self.around.map(|px| px as f32);
        (self.size.0 + left + right, self.size.1 + top + bottom)
    }

    fn px(&self, logical: f32) -> i32 {
        ((logical * self.scale).round() as i32).max(1)
    }

    pub fn content_size(&self) -> Size {
        Size::new(self.px(self.size.0), self.px(self.size.1))
    }

    /// Where the content begins in the canvas, in physical pixels.
    pub fn corner(&self) -> Point {
        let px = |logical: i32| (logical as f32 * self.scale).round() as i32;
        Point::new(px(self.around[3]), px(self.around[0]))
    }

    /// The content within the canvas.
    pub fn content_rect(&self) -> Rect {
        let (corner, size) = (self.corner(), self.content_size());
        Rect::new(corner.x, corner.y, size.width, size.height)
    }

    /// Whether something can show through around its content.
    pub fn is_see_through(&self) -> bool {
        !matches!(self.content, Content::App)
            || matches!(self.spec.kind, Kind::Bar(_) | Kind::Popup { .. })
    }

    pub fn element(&self, key: u64) -> Option<usize> {
        self.elements.iter().position(|element| element.key == key)
    }

    pub fn focus_id(&self) -> Option<&str> {
        let at = self.element(self.focus?)?;
        Some(&self.elements[at].view.id)
    }

    pub(crate) fn needs(&mut self, mark: Mark) {
        self.unlaid |= mark == Mark::Layout;
        self.mark = self.mark.max(mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_stands_still_only_on_a_virtual_screen() {
        let clock = |screen: &'static str, time: &'static str| {
            Clock::of(move |name| match name {
                "DOMA_SCREEN" => Some(screen.into()),
                "DOMA_CLOCK" => Some(time.into()),
                _ => None,
            })
        };
        let noon = "2026-12-24T14:05:00+01:00";
        let Clock::Screen(time) = clock("files-test", noon) else {
            panic!("the time moves");
        };
        assert_eq!((time.hour(), time.minute(), time.day()), (14, 5, 24));
        for (screen, time) in [("", noon), ("files-test", "noon")] {
            assert!(matches!(clock(screen, time), Clock::Real));
        }
    }
}
