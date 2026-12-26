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
}

/// Doma's own apps: short name, name and icon. The first ones are in the menu, in this order.
const OWN: [(&str, &str, &str); 11] = [
    ("explorer", "Explorer", "explorer"),
    ("software", "Software", "software"),
    ("settings", "Settings", "settings"),
    ("history", "History", "history"),
    ("updates", "Updates", "updates"),
    ("share", "Share", "share"),
    ("about", "About Doma", "doma"),
    ("changes", "Your changes", "git"),
    ("welcome", "Welcome to Doma", "doma"),
    ("preview", "Preview", "window"),
    ("installer", "Install Doma", "installer"),
];
/// How many of them have a line of their own at the top of the menu.
const IN_MENU: usize = 6;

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

    /// The apps at the top of the menu.
    pub fn own() -> impl Iterator<Item = App> {
        OWN.iter().take(IN_MENU).map(|own| own_app(*own))
    }

    /// What has been installed, by name.
    pub fn installed(&self) -> impl Iterator<Item = &App> {
        self.installed.iter().filter(|app| !app.hidden)
    }

    /// Finds an app by the name it has in the profile, or by the ID of its desktop file.
    pub fn find(&self, name: &str) -> Option<App> {
        if let Some(own) = OWN.iter().find(|own| own.0 == name) {
            return Some(own_app(*own));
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
            App {
                id: id.to_owned(),
                name: last.map_or_else(|| "App".to_owned(), capital),
                icon: Icon::look("app"),
                class: None,
                hidden: true,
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
        let own: Vec<_> = Catalog::own().map(|app| app.name).collect();
        assert_eq!(
            own,
            [
                "Explorer", "Software", "Settings", "History", "Updates", "Share"
            ]
        );
    }
}
