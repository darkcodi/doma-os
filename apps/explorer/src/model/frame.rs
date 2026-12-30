//! What a window remembers besides what it shows: the way it came, the tree of folders, the address, and a name that is
//! being typed. The window stays the same while it goes from one place to the next.

use super::*;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// The place with the disks and drives in it.
pub const COMPUTER: &str = "My Computer";

/// Steps back that a window remembers.
const MOST_STEPS: usize = 50;

/// Where a window can be.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    /// The computer itself, with the disks and drives in it.
    Computer,
    Folder(PathBuf),
    Trash,
    /// What was cleared away at the last restarts.
    Cleared,
}

/// Something in the tree of folders, or in the computer: a place, or a drive that nobody has opened yet.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Node {
    Place(Place),
    Drive(String),
}

/// A place on the way, and what was selected there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub place: Place,
    pub(super) selected: Vec<OsString>,
}

/// The pane that searches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// What is in the field.
    pub words: String,
}

/// What a window remembers besides what it shows.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub(super) back: Vec<Step>,
    pub(super) forward: Vec<Step>,
    /// The tree of folders shows, instead of words about the selection.
    pub tree: bool,
    pub(super) open: BTreeSet<Place>,
    pub search: Option<Search>,
    /// What somebody has typed into the address, until the window goes there.
    pub address: Option<String>,
    /// What fits that so far.
    pub(super) guess: Option<super::guess::Guess>,
    /// The item that gets another name.
    pub renaming: Option<Rename>,
    /// In logical pixels.
    pub size: Option<(f32, f32)>,
    /// Bytes that are free where it is.
    pub free: Option<u64>,
}

impl Frame {
    /// The places behind, the nearest first.
    pub fn behind(&self) -> impl Iterator<Item = &Step> {
        self.back.iter().rev()
    }

    pub fn ahead(&self) -> impl Iterator<Item = &Step> {
        self.forward.iter().rev()
    }
}

/// How the columns are and what else counts for every window, from one start to the next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Habits {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tree: bool,
    /// Of a new window, in logical pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<(f32, f32)>,
    /// The widths of the columns, as the toolkit writes them.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub columns: serde_json::Value,
    /// Which columns show, by their names, where that isn't as usual.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub columns_chosen: BTreeMap<String, bool>,
    /// A double-click on an archive extracts it, and doesn't ask any more.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub extracts: bool,
    /// My Computer has columns.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disks_as_details: bool,
    /// The widths of those columns.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub disk_columns: serde_json::Value,
}

impl Explorer {
    /// What a window remembers.
    pub fn frame(&self, key: &str) -> &Frame {
        static NONE: LazyLock<Frame> = LazyLock::new(Frame::default);
        self.frames.get(key).unwrap_or(&NONE)
    }

    pub(super) fn frame_mut(&mut self, key: &str) -> &mut Frame {
        self.frames.entry(key.to_owned()).or_default()
    }

    pub fn habits(&self) -> &Habits {
        &self.preferences.habits
    }

    pub(super) fn habits_mut(&mut self) -> &mut Habits {
        self.preferences_changed = true;
        &mut self.preferences.habits
    }

    /// Somebody has pulled at the columns of a window.
    pub fn set_columns(&mut self, key: &str, columns: serde_json::Value) {
        match self.window(key).map(|window| &window.what) {
            Some(Show::Folder(_)) => self.habits_mut().columns = columns,
            Some(Show::Computer(_)) => self.habits_mut().disk_columns = columns,
            _ => {}
        }
    }

    /// The name that is being typed in a window, or on the desktop.
    pub fn renaming(&self, key: &str) -> Option<&Rename> {
        self.frames.get(key)?.renaming.as_ref()
    }

    /// Where a window is. `None` for questions and the like.
    pub fn place(&self, key: &str) -> Option<Place> {
        self.window(key).and_then(Window::place)
    }

    /// The name of a place, for the title of a window. A drive has the one its owner gave it.
    pub fn name_of_place(&self, place: &Place) -> String {
        match place {
            Place::Computer => COMPUTER.into(),
            Place::Trash => "Trash".into(),
            Place::Cleared => "Cleared away".into(),
            Place::Folder(folder) => match self.disk_mounted_at(folder) {
                Some(drive) => drive.title(),
                // In a Doma that runs from a drive, this one is in memory.
                None if folder.parent().is_none() => "System".into(),
                None => self.home.title(folder),
            },
        }
    }

    pub fn icon_of_place(&self, place: &Place) -> &'static str {
        match place {
            Place::Computer => "computer",
            Place::Trash if self.has_trash() => "trash-full",
            Place::Trash => "trash",
            Place::Cleared => "recent",
            Place::Folder(folder) => match self.disk_mounted_at(folder) {
                Some(drive) => drive.icon,
                None => self.home.icon(folder),
            },
        }
    }

    /// What stands in the address.
    pub fn address_of(&self, place: &Place) -> String {
        match place {
            Place::Folder(folder) => crate::home::shown(folder.as_os_str()),
            place => self.name_of_place(place),
        }
    }

    pub fn name_of_node(&self, node: &Node) -> String {
        match node {
            Node::Place(place) => self.name_of_place(place),
            Node::Drive(id) => self.drive_title(id),
        }
    }

    pub fn icon_of_node(&self, node: &Node) -> &'static str {
        match node {
            Node::Place(place) => self.icon_of_place(place),
            Node::Drive(id) => self.disk(id).map_or("storage", |drive| drive.icon),
        }
    }

    /// Whether what is there goes with the next restart.
    pub fn is_temporary_node(&self, node: &Node) -> bool {
        match node {
            Node::Place(Place::Folder(folder)) => {
                !self.home.is_home(folder) && self.state_of(folder).0.is_temporary()
            }
            _ => false,
        }
    }

    /// Something in Doma's texts that names a place: `:trash`, `~/Projects`, `/etc`.
    pub(super) fn place_named(&self, name: &str) -> Option<Place> {
        Some(match name {
            ":doma" => Place::Computer,
            ":trash" => Place::Trash,
            ":cleared" => Place::Cleared,
            name => Place::Folder(self.home.long(name)?),
        })
    }

    /// The way back from [`Explorer::place_named`].
    pub fn key_of_place(&self, place: &Place) -> String {
        match place {
            Place::Computer => ":doma".into(),
            Place::Trash => ":trash".into(),
            Place::Cleared => ":cleared".into(),
            Place::Folder(folder) => self.home.key(folder),
        }
    }

    // Going somewhere.

    /// Shows a place, in the window that is there already or in a new one.
    pub fn open_place(&mut self, place: Place) {
        self.ask_again_what_is_kept();
        // One that searches shows something else.
        let there = |window: &Window| {
            let searches = matches!(&window.what, Show::Folder(folder) if folder.finding.is_some());
            window.key != DESK && !searches && window.place().as_ref() == Some(&place)
        };
        if let Some(at) = self.windows.iter().position(there) {
            let window = self.windows.remove(at);
            self.raise = Some(window.key.clone());
            self.windows.push(window);
            self.read_place(&place);
            return;
        }
        self.new_window(place, None);
    }

    /// Opens another window, which looks like the one it was opened from.
    pub(super) fn new_window(&mut self, place: Place, from: Option<&str>) {
        let key = self.key_of_place(&place);
        self.new_window_as(key.trim_start_matches(':'), place, from);
    }

    /// `key` is what the compositor knows it by. The window keeps it, wherever it goes.
    pub(super) fn new_window_as(&mut self, key: &str, place: Place, from: Option<&str>) {
        let mut key = key.to_owned();
        // Another window is there already, or one that has gone elsewhere since.
        while self.window(&key).is_some() {
            key.push('\'');
        }
        let look = from.and_then(|key| Some(self.folder(key)?.look.clone()));
        let tree = from.map_or(self.habits().tree, |key| self.frame(key).tree);
        self.frames.insert(
            key.clone(),
            Frame {
                tree,
                size: self.habits().size,
                ..Frame::default()
            },
        );
        self.windows.push(Window {
            key: key.clone(),
            parent: None,
            what: Show::Computer(BTreeSet::new()),
        });
        self.show(&key, place, Vec::new(), look);
    }

    /// The window goes to another place, and can come back.
    pub fn go(&mut self, key: &str, place: Place) {
        let Some(step) = self.step_here(key) else {
            return self.open_place(place);
        };
        self.forget_address(key);
        if step.place == place {
            self.read_place(&place);
            return;
        }
        let frame = self.frame_mut(key);
        frame.forward.clear();
        frame.back.push(step);
        if frame.back.len() > MOST_STEPS {
            frame.back.remove(0);
        }
        let look = self.folder(key).map(|folder| folder.look.clone());
        self.show(key, place, Vec::new(), look);
    }

    fn step_here(&self, key: &str) -> Option<Step> {
        let window = self.window(key).filter(|_| key != DESK)?;
        let rows = |rows: &BTreeSet<usize>| rows.iter().map(|row| row.to_string().into()).collect();
        Some(Step {
            place: window.place()?,
            selected: match &window.what {
                Show::Folder(folder) => folder.selected.iter().cloned().collect(),
                Show::Computer(selected) => rows(selected),
                _ => Vec::new(),
            },
        })
    }

    /// Goes back this many steps, or forward.
    pub(super) fn step(&mut self, key: &str, count: usize, back: bool) {
        let Some(here) = self.step_here(key) else {
            return;
        };
        let look = self.folder(key).map(|folder| folder.look.clone());
        let frame = self.frame_mut(key);
        let (from, to) = match back {
            true => (&mut frame.back, &mut frame.forward),
            false => (&mut frame.forward, &mut frame.back),
        };
        if count == 0 || count > from.len() {
            return;
        }
        to.push(here);
        for _ in 1..count {
            to.extend(from.pop());
        }
        if let Some(there) = from.pop() {
            self.forget_address(key);
            self.show(key, there.place, there.selected, look);
        }
    }

    /// The place that holds this one.
    pub fn above(&self, place: &Place) -> Option<Place> {
        match place {
            Place::Computer => None,
            Place::Trash | Place::Cleared => Some(Place::Computer),
            Place::Folder(folder) if self.home.is_home(folder) => Some(Place::Computer),
            Place::Folder(folder) if self.disk_mounted_at(folder).is_some() => {
                Some(Place::Computer)
            }
            Place::Folder(folder) => Some(match folder.parent() {
                Some(above) => Place::Folder(above.to_owned()),
                None => Place::Computer,
            }),
        }
    }

    /// Goes to the folder above, and shows where you came from.
    pub(super) fn go_up(&mut self, key: &str) {
        let Some(from) = self.place(key) else { return };
        let Some(above) = self.above(&from) else {
            return;
        };
        self.go(key, above);
        let row = self
            .in_computer()
            .iter()
            .position(|node| *node == Node::Place(from.clone()));
        match (self.window_mut(key).map(|window| &mut window.what), &from) {
            (Some(Show::Folder(folder)), Place::Folder(from)) => {
                folder.select_next = from.file_name().map(OsStr::to_owned).into_iter().collect();
            }
            (Some(Show::Computer(selected)), _) => *selected = row.into_iter().collect(),
            _ => {}
        }
    }

    /// Puts a place into a window. Everything that belonged to the last one goes.
    fn show(&mut self, key: &str, place: Place, selected: Vec<OsString>, look: Option<Look>) {
        self.ask_again_what_is_kept();
        let turn = self.turn();
        let what = match &place {
            Place::Folder(path) => {
                let look = self
                    .preferences
                    .folders
                    .get(&self.home.key(path))
                    .cloned()
                    .unwrap_or_else(|| {
                        let before = self.folder(key).map(|folder| folder.path.clone());
                        let first = Look::first(&self.home, path);
                        // A folder that nobody has changed looks like the one before. Only the way into Pictures and out of it
                        // begins anew.
                        let is_picture_folder = self.home.is_picture_folder(path);
                        let goes_on = |look: &&Look| match &before {
                            Some(before) => {
                                self.home.is_picture_folder(before) == is_picture_folder
                            }
                            // A new window.
                            None => !is_picture_folder && look.view != View::Thumbnails,
                        };
                        Look {
                            view: look
                                .as_ref()
                                .filter(goes_on)
                                .map_or(first.view, |look| look.view),
                            hidden: look.is_some_and(|look| look.hidden),
                            ..first
                        }
                    });
                let mut folder =
                    Folder::new(path.clone(), look, turn, self.rules.as_ref(), &self.home);
                folder.select_next = selected.into_iter().collect();
                Show::Folder(Box::new(folder))
            }
            Place::Computer => Show::Computer(places(selected)),
            // What is known already shows at once.
            Place::Trash => Show::Trash(TrashList {
                items: self.trash.clone().map(Ok),
                ..TrashList::default()
            }),
            Place::Cleared => Show::Cleared(ClearedList::default()),
        };
        // On the same drive, the number stays until there is a new one.
        let same_drive = match (&place, self.place(key)) {
            (Place::Folder(new), Some(Place::Folder(old))) => {
                self.drive_at(new) == self.drive_at(&old)
            }
            _ => false,
        };
        let frame = self.frame_mut(key);
        if !same_drive {
            frame.free = None;
        }
        frame.renaming = None;
        frame.search = None;
        // The way to it is open in the tree, unless somebody has closed the tree at the top.
        let mut above = Some(place.clone());
        while let Some(at) = above {
            above = self.above(&at);
            self.frame_mut(key).open.insert(at);
        }
        if let Some(window) = self.window_mut(key) {
            window.what = what;
        }
        match place {
            Place::Folder(folder) => {
                self.ask(Ask::Read {
                    folder: folder.clone(),
                    turn,
                });
                self.wait_for_reading(folder, turn);
            }
            place => self.read_place(&place),
        }
        self.look_into_branches(key);
    }

    pub(super) fn wait_for_reading(&mut self, folder: PathBuf, turn: u64) {
        let token = self.turn();
        self.waits.insert(token, Wait::Reading(folder, turn));
        self.ask(Ask::Wait { ms: SLOW, token });
    }

    /// Reads a place again that nobody watches.
    fn read_place(&mut self, place: &Place) {
        match place {
            Place::Trash => self.ask(Ask::Trash),
            Place::Cleared => self.ask(Ask::Cleared),
            Place::Computer => self.look_at_disks(),
            Place::Folder(_) => {}
        }
    }

    /// A folder is gone, and with it everything in it. Windows that were there go to what is left.
    pub(super) fn leave_folders_in(&mut self, path: &Path, to: &Place) {
        let gone = |place: &Place| matches!(place, Place::Folder(folder) if is_in(folder, path));
        for frame in self.frames.values_mut() {
            frame.back.retain(|step| !gone(&step.place));
            frame.forward.retain(|step| !gone(&step.place));
            frame.open.retain(|place| !gone(place));
        }
        self.branches.retain(|folder, _| !is_in(folder, path));
        let keys: Vec<String> = self
            .windows
            .iter()
            .filter(|window| window.key != DESK && window.place().is_some_and(|place| gone(&place)))
            .map(|window| window.key.clone())
            .collect();
        for key in keys {
            let look = self.folder(&key).map(|folder| folder.look.clone());
            self.show(&key, to.clone(), Vec::new(), look);
            if let Some(folder) = self.folder_mut(&key) {
                folder.is_way_out = true;
            }
        }
    }

    // The address.

    /// Goes where somebody has typed.
    pub(super) fn go_to_address(&mut self, key: &str) {
        let Some(typed) = self.frame(key).address.clone() else {
            return;
        };
        let typed = typed.trim();
        self.frame_mut(key).guess = None;
        if let Some(page) = super::guess::web_page(typed) {
            self.forget_address(key);
            self.ask(Ask::Browse(page));
            return;
        }
        if !typed.starts_with("file://") && self.is_strange("Address", typed) {
            return;
        }
        let known = self
            .places_with_names()
            .find(|place| self.name_of_place(place).eq_ignore_ascii_case(typed))
            // What it was called at first.
            .or_else(|| {
                typed
                    .eq_ignore_ascii_case("Doma")
                    .then_some(Place::Computer)
            });
        let path = typed
            .starts_with("file://")
            .then(|| from_address(typed))
            .or_else(|| self.home.long(typed))
            .or_else(|| {
                // A name without a slash is something in the folder that shows.
                let inside = !typed.is_empty() && !typed.split('/').any(|part| part == "..");
                let folder = self.folder(key).filter(|_| inside)?;
                Some(folder.path.join(typed))
            });
        match (known, path) {
            (Some(place), _) => self.go(key, place),
            (None, Some(path)) => {
                self.wanted_in.insert(path.clone(), key.to_owned());
                self.ask(Ask::Follow(path));
            }
            (None, None) => self.sorry(
                "Address",
                format!("{typed} can't be opened."),
                "It isn't the name of a file or folder.",
            ),
        }
    }

    /// Says so if this is an address of a kind that isn't about files.
    pub(super) fn is_strange(&mut self, title: &str, address: &str) -> bool {
        let Some(scheme) = scheme(address) else {
            return false;
        };
        self.sorry(
            title,
            format!("{address} can't be opened."),
            &format!("Explorer doesn't open addresses that begin with {scheme}://."),
        );
        true
    }

    /// The address says again where the window is.
    pub fn forget_address(&mut self, key: &str) {
        let frame = self.frame_mut(key);
        frame.address = None;
        frame.guess = None;
    }

    /// The places that the arrow in the address offers.
    pub fn places_to_go(&self, key: &str) -> Vec<Place> {
        let mut ways = vec![Place::Computer, Place::Folder(self.home.path().to_owned())];
        let mut way = Vec::new();
        let mut at = self.place(key);
        while let Some(place) = at {
            at = self.above(&place);
            way.push(place);
        }
        way.reverse();
        ways.extend(way);
        ways.extend(self.open_disks().into_iter().map(Place::Folder));
        ways.push(Place::Trash);
        let mut seen = BTreeSet::new();
        ways.retain(|place| seen.insert(place.clone()));
        ways
    }

    /// The places that go by a name instead of a path.
    pub(super) fn places_with_names(&self) -> impl Iterator<Item = Place> {
        let home = Place::Folder(self.home.path().to_owned());
        let always = [Place::Computer, home, Place::Trash, Place::Cleared];
        let disks = self.open_disks().into_iter().map(Place::Folder);
        always.into_iter().chain(disks)
    }

    // The tree of folders.

    /// The tops of the tree, as in Windows 2000.
    pub fn tree_tops(&self) -> [Node; 3] {
        let home = Place::Folder(self.home.path().to_owned());
        [home, Place::Computer, Place::Trash].map(Node::Place)
    }

    /// What is in something in the tree, or `None` if there is nothing to open.
    pub fn in_node(&self, node: &Node) -> Option<Vec<Node>> {
        let Node::Place(place) = node else {
            return None;
        };
        let folder = match place {
            Place::Computer => return Some(self.in_computer()),
            Place::Folder(folder) => folder,
            Place::Trash | Place::Cleared => return None,
        };
        let inside = self.branches.get(folder);
        if let Some(inside) = inside {
            let folders = inside.iter().map(|(name, _)| folder.join(name));
            let folders: Vec<Node> = folders
                .map(|path| Node::Place(Place::Folder(path)))
                .collect();
            return Some(folders).filter(|folders| !folders.is_empty());
        }
        // Nobody has looked into it yet. The folder above knows whether there is something.
        let above = folder.parent().and_then(|above| self.branches.get(above));
        let known = above.and_then(|above| {
            let own = folder.file_name()?;
            above.iter().find(|(name, _)| name == own)
        });
        known.is_none_or(|(_, more)| *more).then(Vec::new)
    }

    pub fn is_open_node(&self, key: &str, node: &Node) -> bool {
        matches!(node, Node::Place(place) if self.frame(key).open.contains(place))
    }

    /// The box beside a folder in the tree was clicked.
    pub fn open_node(&mut self, key: &str, node: &Node, open: bool) {
        let Node::Place(place) = node else { return };
        let frame = self.frame_mut(key);
        match open {
            true => frame.open.insert(place.clone()),
            false => frame.open.remove(place),
        };
        self.look_into_branches(key);
    }

    /// Something in the tree or in the computer was chosen.
    pub fn go_to_node(&mut self, key: &str, node: &Node) {
        match node {
            Node::Place(place) => self.go(key, place.clone()),
            Node::Drive(id) => self.open_drive_in(id, Some(key)),
        }
    }

    pub(super) fn show_tree(&mut self, key: &str, tree: bool) {
        let frame = self.frame_mut(key);
        frame.tree = tree;
        self.close_search(key);
        self.habits_mut().tree = tree;
        self.look_into_branches(key);
    }

    /// Asks what is in the open folders of the tree, if nobody knows yet.
    pub(super) fn look_into_branches(&mut self, key: &str) {
        if self.frame(key).tree {
            self.look_for_local_disk();
        }
        let new: Vec<PathBuf> = self
            .shown_branches(key)
            .filter(|folder| !self.branches.contains_key(*folder))
            .cloned()
            .collect();
        for folder in new {
            self.ask(Ask::Branch(folder));
        }
    }

    pub(super) fn shown_branches(&self, key: &str) -> impl Iterator<Item = &PathBuf> {
        let frame = self.frame(key);
        let open = frame.open.iter().filter(|_| frame.tree);
        open.filter_map(|place| match place {
            Place::Folder(folder) => Some(folder),
            _ => None,
        })
    }

    pub(super) fn has_branch(&mut self, folder: PathBuf, inside: Vec<(OsString, bool)>) {
        self.branches.insert(folder, inside);
    }

    // Searching.

    pub(super) fn open_search(&mut self, key: &str) {
        if self.frame(key).search.is_some() {
            return self.close_search(key);
        }
        if self.folder(key).is_none() {
            self.go(key, Place::Folder(self.home.path().to_owned()));
        }
        self.frame_mut(key).search = Some(Search::default());
    }

    pub(super) fn close_search(&mut self, key: &str) {
        if self.frame_mut(key).search.take().is_none() {
            return;
        }
        self.look_for(key, None);
    }

    /// Looks for files in the folder of a window and in everything below it.
    pub(super) fn start_search(&mut self, key: &str) {
        let search = self.frame(key).search.as_ref();
        let words = search.map(|search| search.words.trim().to_owned());
        self.look_for(key, words.filter(|words| !words.is_empty()));
    }

    fn look_for(&mut self, key: &str, words: Option<String>) {
        let turn = self.turn();
        let Some(folder) = self.folder_mut(key) else {
            return;
        };
        if words.is_none() && folder.finding.is_none() {
            return;
        }
        folder.finding = words;
        folder.turn = turn;
        folder.again = false;
        folder.entries.clear();
        folder.selected.clear();
        folder.items.clear();
        folder.reading = Reading::Early;
        let (ask, path) = (folder.read(turn), folder.path.clone());
        self.ask(ask);
        self.wait_for_reading(path, turn);
    }
}

impl Window {
    /// Where it is. `None` for questions and the like.
    pub fn place(&self) -> Option<Place> {
        match &self.what {
            Show::Folder(folder) => Some(Place::Folder(folder.path.clone())),
            Show::Computer(_) => Some(Place::Computer),
            Show::Trash(_) => Some(Place::Trash),
            Show::Cleared(_) => Some(Place::Cleared),
            _ => None,
        }
    }
}
