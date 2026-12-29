//! The folders below **Programs** in the Start menu, and which app is in which one.

use super::apps::{App, Catalog};
use doma_profile::{Change, Computers};
use std::collections::BTreeMap;

/// Where Doma's own apps are.
pub const SYSTEM: &str = "System apps";

/// A folder that Doma makes by itself, for apps of the same kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Accessories,
    Development,
    Games,
    Graphics,
    Internet,
    Office,
    Sound,
}

/// The [categories](https://specifications.freedesktop.org/menu-spec/latest/category-registry.html) of desktop files. Most
/// apps name several, and the first one here counts: a shop for games is also on the internet, and an editor for programs is
/// also a tool.
const KINDS: [(&str, Group); 11] = [
    ("Game", Group::Games),
    ("Development", Group::Development),
    ("Office", Group::Office),
    ("Graphics", Group::Graphics),
    ("AudioVideo", Group::Sound),
    ("Audio", Group::Sound),
    ("Video", Group::Sound),
    ("Network", Group::Internet),
    ("System", Group::Accessories),
    ("Settings", Group::Accessories),
    ("Utility", Group::Accessories),
];

impl Group {
    /// By the line `Categories` of a desktop file, such as `Network;WebBrowser;`.
    pub fn of(categories: &str) -> Option<Group> {
        let has = |wanted: &str| categories.split(';').any(|name| name.trim() == wanted);
        let kind = KINDS.iter().find(|(name, _)| has(name));
        kind.map(|(_, group)| *group)
    }

    pub fn name(self) -> &'static str {
        match self {
            Group::Accessories => "Accessories",
            Group::Development => "Development",
            Group::Games => "Games",
            Group::Graphics => "Graphics",
            Group::Internet => "Internet",
            Group::Office => "Office",
            Group::Sound => "Sound and video",
        }
    }
}

/// Where the owner has put apps, by their IDs: `Work/Drawing`, or empty for no folder. Doma sorts the others. It is the
/// setting `start-menu` of the profile.
pub type Places = BTreeMap<String, String>;

/// What is in one of the menus: first the folders, then the apps, both by name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Folder {
    /// `Work/Drawing`. Empty for **Programs** itself.
    pub path: String,
    pub folders: Vec<Folder>,
    pub apps: Vec<App>,
    /// Doma has put something into it, so its name isn't the owner's to change.
    pub by_doma: bool,
}

/// Capitals make no difference in names.
fn same(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// `Drawing` for `Work/Drawing` in `Work`. Empty for the folder itself, and `None` for everything that isn't in there.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let mut rest = path;
    for name in folder.split('/') {
        let (first, more) = rest.split_once('/').unwrap_or((rest, ""));
        if !same(first, name) {
            return None;
        }
        rest = more;
    }
    Some(rest)
}

impl Folder {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    /// The paths of all folders in here, each before those in it.
    pub fn paths(&self) -> Vec<String> {
        let each = self.folders.iter();
        each.flat_map(|folder| std::iter::once(folder.path.clone()).chain(folder.paths()))
            .collect()
    }

    /// Puts an app into the folder with this path, seen from here, and makes that if it isn't there.
    fn put(&mut self, path: &str, app: App, by_doma: bool) {
        self.by_doma |= by_doma;
        let (name, rest) = path.split_once('/').unwrap_or((path, ""));
        if name.is_empty() {
            self.apps.push(app);
            return;
        }
        let there = |folder: &Folder| same(folder.name(), name);
        let at = self.folders.iter().position(there).unwrap_or_else(|| {
            self.folders.push(Folder {
                path: match self.path.as_str() {
                    "" => name.to_owned(),
                    above => format!("{above}/{name}"),
                },
                ..Folder::default()
            });
            self.folders.len() - 1
        });
        self.folders[at].put(rest, app, by_doma);
    }

    fn sort(&mut self) {
        self.folders
            .sort_by_cached_key(|folder| folder.name().to_lowercase());
        self.apps
            .sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        self.folders.iter_mut().for_each(Folder::sort);
    }
}

/// Everything below **Programs**.
pub fn arrange(catalog: &Catalog, places: &Places) -> Folder {
    let mut all = Folder::default();
    let mut by_doma = Vec::new();
    for app in Catalog::own_apps().chain(catalog.installed().cloned()) {
        match places.get(&app.id) {
            Some(place) => all.put(place, app, false),
            None => by_doma.push(app),
        }
    }
    let chosen = all.paths();
    for app in &by_doma {
        let is_own = Catalog::own(&app.id).is_some();
        let folder = match app.group {
            None if is_own => SYSTEM,
            // Everybody looks for a game under Games, also if it is the only one.
            Some(group) if is_own => group.name(),
            Some(group) => {
                let name = group.name();
                let like = by_doma.iter().filter(|other| other.group == app.group);
                // A folder with a single app in it is only one more step on the way to it.
                let several = like.count() > 1 || chosen.iter().any(|path| same(path, name));
                if several { name } else { "" }
            }
            None => "",
        };
        all.put(folder, app.clone(), true);
    }
    all.sort();
    all
}

/// Puts an app into a folder, into none if it is empty, or with `None` where Doma has it.
pub fn place(app: &str, folder: Option<&str>) -> Change {
    let key = format!("start-menu.{app}");
    let computers = Computers::All;
    match folder {
        Some(folder) => Change::Set {
            key,
            value: folder.into(),
            computers,
        },
        None => Change::Unset { key, computers },
    }
}

/// Gives a folder another path. Everything in it goes along, also apps that only another computer has.
fn moved(places: &Places, from: &str, to: &str) -> Vec<Change> {
    let inside = places
        .iter()
        .filter_map(|(app, path)| Some((app, below(path, from)?)));
    let changes = inside.map(|(app, rest)| match rest {
        "" => place(app, Some(to)),
        rest => place(app, Some(&format!("{to}/{rest}"))),
    });
    changes.collect()
}

/// Takes a folder away. Its apps are where Doma has them again.
pub fn removed(places: &Places, folder: &str) -> Vec<Change> {
    let inside = places.iter();
    let inside = inside.filter(|(_, path)| below(path, folder).is_some());
    inside.map(|(app, _)| place(app, None)).collect()
}

/// What gets a name in the small dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// A new folder, for this app.
    NewFor(String),
    /// The folder with this path.
    Folder(String),
}

/// The dialog that asks for the name of a folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Naming {
    pub what: Named,
    pub name: String,
    /// The folder that a new one goes into. Empty for **Programs** itself.
    pub within: String,
    /// The folders that can have another one in them.
    pub others: Vec<String>,
}

/// So many menus fit beside each other, and so many letters into one. The profile takes no more, either.
const DEEPEST: usize = 3;
const LONGEST: usize = 40;

impl Naming {
    pub fn new(what: Named, all: &Folder) -> Naming {
        let (name, within) = match &what {
            Named::NewFor(_) => (String::new(), String::new()),
            Named::Folder(path) => {
                let (within, name) = path.rsplit_once('/').unwrap_or(("", path));
                (name.to_owned(), within.to_owned())
            }
        };
        let mut others = all.paths();
        others.retain(|path| path.split('/').count() < DEEPEST);
        Naming {
            what,
            name,
            within,
            others,
        }
    }

    /// Where the folder will be. `None` as long as this is no name.
    fn path(&self) -> Option<String> {
        let name = super::plain(&self.name, usize::MAX);
        let fits = !name.is_empty() && !name.contains('/') && name.chars().count() <= LONGEST;
        fits.then(|| match self.within.as_str() {
            "" => name,
            within => format!("{within}/{name}"),
        })
    }

    pub fn is_ready(&self) -> bool {
        self.path().is_some()
    }

    /// What **OK** changes in the profile.
    pub fn changes(&self, places: &Places) -> Vec<Change> {
        match (&self.what, self.path()) {
            (_, None) => Vec::new(),
            (Named::NewFor(app), Some(path)) => vec![place(app, Some(&path))],
            (Named::Folder(from), Some(to)) if *from == to => Vec::new(),
            (Named::Folder(from), Some(to)) => moved(places, from, &to),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::apps::Icon;

    #[test]
    fn an_app_is_where_somebody_would_look_for_it() {
        for (categories, folder) in [
            ("Network;WebBrowser;", Some(Group::Internet)),
            ("Network;FileTransfer;Game;", Some(Group::Games)),
            (
                "Utility;TextEditor;Development;IDE;",
                Some(Group::Development),
            ),
            ("Qt;KDE;Graphics;Office;Viewer;", Some(Group::Office)),
            ("AudioVideo;Audio;Video;Player;TV;", Some(Group::Sound)),
            ("System;TerminalEmulator;", Some(Group::Accessories)),
            ("Utility;Security;Qt", Some(Group::Accessories)),
            ("Science;Math;", None),
            ("GameTool;X-Game;", None),
            ("", None),
        ] {
            assert_eq!(Group::of(categories), folder, "{categories}");
        }
    }

    fn app(name: &str, group: Option<Group>) -> App {
        App {
            id: name.to_lowercase(),
            name: name.into(),
            icon: Icon::look("app"),
            class: None,
            hidden: false,
            kind: None,
            group,
        }
    }

    /// `Work/Drawing: Krita`, one line for each folder that has apps in it.
    fn lines(folder: &Folder) -> Vec<String> {
        let names: Vec<&str> = folder.apps.iter().map(|app| app.name.as_str()).collect();
        let own = (!names.is_empty()).then(|| format!("{}: {}", folder.path, names.join(", ")));
        let below = folder.folders.iter().flat_map(lines);
        own.into_iter().chain(below).collect()
    }

    #[test]
    fn a_game_of_doma_is_among_the_games() {
        let alone = arrange(&Catalog::default(), &Places::new());
        assert_eq!(lines(&alone)[0], "Games: Minesweeper, Solitaire");
        let chess = vec![app("Chess", Some(Group::Games))];
        let both = arrange(&Catalog::new(chess), &Places::new());
        assert_eq!(lines(&both)[0], "Games: Chess, Minesweeper, Solitaire");
    }

    #[test]
    fn a_folder_has_two_apps_at_least() {
        let mut helper = app("Helper", Some(Group::Internet));
        helper.hidden = true;
        let catalog = Catalog::new(vec![
            app("Steam", Some(Group::Games)),
            app("chess", Some(Group::Games)),
            app("Firefox", Some(Group::Internet)),
            helper,
            app("Maxima", None),
        ]);
        let all = lines(&arrange(&catalog, &Places::new()));
        assert_eq!(
            all[..2],
            [
                ": Firefox, Maxima",
                "Games: chess, Minesweeper, Solitaire, Steam"
            ]
        );
        assert!(
            all[2].starts_with("System apps: Build Monitor, Calculator, "),
            "{all:?}"
        );
        assert_eq!(all.len(), 3);
    }

    fn places(all: &[(&str, &str)]) -> Places {
        let all = all.iter();
        all.map(|(app, path)| ((*app).into(), (*path).into()))
            .collect()
    }

    #[test]
    fn an_app_is_where_its_owner_has_put_it() {
        let catalog = Catalog::new(vec![
            app("Steam", Some(Group::Games)),
            app("Chess", Some(Group::Games)),
            app("Krita", Some(Group::Graphics)),
            app("Blender", Some(Group::Graphics)),
            app("Firefox", Some(Group::Internet)),
        ]);
        let own = places(&[
            ("krita", "Work/Drawing"),
            ("blender", "work"),
            ("chess", ""),
            ("history", "Work"),
            ("minesweeper", "Work"),
            ("solitaire", "Work"),
            // Somebody wants it in a folder, even alone, and another one that is like it comes along.
            ("firefox", "Internet"),
            ("gone", "Nowhere"),
        ]);
        let menu = arrange(&catalog, &own);
        let all = lines(&menu);
        assert_eq!(all[..2], [": Chess, Steam", "Internet: Firefox"]);
        assert!(!all[2].contains("History"), "{all:?}");
        let work = "work: blender, history, minesweeper, solitaire";
        assert_eq!(all[3].to_lowercase(), work);
        assert_eq!(all[4].to_lowercase(), "work/drawing: krita");
        assert_eq!(all.len(), 5);
        let by_doma: Vec<bool> = menu.folders.iter().map(|folder| folder.by_doma).collect();
        assert_eq!(by_doma, [false, true, false]);
        assert_eq!(menu.paths().len(), 4);
    }

    #[test]
    fn a_folder_goes_along_with_everything_in_it() {
        let own = places(&[
            ("blender", "Work"),
            ("krita", "work/Drawing"),
            ("steam", "Workshop"),
            ("chess", ""),
        ]);
        let mut naming = Naming::new(Named::Folder("Work".into()), &Folder::default());
        assert_eq!((naming.name.as_str(), naming.within.as_str()), ("Work", ""));
        assert!(naming.changes(&own).is_empty(), "nothing is different yet");
        naming.name = " Studio ".into();
        assert_eq!(
            naming.changes(&own),
            [
                place("blender", Some("Studio")),
                place("krita", Some("Studio/Drawing")),
            ]
        );
        assert_eq!(
            removed(&own, "Work"),
            [place("blender", None), place("krita", None)]
        );
        let mut naming = Naming::new(Named::NewFor("chess".into()), &Folder::default());
        for (name, ready) in [("", false), ("  ", false), ("a/b", false), ("Play", true)] {
            naming.name = name.into();
            assert_eq!(naming.is_ready(), ready, "{name:?}");
        }
        naming.within = "Work".into();
        assert_eq!(naming.changes(&own), [place("chess", Some("Work/Play"))]);
    }
}
