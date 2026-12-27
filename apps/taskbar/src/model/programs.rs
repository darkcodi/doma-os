//! The folders below **Programs** in the Start menu, and which app is in which one.

use super::apps::{App, Catalog};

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

/// What is in one of the menus: first the folders, then the apps, both by name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Folder {
    /// `Work/Drawing`. Empty for **Programs** itself.
    pub path: String,
    pub folders: Vec<Folder>,
    pub apps: Vec<App>,
}

impl Folder {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    /// Puts an app into the folder with this path, seen from here, and makes that if it isn't there.
    fn put(&mut self, path: &str, app: App) {
        let (name, rest) = path.split_once('/').unwrap_or((path, ""));
        if name.is_empty() {
            self.apps.push(app);
            return;
        }
        let same = |folder: &Folder| folder.name().to_lowercase() == name.to_lowercase();
        let at = self.folders.iter().position(same).unwrap_or_else(|| {
            self.folders.push(Folder {
                path: match self.path.as_str() {
                    "" => name.to_owned(),
                    above => format!("{above}/{name}"),
                },
                ..Folder::default()
            });
            self.folders.len() - 1
        });
        self.folders[at].put(rest, app);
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
pub fn arrange(catalog: &Catalog) -> Folder {
    let mut all = Folder::default();
    for app in Catalog::own_apps() {
        all.put(SYSTEM, app);
    }
    for app in catalog.installed() {
        let like = |other: &&App| other.group == app.group;
        // A folder with a single app in it is only one more step on the way to it.
        let group = app
            .group
            .filter(|_| catalog.installed().filter(like).count() > 1);
        all.put(group.map_or("", Group::name), app.clone());
    }
    all.sort();
    all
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
        let all = lines(&arrange(&catalog));
        assert_eq!(all[..2], [": Firefox, Maxima", "Games: chess, Steam"]);
        assert!(all[2].starts_with("System apps: About Doma, "), "{all:?}");
        assert_eq!(all.len(), 3);
    }
}
