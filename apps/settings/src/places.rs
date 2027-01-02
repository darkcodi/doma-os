//! Every place in Control Panel that Search can find, and the addresses that lead there.
//!
//! An address is `doma:settings/<page>` or `doma:settings/<page>/<place>`. The place is the last part of the ID of a
//! control on that page.

/// The key and the name of every page, in the order of the list.
pub const PAGES: &[(&str, &str)] = &[
    ("wifi", "Wi-Fi"),
    ("bluetooth", "Bluetooth"),
    ("tailscale", "Tailscale"),
    ("tray-icons", "Tray Icons"),
    ("display", "Display Properties"),
    ("keyboard", "Keyboard Properties"),
    ("mouse", "Mouse Properties"),
    ("power", "Power Options"),
    ("sound", "Sounds and Multimedia"),
    ("volume", "Volume Control"),
    ("time", "Date and time"),
    ("shortcuts", "Shortcuts"),
    ("storage", "Storage"),
    ("users", "Users and Passwords"),
    ("permissions", "App Permissions"),
    ("default-apps", "Default Programs"),
    ("protected-files", "Protected files"),
    ("starts", "Starts by Itself"),
    ("git", "Git"),
    ("region", "Regional Options"),
    ("security", "Security Settings"),
];

/// Pages that are tabs of another window now, with that window and the place of the tab. Their addresses go on working, because
/// keys, menus and other programs have them.
const MOVED: &[(&str, &str, &str)] = &[
    ("appearance", "display", "background"),
    ("displays", "display", "settings"),
    ("computers", "users", "recovery-key"),
];

/// The properties of a single app: `doma:settings/app/firefox`, and `doma:settings/app/firefox?internet` for one of its lists. Nobody can
/// search for them, because they are behind the app.
pub const APP: &str = "app";

/// Something that a person may look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub page: &'static str,
    /// Empty for the page itself.
    pub place: &'static str,
    /// What Search shows. The name of the page goes beside it.
    pub title: &'static str,
    /// Other words that people use for it, in small letters.
    pub words: &'static [&'static str],
}

impl Place {
    pub fn address(&self) -> String {
        match self.place {
            "" => format!("doma:settings/{}", self.page),
            place => format!("doma:settings/{}/{place}", self.page),
        }
    }

    /// The name of the page it is on.
    pub fn page_name(&self) -> &'static str {
        page_name(self.page).unwrap_or(self.page)
    }
}

pub fn page_name(key: &str) -> Option<&'static str> {
    PAGES.iter().find(|(k, _)| *k == key).map(|(_, name)| *name)
}

const fn place(
    page: &'static str,
    place: &'static str,
    title: &'static str,
    words: &'static [&'static str],
) -> Place {
    Place {
        page,
        place,
        title,
        words,
    }
}

pub const PLACES: &[Place] = &[
    place(
        "wifi",
        "",
        "Wi-Fi",
        &["network", "internet", "wlan", "wireless"],
    ),
    place(
        "bluetooth",
        "",
        "Bluetooth",
        &["headphones", "headset", "mouse", "keyboard", "pair"],
    ),
    place(
        "tailscale",
        "",
        "Tailscale",
        &[
            "private network",
            "vpn",
            "remote",
            "devices",
            "network places",
        ],
    ),
    place(
        "tailscale",
        "exit-node",
        "Exit node",
        &["vpn", "tailscale", "private network", "internet"],
    ),
    place(
        "tailscale",
        "incoming",
        "Connections from other devices",
        &["tailscale", "firewall", "private network", "incoming"],
    ),
    place(
        "tray-icons",
        "",
        "Tray Icons",
        &["taskbar", "notification area", "hide icons", "show icons"],
    ),
    place(
        "display",
        "",
        "Display Properties",
        &["desktop", "themes", "properties"],
    ),
    place(
        "display",
        "background",
        "Appearance",
        &["look", "desktop", "themes"],
    ),
    place(
        "display",
        "wallpaper",
        "Wallpaper",
        &["background", "picture", "desktop"],
    ),
    place(
        "display",
        "screen-saver",
        "Screen saver",
        &[
            "lock screen",
            "screensaver",
            "slide show",
            "slideshow",
            "photos",
            "idle",
        ],
    ),
    place(
        "display",
        "password",
        "Lock screen",
        &[
            "password",
            "lock",
            "auto lock",
            "automatic lock",
            "lock timeout",
            "screen saver",
            "idle",
        ],
    ),
    place(
        "display",
        "settings",
        "Displays",
        &["screen", "monitor", "resolution", "scale", "layout"],
    ),
    place(
        "display",
        "night-light",
        "Night light",
        &["warm", "blue light", "evening"],
    ),
    place(
        "mouse",
        "",
        "Mouse Properties",
        &[
            "mouse",
            "pointer",
            "pointing device",
            "buttons",
            "trackball",
            "mouse settings",
        ],
    ),
    place(
        "mouse",
        "hand",
        "Left-handed or right-handed",
        &[
            "mouse",
            "buttons",
            "swap",
            "switch primary and secondary buttons",
        ],
    ),
    place(
        "mouse",
        "opens",
        "What opens files and folders",
        &[
            "single-click",
            "one click",
            "double-click",
            "folder options",
        ],
    ),
    place(
        "mouse",
        "double-click",
        "Speed of a double-click",
        &["double-click speed", "doubleclick", "mouse"],
    ),
    place(
        "mouse",
        "pointers",
        "Size of the pointer",
        &[
            "pointer size",
            "pointers",
            "large cursor",
            "cursor size",
            "larger",
            "big",
            "mouse",
        ],
    ),
    place(
        "mouse",
        "ctrl",
        "Show where the pointer is",
        &[
            "find pointer",
            "find my mouse",
            "where is my mouse",
            "show location of pointer",
            "lost cursor",
            "ctrl",
        ],
    ),
    place(
        "mouse",
        "speed",
        "Speed of the mouse",
        &[
            "pointer speed",
            "pointer options",
            "motion",
            "slow",
            "fast",
            "sensitivity",
        ],
    ),
    place(
        "mouse",
        "acceleration",
        "Acceleration of the mouse",
        &["enhance pointer precision", "pointer options"],
    ),
    place(
        "mouse",
        "wheel",
        "Direction of the wheel",
        &[
            "scroll",
            "scrolling",
            "natural scrolling",
            "reverse",
            "mouse",
        ],
    ),
    place(
        "mouse",
        "touchpad",
        "Touchpad",
        &["trackpad", "precision touchpad", "turn off", "mouse"],
    ),
    place(
        "mouse",
        "tap",
        "Tapping on the touchpad",
        &["tap to click", "trackpad", "taps", "right button"],
    ),
    place(
        "mouse",
        "scrolling",
        "Scrolling with two fingers",
        &[
            "scroll",
            "natural scrolling",
            "touchpad",
            "trackpad",
            "gestures",
        ],
    ),
    place(
        "mouse",
        "trackpoint",
        "TrackPoint",
        &["pointing stick", "ultranav", "nub", "mouse"],
    ),
    place(
        "mouse",
        "middle-button",
        "Middle button of the TrackPoint",
        &["scroll", "scrolling", "pointing stick"],
    ),
    place(
        "power",
        "",
        "Power Options",
        // Search doesn't know whether this computer has a battery and a lid, so these are no places of their own.
        &[
            "battery",
            "batteries",
            "battery saver",
            "battery health",
            "ups",
            "uninterruptible power supply",
            "low battery",
            "lid",
            "closing the lid",
            "close the lid",
            "sleep",
            "standby",
            "hibernate",
            "hibernation",
            "suspend",
            "charging",
            "charge limit",
            "stop charging",
            "power mode",
            "performance",
            "balanced",
            "power plan",
            "power scheme",
            "power saver",
            "save power",
            "saving power",
            "energy",
            "brightness",
            "dim the display",
            "darker display",
        ],
    ),
    place(
        "power",
        "awake",
        "Stay awake",
        &[
            "presentation",
            "caffeine",
            "don't sleep",
            "dont sleep",
            "keep awake",
            "screen",
            "display",
            "film",
        ],
    ),
    place(
        "power",
        "displays-off",
        "When the displays switch off",
        &[
            "screen",
            "screen timeout",
            "screen off",
            "turn off the screen",
            "monitor",
            "dark",
            "turn off",
            "power",
        ],
    ),
    place(
        "power",
        "sleep",
        "When this computer sleeps",
        &["standby", "suspend", "power"],
    ),
    place(
        "power",
        "power-button",
        "What the power button does",
        &["shut down", "turn off", "key", "moon"],
    ),
    place(
        "sound",
        "",
        "Sounds and Multimedia",
        &[
            "sound",
            "audio",
            "volume",
            "loudspeakers",
            "speakers",
            "headphones",
            "headset",
            "microphone",
            "mixer",
            "sounds and audio devices",
        ],
    ),
    place(
        "sound",
        "sounds",
        "Sounds for what happens",
        &[
            "sounds",
            "system sounds",
            "startup sound",
            "beep",
            "ding",
            "chime",
            "bells",
            "notification sound",
        ],
    ),
    place(
        "sound",
        "on",
        "Play Doma's sounds",
        &["mute sounds", "turn off sounds", "silence", "quiet", "beep"],
    ),
    place(
        "sound",
        "output",
        "Loudspeakers",
        &["speakers", "headphones", "headset", "playback", "volume"],
    ),
    place(
        "sound",
        "input",
        "Microphone",
        &["headset", "recording", "level", "calls"],
    ),
    place(
        "sound",
        "test",
        "Test the loudspeakers",
        &["speakers", "headphones", "no sound"],
    ),
    place(
        "sound",
        "devices",
        "Sound devices",
        &["sound card", "headset", "audio", "hardware"],
    ),
    place(
        "volume",
        "",
        "Volume Control",
        &["mixer", "volume", "loud", "mute", "sound of an app"],
    ),
    place(
        "keyboard",
        "",
        "Keyboard Properties",
        &[
            "layout",
            "layouts",
            "input locale",
            "input language",
            "input method",
            "caps lock",
            "num lock",
            "repeat",
            "repeat rate",
            "language bar",
            "text services",
        ],
    ),
    place(
        "keyboard",
        "repeat-after",
        "How held keys repeat",
        &["repeat delay", "repeat rate", "keyboard", "speed"],
    ),
    place(
        "keyboard",
        "num-lock",
        "Num Lock after the start",
        &["number pad", "numbers", "keyboard"],
    ),
    place(
        "keyboard",
        "layouts",
        "Keyboard layouts",
        &[
            "layout",
            "keyboard",
            "language",
            "input locales",
            "qwerty",
            "qwertz",
            "azerty",
        ],
    ),
    place(
        "keyboard",
        "add",
        "Add a keyboard layout",
        &["layout", "language", "input locale"],
    ),
    place(
        "keyboard",
        "next-layout",
        "Keys that change the layout",
        &["keyboard", "switch layout", "super+space", "input locale"],
    ),
    place(
        "keyboard",
        "caps-lock",
        "What Caps Lock does",
        &["capitals", "shift lock", "ctrl", "esc", "keyboard"],
    ),
    place(
        "region",
        "",
        "Regional Options",
        &[
            "region",
            "language",
            "locale",
            "regional and language options",
            "regional settings",
            "country",
            "formats",
        ],
    ),
    place(
        "region",
        "language",
        "Language of your apps",
        &["locale", "translation", "region"],
    ),
    place(
        "region",
        "formats",
        "Numbers, times and dates",
        &[
            "formats",
            "region",
            "locale",
            "currency",
            "paper",
            "first day of the week",
            "24 hours",
        ],
    ),
    place(
        "time",
        "",
        "Date and time",
        &["clock", "time", "date", "time zone", "timezone"],
    ),
    place(
        "time",
        "zone",
        "Time zone",
        &["timezone", "clock", "city", "country", "utc", "travel"],
    ),
    place(
        "time",
        "automatic",
        "Set the time from the internet",
        &["clock", "automatic", "ntp", "wrong time"],
    ),
    place(
        "shortcuts",
        "",
        "Shortcuts",
        &[
            "keys",
            "keyboard",
            "hotkey",
            "key combination",
            "move window to other display",
            "half of the screen",
            "windows side by side",
            "snap",
        ],
    ),
    place(
        "shortcuts",
        "add",
        "New shortcut",
        &["keys", "keyboard", "hotkey"],
    ),
    place("storage", "", "Storage", &["disk", "space", "free", "full"]),
    place(
        "storage",
        "versions",
        "How long earlier versions stay",
        &["history", "days"],
    ),
    place(
        "storage",
        "cleared",
        "How long temporary files stay",
        &["temporary", "days", "reboot"],
    ),
    place(
        "storage",
        "show-cleared",
        "Cleared away",
        &["temporary", "restore", "lost"],
    ),
    place(
        "users",
        "recovery-key",
        "Recovery key",
        &["password", "secrets", "lost", "24 words"],
    ),
    place(
        "users",
        "",
        "Users and Passwords",
        &[
            "user",
            "users",
            "user accounts",
            "account",
            "accounts",
            "password",
            "passwords",
            "sign in",
            "sign-in",
            "log in",
            "login",
        ],
    ),
    place(
        "users",
        "password",
        "Change your password",
        &["password", "passwd", "new password", "sign in"],
    ),
    place(
        "users",
        "name",
        "Your name",
        &["name", "full name", "user name", "account", "rename"],
    ),
    place(
        "users",
        "picture",
        "Your picture",
        &["picture", "account picture", "avatar", "photo", "user"],
    ),
    place(
        "starts",
        "",
        "Starts by Itself",
        &[
            "startup",
            "autostart",
            "put away",
            "security",
            "virus",
            "malware",
            "services",
            "hooks",
        ],
    ),
    place(
        "starts",
        "allowed",
        "What may start by itself",
        &["startup", "autostart", "allowed", "services", "hooks"],
    ),
    place(
        "security",
        "",
        "Security Settings",
        &[
            "security center",
            "local security policy",
            "safe",
            "protection",
            "turn off",
        ],
    ),
    place(
        "security",
        "ask-for-root",
        "Ask before a program becomes root",
        &["root", "sudo", "administrator", "uac"],
    ),
    place(
        "security",
        "new-projects",
        "Ask before a new project starts something",
        &["hooks", "project", "npm", "claude code"],
    ),
    place(
        "security",
        "keys-in-pushes",
        "Ask before a push with a key in it",
        &["git push", "token", "password", "secrets"],
    ),
    place(
        "security",
        "minimum-days",
        "Leave out packages that are too new",
        &["cargo", "npm", "crates", "minimum age", "days"],
    ),
    place(
        "permissions",
        "",
        "App Permissions",
        &[
            "permission",
            "allow",
            "isolation",
            "sandbox",
            "privacy",
            "who can read",
            "internet access",
            "firewall",
            "block",
        ],
    ),
    place(
        "permissions",
        "folders",
        "Which apps can reach a folder",
        &["permissions", "privacy", "secret", "folder access"],
    ),
    place(
        "permissions",
        "camera",
        "Which apps may use the camera",
        &["permissions", "privacy", "webcam", "turn off the camera"],
    ),
    place(
        "permissions",
        "microphone",
        "Which apps may use the microphone",
        &["permissions", "privacy", "turn off the microphone"],
    ),
    place(
        "default-apps",
        "",
        "Default Programs",
        &[
            "default apps",
            "default browser",
            "web browser",
            "file types",
            "file associations",
            "protocols",
            "open with",
        ],
    ),
    place(
        "default-apps",
        "web",
        "Web browser",
        &["default browser", "links", "http", "firefox", "chrome"],
    ),
    place(
        "default-apps",
        "mail",
        "App for e-mail",
        &["default mail", "mailto", "e-mail client"],
    ),
    place(
        "default-apps",
        "files",
        "Which app opens a kind of file or link",
        &[
            "file types",
            "file associations",
            "protocols",
            "protocol handler",
            "url scheme",
            "extensions",
            "open with",
        ],
    ),
    place(
        "default-apps",
        "ask",
        "Ask before an app takes over links or files",
        &["default apps", "protocols", "hijack", "security"],
    ),
    place(
        "protected-files",
        "",
        "Protected files",
        &[
            "security",
            "ssh keys",
            "secrets",
            "tokens",
            "passwords",
            "protect a folder",
            "who can open",
            "refused",
            "malware",
        ],
    ),
    place(
        "protected-files",
        "on",
        "Protect these files",
        &["protection", "turn off", "security"],
    ),
    place(
        "protected-files",
        "ssh-keys",
        "Which programs may open your SSH keys",
        &["ssh", "keys", "security"],
    ),
    place("git", "", "Git", &["repository", "push", "commit"]),
    place(
        "git",
        "private",
        "Address of your repository",
        &["repository", "remote", "backup", "restore"],
    ),
    place("git", "choose-key", "SSH key", &["key", "ssh"]),
];

/// Takes an address apart: the page, and the place on it. Also reads the ID of a control, `settings.storage.cleared`,
/// and the bare name of a page. `None` if it isn't about Control Panel.
pub fn read(address: &str) -> Option<(String, Option<String>)> {
    let rest = if let Some(rest) = address.strip_prefix("doma:settings") {
        rest.strip_prefix('/').or(rest.is_empty().then_some(""))?
    } else if let Some(id) = address.strip_prefix("settings.") {
        return from_id(id);
    } else {
        address
    };
    if let Some(app) = address.strip_prefix("doma:settings/app/") {
        return (!app.is_empty()).then(|| (APP.to_owned(), Some(app.to_owned())));
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = rest.trim_matches('/').splitn(2, '/');
    let page = parts.next().unwrap_or_default();
    at(page, parts.next().unwrap_or_default())
}

/// A page and a place on it, by the names that they have now. Without a place, a page that is a tab now leads to that.
fn at(page: &str, place: &str) -> Option<(String, Option<String>)> {
    // Somebody may type its name as it was written on the window.
    let page = page.to_lowercase();
    let (page, place) = match MOVED.iter().find(|(old, ..)| *old == page) {
        Some((_, now, tab)) if place.is_empty() => (*now, *tab),
        Some((_, now, _)) => (*now, place),
        None => (page.as_str(), place),
    };
    page_name(page)?;
    let place = (!place.is_empty()).then(|| place.to_owned());
    Some((page.to_owned(), place))
}

/// The part of a control's ID behind `settings.`. Some controls are named after a single thing and not after their page:
/// `settings.shortcut.add`, `settings.wallpaper.harbor`.
fn from_id(id: &str) -> Option<(String, Option<String>)> {
    let (first, rest) = id.split_once('.').unwrap_or((id, ""));
    let (page, place) = match first {
        "page" => (rest, ""),
        "shortcut" => ("shortcuts", rest),
        "wallpaper" | "wallpapers" => ("display", "wallpaper"),
        "night-light" => ("display", "night-light"),
        "screen-saver" => ("display", "screen-saver"),
        page => (page, rest),
    };
    at(page, place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_place_has_an_address_that_leads_back() {
        for place in PLACES {
            let (page, inside) = read(&place.address()).unwrap();
            assert_eq!(page, place.page);
            assert_eq!(inside.unwrap_or_default(), place.place);
        }
    }

    #[test]
    fn every_page_can_be_found_and_no_place_is_there_twice() {
        for (key, name) in PAGES {
            assert!(
                PLACES
                    .iter()
                    .any(|p| p.page == *key && p.place.is_empty() && p.title == *name)
            );
        }
        let addresses: BTreeSet<String> = PLACES.iter().map(Place::address).collect();
        assert_eq!(addresses.len(), PLACES.len());
        assert!(PLACES.iter().all(|p| page_name(p.page).is_some()));
    }

    /// Search shows each place with the icon that has the name of its page.
    #[test]
    fn every_page_has_an_icon_for_search() {
        for (page, _) in PAGES {
            assert!(doma_look::icon_names().any(|icon| icon == *page), "{page}");
        }
    }

    #[test]
    fn users_and_passwords_is_found_by_what_people_call_it() {
        for word in [
            "password",
            "user",
            "account",
            "name",
            "picture",
            "passwd",
            "user accounts",
        ] {
            let mut found = PLACES.iter().filter(|place| place.words.contains(&word));
            assert!(found.any(|place| place.page == "users"), "{word}");
        }
    }

    #[test]
    fn tailscale_is_found_by_what_people_call_it() {
        for word in ["tailscale", "vpn", "exit node", "private network"] {
            let named =
                |place: &&Place| place.title.to_lowercase() == word || place.words.contains(&word);
            let mut found = PLACES.iter().filter(named);
            assert!(found.any(|place| place.page == "tailscale"), "{word}");
        }
    }

    /// Search offers every place, so each has to lead to something.
    #[test]
    fn every_place_of_the_profile_leads_to_a_control() {
        use crate::testing::{Bench, Fake};
        let home = tempfile::tempdir().unwrap();
        let folders = crate::folders::Folders {
            home: home.path().into(),
            profile: home.path().into(),
        };
        let gallery = std::sync::Arc::new(crate::gallery::Look(doma_look::LookPlace::built_in()));
        let system = std::sync::Arc::new(crate::pages::devices::tests::system::Computer::default());
        let display = crate::pages::display::Display::new(folders.clone(), gallery, system);
        let mut pages = crate::pages::of_the_profile(
            &folders,
            std::sync::Arc::new(crate::testing::Always::default()),
        );
        pages.push(Box::new(display));
        let mut bench = Bench::new(Fake::new(), pages);
        bench.settle();
        let ours: Vec<&str> = bench.frame.keys().collect();
        for place in PLACES {
            // A whole tab leaves the keyboard where it is.
            let is_tab = MOVED.iter().any(|(_, _, tab)| *tab == place.place);
            if place.place.is_empty() || is_tab || !ours.contains(&place.page) {
                continue;
            }
            bench.focused = None;
            bench.act(|frame, cx| frame.open(&[place.address()], cx));
            assert!(bench.focused.is_some(), "{}", place.address());
        }
    }

    #[test]
    fn reads_addresses_names_and_ids() {
        let at = |page: &str, place: &str| {
            Some((
                page.to_owned(),
                (!place.is_empty()).then(|| place.to_owned()),
            ))
        };
        assert_eq!(read("doma:settings/shortcuts"), at("shortcuts", ""));
        assert_eq!(
            read("doma:settings/storage/cleared"),
            at("storage", "cleared")
        );
        assert_eq!(read("shortcuts"), at("shortcuts", ""));
        assert_eq!(read("settings.page.git"), at("git", ""));
        assert_eq!(read("settings.shortcut.add"), at("shortcuts", "add"));
        assert_eq!(
            read("settings.wallpaper.harbor"),
            at("display", "wallpaper")
        );
        assert_eq!(
            read("settings.night-light.warm"),
            at("display", "night-light")
        );
        assert_eq!(read("settings.storage.versions"), at("storage", "versions"));
    }

    /// Keys, the tray, the desktop and what people have pinned still have these.
    #[test]
    fn the_addresses_of_pages_that_are_tabs_now_lead_to_the_tabs() {
        for (old, place) in [
            ("doma:settings/displays", "settings"),
            ("doma:settings/displays/scale", "scale"),
            ("doma:settings/displays/night-light", "night-light"),
            ("doma:settings/appearance", "background"),
            ("doma:settings/appearance/wallpaper", "wallpaper"),
            ("settings.page.displays", "settings"),
            ("settings.displays.resolution", "resolution"),
            ("settings.wallpapers", "wallpaper"),
            ("settings.screen-saver.wait", "screen-saver"),
            ("Appearance", "background"),
            ("Displays", "settings"),
        ] {
            let expected = Some(("display".to_owned(), Some(place.to_owned())));
            assert_eq!(read(old), expected, "{old}");
        }
    }

    #[test]
    fn what_is_about_something_else_leads_nowhere() {
        for address in [
            "",
            "doma:settings",
            "doma:settings/",
            "doma:history",
            "doma:settingsx/git",
            "~/notes.txt",
            "settings.nothing.here",
            "/etc/passwd",
        ] {
            assert_eq!(read(address), None, "{address}");
        }
    }
}
