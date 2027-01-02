//! Draws [`Explorer`] with Doma's toolkit, and carries what happens on screen to it.

mod desk;
mod dialogs;
mod disks;
mod field;
mod folder;
mod lists;
mod places;
mod properties;
mod wallpaper;
mod window;

use crate::disk::watch::Changes;
use crate::home::Home;
use crate::model::{
    Ask, DESK, Explorer, Folder, News, Node, Place, Preferences, Reading, Saved, Show, Thing,
    Window,
};
use crate::outside::apps::Apps;
use crate::outside::bus::{self, Call, Services};
use crate::outside::{Hands, Work};
use doma_desktop::{ToCompositor, ToProgram, Topic};
use doma_platform::awake;
use doma_protected_windows::picker::Done;
use doma_taskbar::open_with;
use doma_taskbar::pictures::{self, Pictures};
use doma_toolkit::*;
use field::{Said, own_form};
use folder::{LIST, NAME};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wallpaper::{Walls, Wanted};
use window::{ADDRESS, SEARCH, SPLIT, TREE, menu_item};

pub const APP: AppInfo = AppInfo {
    id: "explorer",
    name: "Doma Explorer",
};

/// The names of the columns, all together.
const NAMES: &str = "explorer.list.columns";

/// How long typed letters belong to the same name.
const TYPING: Duration = Duration::from_millis(900);

/// What comes back from the world.
pub enum Msg {
    News(News),
    /// Something that was asked for has ended. What there was to say has been said, but for this.
    Ended(Option<News>),
    Calls(Call),
    /// A wallpaper is ready for this window.
    #[doc(hidden)]
    Painted(String, Wanted, Option<Arc<Picture>>),
    /// The desktop opens now, with or without its wallpaper.
    LateEnough,
    /// Nobody has typed for a moment.
    Typed(u64),
    /// A small picture of a file is ready.
    Small,
    /// Icons of apps have been read.
    #[doc(hidden)]
    Icons(Vec<(PathBuf, Option<Picture>)>),
}

/// The world as this app sees it. A test has another one.
pub trait World: 'static {
    /// Something to do on a thread of its own, or the ask back if it isn't about the disk.
    fn work(&self, ask: Ask) -> Result<Work, Ask>;
    /// Asks another program, beside the interface.
    fn send(&mut self, ask: Ask, window: Option<&str>, cx: &mut Cx<Msg>);
    fn keep_windows(&mut self, _windows: &[Window]) {}
    /// Hears what happens in the world, from the start.
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// Drives are mounted here.
    fn drives(&self, places: Vec<PathBuf>);
    /// The folder of the profile.
    fn profile(&self) -> PathBuf;
}

/// The disk and the other programs of this computer.
pub struct RealWorld {
    home: Home,
    data: PathBuf,
    apps: Apps,
    hands: Option<Hands>,
    services: Arc<Services>,
    writes: ProfileWrites,
    /// Each window that actually writes gets its own bus name. Dropping it
    /// tells the profile service which window closed, even while a move runs.
    writers: HashMap<String, Arc<Services>>,
}

/// Reserve a turn before spawning. A fast Undo must never overtake the Trash rule removal.
#[derive(Default)]
struct ProfileWrites(std::cell::Cell<Option<tokio::sync::oneshot::Receiver<()>>>);

impl ProfileWrites {
    fn next(
        &self,
    ) -> (
        Option<tokio::sync::oneshot::Receiver<()>>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (done, wait) = tokio::sync::oneshot::channel();
        (self.0.replace(Some(wait)), done)
    }
}

#[test]
fn undo_waits_for_the_previous_profile_write() {
    let writes = ProfileWrites::default();
    let (first, trash) = writes.next();
    assert!(first.is_none());
    let (wait, _undo) = writes.next();
    let mut wait = wait.unwrap();
    assert_eq!(
        wait.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    );
    trash.send(()).unwrap();
    assert_eq!(wait.try_recv(), Ok(()));
}

impl RealWorld {
    pub fn new(home: Home) -> Self {
        let apps = Apps::from_environment(home.path());
        let own = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        RealWorld {
            data: own.unwrap_or_else(|| home.path().join(".local/share")),
            hands: None,
            writes: ProfileWrites::default(),
            writers: HashMap::new(),
            services: Arc::new(Services::new(home.clone(), apps.clone())),
            apps,
            home,
        }
    }
}

impl World for RealWorld {
    fn work(&self, ask: Ask) -> Result<Work, Ask> {
        match &self.hands {
            Some(hands) => hands.work(ask),
            None => Err(ask),
        }
    }

    fn keep_windows(&mut self, windows: &[Window]) {
        self.writers
            .retain(|key, _| windows.iter().any(|w| w.key == *key));
    }

    fn send(&mut self, ask: Ask, window: Option<&str>, cx: &mut Cx<Msg>) {
        let services = match (window, &ask) {
            (Some(key), Ask::Apply { .. } | Ask::Keep(_) | Ask::StopKeeping(_)) => self
                .writers
                .entry(key.into())
                .or_insert_with(|| Arc::new(Services::new(self.home.clone(), self.apps.clone())))
                .clone(),
            _ => self.services.clone(),
        };
        if ask == Ask::Setup {
            let sender = cx.sender();
            let late = move |news| sender.send(Msg::News(news));
            cx.spawn(async move { Msg::Ended(Some(services.setup(late).await)) });
            return;
        }
        if let Ask::Send {
            work,
            device,
            files,
        } = ask
        {
            let sender = cx.sender();
            let tell = move |news| sender.send(Msg::News(news));
            let sending = services.send(work, device, files, tell);
            cx.spawn(async move { Msg::Ended(Some(sending.await)) });
            return;
        }
        if matches!(ask, Ask::Apply { .. }) {
            let (previous, done) = self.writes.next();
            cx.spawn(async move {
                if let Some(previous) = previous {
                    let _ = previous.await;
                }
                let answer = services.answer(ask).await;
                let _ = done.send(());
                Msg::Ended(answer)
            });
            return;
        }
        cx.spawn(async move { Msg::Ended(services.answer(ask).await) });
    }

    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let sender = cx.sender();
        let changed = move |changes: Changes| sender.send(Msg::News(News::Changed(changes)));
        self.hands = Some(Hands::new(
            self.home.clone(),
            &self.data,
            self.apps.clone(),
            changed,
        ));
        if let Some(hands) = &self.hands {
            let going_on = hands.going_on();
            let why = "Files are being copied, moved or erased.";
            cx.listen(move |_| awake::while_going_on(going_on, "Explorer", why));
        }
        let services = self.services.clone();
        cx.listen(move |sender| async move {
            services
                .listen(move |news| sender.send(Msg::News(news)))
                .await;
        });
        cx.listen(move |sender| async move {
            bus::serve(move |call| sender.send(Msg::Calls(call))).await;
        });
    }

    fn drives(&self, places: Vec<PathBuf>) {
        if let Some(hands) = &self.hands {
            hands.set_drives(places);
        }
    }

    fn profile(&self) -> PathBuf {
        let named = std::env::var_os("DOMA_PROFILE").map(PathBuf::from);
        let root = named
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| self.home.path().join(".config/doma"));
        let local = std::env::var_os("DOMA_STATE")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.home.path().join(".local/state/doma"))
            .join("local.toml");
        doma_profile::local_profile(&root, &local)
            .unwrap_or_else(|_| PathBuf::from("/dev/null/doma"))
    }
}

impl Drop for RealWorld {
    /// The session ends, or a new version of Doma takes over. A copy that is cut off leaves nothing behind.
    fn drop(&mut self) {
        if let Some(hands) = &self.hands {
            hands.end();
        }
    }
}

/// The app: the model, and what only matters on screen.
pub struct ExplorerApp<W: World> {
    files: Explorer,
    world: W,
    /// Where the keyboard is in each folder, and where a range began: by name, because rows move.
    leads: HashMap<String, Lead>,
    typed: String,
    typing: u64,
    /// Answers that are still missing. Explorer doesn't end before.
    missing: usize,
    boot: String,
    session: Option<String>,
    walls: Walls,
    small: Thumbnails,
    /// The icons of apps that aren't part of Doma.
    pictures: Pictures,
    /// How wide the tree is, if somebody has pulled it.
    split: Option<f32>,
    /// How each window was when somebody looked last.
    were: HashMap<String, Was>,
    /// Windows that went somewhere, until what is there has been read.
    fresh: HashSet<String>,
    /// The window follows the tree, which keeps the keyboard.
    by_tree: bool,
    /// How often the look in the profile has changed.
    looks: u64,
    /// The names of all displays that are on. The icons are on the first one.
    displays: Vec<String>,
    /// The desktop has waited for its wallpaper.
    is_late: bool,
}

/// The argument that makes Explorer show the desktop.
pub const DESKTOP: &str = "--desktop";
/// How long the desktop waits for its wallpaper when it starts. Making one takes a fraction of a second.
const WALLPAPER_WITHIN: Duration = Duration::from_secs(3);

/// What makes a list begin at its top again, or gives the keyboard to something else.
struct Was {
    place: Place,
    /// A name is being typed.
    naming: Option<PathBuf>,
    /// How a folder shows, and what is looked for in it.
    shape: Option<(crate::model::View, Option<String>)>,
}

#[derive(Debug, Clone, Default)]
struct Lead {
    lead: Option<OsString>,
    anchor: Option<OsString>,
    /// What was selected then.
    chosen: HashSet<OsString>,
}

impl<W: World> ExplorerApp<W> {
    pub fn new(home: Home, mut world: W, start: Start, cx: &mut Cx<Msg>) -> Self {
        world.listen(cx);
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let boot = boot.trim().to_owned();
        let session = std::env::var("XDG_SESSION_ID").ok();
        let saved = start
            .saved_as::<Saved>()
            .in_session(&boot, session.as_deref());
        let again = !saved.open.is_empty() && start.args.is_empty();
        let walls = Walls::new(world.profile(), cx.sender());
        let mut app = ExplorerApp {
            files: Explorer::with_preferences(home, saved, Preferences::read(cx.preferences())),
            world,
            leads: HashMap::new(),
            typed: String::new(),
            typing: 0,
            missing: 0,
            boot,
            session,
            walls,
            small: Thumbnails::new(cx, || Msg::Small),
            pictures: Pictures::default(),
            split: None,
            were: HashMap::new(),
            fresh: HashSet::new(),
            by_tree: false,
            looks: 0,
            displays: Vec::new(),
            is_late: false,
        };
        if start.args.is_empty() && !again {
            app.files.open_named("~");
        }
        for name in &start.args {
            if name == DESKTOP {
                app.files.show_desk();
                cx.after(WALLPAPER_WITHIN, Msg::LateEnough);
                cx.desktop(ToCompositor::Watch {
                    what: vec![Topic::Displays],
                });
            } else {
                app.files.open_named(name);
            }
        }
        app.carry_out(None, cx);
        app
    }

    pub fn files(&self) -> &Explorer {
        &self.files
    }

    /// Passes on what the model wants from the world.
    fn carry_out(&mut self, window: Option<&str>, cx: &mut Cx<Msg>) {
        if self.files.take_preferences_changed() {
            cx.preferences_changed();
        }
        let places = self
            .files
            .drives()
            .iter()
            .filter_map(|drive| drive.mounted.clone());
        self.world.drives(places.collect());
        for ask in self.files.asks() {
            if let Ask::Wait { ms, token } = ask {
                cx.after(Duration::from_millis(ms), Msg::News(News::Time(token)));
                continue;
            }
            match self.world.work(ask) {
                Ok(work) => cx.work_with(move |sender| {
                    work(&|news| sender.send(Msg::News(news)));
                    sender.send(Msg::Ended(None));
                }),
                Err(ask) => {
                    self.world.send(ask, window, cx);
                }
            }
            self.missing += 1;
        }
        self.world.keep_windows(self.files.windows());
        if let Some(window) = self.files.take_raise() {
            cx.raise(window);
        }
        let missing = self.pictures.missing(self.files.app_icons());
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            cx.work(move || Msg::Icons(pictures::read_all(missing)));
        }
        self.follow(cx);
    }

    /// Gives the keyboard to what is new in a window: another place, or a field for a name.
    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let by_tree = std::mem::take(&mut self.by_tree);
        let mut now = HashMap::new();
        for window in self.files.windows() {
            let (key, Some(place)) = (window.key.as_str(), window.place()) else {
                continue;
            };
            let shown = match key {
                DESK => self.desk_key(0),
                key => key.to_owned(),
            };
            let list = main_list(window);
            let is = Was {
                place,
                naming: self.files.renaming(key).map(|rename| rename.path.clone()),
                shape: match &window.what {
                    Show::Folder(folder) => Some((folder.look.view, folder.finding.clone())),
                    _ => None,
                },
            };
            let went = match self.were.get(key) {
                Some(was) => {
                    match (&was.naming, &is.naming) {
                        (_, Some(_)) if was.naming != is.naming => cx.focus(shown.as_str(), NAME),
                        (Some(_), None) => cx.focus(shown.as_str(), list),
                        _ => {}
                    }
                    if was.shape != is.shape {
                        self.fresh.insert(key.to_owned());
                    }
                    was.place != is.place
                }
                None => false,
            };
            if went {
                self.leads.remove(key);
                self.fresh.insert(key.to_owned());
                if self.files.frame(key).search.is_some() {
                    cx.focus(shown.as_str(), SEARCH);
                } else if !by_tree {
                    cx.focus(shown.as_str(), list);
                }
            }
            // The list begins at its top, or at what you came from.
            let ready = !matches!(
                &window.what,
                Show::Folder(folder) if matches!(folder.reading, Reading::Early | Reading::Slow)
            );
            if ready && self.fresh.remove(key) {
                let first = match &window.what {
                    Show::Folder(folder) => folder
                        .shown()
                        .position(|entry| folder.selected.contains(&entry.name)),
                    _ => None,
                };
                cx.reveal(shown.as_str(), list, first.unwrap_or(0));
            }
            now.insert(key.to_owned(), is);
        }
        self.were = now;
    }

    /// The selected rows of a folder, as the toolkit counts them.
    fn selection(&self, window: &str, folder: &Folder) -> Selection {
        let none = Lead::default();
        let lead = self.leads.get(window).unwrap_or(&none);
        let mut selection = Selection::none();
        let mut rows = Vec::new();
        let names = self.names(window, folder);
        for (at, name) in names.iter().enumerate() {
            let fixed = window == DESK
                && name
                    .to_str()
                    .is_some_and(|name| self.files.is_fixed_chosen(name));
            if fixed || folder.selected.contains(name) {
                rows.push(at);
            }
            if lead.lead.as_ref() == Some(name) {
                selection.lead = Some(at);
            }
            if lead.anchor.as_ref() == Some(name) {
                selection.anchor = Some(at);
            }
        }
        // With `Ctrl`, the keyboard goes through what isn't selected.
        let same = rows.len() == lead.chosen.len()
            && rows.iter().all(|at| lead.chosen.contains(&names[*at]));
        let (lead, anchor) = (selection.lead, selection.anchor);
        let mut selection: Selection = rows.into_iter().collect();
        if same && lead.is_some() {
            (selection.lead, selection.anchor) = (lead, anchor);
            return selection;
        }
        // Something that was selected by a new name or a new file is where the keyboard goes on.
        selection.lead = lead
            .filter(|lead| selection.contains(*lead))
            .or(selection.lead)
            .or(lead);
        selection.anchor = anchor
            .filter(|anchor| selection.contains(*anchor))
            .or(selection.anchor);
        selection
    }

    /// What each row or icon is called in the model.
    fn names(&self, window: &str, folder: &Folder) -> Vec<OsString> {
        match window {
            DESK => desk::keys(&self.files, folder),
            _ => folder.shown().map(|entry| entry.name.clone()).collect(),
        }
    }

    /// The key of the desktop's window on a display.
    fn desk_key(&self, display: usize) -> String {
        match self.displays.get(display) {
            Some(name) if self.displays.len() > 1 => format!("{}{name}", desk::OTHER),
            // Nearly always there is one, and then nobody has to know its name.
            _ => DESK.into(),
        }
    }

    /// The model knows only one desktop: the one with the icons.
    fn key_of<'a>(&self, window: &'a str) -> &'a str {
        if window.starts_with(desk::OTHER) && window == self.desk_key(0) {
            DESK
        } else {
            window
        }
    }

    fn desktop_specs(&self) -> impl Iterator<Item = WindowSpec> + '_ {
        let count = match self.files.window(DESK) {
            Some(_) => self.displays.len().max(1),
            None => 0,
        };
        (0..count).map(|at| {
            let bar = Bar {
                name: DESK.into(),
                layer: Layer::Background,
                sides: [true; 4],
                // Under the taskbar as well.
                keeps_free: -1.0,
                keyboard: match at {
                    0 => BarKeyboard::OnDemand,
                    _ => BarKeyboard::None,
                },
                display: self
                    .displays
                    .get(at)
                    .filter(|_| self.displays.len() > 1)
                    .cloned(),
                ..Bar::default()
            };
            WindowSpec::bar(self.desk_key(at), bar, Extent::Fixed(0.0, 0.0))
        })
    }

    /// What is behind the icons of this window, and its file.
    fn wall(&self, window: &str, cx: &ViewCx) -> (Option<Arc<Picture>>, Option<String>) {
        (self.wallpaper(window, cx), self.walls.file(window))
    }

    fn wallpaper(&self, window: &str, cx: &ViewCx) -> Option<Arc<Picture>> {
        // Before anybody knows, no picture is better than the wrong one.
        let picture = self.files.wallpaper()?.clone();
        let (width, height) = cx.window_size();
        let px = |side: f32| u32::try_from(cx.px(side)).unwrap_or(0);
        let size = (px(width), px(height));
        if size.0 == 0 || size.1 == 0 || cx.is_trial() {
            return None;
        }
        let turn = self.looks;
        self.walls.get(
            window,
            Wanted {
                picture,
                size,
                turn,
            },
        )
    }

    fn select(&mut self, window: &str, selection: &Selection) {
        let Some(folder) = self.files.folder(window) else {
            // The other lists have rows without names.
            let rows: Vec<OsString> = selection.rows().map(|row| row.to_string().into()).collect();
            self.files.select(window, rows);
            return;
        };
        let names = self.names(window, folder);
        let name = |row: Option<usize>| row.and_then(|row| names.get(row).cloned());
        let chosen: Vec<OsString> = selection.rows().filter_map(|row| name(Some(row))).collect();
        let lead = Lead {
            lead: name(selection.lead),
            anchor: name(selection.anchor),
            chosen: chosen.iter().cloned().collect(),
        };
        self.leads.insert(window.to_owned(), lead);
        self.files.select(window, chosen);
    }

    fn said(&mut self, window: &str, said: Said, cx: &mut Cx<Msg>) {
        match said {
            Said::Typed(text) => self.jump(window, &text, cx),
            Said::Placed(places) => {
                let Some(folder) = self.files.folder(window) else {
                    return;
                };
                let names = self.names(window, folder);
                for (row, x, y) in places {
                    if let Some(name) = names.get(row) {
                        self.files.place_icon(window, name, (x, y));
                    }
                }
            }
        }
    }

    /// What is selected in a window, on its way out of it.
    fn carried(&self, window: &str) -> Option<Carried> {
        let folder = self.files.folder(window)?;
        let chosen = folder.chosen();
        let view = if window == DESK { desk::ICONS } else { LIST };
        let own = own_form(view, &folder.path);
        let count = self.selection(window, folder).len();
        let carried = match chosen.first() {
            Some(first) => {
                let paths = chosen.iter().map(|entry| folder.path.join(&entry.name));
                Carried::files(paths)
                    .icon(folder::icon_of(first.kind))
                    .temporary(folder.state_of(&first.name).0.is_temporary())
                    .link(first.link.is_some())
                    .words(crate::home::shown(&first.name))
            }
            None => {
                let mut fixed = self.files.fixed().into_iter();
                let first = fixed.find(|fixed| self.files.is_fixed_chosen(&fixed.key()))?;
                Carried::default().icon(first.icon).words(first.name)
            }
        };
        let carried = match count {
            0 | 1 => carried,
            many => carried.words(crate::words::items(many as u64)),
        };
        Some(carried.also(own, ""))
    }

    /// Files were let go over a window.
    fn dropped(&mut self, window: &str, dropped: &Dropped) {
        let Some(folder) = self.files.folder(window) else {
            return;
        };
        let paths = dropped.files();
        if paths.is_empty() {
            return;
        }
        let names = self.names(window, folder);
        let onto = dropped.row.and_then(|row| names.get(row));
        let into = match onto {
            Some(name) => {
                let fixed = self.files.fixed();
                let fixed = fixed
                    .iter()
                    .find(|fixed| window == DESK && name == fixed.key().as_str());
                match fixed {
                    Some(fixed) if fixed.thing == Thing::Trash => {
                        self.files.throw_away(Some(window), paths);
                        return;
                    }
                    Some(fixed) => match self.files.folder_of(&fixed.thing) {
                        Some(into) => into,
                        None => return,
                    },
                    None => folder.path.join(name),
                }
            }
            None => folder.path.clone(),
        };
        self.files
            .drop_into(Some(window), paths, &into, dropped.copy);
    }

    /// Files were let go over the tree.
    fn dropped_on_tree(&mut self, window: &str, dropped: &Dropped) {
        let (rows, _) = window::tree_nodes(&self.files, window);
        let paths = dropped.files();
        match dropped.row.and_then(|row| rows.get(row)) {
            Some(Node::Place(Place::Trash)) => self.files.throw_away(Some(window), paths),
            Some(Node::Place(Place::Folder(into))) => {
                self.files
                    .drop_into(Some(window), paths, into, dropped.copy);
            }
            _ => {}
        }
    }

    /// Goes to the first name that begins like this.
    fn jump(&mut self, window: &str, text: &str, cx: &mut Cx<Msg>) {
        self.typed.push_str(&text.to_lowercase());
        self.typing += 1;
        cx.after(TYPING, Msg::Typed(self.typing));
        let Some(folder) = self.files.folder(window) else {
            return;
        };
        let begins = |typed: &str| {
            folder.shown().position(|entry| {
                entry
                    .name
                    .to_string_lossy()
                    .to_lowercase()
                    .starts_with(typed)
            })
        };
        let row = begins(&self.typed).or_else(|| {
            // The same letter again goes on to the next one.
            let first: String = self.typed.chars().next()?.to_string();
            if !self.typed.chars().all(|letter| first.starts_with(letter)) {
                return None;
            }
            let now = self.selection(window, folder).lead?;
            let all: Vec<bool> = folder
                .shown()
                .map(|entry| {
                    entry
                        .name
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with(&first)
                })
                .collect();
            (now + 1..all.len()).chain(0..all.len()).find(|at| all[*at])
        });
        if let Some(row) = row {
            self.select(window, &Selection::one(row));
            cx.reveal(window, LIST, row);
        }
    }

    /// Title, size and kind of a window.
    fn spec(&self, window: &Window) -> Option<WindowSpec> {
        let look = Look::built_in();
        let open = &look.size.open;
        let key = window.key.as_str();
        let title = self.files.title(window);
        // Nothing can hang on the wallpaper, so its questions stand alone.
        let parent = window.parent.clone().filter(|parent| parent != DESK);
        let dialog = |size: [f32; 2]| WindowSpec {
            size: Extent::Fixed(size[0], size[1]),
            ..WindowSpec::dialog(
                key,
                title.as_str(),
                parent.clone().unwrap_or_default(),
                size[0],
            )
        };
        Some(match &window.what {
            Show::Folder(_) | Show::Computer(_) | Show::Trash(_) | Show::Cleared(_) => {
                // The place is the compositor's business.
                let size = self.files.frame(key).size;
                let (width, height) = size.unwrap_or(open.explorer.into());
                let icon = window.place().map(|place| self.files.icon_of_place(&place));
                WindowSpec::new(key, title, width, height)
                    // Narrower, the last tools would be out of reach.
                    .min_size(404.0, 200.0)
                    .icon(icon.unwrap_or("explorer"))
            }
            Show::Choose(_) => WindowSpec::dialog(key, title, parent.unwrap_or_default(), 330.0),
            Show::OpenWith(_) => {
                WindowSpec::dialog(key, title, parent.unwrap_or_default(), open_with::WIDE)
            }
            Show::Right(_) => WindowSpec::dialog(key, title, parent.unwrap_or_default(), 340.0),
            Show::Pick(_) => {
                let wide = doma_protected_windows::picker::WIDE;
                WindowSpec::dialog(key, title, parent.unwrap_or_default(), wide).icon("programs")
            }
            Show::Properties(sheet) => {
                let [width, height] = properties::size(&self.files, sheet);
                WindowSpec {
                    size: Extent::Fixed(width, height),
                    ..WindowSpec::dialog(key, title, parent.unwrap_or_default(), width)
                }
                .icon(properties::icon_of(&self.files, sheet))
            }
            // Nothing to ask so far, so there is no window either.
            Show::Include(include) if include.silent => return None,
            Show::Include(_) => high(dialog(open.include)),
            Show::Alert(alert) => {
                // Three buttons with a few words each need more room than the usual two.
                let letters: usize = alert.buttons.iter().map(|b| b.text.chars().count()).sum();
                let more = if letters > 34 { 60.0 } else { 0.0 };
                high(dialog([look.size.message.width + more, 0.0]))
            }
            Show::Unlock(_) => high(dialog([look.size.message.width, 0.0])),
            // Four buttons.
            Show::Question(_) => high(dialog([look.size.message.width, 0.0])),
            Show::Progress(_) => high(dialog([dialogs::PROGRESS, 0.0])),
        })
    }

    /// A command, with what it means for the clipboard of all programs.
    /// Something in the window **Allow a program**. Returns whether it was that window.
    fn pick_event(&mut self, window: &str, id: &str, what: &What) -> bool {
        let Some(pick) = self.files.pick_mut(window) else {
            return false;
        };
        let apps = pick.apps.clone();
        match pick.picker.event(id, what, apps.as_deref()) {
            Done::Look(turn, wanted) => self.files.look_at_program(window, turn, wanted),
            Done::Taken(seen) => self.files.take_program(window, &seen),
            Done::Closed => self.files.close(window),
            Done::Nothing => {}
        }
        true
    }

    fn click(&mut self, window: &str, id: &str, cx: &mut Cx<Msg>) {
        if id == "explorer.paste" && self.files.pastes_from_others() {
            // They come as `What::PasteFiles`.
            cx.paste_files(window);
            return;
        }
        let key = self.key_of(window).to_owned();
        self.files.click(&key, id);
        if let ("explorer.cut" | "explorer.copy", Some((paths, cut))) = (id, self.files.clipboard())
        {
            cx.copy_as(Carried::taken(paths, cut));
        }
        if self.files.frame(&key).search.is_some()
            && matches!(id, "explorer.search" | "explorer.go.search")
        {
            cx.focus(window, SEARCH);
        }
    }

    /// Keys that work in a folder without being in a menu.
    fn key(&mut self, shown: &str, press: &KeyPress, cx: &mut Cx<Msg>) {
        let window = &self.key_of(shown).to_owned();
        if self.files.place(window).is_none() || press.repeat {
            return;
        }
        let plain = press.mods.is_none();
        match press.key {
            Key::Delete if plain => self.files.click(window, "explorer.move-to-trash"),
            Key::Delete if press.mods == Mods::SHIFT => self.files.click(window, "explorer.erase"),
            Key::F(2) if plain => self.files.click(window, "explorer.rename"),
            Key::F(3) if plain => self.click(shown, "explorer.search", cx),
            Key::Char('f') if press.mods == Mods::CTRL => self.click(shown, "explorer.search", cx),
            Key::F(4) if plain => cx.focus(shown, ADDRESS),
            Key::Char('l') if press.mods == Mods::CTRL => cx.focus(shown, ADDRESS),
            Key::Backspace if plain => self.files.click(window, "explorer.up"),
            Key::Char('z') if press.mods == Mods::CTRL => {
                self.files.click(window, "explorer.undo");
            }
            Key::Escape if plain => self.files.select(window, []),
            // Hands that come from another desktop.
            Key::Char('c') if press.mods == Mods::CTRL => self.click(shown, "explorer.copy", cx),
            Key::Char('x') if press.mods == Mods::CTRL => self.click(shown, "explorer.cut", cx),
            Key::Char('v') if press.mods == Mods::CTRL => self.click(shown, "explorer.paste", cx),
            _ => {}
        }
    }
}

impl<W: World> App for ExplorerApp<W> {
    type Msg = Msg;
    const PREFERENCES: &'static str = "explorer";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.files.preferences())
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        self.files
            .set_preferences(Preferences::read(cx.preferences()));
        self.carry_out(None, cx);
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let shown = self
            .files
            .windows()
            .iter()
            .filter(|window| window.key != DESK)
            .filter_map(|window| self.spec(window));
        self.desktop_specs().chain(shown).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let window = self.key_of(window);
        let selection = match self.files.window(window).map(|shown| &shown.what) {
            Some(Show::Folder(open)) => self.selection(window, open),
            _ => Selection::none(),
        };
        let extra = window::Extra {
            selection: &selection,
            small: &self.small,
            pictures: &self.pictures,
            logo: folder::ModelLogo {
                app: self.files.model_icon.as_ref(),
                pictures: &self.pictures,
            },
            split: self.split,
        };
        let Some(shown) = self.files.window(window) else {
            return match window.starts_with(desk::OTHER) {
                true => desk::behind(self.wall(window, cx)),
                false => View::new(),
            };
        };
        match &shown.what {
            Show::Folder(open) if window == DESK => {
                let wallpaper = self.wall(window, cx);
                desk::window(&self.files, open, &selection, wallpaper, extra.logo, cx)
            }
            Show::Folder(_) | Show::Computer(_) | Show::Trash(_) | Show::Cleared(_) => {
                window::window(&self.files, shown, &extra, cx)
            }
            Show::Choose(_) => window::choose(&self.files, shown, cx),
            _ => dialogs::window(&self.files, shown, &extra, cx),
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        let window = self.key_of(window);
        let folder = self.files.folder(window);
        let items = match (id, folder) {
            ("explorer.back", _) => self.files.way_back(window),
            ("explorer.address.drop", _) => self.files.addresses(window),
            ("explorer.address.guess", _) => self.files.guesses(window),
            (id, _) if id.starts_with(TREE) => self.files.tree_menu(window),
            ("explorer.views", Some(folder)) => self.files.views(folder),
            ("explorer.views", None) => self.files.disk_views(),
            (id, Some(_)) if id == NAMES => self.files.columns_menu(),
            (_, _) if window == DESK => self.files.desk_menu(),
            (_, None) => self.files.place_menu(window),
            (_, Some(folder)) if folder.chosen().is_empty() => self.files.ground_menu(folder),
            (_, Some(folder)) => self.files.context_menu(window, folder),
        };
        let items = items.into_iter();
        items.map(|item| menu_item(item, &self.pictures)).collect()
    }

    /// **Keep after restart**, **Include in repository** and the rest of the menu of what is selected.
    fn more_commands(&self, window: &str) -> Vec<Menu> {
        let key = self.key_of(window);
        let folder = self.files.folder(key).filter(|_| key != DESK);
        let chosen = folder.is_some_and(|folder| !folder.chosen().is_empty());
        let menu =
            chosen.then(|| Menu::new("explorer.menu.selected", "File", self.menu(window, "")));
        menu.into_iter().collect()
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let (window, id) = (self.key_of(&event.window), event.id.as_str());
        if self.pick_event(window, id, &event.what) {
            return self.carry_out(Some(window), cx);
        }
        match event.what {
            What::Close => self.files.close(window),
            // Something may have changed how full the disks are, and nobody asks while they aren't looked at.
            What::Active(true) => self.files.is_back(window),
            What::Resized { width, height } => self.files.resized(window, (width, height)),
            What::Select(selection) => match (id, selection.lead) {
                (TREE | "choose.tree", Some(row)) => {
                    let (rows, _) = window::tree_nodes(&self.files, window);
                    let Some(node) = rows.get(row) else { return };
                    if id == TREE {
                        self.by_tree = true;
                        self.files.go_to_node(window, node);
                    } else {
                        self.files.choose_node(window, node);
                    }
                }
                (TREE | "choose.tree", None) => return,
                _ => self.select(window, &selection),
            },
            What::Expand { row, open } => {
                let (rows, _) = window::tree_nodes(&self.files, window);
                if let Some(node) = rows.get(row) {
                    self.files.open_node(window, node, open);
                }
            }
            What::Columns(columns) => {
                if let Some((column, backwards)) = columns.sort()
                    && self.files.folder(window).is_some()
                {
                    let sort = folder::sort_of(column);
                    self.files.sort_by(window, sort, backwards);
                }
                let mut saved = columns.saved();
                if let Some(saved) = saved.as_object_mut() {
                    // Each folder has an order of its own.
                    saved.remove("sort");
                    saved.remove("backwards");
                }
                self.files.set_columns(window, saved);
            }
            What::Placed(places) => {
                let Some(folder) = self.files.folder(window) else {
                    return;
                };
                let names = self.names(window, folder);
                for (row, (x, y)) in places {
                    if let Some(name) = names.get(row) {
                        let at = (x.round() as i32, y.round() as i32);
                        self.files.place_icon(window, name, at);
                    }
                }
            }
            What::Typed(typed) if id == open_with::LIST => {
                let Some(Show::OpenWith(question)) =
                    self.files.window(window).map(|window| &window.what)
                else {
                    return;
                };
                let now = Selection::maybe(question.chosen);
                let count = question.apps.len();
                let found = typed.pick(&now, count, |at| question.apps[at].name.as_str());
                if let Some(found) = found {
                    self.select(window, &found);
                    cx.reveal(window, id, found.lead.unwrap_or(0));
                }
            }
            What::Typed(typed) if id == properties::APPS => {
                let Some(reach) = self.files.reach(window) else {
                    return;
                };
                let found = typed.find(reach.at(), reach.rows.len(), |at| &reach.rows[at].name);
                if let Some(at) = found {
                    self.select(window, &Selection::one(at));
                    cx.reveal(window, id, at);
                }
            }
            What::Typed(typed) => {
                let Some(folder) = self.files.folder(window) else {
                    return;
                };
                let names: Vec<String> = folder.shown().map(|entry| entry.shown_name()).collect();
                let now = self.selection(window, folder);
                if let Some(found) = typed.pick(&now, names.len(), |at| names[at].as_str()) {
                    self.select(window, &found);
                    cx.reveal(window, id, found.lead.unwrap_or(0));
                }
            }
            What::OpenBeside(row) if id == TREE => {
                let (rows, _) = window::tree_nodes(&self.files, window);
                if let Some(node) = rows.get(row) {
                    self.files.open_node_beside(window, node);
                }
            }
            What::OpenBeside(row) => {
                let window = window.to_owned();
                let names = self.files.folder(&window);
                let name =
                    names.and_then(|folder| self.names(&window, folder).into_iter().nth(row));
                match (name, self.files.place(&window)) {
                    (Some(name), _) => self.files.open_beside(&window, &name),
                    (None, Some(Place::Computer)) => {
                        if let Some(node) = self.files.in_computer().get(row) {
                            self.files.open_node_beside(&window, node);
                        }
                    }
                    _ => {}
                }
            }
            What::Open(row) if id == TREE => {
                let (rows, branches) = window::tree_nodes(&self.files, window);
                if let (Some(node), Some(open)) = (rows.get(row), branches.is_open(row)) {
                    self.files.open_node(window, node, !open);
                }
            }
            What::Open(_) if id == "choose.tree" => self.files.click(window, "choose.go"),
            What::Open(row) if id == open_with::LIST => {
                self.select(window, &Selection::one(row));
                self.files.click(window, "open-with.ok");
            }
            What::Open(row) => {
                // What is typed next is the name of something in there.
                self.typed.clear();
                match self.files.folder(window) {
                    Some(_) if id != LIST && id != desk::ICONS => return,
                    Some(folder) => {
                        let name = self.names(window, folder).get(row).cloned();
                        let chosen = self.selection(window, folder);
                        match name {
                            // With several selected, `Return` opens them all.
                            Some(_) if chosen.len() > 1 && chosen.contains(row) => {
                                self.files.click(window, "explorer.open");
                            }
                            Some(name) => self.files.open(window, &name),
                            None => {}
                        }
                    }
                    None if self.files.place(window).is_some() => {
                        self.select(window, &Selection::one(row));
                        self.files.click(window, "explorer.open");
                    }
                    None if id == properties::APPS => {
                        self.files.select(window, [OsString::from(row.to_string())]);
                        self.files.click(window, "properties.apps.change");
                    }
                    None if id == properties::VERSIONS => {
                        self.files.select(window, [OsString::from(row.to_string())]);
                        self.files.click(window, "properties.view");
                    }
                    None => {}
                }
            }
            What::PickUp => {
                if let Some(carried) = self.carried(window) {
                    cx.carry(carried);
                }
            }
            What::Drop(dropped) if id == TREE => self.dropped_on_tree(window, &dropped),
            What::Drop(dropped) => self.dropped(window, &dropped),
            What::Custom(said) => {
                if let Ok(said) = serde_json::from_value::<Said>(said) {
                    self.said(window, said, cx);
                }
            }
            What::Change(Value::Choice(tab)) if id == properties::SHEET => {
                self.files.turn_to(window, tab);
            }
            What::Change(Value::Choice(at)) if id == dialogs::RIGHT_APP => {
                self.files.choose_right(window, at);
            }
            What::Change(Value::Text(text)) => self.files.typed(window, id, &text),
            What::Change(Value::Bool(_)) | What::Activate => {
                self.click(&event.window, id, cx);
            }
            What::Change(Value::Number(width)) if id == SPLIT => self.split = Some(width as f32),
            What::Submit if id == NAME => self.files.end_rename(window, true),
            What::Key(press) if id == NAME => {
                let window = window.to_owned();
                self.files.rename_next(&window, press.mods.shift);
            }
            What::Submit if id == ADDRESS || id == SEARCH => self.files.click(window, id),
            What::Submit => self.files.click(window, dialogs::main_button(id)),
            What::Complete(item) => self.files.complete_address(window, &item),
            What::Cancel if id == NAME => self.files.end_rename(window, false),
            What::Cancel if id == ADDRESS => {
                self.files.forget_address(window);
                cx.focus(event.window.as_str(), LIST);
            }
            What::Cancel if id == SEARCH => {
                self.files.click(window, "explorer.search.close");
                cx.focus(event.window.as_str(), LIST);
            }
            What::Cancel if self.files.place(window).is_none() => self.files.close(window),
            What::Cancel => self.files.select(window, []),
            What::PasteFiles { files, cut } => self.files.paste_from_others(window, files, cut),
            What::Key(press) => self.key(&event.window, &press, cx),
            _ => return,
        }
        self.carry_out(Some(window), cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        if let Msg::News(News::Erased(Ok(()))) | Msg::Ended(Some(News::Erased(Ok(())))) = &message {
            cx.sound("trash");
        }
        match message {
            Msg::Ended(news) => {
                self.missing = self.missing.saturating_sub(1);
                if let Some(news) = news {
                    self.files.news(news);
                }
            }
            Msg::News(news) => {
                if let News::ProfileChanged(keys) = &news
                    && (keys.is_empty() || keys.iter().any(|key| key.starts_with("appearance")))
                {
                    self.looks += 1;
                }
                self.files.news(news);
            }
            Msg::Small => {}
            Msg::Icons(read) => self.pictures.learn(read),
            Msg::Painted(window, order, picture) => self.walls.painted(&window, &order, picture),
            Msg::Calls(call) => match call {
                Call::Activate => self.files.open_named("~"),
                Call::Open(names) => names.iter().for_each(|name| self.files.open_named(name)),
                Call::Show(names) => names.iter().for_each(|name| self.files.show_named(name)),
            },
            Msg::LateEnough => self.is_late = true,
            Msg::Typed(typing) if typing == self.typing => self.typed.clear(),
            Msg::Typed(_) => {}
        }
        self.carry_out(None, cx);
    }

    fn clipboard(&mut self, holds: Holds, _: &mut Cx<Msg>) {
        self.files.clipboard_holds(holds.files, holds.own);
    }

    fn desktop(&mut self, line: &ToProgram, _: &mut Cx<Msg>) {
        if let ToProgram::Displays { list, .. } = line {
            let on = list.iter().filter(|display| display.on);
            self.displays = on.map(|display| display.name.clone()).collect();
            let keys: Vec<String> = (0..self.displays.len().max(1))
                .map(|at| self.key_of(&self.desk_key(at)).to_owned())
                .collect();
            self.walls.keep(&keys);
        }
    }

    /// The desktop comes with its wallpaper. Until then there is the picture of the sign-in.
    fn not_yet(&self, window: &str) -> bool {
        let window = self.key_of(window);
        let is_desktop = window == DESK || window.starts_with(desk::OTHER);
        let is_unknown = self.files.wallpaper().is_none() || self.walls.is_painting(window);
        is_desktop && is_unknown && !self.is_late
    }

    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        if list == TREE {
            let (rows, _) = window::tree_nodes(&self.files, window);
            return rows
                .iter()
                .position(|node| self.files.name_of_node(node) == name);
        }
        if list != LIST && list != desk::ICONS {
            return None;
        }
        let window = self.key_of(window);
        let folder = self.files.folder(window)?;
        self.names(window, folder)
            .iter()
            .position(|own| own == OsStr::new(name))
    }

    fn stays_without_windows(&self) -> bool {
        self.missing > 0 || self.files.is_busy()
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = self.files.save(&self.boot);
        saved.session.clone_from(&self.session);
        serde_json::to_value(saved).unwrap_or_default()
    }
}

/// The list in a window that has the keyboard at first.
fn main_list(window: &Window) -> &'static str {
    match &window.what {
        _ if window.key == DESK => desk::ICONS,
        Show::Trash(_) => "trash.list",
        Show::Cleared(_) => "cleared.list",
        _ => LIST,
    }
}

/// As wide as this, and as high as its content.
fn high(spec: WindowSpec) -> WindowSpec {
    let size = match spec.size {
        Extent::Fixed(width, _) => Extent::FitHeight(width),
        size => size,
    };
    WindowSpec { size, ..spec }
}

#[test]
fn closing_an_explorer_window_releases_only_its_writer() {
    let temp = tempfile::tempdir().unwrap();
    let home = Home::new(temp.path());
    let mut world = RealWorld::new(home.clone());
    for key in ["first", "second"] {
        world.writers.insert(
            key.into(),
            Arc::new(Services::new(home.clone(), Apps::default())),
        );
    }
    world.keep_windows(&[Window {
        key: "second".into(),
        parent: None,
        what: Show::Computer(Default::default()),
    }]);
    assert_eq!(world.writers.len(), 1);
    assert!(world.writers.contains_key("second"));
}
