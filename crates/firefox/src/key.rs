//! What each choice is called, and to which part of Firefox it belongs.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// The add-on of Doma Keys. The system brings it, so it is nobody's choice.
pub const DOMA_KEYS: &str = "keys@doma.os";
/// Its button on the toolbar, which the system puts there, too.
pub const DOMA_KEYS_BUTTON: &str = "keys_doma_os-browser-action";

/// One choice in Firefox. In the order of `firefox.toml`.
///
/// As text it is one line, such as `site https://meet.example camera`. The memory has it like that, so these words stay the same for good.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// A setting on the [closed list](crate::list), by the name that Firefox has for it.
    Preference(String),
    Theme,
    MenuBar,
    /// The default zoom of all pages, in percent.
    Zoom,
    Toolbar(Row),
    /// The number that Firefox has for the form of its toolbars. [Never a choice by itself](Key::is_aside).
    ToolbarVersion,
    /// Buttons that Firefox has shown once and that are in no row now. Without them, it puts a button back that somebody has removed.
    /// [Never a choice by itself](Key::is_aside).
    ToolbarKnown,
    /// The ID of the engine that answers in the address bar.
    DefaultEngine,
    EngineOrder,
    /// A search engine, by its ID.
    Engine(String),
    /// An extension, a theme, a dictionary or a language pack, by its ID.
    Extension(String),
    /// The order of the containers, as their numbers. Only there if it isn't the order of the numbers.
    ContainerOrder,
    /// A container, by its number. The cookies in it hang on that number.
    Container(u32),
    /// What a website may do: its origin, such as `https://meet.example`, and what it is about.
    Site(String, Permission),
    /// What happens to a kind of file, such as `application/pdf`.
    File(String),
    /// What happens to a kind of link, such as `mailto`.
    Link(String),
}

/// Whatever Doma reads and writes as one piece. If it can't be read, all of its keys are unknown.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    /// The settings page: `prefs.js`.
    Preferences,
    Theme,
    MenuBar,
    Zoom,
    Toolbar,
    Search,
    Extensions,
    Containers,
    Sites,
    /// Kinds of files and links.
    Kinds,
    /// Not in `firefox.toml`. They have a file and a [tree](crate::Tree) of their own.
    Bookmarks,
}

impl Part {
    /// All that `firefox.toml` has.
    pub const SETTINGS: [Part; 10] = [
        Part::Preferences,
        Part::Theme,
        Part::MenuBar,
        Part::Zoom,
        Part::Toolbar,
        Part::Search,
        Part::Extensions,
        Part::Containers,
        Part::Sites,
        Part::Kinds,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Part::Preferences => "preferences",
            Part::Theme => "theme",
            Part::MenuBar => "menu-bar",
            Part::Zoom => "zoom",
            Part::Toolbar => "toolbar",
            Part::Search => "search",
            Part::Extensions => "extensions",
            Part::Containers => "containers",
            Part::Sites => "sites",
            Part::Kinds => "kinds",
            Part::Bookmarks => "bookmarks",
        }
    }
}

/// A row of buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Row {
    /// The row with the address field, while the tabs are above it.
    NavBar,
    Tabs,
    Bookmarks,
    MenuBar,
    /// The menu behind `>>`.
    Overflow,
    /// The panel with the extensions.
    Extensions,
    /// The row with the address field, while the tabs are at the side.
    NavBarWithVerticalTabs,
}

impl Row {
    pub const ALL: [Row; 7] = [
        Row::NavBar,
        Row::Tabs,
        Row::Bookmarks,
        Row::MenuBar,
        Row::Overflow,
        Row::Extensions,
        Row::NavBarWithVerticalTabs,
    ];

    /// Its name in `firefox.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Row::NavBar => "nav-bar",
            Row::Tabs => "tabs",
            Row::Bookmarks => "bookmarks",
            Row::MenuBar => "menu-bar",
            Row::Overflow => "overflow",
            Row::Extensions => "extensions",
            Row::NavBarWithVerticalTabs => "nav-bar-with-vertical-tabs",
        }
    }

    /// The buttons that a new Firefox has there. `spring`, `spacer` and `separator` can be there several times, and Firefox numbers them.
    pub fn usual(self) -> &'static [&'static str] {
        match self {
            Row::NavBar => &[
                "sidebar-button",
                "back-button",
                "forward-button",
                "stop-reload-button",
                "spring",
                "urlbar-container",
                "spring",
                "downloads-button",
                "fxa-toolbar-menu-button",
                "reset-pbm-toolbar-button",
                "unified-extensions-button",
            ],
            Row::Tabs => &[
                "tabbrowser-tabs",
                "new-tab-button",
                "spring",
                "alltabs-button",
                "smartwindow-group-tabs-button",
                "ai-window-toggle",
            ],
            Row::Bookmarks => &["personal-bookmarks"],
            Row::MenuBar => &["menubar-items"],
            Row::Overflow | Row::Extensions => &[],
            Row::NavBarWithVerticalTabs => &[
                "sidebar-button",
                "back-button",
                "forward-button",
                "stop-reload-button",
                "spring",
                "urlbar-container",
                "spring",
                "downloads-button",
                "fxa-toolbar-menu-button",
                "reset-pbm-toolbar-button",
                "alltabs-button",
                "smartwindow-group-tabs-button",
                "ai-window-toggle",
                "unified-extensions-button",
            ],
        }
    }

    /// Firefox puts these back at the end of the row if they are missing, which would look like a click. So a row without one is refused.
    pub fn needs(self) -> &'static [&'static str] {
        match self {
            Row::NavBar | Row::NavBarWithVerticalTabs => &[
                "back-button",
                "forward-button",
                "urlbar-container",
                "unified-extensions-button",
            ],
            Row::Tabs => &["tabbrowser-tabs"],
            Row::MenuBar => &["menubar-items"],
            Row::Bookmarks | Row::Overflow | Row::Extensions => &[],
        }
    }
}

/// What somebody can allow a website or forbid it. All kinds that Firefox's settings have a list for, and no others: `storageAccessAPI`, for
/// one, has every site that somebody has clicked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Camera,
    Microphone,
    Location,
    Notifications,
    Autoplay,
    VirtualReality,
    ThisDevice,
    LocalNetwork,
    PopUps,
    InstallExtensions,
    OpenLinks,
    SavePasswords,
    Http,
    Cookies,
    KeepData,
    TrackingProtection,
    Vpn,
    Translate,
}

impl Permission {
    pub const ALL: [Permission; 18] = [
        Permission::Camera,
        Permission::Microphone,
        Permission::Location,
        Permission::Notifications,
        Permission::Autoplay,
        Permission::VirtualReality,
        Permission::ThisDevice,
        Permission::LocalNetwork,
        Permission::PopUps,
        Permission::InstallExtensions,
        Permission::OpenLinks,
        Permission::SavePasswords,
        Permission::Http,
        Permission::Cookies,
        Permission::KeepData,
        Permission::TrackingProtection,
        Permission::Vpn,
        Permission::Translate,
    ];

    /// Its name in `firefox.toml`.
    pub fn name(self) -> &'static str {
        self.names().0
    }

    /// Its `type` in `permissions.sqlite`.
    pub fn in_firefox(self) -> &'static str {
        self.names().1
    }

    pub fn from_firefox(kind: &str) -> Option<Permission> {
        Permission::ALL
            .into_iter()
            .find(|one| one.in_firefox() == kind)
    }

    fn names(self) -> (&'static str, &'static str) {
        match self {
            Permission::Camera => ("camera", "camera"),
            Permission::Microphone => ("microphone", "microphone"),
            Permission::Location => ("location", "geo"),
            Permission::Notifications => ("notifications", "desktop-notification"),
            Permission::Autoplay => ("autoplay", "autoplay-media"),
            Permission::VirtualReality => ("virtual-reality", "xr"),
            Permission::ThisDevice => ("this-device", "loopback-network"),
            Permission::LocalNetwork => ("local-network", "local-network"),
            Permission::PopUps => ("pop-ups", "popup"),
            Permission::InstallExtensions => ("install-extensions", "install"),
            Permission::OpenLinks => ("open-links", "register-protocol-handler"),
            Permission::SavePasswords => ("save-passwords", "login-saving"),
            Permission::Http => ("http", "https-only-load-insecure"),
            Permission::Cookies => ("cookies", "cookie"),
            Permission::KeepData => ("keep-data", "persist-data-on-shutdown"),
            Permission::TrackingProtection => ("no-tracking-protection", "trackingprotection"),
            Permission::Vpn => ("vpn", "ipp-vpn"),
            Permission::Translate => ("translate", "translations"),
        }
    }
}

impl Key {
    pub fn preference(name: impl Into<String>) -> Key {
        Key::Preference(name.into())
    }

    pub fn part(&self) -> Part {
        match self {
            Key::Preference(_) => Part::Preferences,
            Key::Theme => Part::Theme,
            Key::MenuBar => Part::MenuBar,
            Key::Zoom => Part::Zoom,
            Key::Toolbar(_) | Key::ToolbarVersion | Key::ToolbarKnown => Part::Toolbar,
            Key::DefaultEngine | Key::EngineOrder | Key::Engine(_) => Part::Search,
            Key::Extension(_) => Part::Extensions,
            Key::ContainerOrder | Key::Container(_) => Part::Containers,
            Key::Site(..) => Part::Sites,
            Key::File(_) | Key::Link(_) => Part::Kinds,
        }
    }

    /// It only says something about the rows of buttons, and Firefox changes it by itself. So another one alone is no click and no wish.
    /// It goes along when a row has changed. [`changes`](crate::changes) does that.
    pub fn is_aside(&self) -> bool {
        matches!(self, Key::ToolbarVersion | Key::ToolbarKnown)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Preference(name) => write!(f, "setting {name}"),
            Key::Theme => f.write_str("theme"),
            Key::MenuBar => f.write_str("menu-bar"),
            Key::Zoom => f.write_str("zoom"),
            Key::Toolbar(row) => write!(f, "toolbar {}", row.name()),
            Key::ToolbarVersion => f.write_str("toolbar-version"),
            Key::ToolbarKnown => f.write_str("toolbar-known"),
            Key::DefaultEngine => f.write_str("default-engine"),
            Key::EngineOrder => f.write_str("engine-order"),
            Key::Engine(id) => write!(f, "engine {id}"),
            Key::Extension(id) => write!(f, "extension {id}"),
            Key::ContainerOrder => f.write_str("container-order"),
            Key::Container(number) => write!(f, "container {number}"),
            // The site last, because nobody knows what a stranger's name of one has in it.
            Key::Site(origin, permission) => write!(f, "site {} {origin}", permission.name()),
            Key::File(kind) => write!(f, "file {kind}"),
            Key::Link(kind) => write!(f, "link {kind}"),
        }
    }
}

/// This text is no [`Key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoKey(pub String);

impl fmt::Display for NoKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} isn't a choice in Firefox", self.0)
    }
}

impl std::error::Error for NoKey {}

impl FromStr for Key {
    type Err = NoKey;

    fn from_str(text: &str) -> Result<Key, NoKey> {
        let (what, rest) = text.split_once(' ').unwrap_or((text, ""));
        let key = match (what, rest) {
            ("theme", "") => Some(Key::Theme),
            ("menu-bar", "") => Some(Key::MenuBar),
            ("zoom", "") => Some(Key::Zoom),
            ("toolbar-version", "") => Some(Key::ToolbarVersion),
            ("toolbar-known", "") => Some(Key::ToolbarKnown),
            ("default-engine", "") => Some(Key::DefaultEngine),
            ("engine-order", "") => Some(Key::EngineOrder),
            ("container-order", "") => Some(Key::ContainerOrder),
            (_, "") => None,
            ("setting", name) => Some(Key::Preference(name.into())),
            ("toolbar", name) => Row::ALL
                .into_iter()
                .find(|row| row.name() == name)
                .map(Key::Toolbar),
            ("engine", id) => Some(Key::Engine(id.into())),
            ("extension", id) => Some(Key::Extension(id.into())),
            ("container", number) => number.parse().ok().map(Key::Container),
            ("site", rest) => rest.split_once(' ').and_then(|(name, origin)| {
                let permission = Permission::ALL.into_iter().find(|one| one.name() == name)?;
                Some(Key::Site(origin.into(), permission))
            }),
            ("file", kind) => Some(Key::File(kind.into())),
            ("link", kind) => Some(Key::Link(kind.into())),
            _ => None,
        };
        key.ok_or_else(|| NoKey(text.into()))
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Key, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_is_a_line_and_back() {
        let mut keys = vec![
            Key::preference("browser.startup.page"),
            Key::Theme,
            Key::MenuBar,
            Key::Zoom,
            Key::ToolbarVersion,
            Key::ToolbarKnown,
            Key::DefaultEngine,
            Key::EngineOrder,
            Key::Engine("ddg".into()),
            Key::Extension("uBlock0@raymondhill.net".into()),
            Key::ContainerOrder,
            Key::Container(6),
            Key::File("application/pdf".into()),
            Key::Link("mailto".into()),
        ];
        keys.extend(Row::ALL.map(Key::Toolbar));
        keys.extend(Permission::ALL.map(|one| Key::Site("https://meet.example".into(), one)));
        for key in keys {
            assert_eq!(key.to_string().parse(), Ok(key.clone()), "{key}");
            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(serde_json::from_str::<Key>(&json).unwrap(), key);
        }
        for text in [
            "",
            "setting",
            "container x",
            "site camera",
            "row a",
            "zoom 3",
        ] {
            assert!(text.parse::<Key>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_usual_row_has_what_it_needs() {
        for row in Row::ALL {
            let has = |one: &&str| row.usual().contains(one);
            assert!(row.needs().iter().all(has), "{row:?}");
        }
    }

    #[test]
    fn no_two_permissions_share_a_name() {
        for one in Permission::ALL {
            assert_eq!(Permission::from_firefox(one.in_firefox()), Some(one));
        }
        let names: std::collections::BTreeSet<_> =
            Permission::ALL.iter().map(|one| one.name()).collect();
        assert_eq!(names.len(), Permission::ALL.len());
        assert_eq!(Permission::from_firefox("storageAccessAPI"), None);
    }
}
