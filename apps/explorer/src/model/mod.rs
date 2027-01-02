//! Everything Explorer knows and decides, without drawing any of it.
//!
//! [`Explorer`] is told what the owner does, by the names of the controls ([`Explorer::click`], [`Explorer::select`] …), and what
//! the world answers ([`Explorer::news`]). It says what it wants from the world with [`Explorer::asks`]. Nothing in here waits,
//! reads a clock or touches a disk, so every order of events can be played through in a test.

mod archives;
mod ask;
mod choose;
mod columns;
mod desk;
mod dialogs;
mod disks;
mod folder;
mod frame;
mod guess;
mod keep;
mod lists;
mod menus;
mod openers;
mod properties;
mod protect;
mod reach;
mod repo;
mod saved;
mod send;
mod undo;
mod work;

pub use ask::*;
pub use choose::{Bring, Choose};
pub use columns::{COLUMNS, ColumnOf};
pub use desk::{DESK, Fixed, Thing};
pub use dialogs::{Alert, AlertButton, Locked, Rename, Unlock};
pub use disks::Fullness;
pub use folder::{
    Around, Folder, Look, MOST_FOUND, Persistence, Reading, Row, Sort, View, natural,
};
pub use frame::{COMPUTER, Frame, Habits, Node, Place, Search, Step};
pub use guess::fits;
pub use keep::{Keeping, Phase};
pub use lists::{ClearedList, TrashList};
pub use menus::{Item, Menu};
pub use openers::{AppIcon, OpenWith, Opener, Openers};
pub use properties::{Earlier, Of, One, Properties, Tab, Tick, Ticks};
pub use protect::{Closed, Pick, Protect, Protects};
pub use reach::{Answers, Known, Reach, Reaches, Right, Rights};
pub use repo::Include;
pub use saved::{Preferences, Saved, SavedWork};
pub use work::{Job as Work, WorkKind};

use crate::disk::drives::Drive;
use crate::disk::trash::Trashed;
use crate::disk::watch::Closeness;
use crate::home::{Home, follow, from_address, is_in, name_of};
use crate::rules::{Lasting, Repo, Rules};
use crate::words::Now;
use dialogs::Then;
use keep::Relocation;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// After how long a folder that is still being read says so.
const SLOW: u64 = 300;
/// Folders inside a folder whose count is kept up to date. More would cost memory in the kernel for little.
const MOST_COUNTED: usize = 256;

/// One window.
#[derive(Debug, Clone)]
pub struct Window {
    /// Names the window as long as it is open. It is where the window was opened, and stays when it goes elsewhere.
    pub key: String,
    /// The window a question belongs to.
    pub parent: Option<String>,
    pub what: Show,
}

/// What is in a window.
#[derive(Debug, Clone)]
pub enum Show {
    Folder(Box<Folder>),
    /// The disks and drives. Rows of [`Explorer::in_computer`] are selected.
    Computer(BTreeSet<usize>),
    Trash(TrashList),
    Cleared(ClearedList),
    Properties(Box<Properties>),
    /// Where to copy or move something.
    Choose(Choose),
    /// Which app opens some files.
    OpenWith(OpenWith),
    /// What an app may do with a folder.
    Right(Right),
    /// Which program may open what is in a protected folder.
    Pick(Box<Pick>),
    Include(Box<Include>),
    Alert(Alert),
    Unlock(Unlock),
    /// How far a transfer has got.
    Progress(u64),
    /// A transfer has a question.
    Question(u64),
}

/// What was cut or copied.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Clip {
    paths: Vec<PathBuf>,
    cut: bool,
}

/// The whole state of Explorer.
#[derive(Debug)]
pub struct Explorer {
    home: Home,
    windows: Vec<Window>,
    /// What windows remember besides what they show, by their keys.
    frames: HashMap<String, Frame>,
    preferences: Preferences,
    preferences_changed: bool,
    /// The folders in the folders that are open in a tree, and whether there are folders in them.
    branches: BTreeMap<PathBuf, Vec<(OsString, bool)>>,
    /// Which window goes to a link or a drive that is being opened.
    wanted_in: HashMap<PathBuf, String>,
    undo: undo::Undo,
    /// The window that asked for a new folder or file, and where it is once it is there. Its name can be typed at once.
    new_item: Option<(String, PathBuf)>,
    /// `None` until the profile has been read, or if it can't be.
    rules: Option<Rules>,
    /// Why nobody knows what is kept.
    unknown: Option<String>,
    /// Which files only some programs may open, or why nobody knows it. `None` until the guard has answered.
    guarded: Option<Result<doma_guard::files::State, Sentence>>,
    /// Files with changes that aren't committed.
    uncommitted: BTreeSet<String>,
    status_is_old: bool,
    /// Folders that stay until the next restart only.
    lapsing: BTreeSet<String>,
    keeping: BTreeMap<String, Keeping>,
    /// How often the service was asked to stop keeping a folder, and hasn't answered.
    stopping: BTreeMap<String, usize>,
    /// Jobs that were heard of before anybody said whose they are.
    early_jobs: HashMap<String, doma_bus::types::Job>,
    relocations: Vec<Relocation>,
    /// Empty folders that can't go before the next restart. Nobody has to see them.
    leftovers: BTreeSet<PathBuf>,
    works: BTreeMap<u64, Work>,
    /// Copies that were made while nobody could say what others may read.
    unchecked: Vec<(PathBuf, PathBuf)>,
    /// Copies that are about to be closed to others, by the name of the change.
    closing: Vec<(String, Vec<PathBuf>)>,
    clip: Option<Clip>,
    /// The apps for what is selected in each window.
    openers: HashMap<String, openers::Asked>,
    /// Which app the profile has for which kind of file. `None` until somebody knows.
    open_with: Option<BTreeMap<String, String>>,
    model_icon_turn: Option<u64>,
    pub(crate) model_icon: Option<AppIcon>,
    /// Another program has put files on the clipboard.
    others_clip: bool,
    /// All but the one with Doma on it.
    drives: Vec<Drive>,
    disks: disks::Disks,
    /// Who takes files, for **Send to**. `None` if this computer isn't connected to other devices.
    devices: Option<Vec<Device>>,
    trash: Option<Vec<Trashed>>,
    desk: desk::Desk,
    /// As the profile says. `None` until somebody knows.
    wallpaper: Option<doma_profile::Wallpaper>,
    /// Which window a wait is about.
    waits: HashMap<u64, Wait>,
    /// Folder windows that wait for a link to be followed, or a drive to open.
    asks: Vec<Ask>,
    watched: Vec<(PathBuf, Closeness)>,
    /// A window that is open already and should come to the front.
    raise: Option<String>,
    next: u64,
}

#[derive(Debug, Clone)]
enum Wait {
    Reading(PathBuf, u64),
    Work(u64),
}

impl Explorer {
    pub fn new(home: Home, saved: Saved) -> Self {
        Self::with_preferences(home, saved, Preferences::default())
    }

    pub fn with_preferences(home: Home, saved: Saved, preferences: Preferences) -> Self {
        let mut files = Explorer {
            home,
            windows: Vec::new(),
            frames: HashMap::new(),
            preferences,
            preferences_changed: false,
            branches: BTreeMap::new(),
            wanted_in: HashMap::new(),
            undo: undo::Undo::default(),
            new_item: None,
            rules: None,
            unknown: None,
            guarded: None,
            uncommitted: BTreeSet::new(),
            status_is_old: false,
            lapsing: BTreeSet::new(),
            keeping: BTreeMap::new(),
            stopping: BTreeMap::new(),
            early_jobs: HashMap::new(),
            relocations: Vec::new(),
            leftovers: BTreeSet::new(),
            works: BTreeMap::new(),
            unchecked: Vec::new(),
            closing: Vec::new(),
            clip: None,
            openers: HashMap::new(),
            open_with: None,
            model_icon_turn: None,
            model_icon: None,
            others_clip: false,
            drives: Vec::new(),
            disks: disks::Disks::default(),
            devices: None,
            trash: None,
            desk: desk::Desk::default(),
            wallpaper: None,
            waits: HashMap::new(),
            asks: vec![Ask::Setup, Ask::Status],
            watched: Vec::new(),
            raise: None,
            next: 1,
        };
        files.restore(saved);
        files
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    /// What the model wants from the world since the last time somebody asked.
    pub fn asks(&mut self) -> Vec<Ask> {
        self.watch();
        self.look_for_openers();
        std::mem::take(&mut self.asks)
    }

    fn ask(&mut self, ask: Ask) {
        self.asks.push(ask);
    }

    fn turn(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Every window that is open, the oldest first.
    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    pub fn window(&self, key: &str) -> Option<&Window> {
        self.windows.iter().find(|window| window.key == key)
    }

    fn window_mut(&mut self, key: &str) -> Option<&mut Window> {
        self.windows.iter_mut().find(|window| window.key == key)
    }

    pub fn folder(&self, key: &str) -> Option<&Folder> {
        match &self.window(key)?.what {
            Show::Folder(folder) => Some(folder),
            _ => None,
        }
    }

    fn folder_mut(&mut self, key: &str) -> Option<&mut Folder> {
        match &mut self.window_mut(key)?.what {
            Show::Folder(folder) => Some(folder),
            _ => None,
        }
    }

    fn folders(&self) -> impl Iterator<Item = (&str, &Folder)> {
        self.windows.iter().filter_map(|window| match &window.what {
            Show::Folder(folder) => Some((window.key.as_str(), &**folder)),
            _ => None,
        })
    }

    fn folders_mut(&mut self) -> impl Iterator<Item = &mut Folder> {
        self.windows
            .iter_mut()
            .filter_map(|window| match &mut window.what {
                Show::Folder(folder) => Some(&mut **folder),
                _ => None,
            })
    }

    /// The title of a window.
    pub fn title(&self, window: &Window) -> String {
        match &window.what {
            Show::Folder(_) | Show::Computer(_) | Show::Trash(_) | Show::Cleared(_) => window
                .place()
                .map(|place| self.name_of_place(&place))
                .unwrap_or_default(),
            Show::Properties(properties) => self.title_of_properties(properties),
            Show::Choose(choose) => choose.title(),
            Show::OpenWith(_) => doma_taskbar::open_with::TITLE.into(),
            Show::Right(right) if right.changes.is_some() => "Change".into(),
            Show::Right(_) => "Add".into(),
            Show::Pick(_) => doma_protected_windows::picker::TITLE.into(),
            Show::Include(include) => format!("Include {}", include.name()),
            Show::Alert(alert) => alert.title.clone(),
            Show::Unlock(unlock) => match unlock.what {
                Locked::Drive(_) => format!("Open {}", unlock.title),
                Locked::Archive { .. } => format!("Extract {}", unlock.title),
            },
            Show::Progress(work) | Show::Question(work) => {
                self.works.get(work).map(Work::title).unwrap_or_default()
            }
        }
    }

    /// Whether Explorer has to go on although no window is open.
    pub fn is_busy(&self) -> bool {
        !self.works.is_empty() || !self.relocations.is_empty()
    }

    // Folders and their windows.

    /// Opens what somebody has named: `~`, `~/Projects`, a path from the root, or an address of a file.
    ///
    /// Other parts of Doma also use `doma:explorer/trash`, `doma:explorer/cleared-away` and `doma:explorer/show/~/shopping.txt`.
    pub fn open_named(&mut self, name: &str) {
        match name.strip_prefix("doma:explorer/") {
            Some("trash") => return self.show_trash(),
            Some("cleared-away") => return self.show_cleared(),
            Some(place) => {
                // As it is, without any escapes.
                return self.show_named(place.strip_prefix("show/").unwrap_or(place));
            }
            None => {}
        }
        let path = match name.strip_prefix("file://") {
            Some(_) => Some(from_address(name)).filter(|path| path.is_absolute()),
            None if self.is_strange("Open", name) => return,
            None => self.home.long(name),
        };
        match path {
            Some(path) if self.home.is_home(&path) => self.open_folder(&path),
            Some(path) => self.ask(Ask::Follow(path)),
            None => self.sorry(
                "Open",
                format!("{name} can't be opened."),
                "It isn't the name of a file or folder.",
            ),
        }
    }

    /// Shows where a file is: its folder opens, with the file selected. Browsers ask for this after a download.
    pub fn show_named(&mut self, name: &str) {
        let path = match name.strip_prefix("file://") {
            Some(_) => from_address(name),
            None => self.home.long(name).unwrap_or_default(),
        };
        let (Some(folder), Some(name)) = (path.parent().map(Path::to_owned), path.file_name())
        else {
            return;
        };
        self.show_in_folder(folder, [name.to_owned()].into());
    }

    /// Where these are: their folder shows, in a window that is there or in a new one, with them selected.
    fn show_in_folder(&mut self, folder: PathBuf, names: BTreeSet<OsString>) {
        let is_it = |open: &&mut Folder| open.path == folder && open.finding.is_none();
        self.open_folder(&folder);
        for open in self.folders_mut().filter(is_it) {
            if names.iter().all(|name| open.entry(name).is_some()) {
                open.select(names.clone());
            } else {
                open.select_next.clone_from(&names);
            }
        }
    }

    /// Where the search has found something. What it found stays open beside it.
    fn open_its_folder(&mut self, key: &str) {
        let mut folders: BTreeMap<PathBuf, BTreeSet<OsString>> = BTreeMap::new();
        for path in self.chosen(key) {
            if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
                let names = folders.entry(folder.to_owned()).or_default();
                names.insert(name.to_owned());
            }
        }
        for (folder, names) in folders {
            self.show_in_folder(folder, names);
        }
    }

    /// Shows a folder in a window of its own, or brings the window that shows it already to the front.
    pub fn open_folder(&mut self, path: &Path) {
        self.open_place(Place::Folder(path.to_owned()));
    }

    /// A profile that couldn't be read may be fine by now, and nobody says so.
    fn ask_again_what_is_kept(&mut self) {
        if self.unknown.is_some() && !self.asks.contains(&Ask::Setup) {
            self.ask(Ask::Setup);
        }
    }

    /// Reads a folder again, after something in it has changed.
    fn read_again(&mut self, path: &Path) {
        self.read_those(|folder| folder.path == path);
    }

    /// Searches again where this folder is one of those below: nobody watches all of them.
    fn find_again(&mut self, path: &Path) {
        self.read_those(|folder| {
            folder.finding.is_some() && folder.path != path && path.starts_with(&folder.path)
        });
    }

    fn read_those(&mut self, is_one: impl Fn(&Folder) -> bool) {
        let turn = self.turn();
        let mut read = false;
        for folder in self.folders_mut().filter(|folder| is_one(folder)) {
            if matches!(folder.reading, Reading::Early | Reading::Slow) {
                // One look at a time. The one after this will find everything.
                folder.again = true;
            } else {
                folder.turn = turn;
                read = true;
            }
        }
        if read {
            // Windows that search in it ask for something else.
            let mut asks: Vec<Ask> = Vec::new();
            for folder in self.folders_mut().filter(|folder| folder.turn == turn) {
                let ask = folder.read(turn);
                if !asks.contains(&ask) {
                    asks.push(ask);
                }
            }
            for ask in asks {
                self.ask(ask);
            }
        }
    }

    /// Closes a window. Whatever it was asking about doesn't happen.
    pub fn close(&mut self, key: &str) {
        let Some(at) = self.windows.iter().position(|window| window.key == key) else {
            return;
        };
        if key == DESK {
            return;
        }
        match &self.windows[at].what {
            Show::Question(work) => {
                // Nothing is replaced without a word, so closing the question means to leave this one out.
                let work = *work;
                self.answer(work, crate::disk::transfer::Answer::Skip);
                return;
            }
            Show::Progress(work) => {
                if let Some(work) = self.works.get_mut(work) {
                    work.hidden = true;
                }
            }
            _ => {}
        }
        self.windows.remove(at);
        self.frames.remove(key);
        // Questions go with the window they belong to, but work doesn't.
        let children: Vec<String> = self
            .windows
            .iter()
            .filter(|window| window.parent.as_deref() == Some(key))
            .map(|window| window.key.clone())
            .collect();
        for child in children {
            match self.window(&child).map(|window| &window.what) {
                Some(Show::Progress(_) | Show::Question(_)) => {
                    if let Some(window) = self.window_mut(&child) {
                        window.parent = None;
                    }
                }
                _ => self.close(&child),
            }
        }
    }

    /// The window that should come to the front, if there is one. Only once.
    pub fn take_raise(&mut self) -> Option<String> {
        self.raise.take()
    }

    /// Tells the kernel which folders are of interest.
    fn watch(&mut self) {
        let mut wanted: BTreeMap<PathBuf, Closeness> = BTreeMap::new();
        for (_, folder) in self.folders() {
            let inside = folder
                .shown()
                .filter(|entry| entry.folder && entry.link.is_none());
            for entry in inside.take(MOST_COUNTED) {
                wanted
                    .entry(folder.path.join(&entry.name))
                    .or_insert(Closeness::Count);
            }
        }
        for (_, folder) in self.folders() {
            wanted.insert(folder.path.clone(), Closeness::Whole);
        }
        for window in &self.windows {
            for folder in self.shown_branches(&window.key) {
                wanted.entry(folder.clone()).or_insert(Closeness::Count);
            }
        }
        let trash = self
            .windows
            .iter()
            .any(|window| matches!(window.what, Show::Trash(_)));
        if trash {
            wanted.insert(
                self.home.path().join(".local/share/Trash/files"),
                Closeness::Count,
            );
        }
        for folder in self.watched_for_desk() {
            wanted.entry(folder).or_insert(Closeness::Count);
        }
        let wanted: Vec<_> = wanted.into_iter().collect();
        if wanted != self.watched {
            self.watched.clone_from(&wanted);
            self.ask(Ask::Watch(wanted));
        }
    }

    /// Watches everything anew, because another folder may be at the same path now.
    fn watch_anew(&mut self) {
        self.watched.clear();
    }

    // What the owner does in a folder's window.

    /// Selects these files, and nothing else.
    pub fn select(&mut self, key: &str, names: impl IntoIterator<Item = OsString>) {
        let mut names: Vec<OsString> = names.into_iter().collect();
        if key == DESK {
            names = self.select_fixed(names);
        }
        match self.window_mut(key).map(|window| &mut window.what) {
            Some(Show::Folder(folder)) => {
                folder.select_next.clear();
                folder.select(names);
            }
            Some(Show::Computer(selected)) => *selected = places(names),
            Some(Show::Trash(list)) => list.selected = places(names),
            Some(Show::Cleared(list)) => list.selected = places(names),
            Some(Show::OpenWith(question)) => {
                question.chosen = places(names).first().copied();
            }
            Some(Show::Properties(_)) => {
                if let Some(first) = places(names).first() {
                    self.select_version(key, *first);
                }
            }
            _ => {}
        }
    }

    /// Opens one thing in a folder, or one of its windows' rows.
    pub fn open(&mut self, key: &str, name: &OsStr) {
        self.select(key, [name.to_owned()]);
        self.open_chosen(key);
    }

    fn open_chosen(&mut self, key: &str) {
        if key == DESK {
            self.open_fixed();
        }
        let Some(folder) = self.folder(key) else {
            return;
        };
        let chosen: Vec<(PathBuf, bool, bool, Option<PathBuf>)> = folder
            .chosen()
            .iter()
            .map(|entry| {
                (
                    folder.path.join(&entry.name),
                    entry.folder,
                    entry.link.is_some(),
                    entry.link.clone().filter(|_| entry.broken),
                )
            })
            .collect();
        // A folder opens in the same window, and several open in windows of their own.
        let here = key != DESK && chosen.len() == 1;
        for (path, is_folder, is_link, nowhere) in chosen {
            if let Some(to) = nowhere {
                self.leads_nowhere(&path, &to);
                continue;
            }
            match (is_folder, is_link) {
                (true, false) if here => self.go(key, Place::Folder(path)),
                (true, false) => self.open_folder(&path),
                (true, true) => {
                    if here {
                        self.wanted_in.insert(path.clone(), key.to_owned());
                    }
                    self.ask(Ask::Follow(path));
                }
                (false, true) => self.ask(Ask::Follow(path)),
                (false, false) => self.ask(Ask::Open(path)),
            }
        }
    }

    /// The middle button on something: a folder opens in a window of its own, and nothing else happens.
    pub fn open_beside(&mut self, key: &str, name: &OsStr) {
        let fixed = self.fixed().into_iter();
        let mut fixed = fixed.filter(|fixed| key == DESK && name == fixed.key().as_str());
        if let Some(fixed) = fixed.next() {
            match (self.folder_of(&fixed.thing), fixed.thing) {
                (Some(folder), _) => self.new_window(Place::Folder(folder), None),
                (None, Thing::Doma) => self.new_window(Place::Computer, None),
                (None, Thing::Trash) => self.new_window(Place::Trash, None),
                (None, Thing::Drive(id)) => self.open_drive(&id),
                (None, _) => {}
            }
            return;
        }
        let entry = self.folder(key).and_then(|folder| {
            let entry = folder.entry(name).filter(|entry| entry.folder)?;
            Some((folder.path.join(name), entry.link.is_some()))
        });
        match entry {
            Some((link, true)) => self.ask(Ask::Follow(link)),
            Some((path, false)) => {
                let like = Some(key).filter(|key| *key != DESK);
                self.new_window(Place::Folder(path), like);
            }
            None => {}
        }
    }

    /// The same in the tree and in the computer.
    pub fn open_node_beside(&mut self, key: &str, node: &Node) {
        match node {
            Node::Place(place) => self.new_window(place.clone(), Some(key)),
            Node::Drive(id) => self.open_drive(id),
        }
    }

    /// The selected folders open in windows of their own. Without one, the place of the window does.
    fn open_in_new_window(&mut self, key: &str) {
        let mut wanted: Vec<Place> = match self.window(key).map(|window| &window.what) {
            Some(Show::Folder(folder)) => {
                let folders = folder.chosen().into_iter().filter(|entry| entry.folder);
                folders
                    .map(|entry| Place::Folder(folder.path.join(&entry.name)))
                    .collect()
            }
            Some(Show::Computer(_)) => {
                let folder = self
                    .chosen_disk(key)
                    .and_then(|drive| drive.mounted.clone());
                folder.map(Place::Folder).into_iter().collect()
            }
            _ => Vec::new(),
        };
        if wanted.is_empty() {
            wanted.extend(self.place(key));
        }
        for place in wanted {
            self.new_window(place, Some(key));
        }
    }

    /// The paths of what is selected in a folder's window.
    fn chosen(&self, key: &str) -> Vec<PathBuf> {
        let Some(folder) = self.folder(key) else {
            return Vec::new();
        };
        folder
            .chosen()
            .iter()
            .map(|entry| folder.path.join(&entry.name))
            .collect()
    }

    /// The same paths as the profile writes them.
    fn chosen_short(&self, key: &str) -> Vec<String> {
        self.chosen(key)
            .iter()
            .filter_map(|path| self.home.short(path))
            .collect()
    }

    /// Something was clicked, or chosen in a menu. `id` names the control.
    pub fn click(&mut self, key: &str, id: &str) {
        let Some(window) = self.window(key) else {
            return;
        };
        match &window.what {
            Show::Folder(_) => {
                if key != DESK || !self.click_desk(id) {
                    self.click_folder(key, id);
                }
            }
            Show::Computer(_) => self.click_computer(key, id),
            Show::Trash(_) => self.click_trash(key, id),
            Show::Cleared(_) => self.click_cleared(key, id),
            Show::Choose(_) => self.click_choose(key, id),
            Show::OpenWith(_) => self.click_open_with(key, id),
            Show::Properties(_) => self.click_properties(key, id),
            Show::Right(_) => self.click_right(key, id),
            // Its view hands over what it means.
            Show::Pick(_) => {}
            Show::Include(_) => self.click_include(key, id),
            Show::Alert(_) => self.click_alert(key, id),
            Show::Unlock(_) => self.click_unlock(key, id),
            Show::Progress(work) => {
                let work = *work;
                match id {
                    "work.stop" => self.stop(work),
                    _ => self.close(key),
                }
            }
            Show::Question(work) => {
                let work = *work;
                self.click_question(work, id);
            }
        }
    }

    /// What every window with a place can do. False if it is about what is in it.
    fn click_frame(&mut self, key: &str, id: &str) -> bool {
        match id {
            "explorer.back" | "explorer.go.back" => self.step(key, 1, true),
            "explorer.forward" | "explorer.go.forward" => self.step(key, 1, false),
            "explorer.up" | "explorer.go.up" => self.go_up(key),
            "explorer.home" | "explorer.go.home" => {
                self.go(key, Place::Folder(self.home.path().to_owned()));
            }
            "explorer.address.go" | "explorer.address" => self.go_to_address(key),
            "explorer.folders" | "explorer.view.folders" => {
                let tree = !self.frame(key).tree || self.frame(key).search.is_some();
                self.show_tree(key, tree);
            }
            "explorer.tree-pane.close" => self.show_tree(key, false),
            "explorer.search" | "explorer.go.search" => self.open_search(key),
            "explorer.search.close" => self.close_search(key),
            "explorer.search.start" | "explorer.search.words" => self.start_search(key),
            "explorer.trash" => self.go(key, Place::Trash),
            "explorer.cleared-away" => self.go(key, Place::Cleared),
            "explorer.storage" => self.ask(Ask::Settings("storage".into())),
            "explorer.about" => self.ask(Ask::About),
            "explorer.undo" | "explorer.undo-last" => self.undo_last(key),
            "explorer.open-in-new-window" => self.open_in_new_window(key),
            "explorer.close" => self.close(key),
            _ => {
                if let Some(place) = id.strip_prefix("explorer.to.") {
                    if let Some(place) = self.place_named(place) {
                        self.go(key, place);
                    }
                } else if let Some(count) = id.strip_prefix("explorer.back.") {
                    self.step(key, count.parse().unwrap_or(0), true);
                } else if let Some(drive) = id.strip_prefix("explorer.eject.") {
                    self.eject(drive);
                } else {
                    return false;
                }
            }
        }
        true
    }

    fn click_folder(&mut self, key: &str, id: &str) {
        if self.click_frame(key, id) {
            return;
        }
        match id {
            "explorer.new-folder" | "explorer.new-file" => {
                if let Some(folder) = self.folder(key).map(|folder| folder.path.clone()) {
                    self.new_item = Some((key.to_owned(), PathBuf::new()));
                    self.ask(match id {
                        "explorer.new-file" => Ask::NewFile(folder),
                        _ => Ask::NewFolder(folder),
                    });
                }
            }
            "explorer.open" => self.open_chosen(key),
            "explorer.open-its-folder" => self.open_its_folder(key),
            "explorer.try-again" => {
                self.ask_again_what_is_kept();
                if let Some(path) = self.folder(key).map(|folder| folder.path.clone()) {
                    self.read_again(&path);
                }
            }
            "explorer.open-in-terminal" => self.open_terminal(key),
            "explorer.rename" => self.start_rename(key),
            "explorer.duplicate" => self.duplicate(key),
            "explorer.create-shortcut" => {
                if let Some(folder) = self.folder(key).filter(|folder| folder.finding.is_none()) {
                    self.ask(Ask::Shortcuts {
                        parent: key.into(),
                        into: folder.path.clone(),
                        paths: self.chosen(key),
                    });
                }
            }
            "explorer.move-to-trash" | "explorer.delete" => self.trash_chosen(key),
            "explorer.erase" => self.ask_to_erase(key),
            "explorer.copy-to" | "explorer.copy-to-folder" => {
                self.choose_folder(key, Bring::Copy);
            }
            "explorer.move-to" | "explorer.move-to-folder" => {
                self.choose_folder(key, Bring::Move);
            }
            "explorer.extract-here" => self.extract_here(key),
            "explorer.extract-to" => self.choose_folder(key, Bring::Extract),
            "explorer.compress" => self.compress(key),
            "explorer.properties" => self.show_properties(key),
            "explorer.cut" => self.take(key, true),
            "explorer.copy" => self.take(key, false),
            "explorer.paste" => self.paste(key),
            "explorer.select-all" => {
                if let Some(folder) = self.folder_mut(key) {
                    let all: Vec<OsString> =
                        folder.shown().map(|entry| entry.name.clone()).collect();
                    folder.select(all);
                }
            }
            "explorer.view.thumbnails" => self.relook(key, |look| look.view = View::Thumbnails),
            "explorer.view.large-icons" => self.relook(key, |look| look.view = View::LargeIcons),
            "explorer.view.small-icons" => self.relook(key, |look| look.view = View::SmallIcons),
            "explorer.view.list" => self.relook(key, |look| look.view = View::List),
            "explorer.view.details" => self.relook(key, |look| look.view = View::Details),
            "explorer.hidden-files" => self.relook(key, |look| look.hidden = !look.hidden),
            "explorer.clean-up" => self.relook(key, |look| look.places.clear()),
            "explorer.sort.name" => self.sort(key, Sort::Name),
            "explorer.sort.after-restart" => self.sort(key, Sort::AfterRestart),
            "explorer.sort.repository" => self.sort(key, Sort::Repository),
            "explorer.sort.size" => self.sort(key, Sort::Size),
            "explorer.sort.type" => self.sort(key, Sort::Type),
            "explorer.sort.changed" => self.sort(key, Sort::Changed),
            "explorer.keep-after-restart" => self.switch_keep(key),
            "explorer.pane.keep" => self.keep(key),
            "explorer.stop-copying" => self.stop_copying(key),
            "explorer.include-in-repo" => self.switch_include(key),
            "explorer.encrypted" => self.switch_encrypted(key),
            "explorer.earlier-versions" => self.show_earlier(key),
            "explorer.open-with.other" => self.choose_app(key, false),
            _ => {
                if let Some(device) = id.strip_prefix("explorer.send-to.") {
                    self.send_chosen(key, device);
                } else if let Some(app) = id.strip_prefix("explorer.open-with.app.") {
                    self.open_chosen_with(key, app);
                } else if let Some(column) = id.strip_prefix("explorer.column.") {
                    self.switch_column(column);
                } else {
                    tracing::warn!("Nobody knows the control {id}.");
                }
            }
        }
    }

    /// Changes how a folder is shown, and remembers it.
    fn relook(&mut self, key: &str, change: impl FnOnce(&mut Look)) {
        let (home, rules) = (self.home.clone(), self.rules.clone());
        let Some(folder) = self.folder_mut(key) else {
            return;
        };
        let hidden = folder.look.hidden;
        change(&mut folder.look);
        folder.arrange(rules.as_ref(), &home);
        let (look, path, hidden) = (
            folder.look.clone(),
            folder.path.clone(),
            hidden != folder.look.hidden,
        );
        let known = Self::look_key(&self.home, key, &path);
        self.preferences.folders.insert(known, look);
        self.preferences_changed = true;
        if hidden {
            self.count(&path);
            self.read_those(|folder| folder.path == path && folder.finding.is_some());
        }
    }

    /// Puts a folder into this order.
    pub fn sort_by(&mut self, key: &str, sort: Sort, backwards: bool) {
        self.relook(key, |look| (look.sort, look.backwards) = (sort, backwards));
    }

    /// Choosing the same order again turns it around.
    fn sort(&mut self, key: &str, sort: Sort) {
        self.relook(key, |look| {
            look.backwards = look.sort == sort && !look.backwards;
            look.sort = sort;
        });
    }

    /// An icon was put somewhere by hand.
    pub fn place_icon(&mut self, key: &str, name: &OsStr, at: (i32, i32)) {
        let Some(name) = name.to_str().map(String::from) else {
            return;
        };
        self.relook(key, |look| {
            look.places.insert(name, at);
        });
    }

    /// A window has another size now, and the next one gets it as well.
    pub fn resized(&mut self, key: &str, size: (f32, f32)) {
        if key != DESK && self.place(key).is_some() {
            self.frame_mut(key).size = Some(size);
            self.habits_mut().size = Some(size);
        }
    }

    fn open_terminal(&mut self, key: &str) {
        let Some(folder) = self.folder(key) else {
            return;
        };
        let place = match folder.chosen().as_slice() {
            [one] if one.folder => folder.path.join(&one.name),
            _ => folder.path.clone(),
        };
        self.ask(Ask::Terminal(place));
    }

    // Drives.

    pub fn drives(&self) -> &[Drive] {
        &self.drives
    }

    /// Shows what is on a drive, and makes its files readable first if they aren't.
    pub fn open_drive(&mut self, id: &str) {
        self.open_drive_in(id, None);
    }

    /// The same in a window that is there.
    pub(super) fn open_drive_in(&mut self, id: &str, key: Option<&str>) {
        let Some(drive) = self.disk(id) else {
            return;
        };
        let (mounted, locked) = (drive.mounted.clone(), drive.locked);
        if let Some(key) = key.filter(|_| mounted.is_none()) {
            self.wanted_in.insert(PathBuf::from(id), key.to_owned());
        }
        match (mounted, key) {
            (Some(place), Some(key)) => self.go(key, Place::Folder(place)),
            (Some(place), None) => self.open_folder(&place),
            (None, _) if locked => self.ask_for_password(
                &self
                    .drives
                    .iter()
                    .find(|drive| drive.id == id)
                    .cloned()
                    .expect("it was there"),
            ),
            (None, _) => self.ask(Ask::Mount(id.to_owned())),
        }
    }

    /// Goes to a folder in the window that asked for this link or drive, or in one of its own.
    fn arrive(&mut self, asked: &Path, folder: PathBuf) {
        match self.wanted_in.remove(asked) {
            Some(key) if self.place(&key).is_some() => self.go(&key, Place::Folder(folder)),
            _ => self.open_folder(&folder),
        }
    }

    pub fn eject(&mut self, id: &str) {
        self.ask(Ask::Eject(id.to_owned()));
    }

    fn drives_changed(&mut self, drives: Vec<Drive>) {
        let gone: Vec<PathBuf> = self
            .drives
            .iter()
            .filter_map(|drive| drive.mounted.clone())
            .filter(|place| {
                !drives
                    .iter()
                    .any(|drive| drive.mounted.as_ref() == Some(place))
            })
            .collect();
        self.change_disks(|files| files.drives = drives);
        for place in gone {
            self.leave_folders_in(&place, &Place::Computer);
        }
        self.disks_changed();
        if self
            .windows
            .iter()
            .any(|window| matches!(window.what, Show::Trash(_)))
        {
            self.ask(Ask::Trash);
        }
    }

    // What the world says.

    /// Takes an answer or a piece of news.
    pub fn news(&mut self, news: News) {
        let fills_disks = matches!(
            news,
            News::Transferred { .. } | News::Erased(_) | News::ErasedCleared(_)
        );
        self.learn(news);
        if fills_disks {
            self.disks_changed();
        }
    }

    fn learn(&mut self, news: News) {
        match news {
            News::Read {
                folder,
                turn,
                result,
            } => self.has_read(&folder, turn, result),
            News::Counted {
                folder,
                turn,
                counts,
            } => {
                for open in self
                    .folders_mut()
                    .filter(|f| f.path == folder && f.turn == turn)
                {
                    let mut counts: HashMap<OsString, Option<u64>> =
                        counts.iter().cloned().collect();
                    for entry in &mut open.entries {
                        if let Some(count) = counts.remove(&entry.name) {
                            entry.items = count;
                        }
                    }
                }
                self.arrange_if(|look| matches!(look.sort, Sort::Size | Sort::Items));
            }
            News::Free { folder, bytes } => {
                let there: Vec<String> = self
                    .folders()
                    .filter(|(_, open)| open.path == folder)
                    .map(|(key, _)| key.to_owned())
                    .collect();
                for key in there {
                    self.frame_mut(&key).free = bytes;
                }
            }
            News::Branch { folder, inside } => self.has_branch(folder, inside),
            News::Folders { turn, names, whole } => self.has_folders(turn, names, whole),
            News::Changed(changes) => {
                for folder in &changes.whole {
                    self.read_again(folder);
                }
                let known = |folder: &&PathBuf| self.branches.contains_key(*folder);
                let branches: Vec<PathBuf> = changes
                    .whole
                    .union(&changes.count)
                    .filter(known)
                    .cloned()
                    .collect();
                for folder in branches {
                    self.ask(Ask::Branch(folder));
                }
                if changes.count.contains(self.home.path()) {
                    self.ask(Ask::Desk);
                }
                for folder in changes.count {
                    if folder.ends_with(".local/share/Trash/files") {
                        self.ask(Ask::Trash);
                    }
                    if let Some(above) = folder.parent()
                        && !changes.whole.contains(above)
                    {
                        self.count(above);
                    }
                }
            }
            News::Followed { link, to } => match to {
                Ok((folder, true)) => self.arrive(&link, folder),
                Ok((file, false)) => self.ask(Ask::Open(file)),
                Err(why) => {
                    let text = format!("{} can't be opened.", name_of(&link));
                    let more = match why {
                        Astray::Link(to) => return self.leads_nowhere(&link, &to),
                        Astray::Nothing => "There is no such folder or file.".into(),
                        Astray::Because(why) => sentence(&why),
                    };
                    self.sorry("Open", text, &more);
                }
            },
            News::Shortcuts { parent, done } => self.shortcuts_created(&parent, done),
            News::NewFolder(result) => match result {
                Ok(path) => self.is_new(undo::Done::NewFolder(path.clone()), path),
                Err(why) => self.sorry(
                    "New folder",
                    "There is no new folder.".into(),
                    &sentence(&why),
                ),
            },
            News::NewFile(result) => match result {
                Ok(path) => self.is_new(undo::Done::NewFile(path.clone()), path),
                Err(why) => self.sorry(
                    "New text file",
                    "There is no new file.".into(),
                    &sentence(&why),
                ),
            },
            News::Desk {
                desktop,
                projects,
                installer,
            } => self.has_seen_desk(desktop, projects, installer),
            News::Renamed { from, to, result } => self.has_renamed(&from, &to, result),
            News::RenamedAll { done, left, back } => self.have_renamed(done, &left, back),
            News::RenameNeedsCopy { from, to } => self.rename_by_copy(from, to),
            News::Progress { work, progress } => self.progressed(work, progress),
            News::Question { work, question } => self.asked(work, question),
            News::Transferred { work, mut done } => {
                self.say_what_is_protected(&mut done);
                self.transferred(work, done);
            }
            News::Devices(devices) => self.devices = devices,
            News::Sent { work, done } => self.has_sent(work, done),
            News::Trash(result) => self.has_read_trash(result),
            News::PutBack(results) => self.has_put_back(results),
            News::Erased(result) => {
                self.did(undo::Done::Final(undo::ERASING));
                self.ask(Ask::Trash);
                if let Err(why) = result {
                    self.sorry(
                        "Trash",
                        "Not everything could be erased.".into(),
                        &sentence(&why),
                    );
                }
            }
            News::Inspected { turn, found } => self.inspected(turn, found),
            News::Measured { turn, facts } => self.measured(turn, facts),
            News::ModelIcon { turn, icon } => {
                if self.model_icon_turn == Some(turn) {
                    self.model_icon = icon;
                }
            }
            News::Openers { turn, found } => self.has_openers(turn, found),
            News::RightsSet(result) => {
                if let Err(why) = result {
                    self.sorry(
                        "Properties",
                        "That can't be changed.".into(),
                        &sentence(&why),
                    );
                    self.sheets_as_they_are();
                }
            }
            News::Opened { path, result } => {
                if let Err(why) = result {
                    self.not_opened(&path, why);
                }
            }
            News::NotStarted { what, why } => {
                self.sorry(
                    &what.clone(),
                    format!("{what} can't be opened."),
                    &sentence(&why),
                );
            }
            News::Setup(result) => self.has_setup(result),
            News::ProfileChanged(keys) => {
                // `profile` says that there is one now, or none any more.
                let concerns = |key: &String| {
                    [
                        "profile",
                        "keep",
                        "files",
                        "storage",
                        "appearance",
                        "open-with",
                    ]
                    .iter()
                    .any(|part| key.split('.').next() == Some(part))
                };
                if keys.is_empty() || keys.iter().any(concerns) {
                    self.ask(Ask::Setup);
                }
            }
            News::StatusChanged => {
                self.status_is_old = true;
                self.look_for_changes();
            }
            News::Status(result) => {
                // Without an answer, the last one counts, and the next question that depends on it asks again.
                self.status_is_old |= result.is_err();
                if let Ok(status) = result {
                    self.uncommitted = status
                        .uncommitted
                        .into_iter()
                        .flat_map(|change| change.files)
                        .collect();
                    self.status_is_old = false;
                    self.changes_known();
                }
            }
            News::Lapsing(folders) => {
                for (folder, lapsing) in folders {
                    if lapsing {
                        self.lapsing.insert(folder);
                    } else {
                        self.lapsing.remove(&folder);
                    }
                }
            }
            News::KeepStarted { folder, job } => self.keep_started(&folder, job),
            News::Job(job) => self.job_changed(job),
            News::StoppedKeeping { folder, result } => self.has_stopped_keeping(&folder, result),
            News::Applied { about, result } => {
                self.ask(Ask::Setup);
                if result.is_err() {
                    self.sheets_as_they_are();
                }
                let copies = self.take_closing(&about);
                if let (Err(why), Some(copies)) = (&result, copies) {
                    self.copies_stayed_open(copies, why);
                } else if let Err(why) = result {
                    self.sorry(
                        &about.clone(),
                        format!("Nothing changed for {about}."),
                        &sentence(&why),
                    );
                }
            }
            News::Versions { turn, result } => self.has_versions(turn, result),
            News::Apps { turn, result } => self.know_apps(turn, result),
            News::RightsChanged => self.rights_changed(),
            News::Protection(state) => self.protection_is(state),
            News::Protected(result) => self.has_protected_it(result),
            News::Using { turn, using } => self.know_who_uses(turn, using),
            News::Programs(apps) => self.know_programs(apps),
            News::LookedAt { window, turn, seen } => self.looked_at(&window, turn, seen),
            News::AppsChanged(result) => self.apps_changed(result),
            News::BroughtBack { path, result } => self.has_brought_back(&path, result),
            News::VersionThere { path, result } => self.has_version(&path, result),
            News::Space { turn, all, free } => self.has_space(turn, all, free),
            News::Full { place, full } => self.has_fullness(place, full),
            News::LocalDisk(disk) => self.change_disks(|files| files.disks.local = disk),
            News::Service(there) => self.service(there),
            News::Cleared(result) => self.has_cleared(result),
            News::BroughtBackCleared(results) => self.has_brought_back_cleared(results),
            News::ErasedCleared(result) => {
                self.did(undo::Done::Final(undo::ERASING));
                self.ask(Ask::Cleared);
                if let Err(why) = result {
                    self.sorry(
                        "Cleared away",
                        "Not everything could be erased.".into(),
                        &sentence(&why),
                    );
                }
            }
            News::Drives(drives) => self.drives_changed(drives),
            News::Mounted { drive, result } => {
                let title = self.drive_title(&drive);
                match result {
                    Ok(place) => {
                        for known in self.drives.iter_mut().filter(|known| known.id == drive) {
                            known.mounted = Some(place.clone());
                        }
                        self.arrive(Path::new(&drive), place);
                    }
                    Err(why) => self.sorry(
                        &title.clone(),
                        format!("{title} can't be opened."),
                        &sentence(&why),
                    ),
                }
            }
            News::Unlocked { drive, result } => self.unlocked(&drive, result),
            News::Ejected { drive, result } => {
                let title = self.drive_title(&drive);
                match result {
                    Ok(()) => {
                        let place = self.drives.iter().find(|known| known.id == drive);
                        if let Some(place) = place.and_then(|drive| drive.mounted.clone()) {
                            self.leave_folders_in(&place, &Place::Computer);
                        }
                    }
                    Err(why) => {
                        let text = format!("Don't take {title} out yet.");
                        self.sorry(&title, text, &sentence(&why));
                    }
                }
            }
            News::Time(token) => match self.waits.remove(&token) {
                Some(Wait::Reading(path, turn)) => {
                    for folder in self
                        .folders_mut()
                        .filter(|f| f.path == path && f.turn == turn)
                    {
                        if folder.reading == Reading::Early {
                            folder.reading = Reading::Slow;
                        }
                    }
                }
                Some(Wait::Work(work)) => self.show_work(work),
                None => {}
            },
        }
    }

    fn drive_title(&self, id: &str) -> String {
        let drive = self.disk(id);
        drive.map_or_else(|| "The drive".into(), Drive::title)
    }

    fn has_read(
        &mut self,
        path: &Path,
        turn: u64,
        result: Result<Vec<crate::disk::read::Entry>, String>,
    ) {
        let (home, rules, leftovers) = (
            self.home.clone(),
            self.rules.clone(),
            self.leftovers.clone(),
        );
        let mut again = false;
        let mut gone = false;
        let mut read = false;
        for folder in self
            .folders_mut()
            .filter(|folder| folder.path == path && folder.turn == turn)
        {
            match &result {
                Ok(entries) => {
                    // Counts take a moment longer. Until then, the old ones are better than none.
                    let counts: HashMap<&OsString, u64> = folder
                        .entries
                        .iter()
                        .filter_map(|e| Some((&e.name, e.items?)))
                        .collect();
                    let mut entries = entries.clone();
                    folder.more = folder.finding.is_some() && entries.len() > MOST_FOUND;
                    if folder.more {
                        entries.truncate(MOST_FOUND);
                    }
                    entries.retain(|entry| {
                        !(entry.folder && leftovers.contains(&folder.path.join(&entry.name)))
                    });
                    for entry in &mut entries {
                        entry.items = entry.items.or_else(|| counts.get(&entry.name).copied());
                    }
                    folder.entries = entries;
                    folder.reading = Reading::Ready;
                    let here: BTreeSet<OsString> =
                        folder.entries.iter().map(|e| e.name.clone()).collect();
                    if folder.select_next.iter().any(|name| here.contains(name)) {
                        folder.selected = std::mem::take(&mut folder.select_next);
                    }
                    folder.selected.retain(|name| here.contains(name));
                    folder.arrange(rules.as_ref(), &home);
                    read = true;
                }
                Err(why) => {
                    gone |= matches!(folder.reading, Reading::Ready) || folder.is_way_out;
                    folder.entries.clear();
                    folder.arrange(rules.as_ref(), &home);
                    folder.reading = Reading::Failed(sentence(why));
                }
            }
            again |= std::mem::take(&mut folder.again);
        }
        if gone
            && result
                .as_ref()
                .is_err_and(|why| why.contains("isn't there any more"))
        {
            // It was open, and somebody has removed it. What is left of the way there shows instead.
            self.leave_folders_in(
                path,
                &Place::Folder(path.parent().unwrap_or(path).to_owned()),
            );
            return;
        }
        if read {
            if result.as_ref().is_ok_and(|entries| {
                entries.iter().any(|entry| {
                    entry.kind == crate::kinds::Kind::Model
                        && crate::kinds::is_3mf(Path::new(&entry.name))
                })
            }) {
                self.look_for_model_icon();
            }
            self.count(path);
            self.look_for_lapsing(path);
            self.name_new_item();
        }
        if again {
            self.read_again(path);
        }
    }

    fn is_new(&mut self, done: undo::Done, path: PathBuf) {
        self.did(done);
        self.appears(&path);
        if let Some((_, new)) = &mut self.new_item {
            *new = path;
        }
    }

    /// A new folder or file shows, so its name turns into a field.
    fn name_new_item(&mut self) {
        let Some((key, new)) = &self.new_item else {
            return;
        };
        if self.chosen(key).as_slice() == std::slice::from_ref(new) {
            let key = key.clone();
            self.new_item = None;
            self.start_rename(&key);
        }
    }

    /// Asks how many things are in the folders of a window.
    fn count(&mut self, path: &Path) {
        let Some((_, folder)) = self.folders().find(|(_, folder)| folder.path == path) else {
            return;
        };
        let folders = folder.shown().filter(|entry| entry.folder);
        let ask = Ask::Count {
            folder: path.to_owned(),
            turn: folder.turn,
            names: folders.map(|entry| entry.name.clone()).collect(),
            hidden: folder.look.hidden,
        };
        if !matches!(&ask, Ask::Count { names, .. } if names.is_empty()) {
            self.ask(ask);
        }
    }

    fn arrange_if(&mut self, wanted: impl Fn(&Look) -> bool) {
        let (home, rules) = (self.home.clone(), self.rules.clone());
        for folder in self.folders_mut().filter(|folder| wanted(&folder.look)) {
            folder.arrange(rules.as_ref(), &home);
        }
    }

    /// Selects something new in the window of its folder, as soon as it shows up there.
    fn appears(&mut self, path: &Path) {
        self.all_appear(std::slice::from_ref(&path.to_owned()));
    }

    fn all_appear(&mut self, paths: &[PathBuf]) {
        let mut folders: BTreeMap<PathBuf, BTreeSet<OsString>> = BTreeMap::new();
        for path in paths {
            if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
                folders
                    .entry(folder.to_owned())
                    .or_default()
                    .insert(name.to_owned());
            }
        }
        for (path, names) in folders {
            for folder in self.folders_mut().filter(|folder| folder.path == path) {
                folder.select_next.clone_from(&names);
            }
            self.read_again(&path);
        }
    }

    /// Something has another path now, and everything that names it follows.
    fn moved(&mut self, from: &Path, to: &Path) {
        self.follows(from, to);
        self.arrange_if(|_| true);
        self.watch_anew();
    }

    /// The same for several, that may have changed places among each other.
    fn all_moved(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        for (at, (from, _)) in pairs.iter().enumerate() {
            self.follows(from, &between(from, at));
        }
        for (at, (from, to)) in pairs.iter().enumerate() {
            self.follows(&between(from, at), to);
        }
        self.arrange_if(|_| true);
        self.watch_anew();
    }

    fn follows(&mut self, from: &Path, to: &Path) {
        for window in self.windows.iter_mut().filter(|window| window.key != DESK) {
            if let Show::Folder(folder) = &mut window.what
                && let Some(new) = follow(&folder.path, from, to)
            {
                folder.path = new;
            }
        }
        self.sheets_follow(from, to);
        if let Some(clip) = &mut self.clip {
            for path in &mut clip.paths {
                if let Some(new) = follow(path, from, to) {
                    *path = new;
                }
            }
        }
        for frame in self.frames.values_mut() {
            let steps = frame.back.iter_mut().chain(&mut frame.forward);
            for place in steps.map(|step| &mut step.place) {
                if let Place::Folder(folder) = place
                    && let Some(new) = follow(folder, from, to)
                {
                    *folder = new;
                }
            }
            frame.open = std::mem::take(&mut frame.open)
                .into_iter()
                .map(|place| match &place {
                    Place::Folder(folder) => follow(folder, from, to).map_or(place, Place::Folder),
                    _ => place,
                })
                .collect();
        }
        self.branches.retain(|folder, _| !is_in(folder, from));
        self.preferences_changed |= self
            .preferences
            .moved(&self.home.key(from), &self.home.key(to));
        // An icon keeps its place under its new name.
        if let (Some(old), Some(new)) = (
            from.file_name().and_then(OsStr::to_str).map(String::from),
            to.file_name().and_then(OsStr::to_str).map(String::from),
        ) && from.parent() == to.parent()
        {
            if let Some(parent) = to.parent() {
                let mut keys = vec![self.home.key(parent)];
                if parent == self.home.path().join("Desktop") {
                    keys.push(Self::look_key(&self.home, DESK, parent));
                }
                for key in keys {
                    if let Some(look) = self.preferences.folders.get_mut(&key)
                        && let Some(place) = look.places.remove(&old)
                    {
                        look.places.insert(new.clone(), place);
                        self.preferences_changed = true;
                    }
                }
            }
            for folder in self
                .folders_mut()
                .filter(|folder| Some(&*folder.path) == to.parent())
            {
                if let Some(place) = folder.look.places.remove(&old) {
                    folder.look.places.insert(new.clone(), place);
                }
            }
        }
    }

    /// Whether something survives a restart, and whether it is in the repository.
    pub fn state(&self, path: &Path) -> (Lasting, Repo) {
        self.state_of(path)
    }

    /// The kind of something that is in an open folder, and whether it is temporary.
    pub fn kind_of(&self, path: &Path) -> (crate::kinds::Kind, bool) {
        let entry = self
            .folders()
            .filter(|(_, folder)| Some(&*folder.path) == path.parent())
            .find_map(|(_, folder)| folder.entry(path.file_name()?));
        let kind = entry.map_or(crate::kinds::Kind::Other, |entry| entry.kind);
        (kind, self.state_of(path).0.is_temporary())
    }

    fn state_of(&self, path: &Path) -> (Lasting, Repo) {
        match (&self.rules, self.home.short(path)) {
            (Some(rules), Some(short)) => (rules.lasting(&short), rules.repo(&short)),
            (None, Some(_)) => (Lasting::Unknown, Repo::No),
            _ => (Lasting::Elsewhere, Repo::No),
        }
    }

    fn has_setup(&mut self, result: Result<Box<doma_profile::Setup>, String>) {
        match result {
            Ok(setup) => {
                self.wallpaper = Some(setup.appearance.shown());
                self.rules = Some(Rules::of(&setup));
                self.unknown = None;
                if self.open_with.as_ref() != Some(&setup.open_with) {
                    self.open_with = Some(setup.open_with);
                    self.look_for_openers_again();
                    if self.model_icon_turn.is_some() {
                        self.look_for_model_icon();
                    }
                }
                self.rules_changed();
                let unchecked = std::mem::take(&mut self.unchecked);
                self.copies_stay_closed(unchecked);
            }
            Err(why) => {
                // What was true a moment ago is still the best guess. Only without one, nobody knows.
                if self.rules.is_none() {
                    self.unknown = Some(sentence(&why));
                }
                // Whoever has no profile yet has chosen no picture either, and gets the one that comes with Doma.
                self.wallpaper.get_or_insert_default();
            }
        }
        self.arrange_if(|_| true);
        let paths: Vec<PathBuf> = self
            .folders()
            .map(|(_, folder)| folder.path.clone())
            .collect();
        for path in paths {
            self.look_for_lapsing(&path);
        }
    }

    // For the view.

    /// What a folder window's rows depend on.
    pub fn row(&self, folder: &Folder, entry: &crate::disk::read::Entry, now: &Now) -> Row {
        folder.row(
            entry,
            &Around {
                now,
                home: &self.home,
                keeping: &|short| self.keeping.get(short).map(Keeping::percent),
                cut: &|path| {
                    self.clip
                        .as_ref()
                        .is_some_and(|clip| clip.cut && clip.paths.iter().any(|p| p == path))
                },
            },
        )
    }

    /// What the pane beside the files says about what is kept.
    pub fn persistence(&self, folder: &Folder) -> Persistence {
        folder.persistence(self)
    }

    /// What is on its way to being kept, for a sentence: `Copying the files, 37%`.
    pub(super) fn keeping_at(&self, path: &Path) -> Option<&Keeping> {
        self.keeping.get(&self.home.short(path)?)
    }

    pub(super) fn why_unknown(&self) -> Option<&str> {
        self.unknown.as_deref()
    }

    pub(super) fn is_lapsing(&self, path: &Path) -> bool {
        let short = self.home.short(path);
        short.is_some_and(|short| self.lapsing.contains(&short))
    }
}

/// A path that nothing has, for a moment in which several change their names.
fn between(path: &Path, at: usize) -> PathBuf {
    path.with_file_name(format!("{}{at}", crate::disk::UNFINISHED))
}

/// The rows that names such as `3` stand for.
fn places(names: impl IntoIterator<Item = OsString>) -> BTreeSet<usize> {
    names
        .into_iter()
        .filter_map(|name| name.to_str()?.parse().ok())
        .collect()
}

/// What an address such as `smb://server/share` begins with.
fn scheme(address: &str) -> Option<&str> {
    let (scheme, _) = address.split_once("://")?;
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "+-.".contains(letter);
    let is_one = scheme.starts_with(|first: char| first.is_ascii_alphabetic());
    (is_one && scheme.chars().all(is_plain)).then_some(scheme)
}

/// Turns the end of a sentence into a sentence of its own: `the disk is full` becomes `The disk is full.`
fn sentence(why: &str) -> String {
    let why = why.trim();
    let mut letters = why.chars();
    let mut text: String = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => return String::new(),
    };
    if !text.ends_with(['.', '!', '?', ':']) {
        text.push('.');
    }
    text
}
