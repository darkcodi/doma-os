//! What is in Control Panel, and where one is in its window. What that looks like is in [`crate::view::panel`].

use crate::places::{self, PLACES};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Something with an icon in Control Panel.
#[derive(Debug, PartialEq)]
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
        ("bluetooth", "Bluetooth", "bluetooth"),
        Opens::Page("bluetooth"),
        "Headphones, mice and other devices without a cable.",
        &["add hardware", "mouse", "wireless headphones"],
    ),
    item(
        ("computers", "Computers", "computers"),
        Opens::Page("computers"),
        "The names of your computers, what is different on each, and the recovery key.",
        &["system", "computer name"],
    ),
    item(
        ("time", "Date and time", "time"),
        Opens::Page("time"),
        "The date, the time and the time zone.",
        &["clock"],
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
        "The repositories of your profile, and the key that opens them.",
        &["repository"],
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
            "power saver",
            "save power",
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
        ("services", "Services", "services"),
        Opens::Page("services"),
        "What runs in the background.",
        &["administrative tools"],
    ),
    item(
        ("share", "Share", "share"),
        Opens::App("share"),
        "Hands your setup to somebody else.",
        &["export", "publish"],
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
        "A private network of your computers and phones.",
        &["network connections", "vpn"],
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

/// Items that belong together, for somebody who knows what to do and not what it is called.
#[derive(Debug, PartialEq)]
pub struct Category {
    pub key: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub about: &'static str,
    pub items: &'static [&'static str],
    /// The words of a link, and where it leads.
    pub tasks: &'static [(&'static str, Opens)],
}

use Opens::{App, Page, Place as At};

/// In rows of two.
pub const CATEGORIES: &[Category] = &[
    Category {
        key: "appearance",
        name: "Appearance and Displays",
        icon: "appearance",
        about: "The wallpaper and your screens",
        items: &["display"],
        tasks: &[
            ("Change the wallpaper", At("display", "wallpaper")),
            ("Choose a screen saver", At("display", "screen-saver")),
            (
                "Change the resolution or the scale",
                At("display", "settings"),
            ),
            ("Arrange several displays", At("display", "settings")),
            ("Switch the night light on", At("display", "night-light")),
        ],
    },
    Category {
        key: "devices",
        name: "Printers and Other Devices",
        icon: "print",
        about: "Keyboard, mouse, sound and printing",
        items: &[
            "bluetooth",
            "devices",
            "keyboard",
            "mouse",
            "printers",
            "shortcuts",
            "sound",
        ],
        tasks: &[
            ("Make the pointer faster or slower", At("mouse", "speed")),
            ("Choose what the touchpad does", At("mouse", "touchpad")),
            ("Connect a Bluetooth device", Page("bluetooth")),
            ("Change the volume of an app", Page("volume")),
            ("Choose and try the microphone", At("sound", "input")),
            ("Choose the sounds of Doma", At("sound", "sounds")),
            ("Add a printer", App("printers")),
            ("Add a keyboard layout", At("keyboard", "add")),
            (
                "Choose how held keys repeat",
                At("keyboard", "repeat-after"),
            ),
            ("See which keys do what", Page("shortcuts")),
            ("Make a shortcut of your own", At("shortcuts", "add")),
        ],
    },
    Category {
        key: "network",
        name: "Network and Internet",
        icon: "internet",
        about: "Wi-Fi and your private network",
        items: &["tailscale", "wifi"],
        tasks: &[
            ("Connect to a Wi-Fi network", Page("wifi")),
            ("Reach your devices from everywhere", Page("tailscale")),
            (
                "Go to the internet through another device",
                At("tailscale", "exit-node"),
            ),
            (
                "Let other computers sign in to this one",
                At("services", "ssh"),
            ),
        ],
    },
    Category {
        key: "computers",
        name: "Computers and Git",
        icon: "computers",
        about: "Names, passwords and repositories",
        items: &["computers", "git", "users"],
        tasks: &[
            ("Change your password", At("users", "password")),
            ("Choose a picture for yourself", At("users", "picture")),
            ("Give this computer another name", At("computers", "name")),
            (
                "Write down the recovery key",
                At("computers", "recovery-key"),
            ),
            (
                "Get changes from other computers by itself",
                At("computers", "auto-get"),
            ),
            ("Choose where your profile is kept", At("git", "private")),
        ],
    },
    Category {
        key: "programs",
        name: "Programs",
        icon: "software",
        about: "Install, remove and update apps",
        items: &["software", "updates"],
        tasks: &[
            ("Install or remove an app", App("software")),
            ("Look for newer versions", App("updates")),
        ],
    },
    Category {
        key: "time",
        name: "Date and Time",
        icon: "time",
        about: "The clock, the time zone and the language",
        items: &["time", "region"],
        tasks: &[
            ("Change the date and the time", Page("time")),
            ("Choose another time zone", At("time", "zone")),
            ("Set the time from the internet", At("time", "automatic")),
            ("Choose the language of your apps", At("region", "language")),
            ("Choose how numbers and dates look", At("region", "formats")),
        ],
    },
    Category {
        key: "maintenance",
        name: "Performance and Maintenance",
        icon: "maintenance",
        about: "Power, disk space and services",
        items: &["events", "power", "services", "storage", "system"],
        tasks: &[
            ("See what this computer is", App("about")),
            ("Choose when this computer sleeps", At("power", "sleep")),
            (
                "Choose what the power button does",
                At("power", "power-button"),
            ),
            ("See what takes up the disk", Page("storage")),
            (
                "Choose how long temporary files stay",
                At("storage", "cleared"),
            ),
            (
                "Bring back what was cleared away",
                At("storage", "show-cleared"),
            ),
            ("Switch a service on or off", Page("services")),
            ("Find out what went wrong", App("events")),
        ],
    },
    Category {
        key: "changes",
        name: "Changes and History",
        icon: "history",
        about: "Commit, go back and share",
        items: &["history", "share", "changes"],
        tasks: &[
            ("Commit and push your changes", App("changes")),
            ("Go back to an earlier version", App("history")),
            ("Hand your setup to somebody else", App("share")),
        ],
    },
];

pub fn category_of(key: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|category| category.key == key)
}

/// Where one is in the window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Where {
    #[default]
    Home,
    Category(String),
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
    /// **Classic View**: the icons instead of the categories.
    pub classic: bool,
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
        State::deserialize(saved?.get("window")?).ok()
    }

    /// What is left when the last window has closed: only how the icons show.
    pub fn next_time(&self) -> State {
        State {
            classic: self.classic,
            shape: self.shape,
            ..State::default()
        }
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

    /// Whether the categories show, and not the icons.
    pub fn by_category(&self) -> bool {
        self.at == Where::Home && !self.classic
    }

    /// Whether the icons show.
    pub fn has_icons(&self) -> bool {
        self.at == Where::Home && self.classic
    }

    /// The row of the item that is selected.
    pub fn row(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        ITEMS.iter().position(|item| item.key == selected)
    }

    /// The tab in front of a page.
    pub fn tab(&self, page: &str) -> usize {
        self.tabs.get(page).copied().unwrap_or(0)
    }

    pub fn chosen(&self) -> Option<&'static Item> {
        item_of(self.selected.as_deref()?)
    }

    /// What the window is about: its name and its icon.
    pub fn title(&self) -> (&'static str, &'static str) {
        match &self.at {
            Where::Category(key) => category_of(key).map(|one| (one.name, one.icon)),
            Where::Home | Where::Search => None,
        }
        .unwrap_or((HOME, "settings"))
    }

    pub fn address(&self) -> String {
        match (&self.typed, self.title().0) {
            (Some(typed), _) => typed.clone(),
            (None, HOME) => HOME.into(),
            (None, name) => format!("{HOME}/{name}"),
        }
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
    if let Some(category) = CATEGORIES.iter().find(|category| same(category.name)) {
        return Typed::To(Where::Category(category.key.into()));
    }
    match places::read(name) {
        Some((page, place)) => Typed::Address(page, place),
        None => Typed::Words(name.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            App(app) => ITEMS.iter().any(|item| item.opens == App(app)),
            Page(page) => places::page_name(page).is_some(),
            At(page, place) => PLACES.iter().any(|p| (p.page, p.place) == (page, place)),
        };
        let tasks = CATEGORIES.iter().flat_map(|category| category.tasks);
        for (words, opens) in tasks {
            assert!(there(opens), "{words}");
        }
        for item in ITEMS {
            assert!(there(&item.opens), "{}", item.name);
        }
    }

    #[test]
    fn everything_is_in_one_category_and_by_name() {
        let all: BTreeSet<&str> = ITEMS.iter().map(|item| item.key).collect();
        let sorted: Vec<&str> = CATEGORIES.iter().flat_map(|c| c.items).copied().collect();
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
        assert_eq!(
            typed("Programs"),
            Typed::To(Where::Category("programs".into()))
        );
        assert_eq!(typed("~/Projects"), Typed::Folder("~/Projects".into()));
        assert_eq!(
            typed("doma:settings/time/zone"),
            Typed::Address("time".into(), Some("zone".into()))
        );
    }

    #[test]
    fn back_and_forward_lead_through_the_places() {
        let mut state = State::default();
        assert!(state.go(Where::Category("time".into())));
        assert!(!state.go(Where::Category("time".into())));
        assert_eq!(state.address(), "Control Panel/Date and Time");
        assert!(state.go_back());
        assert_eq!(state.at, Where::Home);
        assert!(!state.go_back());
        assert!(state.go_forward());
        assert_eq!(state.title(), ("Date and Time", "time"));
    }
}
