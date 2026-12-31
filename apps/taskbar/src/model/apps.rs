//! Which apps there are, and what a window's app is called.

use super::programs::Group;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// A picture for an app.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Icon {
    /// One of the icons that come with the look, by name.
    Look(String),
    /// The app's own.
    File(PathBuf),
}

impl Icon {
    pub fn look(name: &str) -> Icon {
        Icon::Look(name.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// What `Open` takes: the short name of one of Doma's apps, or the ID of a desktop file.
    pub id: String,
    pub name: String,
    pub icon: Icon,
    /// What its windows call themselves, where that isn't `id`.
    pub class: Option<String>,
    /// Not in the menu, such as a helper that only opens addresses. Its windows still get their name from it.
    pub hidden: bool,
    pub kind: Option<Kind>,
    /// What it is for. Several apps of a group have a folder in the Start menu.
    pub group: Option<Group>,
}

/// What an app is, as far as the taskbar has a place for one of its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Browser,
}

/// Doma's own apps: short name, name and icon.
const OWN: [(&str, &str, &str); 28] = [
    ("explorer", "Doma Explorer", "explorer"),
    ("software", "Software", "software"),
    ("settings", "Control Panel", "settings"),
    ("search", "Search", "search"),
    ("history", "History", "history"),
    ("updates", "Doma Update", "updates"),
    ("builds", "Build Monitor", "builds"),
    ("mail", "Mail", "mail"),
    ("keys", "Doma Keys", "key"),
    ("calculator", "Calculator", "calculator"),
    ("notepad", "Notepad", "editor"),
    ("paint", "Paint", "paint"),
    ("terminal", "Terminal", "terminal"),
    ("viewer", "Picture Viewer", "viewer"),
    ("snipping", "Snipping Tool", "cut"),
    ("about", "System Properties", "computer"),
    ("changes", "Your changes", "changes"),
    ("devices", "Device Manager", "devices"),
    ("loose-keys", "Keys in your files", "key-file"),
    ("events", "Event Viewer", "events"),
    ("printers", "Printers", "print"),
    ("services", "Services", "services"),
    ("minesweeper", "Minesweeper", "minesweeper"),
    ("solitaire", "Solitaire", "solitaire"),
    ("tasks", "Task Manager", "tasks"),
    ("known-holes", "Known holes", "shield-warning"),
    ("welcome", "Welcome to Doma", "doma"),
    ("installer", "Install Doma", "installer"),
];
/// Those that nobody opens from a menu: they come by themselves, or when there is something to do for them.
const BY_THEMSELVES: [&str; 4] = ["known-holes", "loose-keys", "welcome", "installer"];

/// Those that aren't a part of the system. People look for them where all other games are.
const GAMES: [&str; 2] = ["minesweeper", "solitaire"];

/// Every app that can be opened.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Catalog {
    installed: Vec<App>,
    /// Doma runs from a drive or from memory, and can be installed from there.
    on_a_drive: bool,
    /// Those whose program isn't where their entry says, by ID.
    without_program: BTreeSet<String>,
}

impl Catalog {
    pub fn new(mut installed: Vec<App>) -> Catalog {
        installed.retain(|app| !OWN.iter().any(|own| own.0 == app.id));
        installed.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        Catalog {
            installed,
            on_a_drive: false,
            without_program: BTreeSet::new(),
        }
    }

    pub fn without_program(mut self, ids: impl IntoIterator<Item = String>) -> Catalog {
        self.without_program.extend(ids);
        self
    }

    /// Whether **Open in Explorer** can show the program of this app.
    pub fn has_program(&self, id: &str) -> bool {
        !self.without_program.contains(id)
    }

    pub fn on_a_drive(self, on_a_drive: bool) -> Catalog {
        Catalog { on_a_drive, ..self }
    }

    /// The installer, where there is something to install.
    pub fn installer(&self) -> Option<App> {
        self.on_a_drive.then(|| self.find("installer")).flatten()
    }

    /// Doma's own app of this name.
    pub fn own(name: &str) -> Option<App> {
        let own = OWN.iter().find(|own| own.0 == name)?;
        Some(own_app(*own))
    }

    /// All of Doma's own apps that a menu can have.
    pub fn own_apps() -> impl Iterator<Item = App> {
        let apps = OWN.iter().filter(|own| !BY_THEMSELVES.contains(&own.0));
        apps.map(|own| own_app(*own))
    }

    /// What a small icon beside the Start menu opens: Explorer, a browser and a terminal.
    pub fn quick(&self) -> Vec<App> {
        // Firefox if it is there, and otherwise the first that says it is one.
        let usual = self.installed().find(|app| app.id.contains("firefox"));
        let same = || self.installed().find(|app| app.kind == Some(Kind::Browser));
        // Firefox has an icon that everybody knows. The globe stands for any other.
        let globe = |app: &App| App {
            icon: Icon::look("browser"),
            ..app.clone()
        };
        let browser = usual.cloned().or_else(|| same().map(globe));
        Catalog::own("explorer")
            .into_iter()
            .chain(browser)
            .chain(Catalog::own("terminal"))
            .collect()
    }

    /// What has been installed, by name.
    pub fn installed(&self) -> impl Iterator<Item = &App> {
        self.installed.iter().filter(|app| !app.hidden)
    }

    /// Finds an app by the name it has in the profile, or by the ID of its desktop file.
    pub fn find(&self, name: &str) -> Option<App> {
        if let Some(own) = Catalog::own(name) {
            return Some(own);
        }
        let wanted = name.to_lowercase();
        let last = |id: &str| id.rsplit('.').next().unwrap_or(id).to_lowercase();
        let by = |test: &dyn Fn(&App) -> bool| self.installed.iter().find(|app| test(app)).cloned();
        by(&|app| app.id == name)
            .or_else(|| by(&|app| app.id.to_lowercase() == wanted))
            .or_else(|| {
                by(&|app| {
                    app.class
                        .as_ref()
                        .is_some_and(|c| c.to_lowercase() == wanted)
                })
            })
            .or_else(|| by(&|app| last(&app.id) == wanted))
    }

    /// The app that a window belongs to. An app nobody has heard of is called by the last part of its ID.
    pub fn of_window(&self, id: &str) -> App {
        self.find(id).unwrap_or_else(|| {
            let plain = super::plain(id, 100);
            let last = plain.rsplit(['.', '/']).find(|part| !part.is_empty());
            // The compositor draws this one in the title as well.
            let known = last.map(str::to_lowercase);
            let known = doma_look::icon_names().find(|icon| known.as_deref() == Some(icon));
            App {
                id: id.to_owned(),
                name: last.map_or_else(|| "App".to_owned(), capital),
                icon: Icon::look(known.unwrap_or("app")),
                class: None,
                hidden: true,
                kind: None,
                group: None,
            }
        })
    }

    /// What to call the app with this name in the profile, whether it is installed yet or not.
    pub fn name_of(&self, name: &str) -> String {
        self.find(name)
            .map_or_else(|| capital(&super::plain(name, 100)), |app| app.name)
    }
}

fn own_app((id, name, icon): (&str, &str, &str)) -> App {
    App {
        id: id.into(),
        name: name.into(),
        icon: Icon::look(icon),
        class: None,
        hidden: false,
        kind: None,
        group: GAMES.contains(&id).then_some(Group::Games),
    }
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> App {
        App {
            id: id.into(),
            name: name.into(),
            icon: Icon::look("app"),
            class: None,
            hidden: false,
            kind: None,
            group: None,
        }
    }

    #[test]
    fn a_window_is_called_like_its_app() {
        let mut gimp = app("gimp", "GIMP");
        gimp.class = Some("Gimp-3.0".into());
        let catalog = Catalog::new(vec![gimp, app("org.mozilla.Thunderbird", "Thunderbird")]);
        let name = |id: &str| catalog.of_window(id).name;
        assert_eq!(name("explorer"), "Doma Explorer");
        assert_eq!(name("GIMP"), "GIMP");
        assert_eq!(name("gimp-3.0"), "GIMP");
        assert_eq!(name("thunderbird"), "Thunderbird");
        assert_eq!(name("org.example.player"), "Player");
        let icon = |id: &str| catalog.of_window(id).icon;
        assert_eq!(icon("org.mozilla.firefox"), Icon::look("firefox"));
        assert_eq!(icon("org.example.player"), Icon::look("app"));
        assert_eq!(name("éditeur"), "Éditeur");
        assert_eq!(name(""), "App");
        assert_eq!(name("..."), "App");
        assert_eq!(catalog.name_of("blender"), "Blender");
    }

    #[test]
    fn the_menu_is_sorted_by_name_and_leaves_out_helpers() {
        let mut helper = app("a-helper", "A helper");
        helper.hidden = true;
        let catalog = Catalog::new(vec![
            app("foot", "terminal"),
            helper,
            app("firefox", "Firefox"),
            // Nothing that is installed takes the place of one of Doma's own.
            app("explorer", "Other files"),
        ]);
        let names: Vec<_> = catalog.installed().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "terminal"]);
    }

    #[test]
    fn beside_the_menu_are_a_browser_and_a_terminal() {
        let of = |id: &str, kind| App {
            kind: Some(kind),
            ..app(id, id)
        };
        let ids = |catalog: &Catalog| -> Vec<String> {
            catalog.quick().into_iter().map(|app| app.id).collect()
        };
        assert_eq!(ids(&Catalog::default()), ["explorer", "terminal"]);
        let all = Catalog::new(vec![
            of("chromium", Kind::Browser),
            of("org.mozilla.firefox", Kind::Browser),
        ]);
        assert_eq!(ids(&all), ["explorer", "org.mozilla.firefox", "terminal"]);

        let icon = |id: &str| {
            let icon = Icon::look(id);
            let browser = App {
                icon,
                ..of(id, Kind::Browser)
            };
            Catalog::new(vec![browser]).quick()[1].icon.clone()
        };
        assert_eq!(icon("firefox"), Icon::look("firefox"));
        assert_eq!(icon("firefox-esr"), Icon::look("firefox-esr"));
        assert_eq!(icon("chromium"), Icon::look("browser"));
    }
}
