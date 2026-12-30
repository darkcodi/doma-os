//! Picture Viewer as an app: which picture shows, and what the buttons do to it.

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use doma_explorer::{
    home::Home,
    model::{Opener, Preferences},
};
use doma_pictures::{Frame, is_picture};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

use crate::{
    canvas::{Held, Pixels},
    film::Film,
    folder::{Row, pictures_in},
    outside::{self, Places},
    sight::Sight,
    store::{self, Detail, Read, Store},
    view,
};

pub const APP: AppInfo = AppInfo {
    id: "viewer",
    name: "Picture Viewer",
};
/// The window.
pub const MAIN: &str = "viewer";
/// How long each picture of a slide show stays, as in Windows XP.
const SLIDE: Duration = Duration::from_secs(5);
/// By then, the window has the size that it is going to have.
const SETTLED: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Window,
    /// Nothing but the picture.
    Full,
    /// The same, and the next one comes by itself.
    Slides,
}

pub struct Viewer {
    places: Places,
    pub(crate) row: Row,
    /// None for an explicit selection, which stays in the order it was opened in.
    folder: Option<PathBuf>,
    preferences: Preferences,
    /// A new folder or profile makes any earlier listing out of date.
    listing: u64,
    pub(crate) is_listing: bool,
    /// The picture that shows, with its file. It stays until the next one is ready.
    held: Option<(PathBuf, Held)>,
    pub(crate) problem: Option<String>,
    pub(crate) sight: Sight,
    /// How pictures were turned, until the viewer closes.
    turned: HashMap<PathBuf, u8>,
    store: Store,
    /// Which way somebody goes, because that picture is read ahead of time.
    forward: bool,
    film: Option<Film>,
    films: u64,
    pub(crate) mode: Mode,
    /// Counts what the slide show has shown. A picture that somebody has passed over doesn't end the time of the next.
    slide: u64,
    /// Counts the reasons to look whether there are enough pixels for the size it has now. Only the last one counts.
    sizes: u64,
    pub(crate) room: Rc<Cell<Size>>,
    seen: Rc<Cell<bool>>,
    has_properties: bool,
    notice: Option<String>,
    /// The print window is open.
    pub(crate) is_printing: bool,
    /// The other apps that open such a file, and the file that they were looked up for.
    pub(crate) others: Vec<Opener>,
    looked_up: Option<PathBuf>,
}

pub enum Msg {
    /// The pictures of a folder, with the request that asked for them.
    Listed(u64, Vec<PathBuf>),
    Read(Read),
    Frame(u64, Option<Frame>),
    FrameOver(u64),
    SlideOver(u64),
    Settled(u64),
    Trashed(PathBuf, Result<(), String>),
    Turned(PathBuf, Result<(), String>),
    Copied(Carried),
    /// This file goes to the print window, turned so often. The window has a name that it knows.
    Prints(PathBuf, u8, String),
    Printed(Result<(), String>),
    /// The other apps for a file.
    Others(PathBuf, Vec<Opener>),
    /// Something outside of the viewer. It says something only if it didn't work.
    Done(Result<(), String>),
}

/// What is there again after a new start.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Saved {
    file: Option<PathBuf>,
}

impl Viewer {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Viewer {
        Viewer::with(Places::from_environment(), start, cx)
    }

    pub fn with(places: Places, start: Start, cx: &mut Cx<Msg>) -> Viewer {
        let saved: Saved = start.saved_as();
        let mut viewer = Viewer {
            others: Vec::new(),
            looked_up: None,
            places,
            row: Row::default(),
            folder: None,
            preferences: Preferences::read(cx.preferences()),
            listing: 0,
            is_listing: false,
            held: None,
            problem: None,
            sight: Sight::default(),
            turned: HashMap::new(),
            store: Store::default(),
            forward: true,
            film: None,
            films: 0,
            mode: Mode::Window,
            slide: 0,
            sizes: 0,
            room: Rc::default(),
            seen: Rc::default(),
            has_properties: false,
            notice: None,
            is_printing: false,
        };
        let files: Vec<PathBuf> = start.args.iter().map(PathBuf::from).collect();
        let files = if files.is_empty() {
            saved.file.into_iter().collect()
        } else {
            files
        };
        viewer.open(files, cx);
        viewer
    }

    /// One file with all others of its folder, several by themselves, or what is in Pictures.
    fn open(&mut self, files: Vec<PathBuf>, cx: &mut Cx<Msg>) {
        let absolute = |file: PathBuf| std::path::absolute(&file).unwrap_or(file);
        let mut files: Vec<PathBuf> = files.into_iter().map(absolute).collect();
        let chosen = files.len() > 1;
        if chosen {
            files.retain(|file| is_picture(file));
        }
        let folder = match files.as_slice() {
            [] => Some(self.places.home.join("Pictures")),
            [folder] if folder.is_dir() => files.pop(),
            [file] => file.parent().map(Path::to_owned),
            _ => None,
        };
        self.row = Row::new(files);
        self.folder = folder.filter(|_| !chosen);
        self.list(cx);
        self.show(cx);
    }

    fn list(&mut self, cx: &mut Cx<Msg>) {
        self.listing += 1;
        self.is_listing = self.folder.is_some();
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let turn = self.listing;
        let order = self
            .preferences
            .order_of(&Home::new(&self.places.home), &folder);
        cx.work(move || Msg::Listed(turn, pictures_in(&folder, &order)));
    }

    /// Shows the picture whose turn it is, as soon as it is there.
    fn show(&mut self, cx: &mut Cx<Msg>) {
        let Some(file) = self.row.now().map(Path::to_owned) else {
            (self.held, self.problem, self.film) = (None, None, None);
            return;
        };
        self.look_for_others(&file, cx);
        if self.store.get(&file).is_some() {
            self.take(&file, cx);
        } else {
            self.read(file, Detail::First, cx);
        }
    }

    fn look_for_others(&mut self, file: &Path, cx: &mut Cx<Msg>) {
        if self.looked_up.as_deref() == Some(file) {
            return;
        }
        // The same kind has the same apps.
        let ending = |file: &Path| file.extension().map(|end| end.to_ascii_lowercase());
        if self.looked_up.as_deref().map(ending) != Some(ending(file)) {
            self.others.clear();
        }
        self.looked_up = Some(file.to_owned());
        let (apps, file) = (self.places.apps.clone(), file.to_owned());
        cx.work(move || {
            let mut can = apps.openers(std::slice::from_ref(&file)).can;
            can.retain(|app| app.id != APP.id);
            Msg::Others(file, can)
        });
    }

    fn read(&mut self, file: PathBuf, detail: Detail, cx: &mut Cx<Msg>) {
        if self.store.begin(&file, detail) {
            cx.work(move || Msg::Read(store::read(file, detail)));
        }
    }

    /// The picture whose turn it is is there.
    fn take(&mut self, file: &Path, cx: &mut Cx<Msg>) {
        let is_other = self.held.as_ref().is_none_or(|(held, _)| held != file);
        // Also when it was saved the way it was turned.
        let is_new = is_other || self.problem.is_some() || self.sight.turns != self.turns(file);
        let Some(read) = self.store.get(file) else {
            return;
        };
        match read.shown.clone() {
            Ok(shown) => {
                let held = Held {
                    own: (shown.width, shown.height),
                    pixels: Pixels::Whole(shown.clone()),
                };
                (self.held, self.problem) = (Some((file.to_owned(), held)), None);
                if is_new {
                    self.sight = Sight::whole(self.turns(file));
                    self.films += 1;
                    self.film = shown.moves.then(|| Film::new(file, self.films, cx));
                    if let Some(film) = &self.film {
                        self.seen = film.seen.clone();
                    }
                }
            }
            Err(problem) => (self.held, self.problem, self.film) = (None, Some(problem), None),
        }
        if is_new && self.mode == Mode::Slides {
            self.slide += 1;
            cx.after(SLIDE, Msg::SlideOver(self.slide));
        }
        self.look_soon(cx);
        // The next one is ready before somebody asks for it.
        if let Some(next) = self.row.beside(self.forward).map(Path::to_owned) {
            self.read(next, Detail::First, cx);
        }
        self.tidy();
    }

    /// Keeps the picture that shows and the ones beside it.
    fn tidy(&mut self) {
        let row = &self.row;
        let wanted = [
            row.now(),
            row.beside(self.forward),
            row.beside(!self.forward),
        ];
        let wanted: Vec<&Path> = wanted.into_iter().flatten().collect();
        self.store.keep(&wanted);
    }

    fn go(&mut self, forward: bool, cx: &mut Cx<Msg>) {
        if self.row.len() > 1 {
            self.forward = forward;
            self.row.go(forward);
            self.show(cx);
        }
    }

    /// Whether the picture of the file whose turn it is shows already.
    fn is_current(&self) -> bool {
        self.held.as_ref().map(|(file, _)| file.as_path()) == self.row.now()
    }

    pub(crate) fn shown(&self) -> Option<Held> {
        let (_, held) = self.held.as_ref()?;
        let frame = self.film.as_ref().and_then(|film| film.frame.clone());
        Some(match frame {
            Some(frame) => Held {
                own: held.own,
                pixels: Pixels::Frame(frame),
            },
            None => held.clone(),
        })
    }

    pub(crate) fn seen(&self) -> Rc<Cell<bool>> {
        self.seen.clone()
    }

    pub(crate) fn turns(&self, file: &Path) -> u8 {
        self.turned.get(file).copied().unwrap_or(0)
    }

    pub(crate) fn name(&self) -> String {
        let name = self.row.now().and_then(Path::file_name);
        name.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    pub(crate) fn percent(&self) -> Option<u32> {
        let (_, held) = self.held.as_ref()?;
        Some((self.sight.by(held.own, self.room.get()) * 100.0).round() as u32)
    }

    /// For tests and screen readers: `3840x2160 30% 2/7`, and how it is turned.
    pub(crate) fn about(&self) -> String {
        let Some((_, held)) = &self.held else {
            return String::new();
        };
        let turned = ["", " turned right", " upside down", " turned left"]
            [usize::from(self.sight.turns % 4)];
        let (place, count) = (self.row.place(), self.row.len());
        let by = self.percent().unwrap_or(0);
        format!(
            "{}x{} {by}% {place}/{count}{turned}",
            held.own.0, held.own.1
        )
    }

    fn turn(&mut self, right: bool) {
        let Some((file, _)) = &self.held else { return };
        let turns = (self.sight.turns + if right { 1 } else { 3 }) % 4;
        match turns {
            0 => self.turned.remove(file),
            _ => self.turned.insert(file.clone(), turns),
        };
        self.sight = Sight::whole(turns);
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Cx<Msg>) {
        self.mode = mode;
        // All of it, whatever was looked at before.
        self.sight = Sight::whole(self.sight.turns);
        self.slide += 1;
        if mode == Mode::Slides {
            cx.after(SLIDE, Msg::SlideOver(self.slide));
        }
    }

    /// On a large display, all of a picture can need more pixels than were read at first.
    fn look_soon(&mut self, cx: &mut Cx<Msg>) {
        self.sizes += 1;
        cx.after(SETTLED, Msg::Settled(self.sizes));
    }

    /// If somebody looks closer than there are pixels in memory, all of them are read.
    fn look_closer(&mut self, cx: &mut Cx<Msg>) {
        let (Some((file, held)), true) = (&self.held, self.is_current()) else {
            return;
        };
        let Pixels::Whole(shown) = &held.pixels else {
            return;
        };
        let needed = f64::from(shown.width) * self.sight.by(held.own, self.room.get());
        if needed > f64::from(shown.levels[0].width) * 1.05 && store::has_more(shown) {
            self.read(file.clone(), Detail::Closer, cx);
        }
    }

    fn command(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let (room, sight) = (self.room.get(), self.sight);
        let own = self.held.as_ref().map(|(_, held)| held.own);
        let file = self.row.now().map(Path::to_owned);
        let id = id.trim_start_matches("viewer.");
        if let (Some(app), Some(file)) = (id.strip_prefix("open-with.app."), &file) {
            let app = self.others.iter().find(|other| other.id == app).cloned();
            if let Some(app) = app {
                let file = file.clone();
                cx.spawn(async move { Msg::Done(outside::open_with(app, file).await) });
            }
            return;
        }
        match (id, own, file) {
            ("previous", ..) => self.go(false, cx),
            ("next", ..) => self.go(true, cx),
            ("best-fit", ..) => self.sight = Sight::whole(sight.turns),
            ("actual-size", Some(own), _) => self.sight = sight.zoomed(own, room, 1.0, (0.0, 0.0)),
            ("zoom-in", Some(own), _) => self.sight = sight.stepped(own, room, true),
            ("zoom-out", Some(own), _) => self.sight = sight.stepped(own, room, false),
            ("turn-left", ..) => self.turn(false),
            ("turn-right", ..) => self.turn(true),
            ("slide-show", ..) if self.row.len() > 1 => self.set_mode(Mode::Slides, cx),
            ("full-screen", ..) => {
                let mode = if self.mode == Mode::Window {
                    Mode::Full
                } else {
                    Mode::Window
                };
                self.set_mode(mode, cx);
            }
            ("copy", _, Some(file)) => cx.work(move || Msg::Copied(outside::copied(&file))),
            ("print", Some(_), Some(file)) if self.is_current() && !self.is_printing => {
                self.is_printing = true;
                if self.mode != Mode::Window {
                    self.set_mode(Mode::Window, cx);
                }
                let turns = self.turns(&file);
                cx.window_handle(MAIN, move |handle| Msg::Prints(file, turns, handle));
            }
            ("delete", _, Some(file)) => {
                let places = self.places.clone();
                cx.work(move || {
                    let gone = outside::to_trash(&places, &file);
                    Msg::Trashed(file, gone)
                });
            }
            ("save-turn", Some(_), Some(file)) => {
                let turns = self.turns(&file);
                if turns != 0 && doma_pictures::can_save_turn(&file) {
                    cx.work(move || {
                        let saved = doma_pictures::save_turn(&file, turns);
                        let saved = saved.map_err(|problem| {
                            tracing::warn!("{}: {problem:?}", file.display());
                            "This picture can't be saved turned. It is as it was.".to_owned()
                        });
                        Msg::Turned(file, saved)
                    });
                }
            }
            ("set-as-wallpaper", Some(_), Some(file)) => {
                cx.spawn(async move { Msg::Done(outside::set_wallpaper(file).await) });
            }
            ("open-folder", _, Some(file)) => {
                cx.spawn(async move { Msg::Done(outside::show_in_folder(file).await) });
            }
            ("properties", Some(_), _) => self.has_properties = true,
            ("properties.close", ..) => self.has_properties = false,
            ("notice.close", ..) => self.notice = None,
            _ => {}
        }
        self.look_closer(cx);
    }

    /// What the canvas says.
    fn looked(&mut self, what: &serde_json::Value, cx: &mut Cx<Msg>) {
        let Some((_, held)) = &self.held else { return };
        let (own, room, sight) = (held.own, self.room.get(), self.sight);
        let pair = |name: &str| {
            let at = |part: usize| what[name][part].as_f64().unwrap_or(0.0);
            (at(0), at(1))
        };
        self.sight = if let Some(more) = what["zoom"].as_f64() {
            sight.zoomed(own, room, sight.by(own, room) * more, pair("at"))
        } else if what["other"] == true {
            match sight.zoom {
                None if sight.by(own, room) < 1.0 => sight.zoomed(own, room, 1.0, pair("at")),
                _ => Sight::whole(sight.turns),
            }
        } else {
            let (x, y) = pair("move");
            sight.moved(own, room, x, y)
        };
        self.look_closer(cx);
    }

    /// Keys that no menu names. `false` if this one does nothing.
    fn key(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) -> bool {
        let command = match (press.key, press.mods.is_command()) {
            (Key::Right | Key::PageDown | Key::Char(' '), false) => "next",
            (Key::Left | Key::PageUp | Key::Backspace, false) => "previous",
            (Key::Home | Key::End, false) => {
                self.forward = press.key == Key::Home;
                self.row.go_to_end(press.key == Key::End);
                self.show(cx);
                return true;
            }
            (Key::Char('+' | '='), _) => "zoom-in",
            (Key::Char('-'), _) => "zoom-out",
            (Key::Char('0'), _) => "best-fit",
            (Key::Char('1'), _) => "actual-size",
            (Key::F(5), false) => "slide-show",
            (Key::F(11), false) => "full-screen",
            (Key::Delete, false) => "delete",
            (Key::Return, true) if press.mods.alt => "properties",
            (Key::Char('l'), true) if press.mods.ctrl => "turn-left",
            (Key::Char('r'), true) if press.mods.ctrl => "turn-right",
            (Key::Char('c'), true) if press.mods.ctrl => "copy",
            (Key::Char('s'), true) if press.mods.ctrl => "save-turn",
            (Key::Char('p'), true) if press.mods.ctrl => "print",
            _ => return false,
        };
        self.command(command, cx);
        true
    }
}

impl App for Viewer {
    type Msg = Msg;
    const PREFERENCES: &'static str = "explorer";

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let choices = Preferences::read(cx.preferences());
        let before = std::mem::replace(&mut self.preferences, choices);
        if let Some(folder) = &self.folder {
            let home = Home::new(&self.places.home);
            if self.preferences.order_of(&home, folder) != before.order_of(&home, folder) {
                self.list(cx);
            }
        }
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let title = match self.row.now() {
            Some(_) => format!("{} - {}", self.name(), APP.name),
            None => APP.name.to_owned(),
        };
        let sizes = &Look::built_in().size.viewer;
        let ([width, height], least) = (sizes.window, sizes.least);
        let mut windows = vec![
            WindowSpec::new(MAIN, title, width, height)
                .min_size(least[0], least[1])
                .full_screen(self.mode != Mode::Window)
                .keeps_awake(self.mode == Mode::Slides),
        ];
        if self.has_properties {
            let title = format!("{} Properties", self.name());
            windows.push(WindowSpec::dialog(
                view::PROPERTIES,
                title,
                MAIN,
                sizes.properties,
            ));
        }
        if self.notice.is_some() {
            windows.push(WindowSpec::dialog(
                view::NOTICE,
                APP.name,
                MAIN,
                sizes.properties,
            ));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            view::PROPERTIES => view::properties(self),
            view::NOTICE => view::notice(self.notice.as_deref().unwrap_or_default()),
            _ => view::main(self, cx),
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        view::menu(self)
    }

    fn more_commands(&self, window: &str) -> Vec<Menu> {
        if window == MAIN {
            view::commands(self)
        } else {
            Vec::new()
        }
    }

    /// The window opens with the picture in it.
    fn not_yet(&self, window: &str) -> bool {
        let is_coming = self.is_listing || !self.row.is_empty();
        window == MAIN && self.held.is_none() && self.problem.is_none() && is_coming
    }

    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Msg>) {
        if !files.is_empty() {
            self.mode = Mode::Window;
            self.has_properties = false;
            self.open(files.into_iter().map(PathBuf::from).collect(), cx);
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.window.as_str(), event.what) {
            (view::PROPERTIES, What::Close | What::Cancel) => self.has_properties = false,
            (view::NOTICE, What::Close | What::Cancel) => self.notice = None,
            (_, What::Activate) => self.command(&event.id, cx),
            (MAIN, What::Custom(what)) => self.looked(&what, cx),
            (MAIN, What::Resized { .. }) => self.look_soon(cx),
            (MAIN, What::Close) => cx.quit(),
            (MAIN, What::Cancel) if self.mode != Mode::Window => self.set_mode(Mode::Window, cx),
            (MAIN, What::Cancel) => cx.quit(),
            (MAIN, What::Key(press)) => {
                self.key(&press, cx);
            }
            (MAIN, What::Active(true)) => {
                if let Some(film) = &mut self.film {
                    film.look(cx);
                }
                // Something may have come or gone meanwhile.
                if self.folder.is_some() && !self.is_listing {
                    self.list(cx);
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Listed(turn, files) => {
                if turn != self.listing {
                    return;
                }
                self.is_listing = false;
                let now = self.row.now().map(Path::to_owned);
                self.row.renew(files);
                if let Some(now) = now.filter(|now| now.exists()) {
                    self.row.go_to(&now);
                }
                self.show(cx);
            }
            Msg::Read(read) => {
                let file = read.file.clone();
                let row = &self.row;
                let wanted = [
                    row.now(),
                    row.beside(self.forward),
                    row.beside(!self.forward),
                ];
                let wanted: Vec<&Path> = wanted.into_iter().flatten().collect();
                self.store.put(read, &wanted);
                if self.row.now() == Some(&file) {
                    self.take(&file, cx);
                }
            }
            Msg::Frame(number, frame) => {
                if let Some(film) = &mut self.film {
                    film.arrived(number, frame, cx);
                }
            }
            Msg::FrameOver(number) => {
                if let Some(film) = &mut self.film {
                    film.is_over(number, cx);
                }
            }
            Msg::SlideOver(slide) => {
                if self.mode == Mode::Slides && slide == self.slide {
                    self.go(true, cx);
                }
            }
            Msg::Settled(size) => {
                if size == self.sizes {
                    self.look_closer(cx);
                }
            }
            Msg::Trashed(file, Ok(())) => {
                self.store.forget(&file);
                self.turned.remove(&file);
                self.row.remove(&file);
                self.show(cx);
            }
            Msg::Turned(file, Ok(())) => {
                self.turned.remove(&file);
                self.store.forget(&file);
                // It shows as before until it was read again.
                self.show(cx);
            }
            Msg::Trashed(_, Err(why)) | Msg::Turned(_, Err(why)) | Msg::Done(Err(why)) => {
                self.notice = Some(why);
            }
            Msg::Copied(carried) => cx.copy_as(carried),
            Msg::Prints(file, turns, handle) => {
                let print = self.places.print.clone();
                cx.work(move || Msg::Printed(print(outside::to_print(&file, turns, handle))));
            }
            Msg::Printed(done) => {
                self.is_printing = false;
                if let Err(why) = done {
                    tracing::warn!("{why}");
                    self.notice = Some("The print window didn't open. Try it again.".into());
                }
            }
            Msg::Others(file, others) => {
                if self.looked_up == Some(file) {
                    self.others = others;
                }
            }
            Msg::Done(Ok(())) => {}
        }
    }

    fn save(&self) -> serde_json::Value {
        let file = self.row.now().map(Path::to_owned);
        serde_json::to_value(Saved { file }).unwrap_or_default()
    }
}
