//! What apps are called and what they look like, for the pages about what they may do. The permission service has a name and an icon
//! for most of them. The desktop files know the others.

use doma_permission_windows::words;
use doma_permissions::{App, From};
use doma_taskbar::installed::Places;
use doma_taskbar::model::apps::{Catalog, Icon};
use doma_taskbar::pictures::{Pictures, read_all};
use doma_toolkit::{Fit, Picture, View, icon, image};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The desktop files of the system. The session manager starts these apps without a room, whatever they are allowed.
const SYSTEM: &str = "/run/current-system/sw/share/applications";

/// What was found on the disk.
pub struct Found {
    installed: Option<Catalog>,
    icons: Vec<(String, Icon)>,
    pictures: Vec<(PathBuf, Option<Picture>)>,
    of_the_system: Vec<String>,
}

pub struct Faces {
    places: Places,
    system: Option<PathBuf>,
    installed: Option<Catalog>,
    /// By the ID of the app.
    icons: BTreeMap<String, Icon>,
    pictures: Pictures,
    of_the_system: BTreeSet<String>,
}

impl Faces {
    pub fn new(places: Places) -> Faces {
        Faces {
            places,
            system: None,
            installed: None,
            icons: BTreeMap::new(),
            pictures: Pictures::default(),
            of_the_system: BTreeSet::new(),
        }
    }

    /// The apps of this computer.
    pub fn from_env() -> Faces {
        Faces::new(Places::from_environment(|name| std::env::var_os(name))).with_system(SYSTEM)
    }

    /// `folder` has the desktop files of the system.
    pub fn with_system(mut self, folder: impl Into<PathBuf>) -> Faces {
        self.system = Some(folder.into());
        self
    }

    pub fn places(&self) -> &Places {
        &self.places
    }

    /// Reads what isn't known about these apps, on another thread. `None` if all of it is.
    pub fn look_for(&mut self, apps: &[App]) -> Option<impl FnOnce() -> Found + Send + use<>> {
        // Those that an app starts are apps, too.
        let programs = apps.iter().flat_map(|app| &app.programs);
        let programs = programs
            .filter(|line| line.from == From::YourApps && !self.icons.contains_key(&line.program))
            .map(|line| (line.program.clone(), String::new()));
        let mut unknown: Vec<(String, String)> = apps
            .iter()
            .filter(|app| !self.icons.contains_key(&app.app))
            .map(|app| (app.app.clone(), app.icon.clone()))
            .chain(programs)
            .collect();
        // One that is in both lists keeps the icon that the service knows.
        unknown.sort_by(|a, b| (&a.0, b.1.len()).cmp(&(&b.0, a.1.len())));
        unknown.dedup_by(|a, b| a.0 == b.0);
        if unknown.is_empty() && self.installed.is_some() {
            return None;
        }
        // Nobody else begins.
        for (app, _) in &unknown {
            self.icons.insert(app.clone(), Icon::look("app"));
        }
        let (places, known) = (self.places.clone(), self.installed.clone());
        let system = self.system.clone();
        Some(move || {
            let installed = known.unwrap_or_else(|| places.read());
            let is_of_the_system = |app: &String| {
                let folder = system.as_ref();
                folder.is_some_and(|folder| folder.join(format!("{app}.desktop")).exists())
            };
            let names = unknown.iter().map(|(app, _)| app.clone());
            let of_the_system = names.filter(is_of_the_system).collect();
            let icons: Vec<(String, Icon)> = unknown
                .into_iter()
                .map(|(app, icon)| {
                    let icon = icon_of(&places, &installed, &app, &icon);
                    (app, icon)
                })
                .collect();
            let files = icons.iter().filter_map(|(_, icon)| match icon {
                Icon::File(file) => Some(file.clone()),
                Icon::Look(_) => None,
            });
            Found {
                pictures: read_all(files.collect()),
                installed: Some(installed),
                icons,
                of_the_system,
            }
        })
    }

    pub fn learn(&mut self, found: Found) {
        self.installed = found.installed.or(self.installed.take());
        self.icons.extend(found.icons);
        self.pictures.learn(found.pictures);
        self.of_the_system.extend(found.of_the_system);
    }

    /// Whether this app is a part of the system, such as Steam. Then it never gets a room.
    pub fn is_of_the_system(&self, app: &str) -> bool {
        self.of_the_system.contains(app)
    }

    pub fn name(&self, app: &App) -> String {
        let known = || {
            let installed = self.installed.as_ref()?;
            let found = installed.installed().find(|known| known.id == app.app)?;
            Some(words::plain(&found.name))
        };
        match app.name.trim() {
            "" => known().unwrap_or_else(|| words::app(app)),
            _ => words::app(app),
        }
    }

    /// The same for an app that a program is named after: `Firefox` for `firefox`.
    pub fn name_of(&self, id: &str) -> Option<String> {
        let known = self.installed.as_ref()?;
        let app = known.installed().find(|known| known.id == id)?;
        Some(words::plain(&app.name))
    }

    pub fn show(&self, app: &str, size: f32) -> View {
        match self.icons.get(app) {
            Some(Icon::Look(name)) => icon(name.as_str(), size),
            Some(Icon::File(file)) => match self.pictures.get(file) {
                Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
                None => icon("app", size),
            },
            None => icon("app", size),
        }
    }

    /// An icon of the look for the title of a window.
    pub fn title(&self, app: &str) -> String {
        match self.icons.get(app) {
            Some(Icon::Look(name)) => name.clone(),
            _ => "app".into(),
        }
    }

    /// The apps that somebody else has made and that are installed: ID, name and icon.
    pub fn installed(&self) -> impl Iterator<Item = App> + '_ {
        let all = self.installed.iter().flat_map(Catalog::installed);
        all.map(|app| App {
            app: app.id.clone(),
            name: words::plain(&app.name),
            ..App::default()
        })
    }
}

/// The icon that the service names, or that of the desktop file. Icons of the look go first, as on the taskbar.
fn icon_of(places: &Places, installed: &Catalog, app: &str, named: &str) -> Icon {
    let of_the_look = |name: &str| {
        let last = name
            .rsplit(['.', '/'])
            .next()
            .unwrap_or(name)
            .to_lowercase();
        let known = doma_look::icon_names().find(|icon| *icon == last);
        known.map(Icon::look)
    };
    let is_path = Path::new(named).is_absolute();
    Catalog::own(app)
        .map(|own| own.icon)
        .or_else(|| of_the_look(app))
        .or_else(|| of_the_look(named).filter(|_| !is_path))
        .or_else(|| {
            let known = installed.installed().find(|known| known.id == app);
            known.map(|known| known.icon.clone())
        })
        .or_else(|| places.icon(named, None).map(Icon::File))
        .unwrap_or_else(|| Icon::look("app"))
}
