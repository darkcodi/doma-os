//! Which apps there are, and what a window's app is called.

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
}

/// What an app is, as far as the taskbar has a place for one of its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Browser,
    Terminal,
}

/// Doma's own apps: short name, name and icon.
const OWN: [(&str, &str, &str); 13] = [
    ("explorer", "Explorer", "explorer"),
    ("software", "Software", "software"),
    ("settings", "Control Panel", "settings"),
    ("search", "Search", "search"),
    ("history", "History", "history"),
    ("updates", "Updates", "updates"),
    ("share", "Share", "share"),
    ("calculator", "Calculator", "calculator"),
    ("about", "About Doma", "doma"),
    ("changes", "Your changes", "changes"),
    ("welcome", "Welcome to Doma", "doma"),
    ("preview", "Preview", "window"),
    ("installer", "Install Doma", "installer"),
];
/// Those that have no line of their own in the main menu, and stand below the installed ones.
const AMONG_APPS: [&str; 3] = ["calculator", "changes", "share"];

/// Every app that can be opened.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Catalog {
    installed: Vec<App>,
    /// Doma runs from a drive or from memory, and can be installed from there.
    on_a_drive: bool,
}

impl Catalog {
    pub fn new(mut installed: Vec<App>) -> Catalog {
        installed.retain(|app| !OWN.iter().any(|own| own.0 == app.id));
        installed.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        Catalog {
            installed,
            on_a_drive: false,
        }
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

    /// Doma's own apps that stand among the installed ones.
    pub fn small() -> impl Iterator<Item = App> {
        AMONG_APPS.into_iter().filter_map(Catalog::own)
    }

    /// What a small icon beside the main menu opens: Explorer, a browser and a terminal.
    pub fn quick(&self) -> Vec<App> {
        // By its name if it is the usual one, and otherwise by what it says it is.
        let of = |kind: Kind, usual: &str| {
            let named = self.installed().find(|app| app.id.contains(usual));
            let same = || self.installed().find(|app| app.kind == Some(kind));
            named.or_else(same).cloned()
        };
        let browser = of(Kind::Browser, "firefox").map(|app| App {
            icon: Icon::look("browser"),
            ..app
        });
        let terminal = of(Kind::Terminal, "foot").map(|app| App {
            icon: Icon::look("terminal"),
            ..app
        });
        Catalog::own("explorer")
            .into_iter()
            .chain(browser)
            .chain(terminal)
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
        }
    }

    #[test]
    fn a_window_is_called_like_its_app() {
        let mut gimp = app("gimp", "GIMP");
        gimp.class = Some("Gimp-3.0".into());
        let catalog = Catalog::new(vec![gimp, app("org.mozilla.Thunderbird", "Thunderbird")]);
        let name = |id: &str| catalog.of_window(id).name;
        assert_eq!(name("explorer"), "Explorer");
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
        assert_eq!(ids(&Catalog::default()), ["explorer"]);
        let all = Catalog::new(vec![
            of("chromium", Kind::Browser),
            of("org.mozilla.firefox", Kind::Browser),
            of("kitty", Kind::Terminal),
        ]);
        assert_eq!(ids(&all), ["explorer", "org.mozilla.firefox", "kitty"]);
    }
}
