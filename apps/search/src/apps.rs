//! Apps: Doma's own, and those that are installed.

use std::path::PathBuf;

/// A picture for a row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Picture {
    /// One that comes with the look, by its name.
    Look(String),
    /// An app's own.
    File(PathBuf),
}

impl Picture {
    pub fn look(name: &str) -> Picture {
        Picture::Look(name.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// What `Open` takes: the short name of one of Doma's apps, or the ID of a desktop file.
    pub id: String,
    pub name: String,
    pub picture: Picture,
    /// Other words that lead to it, such as "browser" for Firefox.
    pub words: Vec<String>,
    /// What its windows call themselves, where that isn't `id`.
    pub class: Option<String>,
    /// Not to be found by itself, such as a helper that only opens addresses. Its windows still get its name and picture.
    pub hidden: bool,
}

/// A tab of one of the windows of Doma's own apps that is found by itself. Those of Control Panel are in `doma_settings::places`.
pub struct Tab {
    pub app: &'static str,
    pub address: &'static str,
    pub name: &'static str,
    pub words: &'static [&'static str],
}

pub const TABS: &[Tab] = &[
    Tab {
        app: "builds",
        address: "doma:builds/settings",
        name: "Build server",
        words: &[
            "add remote build server",
            "remote builds",
            "cargo server",
            "rust server",
        ],
    },
    Tab {
        app: "about",
        address: "doma:system/advanced",
        name: "Startup and Recovery",
        words: &[
            "startup",
            "boot",
            "boot menu",
            "recovery",
            "restore",
            "earlier version",
            "previous version",
            "advanced",
        ],
    },
];

/// Doma's own apps: short name, name, picture and other words.
const OWN: &[(&str, &str, &str, &[&str])] = &[
    (
        "explorer",
        "Doma Explorer",
        "explorer",
        &["folders", "documents", "home", "explorer"],
    ),
    (
        "software",
        "Software",
        "software",
        &["install", "apps", "programs", "store"],
    ),
    (
        "settings",
        "Control Panel",
        "settings",
        &["settings", "preferences", "options"],
    ),
    (
        "history",
        "History",
        "history",
        &["versions", "go back", "earlier", "undo"],
    ),
    (
        "updates",
        "Doma Update",
        "updates",
        &["upgrade", "security", "new versions"],
    ),
    (
        "changes",
        "Your changes",
        "git",
        &["commit", "push", "changes", "diff"],
    ),
    (
        "about",
        "System Properties",
        "computer",
        // The last ones are what people know it by from other systems.
        &[
            "about doma",
            "version",
            "build",
            "sources",
            "hardware",
            "memory",
            "processor",
            "computer name",
            "my computer",
            "winver",
        ],
    ),
    (
        "builds",
        "Build Monitor",
        "builds",
        &[
            "rust",
            "cargo",
            "compilation",
            "compiler",
            "build history",
            "test results",
        ],
    ),
    (
        "mail",
        "Mail",
        "mail",
        &["gmail", "email", "e-mail", "inbox", "messages"],
    ),
    (
        "keys",
        "Doma Keys",
        "key",
        &[
            "passwords",
            "password manager",
            "logins",
            "ssh keys",
            "tokens",
            "passkeys",
            "1password",
        ],
    ),
    (
        "calculator",
        "Calculator",
        "calculator",
        &["math", "sum", "percent"],
    ),
    (
        "paint",
        "Paint",
        "paint",
        &[
            "draw",
            "drawing",
            "picture",
            "crop",
            "screenshot",
            "mspaint",
        ],
    ),
    (
        "notepad",
        "Notepad",
        "editor",
        &["text editor", "write", "notes", "wordpad"],
    ),
    (
        "viewer",
        "Picture Viewer",
        "viewer",
        &["photo", "image", "slide show", "gallery"],
    ),
    (
        "snipping",
        "Snipping Tool",
        "cut",
        &["screenshot", "screen capture", "snip", "print screen"],
    ),
    (
        "terminal",
        "Terminal",
        "terminal",
        &["console", "command prompt", "command line", "cmd", "shell"],
    ),
    (
        "devices",
        "Device Manager",
        "devices",
        &["drivers", "hardware", "firmware", "devmgmt", "devmgmt.msc"],
    ),
    (
        "loose-keys",
        "Keys in your files",
        "key-file",
        &[
            "secrets",
            "tokens",
            "passwords",
            "credentials",
            "security",
            ".env",
        ],
    ),
    (
        "solitaire",
        "Solitaire",
        "solitaire",
        &["game", "cards", "klondike", "patience", "sol"],
    ),
    (
        "minesweeper",
        "Minesweeper",
        "minesweeper",
        &["game", "mines", "winmine"],
    ),
    (
        "events",
        "Event Viewer",
        "events",
        &[
            "journal",
            "log",
            "logs",
            "errors",
            "crash",
            "eventvwr",
            "eventvwr.msc",
        ],
    ),
    (
        "printers",
        "Printers",
        "print",
        &[
            "printer",
            "print",
            "printing",
            "printers and faxes",
            "add printer",
            "add a printer",
            "queue",
            "print queue",
            "spooler",
            "print spooler",
            "test page",
            "toner",
            "cups",
        ],
    ),
    (
        "services",
        "Services",
        "services",
        // The names of the services themselves come from `crates/units`.
        &[
            "service",
            "daemon",
            "systemd",
            "systemctl",
            "stop",
            "autostart",
            "index",
            "services.msc",
        ],
    ),
    (
        "known-holes",
        "Known holes",
        "shield-warning",
        &[
            "security",
            "vulnerabilities",
            "vulnerability",
            "rustsec",
            "cve",
            "packages",
            "crates",
        ],
    ),
    (
        "tasks",
        "Task Manager",
        "tasks",
        &[
            "taskmgr",
            "processes",
            "performance",
            "cpu",
            "memory",
            "activity",
            "end task",
            "kill",
        ],
    ),
];

/// Windows of Doma that nobody opens by name.
const PARTS: &[(&str, &str, &str)] = &[
    ("welcome", "Welcome to Doma", "doma"),
    ("installer", "Install Doma", "installer"),
];

/// Whoever looks for `docker` or `syncthing` finds the window that stops them. What the system needs has no business there, and
/// Printing, Bluetooth and Tailscale have a place of their own.
fn names_of_services() -> impl Iterator<Item = String> {
    let wanted = doma_units::table::all()
        .iter()
        .filter(|known| known.needs == doma_units::table::Needs::Nobody && known.switch.is_none());
    wanted.flat_map(|known| [known.unit.to_lowercase(), known.name.to_lowercase()])
}

/// Every app there is on this computer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Apps {
    all: Vec<App>,
}

impl Apps {
    /// Puts Doma's own apps before the installed ones. No program can take the name of one of them.
    pub fn new(installed: Vec<App>) -> Apps {
        let own = OWN.iter().map(|(id, name, picture, words)| App {
            id: (*id).into(),
            name: (*name).into(),
            picture: Picture::look(picture),
            words: words
                .iter()
                .map(|w| (*w).to_owned())
                .chain(
                    (*id == "services")
                        .then(names_of_services)
                        .into_iter()
                        .flatten(),
                )
                .collect(),
            class: None,
            hidden: false,
        });
        let parts = PARTS.iter().map(|(id, name, picture)| App {
            id: (*id).into(),
            name: (*name).into(),
            picture: Picture::look(picture),
            words: Vec::new(),
            class: None,
            hidden: true,
        });
        let mut all: Vec<App> = own.chain(parts).collect();
        let doma = all.len();
        let mut installed = installed;
        installed.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        for app in installed {
            if !all[..doma].iter().any(|own| own.id == app.id) {
                all.push(app);
            }
        }
        Apps { all }
    }

    /// The ones to be found.
    pub fn shown(&self) -> impl Iterator<Item = &App> {
        self.all.iter().filter(|app| !app.hidden)
    }

    /// Finds an app by its ID, by what its windows call themselves, or by its name in the profile.
    pub fn find(&self, name: &str) -> Option<&App> {
        let wanted = name.to_lowercase();
        let wanted = wanted.strip_suffix(".desktop").unwrap_or(&wanted);
        // `kdePackages.kate` is org.kde.kate.
        let last = |id: &str| id.rsplit('.').next().unwrap_or(id).to_lowercase();
        let by = |test: &dyn Fn(&App) -> bool| self.all.iter().find(|app| test(app));
        by(&|app| app.id == name)
            .or_else(|| by(&|app| app.id.to_lowercase() == wanted))
            .or_else(|| {
                let class = |app: &App| app.class.as_ref().map(|c| c.to_lowercase());
                by(&|app| class(app).as_deref() == Some(wanted))
            })
            .or_else(|| by(&|app| last(&app.id) == last(wanted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> App {
        App {
            id: id.into(),
            name: name.into(),
            picture: Picture::look("app"),
            words: Vec::new(),
            class: None,
            hidden: false,
        }
    }

    #[test]
    fn an_app_is_found_by_any_of_its_names() {
        let apps = Apps::new(vec![
            app("org.kde.kate", "Kate"),
            App {
                class: Some("Blender".into()),
                ..app("org.blender.Blender-5", "Blender")
            },
            app("firefox", "Firefox"),
        ]);
        let name = |id| apps.find(id).map(|a| a.name.as_str());
        assert_eq!(name("firefox"), Some("Firefox"));
        assert_eq!(name("firefox.desktop"), Some("Firefox"));
        assert_eq!(name("kdePackages.kate"), Some("Kate"));
        assert_eq!(name("blender"), Some("Blender"));
        assert_eq!(name("explorer"), Some("Doma Explorer"));
        assert_eq!(name("snipping"), Some("Snipping Tool"));
        assert_eq!(name("welcome"), Some("Welcome to Doma"));
        assert_eq!(name("gimp"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn no_program_can_pass_for_one_of_domas_own() {
        let apps = Apps::new(vec![app("settings", "Settings!"), app("zed", "Zed")]);
        assert_eq!(apps.find("settings").unwrap().name, "Control Panel");
        assert_eq!(apps.shown().filter(|a| a.id == "settings").count(), 1);
        assert!(apps.shown().all(|a| a.id != "welcome"));
        assert_eq!(apps.shown().last().unwrap().id, "zed");
    }

    #[test]
    fn services_are_found_by_their_names() {
        let apps = Apps::new(Vec::new());
        let services = apps.find("services").unwrap();
        for word in [
            "daemon",
            "systemd",
            "stop",
            "autostart",
            "docker",
            "fwupd",
            "syncthing",
            "printer search",
        ] {
            assert!(services.words.iter().any(|known| known == word), "{word}");
        }
        assert!(!services.words.iter().any(|known| known == "greetd"));
    }

    #[test]
    fn printing_is_found_by_the_words_of_windows_and_scanning_leads_nowhere() {
        let apps = Apps::new(Vec::new());
        let knows = |word: &str| {
            let of = |app: &&App| app.words.iter().any(|known| known.starts_with(word));
            apps.shown()
                .filter(of)
                .map(|app| app.id.as_str())
                .collect::<Vec<_>>()
        };
        for word in [
            "printer",
            "print",
            "queue",
            "spooler",
            "printers and faxes",
            "add printer",
        ] {
            assert!(knows(word).contains(&"printers"), "{word}");
        }
        assert!(knows("scan").is_empty());
    }
}
