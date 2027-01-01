//! The menus of the taskbar as plain d.map(|at| pin_menu(&apps[at], at, apps.len(), self.apps.has_program(id)))a. What a line does is part of it, so tests can choose one without a window.

use super::apps::{App, Catalog, Icon};
use super::battery;
use super::clock::{self, Month};
use super::programs::{Folder, Named};
use super::tray::{AWAKE, ItemEntry, Link, Night, Output, System, Tailscale, Use, Wireless, Wish};
use super::{Act, ItemUse, Recent, Taskbar};
use doma_bus::types::{Missed, PowerNow, Shared, StaysAwake};
use doma_platform::network::signal_words;

/// Which menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Menu {
    /// The Start menu: all apps, and the way out.
    Start,
    /// The tray signs behind the arrow. Each has its own control instead of a menu line.
    Tray,
    /// The windows whose buttons don't fit on the bar any more. The first so many do.
    More(usize),
    Pin(String),
    Pins(usize),
    Wifi,
    Bluetooth,
    /// The private network.
    Tailscale,
    Printer,
    Builds,
    Volume,
    Night,
    /// The keyboard layouts.
    Layout,
    Battery,
    /// How long the computer stays awake.
    Awake,
    /// Who sees displays or windows.
    Sharing,
    /// The month, which a click on the clock opens.
    Clock(clock::Calendar),
    /// What the other mouse button opens there.
    AboutClock,
    /// What it opens where the taskbar is empty.
    Bar,
    Missed,
    /// Of a third-party icon, by its key.
    Item(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Command,
    Check(bool),
    Radio(bool),
    Separator,
    /// The command that opens something, in bold.
    Strong,
    /// Small and soft, above the lines it is about.
    Heading,
    /// Words that can't be chosen.
    Note,
    /// The volume or the brightness, from 0 to 100, and whether it is silent for now.
    Slider(u8, bool),
    /// How much is left in the battery. Its picture, and what the computer runs on.
    Battery(&'static str, String),
    /// How full one of several batteries is, and what it does.
    Gauge(u8, &'static str),
    /// A keyboard layout, with its two letters. Whether it is the one in use.
    Layout(bool),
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
    /// Small signs at the right end, each in a column of its own, and what they say in words.
    pub signs: [Option<String>; 2],
    pub value: Option<String>,
    pub kind: Kind,
    pub enabled: bool,
    pub act: Option<Act>,
    pub children: Vec<Entry>,
    /// What a right-click on it opens. The first one is what a click does.
    pub more: Vec<Entry>,
}

impl Entry {
    pub(super) fn new(id: impl Into<String>, text: impl Into<String>, act: Act) -> Entry {
        Entry {
            id: id.into(),
            text: text.into(),
            icon: None,
            signs: [None, None],
            value: None,
            kind: Kind::Command,
            enabled: true,
            act: Some(act),
            children: Vec::new(),
            more: Vec::new(),
        }
    }

    fn icon(mut self, icon: Icon) -> Entry {
        self.icon = Some(icon);
        self
    }

    pub(super) fn kind(mut self, kind: Kind) -> Entry {
        self.kind = kind;
        self
    }

    fn enabled(mut self, enabled: bool) -> Entry {
        self.enabled = enabled;
        self
    }

    pub(super) fn only(kind: Kind, text: impl Into<String>) -> Entry {
        Entry {
            id: String::new(),
            text: text.into(),
            icon: None,
            signs: [None, None],
            value: None,
            kind,
            enabled: false,
            act: None,
            children: Vec::new(),
            more: Vec::new(),
        }
    }

    fn slider(id: &str, text: &str, level: Kind) -> Entry {
        Entry {
            id: id.into(),
            enabled: true,
            ..Entry::only(level, text)
        }
    }

    fn submenu(id: &str, text: &str, icon: &str, children: Vec<Entry>) -> Entry {
        Entry {
            id: id.into(),
            icon: Some(Icon::look(icon)),
            enabled: true,
            children,
            ..Entry::only(Kind::Command, text)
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
                .or_else(|| Entry::find(&entry.more, id))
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

/// Loudspeakers or microphones to choose from. The one in use comes first, as in the list of networks.
fn devices(sort: &str, all: &[Output], wish: fn(String) -> Wish) -> Vec<Entry> {
    let mut all: Vec<_> = all.iter().collect();
    all.sort_by_key(|device| !device.chosen);
    let line = |(at, device): (usize, &&Output)| {
        let mut id = format!("tray.volume.{sort}.{}", device.name);
        // Two of the same kind have the same name, and each needs its own line.
        let same = all[..at].iter().filter(|other| other.name == device.name);
        match same.count() {
            0 => {}
            more => id.push_str(&format!(".{}", more + 1)),
        }
        let wish = Act::Wish(wish(device.id.clone()));
        Entry::new(id, device.name.clone(), wish).kind(Kind::Radio(device.chosen))
    };
    all.iter().take(MOST_LINES).enumerate().map(line).collect()
}

fn adjust_clock() -> Entry {
    Entry::new(
        "taskbar.clock.adjust",
        "Adjust date and time",
        Act::Settings("time".into()),
    )
}

impl Taskbar {
    /// What is in a menu right now. An open menu asks again whenever something changes.
    pub fn menu(&self, menu: &Menu) -> Vec<Entry> {
        match menu {
            Menu::Start => self.start(),
            Menu::Tray => Vec::new(),
            Menu::Wifi => self.wifi(&self.shown_networks()),
            Menu::Tailscale => self.tailscale(),
            Menu::Printer => self.printer(),
            Menu::Builds => vec![Entry::new(
                "tray.builds.open",
                "Open Build Monitor",
                Act::Open("builds".into()),
            )],
            Menu::Bluetooth => self.bluetooth(),
            Menu::Volume => self.volume(),
            Menu::Night => self.night(),
            Menu::Layout => self.system().layouts.menu(),
            Menu::Battery => self.battery(),
            Menu::Awake => self.awake(),
            Menu::Sharing => self.sharing_menu(),
            Menu::Clock(calendar) => vec![
                Entry::only(Kind::Month(clock::month(self.now(), *calendar)), ""),
                Entry::separator(),
                adjust_clock(),
            ],
            Menu::AboutClock => vec![adjust_clock()],
            Menu::Bar => vec![
                Entry::new("menu.tasks", "Task Manager", Act::Open("tasks".into()))
                    .icon(Icon::look("tasks")),
                Entry::new("menu.show-desktop", "Show the desktop", Act::ToggleDesktop)
                    .icon(Icon::look("show-desktop")),
                Entry::separator(),
                Entry::new(
                    "menu.tray-icons",
                    "Tray Icons…",
                    Act::Settings("tray-icons".into()),
                )
                .icon(Icon::look("settings")),
                adjust_clock(),
            ],
            Menu::Missed => self.missed_menu(),
            Menu::More(shown) => self.more_windows(*shown),
            Menu::Pin(id) => {
                let apps = self.quick();
                apps.iter()
                    .position(|app| app.id == *id)
                    .map(|at| pin_menu(&apps[at], at, apps.len(), self.apps.has_program(id)))
                    .unwrap_or_default()
            }
            Menu::Pins(shown) => {
                let apps = self.quick();
                apps.iter()
                    .enumerate()
                    .skip(*shown)
                    .map(|(at, app)| Entry {
                        more: pin_menu(app, at, apps.len(), self.apps.has_program(&app.id)),
                        ..Entry::new(
                            format!("pin.{}.open", app.id),
                            app.name.clone(),
                            Act::Open(app.id.clone()),
                        )
                        .icon(app.icon.clone())
                    })
                    .collect()
            }
            Menu::Item(key) => self
                .items
                .iter()
                .find(|item| item.key == *key)
                .map(|item| item_entries(key, &item.menu))
                .unwrap_or_default(),
        }
    }

    fn start(&self) -> Vec<Entry> {
        let open = |app: App| {
            let id = format!("menu.{}", app.id);
            let open = || Act::Open(app.id.clone());
            let first = Entry::new(format!("{id}.open"), "Open", open());
            let has_program = self.apps.has_program(&app.id);
            Entry {
                more: [first]
                    .into_iter()
                    .chain(properties(&id, &app, has_program))
                    .collect(),
                ..Entry::new(id, app.name.as_str(), open()).icon(app.icon.clone())
            }
        };
        let own = |names: &[&str]| -> Vec<Entry> {
            let apps = names.iter().filter_map(|name| Catalog::own(name));
            apps.map(open).collect()
        };
        let mut entries = Vec::new();
        if let Some(app) = self.apps.installer() {
            entries.extend([open(app), Entry::separator()]);
        }
        let programs = self.programs();
        entries.extend(own(&["software", "updates"]));
        entries.push(Entry::separator());
        entries.push(Entry::submenu(
            "menu.apps",
            "Programs",
            "programs",
            self.in_folder(&programs, &programs.paths()),
        ));
        entries.push(Entry::submenu(
            "menu.recent",
            "Documents",
            "documents",
            recent_files(&self.recent),
        ));
        entries.extend(own(&["settings", "search", "about"]));
        entries.push(Entry::separator());
        let ends = |id: &str, text: &str, icon: &str, act: Act| {
            Entry::new(format!("menu.{id}"), text, act).icon(Icon::look(icon))
        };
        entries.extend([
            ends("lock", "Lock", "lock", Act::Lock),
            ends("shut-down", "Shut down…", "shutdown", Act::AskToLeave),
        ]);
        entries
    }

    /// The menu of a folder, and in it those of the folders in there. `all` are the paths of every folder there is.
    fn in_folder(&self, folder: &Folder, all: &[String]) -> Vec<Entry> {
        let mut entries: Vec<Entry> = folder
            .folders
            .iter()
            .map(|folder| {
                let id = format!("menu.folder.{}", folder.path);
                let inside = self.in_folder(folder, all);
                Entry {
                    more: about_folder(&id, folder),
                    ..Entry::submenu(&id, folder.name(), "programs", inside)
                }
            })
            .collect();
        let apps = folder.apps.iter().map(|app| {
            // Some of Doma's own apps are in the Start menu itself, too, and every line has an ID of its own.
            let id = match Catalog::own(&app.id) {
                Some(_) => format!("menu.system.{}", app.id),
                None => format!("menu.{}", app.id),
            };
            let chosen = self.places.contains_key(&app.id);
            let has = [self.is_pinned(&app.id), self.apps.has_program(&app.id)];
            Entry {
                more: about_app(&id, app, &folder.path, all, chosen, has),
                icon: Some(app.icon.clone()),
                ..Entry::new(id, app.name.as_str(), Act::Open(app.id.clone()))
            }
        });
        let apps: Vec<Entry> = apps.collect();
        let fit = entries.len() + apps.len() <= self.room_for_apps();
        entries.extend(match fit {
            true => apps,
            false => by_letter(apps, &folder.path),
        });
        entries
    }

    /// How many lines a menu beside the Start menu can have on this display.
    fn room_for_apps(&self) -> usize {
        let height = match self.windows.desktop.height {
            height if height > 0.0 => height,
            _ => 900.0,
        };
        // The bar and the edges of the menu.
        const REST: f64 = 40.0 + 6.0;
        ((height - REST) / 20.0).max(4.0) as usize
    }

    fn more_windows(&self, shown: usize) -> Vec<Entry> {
        let rows = self.rows().into_iter().skip(shown);
        rows.map(|row| {
            let id = format!("taskbar.window.{}", row.number);
            Entry::new(id, super::plain(&row.title, 60), Act::Line(row.id)).icon(row.icon)
        })
        .collect()
    }

    pub(super) fn wifi(&self, networks: &[Wireless]) -> Vec<Entry> {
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
        if wifi.on && networks.is_empty() {
            entries.push(Entry::note("Looking for networks…"));
        }
        // Without the switch above there is nothing to join.
        for network in networks {
            let used = wifi.on && network.used == Use::Yes;
            let act = if network.ready {
                Act::Wish(Wish::Join(network.id.clone()))
            } else {
                // Control Panel asks for the password.
                Act::Settings(format!("wifi/network/{}", in_address(&network.name)))
            };
            let text = match network.used {
                Use::Connecting if wifi.on => format!("{} (connecting)", network.name),
                _ => network.name.clone(),
            };
            // An open network can borrow the name of another one.
            let twins = networks.iter().filter(|twin| twin.name == network.name);
            let id = match twins.filter(|twin| twin.id < network.id).count() {
                0 => format!("tray.wifi.network.{}", network.name),
                before => format!("tray.wifi.network.{}.{}", network.name, before + 1),
            };
            let mut line = Entry::new(id, text, act)
                .kind(Kind::Check(used))
                .enabled(wifi.on && !network.gone);
            let waves = (!network.gone).then_some(network.waves);
            line.value = Some(signal_words(waves, network.secured));
            line.signs = [
                network.secured.then(|| "secured".into()),
                waves.map(|waves| format!("tray-wifi-{}", waves.min(3))),
            ];
            if used {
                // There is nothing left to do.
                line.act = None;
            }
            entries.push(line);
        }
        if wifi.on || !networks.is_empty() {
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

    /// What a click on the sign of the private network opens.
    fn tailscale(&self) -> Vec<Entry> {
        let Some(tailscale) = self.system().tailscale else {
            return vec![Entry::note("Tailscale isn't running.")];
        };
        let mut entries = tailscale_link(&tailscale);
        if tailscale.link == Link::On {
            entries.extend([Entry::separator(), Entry::only(Kind::Heading, "Online")]);
            entries.extend(online(&tailscale));
        }
        if has_exits(&tailscale) {
            entries.extend([Entry::separator(), Entry::only(Kind::Heading, "Exit node")]);
            entries.extend(exits(&tailscale));
        }
        entries.extend([Entry::separator(), tailscale_settings()]);
        entries
    }

    /// What a click on the sign of the printer opens.
    fn printer(&self) -> Vec<Entry> {
        use doma_printing::Act as Do;
        let open = Entry::new(
            "tray.printer.open",
            "Open Printers",
            Act::Open("printers".into()),
        );
        let Some(printing) = self.system().printing else {
            return vec![Entry::note("Nothing is printed."), open.kind(Kind::Strong)];
        };
        let id = printing.id.clone();
        let wish = |act: Do| Act::Wish(Wish::Print(act));
        let mut entries = vec![
            Entry::new(
                "tray.printer.queue",
                printing.name.as_str(),
                Act::Queue(id.clone()),
            )
            .icon(Icon::look("print"))
            .kind(Kind::Strong),
            Entry::new(
                "tray.printer.document",
                printing.line.as_str(),
                Act::Queue(id.clone()),
            ),
        ];
        if printing.needs_somebody || printing.paused {
            entries.push(Entry::note(printing.does.as_str()));
        }
        entries.extend([
            Entry::separator(),
            Entry::new(
                "tray.printer.cancel",
                "Cancel this document",
                wish(Do::Cancel(printing.document)),
            ),
            match printing.paused {
                false => Entry::new("tray.printer.pause", "Pause printing", wish(Do::Pause(id))),
                true => Entry::new("tray.printer.go-on", "Go on printing", wish(Do::GoOn(id))),
            },
            Entry::separator(),
            open.kind(Kind::Strong),
        ]);
        entries
    }

    fn volume(&self) -> Vec<Entry> {
        let Some(sound) = self.system().sound else {
            return vec![Entry::note("Sound isn't running.")];
        };
        // Moving it is also the way out of silence.
        let level = Kind::Slider(sound.volume, sound.muted);
        let mut entries = vec![
            Entry::slider("tray.volume.level", "Volume", level),
            Entry::new(
                "tray.volume.mute",
                "Mute",
                Act::Wish(Wish::Mute(!sound.muted)),
            )
            .kind(Kind::Check(sound.muted)),
        ];
        if !sound.outputs.is_empty() {
            entries.push(Entry::separator());
        }
        entries.extend(devices("output", &sound.outputs, Wish::Output));
        if !sound.inputs.is_empty() {
            entries.extend([Entry::separator(), Entry::only(Kind::Heading, "Microphone")]);
        }
        entries.extend(devices("input", &sound.inputs, Wish::Input));
        entries.push(Entry::separator());
        for (id, words, page) in [
            ("control", "Volume Control…", "volume"),
            // To the tab with the devices, because that is what this menu is about.
            ("settings", "Sounds and Multimedia…", "sound/output"),
        ] {
            let id = format!("tray.volume.{id}");
            entries.push(Entry::new(id, words, Act::Settings(page.into())));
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
            ]);
        }
        entries.push(Entry::only(Kind::Heading, "Night light"));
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
            Act::Settings("display/night-light".into()),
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
        let system = self.system();
        let Some(battery) = &system.battery else {
            return vec![Entry::note("This computer has no battery.")];
        };
        let warned = system.power.warning.is_some();
        let runs = Kind::Battery(battery.picture(), battery.runs(warned));
        let mut entries = vec![Entry {
            id: "tray.battery.left".into(),
            ..Entry::only(runs, battery.title())
        }];
        entries.push(Entry::separator());
        // The only one has said everything already.
        if battery.each.len() > 1 {
            let each = (1..)
                .zip(&battery.each)
                .map(|(number, (percent, turn))| Entry {
                    id: format!("tray.battery.{number}"),
                    ..Entry::only(
                        Kind::Gauge(*percent, battery::does(*turn)),
                        format!("Battery {number}"),
                    )
                });
            entries.extend(each);
            entries.push(Entry::separator());
        }
        entries.extend(modes(&system.power));
        // How long is at the cup.
        let awake = system.power.awake.is_some();
        let wish = Wish::StayAwake((!awake).then(StaysAwake::default));
        entries.push(
            Entry::new("tray.battery.awake", "Stay awake", Act::Wish(wish))
                .kind(Kind::Check(awake)),
        );
        entries.push(Entry::new(
            "tray.battery.settings",
            "Power Options…",
            Act::Settings("power".into()),
        ));
        entries
    }

    fn awake(&self) -> Vec<Entry> {
        let System { power, has_lid, .. } = self.system();
        let awake = power.awake;
        let closed_lid = awake.is_some_and(|awake| awake.closed_lid);
        let now = self.now().timestamp().as_second();
        let mut entries = vec![Entry::only(Kind::Heading, "Stay awake")];
        // The one in force is there to be chosen again, and then its time begins anew.
        entries.extend(AWAKE.map(|(minutes, text)| {
            let wish = StaysAwake {
                closed_lid,
                ..StaysAwake::since(now, minutes)
            };
            let on = awake.is_some_and(|awake| {
                (awake.minutes, awake.until.is_some()) == (minutes, wish.until.is_some())
            });
            let act = Act::Wish(Wish::StayAwake(Some(wish)));
            Entry::new(format!("tray.awake.{minutes}"), text, act).kind(Kind::Radio(on))
        }));
        if has_lid {
            let wish = Act::Wish(Wish::ClosedLid(!closed_lid));
            let words = "Even with the lid closed";
            entries.extend([
                Entry::separator(),
                Entry::new("tray.awake.closed-lid", words, wish).kind(Kind::Check(closed_lid)),
            ]);
        }
        let sleep = match awake.and_then(|awake| self.awake_until(awake)) {
            Some(until) => format!("Allow sleep (awake {until})"),
            None => "Allow sleep".into(),
        };
        entries.extend([
            Entry::separator(),
            Entry::new("tray.awake.off", sleep, Act::Wish(Wish::StayAwake(None)))
                .enabled(awake.is_some()),
            Entry::separator(),
            Entry::new(
                "tray.awake.settings",
                "Power Options…",
                Act::Settings("power".into()),
            ),
        ]);
        entries
    }

    fn missed_menu(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self
            .missed
            .iter()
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
                let mut entry = Entry::new(
                    format!("taskbar.missed.{}", missed.id),
                    super::plain(title, 200),
                    Act::ReadMissed(missed.id),
                )
                .icon(icon)
                .kind(Kind::Message {
                    text: if open { missed.text.clone() } else { line },
                    when,
                    new: missed.new,
                    open,
                });
                entry.children = message_buttons(missed, open);
                entry
            })
            .collect();
        entries.push(
            Entry::new("taskbar.missed.read", "Mark all as read", Act::MarkAllRead)
                .enabled(self.missed.iter().any(|m| m.new)),
        );
        entries.push(
            Entry::new(
                "taskbar.missed.clear",
                "Dismiss all",
                Act::ForgetMissed(self.missed.iter().map(|missed| missed.id).collect()),
            )
            .enabled(!self.missed.is_empty()),
        );
        entries
    }
}

fn tailscale_settings() -> Entry {
    Entry::new(
        "tray.tailscale.settings",
        "Tailscale settings…",
        Act::Settings("tailscale".into()),
    )
}

/// Whether this computer is connected, or what is missing for that.
fn tailscale_link(tailscale: &Tailscale) -> Vec<Entry> {
    let settings = |text: &str| {
        Entry::new(
            "tray.tailscale.sign-in",
            text,
            Act::Settings("tailscale".into()),
        )
    };
    let on = matches!(tailscale.link, Link::On | Link::Connecting);
    let mut entries = match tailscale.link {
        Link::On | Link::Connecting | Link::Off => vec![
            Entry::new(
                "tray.tailscale.on",
                "Tailscale",
                Act::Wish(Wish::Tailscale(!on)),
            )
            .kind(Kind::Check(on)),
        ],
        Link::SignedOut => vec![settings("Sign in…")],
        Link::Expired => vec![Entry::note(tailscale.words()), settings("Sign in again…")],
        Link::SigningIn | Link::Approval => vec![Entry::note(tailscale.words())],
    };
    let broken = tailscale.exit.as_ref().is_some_and(|exit| !exit.works);
    if tailscale.link == Link::On && broken {
        entries.push(Entry::note(tailscale.words()));
    }
    entries
}

/// The devices that are online, each with a menu of what can be done with it.
fn online(tailscale: &Tailscale) -> Vec<Entry> {
    if tailscale.devices.is_empty() {
        return vec![Entry::note("No other device")];
    }
    let devices = tailscale.devices.iter().take(MOST_LINES).map(|device| {
        let id = format!("tray.tailscale.device.{}", device.name);
        let copy = |what: &str, text: &str, value: &str| {
            Entry::new(format!("{id}.{what}"), text, Act::Copy(value.into()))
                .enabled(!value.is_empty())
        };
        let name = match device.full_name.as_str() {
            "" => &device.name,
            whole => whole,
        };
        let mut children = vec![
            copy("copy-name", "Copy name", name),
            copy("copy-address", "Copy address", &device.address),
        ];
        if let Some(target) = &device.ssh {
            children.push(Entry::new(
                format!("{id}.ssh"),
                "Open a terminal with SSH",
                Act::Ssh(target.clone()),
            ));
        }
        Entry {
            icon: None,
            ..Entry::submenu(&id, &device.name, "", children)
        }
    });
    devices.collect()
}

fn has_exits(tailscale: &Tailscale) -> bool {
    tailscale.link == Link::On && (!tailscale.exits.is_empty() || tailscale.exit.is_some())
}

/// None, and every device that offers itself.
fn exits(tailscale: &Tailscale) -> Vec<Entry> {
    let used = tailscale.exit.as_ref();
    let entry = |id: &str, text: &str, wish: Option<String>| {
        let chosen = used.map(|exit| &exit.id) == wish.as_ref();
        Entry::new(
            format!("tray.tailscale.exit.{id}"),
            text,
            Act::Wish(Wish::Exit(wish)),
        )
        .kind(Kind::Radio(chosen))
    };
    let mut entries = vec![entry("none", "None", None)];
    let offers = tailscale.exits.iter().take(MOST_LINES);
    entries.extend(offers.map(|(id, name)| entry(name, name, Some(id.clone()))));
    if let Some(exit) = used.filter(|exit| !tailscale.exits.iter().any(|(id, _)| *id == exit.id)) {
        entries.push(entry(&exit.name, &exit.name, Some(exit.id.clone())));
    }
    entries
}

/// The properties of an app in Control Panel: where its program is, and what it may do.
pub(super) fn app_page(id: &str) -> String {
    format!("app/{}", in_address(id))
}

/// **Open in Explorer** and **Properties**, below a line of their own. Without a program that can be shown, only the second one.
fn properties(id: &str, app: &App, has_program: bool) -> impl Iterator<Item = Entry> + use<> {
    let show = Act::ShowProgram(app.id.clone());
    let show = Entry::new(format!("{id}.show"), "Open in Explorer", show);
    let page = Act::Settings(app_page(&app.id));
    let page = Entry::new(format!("{id}.properties"), "Properties", page);
    let show = has_program.then_some(show);
    [Entry::separator()].into_iter().chain(show).chain([page])
}

/// What can be done with an app in **Programs**: open it, put it into another folder, and see where it is and what it may do.
fn about_app(
    id: &str,
    app: &App,
    folder: &str,
    all: &[String],
    chosen: bool,
    [pinned, has_program]: [bool; 2],
) -> Vec<Entry> {
    let to = |path: &str, name: String| {
        let act = Act::Place(app.id.clone(), Some(path.to_owned()));
        Entry::new(format!("{id}.to.{path}"), name, act).kind(Kind::Radio(path == folder))
    };
    let mut places = vec![to("", "Programs".into())];
    places.extend(all.iter().map(|path| to(path, folder_name(path))));
    places.push(Entry::separator());
    let new = Act::NameFolder(Named::NewFor(app.id.clone()));
    places.push(Entry::new(format!("{id}.new-folder"), "New folder…", new));
    if chosen {
        let decide = Act::Place(app.id.clone(), None);
        places.push(Entry::new(format!("{id}.unset"), "Let Doma decide", decide));
    }
    let mut entries = vec![
        Entry::new(format!("{id}.open"), "Open", Act::Open(app.id.clone())),
        pin_choice(id, app, pinned),
        Entry::separator(),
        Entry {
            icon: None,
            ..Entry::submenu(&format!("{id}.move"), "Move to", "", places)
        },
    ];
    entries.extend(properties(id, app, has_program));
    entries
}

/// What can be done with a folder of the owner's. Those that Doma makes come and go with the apps.
fn about_folder(id: &str, folder: &Folder) -> Vec<Entry> {
    if folder.by_doma {
        return Vec::new();
    }
    let path = || folder.path.clone();
    let rename = Act::NameFolder(Named::Folder(path()));
    vec![
        Entry::new(format!("{id}.rename"), "Rename…", rename),
        Entry::new(
            format!("{id}.remove"),
            "Remove folder",
            Act::RemoveFolder(path()),
        ),
    ]
}

/// `Work › Drawing`
pub fn folder_name(path: &str) -> String {
    match path {
        "" => "Programs".into(),
        path => path.replace('/', " › "),
    }
}

/// The files that were opened last, the latest first.
fn recent_files(recent: &[Recent]) -> Vec<Entry> {
    if recent.is_empty() {
        return vec![Entry::note("No files yet")];
    }
    let files = recent.iter().enumerate().map(|(number, file)| {
        let id = format!("menu.recent.{}", number + 1);
        Entry::new(
            id,
            super::plain(&file.name, 50),
            Act::File(file.path.clone()),
        )
        .icon(Icon::look(file.icon))
    });
    files.collect()
}

/// More apps than fit on the display, in menus of their own: `A – F`, `G – P`, `Q – Z`.
fn by_letter(apps: Vec<Entry>, folder: &str) -> Vec<Entry> {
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
        let id = format!("menu.part.{folder}{}", parts.len() + 1);
        parts.push(Entry::submenu(&id, &text, "programs", part));
    }
    parts
}

/// The icon for an app that isn't installed, such as Doma itself, if the look has one of this name.
fn look_icon(app: &str) -> Icon {
    let name = app.to_lowercase();
    // Doma only speaks up about a battery when it is low.
    if name == "battery" {
        return Icon::look("battery-empty");
    }
    if doma_look::icon_names().any(|icon| icon == name) {
        Icon::look(&name)
    } else {
        Icon::look("app")
    }
}

/// What can be done with a notification in the list: what a click on it did, what its app offers, and closing it.
fn message_buttons(missed: &Missed, selected: bool) -> Vec<Entry> {
    let answers = |name: &str, text: &str, key: &str| {
        Entry::new(
            format!("taskbar.missed.{}.{name}", missed.id),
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
        format!("taskbar.missed.{}.close", missed.id),
        "Dismiss",
        Act::ForgetMissed(vec![missed.id]),
    );
    if selected {
        open.into_iter().chain(own).chain([close]).collect()
    } else {
        vec![close]
    }
}

/// A name as a part of an address, where some letters mean something.
pub(crate) fn in_address(name: &str) -> String {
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

/// So that a menu still fits on a small screen. Control Panel has all of them.
pub(super) const MOST_LINES: usize = 12;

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

/// The power modes that this computer has, with a mark at the one in force. Nothing if there is no choice.
fn modes(power: &PowerNow) -> Vec<Entry> {
    if power.modes.len() < 2 {
        return Vec::new();
    }
    let mut entries = vec![Entry::only(Kind::Heading, "Power mode for now")];
    entries.extend(power.modes.iter().map(|mode| {
        let id = format!("tray.battery.mode.{}", mode.name());
        Entry::new(id, mode.title(), Act::Wish(Wish::Mode(*mode)))
            .kind(Kind::Radio(power.mode == Some(*mode)))
    }));
    entries.push(Entry::separator());
    entries
}

fn pin_choice(id: &str, app: &App, pinned: bool) -> Entry {
    let (action, text) = if pinned {
        ("unpin", "Unpin from taskbar")
    } else {
        ("pin", "Pin to taskbar")
    };
    Entry::new(
        format!("{id}.{action}"),
        text,
        Act::Pin(app.id.clone(), !pinned),
    )
}

fn pin_menu(app: &App, at: usize, count: usize, has_program: bool) -> Vec<Entry> {
    let id = format!("pin.{}", app.id);
    let mut entries = vec![
        Entry::new(
            format!("{id}.launch"),
            format!("Open {}", app.name),
            Act::Open(app.id.clone()),
        )
        .icon(app.icon.clone()),
        Entry::separator(),
        Entry::new(
            format!("{id}.left"),
            "Move left",
            Act::MovePin(app.id.clone(), at.saturating_sub(1)),
        )
        .enabled(at > 0),
        Entry::new(
            format!("{id}.right"),
            "Move right",
            Act::MovePin(app.id.clone(), at + 1),
        )
        .enabled(at + 1 < count),
        Entry::separator(),
        pin_choice(&id, app, true),
    ];
    entries.extend(properties(&id, app, has_program));
    entries
}
