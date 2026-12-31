//! The compositor as `doma screen` sees it: which windows there are, what is in them, and what a click would hit.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

use doma_desktop::ToProgram;
use doma_screens::{
    Area, Code, Control, Costs, Described, Input, Picture, Place, Program, Reading, Refusal,
    protocol::{Button, Display, Node, Rect, Window},
};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::{LayerSurface, find_popup_root_surface, layer_map_for_output},
    output::Output,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Logical, Point, Rectangle},
    wayland::compositor::with_states,
};

use super::{
    Served,
    apps::{Busy, Key, Said},
    drawn::Drawing,
    hand::{Gets, Sent},
};
use crate::{
    clients,
    displays::geometry,
    picture::PictureError,
    scene::Item,
    seat::{Owner, Under},
    state::State,
    windows::from_rect,
    wm::{Info, WindowId},
};

/// Layers and the lock screen aren't windows for [`crate::wm`], and get their numbers from here on.
const NOT_WINDOWS: u64 = 1_000_000_000;

/// The number of a layer or of a cover. Goes with its surface.
struct Number(u64);

/// The compositor, while a request is looked at.
pub(super) struct Desk<'a> {
    pub state: &'a mut State,
    pub served: &'a mut Served,
}

/// A window and everything that finds it.
pub(super) struct Listed {
    pub id: u64,
    pub pid: Option<u32>,
    pub key: Key,
    pub surface: WlSurface,
    /// On the desktop.
    pub place: Rectangle<i32, Logical>,
    what: What,
}

enum What {
    Window(Info),
    /// `true` if it can be seen, and the display that it is on.
    Layer(LayerSurface, bool, String),
    Cover,
}

pub(super) fn rect(area: Rectangle<i32, Logical>) -> Rect {
    Rect {
        x: area.loc.x.into(),
        y: area.loc.y.into(),
        width: area.size.w.into(),
        height: area.size.h.into(),
    }
}

/// Everything that a part of a pixel belongs to.
fn whole_pixels(area: Rect) -> Rectangle<i32, Logical> {
    // Casting stops at the ends of the range, so nothing overflows.
    let start = (area.x.floor() as i32, area.y.floor() as i32);
    let end = (
        (area.x + area.width).ceil() as i32,
        (area.y + area.height).ceil() as i32,
    );
    Rectangle::new(
        start.into(),
        (end.0.saturating_sub(start.0), end.1.saturating_sub(start.1)).into(),
    )
}

fn pid_of(surface: &WlSurface) -> Option<u32> {
    let pid = clients::pid(&surface.client()?)?;
    u32::try_from(pid).ok()
}

/// Whether a surface shows anything. Without a picture it is only about to open, or hidden.
fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

/// The number of something that isn't a window.
fn number(surface: &WlSurface, next: &Cell<u64>) -> u64 {
    with_states(surface, |states| {
        states.data_map.insert_if_missing_threadsafe(|| {
            next.set(next.get() + 1);
            Number(NOT_WINDOWS + next.get())
        });
        states.data_map.get::<Number>().map_or(0, |number| number.0)
    })
}

fn window(state: &State, id: WindowId) -> Option<Listed> {
    let info = state.windows.wm.info(id)?;
    Some(Listed {
        id: id.0,
        pid: info.pid,
        key: Key::Window(info.key.as_deref().unwrap_or_default().to_owned()),
        surface: state.windows.surface(id)?,
        place: from_rect(info.content),
        what: What::Window(info),
    })
}

/// Everything that has controls: windows, the one used last first, then the parts of the desktop.
pub(super) fn list(state: &State, next: &Cell<u64>) -> Vec<Listed> {
    let windows = state.windows.wm.all_by_use().into_iter();
    let windows = windows.filter_map(|id| window(state, id));
    let covers = state.items().into_iter().filter_map(|item| {
        let Item::Cover { output, surface } = item else {
            return None;
        };
        Some(Listed {
            id: number(&surface, next),
            pid: pid_of(&surface),
            key: Key::Cover(output.name()),
            place: geometry(&output),
            surface,
            what: What::Cover,
        })
    });
    // The lock screen has the keyboard, and what is behind it can't be reached.
    let mut all: Vec<Listed> = covers.collect();
    all.extend(windows);
    all.extend(layers(state, next));
    all
}

fn layers(state: &State, next: &Cell<u64>) -> Vec<Listed> {
    let shown: Vec<WlSurface> = state
        .items()
        .into_iter()
        .filter_map(|item| match item {
            Item::Layer { layer, .. } => Some(layer.wl_surface().clone()),
            _ => None,
        })
        .collect();
    let outputs: Vec<&Output> = state.displays.outputs().collect();
    let mut all = Vec::new();
    for output in outputs {
        let map = layer_map_for_output(output);
        for layer in map.layers().rev().filter(|layer| layer.alive()) {
            let Some(mut place) = map.layer_geometry(layer) else {
                continue;
            };
            place.loc += output.current_location();
            let surface = layer.wl_surface().clone();
            if !has_picture(&surface) {
                continue;
            }
            all.push(Listed {
                id: number(&surface, next),
                pid: pid_of(&surface),
                key: match crate::desktop::is_ask(layer) {
                    true => Key::Question,
                    false => Key::Window(layer.namespace().to_owned()),
                },
                place,
                what: What::Layer(layer.clone(), shown.contains(&surface), output.name()),
                surface,
            });
        }
    }
    all
}

/// Whether a process has a window or a layer that hasn't drawn anything yet.
pub(super) fn is_opening(state: &State, pid: u32) -> bool {
    let windows = state.protocols.xdg_shell.toplevel_surfaces().iter();
    let windows = windows.map(|window| window.wl_surface().clone());
    let layers = state.displays.outputs().flat_map(|output| {
        let map = layer_map_for_output(output);
        let layers = map.layers().map(|layer| layer.wl_surface().clone());
        layers.collect::<Vec<_>>()
    });
    windows
        .chain(layers)
        .any(|surface| surface.alive() && pid_of(&surface) == Some(pid) && !has_picture(&surface))
}

/// Counts what every window has drawn. Returns the processes that did.
pub(super) fn count_pictures(state: &State, served: &mut Served) -> BTreeSet<u32> {
    let windows: Vec<Drawing> = list(state, &served.next)
        .into_iter()
        .map(|listed| Drawing {
            id: listed.id,
            pid: listed.pid,
            surface: listed.surface,
            place: listed.place,
        })
        .collect();
    let shown = !state.displays.are_behind();
    served.drawn.count(&windows, state.stats.frames, shown)
}

impl Desk<'_> {
    pub fn list(&self) -> Vec<Listed> {
        list(self.state, &self.served.next)
    }

    fn find(&self, id: u64) -> Option<Listed> {
        if id < NOT_WINDOWS {
            return window(self.state, WindowId(id));
        }
        self.list().into_iter().find(|listed| listed.id == id)
    }

    /// The surface of the window that has the keyboard, also while a menu of it is open.
    fn with_keyboard(&self) -> Option<WlSurface> {
        let focus = self.state.seat.keyboard().current_focus()?;
        match self.state.popups.find_popup(&focus) {
            Some(popup) => find_popup_root_surface(&popup).ok(),
            None => Some(focus),
        }
    }

    fn said(&self, listed: &Listed) -> Said {
        let said = self.served.apps.said(listed.pid, listed.id, &listed.key);
        if matches!(said, Said::Tree(_, false)) {
            self.served.looked.set(true);
        }
        said
    }

    fn describe_listed(&self, listed: &Listed) -> Described {
        // As long as something hasn't been followed up, programs haven't even heard of it.
        let hand = &self.served.hand;
        let settled = hand.is_in_a_press() || !(self.state.unsettled() || hand.is_typing());
        match self.said(listed) {
            Said::Nothing => Described::Nothing,
            Said::Tree(Some(tree), true) if settled => Described::Now(tree),
            Said::Tree(tree, _) => Described::Before(tree.unwrap_or_else(|| {
                // On its way. Whoever looks for something in there has to wait.
                Arc::new(Node {
                    role: "window".into(),
                    bounds: Rect {
                        x: 0.0,
                        y: 0.0,
                        ..rect(listed.place)
                    },
                    ..Node::default()
                })
            })),
        }
    }

    fn window(&self, listed: &Listed, focus: Option<&WlSurface>) -> Window {
        let said = self.said(listed);
        let has_tree = said != Said::Nothing;
        let title = |fallback: &str| match &said {
            Said::Tree(Some(tree), _) if !tree.name.is_empty() => tree.name.clone(),
            _ => fallback.to_owned(),
        };
        let has_keyboard = focus == Some(&listed.surface);
        let covered = self.state.is_covered();
        let window = Window {
            id: listed.id,
            app: String::new(),
            title: String::new(),
            bounds: rect(listed.place),
            shadow: None,
            title_bar: Rect::default(),
            active: has_keyboard,
            visible: true,
            pid: listed.pid,
            has_tree,
            parent: None,
            minimized: false,
            maximized: false,
            attention: false,
            silent: false,
            icon: None,
            display: None,
        };
        match &listed.what {
            What::Window(info) => Window {
                app: info.app.to_string(),
                title: info.title.to_string(),
                shadow: None,
                title_bar: rect(from_rect(info.title_bar)),
                // Search can have the keyboard while a window stays the active one for its app.
                active: has_keyboard || (info.active && focus.is_none() && !covered),
                visible: info.visible && !covered,
                parent: info.parent.map(|parent| parent.0),
                minimized: info.minimized,
                maximized: info.maximized,
                attention: info.attention,
                silent: info.silent,
                icon: self.state.windows.icon_name(info.id),
                ..window
            },
            What::Layer(layer, shown, display) => Window {
                display: Some(display.clone()),
                app: layer.namespace().to_owned(),
                title: title(layer.namespace()),
                visible: *shown,
                ..window
            },
            What::Cover => {
                let name = listed.pid.and_then(|pid| self.served.apps.name(pid));
                let app = name.unwrap_or("lock").to_owned();
                let display = match &listed.key {
                    Key::Cover(display) => Some(display.clone()),
                    Key::Window(_) | Key::Question => None,
                };
                Window {
                    title: title(&app),
                    app,
                    display,
                    ..window
                }
            }
        }
    }

    /// Whether everybody who got something has answered it. If time alone can change that, `served.wake` says when.
    fn everybody_answered(&self) -> bool {
        self.served.looked.set(true);
        if self.served.hand.is_in_a_press() {
            return true;
        }
        if self.served.hand.is_typing()
            || self.state.unsettled()
            || self.state.displays.are_behind()
        {
            return false;
        }
        self.has_answered_so_far()
    }

    /// The same for what has been sent already.
    pub fn has_answered_so_far(&self) -> bool {
        let now = Instant::now();
        let sent = self.served.hand.sent;
        let to = sent.and_then(|sent| self.find(sent.to?));
        // A click on **Lock now** or **Preview** covers the window that got it. That gets no frames any more and can't show what is
        // new, so nobody waits for it longer than for any other program.
        let is_covered = self.state.is_covered();
        let got_it = sent.filter(|sent| !is_covered || sent.to >= Some(NOT_WINDOWS));
        let got_it = got_it.and_then(|sent| Some((to.as_ref()?.pid?, sent.at)));
        match self.served.apps.busy(got_it, now) {
            Busy::Yes => return false,
            Busy::Until(end) => {
                self.served.wake_at(end);
                return false;
            }
            Busy::No => {}
        }
        let (Some(sent), Some(to)) = (sent, to) else {
            return true;
        };
        if self.served.apps.describes(to.pid)
            || self.served.drawn.at(to.id, self.state.stats.frames) > sent.frame
            || now >= sent.enough()
        {
            return true;
        }
        self.served.wake_at(sent.enough());
        false
    }

    /// Everybody could have something to do now.
    fn sent(&mut self, to: Option<u64>) {
        self.served.hand.sent = Some(Sent {
            to,
            frame: self.state.stats.frames,
            at: Instant::now(),
        });
        self.served.apps.all_have_news();
        self.served.looked.set(true);
    }

    fn window_with(&self, gets: Gets) -> Option<u64> {
        match gets {
            Gets::UnderPointer => self.at(self.state.seat.pointer_location()),
            Gets::Keyboard => {
                let focus = self.with_keyboard()?;
                let all = self.list();
                all.iter()
                    .find(|listed| listed.surface == focus)
                    .map(|listed| listed.id)
            }
        }
    }

    fn at(&self, at: Point<f64, Logical>) -> Option<u64> {
        match self.state.under(at) {
            Under::Surface { of, .. } => match of {
                Owner::Window(id) => Some(id.0),
                Owner::Layer(root) => Some(number(&root, &self.served.next)),
                Owner::Cover => {
                    let output = self.state.displays.at(at)?;
                    self.list()
                        .into_iter()
                        .find(|listed| listed.key == Key::Cover(output.name()))
                        .map(|listed| listed.id)
                }
            },
            Under::Decor(spot) => Some(spot.window.0),
            Under::Menu(window) => Some(window.0),
            Under::Nothing => None,
        }
    }

    /// What a picture shows, in whole logical pixels.
    fn view(&self, area: Area) -> Result<crate::scene::View, Refusal> {
        let gone = || Refusal::new(Code::NotFound, "The window is gone.");
        match area {
            Area::Screen => {
                let outputs: Vec<&Output> = self.state.displays.outputs().collect();
                if let [only] = outputs.as_slice() {
                    let view = self.state.view_of_display(&only.name(), false);
                    return view.map_err(refused);
                }
                let whole = outputs
                    .iter()
                    .map(|output| geometry(output))
                    .reduce(Rectangle::merge)
                    .ok_or_else(|| Refusal::refused("There is no display to take a picture of."))?;
                // So that no display loses anything.
                let scale = outputs
                    .iter()
                    .map(|output| output.current_scale().fractional_scale())
                    .fold(1.0, f64::max);
                Ok(crate::scene::View {
                    scale,
                    ..self.state.view_of_area(whole, false)
                })
            }
            Area::Region(region) => Ok(self.state.view_of_area(whole_pixels(region), false)),
            Area::Window(id) if id < NOT_WINDOWS => {
                self.state.view_of_window(WindowId(id)).map_err(refused)
            }
            Area::WindowRegion(id, region) if id < NOT_WINDOWS => {
                let content = self.state.window_content(WindowId(id)).ok_or_else(gone)?;
                let view = self.state.view_of_window(WindowId(id)).map_err(refused)?;
                let mut area = whole_pixels(region);
                area.loc += content.loc;
                Ok(crate::scene::View { area, ..view })
            }
            Area::Window(id) | Area::WindowRegion(id, _) => {
                let place = self.find(id).ok_or_else(gone)?.place;
                let area = match area {
                    Area::WindowRegion(_, region) => {
                        let mut part = whole_pixels(region);
                        part.loc += place.loc;
                        part
                    }
                    _ => place,
                };
                Ok(self.state.view_of_area(area, false))
            }
        }
    }
}

/// These processes and everything they have started, as far as it still runs.
fn family(mut found: BTreeSet<u32>) -> BTreeSet<u32> {
    let Ok(folder) = std::fs::read_dir("/proc") else {
        return found;
    };
    let mut others: Vec<(u32, u32)> = folder
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter_map(|pid| Some((pid, Reading::parent_of(pid)?)))
        .collect();
    // Children can have a smaller number than their parents, so one look isn't always enough.
    loop {
        let before = found.len();
        others.retain(|(pid, parent)| !(found.contains(parent) && found.insert(*pid)));
        if found.len() == before {
            return found;
        }
    }
}

fn refused(error: PictureError) -> Refusal {
    let code = match error {
        PictureError::NoWindow(_) | PictureError::NoDisplay(_) => Code::NotFound,
        _ => Code::Refused,
    };
    Refusal::new(code, error.to_string())
}

impl doma_screens::Screen for Desk<'_> {
    fn windows(&self) -> Vec<Window> {
        let focus = self.with_keyboard();
        let mut windows: Vec<Window> = self
            .list()
            .iter()
            .map(|listed| self.window(listed, focus.as_ref()))
            .collect();
        // Search, for example, once it is open. The order of the others stays.
        windows.sort_by_key(|window| !window.active);
        windows
    }

    fn describe(&self, window: u64) -> Described {
        self.find(window)
            .map_or(Described::Nothing, |listed| self.describe_listed(&listed))
    }

    fn frame_controls(&self, window: &Window) -> Vec<Node> {
        let id = WindowId(window.id);
        let wm = &self.state.windows.wm;
        // Behind the lock screen, minimized or in full screen: there is no frame to see.
        let framed = |info: &crate::wm::Info| info.visible && !info.fullscreen;
        if self.state.is_covered() || !wm.info(id).as_ref().is_some_and(framed) {
            return Vec::new();
        }
        let Some(dress) = self.state.dress(id) else {
            return Vec::new();
        };
        let mut controls = self.state.decor.controls(&dress);
        if let Some(menu) = self
            .state
            .seat
            .menu
            .as_ref()
            .filter(|menu| menu.window == id)
            && let Some(info) = wm.info(id)
        {
            controls.extend(menu.controls(&dress.app, info.content.origin()));
        }
        controls
    }

    fn window_at(&self, x: f64, y: f64) -> Option<u64> {
        self.at((x, y).into())
    }

    fn answered(&self) -> bool {
        self.everybody_answered()
    }

    fn refusal(&mut self) -> Option<Refusal> {
        self.served.apps.take_refusal()
    }

    fn frame(&self) -> u64 {
        self.state.stats.frames
    }

    fn drawn_at(&self, window: u64) -> u64 {
        self.served.drawn.at(window, self.state.stats.frames)
    }

    fn displays(&self) -> Vec<Display> {
        self.state.displays.described()
    }

    fn input(&mut self, input: &Input) -> Result<(), Refusal> {
        // Before anything moves: a click that closes a window was for that window.
        let before = match input {
            Input::Press { .. } | Input::Release { .. } => self.window_with(Gets::UnderPointer),
            _ => None,
        };
        let Some(gets) = self.served.hand.act(self.state, input)? else {
            return Ok(());
        };
        if !self.served.hand.is_in_a_press() {
            let to = before.or_else(|| self.window_with(gets));
            self.sent(to);
        }
        Ok(())
    }

    fn invoke(
        &mut self,
        control: &Control,
        action: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal> {
        let window = control.window.id;
        match control.place {
            Place::Window if action == "click" && window < NOT_WINDOWS => {
                self.state.activate_window(WindowId(window));
                self.sent(Some(window));
                return Ok(());
            }
            Place::Around(_) if action == "click" => {
                let (x, y) = control.on_screen().center();
                if self.at((x, y).into()) != Some(window) {
                    let message = format!("{} is covered.", control.title());
                    return Err(Refusal::new(Code::Covered, message));
                }
                let button = Button::Left;
                self.input(&Input::Move { x, y })?;
                self.input(&Input::Press { button })?;
                return self.input(&Input::Release { button });
            }
            Place::Window | Place::Around(_) => {
                return Err(Refusal::unsupported(format!(
                    "The desktop draws {} and knows only \"click\" for it.",
                    control.title()
                )));
            }
            Place::Tree(_) => {}
        }
        if control.node.id.is_empty() {
            return Err(Refusal::unsupported(format!(
                "{} has no ID, so its app can't be told which one is meant. Click it instead.",
                control.title()
            )));
        }
        let listed = self.find(window);
        let who = listed.and_then(|listed| self.served.apps.who_does(listed.pid, &listed.key));
        let (Some((program, key)), Some(server)) = (who, crate::desktop::server(self.state)) else {
            return Err(Refusal::unsupported(format!(
                "{} doesn't take actions. Click it instead.",
                control.window.app
            )));
        };
        let request = server.ask(program, |request| ToProgram::Invoke {
            request,
            window: key,
            id: control.node.id.clone(),
            action: action.to_owned(),
            value: value.map(str::to_owned),
        });
        self.served.apps.invoked(program, request);
        self.sent(Some(window));
        Ok(())
    }

    fn picture(&mut self, area: Area) -> Result<Picture, Refusal> {
        let view = self.view(area)?;
        let picture = self.state.picture(&view).map_err(refused)?;
        Picture::new(picture.width, picture.height, picture.pixels)
            .ok_or_else(|| Refusal::refused("The picture came back incomplete."))
    }

    fn set_displays(&mut self, displays: &[Display]) -> Result<(), Refusal> {
        self.state
            .set_displays(displays.to_vec())
            .map_err(|error| Refusal::refused(error.to_string()))?;
        self.sent(None);
        Ok(())
    }

    fn leave_alone(&mut self, minutes: u32) -> Result<(), Refusal> {
        self.state
            .pass_time(std::time::Duration::from_secs(60 * u64::from(minutes)));
        self.sent(None);
        Ok(())
    }

    fn reload_look(&mut self) -> Result<(), Refusal> {
        // Frames and apps read the same file, and with a mistake in it all of them would keep the old look without a word.
        if let Err(mistake) = doma_look::LookPlace::find().read() {
            return Err(Refusal::refused(mistake.to_string()));
        }
        self.state.reload_decor();
        let programs = self.served.apps.all();
        if let Some(server) = crate::desktop::server(self.state) {
            for program in programs {
                server.ask(program, |request| ToProgram::ReloadLook { request });
            }
        }
        self.sent(None);
        Ok(())
    }

    fn time_frames(&self, until: Instant) {
        let pids: Vec<u32> = self.costs().programs.iter().map(|p| p.pid).collect();
        let mut timing = self.served.timing.borrow_mut();
        timing.start(until, self.state.stats.frames, &pids);
    }

    fn costs(&self) -> Costs {
        let own = std::process::id();
        let mut programs = BTreeMap::new();
        for pid in self.state.connected_processes() {
            let pid = pid.cast_unsigned();
            programs.insert(pid, String::new());
        }
        for listed in self.list() {
            if let (Some(pid), What::Window(info)) = (listed.pid, &listed.what) {
                programs.insert(pid, info.app.to_string());
            }
        }
        for (pid, app) in self.served.apps.processes() {
            programs.insert(pid, app.to_owned());
        }
        // Services have no window and no connection to here. They belong to the screen all the same.
        for pid in family(self.served.session.into_iter().chain([own]).collect()) {
            programs.entry(pid).or_default();
        }
        programs.insert(own, "compositor".into());
        Costs {
            frames: self.state.stats.frames,
            damaged_pixels: self.state.stats.damaged_pixels,
            programs: programs
                .into_iter()
                .map(|(pid, name)| Program {
                    pid,
                    name,
                    frames: match pid == own {
                        true => self.state.stats.frames,
                        false => self.served.drawn.frames_of(pid),
                    },
                    times: self.served.timing.borrow().of(pid),
                })
                .collect(),
        }
    }

    fn environment(&self) -> Vec<(String, String)> {
        let mut environment = vec![
            ("XDG_CURRENT_DESKTOP".to_owned(), "Doma".to_owned()),
            ("XDG_SESSION_TYPE".to_owned(), "wayland".to_owned()),
        ];
        if let Some(socket) = &self.state.app_socket {
            let socket = socket.to_string_lossy().into_owned();
            environment.push(("WAYLAND_DISPLAY".to_owned(), socket));
        }
        // An empty one leads nowhere. The one of the desktop outside would lead to the owner's windows.
        let x11 = crate::thirdparty::x11_display(self.state);
        if x11.is_some() || std::env::var_os("DISPLAY").is_some() {
            environment.push(("DISPLAY".to_owned(), x11.unwrap_or_default()));
        }
        environment
    }

    fn taken_over(&mut self, taken: bool) {
        // What is still being typed belongs to somebody whose input is dropped now.
        self.served.hand.stop_typing();
        self.served.status.taken = taken;
    }

    fn paused(&mut self, paused: bool) {
        self.served.status.paused = paused;
    }
}
