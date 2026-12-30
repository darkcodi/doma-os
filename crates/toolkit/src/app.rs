//! The model of an app: state, a view of it, and events that change it.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    future::Future,
    ops::Range,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use doma_desktop::{ToCompositor, ToProgram, WindowAction};
use serde_json::Value;

use crate::{
    art::Art,
    collections::Carried,
    control::MeasureCx,
    event::{Event, Shortcut},
    geometry::{Point, Size},
    look::{Look, Picture, Type},
    style::Len,
    text::TextEngine,
    view::{View, parse},
};

/// What is on the clipboard, as far as it is known without asking for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Holds {
    /// Files or folders are among it.
    pub files: bool,
    /// A picture is among it, as [`Cx::paste_as`] gets it from [`PICTURES`].
    pub picture: bool,
    /// A PNG without accompanying text or file names.
    pub png_only: bool,
    /// This app copied it.
    pub own: bool,
}

/// The forms in which a picture is taken from the clipboard, the best first.
pub const PICTURES: &[&str] = &["image/png", "image/bmp", "image/jpeg"];
/// The clipboard borrows private text only while its owner still shows it.
/// Neither the Wayland source nor diagnostic output gets a lasting copy.
#[derive(Clone, Debug)]
pub(crate) struct PrivateText(std::sync::Weak<zeroize::Zeroizing<String>>);

impl PartialEq for PrivateText {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl PrivateText {
    pub fn expired(&self) -> bool {
        self.0.strong_count() == 0
    }

    pub fn read(&self) -> Option<zeroize::Zeroizing<String>> {
        // A slow reader must not keep the source alive for further requests.
        self.0.upgrade().map(|text| (*text).clone())
    }
}

/// An app: its state, and four questions about it.
///
/// Everything happens on one thread. Nothing here may wait for a disk, the network or a service: that goes through
/// [`Cx::work`] or [`Cx::spawn`], and comes back as a message.
pub trait App: Sized + 'static {
    /// What slow work sends back.
    type Msg: Send + 'static;

    /// The app's table in the profile. Leave this empty for apps without settings.
    /// Read [Cx::preferences_as] when making the app, before restoring its session.
    const PREFERENCES: &'static str = "";

    /// Only the choices that belong in the profile, including their defaults.
    /// [Cx::preferences_changed] compares this to the previous choices.
    fn preferences(&self) -> Value {
        Value::Null
    }

    /// The selected profile changed. Read [Cx::preferences_as] again, keeping
    /// open documents and work in progress. This never writes to the profile.
    fn set_preferences(&mut self, _cx: &mut Cx<Self::Msg>) {}

    /// The windows that should be open now. The toolkit opens, renames and closes windows until this is true.
    fn windows(&self) -> Vec<WindowSpec>;

    /// What a window shows. Only reads the state: the same state gives the same view.
    fn view(&self, window: &str, cx: &ViewCx) -> View;

    /// Something happened to a control. Change the state here, and the windows follow.
    fn event(&mut self, event: Event, cx: &mut Cx<Self::Msg>);

    /// Slow work is done, or has something to say.
    fn message(&mut self, message: Self::Msg, cx: &mut Cx<Self::Msg>) {
        let _ = (message, cx);
    }

    /// Somebody has started the app again while it runs, or wants these files or addresses opened in it. Its main window
    /// comes to the front by itself. Only for apps that begin with [`run_once`](crate::run_once).
    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Self::Msg>) {
        let _ = (files, cx);
    }

    /// The compositor said something, after [`Cx::desktop`] asked for it. For parts of the desktop such as the
    /// taskbar and Search.
    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Self::Msg>) {
        let _ = (line, cx);
    }

    /// The clipboard holds something else now. It comes while the app has the keyboard, and when it gets it back.
    fn clipboard(&mut self, holds: Holds, cx: &mut Cx<Self::Msg>) {
        let _ = (holds, cx);
    }

    /// The menu of a control made with [`View::with_menu`]. Asked when it opens, and again when the state changes
    /// while it is open.
    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        let _ = (window, id);
        Vec::new()
    }

    /// Commands that Search should find in this window although its menu bar doesn't have them, such as what only the menu of a
    /// selected file offers. A menu that isn't shown anywhere.
    fn more_commands(&self, window: &str) -> Vec<Menu> {
        let _ = window;
        Vec::new()
    }

    /// Whether a window isn't worth looking at yet, because the most important thing in it comes in a moment. Then it opens
    /// with that and not without. The app has to change its mind by itself, also if that never comes.
    fn not_yet(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// The row of a list that has this name, so that a test can find one that is scrolled out of sight.
    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        let _ = (window, list, name);
        None
    }

    /// Whether the app goes on without any window, as a service such as notifications does. Otherwise it ends.
    fn stays_without_windows(&self) -> bool {
        false
    }

    /// Whether it goes on when the desktop is replaced by a newer one. Its windows open there again, and it keeps everything
    /// else. Other apps end, and the session manager starts them again with what they [saved](App::save). That isn't enough
    /// for an app with other programs in it, such as a terminal.
    fn outlives_desktop(&self) -> bool {
        false
    }

    /// What the app needs to show the same windows after it was stopped and started again, maybe in another version.
    /// Comes back in [`Start::saved`]. Unsaved text belongs here too. Sizes, scroll positions and the keyboard
    /// focus are saved by the toolkit. Keep settings in [App::preferences].
    fn save(&self) -> Value {
        Value::Null
    }
}

/// The names of an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppInfo {
    /// `files`: begins all IDs, names the saved state and is the name `doma screen` uses.
    pub id: &'static str,
    /// `Files`: what people read.
    pub name: &'static str,
}

/// How an app begins.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// What [`App::save`] returned last time. Read it with care: another version may have written it.
    pub saved: Option<Value>,
    /// The words after the program's name.
    pub args: Vec<String>,
}

impl Start {
    /// The saved state as a type, or the default if there is none or it can't be read. Give the type
    /// `#[serde(default)]`, so that a field that is new or gone doesn't lose the others.
    pub fn saved_as<T: serde::de::DeserializeOwned + Default>(&self) -> T {
        self.saved
            .as_ref()
            .and_then(|saved| T::deserialize(saved).ok())
            .unwrap_or_default()
    }
}

/// A window that should be open.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowSpec {
    /// Stays the same as long as it is the same window, such as the path of a folder. Its place and size are
    /// remembered by it.
    pub key: String,
    pub title: String,
    pub kind: Kind,
    /// In logical pixels, without the tab. Only counts when the window opens, and as long as nobody resized it.
    pub size: Extent,
    pub min_size: (f32, f32),
    pub resizable: bool,
    /// Covers its display, without a frame and without the taskbar. For a moment, such as a slide show: always leave a way out.
    pub full_screen: bool,
    /// Its display stays on while it shows, even if nobody touches anything. For a slide show.
    pub keeps_awake: bool,
    /// It is a dialog of a window of another program: the handle that `xdg_foreign` gave that one.
    pub of_another: Option<String>,
    /// The icon in the title and in the taskbar, by its name in the look. Without one, it is the icon of the app.
    pub icon: Option<String>,
    /// It draws its own frame, on every desktop but Doma's. See [`own_frame`](fn@crate::own_frame).
    pub own_frame: bool,
    /// Tells the app which of Ctrl, Alt, Shift and Super are held, as [`What::Held`](crate::What::Held). For what a key opens and
    /// what goes away when it is let go.
    pub tells_held: bool,
}

/// How large a window opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extent {
    Fixed(f32, f32),
    /// This wide, and as high as its content. Follows the content if the window isn't resizable.
    FitHeight(f32),
    /// As large as its content.
    Fit,
}

/// What sort of window it is.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub enum Kind {
    #[default]
    Window,
    /// A question that belongs to another window of the app.
    Dialog { parent: String },
    /// Belongs to a control of another window: a list of suggestions, a small calendar. Goes away with a click
    /// elsewhere, and then tells the app [`What::Close`](crate::What::Close).
    Popup { parent: String, anchor: String },
    /// A part of the desktop without a frame, such as the taskbar or Search.
    Bar(Bar),
    /// Covers every display while the session is locked. There is one window for each display, and the view is asked
    /// for with the key `<key>@<display>`.
    ///
    /// The session is unlocked when [`App::windows`] stops listing it, and never in another way: not by
    /// [`Cx::quit`], not by a signal and not by a crash. A program that can't lock ends with an error. The compositor can also
    /// end the lock by itself, and then the program ends, too.
    Lock,
}

/// Where a part of the desktop sits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bar {
    /// `taskbar`, `search`, `notifications`, `greeter`: how the compositor knows it.
    pub name: String,
    pub layer: Layer,
    /// Top, right, bottom, left. Two opposite sides stretch it, none puts it in the middle.
    pub sides: [bool; 4],
    /// Distance from those sides: top, right, bottom, left. `Len::Part` counts in parts of the display.
    pub margins: [Len; 4],
    /// How much room other windows leave for it.
    pub keeps_free: f32,
    pub keyboard: BarKeyboard,
    /// The name of a display. `None` lets the compositor choose.
    pub display: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layer {
    /// Behind all windows: the wallpaper and the icons on it.
    Background,
    Bottom,
    #[default]
    Top,
    /// Above everything: Search, notifications.
    Overlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarKeyboard {
    /// Never has it.
    #[default]
    None,
    /// Gets it when it opens or is clicked, and loses it with a click elsewhere. The app is then told
    /// [`What::Active(false)`](crate::What::Active).
    OnDemand,
    /// Nobody else gets a key while it is open.
    Exclusive,
}

impl WindowSpec {
    pub fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        width: f32,
        height: f32,
    ) -> WindowSpec {
        WindowSpec {
            key: key.into(),
            title: title.into(),
            kind: Kind::Window,
            size: Extent::Fixed(width, height),
            min_size: (220.0, 120.0),
            resizable: true,
            full_screen: false,
            keeps_awake: false,
            of_another: None,
            icon: None,
            own_frame: false,
            tells_held: false,
        }
    }

    /// Whether it covers its display now. See [`WindowSpec::full_screen`](field@WindowSpec::full_screen).
    pub fn full_screen(mut self, on: bool) -> WindowSpec {
        self.full_screen = on;
        self
    }

    /// Whether its display stays on. See [`WindowSpec::keeps_awake`](field@WindowSpec::keeps_awake).
    pub fn keeps_awake(mut self, on: bool) -> WindowSpec {
        self.keeps_awake = on;
        self
    }

    /// Another icon in the title and in the taskbar than that of the app, such as the one of the folder it shows.
    pub fn icon(self, name: impl Into<String>) -> WindowSpec {
        WindowSpec {
            icon: Some(name.into()),
            ..self
        }
    }

    /// A question that belongs to `parent`, as wide as this and as high as its content. An empty `parent`: it belongs to no
    /// window of this app, such as a question about another program.
    pub fn dialog(
        key: impl Into<String>,
        title: impl Into<String>,
        parent: impl Into<String>,
        width: f32,
    ) -> WindowSpec {
        WindowSpec {
            kind: Kind::Dialog {
                parent: parent.into(),
            },
            size: Extent::FitHeight(width),
            min_size: (0.0, 0.0),
            resizable: false,
            ..WindowSpec::new(key, title, width, 0.0)
        }
    }

    /// Hangs on a control of the window `parent`, below it, and goes away with a click elsewhere. For what a menu can't
    /// show, such as a calendar.
    pub fn popup(
        key: impl Into<String>,
        parent: impl Into<String>,
        anchor: impl Into<String>,
        size: Extent,
    ) -> WindowSpec {
        let key = key.into();
        WindowSpec {
            title: key.clone(),
            kind: Kind::Popup {
                parent: parent.into(),
                anchor: anchor.into(),
            },
            size,
            min_size: (0.0, 0.0),
            resizable: false,
            ..WindowSpec::new(key, "", 0.0, 0.0)
        }
    }

    /// A part of the desktop.
    pub fn bar(key: impl Into<String>, bar: Bar, size: Extent) -> WindowSpec {
        let key = key.into();
        WindowSpec {
            title: key.clone(),
            kind: Kind::Bar(bar),
            size,
            min_size: (0.0, 0.0),
            resizable: false,
            ..WindowSpec::new(key, "", 0.0, 0.0)
        }
    }

    /// Hears [`What::Held`](crate::What::Held).
    pub fn tells_held(mut self) -> WindowSpec {
        self.tells_held = true;
        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> WindowSpec {
        self.min_size = (width, height);
        self
    }

    /// Whether it draws its own frame, for a desktop that isn't Doma's.
    pub fn own_frame(mut self, on: bool) -> WindowSpec {
        self.own_frame = on;
        self
    }

    /// Makes it a dialog of a window of another program, by the handle that `xdg_foreign` gave that one.
    pub fn of_another(mut self, handle: impl Into<String>) -> WindowSpec {
        self.of_another = Some(handle.into());
        self
    }
}

/// One line of a menu.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuItem {
    /// Tells the app what was chosen: `explorer.keep-after-restart`.
    pub id: String,
    pub text: String,
    pub kind: MenuKind,
    /// Shown at the right, and works while the menu is closed if it is in a menu bar.
    pub keys: Option<Shortcut>,
    pub disabled: bool,
    /// Small signs at the right end, by the names of their icons. The place of one that is `None` stays free, so that the
    /// same signs of all lines stand below each other.
    pub signs: Vec<Option<String>>,
    /// The same in words, for those who don't see the signs.
    pub value: Option<String>,
    /// Whether there is a tick before it. `None` if it isn't something that is on or off.
    pub checked: Option<bool>,
    /// The sign for `checked` is a dot: one of several.
    pub dot: bool,
    /// What a double-click does. Its name is bold.
    pub bold: bool,
    /// Large, with an icon of 32, as in the main menu.
    pub big: bool,
    /// The name of an icon from the look.
    pub icon: Option<String>,
    /// Instead of `icon`: the icon of a program that isn't part of Doma.
    pub picture: Option<Arc<Picture>>,
    /// What the toolkit does to the window itself. The app isn't told.
    pub does: Option<WindowAction>,
    pub children: Vec<MenuItem>,
    /// What a right-click on it opens.
    pub more: Vec<MenuItem>,
    pub profile_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuKind {
    #[default]
    Item,
    /// A line between groups.
    Line,
    /// Words that can't be chosen.
    Heading,
    /// The stripe at the left of the main menu. See [`MenuItem::stripe`].
    Stripe,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> MenuItem {
        MenuItem {
            id: id.into(),
            text: text.into(),
            ..MenuItem::default()
        }
    }

    pub fn line() -> MenuItem {
        MenuItem {
            kind: MenuKind::Line,
            ..MenuItem::default()
        }
    }

    pub fn heading(text: impl Into<String>) -> MenuItem {
        MenuItem {
            kind: MenuKind::Heading,
            text: text.into(),
            ..MenuItem::default()
        }
    }

    /// The stripe at the left of the main menu, with these words reading upwards. It comes first in the menu.
    ///
    /// ```
    /// # use doma_toolkit::MenuItem;
    /// let menu = vec![
    ///     MenuItem::stripe("Doma", "1.0"),
    ///     MenuItem::submenu("menu.apps", "Apps", [MenuItem::new("menu.app.firefox", "Firefox").icon("browser")])
    ///         .icon("apps")
    ///         .big(),
    ///     MenuItem::line(),
    ///     MenuItem::new("menu.settings", "Control Panel").icon("settings").big(),
    /// ];
    /// ```
    pub fn stripe(name: impl Into<String>, version: impl Into<String>) -> MenuItem {
        MenuItem {
            kind: MenuKind::Stripe,
            children: vec![MenuItem::new("", version)],
            text: name.into(),
            ..MenuItem::default()
        }
    }

    /// Opens another menu beside it.
    ///
    /// ```
    /// # use doma_toolkit::MenuItem;
    /// MenuItem::submenu("explorer.view.sort", "Sort by", [
    ///     MenuItem::new("explorer.sort.name", "Name").chosen(true),
    ///     MenuItem::new("explorer.sort.size", "Size").chosen(false),
    /// ]);
    /// ```
    pub fn submenu(
        id: impl Into<String>,
        text: impl Into<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> MenuItem {
        MenuItem {
            children: items.into_iter().collect(),
            ..MenuItem::new(id, text)
        }
    }

    /// What can be done with the thing that this line is about, such as an app in the Start menu. A right-click on it opens
    /// these, as does the menu key. The app hears of the one that is chosen as if it were in the menu itself.
    ///
    /// ```
    /// # use doma_toolkit::MenuItem;
    /// MenuItem::new("menu.blender", "Blender").more([
    ///     MenuItem::new("menu.blender.open", "Open").bold(),
    ///     MenuItem::new("menu.blender.away", "Take out of the folder"),
    /// ]);
    /// ```
    pub fn more(mut self, items: impl IntoIterator<Item = MenuItem>) -> MenuItem {
        self.more = items.into_iter().collect();
        self
    }

    /// The keys that do the same, written `Alt+O`.
    #[track_caller]
    pub fn keys(mut self, keys: &str) -> MenuItem {
        self.keys = parse(keys);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> MenuItem {
        self.disabled = disabled;
        self
    }

    pub fn enabled(self, enabled: bool) -> MenuItem {
        self.disabled(!enabled)
    }

    /// Small signs at the right end, and what they say in words. Give all lines of a group as many, with `None` for one that
    /// a line doesn't have.
    ///
    /// ```
    /// # use doma_toolkit::MenuItem;
    /// MenuItem::new("tray.wifi.network.atelier", "Atelier").signs([Some("secured"), Some("tray-wifi-3")], "Strong, secured");
    /// MenuItem::new("tray.wifi.network.cafe", "Cafe").signs([None, Some("tray-wifi-1")], "Weak, open");
    /// ```
    pub fn signs<const N: usize>(
        mut self,
        signs: [Option<&str>; N],
        words: impl Into<String>,
    ) -> MenuItem {
        self.signs = signs.iter().map(|sign| sign.map(str::to_owned)).collect();
        self.value = Some(words.into());
        self
    }

    /// Something that is on or off, with a tick while it is on.
    pub fn checked(mut self, checked: bool) -> MenuItem {
        self.checked = Some(checked);
        self
    }

    /// One of several, with a dot before the one that is chosen, such as the views of Explorer.
    pub fn chosen(mut self, chosen: bool) -> MenuItem {
        self.checked = Some(chosen);
        self.dot = true;
        self
    }

    /// What a double-click does. Its name is bold, and it comes first in the menu of a right click.
    pub fn bold(mut self) -> MenuItem {
        self.bold = true;
        self
    }

    /// Large, with its icon in 32 pixels, as in the main menu.
    pub fn big(mut self) -> MenuItem {
        self.big = true;
        self
    }

    pub fn icon(mut self, name: impl Into<String>) -> MenuItem {
        self.icon = Some(name.into());
        self
    }

    /// A picture as the icon, such as the one of a program that isn't part of Doma. It is made to fit.
    pub fn picture(mut self, picture: Arc<Picture>) -> MenuItem {
        self.picture = Some(picture);
        self
    }

    /// Choosing it does this to the window, and the app isn't told.
    pub fn does(mut self, action: WindowAction) -> MenuItem {
        self.does = Some(action);
        self
    }

    pub(crate) fn has_icon(&self) -> bool {
        self.icon.is_some() || self.picture.is_some()
    }

    pub fn profile_key(mut self, key: impl Into<String>) -> MenuItem {
        self.profile_key = Some(key.into());
        self
    }

    pub(crate) fn can_be_chosen(&self) -> bool {
        self.kind == MenuKind::Item && !self.disabled
    }
}

/// A menu with a title, for a menu bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Menu {
    pub id: String,
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        items: impl IntoIterator<Item = MenuItem>,
    ) -> Menu {
        Menu {
            id: id.into(),
            title: title.into(),
            items: items.into_iter().collect(),
        }
    }

    /// The menu "Help", the last one in a menu bar. Its item is `<app>.about`, and the app opens System Properties for it.
    ///
    /// ```
    /// # use doma_toolkit::{Menu, MenuItem, menu_bar};
    /// menu_bar([
    ///     Menu::new("notes.menu.file", "File", [MenuItem::new("notes.close", "Close").keys("Alt+W")]),
    ///     Menu::help("notes"),
    /// ]);
    /// ```
    pub fn help(app: &str) -> Menu {
        let about = MenuItem::new(format!("{app}.about"), "About Doma");
        Menu::new(format!("{app}.menu.help"), "Help", [about])
    }
}

/// What a view may depend on besides the app's state.
pub struct ViewCx<'a> {
    pub(crate) look: &'a Look,
    pub(crate) scale: f32,
    pub(crate) size: (f32, f32),
    pub(crate) active: bool,
    pub(crate) keyboard: Keyboard,
    pub(crate) display: (f32, f32),
    pub(crate) now: jiff::ZonedDateTime,
    /// For each scroll view: how far it is scrolled, how much of its content shows, and how much would without its bars, in
    /// physical pixels.
    pub(crate) scrolled: HashMap<String, (Point, Size, Size)>,
    /// What the view was told, so that it is asked again when that isn't enough any more.
    pub(crate) told: RefCell<Vec<Told>>,
    /// The window, and a number that is higher for each view.
    pub(crate) made: (crate::host::WinId, u64),
    pub(crate) trial: bool,
    pub(crate) tools: RefCell<(&'a mut TextEngine, &'a mut Art)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    /// From top to bottom, or from left to right.
    Part {
        id: String,
        part: Range<i32>,
        across: bool,
    },
    Room {
        id: String,
        room: Size,
    },
    Width {
        id: String,
        width: i32,
    },
    Size,
    Active,
    Keyboard,
}

/// What the keyboard is set to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Keyboard {
    pub caps_lock: bool,
    pub layout: u32,
    /// Such as "English (US)".
    pub layouts: Arc<[String]>,
}

impl ViewCx<'_> {
    /// Sizes, colors and text styles of the design.
    pub fn look(&self) -> &Look {
        self.look
    }

    /// Lays words out, for a view that depends on how large they are.
    pub(crate) fn measure<R>(&self, work: impl FnOnce(&mut MeasureCx) -> R) -> R {
        let (texts, art) = &mut *self.tools.borrow_mut();
        work(&mut MeasureCx {
            look: self.look,
            texts,
            art,
            scale: self.scale,
            text_style: Type::default(),
        })
    }

    /// The size of the window in logical pixels. A view that asks is made again when the size changes.
    pub fn window_size(&self) -> (f32, f32) {
        self.told.borrow_mut().push(Told::Size);
        self.size
    }

    /// Whether nobody will see this view, because it is only made to look for mistakes in the layout, at another scale or
    /// size. Show what is there, and don't ask for anything else, such as a picture in that size. A control that says something
    /// while it is drawn has to be silent, too.
    pub fn is_trial(&self) -> bool {
        self.trial
    }

    /// Whether the window has the keyboard.
    pub fn is_active(&self) -> bool {
        self.told.borrow_mut().push(Told::Active);
        self.active
    }

    /// Whether Caps Lock is on. A view that asks is made again when that changes.
    pub fn caps_lock(&self) -> bool {
        self.told.borrow_mut().push(Told::Keyboard);
        self.keyboard.caps_lock
    }

    /// Which of the keyboard layouts that are set is in use, counted from 0.
    pub fn keyboard_layout(&self) -> u32 {
        self.told.borrow_mut().push(Told::Keyboard);
        self.keyboard.layout
    }

    /// The names of the keyboard layouts that are set, such as "English (US)", in the order [`ViewCx::keyboard_layout`]
    /// counts them.
    pub fn keyboard_layouts(&self) -> &[String] {
        self.told.borrow_mut().push(Told::Keyboard);
        &self.keyboard.layouts
    }

    /// The size of the display the window is on, in logical pixels.
    pub fn display_size(&self) -> (f32, f32) {
        self.told.borrow_mut().push(Told::Size);
        self.display
    }

    /// The time. Tests hold it still. A view isn't made again because time passes: ask [`Cx::after`] for that.
    pub fn now(&self) -> &jiff::ZonedDateTime {
        &self.now
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Whole physical pixels for a logical length.
    pub fn px(&self, logical: f32) -> i32 {
        crate::control::px(logical, self.scale)
    }

    /// Where a scroll view is and how large the part of its content is that shows, in physical pixels. `None` before it was
    /// shown for the first time.
    pub fn scroll_place(&self, scroll_id: &str) -> Option<(Point, Size)> {
        let (at, port, _) = self.scrolled.get(scroll_id)?;
        Some((*at, *port))
    }

    /// Says which part of its content this view knows of, for one that is [put](crate::Scroll::to) somewhere. The view is
    /// made again when more than that shows.
    pub fn knows_part(&self, scroll_id: &str, part: Range<i32>) {
        self.told.borrow_mut().push(Told::Part {
            id: scroll_id.to_string(),
            part,
            across: false,
        });
    }

    /// The part of a scroll view's content that shows, with a little more on both sides, in physical pixels. The
    /// view is made again when more than that shows. Lists use it to make only the rows that are needed.
    pub fn visible(&self, scroll_id: &str) -> Range<i32> {
        let (at, height) = self
            .scrolled
            .get(scroll_id)
            .map_or((0, self.px(self.size.1)), |(at, port, _)| {
                (at.y, port.height)
            });
        self.told_part(scroll_id, at, height, false)
    }

    /// The same from left to right, for what scrolls in that direction.
    pub fn visible_across(&self, scroll_id: &str) -> Range<i32> {
        let (at, width) = self
            .scrolled
            .get(scroll_id)
            .map_or((0, self.px(self.size.0)), |(at, port, _)| {
                (at.x, port.width)
            });
        self.told_part(scroll_id, at, width, true)
    }

    fn told_part(&self, scroll_id: &str, at: i32, long: i32, across: bool) -> Range<i32> {
        let more = self.px(120.0);
        let part = (at - more).max(0)..at + long + more;
        self.told.borrow_mut().push(Told::Part {
            id: scroll_id.to_string(),
            part: part.clone(),
            across,
        });
        part
    }

    /// The room of a scroll view, with that of its bars. The view is made again when that is different.
    pub fn room(&self, scroll_id: &str) -> Size {
        let window = || Size::new(self.px(self.size.0), self.px(self.size.1));
        let room = self
            .scrolled
            .get(scroll_id)
            .map_or_else(window, |(_, _, room)| *room);
        self.told.borrow_mut().push(Told::Room {
            id: scroll_id.to_string(),
            room,
        });
        room
    }

    /// How wide the content of a scroll view shows, in physical pixels. The view is made again when that is different.
    pub fn visible_width(&self, scroll_id: &str) -> i32 {
        let width = self.scrolled.get(scroll_id).map_or_else(
            || self.px(self.size.0) - self.px(self.look.size.scroll.width),
            |(_, port, _)| port.width,
        );
        self.told.borrow_mut().push(Told::Width {
            id: scroll_id.to_string(),
            width,
        });
        width
    }
}

/// Wakes the interface from another thread.
pub(crate) type Waker = Arc<dyn Fn() + Send + Sync>;

/// Messages on their way to the app, and how much work is still running.
pub(crate) struct Mailbox<M> {
    pub messages: Mutex<VecDeque<M>>,
    pub running: AtomicUsize,
    pub wake: OnceLock<Waker>,
}

impl<M> Mailbox<M> {
    pub fn new() -> Arc<Mailbox<M>> {
        Arc::new(Mailbox {
            messages: Mutex::new(VecDeque::new()),
            running: AtomicUsize::new(0),
            wake: OnceLock::new(),
        })
    }

    fn send(&self, message: M) {
        self.put(message);
        self.wake();
    }

    fn wake(&self) {
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }

    pub fn take(&self) -> Option<M> {
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }

    /// Without waking anybody: the interface does this itself.
    pub fn put(&self, message: M) {
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(message);
    }

    pub fn len(&self) -> usize {
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// Counts work as running until it is dropped, also when the work panics.
pub(crate) struct Running<M>(Arc<Mailbox<M>>);

impl<M> Running<M> {
    fn new(mailbox: &Arc<Mailbox<M>>) -> Running<M> {
        mailbox.running.fetch_add(1, Ordering::SeqCst);
        Running(mailbox.clone())
    }
}

impl<M> Drop for Running<M> {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
        self.0.wake();
    }
}

/// Sends messages to the app from anywhere. Cheap to clone.
pub struct Sender<M>(Arc<Mailbox<M>>);

impl<M> Clone for Sender<M> {
    fn clone(&self) -> Sender<M> {
        Sender(self.0.clone())
    }
}

impl<M> Sender<M> {
    /// Never waits. If the app is gone, the message is lost.
    pub fn send(&self, message: M) {
        self.0.send(message);
    }
}

/// What an app asks the toolkit for while it handles an event or a message.
pub(crate) enum Wish<M> {
    After {
        time: Duration,
        message: M,
    },
    Copy(Carried),
    CopyPrivate(PrivateText),
    OfferMarked(String),
    Ring(String),
    MoveWindow(String),
    Sound(&'static str),
    PasteFiles {
        window: String,
    },
    Paste {
        window: String,
        id: String,
    },
    PasteAs {
        window: String,
        id: String,
        forms: &'static [&'static str],
        target: String,
        limit: u64,
    },
    ScrollBy {
        window: String,
        id: String,
        by: Point,
    },
    Handle {
        window: String,
        make: Box<dyn FnOnce(String) -> M>,
    },
    Focus {
        window: String,
        id: String,
    },
    Reveal {
        window: String,
        list: String,
        row: usize,
    },
    OpenMenu {
        window: String,
        id: String,
    },
    CloseMenus,
    Carry(Carried),
    Token(Box<dyn FnOnce(String) -> M>),
    Window {
        window: String,
        action: WindowAction,
    },
    Desktop(Box<ToCompositor>),
    Quit,
}

/// What an app can do besides changing its own state.
pub struct Cx<'a, M> {
    pub(crate) mailbox: &'a Arc<Mailbox<M>>,
    pub(crate) wishes: Vec<Wish<M>>,
    pub(crate) now: jiff::ZonedDateTime,
    pub(crate) preferences: &'a Value,
    pub(crate) changed_preferences: bool,
}

impl<M: Send + 'static> Cx<'_, M> {
    /// The app's part of the selected profile, while making the app or handling
    /// [App::set_preferences]. Absent fields keep the app's defaults.
    pub fn preferences(&self) -> &Value {
        self.preferences
    }

    /// Read choices with a type that has `#[serde(default)]`.
    pub fn preferences_as<T: serde::de::DeserializeOwned + Default>(&self) -> T {
        T::deserialize(self.preferences).unwrap_or_default()
    }

    /// The owner changed a setting. After this callback, the toolkit sends
    /// the differences to the profile service in the order they were made.
    pub fn preferences_changed(&mut self) {
        self.changed_preferences = true;
    }

    /// Runs slow work on a thread of its own. What it returns comes to [`App::message`].
    pub fn work(&mut self, work: impl FnOnce() -> M + Send + 'static) {
        self.work_with(|sender| sender.send(work()));
    }

    /// Runs slow work that has more than one thing to say, such as its progress.
    pub fn work_with(&mut self, work: impl FnOnce(&Sender<M>) + Send + 'static) {
        let running = Running::new(self.mailbox);
        let sender = self.sender();
        let started = std::thread::Builder::new()
            .name("work".into())
            .spawn(move || {
                let _running = running;
                work(&sender);
            });
        if let Err(error) = started {
            tracing::error!("There is no thread left for slow work: {error}");
        }
    }

    /// Waits for something, such as an answer over D-Bus, without a thread for each. What it returns comes to
    /// [`App::message`].
    pub fn spawn(&mut self, future: impl Future<Output = M> + Send + 'static) {
        let sender = self.sender();
        let running = Running::new(self.mailbox);
        runtime().spawn(async move {
            let _running = running;
            sender.send(future.await);
        });
    }

    /// Listens to something that has no end, such as the signals of a service. It doesn't count as work that a test
    /// waits for.
    pub fn listen<F>(&mut self, listen: impl FnOnce(Sender<M>) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        runtime().spawn(listen(self.sender()));
    }

    /// Makes something that counts as running work for as long as it is kept.
    pub(crate) fn work_counter(&self) -> impl Fn() -> Running<M> + Send + Sync + 'static {
        let mailbox = self.mailbox.clone();
        move || Running::new(&mailbox)
    }

    /// For threads and callbacks of your own.
    pub fn sender(&self) -> Sender<M> {
        Sender(self.mailbox.clone())
    }

    /// Sends a message once, after this time. Something that repeats asks again each time, and only while it shows.
    pub fn after(&mut self, time: Duration, message: M) {
        self.wishes.push(Wish::After { time, message });
    }

    /// The time. Tests hold it still.
    pub fn now(&self) -> &jiff::ZonedDateTime {
        &self.now
    }

    /// Puts text on the clipboard.
    pub fn copy(&mut self, text: impl Into<String>) {
        self.wishes.push(Wish::Copy(Carried::text(text.into())));
    }

    /// Offers private text only while the app holds it. Subscribe to Topic::Lock to withdraw it on lock.
    pub fn copy_private(&mut self, text: &Arc<zeroize::Zeroizing<String>>) {
        self.wishes
            .push(Wish::CopyPrivate(PrivateText(Arc::downgrade(text))));
    }

    /// Puts files or something else on the clipboard, such as [`Carried::taken`].
    pub fn copy_as(&mut self, carried: Carried) {
        self.wishes.push(Wish::Copy(carried));
    }

    /// Something in this window wants to be seen. The taskbar marks it unless somebody is using it, and nothing makes a sound.
    pub fn ring(&mut self, window: impl Into<String>) {
        self.wishes.push(Wish::Ring(window.into()));
    }

    /// Lets the person move this window with the pointer, whose button was just pressed. For a window with a frame of its own.
    pub fn move_window(&mut self, window: impl Into<String>) {
        self.wishes.push(Wish::MoveWindow(window.into()));
    }

    /// Something has happened that has a sound, such as `trash`: the name of a `doma_profile::SoundEvent`. The session decides
    /// whether anybody hears it. Messages say so by themselves, see [`dialog`](crate::dialog).
    pub fn sound(&mut self, event: &'static str) {
        self.wishes.push(Wish::Sound(event));
    }

    /// Offers what was just selected to the middle button, here and in other programs. The clipboard stays as it is.
    pub fn offer_marked(&mut self, text: impl Into<String>) {
        self.wishes.push(Wish::OfferMarked(text.into()));
    }

    /// Asks for the files on the clipboard. They come as [`What::PasteFiles`](crate::What::PasteFiles) from this window.
    pub fn paste_files(&mut self, window: impl Into<String>) {
        self.wishes.push(Wish::PasteFiles {
            window: window.into(),
        });
    }

    /// Asks for the text on the clipboard. It comes as [`What::Paste`](crate::What::Paste) from this control.
    pub fn paste(&mut self, window: impl Into<String>, id: impl Into<String>) {
        self.wishes.push(Wish::Paste {
            window: window.into(),
            id: id.into(),
        });
    }

    /// Asks for the clipboard in the first of these forms that is there, such as [`PICTURES`]. It comes as
    /// [`What::PasteAs`](crate::What::PasteAs) from this control, and nothing comes if there is none of them.
    pub fn paste_as(
        &mut self,
        window: impl Into<String>,
        id: impl Into<String>,
        forms: &'static [&'static str],
    ) {
        self.paste_as_for(window, id, forms, "", u64::MAX);
    }

    /// Like [`Self::paste_as`], with a byte limit and an [`Event::target`](crate::Event::target)
    /// identifying the original destination, even if another tab is now in front.
    pub fn paste_as_for(
        &mut self,
        window: impl Into<String>,
        id: impl Into<String>,
        forms: &'static [&'static str],
        target: impl Into<String>,
        limit: u64,
    ) {
        self.wishes.push(Wish::PasteAs {
            window: window.into(),
            id: id.into(),
            forms,
            target: target.into(),
            limit,
        });
    }

    /// Scrolls a scroll view by so many physical pixels from where it is now, once what this very change makes of its content is
    /// laid out. For content that becomes larger or smaller below the pointer. It goes no further than the content does.
    pub fn scroll_by(&mut self, window: impl Into<String>, id: impl Into<String>, by: Point) {
        self.wishes.push(Wish::ScrollBy {
            window: window.into(),
            id: id.into(),
            by,
        });
    }

    /// Asks for a name of a window that other programs know, so that one of them can show a dialog of it: see
    /// [`WindowSpec::of_another`]. It is empty if the compositor doesn't give one.
    pub fn window_handle(
        &mut self,
        window: impl Into<String>,
        make: impl FnOnce(String) -> M + 'static,
    ) {
        self.wishes.push(Wish::Handle {
            window: window.into(),
            make: Box::new(make),
        });
    }

    /// Gives the keyboard to a control. It may appear with this very change.
    pub fn focus(&mut self, window: impl Into<String>, id: impl Into<String>) {
        self.wishes.push(Wish::Focus {
            window: window.into(),
            id: id.into(),
        });
    }

    /// Scrolls a list until this row shows.
    pub fn reveal(&mut self, window: impl Into<String>, list: impl Into<String>, row: usize) {
        self.wishes.push(Wish::Reveal {
            window: window.into(),
            list: list.into(),
            row,
        });
    }

    /// Opens the menu of a control, as a right click would.
    pub fn open_menu(&mut self, window: impl Into<String>, id: impl Into<String>) {
        self.wishes.push(Wish::OpenMenu {
            window: window.into(),
            id: id.into(),
        });
    }

    pub fn close_menus(&mut self) {
        self.wishes.push(Wish::CloseMenus);
    }

    /// Hangs this on the pointer, until the button is let go. The answer to [`What::PickUp`](crate::What::PickUp).
    pub fn carry(&mut self, what: Carried) {
        self.wishes.push(Wish::Carry(what));
    }

    /// Asks for a token that lets another program come to the front, because of what the person just did. Pass it on
    /// with the request to open something. It is empty if the compositor doesn't give one.
    pub fn activation_token(&mut self, make: impl FnOnce(String) -> M + 'static) {
        self.wishes.push(Wish::Token(Box::new(make)));
    }

    /// Brings a window of this app to the front, also if it is minimized, and gives it the keyboard.
    pub fn raise(&mut self, window: impl Into<String>) {
        self.act_on(window, WindowAction::Activate);
    }

    /// Makes a window as large as useful, or as it was before.
    pub fn zoom(&mut self, window: impl Into<String>) {
        self.act_on(window, WindowAction::Maximize);
    }

    /// Only the taskbar shows the window then.
    pub fn hide(&mut self, window: impl Into<String>) {
        self.act_on(window, WindowAction::Minimize);
    }

    fn act_on(&mut self, window: impl Into<String>, action: WindowAction) {
        self.wishes.push(Wish::Window {
            window: window.into(),
            action,
        });
    }

    /// Says something to the compositor. Answers and news come to [`App::desktop`]. For parts of the desktop.
    pub fn desktop(&mut self, line: ToCompositor) {
        self.wishes.push(Wish::Desktop(Box::new(line)));
    }

    /// Ends the app once everything is saved. An app also ends when it lists no window any more.
    pub fn quit(&mut self) {
        self.wishes.push(Wish::Quit);
    }
}

/// One background thread for everything that waits, started by the first who needs it. It sleeps while nothing
/// happens.
pub(crate) fn runtime() -> &'static tokio::runtime::Handle {
    static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("the system has no room for one more event loop");
        let handle = runtime.handle().clone();
        std::thread::Builder::new()
            .name("waiting".into())
            .spawn(move || runtime.block_on(std::future::pending::<()>()))
            .expect("the system has no room for one more thread");
        handle
    })
}

/// Enters the background runtime, for libraries that need one while they are set up.
pub fn enter_runtime() -> tokio::runtime::EnterGuard<'static> {
    runtime().enter()
}
