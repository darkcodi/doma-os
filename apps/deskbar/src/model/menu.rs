//! The menus of the Deskbar as plain data. What a line does is part of it, so tests can choose one without a window.

use super::apps::{Catalog, Icon};
use super::clock::{self, Month};
use super::tray::{ItemEntry, Night, Use, Wish};
use super::{Act, Deskbar, How, ItemUse, WindowUse};
use doma_bus::types::{Missed, Shared};

/// Which menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Menu {
    /// All apps, and the ways to leave.
    Doma,
    Wifi,
    Bluetooth,
    Volume,
    Night,
    Battery,
    /// Who sees displays or windows.
    Sharing,
    Clock,
    Missed,
    /// The right mouse button on a line in the list of windows.
    Window(u64),
    /// Of a third-party icon, by its key.
    Item(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Command,
    Check(bool),
    Radio(bool),
    Separator,
    /// Small and soft, above the lines it is about.
    Heading,
    /// Words that can't be chosen.
    Note,
    /// The volume or the brightness, from 0 to 100, and whether it is silent for now.
    Slider(u8, bool),
    Month(Month),
    /// A missed notification: title, text, and when. Its children are its buttons, the close box last. The buttons and the
    /// whole text show while it is open.
    Message {
        text: String,
        when: String,
        new: bool,
        open: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Empty for lines and words.
    pub id: String,
    pub text: String,
    pub icon: Option<Icon>,
    pub kind: Kind,
    pub enabled: bool,
    pub act: Option<Act>,
    pub children: Vec<Entry>,
}

impl Entry {
    fn new(id: impl Into<String>, text: impl Into<String>, act: Act) -> Entry {
        Entry {
            id: id.into(),
            text: text.into(),
            icon: None,
            kind: Kind::Command,
            enabled: true,
            act: Some(act),
            children: Vec::new(),
        }
    }

    fn icon(mut self, icon: Icon) -> Entry {
        self.icon = Some(icon);
        self
    }

    fn kind(mut self, kind: Kind) -> Entry {
        self.kind = kind;
        self
    }

    fn enabled(mut self, enabled: bool) -> Entry {
        self.enabled = enabled;
        self
    }

    fn only(kind: Kind, text: impl Into<String>) -> Entry {
        Entry {
            id: String::new(),
            text: text.into(),
            icon: None,
            kind,
            enabled: false,
            act: None,
            children: Vec::new(),
        }
    }

    fn slider(id: &str, text: &str, level: Kind) -> Entry {
        Entry {
            id: id.into(),
            enabled: true,
            ..Entry::only(level, text)
        }
    }

    pub fn separator() -> Entry {
        Entry::only(Kind::Separator, "")
    }

    fn note(text: impl Into<String>) -> Entry {
        Entry::only(Kind::Note, text)
    }

    /// Finds a line in here, or in a menu below it.
    pub fn find<'a>(entries: &'a [Entry], id: &str) -> Option<&'a Entry> {
        if id.is_empty() {
            return None;
        }
        entries.iter().find_map(|entry| {
            (entry.id == id)
                .then_some(entry)
                .or_else(|| Entry::find(&entry.children, id))
        })
    }
}

/// `Firefox sees Harbor Museum`.
pub(super) fn sees(shared: &Shared) -> String {
    let app = match super::plain(&shared.app, 40) {
        name if name.is_empty() => "An app".into(),
        name => name,
    };
    let what = match shared.sees.as_slice() {
        [] => "your screen".into(),
        [one] => super::plain(one, 60),
        more => format!("{} windows and displays", more.len()),
    };
    format!("{app} sees {what}")
}

impl Deskbar {
    /// What is in a menu right now. An open menu asks again whenever something changes.
    pub fn menu(&self, menu: &Menu) -> Vec<Entry> {
        match menu {
            Menu::Doma => self.doma(),
            Menu::Wifi => self.wifi(),
            Menu::Bluetooth => self.bluetooth(),
            Menu::Volume => self.volume(),
            Menu::Night => self.night(),
            Menu::Battery => self.battery(),
            Menu::Sharing => self.sharing_menu(),
            Menu::Clock => vec![Entry::only(Kind::Month(clock::month(self.now())), "")],
            Menu::Missed => self.missed_menu(),
            Menu::Window(id) => self.window_menu(*id),
            Menu::Item(key) => self
                .items
                .iter()
                .find(|item| item.key == *key)
                .map(|item| item_entries(key, &item.menu))
                .unwrap_or_default(),
        }
    }

    fn doma(&self) -> Vec<Entry> {
        let open = |id: &str, name: &str, icon: Icon| {
            Entry::new(format!("deskbar.menu.{id}"), name, Act::Open(id.to_owned())).icon(icon)
        };
        let mut entries = Vec::new();
        if let Some(app) = self.apps.installer() {
            entries.extend([open(&app.id, &app.name, app.icon), Entry::separator()]);
        }
        entries.extend(Catalog::own().map(|app| open(&app.id, &app.name, app.icon)));
        entries.push(Entry::separator());
        let mut installed: Vec<Entry> = self
            .apps
            .installed()
            .map(|app| open(&app.id, &app.name, app.icon.clone()))
            .collect();
        if installed.len() > self.room_for_apps() {
            installed = by_letter(installed);
        }
        if !installed.is_empty() {
            entries.extend(installed);
            entries.push(Entry::separator());
        }
        let own = |id: &str, text: &str, icon: &str, act: Act| {
            Entry::new(format!("deskbar.menu.{id}"), text, act).icon(Icon::look(icon))
        };
        entries.extend([
            own("about", "About Doma", "doma", Act::Open("about".into())),
            own("lock", "Lock", "lock", Act::Lock),
            own("restart", "Restart…", "restart", Act::Leave(How::Restart)),
            own(
                "shut-down",
                "Shut down…",
                "shutdown",
                Act::Leave(How::ShutDown),
            ),
        ]);
        entries
    }

    /// How many lines are left for installed apps on the display.
    fn room_for_apps(&self) -> usize {
        let height = match self.windows.desktop.height {
            height if height > 0.0 => height,
            _ => 900.0,
        };
        // Everything else in the menu, in the sizes of the design, and the button above it.
        const REST: f64 = 28.0 + 10.0 * 24.0 + 3.0 * 7.0 + 8.0;
        ((height - REST) / 24.0).max(4.0) as usize
    }

    fn wifi(&self) -> Vec<Entry> {
        let system = self.system();
        let settings = Entry::new(
            "tray.wifi.settings",
            "Wi-Fi settings…",
            Act::Settings("wifi".into()),
        );
        let Some(network) = system.network else {
            return vec![
                Entry::note("The network isn't running."),
                Entry::separator(),
                settings,
            ];
        };
        let mut entries = Vec::new();
        if network.wired {
            entries.push(Entry::note("Connected by cable"));
        }
        let Some(wifi) = network.wifi else {
            if entries.is_empty() {
                entries.push(Entry::note("Not connected"));
            }
            return entries;
        };
        if !entries.is_empty() {
            entries.push(Entry::separator());
        }
        entries.push(
            Entry::new("tray.wifi.on", "Wi-Fi", Act::Wish(Wish::Wifi(!wifi.on)))
                .kind(Kind::Check(wifi.on)),
        );
        entries.push(Entry::separator());
        if wifi.on && wifi.networks.is_empty() {
            entries.push(Entry::note("Looking for networks…"));
        }
        // Without the switch above there is nothing to join.
        for network in wifi.networks.iter().take(MOST_LINES) {
            let used = wifi.on && network.used == Use::Yes;
            let act = if network.ready {
                Act::Wish(Wish::Join(network.id.clone()))
            } else {
                // Settings asks for the password.
                Act::Settings(format!("wifi/network/{}", in_address(&network.name)))
            };
            let text = match network.used {
                Use::Connecting if wifi.on => format!("{} (connecting)", network.name),
                _ => network.name.clone(),
            };
            let mut line = Entry::new(format!("tray.wifi.network.{}", network.name), text, act)
                .kind(Kind::Check(used))
                .enabled(wifi.on);
            if used {
                // There is nothing left to do.
                line.act = None;
            }
            entries.push(line);
        }
        if !(wifi.networks.is_empty() && !wifi.on) {
            entries.push(Entry::separator());
        }
        entries.push(settings);
        entries
    }

    fn bluetooth(&self) -> Vec<Entry> {
        let settings = Entry::new(
            "tray.bluetooth.settings",
            "Bluetooth settings…",
            Act::Settings("bluetooth".into()),
        );
        let Some(bluetooth) = self.system().bluetooth else {
            return vec![
                Entry::note("Bluetooth isn't running."),
                Entry::separator(),
                settings,
            ];
        };
        let mut entries = vec![
            Entry::new(
                "tray.bluetooth.on",
                "Bluetooth",
                Act::Wish(Wish::Bluetooth(!bluetooth.on)),
            )
            .kind(Kind::Check(bluetooth.on)),
            Entry::separator(),
        ];
        for device in bluetooth.devices.iter().take(MOST_LINES) {
            let used = bluetooth.on && device.used == Use::Yes;
            let text = match (device.used, device.battery) {
                (Use::Connecting, _) if bluetooth.on => format!("{} (connecting)", device.name),
                (Use::Yes, Some(percent)) if used => format!("{} ({percent}%)", device.name),
                _ => device.name.clone(),
            };
            entries.push(
                Entry::new(
                    format!("tray.bluetooth.device.{}", device.name),
                    text,
                    Act::Wish(Wish::Device {
                        id: device.id.clone(),
                        connect: device.used == Use::No,
                    }),
                )
                .kind(Kind::Check(used))
                .enabled(bluetooth.on),
            );
        }
        if !bluetooth.devices.is_empty() {
            entries.push(Entry::separator());
        }
        entries.push(settings);
        entries
    }

    fn volume(&self) -> Vec<Entry> {
        let Some(sound) = self.system().sound else {
            return vec![Entry::note("Sound isn't running.")];
        };
        // Moving it is also the way out of silence.
        let level = Kind::Slider(sound.volume, sound.muted);
        let mut entries = vec![Entry::slider("tray.volume.level", "Volume", level)];
        if !sound.outputs.is_empty() {
            entries.push(Entry::separator());
        }
        // The one in use comes first, as in the list of networks.
        let mut outputs: Vec<_> = sound.outputs.iter().collect();
        outputs.sort_by_key(|output| !output.chosen);
        for output in outputs.into_iter().take(MOST_LINES) {
            entries.push(
                Entry::new(
                    format!("tray.volume.output.{}", output.name),
                    output.name.clone(),
                    Act::Wish(Wish::Output(output.id.clone())),
                )
                .kind(Kind::Radio(output.chosen)),
            );
        }
        entries
    }

    fn night(&self) -> Vec<Entry> {
        let system = self.system();
        let now = system.night;
        let mut entries = Vec::new();
        if let Some(percent) = system.brightness {
            let level = Kind::Slider(percent, false);
            entries.extend([
                Entry::slider("tray.brightness.level", "Brightness", level),
                Entry::separator(),
                Entry::only(Kind::Heading, "Night light"),
            ]);
        }
        entries.extend(Night::ALL.into_iter().map(|night| {
            Entry::new(
                format!("tray.night-light.{}", night.name().to_lowercase()),
                night.name(),
                Act::Wish(Wish::Night(night)),
            )
            .kind(Kind::Radio(now == Some(night)))
            .enabled(now.is_some())
        }));
        entries.push(Entry::separator());
        entries.push(Entry::new(
            "tray.night-light.settings",
            "Display settings…",
            Act::Settings("displays".into()),
        ));
        entries
    }

    fn sharing_menu(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        for (index, shared) in self.shared.iter().enumerate() {
            if index > 0 {
                entries.push(Entry::separator());
            }
            entries.push(Entry::note(sees(shared)));
            entries.push(Entry::new(
                format!("tray.sharing.stop.{}", index + 1),
                "Stop sharing",
                Act::StopSharing(shared.id.clone()),
            ));
        }
        entries
    }

    fn battery(&self) -> Vec<Entry> {
        let Some(battery) = self.system().battery else {
            return vec![Entry::note("This computer has no battery.")];
        };
        let (percent, more) = battery.words();
        std::iter::once(format!("Battery: {percent}"))
            .chain(more)
            .map(Entry::note)
            .collect()
    }

    fn missed_menu(&self) -> Vec<Entry> {
        let listed: Vec<&Missed> = self.listed().collect();
        if listed.is_empty() {
            return vec![Entry::note("Nothing was missed.")];
        }
        let mut entries: Vec<Entry> = listed
            .iter()
            .take(MOST_MISSED)
            .map(|missed| {
                let when = missed
                    .time
                    .parse::<jiff::Timestamp>()
                    .map(|time| {
                        clock::when(
                            &time.to_zoned_datetime(self.now().time_zone().clone()),
                            self.now(),
                        )
                    })
                    .unwrap_or_default();
                let names = [missed.entry.as_deref(), Some(missed.app.as_str())];
                let icon = names
                    .into_iter()
                    .flatten()
                    .find_map(|name| self.apps.find(name))
                    .map_or_else(|| look_icon(&missed.app), |app| app.icon);
                let title = if missed.title.trim().is_empty() {
                    &missed.app
                } else {
                    &missed.title
                };
                let open = self.reading == Some(missed.id);
                let line = super::plain(&missed.text, 300);
                // There is something to read or to choose before it goes.
                let opens_first = !missed.opens
                    || !missed.buttons.is_empty()
                    || super::plain(title, 200).chars().count() > FITS
                    || line.chars().count() > FITS;
                let mut entry = Entry::new(
                    format!("deskbar.missed.{}", missed.id),
                    super::plain(title, 200),
                    if opens_first {
                        Act::ReadMissed(missed.id)
                    } else {
                        Act::AnswerMissed(missed.id, String::new())
                    },
                )
                .icon(icon)
                .kind(Kind::Message {
                    text: if open { missed.text.clone() } else { line },
                    when,
                    new: missed.new,
                    open,
                });
                entry.children = message_buttons(missed);
                entry
            })
            .collect();
        let more = listed.len().saturating_sub(MOST_MISSED);
        if more > 0 {
            entries.push(Entry::note(format!("and {more} more")));
        }
        entries.push(Entry::separator());
        entries.push(Entry::new(
            "deskbar.missed.clear",
            "Clear all",
            Act::ForgetMissed(listed.iter().map(|missed| missed.id).collect()),
        ));
        entries
    }

    fn window_menu(&self, id: u64) -> Vec<Entry> {
        let Some(window) = self.windows.get(id) else {
            return Vec::new();
        };
        let does = |name: &str, text: &str, what: WindowUse| {
            Entry::new(
                format!("deskbar.window.{name}"),
                text,
                Act::Window(id, what),
            )
        };
        let mut entries = Vec::new();
        let others = self.windows.stacked_with(id);
        if !others.is_empty() {
            let others: Vec<String> = others.iter().map(|t| super::plain(t, 40)).collect();
            let others: Vec<&str> = others.iter().map(String::as_str).collect();
            entries.push(Entry::only(
                Kind::Heading,
                format!("Stacked with {}", super::list(&others)),
            ));
        }
        entries
            .push(does("show", "Show", WindowUse::Show).enabled(self.windows.front() != Some(id)));
        entries.push(does("hide", "Hide in Deskbar", WindowUse::Hide).enabled(!window.minimized));
        entries.push(does("zoom", "Zoom", WindowUse::Zoom));
        if self.windows.workspaces > 1 {
            entries.push(Entry::separator());
            for number in 1..=self.windows.workspaces.min(8) {
                entries.push(
                    does(
                        &format!("workspace.{number}"),
                        &format!("Workspace {number}"),
                        WindowUse::Workspace(number),
                    )
                    .kind(Kind::Radio(window.workspace == number)),
                );
            }
        }
        entries.push(Entry::separator());
        entries.push(does("close", "Close", WindowUse::Close));
        entries
    }
}

/// More apps than fit on the display, in menus of their own: `A – F`, `G – P`, `Q – Z`.
fn by_letter(apps: Vec<Entry>) -> Vec<Entry> {
    const MOST: usize = 20;
    let letter = |entry: Option<&Entry>| -> String {
        let first = entry.and_then(|entry| entry.text.chars().next());
        first.into_iter().flat_map(char::to_uppercase).collect()
    };
    let size = apps.len().div_ceil(apps.len().div_ceil(MOST));
    let mut parts: Vec<Entry> = Vec::new();
    let mut apps = apps.into_iter().peekable();
    while apps.peek().is_some() {
        let part: Vec<Entry> = apps.by_ref().take(size).collect();
        let (first, last) = (letter(part.first()), letter(part.last()));
        let text = if first == last {
            first
        } else {
            format!("{first} – {last}")
        };
        let id = format!("deskbar.menu.part.{}", parts.len() + 1);
        let mut entry = Entry::new(id, text, Act::Dismiss).icon(Icon::look("folder"));
        entry.act = None;
        entry.children = part;
        parts.push(entry);
    }
    parts
}

/// The icon for an app that isn't installed, such as Doma itself, if the look has one of this name.
fn look_icon(app: &str) -> Icon {
    let name = app.to_lowercase();
    if doma_look::icon_names().any(|icon| icon == name) {
        Icon::look(&name)
    } else {
        Icon::look("app")
    }
}

/// What can be done with a notification in the list: what a click on it did, what its app offers, and closing it.
fn message_buttons(missed: &Missed) -> Vec<Entry> {
    let answers = |name: &str, text: &str, key: &str| {
        Entry::new(
            format!("deskbar.missed.{}.{name}", missed.id),
            text,
            Act::AnswerMissed(missed.id, key.into()),
        )
    };
    let open = missed.opens.then(|| answers("open", "Open", ""));
    let own = missed
        .buttons
        .iter()
        .map(|button| answers(&format!("action.{}", button.key), &button.text, &button.key));
    let close = Entry::new(
        format!("deskbar.missed.{}.close", missed.id),
        "Close",
        Act::ForgetMissed(vec![missed.id]),
    );
    open.into_iter().chain(own).chain([close]).collect()
}

/// A name as a part of an address, where some letters mean something.
fn in_address(name: &str) -> String {
    let mut address = String::new();
    for byte in name.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                address.push(byte.into());
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

/// So many letters of a notification show on one line of the list.
const FITS: usize = 36;
/// So that a menu still fits on a small screen. Settings has all of them.
const MOST_LINES: usize = 12;
const MOST_MISSED: usize = 8;

fn item_entries(key: &str, entries: &[ItemEntry]) -> Vec<Entry> {
    entries
        .iter()
        .map(|entry| {
            if entry.separator {
                return Entry::separator();
            }
            let act = Act::Item(key.to_owned(), ItemUse::Choose(entry.id));
            let mut line = Entry::new(format!("tray.entry.{}", entry.id), entry.text.clone(), act)
                .enabled(entry.enabled)
                .kind(match entry.checked {
                    None => Kind::Command,
                    Some(on) if entry.radio => Kind::Radio(on),
                    Some(on) => Kind::Check(on),
                });
            if !entry.children.is_empty() {
                line.act = None;
                line.children = item_entries(key, &entry.children);
            }
            line
        })
        .collect()
}
