//! Everything the taskbar knows and decides. Nothing here draws, waits or talks to anyone.
//!
//! What happens outside arrives as [`News`] through [`Taskbar::hear`]. What the owner does arrives as an [`Act`] through
//! [`Taskbar::act`]. Both return what has to be asked of others, each with a [`Ticket`]. The answer comes back as
//! [`News::Answer`], whenever it does. Until then the taskbar shows what the owner chose, and if it is refused, it shows what is
//! true again and says why.

pub mod apps;
pub mod changes;
pub mod clock;
pub mod menu;
pub mod tray;
pub mod windows;

#[cfg(test)]
mod tests;

use apps::Catalog;
use changes::{Changes, Known};
use doma_bus::types::{Job, JobState, Missed, Shared, Status};
use doma_profile::Change;
use jiff::ZonedDateTime;
use menu::{Entry, Menu};
use serde_json::json;
use std::collections::BTreeMap;
use tray::{
    Battery, Bluetooth, Item, ItemStatus, Key, Network, Night, Sign, Sound, System, Wish,
    next_brightness,
};
use windows::{Area, Page, Row, Window, Windows};

/// Joins an order and its answer.
pub type Ticket = u64;

/// Something has happened.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Another minute.
    Time(ZonedDateTime),

    /// All windows. Replaces what was known.
    Windows(Vec<Window>),
    Window(Window),
    WindowClosed(u64),
    /// Somebody asked for the taskbar itself, with a shortcut. It takes the keyboard, or gives it back.
    Called,
    /// A key for the volume or the brightness was pressed.
    Key(Key),
    /// `current` counts from 1.
    Workspaces {
        current: u32,
        count: u32,
    },
    /// All displays together.
    Desktop(Area),

    Apps(Catalog),
    Night(Night),
    Status(Box<Status>),
    Job(Box<Job>),
    /// The profile service has stopped, and hasn't come back.
    ProfileGone,

    Network(Option<Network>),
    Bluetooth(Option<Bluetooth>),
    Sound(Option<Sound>),
    Battery(Option<Battery>),
    Brightness(Option<u8>),
    /// The icons of third-party apps.
    Items(Vec<Item>),
    Missed(Vec<Missed>),
    /// Who sees displays or windows right now.
    Sharing(Vec<Shared>),

    Answer(Ticket, Result<Reply, Refusal>),
    /// There is no answer yet, and the owner should see that.
    Slow(Ticket),
}

/// What an order brought.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Done,
    /// Temporary folders with new files in them, starting with `~/`.
    AtRisk(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Another program asks to wait. The owner can go on anyway.
    pub busy: bool,
    /// A sentence for the owner.
    pub text: String,
}

/// Something to ask of another program. The one who does it always answers, at the latest after a while.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub ticket: Ticket,
    pub order: Order,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    /// Starts an app, or shows it if it is running.
    Open {
        app: String,
        files: Vec<String>,
    },
    Window(u64, WindowUse),
    Workspace(u32),
    Lock,
    /// Which folders would lose something by a restart.
    AtRisk,
    Leave {
        how: How,
        anyway: bool,
    },
    /// Changes the profile.
    Apply(Vec<Change>),
    /// Makes the version that is being looked at the current one.
    KeepVersion,
    /// Changes something about the computer. Never `Wish::Night`, which is in the profile.
    System(Wish),
    /// Looks for networks, because someone wants to see them.
    LookForNetworks,
    /// Looks which apps are installed.
    ReadApps,
    /// Does something with the icon of a third-party app.
    Item(String, ItemUse),
    /// Does what a click on a notification does, or one of its buttons. An empty key is the click.
    AnswerMissed(u32, String),
    ForgetMissed(Vec<u32>),
    SeenMissed,
    /// Takes back what an app sees, by the ID of [`Shared`].
    StopSharing(String),
    /// Tells the owner something, as a notification.
    Tell {
        title: String,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowUse {
    Show,
    Hide,
    Zoom,
    Close,
    Workspace(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Restart,
    ShutDown,
}

impl How {
    pub fn words(self) -> &'static str {
        match self {
            How::Restart => "Restart",
            How::ShutDown => "Shut down",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemUse {
    /// A click.
    Activate,
    /// A click with the middle button.
    Secondary,
    /// Its menu is about to open, so it should be up to date.
    MenuOpens,
    /// A line in its menu, by number.
    Choose(i32),
    /// Up is negative.
    Scroll(i32),
}

/// What the owner does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Open(String),
    /// A page of Settings.
    Settings(String),
    /// The part about changes.
    Changes,
    /// A click on a window's line: shows it, or hides the one in front.
    Line(u64),
    Window(u64, WindowUse),
    Workspace(u32),
    Wish(Wish),
    Lock,
    Leave(How),
    LeaveAnyway(How),
    /// From the question before a restart.
    ShowFiles,
    KeepVersion,
    Dismiss,
    Item(String, ItemUse),
    /// Unfolds a notification in the list, or folds it again.
    ReadMissed(u32),
    AnswerMissed(u32, String),
    ForgetMissed(Vec<u32>),
    StopSharing(String),
}

/// A question or a message in a window of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub icon: &'static str,
    pub title: String,
    /// In bold.
    pub text: String,
    pub more: Vec<String>,
    /// From left to right.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// `alert.cancel`
    pub id: &'static str,
    pub text: String,
    pub act: Act,
    /// `Return` presses it.
    pub default: bool,
}

/// What the question is about.
#[derive(Debug, Clone, PartialEq)]
enum Asking {
    /// Waits for the answer before anything shows, because usually there is nothing to ask.
    AtRisk(How, Ticket),
    /// The answer takes its time.
    Slow(How, Ticket),
    Risk(How, Vec<String>),
    /// Nobody could say.
    Unknown(How),
    Busy(How, String),
    CantLeave(How, String),
    /// The change to make once the version is kept, and what that version is called.
    Visit(Wish, String),
}

/// How many missed notifications there are, for the line in the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissedCount {
    pub all: usize,
    pub new: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Taskbar {
    now: ZonedDateTime,
    windows: Windows,
    apps: Catalog,
    known: Known,
    system: System,
    wishes: Vec<(Ticket, Wish)>,
    /// The volume to ask for once the present one is set. A slider moves faster than the sound server answers.
    next: Vec<Wish>,
    items: Vec<Item>,
    missed: Vec<Missed>,
    shared: Vec<Shared>,
    /// The one in the list that shows its whole text.
    reading: Option<u32>,
    /// The owner came here with the keyboard, so what only a pointer gets to is here as well.
    by_key: bool,
    /// The front window when that happened.
    front_before: Option<u64>,
    asking: Option<Asking>,
    ticket: Ticket,
    waiting: BTreeMap<Ticket, Order>,
    /// What to do once an order is done.
    then: BTreeMap<Ticket, Wish>,
}

impl Taskbar {
    pub fn new(now: ZonedDateTime) -> Taskbar {
        Taskbar {
            now,
            windows: Windows::default(),
            apps: Catalog::default(),
            known: Known::default(),
            system: System::default(),
            wishes: Vec::new(),
            next: Vec::new(),
            items: Vec::new(),
            missed: Vec::new(),
            shared: Vec::new(),
            reading: None,
            by_key: false,
            front_before: None,
            asking: None,
            ticket: 0,
            waiting: BTreeMap::new(),
            then: BTreeMap::new(),
        }
    }

    pub fn now(&self) -> &ZonedDateTime {
        &self.now
    }

    pub fn changes(&self) -> Changes {
        self.known.say(&self.apps)
    }

    pub fn rows(&self) -> Vec<Row> {
        self.windows.rows(&self.apps)
    }

    pub fn pages(&self) -> Vec<Page> {
        self.windows.pages()
    }

    pub fn signs(&self) -> Vec<Sign> {
        tray::signs(&self.system())
    }

    /// `None` while nobody sees anything. Then there is no sign at all.
    pub fn sharing(&self) -> Option<Sign> {
        let value = match self.shared.as_slice() {
            [] => return None,
            [one] => menu::sees(one),
            more => format!("{} apps see your screen", more.len()),
        };
        Some(Sign {
            id: "tray.sharing",
            glyph: "screen",
            name: "Screen sharing",
            value,
            on: true,
            alarm: true,
            slides: false,
        })
    }

    /// The icons of third-party apps, each with the ID of its control. An item with nothing to say has none.
    pub fn items(&self) -> Vec<(String, &Item)> {
        let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
        self.items
            .iter()
            .filter(|item| item.status != ItemStatus::Passive)
            .map(|item| {
                let count = seen.entry(item.id.as_str()).or_default();
                *count += 1;
                let id = match *count {
                    1 => format!("tray.item.{}", item.id),
                    n => format!("tray.item.{}-{n}", item.id),
                };
                (id, item)
            })
            .collect()
    }

    /// Where the icons are on the bus, shown or not. For the next start.
    pub fn item_keys(&self) -> Vec<String> {
        self.items.iter().map(|item| item.key.clone()).collect()
    }

    /// `None` while there is nothing on the list.
    pub fn missed(&self) -> Option<MissedCount> {
        let all = self.listed().count();
        (all > 0).then(|| MissedCount {
            all,
            new: self.listed().filter(|m| m.new).count(),
        })
    }

    /// The notifications in the list. Those on the screen are there only for someone who can't click on them.
    fn listed(&self) -> impl Iterator<Item = &Missed> {
        let by_key = self.by_key;
        self.missed
            .iter()
            .filter(move |missed| by_key || !missed.shown)
    }

    /// Whether the owner came here with a key. Then the taskbar has the keyboard until something else should have it.
    pub fn is_by_key(&self) -> bool {
        self.by_key
    }

    /// The owner is done here.
    pub fn let_go(&mut self) {
        self.by_key = false;
    }

    /// The state of the computer, with everything the owner has chosen since.
    pub fn system(&self) -> System {
        let mut system = self.system.clone();
        for (_, wish) in &self.wishes {
            wish.apply(&mut system, false);
        }
        for wish in &self.next {
            wish.apply(&mut system, false);
        }
        system
    }

    fn send(&mut self, order: Order) -> Sent {
        self.ticket += 1;
        self.waiting.insert(self.ticket, order.clone());
        Sent {
            ticket: self.ticket,
            order,
        }
    }

    fn one(&mut self, order: Order) -> Vec<Sent> {
        vec![self.send(order)]
    }

    /// Takes in what has happened.
    pub fn hear(&mut self, news: News) -> Vec<Sent> {
        let sent = self.take_in(news);
        // Another window came to the front, and that is where the owner goes on.
        let front = self.windows.front();
        if self.by_key && front.is_some() && front != self.front_before {
            self.by_key = false;
        }
        sent
    }

    fn take_in(&mut self, news: News) -> Vec<Sent> {
        match news {
            News::Time(now) => self.now = now,
            News::Windows(windows) => self.windows.set(windows),
            News::Window(window) => self.windows.change(window),
            News::WindowClosed(id) => self.windows.close(id),
            News::Key(key) => return self.key(key),
            News::Called => {
                self.by_key = !self.by_key;
                self.front_before = self.windows.front();
            }
            News::Workspaces { current, count } => {
                self.windows.workspace = current;
                self.windows.workspaces = count;
            }
            News::Desktop(area) => self.windows.desktop = area,
            News::Apps(apps) => self.apps = apps,
            News::Night(night) => self.system.night = Some(night),
            News::Status(status) => {
                self.known.status = Some(*status);
                self.known.gone = false;
            }
            News::Job(job) => {
                // Another system is in place, and it may have other apps.
                let new_system = job.state == JobState::Done
                    && matches!(job.kind.as_str(), "activate" | "visit");
                self.known.job(*job);
                if new_system {
                    return self.one(Order::ReadApps);
                }
            }
            News::ProfileGone => {
                self.known = Known {
                    gone: true,
                    ..Known::default()
                };
                self.system.night = None;
            }
            News::Network(network) => self.system.network = network,
            News::Bluetooth(bluetooth) => self.system.bluetooth = bluetooth,
            News::Sound(sound) => self.system.sound = sound,
            News::Battery(battery) => self.system.battery = battery,
            News::Brightness(brightness) => self.system.brightness = brightness,
            News::Items(items) => self.items = items,
            News::Missed(missed) => self.missed = missed,
            News::Sharing(shared) => self.shared = shared,
            News::Slow(ticket) => {
                if let Some(Asking::AtRisk(how, waiting)) = self.asking
                    && waiting == ticket
                {
                    self.asking = Some(Asking::Slow(how, ticket));
                }
            }
            News::Answer(ticket, result) => return self.answered(ticket, result),
        }
        Vec::new()
    }

    fn answered(&mut self, ticket: Ticket, result: Result<Reply, Refusal>) -> Vec<Sent> {
        // Nobody waits for it any more, or it was answered twice.
        let Some(order) = self.waiting.remove(&ticket) else {
            return Vec::new();
        };
        let then = self.then.remove(&ticket);
        let wish = self
            .wishes
            .iter()
            .position(|(other, _)| *other == ticket)
            .map(|at| self.wishes.remove(at).1);

        match (&order, result) {
            (Order::AtRisk, result) => {
                let how = match self.asking {
                    Some(Asking::AtRisk(how, waiting) | Asking::Slow(how, waiting))
                        if waiting == ticket =>
                    {
                        how
                    }
                    // The owner has thought better of it.
                    _ => return Vec::new(),
                };
                self.asking = match result {
                    Ok(Reply::AtRisk(folders)) if folders.is_empty() => None,
                    Ok(Reply::AtRisk(folders)) => Some(Asking::Risk(how, folders)),
                    Ok(Reply::Done) | Err(_) => Some(Asking::Unknown(how)),
                };
                if self.asking.is_none() {
                    return self.one(Order::Leave { how, anyway: false });
                }
                Vec::new()
            }
            (Order::Leave { how, .. }, Err(refusal)) => {
                self.asking = Some(if refusal.busy {
                    Asking::Busy(*how, refusal.text)
                } else {
                    Asking::CantLeave(*how, refusal.text)
                });
                Vec::new()
            }
            (order, Ok(_)) => {
                if let Some(wish) = wish {
                    // The news about it may come later, and until then this is the best that is known.
                    wish.apply(&mut self.system, true);
                    if let Some(at) = self.next.iter().position(|next| next.same(&wish)) {
                        let next = self.next.remove(at);
                        if next != wish {
                            return self.wish(next);
                        }
                    }
                }
                if let (Order::KeepVersion, Some(wish)) = (order, then) {
                    // The status that says so may come later.
                    if let Some(status) = &mut self.known.status {
                        status.visiting = None;
                    }
                    return self.wish(wish);
                }
                Vec::new()
            }
            (order, Err(refusal)) => {
                if let Some(wish) = &wish {
                    self.next.retain(|next| !next.same(wish));
                }
                match self.complaint(order) {
                    Some(title) => self.one(Order::Tell {
                        title,
                        text: refusal.text,
                    }),
                    None => Vec::new(),
                }
            }
        }
    }

    /// What to say when an order was refused. `None`: the owner doesn't need to know.
    fn complaint(&self, order: &Order) -> Option<String> {
        let on_or_off = |on: bool| if on { "on" } else { "off" };
        Some(match order {
            Order::Open { app, .. } => format!("{} didn't open", self.apps.name_of(app)),
            Order::Lock => "The screen isn't locked".into(),
            Order::Apply(_) => "Night light didn't change".into(),
            Order::KeepVersion => "This version wasn't kept".into(),
            Order::System(Wish::Wifi(on)) => {
                format!("Wi-Fi couldn't be turned {}", on_or_off(*on))
            }
            Order::System(Wish::Bluetooth(on)) => {
                format!("Bluetooth couldn't be turned {}", on_or_off(*on))
            }
            Order::System(Wish::Join(id)) => {
                let name = self
                    .system
                    .network
                    .iter()
                    .filter_map(|network| network.wifi.as_ref())
                    .flat_map(|wifi| &wifi.networks)
                    .find(|network| network.id == *id)
                    .map_or("the network", |network| network.name.as_str());
                format!("No connection to {name}")
            }
            Order::System(Wish::Device { id, connect }) => {
                let name = self
                    .system
                    .bluetooth
                    .iter()
                    .flat_map(|bluetooth| &bluetooth.devices)
                    .find(|device| device.id == *id)
                    .map_or("the device", |device| device.name.as_str());
                if *connect {
                    format!("No connection to {name}")
                } else {
                    format!("{name} is still connected")
                }
            }
            Order::System(Wish::Volume(_)) => "The volume didn't change".into(),
            Order::System(Wish::Output(_)) => "The sound still comes from the same place".into(),
            Order::System(Wish::Mute(_)) => "The sound didn't change".into(),
            Order::System(Wish::Microphone) => "The microphone didn't change".into(),
            // A key that is held would say it ten times a second. The log has the reason.
            Order::System(Wish::Brightness(_)) => return None,
            Order::AnswerMissed(..) => "The notification couldn't be opened".into(),
            Order::StopSharing(_) => "The app may still see your screen".into(),
            Order::Window(..)
            | Order::Workspace(_)
            | Order::System(Wish::Night(_))
            | Order::AtRisk
            | Order::Leave { .. }
            | Order::LookForNetworks
            | Order::ReadApps
            | Order::Item(..)
            | Order::ForgetMissed(_)
            | Order::SeenMissed
            | Order::Tell { .. } => return None,
        })
    }

    /// Does what the owner asked for.
    pub fn act(&mut self, act: Act) -> Vec<Sent> {
        match act {
            Act::Open(app) => self.one(Order::Open {
                app,
                files: Vec::new(),
            }),
            Act::Settings(page) => self.one(Order::Open {
                app: "settings".into(),
                files: vec![format!("doma:settings/{page}")],
            }),
            Act::Changes => self.one(Order::Open {
                app: "changes".into(),
                files: Vec::new(),
            }),
            Act::Line(id) => {
                let Some(window) = self.windows.get(id) else {
                    return Vec::new();
                };
                let front = self.windows.front() == Some(id) && !window.minimized;
                let what = if front {
                    WindowUse::Hide
                } else {
                    WindowUse::Show
                };
                self.one(Order::Window(id, what))
            }
            Act::Window(id, what) => self.one(Order::Window(id, what)),
            Act::Workspace(number) => self.one(Order::Workspace(number)),
            Act::Wish(wish) => self.wish(wish),
            Act::Lock => self.one(Order::Lock),
            Act::StopSharing(id) => self.one(Order::StopSharing(id)),
            Act::Leave(how) => {
                let sent = self.send(Order::AtRisk);
                self.asking = Some(Asking::AtRisk(how, sent.ticket));
                vec![sent]
            }
            Act::LeaveAnyway(how) => {
                // After the list of folders, a program can still ask to wait. After that question, nothing is asked any more.
                let anyway = matches!(self.asking, Some(Asking::Busy(..)));
                self.asking = None;
                self.one(Order::Leave { how, anyway })
            }
            Act::ShowFiles => {
                self.asking = None;
                self.act(Act::Open("explorer".into()))
            }
            Act::KeepVersion => match self.asking.take() {
                Some(Asking::Visit(wish, _)) => {
                    let sent = self.send(Order::KeepVersion);
                    self.then.insert(sent.ticket, wish);
                    vec![sent]
                }
                other => {
                    self.asking = other;
                    Vec::new()
                }
            },
            Act::Dismiss => {
                self.asking = None;
                Vec::new()
            }
            Act::Item(key, what) => self.one(Order::Item(key, what)),
            Act::ReadMissed(id) => {
                self.reading = (self.reading != Some(id)).then_some(id);
                Vec::new()
            }
            Act::AnswerMissed(id, key) => {
                self.missed.retain(|missed| missed.id != id);
                self.one(Order::AnswerMissed(id, key))
            }
            Act::ForgetMissed(ids) => {
                self.missed.retain(|missed| !ids.contains(&missed.id));
                self.one(Order::ForgetMissed(ids))
            }
        }
    }

    /// The menu with the slider that this key moves, if there is one on this computer.
    pub fn slider_of(&self, key: Key) -> Option<Menu> {
        let system = self.system();
        match key {
            Key::Louder | Key::Quieter | Key::Mute => system.sound.map(|_| Menu::Volume),
            Key::Brighter | Key::Darker => system.brightness.map(|_| Menu::Night),
            Key::Microphone => None,
        }
    }

    /// Does what is on the key.
    fn key(&mut self, key: Key) -> Vec<Sent> {
        let system = self.system();
        let wish = match (key, system.sound) {
            (Key::Louder | Key::Quieter, Some(sound)) => {
                Wish::Volume(sound.beside(key == Key::Louder))
            }
            (Key::Mute, Some(sound)) => Wish::Mute(!sound.muted),
            // There is nothing that makes a sound.
            (Key::Louder | Key::Quieter | Key::Mute, None) => return Vec::new(),
            (Key::Microphone, _) => Wish::Microphone,
            (Key::Brighter | Key::Darker, _) => {
                let now = system.brightness;
                let next = now.and_then(|now| next_brightness(now, key == Key::Brighter));
                match next {
                    Some(next) => Wish::Brightness(next),
                    // It is at the end, or can't be changed from here.
                    None => return Vec::new(),
                }
            }
        };
        self.wish(wish)
    }

    fn wish(&mut self, wish: Wish) -> Vec<Sent> {
        if let Wish::Night(night) = wish {
            if self.system().night == Some(night) {
                return Vec::new();
            }
            if let Some(version) = self.known.status.as_ref().and_then(|s| s.visiting.as_ref()) {
                self.asking = Some(Asking::Visit(wish, plain(&version.message, 100)));
                return Vec::new();
            }
        }
        if wish.is_slid() && self.wishes.iter().any(|(_, other)| other.same(&wish)) {
            self.next.retain(|next| !next.same(&wish));
            self.next.push(wish);
            return Vec::new();
        }
        let order = match &wish {
            Wish::Night(night) => Order::Apply(night_changes(*night)),
            other => Order::System(other.clone()),
        };
        let sent = self.send(order);
        self.wishes.retain(|(_, other)| !other.same(&wish));
        self.wishes.push((sent.ticket, wish));
        vec![sent]
    }

    /// A menu has opened. Some of them get news for it.
    pub fn opened(&mut self, menu: &Menu) -> Vec<Sent> {
        match menu {
            Menu::Doma => self.one(Order::ReadApps),
            Menu::Wifi
                if self
                    .system()
                    .network
                    .and_then(|n| n.wifi)
                    .is_some_and(|w| w.on) =>
            {
                self.one(Order::LookForNetworks)
            }
            Menu::Item(key) => self.one(Order::Item(key.clone(), ItemUse::MenuOpens)),
            _ => Vec::new(),
        }
    }

    /// A menu has closed.
    pub fn closed(&mut self, menu: &Menu) -> Vec<Sent> {
        if *menu == Menu::Missed {
            self.reading = None;
        }
        // Only now, because the new ones stay marked for as long as the list is open.
        if *menu == Menu::Missed && self.missed.iter().any(|missed| missed.new) {
            for missed in &mut self.missed {
                missed.new = false;
            }
            return self.one(Order::SeenMissed);
        }
        Vec::new()
    }

    /// The owner has chosen a line in a menu.
    pub fn choose(&mut self, menu: &Menu, id: &str) -> Vec<Sent> {
        let entries = self.menu(menu);
        match Entry::find(&entries, id) {
            // It may have been switched off while the menu was open.
            Some(entry) if entry.enabled => match entry.act.clone() {
                Some(act) => self.act(act),
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The menu that belongs to a control: with the main mouse button, or with the other one.
    pub fn menu_of(&self, control: &str) -> Option<Menu> {
        Some(match control {
            "taskbar.start" => Menu::Doma,
            "tray.wifi" => Menu::Wifi,
            "tray.bluetooth" => Menu::Bluetooth,
            "tray.volume" => Menu::Volume,
            "tray.night-light" => Menu::Night,
            "tray.battery" => Menu::Battery,
            "tray.sharing" => Menu::Sharing,
            "taskbar.clock" => Menu::Clock,
            "taskbar.missed" => Menu::Missed,
            _ => {
                if let Some(number) = control.strip_prefix("taskbar.window.") {
                    let number: usize = number.parse().ok()?;
                    let id = self.rows().into_iter().find_map(|row| match row {
                        Row::Window(row) if row.number == number => Some(row.id),
                        _ => None,
                    })?;
                    Menu::Window(id)
                } else {
                    let items = self.items();
                    let (_, item) = items.iter().find(|(id, _)| id == control)?;
                    Menu::Item(item.key.clone())
                }
            }
        })
    }

    /// What to ask the owner in a window of its own. Closing that window is [`Act::Dismiss`].
    pub fn question(&self) -> Option<Question> {
        let button = |id, text: &str, act| Button {
            id,
            text: text.into(),
            act,
            default: false,
        };
        let cancel = || Button {
            default: true,
            ..button("alert.cancel", "Cancel", Act::Dismiss)
        };
        let show = || button("alert.show-in-files", "Show in Explorer", Act::ShowFiles);
        let go = |how: How| {
            let id = match how {
                How::Restart => "alert.restart",
                How::ShutDown => "alert.shut-down",
            };
            button(id, how.words(), Act::LeaveAnyway(how))
        };
        let question = |how: How, text: &str, more: Vec<String>, buttons| Question {
            icon: "warn",
            title: how.words().into(),
            text: text.into(),
            more,
            buttons,
        };
        Some(match self.asking.as_ref()? {
            Asking::AtRisk(..) => return None,
            Asking::Slow(how, _) => question(
                *how,
                "Looking for new files that would be gone…",
                vec!["Temporary folders are empty after the next start.".into()],
                vec![go(*how), cancel()],
            ),
            Asking::Risk(how, folders) => question(
                *how,
                "These have new files and will be gone:",
                vec![
                    folder_names(folders),
                    if folders.iter().all(|folder| is_hidden(folder)) {
                        "To keep one, choose Hidden files in Explorer, right-click it and choose Keep after reboot."
                    } else {
                        "To keep one, right-click it in Explorer and choose Keep after reboot."
                    }
                    .into(),
                ],
                vec![show(), go(*how), cancel()],
            ),
            Asking::Unknown(how) => question(
                *how,
                "Doma can't say which folders have new files.",
                vec![
                    "Temporary folders are empty after the next start. Explorer shows which ones they are."
                        .into(),
                ],
                vec![show(), go(*how), cancel()],
            ),
            Asking::Busy(how, text) => question(
                *how,
                text,
                vec!["Work that it hasn't saved can get lost.".into()],
                vec![
                    Button {
                        text: format!("{} anyway", how.words()),
                        ..go(*how)
                    },
                    cancel(),
                ],
            ),
            Asking::CantLeave(how, text) => question(
                *how,
                text,
                vec![],
                vec![Button {
                    default: true,
                    ..button("alert.ok", "OK", Act::Dismiss)
                }],
            ),
            Asking::Visit(_, version) => Question {
                icon: "history",
                title: "Keep this version?".into(),
                text: format!("You are looking at an earlier version, “{version}”."),
                more: vec![
                    "To change something here, keep this version first. It becomes the current one, and the newer versions stay in History."
                        .into(),
                ],
                buttons: vec![
                    button("alert.cancel", "Cancel", Act::Dismiss),
                    Button {
                        default: true,
                        ..button("alert.keep-this-version", "Keep this version", Act::KeepVersion)
                    },
                ],
            },
        })
    }
}

fn night_changes(night: Night) -> Vec<Change> {
    let set = |key: &str, value| Change::Set {
        key: format!("night-light.{key}"),
        value,
        computers: doma_profile::Computers::All,
    };
    match night.warmth() {
        None => vec![set("on", json!(false))],
        Some(warmth) => vec![set("on", json!(true)), set("warmth", json!(warmth))],
    }
}

/// How the profile service names files that aren't in any folder.
const LOOSE: &str = "~/";

/// Explorer doesn't show it until it is asked to.
fn is_hidden(folder: &str) -> bool {
    folder.split('/').any(|part| part.starts_with('.'))
}

/// `Renders, Scratch`. The names of the folders alone, unless two have the same. Programs make the hidden ones, so they come
/// last and only as a number, unless there is nothing else.
fn folder_names(folders: &[String]) -> String {
    const MOST: usize = 8;
    let loose = folders.iter().any(|folder| folder == LOOSE);
    let (hidden, own): (Vec<&String>, Vec<&String>) = folders
        .iter()
        .filter(|folder| *folder != LOOSE)
        .partition(|folder| is_hidden(folder));
    let (named, hidden) = if own.is_empty() && !loose {
        (hidden, 0)
    } else {
        (own, hidden.len())
    };
    let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let mut names: Vec<String> = named
        .iter()
        .take(MOST)
        .map(|folder| {
            let name = last(folder);
            let twice = named.iter().filter(|other| last(other) == name).count() > 1;
            plain(if twice { folder } else { &name }, 60)
        })
        .collect();
    if loose {
        names.push("files right in Home".into());
    }
    let folders = |count: usize, kind: &str| match count {
        1 => format!("1 {kind} folder"),
        count => format!("{count} {kind} folders"),
    };
    let mut rest = Vec::new();
    if named.len() > MOST {
        rest.push(folders(named.len() - MOST, "more"));
    }
    if hidden > 0 {
        rest.push(folders(hidden, "hidden"));
    }
    let names = names.join(", ");
    match rest.is_empty() {
        true => names,
        false => format!("{names}, and {}", rest.join(" and ")),
    }
}

/// Text from another program on one line, without anything that isn't text, and not endlessly long.
pub fn plain(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        // These change the direction of the text around them.
        let word: String = word
            .chars()
            .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            .collect();
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count == most {
                out.push('…');
                return out;
            }
            out.push(c);
            count += 1;
        }
    }
    out
}

/// `a, b and c`.
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn uncapital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default()
}
