//! What is in Control Panel, and where one is in its window. What that looks like is in [`crate::view::panel`].

use crate::places::{self, PLACES};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Something with an icon in Control Panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    pub key: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    /// What it is for, in a line.
    pub about: &'static str,
    /// Other names that people know it by, in small letters.
    pub words: &'static [&'static str],
    pub opens: Opens,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Opens {
    /// A page, by its key.
    Page(&'static str),
    /// A place on a page.
    Place(&'static str, &'static str),
    /// An app of its own.
    App(&'static str),
    /// Open an app directly at one of its own settings.
    AppAt(&'static str, &'static str),
}

impl Item {
    /// The ID of its icon. That of a page is the one it had in the list of pages.
    pub fn id(&self) -> String {
        match self.opens {
            Opens::Page(page) => format!("settings.page.{page}"),
            _ => format!("settings.item.{}", self.key),
        }
    }
}

const fn item(
    (key, name, icon): (&'static str, &'static str, &'static str),
    opens: Opens,
    about: &'static str,
    words: &'static [&'static str],
) -> Item {
    Item {
        key,
        name,
        icon,
        about,
        words,
        opens,
    }
}

/// Everything in Control Panel, by name.
pub const ITEMS: &[Item] = &[
    item(
        ("permissions", "App Permissions", "permissions"),
        Opens::Page("permissions"),
        "What each app may reach: the internet, your folders, the camera and more.",
        &["privacy", "sandbox", "firewall", "app access", "isolation"],
    ),
    item(
        ("bluetooth", "Bluetooth", "bluetooth"),
        Opens::Page("bluetooth"),
        "Headphones, mice and other devices without a cable.",
        &["add hardware", "mouse", "wireless headphones"],
    ),
    item(
        ("build-server", "Build server", "builds"),
        Opens::AppAt("builds", "--settings"),
        "Build Rust projects here for another computer, or have it build yours.",
        &["add remote build server", "rust", "cargo", "build monitor"],
    ),
    item(
        ("time", "Date and time", "time"),
        Opens::Page("time"),
        "The date, the time and the time zone.",
        &["clock"],
    ),
    item(
        ("default-apps", "Default Programs", "default-apps"),
        Opens::Page("default-apps"),
        "Which app opens web addresses, e-mail, pictures and every other kind of file.",
        &[
            "default apps",
            "default browser",
            "file types",
            "file associations",
            "protocols",
            "open with",
        ],
    ),
    item(
        ("devices", "Device Manager", "devices"),
        Opens::App("devices"),
        "What is built in or plugged in, which driver it has, and what is wrong with it.",
        &["drivers", "hardware", "add hardware"],
    ),
    item(
        ("display", "Display Properties", "displays"),
        Opens::Page("display"),
        "The wallpaper, the screen saver, the night light, and your screens.",
        &[
            "appearance",
            "displays",
            "themes",
            "desktop background",
            "monitor",
            "lock screen",
            "auto lock",
            "screensaver",
            "slide show",
            "slideshow",
        ],
    ),
    item(
        ("keys", "Doma Keys", "key"),
        Opens::App("keys"),
        "Your passwords, SSH keys and tokens, and which program may use them.",
        &[
            "passwords",
            "password manager",
            "logins",
            "credentials",
            "ssh",
            "keyring",
            "passkeys",
            "1password",
            "two-factor",
        ],
    ),
    item(
        ("updates", "Doma Update", "updates"),
        Opens::App("updates"),
        "Newer versions of your apps and of Doma.",
        &["automatic updates", "windows update"],
    ),
    item(
        ("events", "Event Viewer", "events"),
        Opens::App("events"),
        "What the system, Doma and your apps have written, line by line.",
        &["administrative tools", "logs", "errors", "journal"],
    ),
    item(
        ("git", "Git", "git"),
        Opens::Page("git"),
        "The private repository with everything about this computer, and the key that opens it.",
        &["repository", "backup", "restore"],
    ),
    item(
        ("history", "History", "history"),
        Opens::App("history"),
        "Earlier versions of your setup, and the way back to one of them.",
        &["system restore", "backup"],
    ),
    item(
        ("keyboard", "Keyboard Properties", "keyboard"),
        Opens::Page("keyboard"),
        "Layouts, the keys that change over, and how held keys repeat.",
        &[
            "layout",
            "input locale",
            "caps lock",
            "num lock",
            "repeat",
            "text services",
        ],
    ),
    item(
        ("loose-keys", "Keys in your files", "key-file"),
        Opens::App("loose-keys"),
        "Keys and passwords that every program can read, and the way into Doma Keys.",
        &[
            "security",
            "secrets",
            "tokens",
            "passwords",
            "credentials",
            ".env",
        ],
    ),
    item(
        ("known-holes", "Known holes", "shield-warning"),
        Opens::App("known-holes"),
        "Packages in your projects that somebody has found a hole in.",
        &["security", "vulnerabilities", "rustsec", "cve", "crates"],
    ),
    item(
        ("mouse", "Mouse Properties", "mouse"),
        Opens::Page("mouse"),
        "The buttons, how fast the pointer is, and what the touchpad and the TrackPoint do.",
        &[
            "touchpad",
            "trackpad",
            "trackpoint",
            "pointer options",
            "left-handed",
            "double-click",
            "scroll",
        ],
    ),
    item(
        ("power", "Power Options", "power"),
        Opens::Page("power"),
        "When the displays switch off and this computer sleeps, and what its buttons do.",
        &[
            "battery",
            "battery saver",
            "low battery",
            "lid",
            "close the lid",
            "sleep",
            "standby",
            "hibernate",
            "power management",
            "power mode",
            "performance",
            "balanced",
            "power saver",
            "save power",
            "power plan",
            "power scheme",
            "charging",
            "charge limit",
            "stop charging",
            "screen off",
            "screen timeout",
            "turn off the screen",
            "brightness",
            "dim the display",
        ],
    ),
    item(
        ("printers", "Printers", "print"),
        Opens::App("printers"),
        "Your printers and what waits for them. New ones are added here, too.",
        &["printers and faxes", "print", "add printer", "print queue"],
    ),
    item(
        ("protected-files", "Protected files", "protected-files"),
        Opens::Page("protected-files"),
        "Your SSH keys, Firefox and others, and the only programs that may open them.",
        &[
            "security",
            "ssh keys",
            "passwords",
            "tokens",
            "protect a folder",
            "refused",
        ],
    ),
    item(
        ("region", "Regional Options", "internet"),
        Opens::Page("region"),
        "The language of your apps, and how numbers, times and dates look.",
        &[
            "language",
            "locale",
            "regional and language options",
            "country",
            "formats",
        ],
    ),
    item(
        ("security", "Security Settings", "security"),
        Opens::Page("security"),
        "What Doma asks about, looks for and puts away, and how to turn it off.",
        &[
            "security center",
            "local security policy",
            "administrative tools",
            "root",
            "sudo",
            "turn off",
        ],
    ),
    item(
        ("services", "Services", "services"),
        Opens::App("services"),
        "What runs in the background, and how to stop it.",
        &[
            "administrative tools",
            "background",
            "daemon",
            "systemd",
            "autostart",
            "docker",
            "cups",
            "stop a service",
        ],
    ),
    item(
        ("shortcuts", "Shortcuts", "shortcuts"),
        Opens::Page("shortcuts"),
        "Which keys open or do what.",
        &["keyboard", "keys"],
    ),
    item(
        ("software", "Software", "software"),
        Opens::App("software"),
        "Installs apps, and removes them.",
        &["add or remove programs", "apps", "install"],
    ),
    item(
        ("sound", "Sounds and Multimedia", "speaker"),
        Opens::Page("sound"),
        "What Doma plays when something happens, and the loudspeakers and microphones.",
        &[
            "sounds",
            "sounds and audio devices",
            "volume",
            "microphone",
            "headset",
            "headphones",
            "speakers",
        ],
    ),
    item(
        ("starts", "Starts by Itself", "starts"),
        Opens::Page("starts"),
        "What was put away because nobody declared it, and what may start from your home folder.",
        &["security", "startup", "autostart", "put away", "virus"],
    ),
    item(
        ("storage", "Storage", "storage"),
        Opens::Page("storage"),
        "What takes up the disk, and how long old files and versions stay.",
        &["disk cleanup", "space"],
    ),
    item(
        ("system", "System Properties", "computer"),
        Opens::App("about"),
        "What this computer is, and which build of Doma and which profile are running.",
        &["about doma", "version", "hardware", "memory"],
    ),
    item(
        ("tailscale", "Tailscale", "tailscale"),
        Opens::Page("tailscale"),
        "A private network of your devices.",
        &["network connections", "vpn"],
    ),
    item(
        ("tray-icons", "Tray Icons", "tray-icons"),
        Opens::Page("tray-icons"),
        "Choose which icons appear beside the clock, go behind the arrow or stay hidden.",
        &["taskbar", "notification area", "hide icons", "show icons"],
    ),
    item(
        ("users", "Users and Passwords", "person"),
        Opens::Page("users"),
        "Your name, your picture and your password.",
        &["user accounts", "account", "password", "sign in", "passwd"],
    ),
    item(
        ("wifi", "Wi-Fi", "wifi"),
        Opens::Page("wifi"),
        "The wireless networks nearby, and their passwords.",
        &["network connections", "wireless", "internet options"],
    ),
    item(
        ("changes", "Your changes", "changes"),
        Opens::App("changes"),
        "What is different in your setup, to commit and push.",
        &["commit", "push"],
    ),
];

pub fn item_of(key: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|item| item.key == key)
}

/// The large icons, in reading order under their headings. The other views and the address list stay alphabetical.
pub const GROUPS: &[(&str, &[&str])] = &[
    (
        "Display, sound and input",
        &[
            "display",
            "keyboard",
            "mouse",
            "shortcuts",
            "sound",
            "tray-icons",
        ],
    ),
    (
        "Devices and connections",
        &["bluetooth", "devices", "printers", "tailscale", "wifi"],
    ),
    ("Date, region and accounts", &["time", "region", "users"]),
    (
        "Software and changes",
        &[
            "permissions",
            "default-apps",
            "updates",
            "git",
            "history",
            "software",
            "changes",
        ],
    ),
    (
        "System and maintenance",
        &[
            "build-server",
            "events",
            "power",
            "services",
            "storage",
            "system",
        ],
    ),
    (
        "Security",
        &[
            "security",
            "protected-files",
            "keys",
            "loose-keys",
            "known-holes",
            "starts",
        ],
    ),
];

static GROUPED: std::sync::LazyLock<Vec<Item>> = std::sync::LazyLock::new(|| {
    GROUPS
        .iter()
        .flat_map(|(_, keys)| keys.iter().map(|key| *item_of(key).expect("known icon")))
        .collect()
});

/// A window saved before the groups could be inside a category. Its icons are now on the home page.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SavedPlace {
    Home,
    Category(serde::de::IgnoredAny),
    Search,
}

impl From<SavedPlace> for Where {
    fn from(saved: SavedPlace) -> Self {
        match saved {
            SavedPlace::Home | SavedPlace::Category(_) => Self::Home,
            SavedPlace::Search => Self::Search,
        }
    }
}

/// Where one is in the window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(from = "SavedPlace")]
pub enum Where {
    #[default]
    Home,
    Search,
}

/// How the icons show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    #[default]
    Large,
    Small,
    List,
    Details,
}

impl Shape {
    pub const ALL: [(Shape, &'static str, &'static str); 4] = [
        (Shape::Large, "large-icons", "Large icons"),
        (Shape::Small, "small-icons", "Small icons"),
        (Shape::List, "list", "List"),
        (Shape::Details, "details", "Details"),
    ];
}

/// A result of the search.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub name: &'static str,
    pub icon: &'static str,
    /// The page it is on, unless it is the page.
    pub on: &'static str,
    pub opens: Opens,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Whether the window with the icons is there. A page can be open without it.
    pub open: bool,
    pub at: Where,
    pub back: Vec<Where>,
    pub forward: Vec<Where>,
    #[serde(skip)]
    pub shape: Shape,
    /// The key of the item that is selected.
    pub selected: Option<String>,
    /// What is searched for.
    pub words: String,
    pub hit: Option<usize>,
    /// The tab in front of each page, if it isn't the first one.
    pub tabs: BTreeMap<String, usize>,
    /// What is being typed as the address.
    #[serde(skip)]
    pub typed: Option<String>,
    /// The window that was used last.
    #[serde(skip)]
    pub front: String,
}

pub const HOME: &str = "Control Panel";

impl State {
    pub fn restored(saved: Option<&Value>) -> Option<State> {
        let mut state = State::deserialize(saved?.get("window")?).ok()?;
        // Several former categories in a row now lead to the same place.
        for history in [&mut state.back, &mut state.forward] {
            history.dedup();
            if history.last() == Some(&state.at) {
                history.pop();
            }
        }
        Some(state)
    }

    /// Goes somewhere, with a way back. Returns whether that is another place.
    pub fn go(&mut self, to: Where) -> bool {
        self.typed = None;
        if self.at == to {
            return false;
        }
        self.back.push(std::mem::replace(&mut self.at, to));
        self.forward.clear();
        true
    }

    pub fn go_back(&mut self) -> bool {
        let Some(to) = self.back.pop() else {
            return false;
        };
        self.typed = None;
        self.forward.push(std::mem::replace(&mut self.at, to));
        true
    }

    pub fn go_forward(&mut self) -> bool {
        let Some(to) = self.forward.pop() else {
            return false;
        };
        self.typed = None;
        self.back.push(std::mem::replace(&mut self.at, to));
        true
    }

    pub fn items(&self) -> &'static [Item] {
        match self.shape {
            Shape::Large => &GROUPED,
            _ => ITEMS,
        }
    }

    /// Whether the icons show.
    pub fn has_icons(&self) -> bool {
        self.at == Where::Home
    }

    /// The row of the item that is selected.
    pub fn row(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        self.items().iter().position(|item| item.key == selected)
    }

    /// The tab in front of a page.
    pub fn tab(&self, page: &str) -> usize {
        self.tabs.get(page).copied().unwrap_or(0)
    }

    pub fn chosen(&self) -> Option<&'static Item> {
        item_of(self.selected.as_deref()?)
    }

    pub fn address(&self) -> String {
        self.typed.clone().unwrap_or_else(|| HOME.into())
    }

    /// What the words of the search lead to: whole pages and apps first, and then places on a page.
    pub fn hits(&self) -> Vec<Hit> {
        let wanted: Vec<String> = self
            .words
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        let fits = |name: &str, words: &[&str]| {
            let name = name.to_lowercase();
            // Another word for it only counts from its beginning, or a slide show would have a lid.
            let others = words.iter().flat_map(|words| words.split(' '));
            wanted.iter().all(|wanted| {
                name.contains(wanted) || others.clone().any(|word| word.starts_with(wanted))
            })
        };
        let mut items: Vec<&Item> = ITEMS.iter().collect();
        items.retain(|item| fits(item.name, item.words));
        // What is called like that comes before what only has to do with it.
        items.sort_by_key(|item| !fits(item.name, &[]));
        let items = items.into_iter().map(|item| Hit {
            name: item.name,
            icon: item.icon,
            on: "",
            opens: item.opens,
        });
        // Volume Control is a window without an icon of its own.
        let opens = |place: &places::Place| match place.place {
            "" => Opens::Page(place.page),
            inside => Opens::Place(place.page, inside),
        };
        let places = PLACES
            .iter()
            .filter(|place| fits(place.title, place.words))
            // Printing has an icon already.
            .filter(|place| {
                let opens = opens(place);
                ITEMS.iter().all(|item| item.opens != opens)
            });
        let places = places.map(|place| Hit {
            name: place.title,
            icon: item_of(place.page).map_or("speaker", |item| item.icon),
            on: if place.place.is_empty() {
                ""
            } else {
                place.page_name()
            },
            opens: opens(place),
        });
        items.chain(places).collect()
    }
}

/// What somebody typed as the address.
#[derive(Debug, PartialEq)]
pub enum Typed {
    To(Where),
    Opens(Opens),
    Address(String, Option<String>),
    /// For Explorer.
    Folder(String),
    /// Nothing is called like that, so it is looked for.
    Words(String),
}

pub fn typed(text: &str) -> Typed {
    let text = text.trim();
    let begins = text
        .get(..HOME.len())
        .is_some_and(|begin| begin.eq_ignore_ascii_case(HOME));
    let name = if begins { &text[HOME.len()..] } else { text };
    let name = name.trim_matches(['/', '\\', ' ']);
    if text.starts_with(['/', '~']) {
        return Typed::Folder(text.into());
    }
    if name.is_empty() {
        return Typed::To(Where::Home);
    }
    let same = |other: &str| other.to_lowercase() == name.to_lowercase();
    if let Some(item) = ITEMS.iter().find(|item| same(item.name)) {
        return Typed::Opens(item.opens);
    }
    match places::read(name) {
        Some((page, place)) => Typed::Address(page, place),
        None => Typed::Words(name.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Opens::{App, Page, Place as At};
    use std::collections::BTreeSet;

    #[test]
    fn every_page_has_an_icon_and_every_link_leads_somewhere() {
        for (page, _) in places::PAGES {
            // Volume Control belongs to Sounds and Multimedia, as it always did.
            let item_page = if *page == "volume" { "sound" } else { page };
            assert!(
                ITEMS.iter().any(|item| item.opens == Page(item_page)),
                "{page}"
            );
        }
        let there = |opens: &Opens| match *opens {
            App(_) | Opens::AppAt(_, _) => ITEMS.iter().any(|item| item.opens == *opens),
            Page(page) => places::page_name(page).is_some(),
            At(page, place) => PLACES.iter().any(|p| (p.page, p.place) == (page, place)),
        };
        for item in ITEMS {
            assert!(there(&item.opens), "{}", item.name);
        }
    }

    #[test]
    fn every_icon_is_in_one_group_and_the_address_list_is_alphabetical() {
        let all: BTreeSet<&str> = ITEMS.iter().map(|item| item.key).collect();
        let sorted: Vec<&str> = GROUPED.iter().map(|item| item.key).collect();
        assert_eq!(sorted.len(), all.len());
        assert_eq!(sorted.into_iter().collect::<BTreeSet<_>>(), all);
        let mut names: Vec<String> = ITEMS.iter().map(|item| item.name.to_lowercase()).collect();
        let here = names.clone();
        names.sort();
        assert_eq!(here, names, "by name");
    }

    #[test]
    fn what_people_know_from_elsewhere_is_found() {
        let first = |words: &str| {
            let state = State {
                words: words.into(),
                ..State::default()
            };
            state.hits().first().map(|hit| hit.name)
        };
        assert_eq!(first("add or remove programs"), Some("Software"));
        assert_eq!(first("Printers"), Some("Printers"));
        for words in ["cargo", "rust", "remote build", "add remote build server"] {
            assert_eq!(first(words), Some("Build server"), "{words}");
        }
        assert_eq!(first("wallpaper"), Some("Wallpaper"));
        for word in ["appearance", "displays", "lock screen", "themes"] {
            assert_eq!(first(word), Some("Display Properties"), "{word}");
        }
        // Doma can't hibernate, and whoever looks for it wants to say when the computer sleeps.
        for words in ["battery", "lid", "sleep", "hibernate", "power options"] {
            assert_eq!(first(words), Some("Power Options"), "{words}");
        }
        for words in [
            "sound",
            "volume",
            "microphone",
            "headset",
            "sounds and audio devices",
        ] {
            assert_eq!(first(words), Some("Sounds and Multimedia"), "{words}");
        }
        assert_eq!(first("mixer"), Some("Volume Control"));
        assert_eq!(first("volume control"), Some("Volume Control"));
        for words in [
            "mouse",
            "touchpad",
            "trackpad",
            "trackpoint",
            "scroll",
            "left-handed",
            "double-click",
            "mouse properties",
            "pointer options",
        ] {
            assert_eq!(first(words), Some("Mouse Properties"), "{words}");
        }
        for words in ["pointer size", "large cursor"] {
            assert_eq!(first(words), Some("Size of the pointer"), "{words}");
        }
        for words in ["find pointer", "where is my mouse"] {
            assert_eq!(first(words), Some("Show where the pointer is"), "{words}");
        }
        for words in ["keyboard", "layout", "input locale", "caps lock", "repeat"] {
            assert_eq!(first(words), Some("Keyboard Properties"), "{words}");
        }
        for words in ["language", "region", "regional and language options"] {
            assert_eq!(first(words), Some("Regional Options"), "{words}");
        }
        assert_eq!(first("nothing like this"), None);
        assert_eq!(first(" "), None);
    }

    #[test]
    fn an_address_can_be_typed() {
        assert_eq!(typed(" control panel "), Typed::To(Where::Home));
        assert_eq!(typed("panel"), Typed::Words("panel".into()));
        assert_eq!(
            typed("Control Panel/display properties"),
            Typed::Opens(Page("display"))
        );
        for (old, tab) in [("Displays", "settings"), ("appearance", "background")] {
            let expected = Typed::Address("display".into(), Some(tab.into()));
            assert_eq!(typed(old), expected);
        }
        assert_eq!(typed("Programs"), Typed::Words("Programs".into()));
        assert_eq!(typed("~/Projects"), Typed::Folder("~/Projects".into()));
        assert_eq!(
            typed("doma:settings/time/zone"),
            Typed::Address("time".into(), Some("zone".into()))
        );
    }

    #[test]
    fn old_categories_become_home_without_losing_search_or_the_open_pages() {
        let saved = serde_json::json!({"window": {
            "classic": false, "open": true, "shape": "details",
            "at": {"category":"devices"}, "back":["home", "search", "home"],
            "forward":["search", {"category":"time"}, "home"],
            "words": "printer", "tabs":{"display":2}, "selected":"mouse"
        }});
        let mut state = State::restored(Some(&saved)).unwrap();
        assert!(state.open && state.has_icons());
        assert_eq!(state.shape, Shape::Large, "the view comes from the profile");
        assert_eq!(state.tab("display"), 2);
        assert_eq!(state.chosen(), item_of("mouse"));
        assert_eq!(state.forward, [Where::Search]);
        assert!(state.go_back());
        assert_eq!(state.at, Where::Search);
        assert_eq!(state.words, "printer");
        assert!(state.go_forward());
        assert_eq!(state.at, Where::Home);
        assert!(
            serde_json::to_value(state)
                .unwrap()
                .get("classic")
                .is_none()
        );
    }

    #[test]
    fn back_and_forward_lead_through_the_places() {
        let mut state = State::default();
        assert!(state.go(Where::Search));
        assert!(!state.go(Where::Search));
        assert_eq!(state.address(), HOME);
        assert!(state.go_back());
        assert_eq!(state.at, Where::Home);
        assert!(!state.go_back());
        assert!(state.go_forward());
        assert_eq!(state.at, Where::Search);
    }
}
