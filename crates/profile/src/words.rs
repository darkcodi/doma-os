//! Differences between setups, in plain words.
//!
//! Your changes, History and every review show these sentences. A review can be about a stranger's profile, so whatever
//! comes out of one is made visible first: a name or command can't hide a part of itself or pretend to be another line.

use crate::{
    Activation, ActsByItself, Difference, FileRule, Fit, FolderState, Format, Kernel, Minutes,
    Percent, PowerAction, Problems, Profile, Schema, Setup, Shortcut, SoundChoice, SoundEvent,
    Wallpaper, activation_of, acts_by_itself, check_folder, file_rule, folder_state, from_doma,
    gone, setting_for,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Turns the name of an app in nixpkgs into the one people know. [`app_title`] does, and so can Software's catalog.
pub type Titles<'a> = &'a dyn Fn(&str) -> String;

/// What changes on one computer between two setups. Sensitive settings come first, in the order of docs/SECURITY.md.
///
/// Everything else follows in a fixed order: apps, services, shortcuts, looks, the system, folders and files, and what
/// only matters to its owner. The same two setups always give the same list.
pub fn differences(old: &Setup, new: &Setup) -> Vec<Difference> {
    differences_with(old, new, &app_title)
}

/// Like [`differences`], with app titles from somewhere else.
pub fn differences_with(old: &Setup, new: &Setup, titles: Titles) -> Vec<Difference> {
    let shared = shared_titles([old, new], titles);
    let mut said = compare(old, new, &|app| told_apart(app, &shared, titles));
    said.sort_by_key(|s| s.rank);
    said.into_iter()
        .map(|s| s.difference(Vec::new(), false))
        .collect()
}

/// What a profile says for each of its computers.
#[derive(Debug, Clone, PartialEq)]
pub struct Setups {
    /// What they have in common. A new computer starts with this.
    pub common: Setup,
    pub computers: BTreeMap<String, Setup>,
}

impl Setups {
    pub fn of(profile: &Profile) -> Result<Setups, Problems> {
        let computers = profile.computers().into_iter();
        Ok(Setups {
            common: profile.setup(None)?,
            computers: computers
                .map(|name| profile.setup(Some(&name)).map(|setup| (name, setup)))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// What changes on all computers of a profile, such as "Blender installed on desktop".
///
/// A sentence names computers only if the difference isn't the same on all of them. With a single computer, none is ever
/// named. An edit that changes nothing on any computer isn't in the list: a comment, or a shared setting that every
/// computer has its own value for.
pub fn differences_everywhere(old: &Setups, new: &Setups, titles: Titles) -> Vec<Difference> {
    let several = old.computers.len().max(new.computers.len()) > 1;
    let added: Vec<&String> = missing_in(&new.computers, &old.computers);
    let removed: Vec<&String> = missing_in(&old.computers, &new.computers);
    let all = [old, new].into_iter().flat_map(|setups| {
        let computers = setups.computers.values();
        computers.chain([&setups.common])
    });
    let shared = shared_titles(all, titles);
    let titles: Titles = &|app| told_apart(app, &shared, titles);

    // A computer with a new name is still the same computer. With several of them, its setup proves it, or else what
    // it has of its own: that stays when something changes for all computers at the same time.
    let renamed = match (added.as_slice(), removed.as_slice()) {
        ([now], [before]) => {
            let setup = with_folder_of(&old.computers[*before], before, now);
            let its_own = |common: &Setup, setup: &Setup| compare(common, setup, titles);
            let sure = !several
                || setup == new.computers[*now]
                || its_own(&old.common, &setup) == its_own(&new.common, &new.computers[*now]);
            sure.then_some((*before, *now, setup))
        }
        _ => None,
    };

    let mut said: Vec<(Said, Vec<String>)> = Vec::new();
    let mut computer = |name: &str, what: String| {
        let said_so = Said::new(format!("computers.{name}"), rank::COMPUTERS, what);
        said.push((said_so, Vec::new()));
    };
    if let Some((before, now, _)) = &renamed {
        let what = format!("{} is now called {}", plain(before), plain(now));
        computer(now, what);
    } else if several {
        for name in &added {
            computer(name, format!("{} is new in your setup", plain(name)));
        }
        for name in &removed {
            computer(
                name,
                format!("{} isn't in your setup any more", plain(name)),
            );
        }
    }

    let everywhere = said.len();
    if new.computers.is_empty() {
        let there = old.computers.values().next().unwrap_or(&old.common);
        let there = if several { &old.common } else { there };
        said.extend(
            compare(there, &new.common, titles)
                .into_iter()
                .map(|s| (s, Vec::new())),
        );
    }
    for (name, setup) in &new.computers {
        let before = match &renamed {
            Some((_, now, setup)) if *now == name => setup,
            _ => old.computers.get(name).unwrap_or(&old.common),
        };
        for item in compare(before, setup, titles) {
            match said[everywhere..]
                .iter_mut()
                .find(|(other, _)| *other == item)
            {
                Some((_, computers)) => computers.push(name.clone()),
                None => said.push((item, vec![name.clone()])),
            }
        }
    }

    said.sort_by_key(|(s, _)| s.rank);
    said.into_iter()
        .map(|(s, computers)| {
            if computers.len() == new.computers.len() {
                s.difference(Vec::new(), false)
            } else {
                s.difference(computers, several)
            }
        })
        .collect()
}

/// The setup of a computer after its folder got another name. Its own pictures and certificates are in there.
fn with_folder_of(setup: &Setup, before: &str, now: &str) -> Setup {
    let mut setup = setup.clone();
    let (from, to) = (format!("hosts/{before}/"), format!("hosts/{now}/"));
    let wallpaper = setup.appearance.wallpaper.iter_mut().map(|w| &mut w.file);
    for file in wallpaper.chain(&mut setup.network.certificates) {
        if let Some(rest) = file.strip_prefix(&from) {
            *file = format!("{to}{rest}");
        }
    }
    setup
}

fn missing_in<'a>(
    these: &'a BTreeMap<String, Setup>,
    those: &BTreeMap<String, Setup>,
) -> Vec<&'a String> {
    these
        .keys()
        .filter(|name| !those.contains_key(*name))
        .collect()
}

/// The titles that more than one app in these setups has. nixpkgs offers some apps in several packages.
fn shared_titles<'a>(
    setups: impl IntoIterator<Item = &'a Setup>,
    titles: Titles,
) -> HashSet<String> {
    let apps: HashSet<&str> = setups
        .into_iter()
        .flat_map(|setup| {
            let shortcuts = setup.shortcuts.iter().filter_map(|s| s.open.as_ref());
            let startup = setup.startup.iter().filter_map(|s| s.open.as_ref());
            let opened = shortcuts
                .chain(startup)
                .filter(|name| own_title(name).is_none());
            setup.software.apps.iter().chain(opened)
        })
        .map(String::as_str)
        .collect();
    let mut with_title: HashMap<String, usize> = HashMap::new();
    for app in apps {
        *with_title.entry(titles(app)).or_default() += 1;
    }
    let shared = with_title.into_iter().filter(|(_, apps)| *apps > 1);
    shared.map(|(title, _)| title).collect()
}

/// "Blender", or "Godot (godot_4)" if there is another Godot to tell it from.
fn told_apart(app: &str, shared: &HashSet<String>, titles: Titles) -> String {
    let title = titles(app);
    if shared.contains(&title) {
        format!("{title} ({app})")
    } else {
        title
    }
}

/// The title of an app by its name in nixpkgs. Knows the well-known ones and makes the best of the others.
pub fn app_title(app: &str) -> String {
    if let Ok(at) = APPS.binary_search_by_key(&app, |(name, _)| name) {
        return APPS[at].1.into();
    }
    // `zcode.` and 32 digits: an app from a file.
    let app = match app.split_once('.') {
        Some((name, digits))
            if digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            name
        }
        _ => app,
    };
    // `kdePackages.kate` is Kate. The set it comes from says nothing to anyone.
    capital(app.rsplit('.').next().unwrap_or(app))
}

/// Sorted by name, for the binary search.
const APPS: &[(&str, &str)] = &[
    ("ardour", "Ardour"),
    ("audacity", "Audacity"),
    ("bitwarden-desktop", "Bitwarden"),
    ("blender", "Blender"),
    ("brave", "Brave"),
    ("calibre", "calibre"),
    ("chromium", "Chromium"),
    ("cudatext", "CudaText"),
    ("darktable", "darktable"),
    ("digikam", "digiKam"),
    ("discord", "Discord"),
    ("element-desktop", "Element"),
    ("ffmpeg", "FFmpeg"),
    ("filezilla", "FileZilla"),
    ("firefox", "Firefox"),
    ("firefox-esr", "Firefox ESR"),
    ("freecad", "FreeCAD"),
    ("ghostty", "Ghostty"),
    ("gimp", "GIMP"),
    ("git", "Git"),
    ("godot", "Godot"),
    ("godot_4", "Godot"),
    ("google-chrome", "Google Chrome"),
    ("handbrake", "HandBrake"),
    ("imagemagick", "ImageMagick"),
    ("inkscape", "Inkscape"),
    ("intellij-idea", "IntelliJ IDEA"),
    ("intellij-idea-oss", "IntelliJ IDEA"),
    ("kdePackages.kdenlive", "Kdenlive"),
    ("keepassxc", "KeePassXC"),
    ("kicad", "KiCad"),
    ("krita", "Krita"),
    ("libreoffice", "LibreOffice"),
    ("libreoffice-stable", "LibreOffice"),
    ("lmms", "LMMS"),
    ("mpv", "mpv"),
    ("musescore", "MuseScore"),
    ("neovim", "Neovim"),
    ("nodejs", "Node.js"),
    ("obs-studio", "OBS Studio"),
    ("obsidian", "Obsidian"),
    ("onlyoffice-desktopeditors", "ONLYOFFICE"),
    ("openscad", "OpenSCAD"),
    ("prusa-slicer", "PrusaSlicer"),
    ("qbittorrent", "qBittorrent"),
    ("rawtherapee", "RawTherapee"),
    ("scribus", "Scribus"),
    ("signal-desktop", "Signal"),
    ("slack", "Slack"),
    ("spotify", "Spotify"),
    ("steam", "Steam"),
    ("sublime4", "Sublime Text"),
    ("synfigstudio", "Synfig Studio"),
    ("telegram-desktop", "Telegram"),
    ("thunderbird", "Thunderbird"),
    ("tor-browser", "Tor Browser"),
    ("ungoogled-chromium", "ungoogled-chromium"),
    ("vim", "Vim"),
    ("vlc", "VLC"),
    ("vscode", "Visual Studio Code"),
    ("vscodium", "VSCodium"),
    ("wireshark", "Wireshark"),
    ("xournalpp", "Xournal++"),
    ("zed-editor", "Zed"),
    ("zoom-us", "Zoom"),
    ("zotero", "Zotero"),
];

/// Doma's own programs, which a shortcut names without them being in `software.apps`.
const OWN: &[(&str, &str)] = &[
    ("about", "System Properties"),
    ("builds", "Build Monitor"),
    ("mail", "Mail"),
    ("calculator", "Calculator"),
    ("paint", "Paint"),
    ("changes", "Your changes"),
    ("devices", "Device Manager"),
    ("events", "Event Viewer"),
    ("printers", "Printers"),
    ("services", "Services"),
    ("tasks", "Task Manager"),
    ("explorer", "Explorer"),
    ("loose-keys", "Keys in your files"),
    ("history", "History"),
    ("keys", "Doma Keys"),
    ("known-holes", "Known holes"),
    ("minesweeper", "Minesweeper"),
    ("notepad", "Notepad"),
    ("search", "Search"),
    ("settings", "Control Panel"),
    ("software", "Software"),
    ("solitaire", "Solitaire"),
    ("terminal", "Terminal"),
    ("updates", "Doma Update"),
    ("viewer", "Picture Viewer"),
    ("snipping", "Snipping Tool"),
];

fn own_title(name: &str) -> Option<&'static str> {
    let own = OWN.iter().find(|(own, _)| *own == name);
    own.map(|(_, title)| *title)
}

fn capital(name: &str) -> String {
    let name = plain(name);
    let mut letters = name.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => name,
    }
}

/// Where a difference stands in the list. The sensitive ones follow docs/SECURITY.md, "Sensitive settings".
mod rank {
    pub const BUILD: u8 = 0;
    pub const CACHE: u8 = 1;
    pub const REMOTE: u8 = 2;
    pub const COMMAND: u8 = 3;
    pub const NETWORK: u8 = 4;
    pub const USER: u8 = 5;
    pub const LOCK: u8 = 6;
    pub const LID: u8 = 7;
    /// Doma no longer asks about something that could do harm.
    pub const ASK: u8 = 8;
    /// Another app gets the files and links that somebody opens, such as an address with a sign-in.
    pub const OPENER: u8 = 9;
    /// From here on, nothing is sensitive.
    pub const APP: u8 = 10;
    pub const SERVICE: u8 = 11;
    pub const SHORTCUT: u8 = 12;
    pub const STARTUP: u8 = 13;
    pub const LOOK: u8 = 14;
    pub const SYSTEM: u8 = 15;
    pub const FOLDER: u8 = 16;
    pub const FILE: u8 = 17;
    pub const WIFI: u8 = 18;
    pub const COMPUTERS: u8 = 19;
    pub const OWNER: u8 = 20;
}

/// One difference before it is known which computers it is for.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    key: String,
    /// "Blender installed", or "Wallpaper" with its value behind.
    what: String,
    /// What stands between `what` and the value, and the value.
    value: Option<(&'static str, String)>,
    rank: u8,
}

impl Said {
    fn new(key: impl Into<String>, rank: u8, what: impl Into<String>) -> Said {
        Said {
            key: key.into(),
            what: what.into(),
            value: None,
            rank,
        }
    }

    /// "Wallpaper" + ": " + "harbor.jpg"
    fn then(mut self, link: &'static str, value: impl Into<String>) -> Said {
        self.value = Some((link, value.into()));
        self
    }

    /// "Blender installed on desktop", "Wallpaper on thinkpad: harbor-small.jpg"
    fn difference(self, computers: Vec<String>, name_them: bool) -> Difference {
        let mut text = self.what;
        let named = name_them && !computers.is_empty();
        if named {
            let names: Vec<String> = computers.iter().map(|name| plain(name)).collect();
            text = format!("{text} on {}", and(&names));
        }
        if let Some((link, value)) = self.value {
            // "Printing on", but not "Printing on thinkpad on".
            let link = if named && link == " " { ": " } else { link };
            text = format!("{text}{link}{value}");
        }
        Difference {
            // What isn't a setting, such as the list of computers, needs no build.
            activation: activation_of(&self.key).unwrap_or(Activation::Live),
            key: self.key,
            text,
            sensitive: self.rank < rank::APP,
            computers,
        }
    }
}

fn on_or_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A new signing key is sensitive. Choosing a different tab in Software isn't.
fn repositories_changed(old: &Setup, new: &Setup) -> bool {
    let old = old.preferences("software");
    let new = new.preferences("software");
    let extrepo = |settings: &serde_json::Value| settings["extrepo"].as_bool().unwrap_or(true);
    let old_extra = old["extra"].as_array().into_iter().flatten();
    let new_extra = new["extra"].as_array().into_iter().flatten();
    extrepo(&old) != extrepo(&new) || old_extra.ne(new_extra)
}

fn compare(old: &Setup, new: &Setup, titles: Titles) -> Vec<Said> {
    let mut said = Vec::new();
    let out = &mut said;
    build(old, new, out);
    apps(old, new, titles, out);
    apps_from_files(old, new, out);
    services(old, new, out);
    service_start(old, new, out);
    packages(old, new, out);
    printer_drivers(old, new, out);
    shortcuts(old, new, titles, out);
    startup(old, new, titles, out);
    let apps: BTreeSet<_> = old
        .preferences
        .keys()
        .chain(new.preferences.keys())
        .collect();
    for app in apps {
        if old.preferences.get(app) != new.preferences.get(app) {
            if app == "software" && repositories_changed(old, new) {
                out.push(Said::new(
                    "preferences.software",
                    rank::CACHE,
                    "Debian package sources changed",
                ));
                continue;
            }
            let name = match app.as_str() {
                "dialogs" => "File dialog",
                "watcher" => "Task Manager priority",
                "print" => "Print",
                _ => own_title(app).unwrap_or("App"),
            };
            out.push(Said::new(
                format!("preferences.{app}"),
                rank::LOOK,
                format!("{name} settings changed"),
            ));
        }
    }
    for (changed, key, rank, text) in [
        (
            old.mail != new.mail,
            "mail",
            rank::USER,
            "Mail settings changed",
        ),
        (
            old.build_monitor != new.build_monitor,
            "build-monitor",
            rank::LOOK,
            "Build Monitor layout changed",
        ),
        (
            old.tray_icons != new.tray_icons,
            "tray-icons",
            rank::LOOK,
            "Tray icon settings changed",
        ),
        (
            old.build_server != new.build_server,
            "build-server",
            rank::NETWORK,
            "Build server settings changed",
        ),
        (
            old.build_tools != new.build_tools,
            "build-tools",
            rank::COMMAND,
            "Build tools changed",
        ),
    ] {
        if changed {
            out.push(Said::new(key, rank, text.to_owned()));
        }
    }
    looks(old, new, out);
    start_menu(old, new, titles, out);
    if old.taskbar != new.taskbar {
        let what = match &new.taskbar {
            None => "The usual apps are pinned to the taskbar".to_owned(),
            Some(bar) if bar.pins.is_empty() => "No apps are pinned to the taskbar".to_owned(),
            Some(bar) => {
                let names = bar
                    .pins
                    .iter()
                    .map(|id| by_desktop_file(id, titles))
                    .collect::<Vec<_>>();
                format!("Pinned to the taskbar: {}", names.join(", "))
            }
        };
        out.push(Said::new("taskbar", rank::LOOK, what));
    }
    open_with(old, new, titles, out);
    system(old, new, out);
    network(old, new, out);
    folders(old, new, out);
    files(old, new, out);
    wifi(old, new, out);
    owner(old, new, out);
    said
}

/// Whether a Doma build is an official release, such as `1.0` or `1.1-rc1`. Anything else names the place of somebody's
/// code. The schema says what a release looks like, so that the two never disagree.
pub fn is_official_build(build: &str) -> bool {
    Format::Build.check(build).is_ok() && !build.contains([':', '/'])
}

fn build(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    if old.build == new.build {
        return;
    }
    let shown = address(&new.build);
    out.push(if is_official_build(&new.build) {
        Said::new("build", rank::SYSTEM, "Doma").then(" ", shown)
    } else {
        Said::new("build", rank::BUILD, "Doma from")
            .then(" ", format!("{shown}, not an official release"))
    });
}

fn apps(old: &Setup, new: &Setup, titles: Titles, out: &mut Vec<Said>) {
    let (added, removed) = changed(&old.software.apps, &new.software.apps);
    for (list, what) in [(added, "installed"), (removed, "removed")] {
        for app in list {
            // A catalog can hold other people's words, too.
            let what = format!("{} {what}", plain(&titles(app)));
            out.push(Said::new(format!("software.apps.{app}"), rank::APP, what));
        }
    }
    let (old, new) = (&old.software.flathub, &new.software.flathub);
    let both: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for app in both {
        let what = match (old.get(app), new.get(app)) {
            (None, _) => "installed from Flathub",
            (_, None) => "removed",
            (before, after) if before != after => "gets another version",
            _ => continue,
        };
        let what = format!("{} {what}", plain(&titles(&format!("flathub.{app}"))));
        out.push(Said::new(
            format!("software.flathub.{app}"),
            rank::APP,
            what,
        ));
    }
}

fn apps_from_files(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (old, new) = (&old.software.files, &new.software.files);
    let both: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for app in both {
        let (before, after) = (old.get(app), new.get(app));
        let what = match (before, after) {
            (None, _) => "installed from a file",
            (_, None) => "removed",
            (Some(a), Some(b)) if a.sha256 != b.sha256 => "gets another version",
            (Some(a), Some(b)) if a != b => "comes from another address",
            _ => continue,
        };
        // Somebody else has written it.
        let title = after.or(before).map_or("", |file| &*file.title);
        // Whoever can change an address chooses what runs here. To take one out does no harm.
        let rank = match after {
            Some(_) => rank::COMMAND,
            None => rank::APP,
        };
        out.push(Said::new(
            format!("software.files.{app}"),
            rank,
            format!("{} {what}", plain(title)),
        ));
    }
}

fn services(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let names: BTreeSet<&String> = old.services.keys().chain(new.services.keys()).collect();
    for name in names {
        let key = format!("services.{name}");
        // A setup from an older build doesn't name the switches that came later. They had their default.
        let default = Schema::current()
            .profile
            .iter()
            .find(|entry| entry.key == key)
            .and_then(|entry| entry.default.as_ref()?.as_bool());
        let switch = |setup: &Setup| setup.services.get(name).copied().or(default);
        let now = switch(new);
        // An older system still names a switch that is gone, and that is nothing to activate.
        let settled = gone(&key) && now != Some(true);
        if switch(old) == now || settled {
            continue;
        }
        // Nobody here can say what a switch from another build does. It could let someone in.
        let lets_someone_in =
            now == Some(true) && setting_for(&key).is_none_or(|setting| setting.sensitive);
        let rank = if lets_someone_in {
            rank::REMOTE
        } else {
            rank::SERVICE
        };
        let title = match name.as_str() {
            "tailscale-incoming" => "Incoming connections over Tailscale".into(),
            _ => capital(&name.replace('-', " ")),
        };
        out.push(match now {
            Some(on) => Said::new(key, rank, title).then(" ", on_or_off(on)),
            None => Said::new(key, rank, title).then(": ", "back to the default"),
        });
    }
}

fn printer_drivers(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (added, removed) = changed(&old.printing.drivers, &new.printing.drivers);
    for (list, what) in [(added, "installed"), (removed, "removed")] {
        for driver in list {
            // As its makers write it.
            let name = match driver.as_str() {
                "epson-escpr" => "Epson ESC/P-R".to_owned(),
                "epson-escpr2" => "Epson ESC/P-R 2".to_owned(),
                "splix" => "SpliX".to_owned(),
                other => plain(other),
            };
            let key = format!("printing.drivers.{driver}");
            let what = format!("Printer driver {name} {what}");
            out.push(Said::new(key, rank::SERVICE, what));
        }
    }
}

/// `Ctrl+Super+B` as people read it: `Ctrl + Super + B`.
fn keys(keys: &str) -> String {
    let keys = plain(keys);
    let (others, plus) = match keys.strip_suffix('+') {
        Some(others) => (others, Some("+")),
        None => (keys.as_str(), None),
    };
    let names = others.split('+').map(str::trim);
    let names = names.filter(|name| !name.is_empty()).chain(plus);
    names.collect::<Vec<_>>().join(" + ")
}

fn opens(name: &str, titles: Titles) -> String {
    own_title(name).map_or_else(|| plain(&titles(name)), String::from)
}

fn shortcuts(old: &Setup, new: &Setup, titles: Titles, out: &mut Vec<Said>) {
    // The keys are the identity. A checked profile has them once. If not, the last one counts.
    fn by_keys(setup: &Setup) -> BTreeMap<&str, &Shortcut> {
        let shortcuts = setup.shortcuts.iter();
        shortcuts.map(|s| (s.keys.as_str(), s)).collect()
    }
    let (old, new) = (by_keys(old), by_keys(new));
    for (pressed, shortcut) in &new {
        if old.get(pressed) == Some(shortcut) {
            continue;
        }
        let key = format!("shortcut.{pressed}");
        let pressed = keys(pressed);
        // A checked profile has only one of the three. If not, a command mustn't hide behind another one.
        let opens = shortcut.open.as_ref().map(|app| opens(app, titles));
        out.push(match (&shortcut.run, opens, &shortcut.action) {
            (Some(command), Some(app), _) => {
                Said::new(key, rank::COMMAND, format!("{pressed} opens {app} and"))
                    .then(" runs ", plain(command))
            }
            (Some(command), None, _) => {
                Said::new(key, rank::COMMAND, pressed).then(" runs ", plain(command))
            }
            (None, Some(app), _) => {
                Said::new(key, rank::SHORTCUT, format!("{pressed} opens {app}"))
            }
            (None, None, Some(action)) if action != "nothing" => {
                Said::new(key, rank::SHORTCUT, pressed).then(": ", plain(action).replace('-', " "))
            }
            (None, None, _) => Said::new(key, rank::SHORTCUT, format!("{pressed} does nothing")),
        });
    }
    for pressed in old.keys().filter(|pressed| !new.contains_key(*pressed)) {
        let what = format!("{} removed", keys(pressed));
        out.push(Said::new(
            format!("shortcut.{pressed}"),
            rank::SHORTCUT,
            what,
        ));
    }
}

/// The title of an app by the ID of its desktop file.
fn by_desktop_file(app: &str, titles: Titles) -> String {
    let id = app.strip_suffix(".desktop").unwrap_or(app);
    match id.matches('.').count() {
        0 => opens(id, titles),
        // `Proton 9.0`
        1 => capital(id),
        // `org.inkscape.Inkscape`
        _ => opens(id.rsplit('.').next().unwrap_or(id), titles),
    }
}

fn start_menu(old: &Setup, new: &Setup, titles: Titles, out: &mut Vec<Said>) {
    let (old, new) = (&old.start_menu, &new.start_menu);
    let apps: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for app in apps
        .into_iter()
        .filter(|app| old.get(*app) != new.get(*app))
    {
        let app_title = by_desktop_file(app, titles);
        let what = match new.get(app).map(String::as_str) {
            None => format!("{app_title} is where Doma puts it in the Start menu"),
            Some("") => format!("{app_title} is in no folder of the Start menu"),
            Some(folder) => format!(
                "{app_title} is in {} in the Start menu",
                plain(folder).replace('/', " › ")
            ),
        };
        let key = format!("start-menu.{app}");
        out.push(Said::new(key, rank::LOOK, what));
    }
}

fn open_with(old: &Setup, new: &Setup, titles: Titles, out: &mut Vec<Said>) {
    let (old, new) = (&old.open_with, &new.open_with);
    let kinds: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for kind in kinds
        .into_iter()
        .filter(|kind| old.get(*kind) != new.get(*kind))
    {
        let files = plain(&crate::files_called(kind));
        let what = match new.get(kind) {
            Some(app) => format!("{files} open with {}", by_desktop_file(app, titles)),
            None => format!("{files} open with the usual app again"),
        };
        out.push(Said::new(format!("open-with.{kind}"), rank::OPENER, what));
    }
}

fn service_start(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (old, new) = (&old.service_start, &new.service_start);
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for name in names
        .into_iter()
        .filter(|name| old.get(*name) != new.get(*name))
    {
        let what = match new.get(name).map(String::as_str) {
            Some("never") => "never starts",
            Some("when-needed") => "starts when something needs it",
            Some("by-itself") => "starts by itself",
            Some(_) => "starts in another way",
            None => "starts as usual again",
        };
        let what = format!("{} {what}", plain(name));
        out.push(Said::new(
            format!("service-start.{name}"),
            rank::SERVICE,
            what,
        ));
    }
}

fn packages(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (old, new) = (&old.packages, &new.packages);
    if old.minimum_days != new.minimum_days {
        let days = match new.minimum_days {
            0 => "any age".into(),
            1 => "1 day".into(),
            days => format!("{days} days"),
        };
        // To wait longer than before opens nothing.
        let rank = if new.minimum_days < old.minimum_days {
            rank::COMMAND
        } else {
            rank::SYSTEM
        };
        out.push(
            Said::new("packages.minimum-days", rank, "Minimum age of new packages")
                .then(": ", days),
        );
    }
    let names: BTreeSet<&String> = old.exceptions.keys().chain(new.exceptions.keys()).collect();
    for name in names {
        let what = match (old.exceptions.get(name), new.exceptions.get(name)) {
            (None, Some(why)) => format!("{} may be new: {}", plain(name), plain(why)),
            (Some(_), None) => format!("{} has to be old enough again", plain(name)),
            _ => continue,
        };
        out.push(Said::new(
            format!("packages.exceptions.{name}"),
            rank::SYSTEM,
            what,
        ));
    }
}

fn startup(old: &Setup, new: &Setup, titles: Titles, out: &mut Vec<Said>) {
    // One entry could name both, so each half counts for itself.
    let runs = |setup: &Setup| -> Vec<String> {
        let entries = setup.startup.iter();
        entries.filter_map(|s| s.run.clone()).collect()
    };
    let opened = |setup: &Setup| -> Vec<String> {
        let entries = setup.startup.iter();
        entries.filter_map(|s| s.open.clone()).collect()
    };

    let (before, now) = (runs(old), runs(new));
    let (added, removed) = changed(&before, &now);
    for (list, what, rank) in [
        (added, "Runs at sign-in", rank::COMMAND),
        (removed, "No longer runs at sign-in", rank::STARTUP),
    ] {
        for command in list {
            let key = format!("startup.run.{command}");
            out.push(Said::new(key, rank, what).then(": ", plain(command)));
        }
    }

    let (before, now) = (opened(old), opened(new));
    let (added, removed) = changed(&before, &now);
    for (list, what) in [(added, "opens"), (removed, "no longer opens")] {
        for app in list {
            let key = format!("startup.open.{app}");
            let what = format!("{} {what} at sign-in", opens(app, titles));
            out.push(Said::new(key, rank::STARTUP, what));
        }
    }
}

fn looks(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (before, now) = (&old.appearance.wallpaper, &new.appearance.wallpaper);
    if before != now {
        let value = match now {
            None => wallpaper(before.as_ref(), &new.appearance.shown()),
            Some(now) => wallpaper(before.as_ref(), now),
        };
        let said = Said::new("appearance.wallpaper", rank::LOOK, "Wallpaper");
        out.push(said.then(": ", value));
    }

    let (before, now) = (&old.night_light, &new.night_light);
    let mut night = |key: &str, link: &'static str, value: String| {
        let key = format!("night-light.{key}");
        out.push(Said::new(key, rank::LOOK, "Night light").then(link, value));
    };
    if before.on != now.on {
        night("on", " ", on_or_off(now.on).into());
    }
    if before.warmth != now.warmth {
        night("warmth", ": ", format!("{} K", now.warmth));
    }
    // Two setting_for, so two sentences. One for both would leave out the other's change.
    if before.from != now.from {
        night("from", " from ", plain(&now.from));
    }
    if before.to != now.to {
        night("to", " until ", plain(&now.to));
    }

    let (before, now) = (&old.away, &new.away);
    // Whoever needs a password later, or never, leaves the computer open for longer. Earlier is no harm.
    let rank = |what: &str, before: Minutes, now: Minutes| match (before, now) {
        (Minutes::After(before), Minutes::After(now)) if now <= before => rank::LOOK,
        (Minutes::Never, _) => rank::LOOK,
        _ if what == PASSWORD => rank::LOCK,
        _ => rank::LOOK,
    };
    let mut away = |key: &str, what: &str, (before, now): (Minutes, Minutes), when: &str| {
        if before != now {
            let value = format!("{}{when}", after(now));
            out.push(Said::new(key, rank(what, before, now), what).then(" ", value));
        }
    };
    away("away.picture", PICTURE, (before.picture, now.picture), "");
    // Whoever is asked for this has to know that it isn't all.
    let when = match now.password == new.away_on_battery.password {
        true => "",
        false => " while plugged in",
    };
    let password = (before.password, now.password);
    away("away.password", PASSWORD, password, when);
    let displays_off = (before.displays_off, now.displays_off);
    away("away.displays-off", DISPLAYS_OFF, displays_off, "");
    away("away.sleep", SLEEP, (before.sleep, now.sleep), "");
    let (before, now) = (&old.away_on_battery, &new.away_on_battery);
    for (name, what, times) in [
        ("picture", PICTURE, (before.picture, now.picture)),
        ("password", PASSWORD, (before.password, now.password)),
        (
            "displays-off",
            DISPLAYS_OFF,
            (before.displays_off, now.displays_off),
        ),
        ("sleep", SLEEP, (before.sleep, now.sleep)),
    ] {
        away(
            &format!("away-on-battery.{name}"),
            what,
            times,
            " on battery",
        );
    }
    screen_saver(old, new, out);
    sounds(old, new, out);
    power(old, new, out);
    pointing(old, new, out);
    keyboard(old, new, out);
}

/// Mice, touchpads and TrackPoints.
fn pointing(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let mut said = |differs: bool, key: &str, what: &str, value: &str| {
        if differs {
            out.push(Said::new(key, rank::SYSTEM, what).then(": ", value.to_owned()));
        }
    };
    let speed = |speed: i32| {
        if speed == 0 {
            "0".into()
        } else {
            format!("{speed:+}")
        }
    };

    let (was, is) = (&old.mouse, &new.mouse);
    let value = if is.left_handed {
        "left-handed"
    } else {
        "right-handed"
    };
    said(
        was.left_handed != is.left_handed,
        "mouse.left-handed",
        "Buttons of the mouse",
        value,
    );
    let value = if is.one_click {
        "one click"
    } else {
        "a double-click"
    };
    said(
        was.one_click != is.one_click,
        "mouse.one-click",
        "What opens files and folders",
        value,
    );
    let value = format!("within {} milliseconds", is.double_click);
    said(
        was.double_click != is.double_click,
        "mouse.double-click",
        "Double-click",
        &value,
    );
    said(
        was.speed != is.speed,
        "mouse.speed",
        "Speed of the mouse",
        &speed(is.speed),
    );
    let value = on_or_off(is.acceleration);
    said(
        was.acceleration != is.acceleration,
        "mouse.acceleration",
        "Acceleration of the mouse",
        value,
    );
    let value = if is.reverse_wheel {
        "turned around"
    } else {
        "as usual"
    };
    said(
        was.reverse_wheel != is.reverse_wheel,
        "mouse.reverse-wheel",
        "Direction of the wheel",
        value,
    );
    said(
        was.pointer_size != is.pointer_size,
        "mouse.pointer-size",
        "Size of the pointer",
        &is.pointer_size.title().to_lowercase(),
    );
    let value = on_or_off(is.ctrl_shows_pointer);
    said(
        was.ctrl_shows_pointer != is.ctrl_shows_pointer,
        "mouse.ctrl-shows-pointer",
        "Ctrl twice shows the pointer",
        value,
    );

    let (was, is) = (&old.touchpad, &new.touchpad);
    said(was.on != is.on, "touchpad.on", "Touchpad", on_or_off(is.on));
    let value = on_or_off(!is.off_with_mouse);
    said(
        was.off_with_mouse != is.off_with_mouse,
        "touchpad.off-with-mouse",
        "Touchpad while a mouse is plugged in",
        value,
    );
    let value = on_or_off(!is.ignore_while_typing);
    said(
        was.ignore_while_typing != is.ignore_while_typing,
        "touchpad.ignore-while-typing",
        "Touchpad while somebody types",
        value,
    );
    said(
        was.speed != is.speed,
        "touchpad.speed",
        "Speed of the touchpad",
        &speed(is.speed),
    );
    let value = if is.tap { "a click" } else { "nothing" };
    said(
        was.tap != is.tap,
        "touchpad.tap",
        "A tap on the touchpad",
        value,
    );
    said(
        was.right_button != is.right_button,
        "touchpad.right-button",
        "Right button of the touchpad",
        is.right_button.title(),
    );
    let value = if is.page_follows_fingers {
        "the page follows"
    } else {
        "the scroll bar follows"
    };
    said(
        was.page_follows_fingers != is.page_follows_fingers,
        "touchpad.page-follows-fingers",
        "Two fingers on the touchpad",
        value,
    );

    let (was, is) = (&old.trackpoint, &new.trackpoint);
    said(
        was.on != is.on,
        "trackpoint.on",
        "TrackPoint",
        on_or_off(is.on),
    );
    said(
        was.speed != is.speed,
        "trackpoint.speed",
        "Speed of the TrackPoint",
        &speed(is.speed),
    );
    let value = match is.middle_button {
        crate::MiddleButton::Scroll => "scrolls",
        crate::MiddleButton::Button => "only a button",
    };
    said(
        was.middle_button != is.middle_button,
        "trackpoint.middle-button",
        "Middle button of the TrackPoint",
        value,
    );
}

fn screen_saver(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (before, now) = (&old.screen_saver, &new.screen_saver);
    let mut said = |differs: bool, key: &str, what: &str, link: &'static str, value: String| {
        if differs {
            let key = format!("screen-saver.{key}");
            out.push(Said::new(key, rank::LOOK, what).then(link, value));
        }
    };
    let shows = match now.shows {
        crate::Scene::None => "none".into(),
        scene => scene.title().into(),
    };
    said(
        before.shows != now.shows,
        "shows",
        "Screen saver",
        ": ",
        shows,
    );
    let photos = now.photos.as_deref().map_or("none".into(), plain);
    let what = "Photos of the screen saver";
    said(before.photos != now.photos, "photos", what, ": ", photos);
    let differs = before.next_photo != now.next_photo;
    let seconds = format!("{} seconds", now.next_photo);
    said(differs, "next-photo", "Next photo after", " ", seconds);
    let differs = before.folders_below != now.folders_below;
    let value = on_or_off(now.folders_below).into();
    said(
        differs,
        "folders-below",
        "Photos in the folders below",
        ": ",
        value,
    );
    let value = on_or_off(now.random).into();
    said(
        before.random != now.random,
        "random",
        "Photos in random order",
        ": ",
        value,
    );
}

fn sounds(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (before, now) = (&old.sounds, &new.sounds);
    if before.on != now.on {
        let said = Said::new("sounds.on", rank::LOOK, "Sounds of Doma");
        out.push(said.then(": ", on_or_off(now.on)));
    }
    if before.volume != now.volume {
        let said = Said::new("sounds.volume", rank::LOOK, "Volume of Doma's sounds");
        out.push(said.then(": ", format!("{}%", now.volume)));
    }
    for event in SoundEvent::ALL {
        if before.of(event) != now.of(event) {
            let value = match now.of(event) {
                SoundChoice::Doma => "the one of Doma".to_owned(),
                SoundChoice::None => "none".into(),
                SoundChoice::File(file) => plain(file),
            };
            let key = format!("sounds.{}", event.name());
            let what = format!("Sound for “{}”", event.title());
            out.push(Said::new(key, rank::LOOK, what).then(": ", value));
        }
    }
}

fn power(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let does = |action: PowerAction| match action {
        PowerAction::Ask => "asks what to do".to_owned(),
        PowerAction::Nothing => "nothing happens".into(),
        action => action.title().to_lowercase(),
    };
    let plugged_in = (old.power.lid, new.power.lid);
    let on_battery = (old.power_on_battery.lid, new.power_on_battery.lid);
    // Whoever is asked for this has to know that it isn't all.
    let when = match plugged_in.1 == on_battery.1 {
        true => "",
        false => " while plugged in",
    };
    for (key, what, (before, now), when) in [
        ("power.lid", "Lid closed", plugged_in, when),
        (
            "power-on-battery.lid",
            "Lid closed on battery",
            on_battery,
            " on battery",
        ),
    ] {
        if before == now {
            continue;
        }
        // A laptop that stays on in a bag gets hot. Every other choice is safe there.
        out.push(if now == PowerAction::Nothing {
            let no_longer = match before {
                PowerAction::Sleep => "puts the computer to sleep",
                PowerAction::Lock => "locks the computer",
                PowerAction::ShutDown => "shuts the computer down",
                PowerAction::Ask | PowerAction::Nothing => "does anything",
            };
            let what = format!("Closing the lid no longer {no_longer}{when}");
            Said::new(key, rank::LID, what)
        } else {
            Said::new(key, rank::SYSTEM, what).then(": ", does(now))
        });
    }

    let mut said = |differs: bool, key: &str, what: &str, value: String| {
        if differs {
            out.push(Said::new(key, rank::SYSTEM, what).then(": ", value));
        }
    };
    let at = |percent: Percent| match percent {
        Percent::At(percent) => format!("at {percent}%"),
        Percent::Never => "never".into(),
    };

    let (before, now) = (&old.power, &new.power);
    said(
        before.mode != now.mode,
        "power.mode",
        "Power mode",
        now.mode.title().into(),
    );
    let differs = before.power_button != now.power_button;
    said(
        differs,
        "power.power-button",
        "Power button",
        does(now.power_button),
    );
    let differs = before.moon_key != now.moon_key;
    said(
        differs,
        "power.moon-key",
        "Key with the moon",
        does(now.moon_key),
    );
    let differs = before.low_battery != now.low_battery;
    said(
        differs,
        "power.low-battery",
        "Warning about a low battery",
        at(now.low_battery),
    );
    let differs = before.when_low != now.when_low;
    said(differs, "power.when-low", "Battery low", does(now.when_low));
    let differs = before.nearly_empty != now.nearly_empty;
    let what = "Warning about a battery that is nearly empty";
    said(differs, "power.nearly-empty", what, at(now.nearly_empty));
    let differs = before.when_nearly_empty != now.when_nearly_empty;
    let key = "power.when-nearly-empty";
    said(
        differs,
        key,
        "Battery nearly empty",
        does(now.when_nearly_empty),
    );
    let differs = before.stop_charging_at_80 != now.stop_charging_at_80;
    let value = on_or_off(now.stop_charging_at_80).into();
    said(
        differs,
        "power.stop-charging-at-80",
        "Stop charging at 80%",
        value,
    );

    let (before, now) = (&old.power_on_battery, &new.power_on_battery);
    let differs = before.mode != now.mode;
    said(
        differs,
        "power-on-battery.mode",
        "Power mode on battery",
        now.mode.title().into(),
    );
    let differs = before.darker != now.darker;
    let value = on_or_off(now.darker).into();
    said(
        differs,
        "power-on-battery.darker",
        "Darker display on battery",
        value,
    );
}

fn keyboard(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (before, now) = (&old.keyboard, &new.keyboard);
    let mut add = |key: &str, what: &str, value: String| {
        out.push(Said::new(key, rank::SYSTEM, what).then(": ", value));
    };
    if before.repeat_after != now.repeat_after {
        let value = format!("{} milliseconds", now.repeat_after);
        add("keyboard.repeat-after", "Until a held key repeats", value);
    }
    if before.repeats_per_second != now.repeats_per_second {
        let value = format!("{} times a second", now.repeats_per_second);
        add("keyboard.repeats-per-second", "A held key repeats", value);
    }
    if before.num_lock != now.num_lock {
        let value = on_or_off(now.num_lock).into();
        add("keyboard.num-lock", "Num Lock after the start", value);
    }
    if before.caps_lock != now.caps_lock {
        let value = now.caps_lock.title();
        add("keyboard.caps-lock", "Caps Lock", in_a_sentence(value));
    }
    if before.next_layout != now.next_layout {
        let value = now.next_layout.title().into();
        add("keyboard.next-layout", "Next keyboard layout", value);
    }
    if before.show_layout != now.show_layout {
        let value = on_or_off(now.show_layout).into();
        add(
            "keyboard.show-layout",
            "Keyboard layout in the taskbar",
            value,
        );
    }
}

fn in_a_sentence(title: &str) -> String {
    let mut letters = title.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

/// The four things that happen when nobody is there.
const PICTURE: &str = "Picture";
const PASSWORD: &str = "Password needed";
const DISPLAYS_OFF: &str = "Displays off";
const SLEEP: &str = "Sleep";

/// `after 1 minute`, `never`.
fn after(minutes: Minutes) -> String {
    match minutes {
        Minutes::After(1) => "after 1 minute".into(),
        Minutes::After(minutes) => format!("after {minutes} minutes"),
        Minutes::Never => "never".into(),
    }
}

/// What people read for one of Doma's own pictures: `Harbor`, and `plain blue` for `plain`.
pub fn picture_name(name: &str) -> String {
    let mut letters = name.chars();
    match letters.next() {
        _ if name == "plain" => "plain blue".into(),
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// `harbor.jpg`, `harbor.jpg, tiled` or just `tiled`: whatever is new about it.
fn wallpaper(before: Option<&Wallpaper>, now: &Wallpaper) -> String {
    // It always fills the screen.
    if let Some(name) = from_doma(&now.file) {
        return picture_name(name);
    }
    let fit = match now.fit {
        Fit::Fill => "filling the screen",
        Fit::Fit => "fitted to the screen",
        Fit::Stretch => "stretched",
        Fit::Center => "centered",
        Fit::Tile => "tiled",
    };
    let same_fit = before.map_or(Fit::default(), |b| b.fit) == now.fit;
    let same_file = before.is_some_and(|b| b.file == now.file);
    // Two pictures with one name are told apart by their folder.
    let same_name = before.is_some_and(|b| last(&b.file) == last(&now.file));
    let file = plain(if same_name {
        &now.file
    } else {
        last(&now.file)
    });
    match (same_file, same_fit) {
        (true, _) => fit.into(),
        (false, true) => file,
        (false, false) => format!("{file}, {fit}"),
    }
}

fn system(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let (before, now) = (&old.system, &new.system);
    let mut add = |key: &str, what: &str, value: String| {
        out.push(Said::new(key, rank::SYSTEM, what).then(": ", value));
    };
    if before.kernel != now.kernel {
        let value = match now.kernel {
            Kernel::Default => "default",
            Kernel::Latest => "latest",
        };
        add("system.kernel", "Kernel", value.into());
    }
    if before.language != now.language {
        add("system.language", "Language", language(&now.language));
    }
    if before.formats != now.formats {
        let value = now
            .formats
            .as_deref()
            .map_or_else(|| "as the language".into(), language);
        add("system.formats", "Numbers, times and dates", value);
    }
    if before.keyboard != now.keyboard {
        add("system.keyboard", "Keyboard layout", plain(&now.keyboard));
    }
    if before.time_zone != now.time_zone {
        let zone = plain(&now.time_zone).replace('_', " ");
        add("system.time-zone", "Time zone", zone);
    }
    if before.automatic_time != now.automatic_time {
        let value = on_or_off(now.automatic_time).into();
        add("system.automatic-time", "Time from the internet", value);
    }
}

/// `de_AT.UTF-8` is German (AT). A language that isn't listed keeps its code.
fn language(locale: &str) -> String {
    const LANGUAGES: &[(&str, &str)] = &[
        ("ar", "Arabic"),
        ("bg", "Bulgarian"),
        ("ca", "Catalan"),
        ("cs", "Czech"),
        ("da", "Danish"),
        ("de", "German"),
        ("el", "Greek"),
        ("en", "English"),
        ("es", "Spanish"),
        ("et", "Estonian"),
        ("fa", "Persian"),
        ("fi", "Finnish"),
        ("fr", "French"),
        ("he", "Hebrew"),
        ("hi", "Hindi"),
        ("hr", "Croatian"),
        ("hu", "Hungarian"),
        ("id", "Indonesian"),
        ("it", "Italian"),
        ("ja", "Japanese"),
        ("ko", "Korean"),
        ("lt", "Lithuanian"),
        ("lv", "Latvian"),
        ("nb", "Norwegian"),
        ("nl", "Dutch"),
        ("pl", "Polish"),
        ("pt", "Portuguese"),
        ("ro", "Romanian"),
        ("ru", "Russian"),
        ("sk", "Slovak"),
        ("sl", "Slovenian"),
        ("sr", "Serbian"),
        ("sv", "Swedish"),
        ("th", "Thai"),
        ("tr", "Turkish"),
        ("uk", "Ukrainian"),
        ("vi", "Vietnamese"),
        ("zh", "Chinese"),
    ];
    let place = locale.split(['.', '@']).next().unwrap_or_default();
    let (code, region) = place.split_once('_').unwrap_or((place, ""));
    match LANGUAGES.iter().find(|(known, _)| *known == code) {
        Some((_, name)) if region.is_empty() => (*name).into(),
        Some((_, name)) => format!("{name} ({})", plain(region)),
        None => plain(locale),
    }
}

fn network(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    for cache in &new.nix.caches {
        if old.nix.caches.contains(cache) {
            continue;
        }
        let what = if old.nix.caches.iter().any(|c| c.url == cache.url) {
            "New signing key for the package cache"
        } else {
            "Trusts the package cache"
        };
        // All of the key: the name in front of the colon is only what its owner calls it, and could be anybody's.
        let value = format!(
            "{}, with the key {}",
            address(&cache.url),
            plain(&cache.key)
        );
        let key = format!("nix.caches.{}", cache.url);
        out.push(Said::new(key, rank::CACHE, what).then(": ", value));
    }
    for cache in &old.nix.caches {
        if !new.nix.caches.iter().any(|c| c.url == cache.url) {
            let key = format!("nix.caches.{}", cache.url);
            let said = Said::new(key, rank::SYSTEM, "No longer trusts the package cache");
            out.push(said.then(": ", address(&cache.url)));
        }
    }

    let (before, now) = (&old.network, &new.network);
    let ports = |ports: &[u16]| ports.iter().copied().collect::<BTreeSet<u16>>();
    let (before_ports, now_ports) = (ports(&before.open_ports), ports(&now.open_ports));
    for port in now_ports.difference(&before_ports) {
        let key = format!("network.open-ports.{port}");
        let what = format!("Network port {port} opened");
        out.push(Said::new(key, rank::REMOTE, what));
    }
    for port in before_ports.difference(&now_ports) {
        let key = format!("network.open-ports.{port}");
        let what = format!("Network port {port} closed");
        out.push(Said::new(key, rank::SYSTEM, what));
    }

    if before.dns != now.dns {
        // The order counts, so this is one setting and not a list of additions.
        let servers: Vec<String> = now.dns.iter().map(|server| plain(server)).collect();
        let value = if servers.is_empty() {
            "whatever the network offers".into()
        } else {
            servers.join(", ")
        };
        out.push(Said::new("network.dns", rank::NETWORK, "DNS servers").then(": ", value));
    }
    if before.proxy != now.proxy {
        let value = now.proxy.as_deref().map_or("none".into(), address);
        out.push(Said::new("network.proxy", rank::NETWORK, "Proxy").then(": ", value));
    }
    let (added, removed) = changed(&before.certificates, &now.certificates);
    for (list, what) in [
        (added, "Trusts the certificate"),
        (removed, "No longer trusts the certificate"),
    ] {
        for file in list {
            let key = format!("network.certificates.{file}");
            out.push(Said::new(key, rank::NETWORK, what).then(": ", plain(file)));
        }
    }
}

fn folders(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    // `~/Sample/` and `~/Sample` are the same rule.
    let rules = |setup: &Setup| -> Vec<String> {
        let folders = setup.keep.folders.iter();
        let canonical = |folder: &String| check_folder(folder).unwrap_or_else(|_| folder.clone());
        folders.map(canonical).collect()
    };
    let (before, now) = (rules(old), rules(new));
    let (added, removed) = changed(&before, &now);
    for folder in added {
        let what = format!("{} is kept", place(folder));
        out.push(Said::new(
            format!("keep.folders.{folder}"),
            rank::FOLDER,
            what,
        ));
    }
    // The usual folders are kept without an entry, too.
    let (all_before, all_now) = (old.keep.all(), new.keep.all());
    for folder in removed {
        let what = match folder_state(&all_now, folder) {
            FolderState::Inherited { from } => {
                format!("{} is kept with {}", place(folder), above(&from))
            }
            FolderState::Persistent => format!("{} is kept without an entry", place(folder)),
            _ => format!("{} is no longer kept", place(folder)),
        };
        out.push(Said::new(
            format!("keep.folders.{folder}"),
            rank::FOLDER,
            what,
        ));
    }
    let (added, removed) = changed(&old.keep.files, &new.keep.files);
    for (paths, words) in [(added, "is kept"), (removed, "is no longer kept")] {
        for path in paths {
            out.push(Said::new(
                format!("keep.files.{path}"),
                rank::FOLDER,
                format!("{} {words}", place(path)),
            ));
        }
    }
    let (added, removed) = changed(&old.keep.temporary, &new.keep.temporary);
    // Whoever keeps or stops keeping a folder with an entry has read that above.
    let is_news = |path: &&String| !before.contains(path) && !now.contains(path);
    let mut say = |path: &String, what: &str| {
        let key = format!("keep.temporary.{path}");
        out.push(Said::new(
            key,
            rank::FOLDER,
            format!("{} {what}", place(path)),
        ));
    };
    for path in added.into_iter().filter(is_news) {
        match all_before.contains(path) {
            true => say(path, "is no longer kept"),
            false => say(path, "may go without a warning"),
        }
    }
    for path in removed.into_iter().filter(is_news) {
        match all_now.contains(path) {
            true => say(path, "is kept"),
            false => say(path, "doesn't go without a warning"),
        }
    }
}

/// A path in the home folder, or the whole of it.
fn place(path: &str) -> String {
    if path == "~/" {
        "Your whole home folder".into()
    } else {
        plain(path)
    }
}

/// The folder that something is kept or included with. Explorer calls it by its name: "Kept with Projects".
fn above(path: &str) -> String {
    if path == "~/" {
        "your home folder".into()
    } else {
        plain(last(path))
    }
}

/// Where the content of a file goes, whichever entry says so.
#[derive(Clone, Copy, PartialEq)]
enum Repo {
    Out,
    Readable,
    Encrypted,
}

fn in_repo(rule: Option<FileRule>) -> Repo {
    match rule {
        Some(rule) if rule.include && rule.encrypted => Repo::Encrypted,
        Some(rule) if rule.include => Repo::Readable,
        _ => Repo::Out,
    }
}

fn files(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let paths: BTreeSet<&String> = old.files.keys().chain(new.files.keys()).collect();
    for path in paths {
        let own = new.files.get(path);
        if old.files.get(path) == own {
            continue;
        }
        let rule = |setup: &Setup| match setup.files.get(path) {
            Some(rule) => Some((path.clone(), *rule)),
            None => file_rule(&setup.files, path),
        };
        let before = in_repo(rule(old).map(|(_, rule)| rule));
        let now = rule(new);
        // An entry that went away leaves the file to the folder above it, if that one is listed.
        let with = match &now {
            Some((entry, _)) if entry != path => format!(" with {}", above(entry)),
            _ => String::new(),
        };
        let shown = place(path);
        let key = format!("files.{path}");
        out.push(match in_repo(now.map(|(_, rule)| rule)) {
            Repo::Encrypted => Said::new(key, rank::FILE, format!("{shown} is in the repo{with}"))
                .then(", ", "encrypted"),
            // From now on, others can read it. That is more than "is in the repo".
            Repo::Readable if before == Repo::Encrypted => {
                let what = format!("{shown} is no longer encrypted in the repo");
                Said::new(key, rank::FILE, what)
            }
            Repo::Readable => {
                let what = format!("{shown} is in the repo{with}");
                // Somebody else's `~/.bashrc` runs commands as much as somebody else's shortcut does.
                match acts_by_itself(path).filter(|_| before == Repo::Out) {
                    Some(does) => {
                        let rank = match does {
                            ActsByItself::RunsCommands => rank::COMMAND,
                            ActsByItself::LetsOthersIn => rank::REMOTE,
                        };
                        Said::new(key, rank, what).then(" and ", does.in_words())
                    }
                    None => Said::new(key, rank::FILE, what),
                }
            }
            Repo::Out if own.is_some() => {
                Said::new(key, rank::FILE, format!("{shown} is left out of the repo"))
            }
            // It was the entry that kept it out, and nothing above lets it in now.
            Repo::Out if before == Repo::Out => {
                Said::new(key, rank::FILE, format!("{shown} stays out of the repo"))
                    .then(", ", "without an entry of its own")
            }
            Repo::Out => Said::new(key, rank::FILE, format!("{shown} is no longer in the repo")),
        });
    }
}

fn wifi(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    fn by_name(setup: &Setup) -> BTreeMap<&str, (bool, Option<&str>)> {
        let networks = setup.wifi.iter();
        networks
            .map(|w| (w.name.as_str(), (w.account, w.password.as_deref())))
            .collect()
    }
    let (old, new) = (by_name(old), by_name(new));
    let names: BTreeSet<&str> = old.keys().chain(new.keys()).copied().collect();
    for name in names {
        let shown = plain(name);
        let what = match (old.get(name), new.get(name)) {
            (before, now) if before == now => continue,
            (None, _) => format!("Wi-Fi network {shown} added"),
            (_, None) => format!("Wi-Fi network {shown} removed"),
            (Some((_, None)), _) => {
                format!("The Wi-Fi password for {shown} is in the repo, encrypted")
            }
            (_, Some((_, None))) => {
                format!("The Wi-Fi password for {shown} is no longer in the repo")
            }
            _ => format!("The Wi-Fi password for {shown} changed"),
        };
        out.push(Said::new(format!("wifi.{name}"), rank::WIFI, what));
    }
}

/// What never leaves the owner's computers, and what only they care about.
fn owner(old: &Setup, new: &Setup, out: &mut Vec<Said>) {
    let account = |setup: &Setup| match setup.account.clone() {
        Some(account) => (Some(account.name), account.full_name, account.picture),
        None => (None, None, None),
    };
    let (before_name, before_full, before_picture) = account(old);
    let (name, full, picture) = account(new);
    if before_name != name {
        let value = name
            .as_deref()
            .map_or("chosen on each computer".into(), plain);
        out.push(Said::new("account.name", rank::USER, "Account name").then(": ", value));
    }
    if before_full != full {
        let value = full.as_deref().map_or("none".into(), plain);
        out.push(Said::new("account.full-name", rank::OWNER, "Your name").then(": ", value));
    }
    if before_picture != picture {
        let value = picture.map_or("none".into(), |picture| picture.title());
        out.push(Said::new("account.picture", rank::OWNER, "Your picture").then(": ", value));
    }

    if old.schema != new.schema {
        let said = Said::new("schema", rank::OWNER, "Format of the profile");
        out.push(said.then(": ", new.schema.to_string()));
    }
    if old.name != new.name {
        let said = Said::new("name", rank::OWNER, "Name of the profile");
        out.push(said.then(": ", plain(&new.name)));
    }
    let (before, now) = (&old.storage, &new.storage);
    if before.versions_days != now.versions_days {
        let what = format!("Earlier versions stay for {}", days(now.versions_days));
        out.push(Said::new("storage.versions-days", rank::OWNER, what));
    }
    if before.cleared_days != now.cleared_days {
        let what = format!("Cleared files stay for {}", days(now.cleared_days));
        out.push(Said::new("storage.cleared-days", rank::OWNER, what));
    }
    if old.git.private != new.git.private {
        let value = new.git.private.as_deref().map_or("none".into(), address);
        let said = Said::new("git.private", rank::OWNER, "Private repository");
        out.push(said.then(": ", value));
    }
    for (key, title, before, now) in [
        (
            "changes.auto-commit",
            "Commit changes automatically",
            old.changes.auto_commit,
            new.changes.auto_commit,
        ),
        (
            "changes.auto-push",
            "Push commits automatically",
            old.changes.auto_push,
            new.changes.auto_push,
        ),
    ] {
        if before != now {
            out.push(Said::new(key, rank::OWNER, title).then(": ", on_or_off(now)));
        }
    }
    if old.changes.automatic != new.changes.automatic {
        let said = Said::new(
            "changes.automatic",
            rank::OWNER,
            "Get changes without a click",
        );
        out.push(said.then(": ", on_or_off(new.changes.automatic)));
    }
    // Without those that ask, something happens that wouldn't have happened. The others only say something or save a few letters.
    let (was, is) = (&old.security, &new.security);
    for (key, without, title, before, now) in [
        (
            "security.doma-keys",
            rank::ASK,
            "Use Doma Keys in Firefox, SSH, Git and gh",
            was.doma_keys,
            is.doma_keys,
        ),
        (
            "keys.close-with-screen",
            rank::ASK,
            "Close Doma Keys when the screen locks",
            old.keys.close_with_screen,
            new.keys.close_with_screen,
        ),
        (
            "keys.firefox",
            rank::OWNER,
            "Fill in passwords in Firefox from Doma Keys",
            old.keys.firefox,
            new.keys.firefox,
        ),
        (
            "security.ask-for-root",
            rank::ASK,
            "Ask before a program becomes root",
            was.ask_for_root,
            is.ask_for_root,
        ),
        (
            "security.new-projects",
            rank::ASK,
            "Ask before a new project starts something",
            was.new_projects,
            is.new_projects,
        ),
        (
            "security.default-apps",
            rank::ASK,
            "Ask before an app takes over links or files",
            was.default_apps,
            is.default_apps,
        ),
        (
            "security.nothing-by-itself",
            rank::ASK,
            "Put away what starts by itself",
            was.nothing_by_itself,
            is.nothing_by_itself,
        ),
        (
            "security.keys-in-pushes",
            rank::ASK,
            "Ask before a push with a key in it",
            was.keys_in_pushes,
            is.keys_in_pushes,
        ),
        (
            "security.keys-in-files",
            rank::OWNER,
            "Look for keys in your files",
            was.keys_in_files,
            is.keys_in_files,
        ),
        (
            "security.known-holes",
            rank::OWNER,
            "Look for known holes in packages",
            was.known_holes,
            is.known_holes,
        ),
    ] {
        if before != now {
            let rank = if now { rank::OWNER } else { without };
            out.push(Said::new(key, rank, title).then(": ", on_or_off(now)));
        }
    }
}

/// What is in one list and not in the other: added and removed. The order and repetitions don't count.
fn changed<'a>(old: &'a [String], new: &'a [String]) -> (Vec<&'a String>, Vec<&'a String>) {
    fn only<'a>(these: &'a [String], those: &[String]) -> Vec<&'a String> {
        let mut seen: HashSet<&String> = those.iter().collect();
        these.iter().filter(|item| seen.insert(item)).collect()
    }
    (only(new, old), only(old, new))
}

fn last(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn days(days: u32) -> String {
    if days == 1 {
        "1 day".into()
    } else {
        format!("{days} days")
    }
}

/// `a`, `a and b`, `a, b and c`
fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// An address without the sign-in it may contain. `https://doma.org@evil.example` leads to `evil.example`, and that is
/// what has to stand out. `git@example.org:doma.git` stays as it is, since everyone's SSH address starts like that.
fn address(address: &str) -> String {
    let shown = plain(address);
    let Some((scheme, rest)) = shown.split_once("://") else {
        return shown;
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) if &rest[..at] != "git" => format!("{scheme}://…@{}", &rest[at + 1..]),
        _ => shown,
    }
}

/// Text from a profile, with nothing invisible in it. Line breaks could fake another entry in a review, and characters
/// that change the writing direction could make a command look like a different one.
pub(crate) fn plain(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => shown.push_str("\\n"),
            '\r' => shown.push_str("\\r"),
            '\t' => shown.push_str("\\t"),
            c if c.is_control() || is_invisible(c) => {
                shown.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
            }
            c => shown.push(c),
        }
    }
    shown
}

fn is_invisible(c: char) -> bool {
    matches!(u32::from(c),
        0xad | 0x34f | 0x61c | 0x115f..=0x1160 | 0x17b4..=0x17b5 | 0x180b..=0x180f | 0x200b..=0x200f | 0x2028..=0x202e
        | 0x2060..=0x206f | 0x2800 | 0x3164 | 0xfeff | 0xffa0 | 0xfff0..=0xfffb | 0xe0000..=0xe0fff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_is_sorted() {
        assert!(
            APPS.is_sorted_by(|a, b| a.0 < b.0),
            "the binary search needs this"
        );
    }

    #[test]
    fn titles() {
        for (app, title) in [
            ("blender", "Blender"),
            ("obs-studio", "OBS Studio"),
            ("kdePackages.kdenlive", "Kdenlive"),
            ("kdePackages.kate", "Kate"),
            ("image-roll", "Image-roll"),
            ("éditeur", "Éditeur"),
            ("", ""),
            ("a\nb", "A\\nb"),
        ] {
            assert_eq!(app_title(app), title, "{app:?}");
        }
    }

    #[test]
    fn keys_are_spaced() {
        for (pressed, shown) in [
            ("Super+B", "Super + B"),
            ("Ctrl+Alt+Shift+Super+F1", "Ctrl + Alt + Shift + Super + F1"),
            ("Ctrl++", "Ctrl + +"),
            ("+", "+"),
            ("F5", "F5"),
        ] {
            assert_eq!(keys(pressed), shown);
        }
    }

    #[test]
    fn addresses_show_where_they_lead() {
        for (given, shown) in [
            ("1.0", "1.0"),
            ("https://example.org/amber", "https://example.org/amber"),
            (
                "https://amber:hunter2@example.org/x",
                "https://…@example.org/x",
            ),
            ("https://doma.org@evil.example", "https://…@evil.example"),
            (
                "https://evil.example/@doma.org",
                "https://evil.example/@doma.org",
            ),
            ("https://a@b@evil.example/", "https://…@evil.example/"),
            (
                "git@example.org:amber/doma.git",
                "git@example.org:amber/doma.git",
            ),
            (
                "ssh://git@example.org/doma.git",
                "ssh://git@example.org/doma.git",
            ),
        ] {
            assert_eq!(address(given), shown);
        }
    }

    #[test]
    fn languages() {
        for (locale, shown) in [
            ("en_US.UTF-8", "English (US)"),
            ("de_AT.UTF-8@euro", "German (AT)"),
            ("uk", "Ukrainian"),
            ("tlh_XX.UTF-8", "tlh_XX.UTF-8"),
        ] {
            assert_eq!(language(locale), shown);
        }
    }

    #[test]
    fn what_the_schema_takes_for_a_release_is_one() {
        for release in ["1.0", "1.12.3", "26.11", "1.0-rc1", "1.1-beta.2"] {
            assert!(is_official_build(release), "{release}");
        }
        for fork in [
            "",
            "1",
            ".",
            "1.",
            "1.0-",
            "1.2.3.4",
            "a folder on this computer",
            "1.0 ",
            "https://example.org/doma",
            "ssh://git@example.org/1.0",
            "./doma",
            "1.0/../x",
            "１.０",
        ] {
            assert!(!is_official_build(fork), "{fork}");
        }
    }

    #[test]
    fn nothing_invisible_is_left() {
        assert_eq!(plain("Grüße, 你好 🎬"), "Grüße, 你好 🎬");
        assert_eq!(plain("a\nb\tc\u{1b}[2J"), "a\\nb\\tc\\u{1b}[2J");
        assert_eq!(
            plain("a\u{202e}b\u{200b}c\u{2028}d"),
            "a\\u{202e}b\\u{200b}c\\u{2028}d"
        );
        assert_eq!(plain("\u{e0041}"), "\\u{e0041}");
    }
}
