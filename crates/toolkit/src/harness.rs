//! Runs an app without a compositor: for tests of its logic and for pictures of its windows.
//!
//! Layout, drawing, focus and the tree of controls are the real ones. Only the windows aren't shown anywhere. The
//! clock stands still until a test moves it, and every picture is the same on every computer.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use doma_desktop::{ToCompositor, ToProgram, WindowAction};
use doma_look::LookPlace;
use doma_screens::protocol::Node;
use serde_json::Value;

use crate::{
    app::{App, AppInfo, Cx, Holds, Keyboard, Kind, MenuItem, Start, WindowSpec},
    collections::Carried,
    control::{Cursor, Input, Refusal, TextArea},
    event::{Key, KeyPress, Mods, MouseButton, Shortcut},
    geometry::{Rect, Region, Size},
    host::{Clock, Content, Counts, Display, Host, Request, WinId},
    look::Picture,
    paint::{Canvas, Painter},
    preferences::Preferences,
    review::Finding,
};

type Make<A> = Box<dyn Fn(Start, &mut Cx<<A as App>::Msg>) -> A>;

/// An app that runs in memory. See the example in the [guide](crate) and the one at [`Harness::new`].
pub struct Harness<A: App> {
    host: Host,
    make: Make<A>,
    info: AppInfo,
    place: LookPlace,
    scale: f32,
    canvases: Vec<(WinId, Size, Vec<u8>)>,
    bell: Arc<Bell>,
    clipboard: String,
    private: Option<crate::app::PrivateText>,
    /// What is selected, for the middle button.
    marked: Option<String>,
    /// How often a window wanted to be seen.
    pub rings: u32,
    /// How often somebody took hold of a window by the title that it draws itself.
    pub moves: u32,
    /// What the session was told for its sounds.
    pub sounds: Vec<&'static str>,
    /// Files on it, in all their forms.
    files: Option<Carried>,
    /// The same, whatever it is.
    copied: Option<Carried>,
    /// What the app told the compositor.
    pub told_desktop: Vec<ToCompositor>,
    /// Milliseconds for double-clicks.
    clicks: u32,
    cursor: Cursor,
    all_keys: bool,
    text_area: Option<TextArea>,
    quit: bool,
    active: Option<WinId>,
    /// What comes from another program, in its forms.
    dragged_in: Vec<(String, Vec<u8>)>,
    /// Look for mistakes in the layout of everything it shows.
    reviews: bool,
}

/// Rings when a message from slow work has arrived.
#[derive(Default)]
struct Bell {
    rung: Mutex<bool>,
    news: Condvar,
}

impl Bell {
    fn ring(&self) {
        *self.rung.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.news.notify_all();
    }

    fn wait(&self, until: Instant) -> bool {
        let mut rung = self.rung.lock().unwrap_or_else(PoisonError::into_inner);
        while !*rung {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            rung = self
                .news
                .wait_timeout(rung, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *rung = false;
        true
    }
}

/// How long a test waits for slow work before it gives up.
const PATIENCE: Duration = Duration::from_secs(20);

impl<A: App> Harness<A> {
    /// Starts an app at 100% scale.
    ///
    /// ```
    /// use doma_toolkit::*;
    /// struct Counter(u32);
    /// impl App for Counter {
    ///     type Msg = ();
    ///     fn windows(&self) -> Vec<WindowSpec> {
    ///         vec![WindowSpec::new("main", "Counter", 240.0, 120.0)]
    ///     }
    ///     fn view(&self, _: &str, _: &ViewCx) -> View {
    ///         column([
    ///             label("counter.value", self.0.to_string()),
    ///             button("counter.add", "Add one"),
    ///         ])
    ///     }
    ///     fn event(&mut self, event: Event, _: &mut Cx<()>) {
    ///         if event.id == "counter.add" && event.what == What::Activate {
    ///             self.0 += 1;
    ///         }
    ///     }
    /// }
    /// let info = AppInfo { id: "counter", name: "Counter" };
    /// let mut app = Harness::new(info, |_, _| Counter(0));
    /// app.click("counter.add");
    /// assert_eq!(app.node("counter.value").name, "1");
    /// ```
    pub fn new(info: AppInfo, make: impl Fn(Start, &mut Cx<A::Msg>) -> A + 'static) -> Harness<A> {
        Harness::with(info, 1.0, Value::Null, Vec::new(), make)
    }

    /// Starts an app at any scale, with saved state and arguments.
    pub fn with(
        info: AppInfo,
        scale: f32,
        saved: Value,
        args: Vec<String>,
        make: impl Fn(Start, &mut Cx<A::Msg>) -> A + 'static,
    ) -> Harness<A> {
        Self::with_preferences(info, scale, saved, args, serde_json::json!({}), make)
    }

    /// Start with the app's part of a profile, independently of saved windows
    /// and documents. The harness never contacts the profile service.
    pub fn with_preferences(
        info: AppInfo,
        scale: f32,
        saved: Value,
        args: Vec<String>,
        preferences: Value,
        make: impl Fn(Start, &mut Cx<A::Msg>) -> A + 'static,
    ) -> Harness<A> {
        let mut harness = Harness::unsettled(info, scale, saved, args, preferences, make);
        harness.settle();
        harness
    }

    /// The same as [`Harness::new`], but nobody looks for mistakes in the layout. For a test that makes some on purpose.
    pub fn unreviewed(
        info: AppInfo,
        make: impl Fn(Start, &mut Cx<A::Msg>) -> A + 'static,
    ) -> Harness<A> {
        let mut harness = Harness::unsettled(
            info,
            1.0,
            Value::Null,
            Vec::new(),
            serde_json::json!({}),
            make,
        );
        harness.reviews = false;
        harness.settle();
        harness
    }

    fn unsettled(
        info: AppInfo,
        scale: f32,
        saved: Value,
        args: Vec<String>,
        preferences: Value,
        make: impl Fn(Start, &mut Cx<A::Msg>) -> A + 'static,
    ) -> Harness<A> {
        let place = LookPlace::find();
        let make: Make<A> = Box::new(make);
        let bell = Arc::new(Bell::default());
        let host = start(info, &place, saved, args, preferences, &make, &bell, None);
        Harness {
            host,
            make,
            info,
            place,
            scale,
            canvases: Vec::new(),
            bell,
            clipboard: String::new(),
            private: None,
            marked: None,
            rings: 0,
            moves: 0,
            sounds: Vec::new(),
            files: None,
            copied: None,
            told_desktop: Vec::new(),
            clicks: 0,
            cursor: Cursor::Default,
            all_keys: false,
            text_area: None,
            quit: false,
            active: None,
            dragged_in: Vec::new(),
            reviews: true,
        }
    }

    /// Does everything that can be done without waiting: messages, windows, pictures.
    pub fn settle(&mut self) {
        for _ in 0..100 {
            self.host.settle();
            if self.private.as_ref().is_some_and(|text| text.expired()) {
                self.fulfill(Request::ForgetPrivate);
            }
            let requests = self.host.take_requests();
            if !requests.is_empty() {
                // What was asked for can change the app, such as a text from the clipboard. A picture of the state
                // before that would show nobody anything, and a field would take what was pasted back.
                for request in requests {
                    self.fulfill(request);
                }
                continue;
            }
            let ids: Vec<WinId> = self.host.wins.iter().map(|win| win.id).collect();
            let mut painted = false;
            for id in ids {
                if self.host.build(id) {
                    self.paint(id);
                    painted = true;
                }
            }
            if painted {
                self.host.tidy();
            }
            if self.host.is_settled() && !self.host.wants_something() {
                self.place_menus();
                self.look_over();
                return;
            }
        }
        panic!(
            "the app never comes to rest: does a view depend on something that changes each time?"
        );
    }

    /// Fails if something in the open windows looks wrong. See [`Harness::review`].
    fn look_over(&mut self) {
        // The other tests of the same program begin with the same windows.
        static FINE: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
        if !self.reviews || std::env::var_os("DOMA_REVIEW").is_some_and(|word| word == "off") {
            return;
        }
        let ids: Vec<WinId> = self.host.wins.iter().map(|win| win.id).collect();
        for id in ids {
            let fine = || FINE.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(state) = self.host.win(id).map(|win| win.fingerprint(self.info.id)) else {
                continue;
            };
            if fine().contains(&state) {
                continue;
            }
            let found = self.host.review(id);
            if found.is_empty() {
                fine().insert(state);
                continue;
            }
            let window = self.host.win(id).map_or("", |win| win.spec.key.as_str());
            let list: String = found
                .iter()
                .map(|finding| format!("\n\n{finding}"))
                .collect();
            let message = format!(
                "The layout of the window \"{window}\" has mistakes. docs/TESTING.md says what to do about them.{list}\n"
            );
            if let Some(folder) = std::env::var_os("DOMA_REVIEW_PICTURES") {
                self.show(id, &found, Path::new(&folder));
            }
            panic!("{message}");
        }
    }

    /// Writes a picture of each finding, with a red line around it.
    fn show(&mut self, id: WinId, found: &[Finding], folder: &Path) {
        for finding in found {
            let sight = finding.at.first();
            let trial = sight.and_then(|at| self.host.on_trial(id, at.scale, at.size));
            let Some(win) = trial else { continue };
            let size = win.canvas_size();
            let mut pixels = self.host.picture_of(&win).as_chunks::<4>().0.to_vec();
            let around = finding.place.inset(-3);
            for part in crate::draw::without(around, around.inset(2)) {
                let part = part.intersect(Rect::from_size(size));
                for y in part.y..part.bottom() {
                    let row = (y * size.width) as usize;
                    pixels[row + part.x as usize..row + part.right() as usize]
                        .fill([255, 0, 0, 255]);
                }
            }
            // Two of a kind can be in the same control.
            let line = finding.source.map_or(0, |source| source.line());
            let name = format!("{}-{:?}-{line}.png", finding.id, finding.flaw);
            let name = name.replace(['/', ' '], "_");
            let path = folder.join(name);
            let picture = Picture {
                width: size.width as u32,
                height: size.height as u32,
                pixels: pixels.into(),
            };
            match write_png(&picture, &path) {
                Ok(()) => eprintln!("See {}", path.display()),
                Err(error) => eprintln!("{} can't be written: {error}", path.display()),
            }
        }
    }

    /// What looks wrong in the open windows, as they would be at every scale, as large as they are and as small as they get:
    /// words that are cut off, things that lie on each other, things out of reach. See [`Flaw`](crate::Flaw).
    ///
    /// Every test looks at everything it shows in this way and fails if there is something, so there is no need to call this.
    /// [`View::on_purpose`] says that something only looks wrong.
    pub fn review(&mut self) -> Vec<Finding> {
        let ids: Vec<WinId> = self.host.wins.iter().map(|win| win.id).collect();
        ids.into_iter()
            .flat_map(|id| self.host.review(id))
            .collect()
    }

    fn fulfill(&mut self, request: Request) {
        match request {
            Request::Open(id) => {
                let Some(win) = self.host.win(id) else { return };
                let is_menu = !matches!(win.content, Content::App);
                if let Some(at) = self.host.at(id) {
                    self.host.wins[at].scale = self.scale;
                }
                let size = self.host.wanted_size(id);
                self.host.configure(id, size, self.scale, false);
                if !is_menu {
                    self.activate(id);
                }
            }
            Request::Resize(id) => {
                let size = self.host.wanted_size(id);
                self.host.configure(id, size, self.scale, false);
            }
            Request::Close(id) => {
                self.canvases.retain(|(other, ..)| *other != id);
                if self.active == Some(id) {
                    self.active = None;
                    self.all_keys = false;
                    self.text_area = None;
                    let last = self
                        .host
                        .wins
                        .iter()
                        .rev()
                        .find(|win| matches!(win.content, Content::App))
                        .map(|win| win.id);
                    if let Some(last) = last {
                        self.activate(last);
                    }
                }
            }
            Request::Copy(carried) => {
                self.private = None;
                let text = carried.data("STRING").unwrap_or_default();
                self.clipboard = String::from_utf8_lossy(&text).into_owned();
                let files = carried.data(crate::collections::FILES).is_some();
                self.copied = Some(carried.clone());
                self.files = files.then_some(carried);
                self.holds(true);
            }
            Request::CopyPrivate(text) => {
                self.clipboard = text
                    .read()
                    .map_or_else(String::new, |words| words.to_string());
                self.private = Some(text);
                self.files = None;
                self.copied = None;
                self.holds(true);
            }
            Request::ForgetPrivate => {
                if self.private.take().is_some() {
                    zeroize::Zeroize::zeroize(&mut self.clipboard);
                    self.holds(false);
                }
            }
            Request::PasteFiles => {
                let kind = crate::collections::TAKES[0];
                let data = self.files.as_ref().and_then(|carried| carried.data(kind));
                self.host.pasted_files(kind, &data.unwrap_or_default());
            }
            Request::PasteAs(forms, to, limit) => {
                let copied = self.copied.as_ref();
                let data = |form: &&'static str| Some((*form, copied?.data(form)?));
                if let Some((form, bytes)) = forms.iter().find_map(data)
                    && bytes.len() as u64 <= limit
                {
                    self.host.pasted_as(to, form, bytes.to_vec());
                }
            }
            Request::Handle(_, asked) => self.host.token(asked, "a-window".into()),
            Request::Paste => {
                let text = self.clipboard.clone();
                self.host.pasted(&text);
            }
            Request::OfferMarked(text) => self.marked = Some(text),
            Request::Ring(_) => self.rings += 1,
            Request::MoveWindow(_) => self.moves += 1,
            Request::Sound(event) => self.sounds.push(event),
            Request::PasteMarked => {
                let text = self.marked.clone();
                self.host.pasted_marked(text.as_deref());
            }
            Request::Cursor(_, cursor) => self.cursor = cursor,
            Request::Window(id, action) => {
                let Some(win) = self.host.win(id) else { return };
                self.told_desktop.push(ToCompositor::OwnWindow {
                    window: win.spec.key.clone(),
                    action,
                });
                match action {
                    WindowAction::Activate => self.activate(id),
                    WindowAction::Minimize => self.leave(id),
                    _ => {}
                }
            }
            Request::Desktop(line) => self.told_desktop.push(*line),
            Request::Token(asked) => self.host.token(asked, "a-token".into()),
            Request::AllKeys(_, all) => self.all_keys = all,
            Request::TextArea(_, area) => self.text_area = area,
            Request::Quit => self.quit = true,
            Request::Changed(_)
            | Request::Save
            | Request::Accept(..)
            | Request::Drag(_)
            | Request::DragOver => {}
        }
    }

    fn leave(&mut self, id: WinId) {
        if self.active == Some(id) {
            self.active = None;
        }
        self.host.set_active(id, false);
    }

    fn activate(&mut self, id: WinId) {
        if let Some(old) = self.active.replace(id)
            && old != id
        {
            self.host.set_active(old, false);
        }
        self.host.set_active(id, true);
    }

    fn paint(&mut self, id: WinId) {
        let Some(win) = self.host.win(id) else { return };
        let size = win.canvas_size();
        let at = self.canvases.iter().position(|(other, ..)| *other == id);
        let fresh = at.is_none_or(|at| self.canvases[at].1 != size);
        if fresh {
            let pixels = vec![0; (size.width * size.height * 4) as usize];
            self.canvases.retain(|(other, ..)| *other != id);
            self.canvases.push((id, size, pixels));
            self.host.damage_all(id);
        }
        if let Some((_, size, pixels)) = self.canvases.iter_mut().find(|(other, ..)| *other == id) {
            let mut canvas = Canvas {
                pixels,
                size: *size,
            };
            self.host.paint(id, &mut canvas, &Region::new());
        }
    }

    /// Puts menus where a compositor with a large display would.
    fn place_menus(&mut self) {
        let popups: Vec<(WinId, WinId, String)> = self
            .host
            .wins
            .iter()
            .filter_map(|win| match &win.spec.kind {
                Kind::Popup { anchor, .. } if win.owner.is_none() => {
                    Some((win.id, win.parent?, anchor.clone()))
                }
                _ => None,
            })
            .collect();
        for (id, parent, anchor) in popups {
            let anchor = self.host.win(parent).and_then(|parent| {
                let mut elements = parent.elements.iter();
                let element = elements.find(|element| element.view.id == anchor)?;
                let corner = parent.corner();
                Some(element.rect.translate(-corner.x, -corner.y))
            });
            if let (Some(anchor), Some(at)) = (anchor, self.host.at(id)) {
                self.host.wins[at].shown_at =
                    crate::geometry::Point::new(anchor.x, anchor.bottom());
            }
        }
        let menus: Vec<WinId> = self.host.menu_windows().collect();
        for id in menus {
            let Some(at) = self.host.at(id) else { continue };
            let win = &self.host.wins[at];
            let anchor = win.anchor;
            let below = win
                .parent
                .and_then(|parent| self.host.win(parent))
                .is_none_or(|parent| matches!(parent.content, Content::App));
            self.host.wins[at].shown_at = if below {
                crate::geometry::Point::new(anchor.x, anchor.bottom())
            } else {
                crate::geometry::Point::new(anchor.right(), anchor.y)
            };
        }
    }

    /// Waits until no slow work is running, and shows what it brought.
    ///
    /// # Panics
    /// If that takes longer than 20 seconds.
    pub fn wait(&mut self) {
        let until = Instant::now() + PATIENCE;
        loop {
            self.settle();
            if self.host.running() == 0 && self.host.is_settled() {
                return;
            }
            assert!(
                self.bell.wait(until),
                "slow work of the app didn't end within {} seconds",
                PATIENCE.as_secs()
            );
        }
    }

    /// Waits until the app is in this state, for work that has no end by itself.
    ///
    /// # Panics
    /// If that takes longer than 20 seconds.
    pub fn wait_until(&mut self, what: &str, mut is_so: impl FnMut(&mut Harness<A>) -> bool) {
        let until = Instant::now() + PATIENCE;
        loop {
            self.settle();
            if is_so(self) {
                return;
            }
            assert!(self.bell.wait(until), "this never happened: {what}");
        }
    }

    /// Lets time pass. Whatever was due by then happens, in order.
    pub fn pass(&mut self, time: Duration) {
        let end = self.host.clock.now() + time;
        loop {
            let next = self.host.next_alarm().filter(|next| *next <= end);
            self.set_clock(next.unwrap_or(end));
            self.settle();
            if next.is_none() {
                return;
            }
        }
    }

    fn set_clock(&mut self, to: Instant) {
        if let Clock::Still { at, time } = &mut self.host.clock {
            let passed = to.saturating_duration_since(*at);
            *at = to;
            if let Ok(later) = time.checked_add(passed) {
                *time = later;
            }
        }
    }

    /// The window that has the keyboard.
    pub fn active_window(&self) -> &str {
        self.active
            .and_then(|id| self.host.win(id))
            .map_or("", |win| win.spec.key.as_str())
    }

    /// What the app says about its open windows.
    pub fn windows(&self) -> Vec<&WindowSpec> {
        self.host
            .wins
            .iter()
            .filter(|win| matches!(win.content, Content::App))
            .map(|win| &win.spec)
            .collect()
    }

    /// Gives the keyboard to a window, as a click on its tab does.
    pub fn activate_window(&mut self, key: &str) {
        let id = self.id_of(key);
        self.activate(id);
        self.settle();
    }

    /// Takes the keyboard from a window without giving it to another one, as when somebody clicks on another program.
    #[track_caller]
    pub fn leave_window(&mut self, key: &str) {
        let id = self.id_of(key);
        self.leave(id);
        self.settle();
    }

    /// Nobody can see this window, as when it is minimized, or somebody sees it again.
    #[track_caller]
    pub fn show_window(&mut self, key: &str, shown: bool) {
        let id = self.id_of(key);
        self.host.set_shown(id, shown);
        self.settle();
    }

    #[track_caller]
    fn id_of(&self, key: &str) -> WinId {
        match self.host.by_key(key) {
            Some(win) => win.id,
            None => panic!(
                "no window \"{key}\" is open, only {:?}",
                self.windows()
                    .iter()
                    .map(|spec| spec.key.as_str())
                    .collect::<Vec<_>>()
            ),
        }
    }

    /// All controls of the window with the keyboard, as `doma screen tree` prints them.
    pub fn tree(&self) -> Node {
        self.active
            .and_then(|id| self.host.tree(id))
            .unwrap_or_default()
    }

    pub fn tree_of(&self, window: &str) -> Node {
        self.host.tree(self.id_of(window)).unwrap_or_default()
    }

    /// What a screen reader gets to know about a window.
    #[track_caller]
    pub fn accesskit(&self, window: &str) -> accesskit::TreeUpdate {
        match self.host.describe(self.id_of(window)) {
            Some(update) => update,
            None => panic!("the window \"{window}\" has no content"),
        }
    }

    /// The control with this ID in the window with the keyboard.
    ///
    /// # Panics
    /// If there is none. The message lists the IDs there are.
    #[track_caller]
    pub fn node(&self, id: &str) -> Node {
        let tree = self.tree();
        match find(&tree, id) {
            Some(node) => node.clone(),
            None => {
                let mut ids = Vec::new();
                collect(&tree, &mut ids);
                panic!("no control \"{id}\", only {ids:?}")
            }
        }
    }

    /// Whether a control with this ID is there.
    pub fn has(&self, id: &str) -> bool {
        find(&self.tree(), id).is_some()
    }

    /// Moves the pointer to the middle of a control.
    #[track_caller]
    pub fn hover(&mut self, id: &str) {
        self.point_at(id, 0.5, 0.5);
    }

    /// Moves the pointer to a place in a control. 0 is its left or upper edge, 1 its right or lower one.
    #[track_caller]
    pub fn point_at(&mut self, id: &str, across: f64, down: f64) {
        let bounds = self.node(id).bounds;
        self.move_to(
            bounds.x + bounds.width * across,
            bounds.y + bounds.height * down,
        );
    }

    /// Moves the pointer, in logical pixels of the window with the keyboard. An open menu above that place gets it.
    pub fn move_to(&mut self, x: f64, y: f64) {
        let (id, x, y) = self.under(x, y);
        let others: Vec<WinId> = self
            .host
            .wins
            .iter()
            .filter(|win| win.id != id && win.pointer.is_some())
            .map(|win| win.id)
            .collect();
        for other in others {
            self.host.pointer_left(other);
        }
        self.host.pointer_moved(id, x, y);
        self.settle();
    }

    /// Moves the pointer through several places of the active window before the next picture, as a quick mouse does.
    pub fn move_through(&mut self, places: impl IntoIterator<Item = (f64, f64)>) {
        for (x, y) in places {
            let (id, x, y) = self.under(x, y);
            self.host.pointer_moved(id, x, y);
        }
        self.settle();
    }

    /// The menu or window at a place of the active window, and the place in it.
    fn under(&self, x: f64, y: f64) -> (WinId, f64, f64) {
        let active = self.active.unwrap_or_default();
        let scale = f64::from(self.scale);
        let mut from = (0.0, 0.0);
        let mut found = (active, x, y);
        for id in self.host.menu_windows() {
            let Some(win) = self.host.win(id) else {
                continue;
            };
            from.0 += f64::from(win.shown_at.x) / scale;
            from.1 += f64::from(win.shown_at.y) / scale;
            let (x, y) = (x - from.0, y - from.1);
            let (width, height) = win.size;
            if x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height) {
                found = (id, x, y);
            }
        }
        found
    }

    fn pointed(&self) -> Option<WinId> {
        self.host
            .wins
            .iter()
            .rev()
            .find(|win| win.pointer.is_some())
            .map(|win| win.id)
    }

    /// Holds these keys from now on, whatever else is done.
    pub fn hold(&mut self, mods: Mods) {
        self.host.mods = mods;
        if let Some(id) = self.active {
            self.host.holds(id, mods);
            self.settle();
        }
    }

    /// Presses a button where the pointer is.
    pub fn press_button(&mut self, button: MouseButton) {
        if let Some(id) = self.pointed() {
            self.host.pointer_pressed(id, button, self.clicks);
            self.settle();
        }
    }

    pub fn release_button(&mut self, button: MouseButton) {
        let dragged_in = std::mem::take(&mut self.dragged_in);
        if !dragged_in.is_empty() {
            if let Some(landing) = self.host.drag_dropped()
                && let Some((_, data)) = dragged_in.iter().find(|(form, _)| *form == landing.kind)
            {
                self.host.land(&landing, data);
            }
            self.settle();
            return;
        }
        if let Some(id) = self.pointed() {
            self.host.pointer_released(id, button);
            self.settle();
        }
    }

    /// Clicks a control with the pointer.
    #[track_caller]
    pub fn click(&mut self, id: &str) {
        self.click_with(id, MouseButton::Left, Mods::NONE);
    }

    /// The owner has chosen other clicks in Mouse Properties.
    pub fn set_clicks(&mut self, clicks: doma_desktop::Clicks) {
        self.host.clicks = clicks;
    }

    #[track_caller]
    pub fn right_click(&mut self, id: &str) {
        self.click_with(id, MouseButton::Right, Mods::NONE);
    }

    #[track_caller]
    pub fn double_click(&mut self, id: &str) {
        self.click(id);
        self.clicks -= 1000;
        self.click_with(id, MouseButton::Left, Mods::NONE);
    }

    /// Clicks with keys held, for example to select more rows.
    #[track_caller]
    pub fn click_with(&mut self, id: &str, button: MouseButton, mods: Mods) {
        // Far enough apart that two clicks aren't a double-click by accident.
        self.clicks += 1000;
        self.hover(id);
        self.host.mods = mods;
        self.press_button(button);
        self.release_button(button);
        self.host.mods = Mods::NONE;
    }

    /// What hangs on the pointer, as the app gave it to [`Cx::carry`].
    pub fn carried(&self) -> Option<&crate::collections::Carried> {
        self.host.drag()?.carried.as_ref()
    }

    /// How that looks.
    pub fn carried_picture(&mut self) -> Option<Picture> {
        let (size, pixels) = self.host.drag_picture(self.scale)?;
        Some(Picture {
            width: size.width as u32,
            height: size.height as u32,
            pixels: pixels.as_chunks::<4>().0.to_vec().into(),
        })
    }

    /// Drags something in from another program, that has these forms. Go on with [`Harness::hover`] and
    /// [`Harness::release_button`].
    pub fn drag_in(&mut self, forms: &[(&str, &[u8])]) {
        let own = |(form, data): &(&str, &[u8])| (form.to_string(), data.to_vec());
        self.dragged_in = forms.iter().map(own).collect();
        let kinds = forms.iter().map(|(form, _)| form.to_string()).collect();
        self.host.drag_enters(kinds);
        self.settle();
    }

    /// Takes hold of a control and begins to drag it. Go on with [`Harness::hover`] over another one, and let go with
    /// [`Harness::release_button`].
    #[track_caller]
    pub fn take_hold(&mut self, id: &str) {
        self.clicks += 1000;
        self.hover(id);
        self.press_button(MouseButton::Left);
        let at = self.node(id).bounds;
        let (x, y) = (at.x + at.width / 2.0, at.y + at.height / 2.0);
        for far in [3.0, 9.0] {
            self.move_to(x + far, y);
        }
    }

    /// Turns the wheel over the control, in logical pixels. More than 0 goes down.
    #[track_caller]
    pub fn scroll(&mut self, id: &str, dy: f64) {
        self.hover(id);
        if let Some(id) = self.pointed() {
            self.host.scrolled(id, 0.0, dy);
            self.settle();
        }
    }

    /// Turns the wheel by so many notches where the pointer is, with these keys held. More than 0 goes down.
    pub fn turn_wheel(&mut self, notches: i32, mods: Mods) {
        if let Some(id) = self.pointed() {
            let notch = f64::from(self.host.look.size.row) * 3.0;
            let before = std::mem::replace(&mut self.host.mods, mods);
            self.host.scrolled(id, 0.0, f64::from(notches) * notch);
            self.host.mods = before;
            self.settle();
        }
    }

    /// Moves two fingers apart over the control until what is there should be this many times as large, or together.
    #[track_caller]
    pub fn pinch(&mut self, id: &str, by: f64) {
        self.hover(id);
        if let Some(id) = self.pointed() {
            for _ in 0..4 {
                self.host.pinched(id, by.powf(0.25));
                self.settle();
            }
        }
    }

    /// Moves two fingers on the touchpad this far in 40 ms, and lifts them after they rested for a moment. If that is
    /// short, what they pushed goes on by itself: see [`Harness::pass`].
    #[track_caller]
    pub fn flick(&mut self, id: &str, (dx, dy): (f64, f64), rested: Duration) {
        self.hover(id);
        let Some(id) = self.pointed() else { return };
        // Touchpads say something about 100 times a second.
        let (step, times) = (Duration::from_millis(10), 5);
        for turn in 0..times {
            self.host
                .fingers_moved(id, dx / f64::from(times), dy / f64::from(times), turn * 10);
            self.settle();
            self.pass(step);
        }
        self.pass(rested);
        self.host
            .fingers_lifted(id, times * 10 + rested.as_millis() as u32);
        self.settle();
    }

    /// Puts fingers on the touchpad where the pointer is, without moving them.
    pub fn rest_fingers(&mut self) {
        if let Some(id) = self.pointed() {
            self.host.stop_gliding(id);
            self.settle();
        }
    }

    /// Presses keys, written like `Alt+O`, `Down` or `Return`.
    #[track_caller]
    pub fn press(&mut self, keys: &str) {
        let shortcut: Shortcut = match keys.parse() {
            Ok(shortcut) => shortcut,
            Err(wrong) => panic!("{wrong}"),
        };
        self.press_key(&KeyPress::new(shortcut.key, shortcut.mods));
    }

    pub fn press_key(&mut self, press: &KeyPress) {
        if let Some(id) = self.active {
            self.host.key(id, press);
            self.host.mods = Mods::NONE;
            self.settle();
        }
    }

    /// Alt alone, which goes to the menu bar, or closes a menu.
    pub fn let_go(&mut self, code: u32) {
        let Some(id) = self.active else { return };
        if self.host.hears_key_up(id) || self.all_keys {
            self.host.tell_focused(id, &Input::KeyUp(code));
        }
        self.settle();
    }

    /// `Alt` went down and up again, with nothing in between.
    pub fn tap_alt(&mut self) {
        if let Some(id) = self.active {
            self.host.alt_tapped(id);
            self.settle();
        }
    }

    /// Types text, one key after the other.
    pub fn type_text(&mut self, text: &str) {
        for letter in text.chars() {
            let lower = letter.to_lowercase().next().unwrap_or(letter);
            self.press_key(&KeyPress {
                key: match letter {
                    '\n' => Key::Return,
                    '\t' => Key::Tab,
                    _ => Key::Char(lower),
                },
                mods: Mods {
                    shift: letter.is_uppercase(),
                    ..Mods::NONE
                },
                text: (!letter.is_control()).then(|| letter.to_string()),
                latin: letter.is_ascii().then_some(lower),
                repeat: false,
                code: None,
                real: None,
            });
        }
    }

    /// What Search finds in the menus of a window.
    pub fn commands(&self, window: &str) -> Vec<doma_desktop::Command> {
        self.host.commands(window)
    }

    /// Uses a control's own action instead of the pointer, as `doma screen invoke` does.
    pub fn invoke(
        &mut self,
        window: &str,
        id: &str,
        action: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal> {
        let done = self.host.invoke(window, id, action, value);
        self.settle();
        done
    }

    /// Asks a window to close, as its close box does.
    pub fn close(&mut self, window: &str) {
        let id = self.id_of(window);
        self.host.close_wanted(id);
        self.settle();
    }

    /// Resizes a window as a person does, in logical pixels.
    pub fn resize(&mut self, window: &str, width: f32, height: f32) {
        let id = self.id_of(window);
        self.host.configure(id, (width, height), self.scale, true);
        self.settle();
    }

    /// The size of a window in logical pixels.
    pub fn size_of(&self, window: &str) -> (f32, f32) {
        self.host.by_key(window).map_or((0.0, 0.0), |win| win.size)
    }

    /// Moves everything to another scale, as another display would.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        let sizes: Vec<_> = self
            .host
            .wins
            .iter()
            .map(|win| (win.id, win.size))
            .collect();
        for (id, size) in sizes {
            self.host.configure(id, size, scale, false);
        }
        self.settle();
    }

    /// The names of the displays, for a lock screen.
    pub fn set_displays(&mut self, displays: &[&str]) {
        self.host
            .set_displays(displays.iter().map(|name| display(name)).collect());
        self.settle();
    }

    /// Turns Caps Lock on or off, and chooses one of the keyboard layouts.
    pub fn set_keyboard(&mut self, caps_lock: bool, layout: u32) {
        let layouts = self.host.keyboard().layouts.clone();
        self.host.set_keyboard(Keyboard {
            caps_lock,
            layout,
            layouts,
        });
        self.settle();
    }

    /// Sets the names of the keyboard layouts there are, such as `["English (US)", "German"]`.
    pub fn set_keyboard_layouts(&mut self, names: &[&str]) {
        let layouts = names.iter().map(|name| name.to_string()).collect();
        self.host.set_keyboard(Keyboard {
            layouts,
            ..self.host.keyboard().clone()
        });
        self.settle();
    }

    /// A line from the compositor, for parts of the desktop.
    pub fn from_desktop(&mut self, line: &ToProgram) {
        self.host.hear(line);
        self.settle();
    }

    /// Gives the control with the keyboard what an input method writes: [`Input::Preedit`] and [`Input::Commit`].
    pub fn write(&mut self, input: &Input) {
        if let Some(id) = self.active {
            self.host.tell_focused(id, input);
            self.settle();
        }
    }

    /// The text on the clipboard of this test. The one of the computer isn't touched.
    pub fn clipboard(&mut self) -> &mut String {
        &mut self.clipboard
    }

    /// Another program copies or cuts these files.
    pub fn others_take(&mut self, files: &[std::path::PathBuf], cut: bool) {
        self.private = None;
        self.clipboard.clear();
        let carried = Carried::taken(files, cut);
        self.files = Some(carried.clone());
        self.copied = Some(carried);
        self.holds(false);
        self.settle();
    }

    /// Another program copies this, such as a picture.
    pub fn others_copy(&mut self, carried: Carried) {
        self.private = None;
        self.clipboard = carried.data("STRING").map_or_else(String::new, |text| {
            String::from_utf8_lossy(&text).into_owned()
        });
        self.copied = Some(carried);
        self.files = None;
        self.holds(false);
        self.settle();
    }

    /// Everything that is on the clipboard of this test, in all forms.
    pub fn copied(&self) -> Option<&Carried> {
        self.copied.as_ref()
    }

    fn holds(&mut self, own: bool) {
        let has = |form: &&str| {
            self.copied
                .as_ref()
                .is_some_and(|on| on.data(form).is_some())
        };
        self.host.clipboard(Holds {
            files: has(&crate::collections::FILES),
            picture: crate::app::PICTURES.iter().any(has),
            png_only: has(&"image/png")
                && !crate::collections::TEXT.iter().any(has)
                && !crate::collections::TAKES.iter().any(has),
            own,
        });
    }

    /// What the app put on the clipboard for programs that take files.
    pub fn taken(&self) -> Option<&Carried> {
        self.files.as_ref()
    }

    /// What is selected somewhere, for the middle button.
    pub fn marked(&mut self) -> &mut Option<String> {
        &mut self.marked
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Whether a control asked for every key, also those of the desktop.
    pub fn wants_all_keys(&self) -> bool {
        self.all_keys
    }

    /// What an input method knows about the field with the keyboard: its cursor, in pixels of the window, and its text.
    pub fn input_method(&self) -> Option<&TextArea> {
        self.text_area.as_ref()
    }

    pub fn has_quit(&self) -> bool {
        self.quit
    }

    /// The items of the open menu, the innermost one.
    pub fn open_menu(&self) -> Vec<MenuItem> {
        self.host.open_items()
    }

    /// Reads the look again, after a test changed it in the folder that `DOMA_LOOK` names.
    pub fn reload_look(&mut self) -> Result<(), String> {
        let result = self.host.reload_look();
        self.settle();
        result
    }

    /// How often things happened.
    pub fn counts(&self) -> Counts {
        self.host.counts
    }

    /// What is kept so that work is done only once: how many texts and how many letters. It must not grow for ever.
    pub fn kept(&self) -> (usize, usize) {
        self.host.kept()
    }

    /// Another program wants these files opened, or somebody has started the app a second time.
    #[cfg(feature = "shell")]
    pub fn call(&mut self, files: &[&str]) {
        self.host
            .called(files.iter().map(|file| file.to_string()).collect());
        self.settle();
    }

    /// Stops the app and starts it again with what it saved.
    pub fn restart(&mut self) {
        let saved = self.host.saved();
        self.restart_with(saved);
    }

    /// What would be written to the disk.
    pub fn saved(&mut self) -> Value {
        self.host.saved()
    }

    /// The app's last reported choices, including its defaults.
    pub fn preferences(&self) -> Value {
        self.host.choices().clone()
    }

    /// A change from another window, a reset, or a different profile.
    pub fn set_preferences(&mut self, preferences: Value) {
        self.host.preferences = Preferences::memory(preferences);
        self.host.load_preferences();
        self.settle();
    }

    /// Starts the app again with this state, for example one that another version saved.
    pub fn restart_with(&mut self, saved: Value) {
        self.canvases.clear();
        self.active = None;
        self.quit = false;
        self.bell = Arc::new(Bell::default());
        let clock = self.host.clock.clone();
        self.host = start(
            self.info,
            &self.place,
            saved,
            Vec::new(),
            self.host.preferences.value().clone(),
            &self.make,
            &self.bell,
            Some(clock),
        );
        self.settle();
    }

    /// The picture of the window with the keyboard, with its open menus, as it is on the screen.
    pub fn picture(&mut self) -> Picture {
        let key = self.active_window().to_string();
        self.picture_of(&key)
    }

    /// The picture of a window, with its open menus. It is as large as it has to be for them.
    #[track_caller]
    pub fn picture_of(&mut self, window: &str) -> Picture {
        self.settle();
        let id = self.id_of(window);
        // Each layer with its place from the corner of the window's content.
        let mut layers: Vec<(Rect, &[u8])> = Vec::new();
        let mut from = crate::geometry::Point::default();
        for win in std::iter::once(id).chain(self.host.menu_windows()) {
            let Some(shown) = self.host.win(win) else {
                continue;
            };
            if win != id {
                from = from.offset(shown.shown_at.x, shown.shown_at.y);
            }
            if let Some((_, size, pixels)) = self.canvases.iter().find(|(other, ..)| *other == win)
            {
                let own = shown.corner();
                let corner = from.offset(-own.x, -own.y);
                let place = Rect::new(corner.x, corner.y, size.width, size.height);
                layers.push((place, pixels));
            }
        }
        let all = layers
            .iter()
            .fold(Rect::EMPTY, |all, (place, _)| all.union(*place));
        let mut picture = Picture {
            width: all.width as u32,
            height: all.height as u32,
            pixels: vec![[0; 4]; (all.width * all.height) as usize].into(),
        };
        for (place, pixels) in layers {
            for (at, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let x = at as i32 % place.width + place.x - all.x;
                let y = at as i32 / place.width + place.y - all.y;
                let own = &mut picture.pixels[(y * all.width + x) as usize];
                let behind = 255 - u32::from(pixel[3]);
                for part in 0..4 {
                    own[part] =
                        (u32::from(pixel[part]) + u32::from(own[part]) * behind / 255) as u8;
                }
            }
        }
        picture
    }

    /// Draws everything of a window again and compares it with what was drawn bit by bit. Returns how many pixels
    /// differ and by how much. More than 2 of 255 means that a change wasn't noticed.
    pub fn repaint(&mut self, window: &str) -> (usize, u8) {
        self.settle();
        let id = self.id_of(window);
        let Some((_, all)) = self.host.paint_all(id) else {
            return (0, 0);
        };
        let shown = self
            .canvases
            .iter()
            .find(|(other, ..)| *other == id)
            .map(|(_, _, pixels)| pixels.as_slice())
            .unwrap_or_default();
        differences(shown, &all)
    }

    /// How long it takes to draw all of a window.
    pub fn measure_repaint(&mut self, window: &str) -> Duration {
        let id = self.id_of(window);
        self.host.damage_all(id);
        let start = Instant::now();
        self.paint(id);
        start.elapsed()
    }

    /// Writes the picture of the window with the keyboard as a PNG file.
    pub fn save_picture(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let picture = self.picture();
        write_png(&picture, path)
    }

    /// Whether a window belongs to another one, as a dialog does.
    pub fn parent_of(&self, window: &str) -> Option<String> {
        match &self.host.by_key(window)?.spec.kind {
            Kind::Dialog { parent } | Kind::Popup { parent, .. } => Some(parent.clone()),
            _ => None,
        }
    }
}

/// How many pixels differ, and the largest difference of one color.
pub(crate) fn differences(a: &[u8], b: &[u8]) -> (usize, u8) {
    if a.len() != b.len() {
        return (a.len().max(b.len()) / 4, 255);
    }
    let mut result = (0, 0);
    for (a, b) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        if a != b {
            let most = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
            result = (result.0 + 1, result.1.max(most.unwrap_or(0)));
        }
    }
    result
}

/// Writes a picture as a PNG file.
pub fn write_png(picture: &Picture, path: impl AsRef<Path>) -> std::io::Result<()> {
    let straight: Vec<u8> = picture
        .pixels
        .iter()
        .flat_map(|pixel| {
            let alpha = u32::from(pixel[3]).max(1);
            let part = |part: u8| ((u32::from(part) * 255 + alpha / 2) / alpha).min(255) as u8;
            [part(pixel[0]), part(pixel[1]), part(pixel[2]), pixel[3]]
        })
        .collect();
    image::RgbaImage::from_raw(picture.width, picture.height, straight)
        .ok_or_else(|| std::io::Error::other("the picture has the wrong size"))?
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(std::io::Error::other)
}

fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, id))
}

fn collect(node: &Node, ids: &mut Vec<String>) {
    if !node.id.is_empty() {
        ids.push(node.id.clone());
    }
    node.children.iter().for_each(|child| collect(child, ids));
}

/// As large as the pictures of the design.
fn display(name: &str) -> Display {
    Display {
        name: name.to_string(),
        size: (1440.0, 900.0),
    }
}

#[allow(clippy::too_many_arguments)]
fn start<A: App>(
    info: AppInfo,
    place: &LookPlace,
    saved: Value,
    args: Vec<String>,
    preferences: Value,
    make: &Make<A>,
    bell: &Arc<Bell>,
    clock: Option<Clock>,
) -> Host {
    let clock = clock.unwrap_or_else(|| Clock::Still {
        at: Instant::now(),
        // The time in all pictures of the design, even without a time zone database.
        time: jiff::civil::datetime(2026, 12, 24, 14, 5, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .expect("the design time is valid in UTC"),
    });
    let host = Host::new::<A>(
        info,
        place.clone(),
        Painter::repeatable(),
        clock,
        vec![display("HEADLESS-1")],
        saved,
        args,
        Preferences::memory(preferences),
        |start, cx| make(start, cx),
    );
    let host = match host {
        Ok(host) => host,
        Err(problem) => panic!("{problem}"),
    };
    let bell = bell.clone();
    host.set_waker(Arc::new(move || bell.ring()));
    host
}
