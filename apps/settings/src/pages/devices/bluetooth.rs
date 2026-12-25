//! The page Bluetooth: paired devices, and pairing a new one.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::request::{Tickets, plain, settle};
use super::{Body, Button, Failure, Known, Radio, Switch, Ticket};

pub const ON: &str = "settings.bluetooth.on";
pub const DEVICES: &str = "settings.bluetooth.devices";
/// **Connect** as well: it is one button, as in the mock.
pub const DISCONNECT: &str = "settings.bluetooth.disconnect";
pub const FORGET: &str = "settings.bluetooth.forget";
/// **Stop looking** as well.
pub const ADD: &str = "settings.bluetooth.add";
pub const NEAR: &str = "settings.bluetooth.near";
pub const PAIR: &str = "settings.bluetooth.pair";
pub const CODE: &str = "settings.bluetooth.code";
pub const YES: &str = "settings.bluetooth.yes";
pub const NO: &str = "settings.bluetooth.no";
pub const AGAIN: &str = "settings.bluetooth.try-again";
pub const TROUBLE: &str = "settings.bluetooth.trouble";

/// What the system says about Bluetooth.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub radio: Radio,
    /// Paired ones, and those that were found while looking.
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    /// Tells devices apart that have the same name.
    pub address: String,
    /// Empty if it hasn't said one.
    pub name: String,
    pub sort: Sort,
    pub paired: bool,
    pub connected: bool,
    /// Percent.
    pub battery: Option<u8>,
}

/// What a device is, for its icon.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    Speaker,
    Headphones,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Computer,
    #[default]
    Other,
}

/// Something for the system to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Switch {
        ticket: Ticket,
        on: bool,
    },
    Connect {
        ticket: Ticket,
        address: String,
    },
    Disconnect {
        ticket: Ticket,
        address: String,
    },
    Forget {
        ticket: Ticket,
        address: String,
    },
    /// Look for devices until [`Ask::Rest`].
    Look(Ticket),
    /// Stop looking. Nobody waits for an answer.
    Rest,
    /// Pair, trust and connect.
    Pair {
        ticket: Ticket,
        address: String,
    },
    /// Answers a [`Question`].
    Answer(Answer),
    /// Give up pairing. Nobody waits for an answer.
    GiveUp {
        address: String,
    },
    /// Call [`Bluetooth::enough`] with this ticket after [`LOOK_FOR`].
    Enough(Ticket),
}

/// What the device wants to know while it pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Does it show the same code?
    Same(String),
    /// The person types this code on the device.
    TypeThere(String),
    /// The person types the device's code here.
    TypeHere,
    /// The device can't show anything. May it connect?
    Allow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    Code(String),
}

/// Looking for devices costs power and gets in the way of the ones that are connected, so it ends by itself.
pub const LOOK_FOR: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub sort: Sort,
    pub status: String,
    pub battery: Option<String>,
    pub selected: bool,
}

/// The box **Near you**, while Doma looks for devices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Near {
    pub text: String,
    pub found: Vec<Row>,
    /// There is a field for the device's code.
    pub code: bool,
    pub trouble: Option<String>,
    pub buttons: Vec<Button>,
}

/// What stays when Settings closes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub selected: Option<String>,
    /// When each device was last connected, as far as Settings has seen it: address and date. Bluetooth itself doesn't
    /// remember.
    pub last_seen: BTreeMap<String, jiff::civil::Date>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Connect,
    Disconnect,
    Forget,
}

/// The part of the page that finds and pairs devices.
#[derive(Debug, Default)]
struct Search {
    ticket: Option<Ticket>,
    order: Vec<String>,
    picked: Option<String>,
    pairing: Option<Pairing>,
    trouble: Option<String>,
}

#[derive(Debug)]
struct Pairing {
    ticket: Ticket,
    address: String,
    question: Option<Question>,
    code: String,
}

#[derive(Debug)]
pub struct Bluetooth {
    known: Known<Seen>,
    order: Vec<String>,
    picked: Option<String>,
    switch: Option<(Ticket, bool)>,
    doing: Option<(Ticket, String, Doing)>,
    trouble: Option<String>,
    search: Option<Search>,
    last_seen: BTreeMap<String, jiff::civil::Date>,
    today: jiff::civil::Date,
    tickets: Tickets,
}

impl Bluetooth {
    pub fn new(saved: Saved, today: jiff::civil::Date) -> Self {
        Bluetooth {
            known: Known::NotYet,
            order: Vec::new(),
            picked: saved.selected,
            switch: None,
            doing: None,
            trouble: None,
            search: None,
            last_seen: saved.last_seen,
            today,
            tickets: Tickets::default(),
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            selected: self.picked.clone(),
            last_seen: self.last_seen.clone(),
        }
    }

    // What the person does.

    /// The page is on screen.
    pub fn open(&mut self, today: jiff::civil::Date) {
        self.today = today;
    }

    /// The page isn't on screen any more, so nobody holds a pairing button.
    pub fn leave(&mut self) -> Vec<Ask> {
        self.trouble = None;
        self.stop_looking()
    }

    /// **Try again** after the service was gone.
    pub fn again(&mut self) {
        self.known = Known::NotYet;
    }

    pub fn switch(&mut self, on: bool) -> Vec<Ask> {
        if !self.switched().enabled || self.switched().on == on {
            return Vec::new();
        }
        let ticket = self.tickets.next();
        self.switch = Some((ticket, on));
        self.trouble = None;
        let mut asks = Vec::new();
        if !on {
            self.doing = None;
            asks = self.stop_looking();
        }
        asks.push(Ask::Switch { ticket, on });
        asks
    }

    /// Picks a paired device.
    pub fn select(&mut self, row: usize) {
        if let Some(address) = self.order.get(row) {
            self.picked = Some(address.clone());
            self.trouble = None;
        }
    }

    /// The button **Connect** or **Disconnect**, or a double click.
    pub fn toggle(&mut self) -> Vec<Ask> {
        let Some(device) = self.selected().filter(|_| self.can_act()).cloned() else {
            return Vec::new();
        };
        self.trouble = None;
        let doing = if device.connected {
            Doing::Disconnect
        } else {
            Doing::Connect
        };
        let ticket = self.tickets.next();
        let address = device.address;
        self.doing = Some((ticket, address.clone(), doing));
        vec![match doing {
            Doing::Disconnect => Ask::Disconnect { ticket, address },
            _ => Ask::Connect { ticket, address },
        }]
    }

    pub fn forget(&mut self) -> Vec<Ask> {
        let Some(device) = self.selected().filter(|_| self.can_act()).cloned() else {
            return Vec::new();
        };
        self.trouble = None;
        let ticket = self.tickets.next();
        let address = device.address;
        self.doing = Some((ticket, address.clone(), Doing::Forget));
        vec![Ask::Forget { ticket, address }]
    }

    /// **Add a device…** and **Stop looking**.
    pub fn add(&mut self) -> Vec<Ask> {
        if self.search.is_some() {
            return self.stop_looking();
        }
        if !self.is_on() {
            return Vec::new();
        }
        let ticket = self.tickets.next();
        self.search = Some(Search {
            ticket: Some(ticket),
            ..Search::default()
        });
        self.sort_near();
        vec![Ask::Look(ticket), Ask::Enough(ticket)]
    }

    /// Picks a device that was found.
    pub fn select_near(&mut self, row: usize) {
        let Some(search) = self.search.as_mut().filter(|s| s.pairing.is_none()) else {
            return;
        };
        if let Some(address) = search.order.get(row) {
            search.picked = Some(address.clone());
            search.trouble = None;
        }
    }

    /// Pairs with the device that is selected under **Near you**.
    pub fn pair(&mut self) -> Vec<Ask> {
        let Some(address) = self.selected_near().map(|device| device.address.clone()) else {
            return Vec::new();
        };
        let Some(search) = self.search.as_mut().filter(|s| s.pairing.is_none()) else {
            return Vec::new();
        };
        let ticket = self.tickets.next();
        search.trouble = None;
        search.pairing = Some(Pairing {
            ticket,
            address: address.clone(),
            question: None,
            code: String::new(),
        });
        vec![Ask::Pair { ticket, address }]
    }

    pub fn type_code(&mut self, code: &str) {
        if let Some(pairing) = self.search.as_mut().and_then(|s| s.pairing.as_mut()) {
            // The longest one that a device can ask for.
            pairing.code = code.trim().chars().take(16).collect();
        }
    }

    pub fn code(&self) -> &str {
        let search = self.search.as_ref();
        search
            .and_then(|search| search.pairing.as_ref())
            .map_or("", |pairing| &pairing.code)
    }

    /// **Yes**, or **Pair** below the field for a code.
    pub fn yes(&mut self) -> Vec<Ask> {
        let Some(pairing) = self.search.as_mut().and_then(|s| s.pairing.as_mut()) else {
            return Vec::new();
        };
        let answer = match &pairing.question {
            Some(Question::Same(_) | Question::Allow) => Answer::Yes,
            Some(Question::TypeHere) if !pairing.code.is_empty() => {
                Answer::Code(std::mem::take(&mut pairing.code))
            }
            _ => return Vec::new(),
        };
        pairing.question = None;
        vec![Ask::Answer(answer)]
    }

    /// **No** or **Cancel**.
    pub fn no(&mut self) -> Vec<Ask> {
        let Some(search) = &mut self.search else {
            return Vec::new();
        };
        let Some(pairing) = search.pairing.take() else {
            return Vec::new();
        };
        let address = pairing.address;
        match pairing.question {
            Some(Question::TypeThere(_)) | None => vec![Ask::GiveUp { address }],
            Some(_) => vec![Ask::Answer(Answer::No), Ask::GiveUp { address }],
        }
    }

    // What the system says.

    pub fn seen(&mut self, seen: Seen) -> Vec<Ask> {
        for device in seen.devices.iter().filter(|d| d.paired) {
            let was = self.device(&device.address).is_some_and(|d| d.connected);
            if device.connected || was {
                self.last_seen.insert(device.address.clone(), self.today);
            }
        }
        // One that isn't paired any more was forgotten, maybe by another program.
        let devices = &seen.devices;
        self.last_seen
            .retain(|address, _| devices.iter().any(|d| d.paired && d.address == *address));

        let mut best: Vec<&Device> = devices.iter().filter(|d| d.paired).collect();
        best.sort_by(|a, b| {
            let rank = |d: &Device| (!d.connected, d.name.to_lowercase(), d.address.clone());
            rank(a).cmp(&rank(b))
        });
        let addresses: Vec<String> = best.iter().map(|d| d.address.clone()).collect();
        settle(&mut self.order, &addresses);

        let off = seen.radio != Radio::On;
        self.known = Known::Seen(seen);
        if off && self.search.is_some() && self.switch.is_none() {
            // Without a radio there is nothing to stop.
            self.search = None;
        }
        self.sort_near();

        // Paired before the answer came.
        let paired = self.search.as_ref().and_then(|s| s.pairing.as_ref());
        if let Some(address) = paired.map(|pairing| pairing.address.clone())
            && self
                .device(&address)
                .is_some_and(|d| d.paired && d.connected)
        {
            return self.paired(address);
        }
        Vec::new()
    }

    pub fn gone(&mut self, why: String) {
        self.known = Known::Gone(why);
        self.switch = None;
        self.doing = None;
        self.trouble = None;
        self.search = None;
    }

    /// The device that is being paired wants to know something.
    pub fn question(&mut self, address: &str, question: Question) -> Vec<Ask> {
        let pairing = self.search.as_mut().and_then(|s| s.pairing.as_mut());
        match pairing.filter(|pairing| pairing.address == address) {
            Some(pairing) => {
                pairing.question = Some(question);
                pairing.code.clear();
                Vec::new()
            }
            // Nobody here started this, so nobody is there to answer.
            None if matches!(question, Question::TypeThere(_)) => Vec::new(),
            None => vec![Ask::Answer(Answer::No)],
        }
    }

    /// [`LOOK_FOR`] is over.
    pub fn enough(&mut self, ticket: Ticket) -> Vec<Ask> {
        let Some(search) = self.search.as_mut().filter(|s| s.ticket == Some(ticket)) else {
            return Vec::new();
        };
        if search.pairing.is_some() {
            return vec![Ask::Enough(ticket)];
        }
        self.stop_looking()
    }

    pub fn done(&mut self, ticket: Ticket, result: Result<(), Failure>) -> Vec<Ask> {
        if self.switch.is_some_and(|(waiting, _)| waiting == ticket) {
            let on = self.switch.take().is_some_and(|(_, on)| on);
            match result {
                Ok(()) => {
                    if let Some(seen) = self.known.seen_mut() {
                        seen.radio = if on { Radio::On } else { Radio::Off };
                    }
                }
                Err(failure) => self.trouble = Some(failure.to_string()),
            }
            return Vec::new();
        }
        if let Some(search) = &mut self.search {
            if search.ticket == Some(ticket) {
                if let Err(failure) = result {
                    self.search = None;
                    self.trouble = Some(failure.to_string());
                }
                return Vec::new();
            }
            if let Some(pairing) = search.pairing.take_if(|p| p.ticket == ticket) {
                return match result {
                    Ok(()) => self.paired(pairing.address),
                    Err(failure) => {
                        search.trouble = Some(failure.to_string());
                        Vec::new()
                    }
                };
            }
        }
        let Some((_, address, doing)) = self.doing.take_if(|(waiting, ..)| *waiting == ticket)
        else {
            return Vec::new();
        };
        match result {
            Err(failure) => {
                // It says which device, because another row may be selected by now.
                self.trouble = Some(failure.to_string());
            }
            Ok(()) => {
                if let Some(seen) = self.known.seen_mut() {
                    match doing {
                        Doing::Forget => seen.devices.retain(|d| d.address != address),
                        _ => {
                            for device in seen.devices.iter_mut().filter(|d| d.address == address) {
                                device.connected = doing == Doing::Connect;
                            }
                        }
                    }
                }
                if doing == Doing::Forget {
                    self.order.retain(|other| *other != address);
                    self.last_seen.remove(&address);
                } else {
                    self.last_seen.insert(address, self.today);
                }
            }
        }
        Vec::new()
    }

    // What the page shows.

    pub fn switched(&self) -> Switch {
        let radio = self.known.seen().map(|seen| seen.radio);
        Switch {
            on: self
                .switch
                .map_or(radio == Some(Radio::On), |(_, wanted)| wanted),
            enabled: matches!(radio, Some(Radio::On | Radio::Off)),
        }
    }

    pub fn is_dimmed(&self) -> bool {
        !self.is_on()
    }

    pub fn body(&self) -> Body<Row> {
        let seen = match &self.known {
            Known::NotYet => return Body::words("Looking for your devices…"),
            Known::Gone(why) => return Body::failed(why.clone()),
            Known::Seen(seen) => seen,
        };
        match seen.radio {
            Radio::Missing => return Body::words("This computer has no Bluetooth."),
            Radio::Blocked => {
                return Body::words(
                    "Bluetooth is switched off by a key or a switch on this computer.",
                );
            }
            Radio::Off if self.order.is_empty() => return Body::words("Bluetooth is off."),
            Radio::On if self.order.is_empty() => {
                return Body::words("No devices yet. Choose Add a device… to pair one.");
            }
            _ => {}
        }
        let on = self.is_on();
        let selected = self.selected().map(|device| device.address.as_str());
        let rows = self.order.iter().enumerate().filter_map(|(nth, address)| {
            let device = self.device(address)?;
            let connected = on && device.connected;
            Some(Row {
                id: format!("settings.bluetooth.device.{nth}"),
                name: shown_name(device),
                sort: device.sort,
                status: self.status(device),
                battery: device
                    .battery
                    .filter(|_| connected)
                    .map(|percent| format!("{}%", percent.min(100))),
                selected: selected == Some(address),
            })
        });
        Body::Rows(rows.collect())
    }

    pub fn row_of(&self, name: &str) -> Option<usize> {
        self.order.iter().enumerate().position(|(nth, address)| {
            name == format!("settings.bluetooth.device.{nth}")
                || self
                    .device(address)
                    .is_some_and(|device| device.name == name)
        })
    }

    pub fn buttons(&self) -> Vec<Button> {
        if !self.switched().enabled {
            return Vec::new();
        }
        let selected = self.selected();
        let act = selected.is_some() && self.can_act();
        let connected = selected.is_some_and(|device| device.connected) && self.is_on();
        let first = if connected { "Disconnect" } else { "Connect" };
        let add = if self.search.is_some() {
            "Stop looking"
        } else {
            "Add a device…"
        };
        vec![
            Button::new(DISCONNECT, first).when(act),
            Button::new(FORGET, "Forget").when(act),
            Button::new(ADD, add).when(self.is_on()),
        ]
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn near(&self) -> Option<Near> {
        let search = self.search.as_ref()?;
        let mut near = Near {
            trouble: search.trouble.clone(),
            ..Near::default()
        };
        if let Some(pairing) = &search.pairing {
            let name = match self.device(&pairing.address) {
                Some(device) => shown_name(device),
                None => "the device".into(),
            };
            let (no, yes) = (Button::new(NO, "No"), Button::new(YES, "Yes").default());
            let cancel = Button::new(NO, "Cancel");
            (near.text, near.buttons) = match &pairing.question {
                None => (format!("Pairing with {name}…"), vec![cancel]),
                Some(Question::Same(code)) => (
                    format!("Does {name} show the code {}?", spaced(code)),
                    vec![no, yes],
                ),
                Some(Question::Allow) => (format!("Pair with {name}?"), vec![no, yes]),
                Some(Question::TypeThere(code)) => (
                    format!("Type {} on {name}, then press Return there.", plain(code)),
                    vec![cancel],
                ),
                Some(Question::TypeHere) => {
                    near.code = true;
                    let pair = Button::new(YES, "Pair").default();
                    (
                        format!("Type the code of {name}. Its manual has it, often 0000."),
                        vec![cancel, pair.when(!pairing.code.is_empty())],
                    )
                }
            };
            return Some(near);
        }
        near.text = "Looking for devices. Hold the pairing button on yours.".into();
        let selected = self.selected_near().map(|device| device.address.as_str());
        let found = search
            .order
            .iter()
            .enumerate()
            .filter_map(|(nth, address)| {
                let device = self.device(address)?;
                Some(Row {
                    id: format!("settings.bluetooth.near.{nth}"),
                    name: shown_name(device),
                    sort: device.sort,
                    status: String::new(),
                    battery: None,
                    selected: selected == Some(address),
                })
            });
        near.found = found.collect();
        if !near.found.is_empty() {
            near.buttons = vec![Button::new(PAIR, "Pair").default()];
        }
        Some(near)
    }

    // The rest is for the functions above.

    fn is_on(&self) -> bool {
        self.switched().on
    }

    fn can_act(&self) -> bool {
        self.is_on() && self.doing.is_none()
    }

    fn device(&self, address: &str) -> Option<&Device> {
        let seen = self.known.seen()?;
        seen.devices.iter().find(|device| device.address == address)
    }

    fn selected(&self) -> Option<&Device> {
        let picked = self.picked.as_ref();
        picked
            .filter(|picked| self.order.contains(picked))
            .or_else(|| self.order.first())
            .and_then(|address| self.device(address))
    }

    fn selected_near(&self) -> Option<&Device> {
        let search = self.search.as_ref()?;
        let picked = search.picked.as_ref();
        picked
            .filter(|picked| search.order.contains(picked))
            .or_else(|| search.order.first())
            .and_then(|address| self.device(address))
    }

    fn status(&self, device: &Device) -> String {
        let doing = self.doing.as_ref();
        match doing.and_then(|(_, address, doing)| (*address == device.address).then_some(doing)) {
            Some(Doing::Connect) => return "Connecting…".into(),
            Some(Doing::Disconnect) => return "Disconnecting…".into(),
            _ => {}
        }
        if device.connected && self.is_on() {
            return "Connected".into();
        }
        match self.last_seen.get(&device.address) {
            Some(day) => format!("Last seen {}", said(*day, self.today)),
            None => "Not connected".into(),
        }
    }

    /// Whom to show under **Near you**. A device that hasn't said its name yet can't be told from the neighbours' ones.
    fn sort_near(&mut self) {
        let Some(seen) = self.known.seen() else {
            return;
        };
        let mut found: Vec<(String, String)> = seen
            .devices
            .iter()
            .filter(|d| !d.paired && !d.name.trim().is_empty())
            .map(|d| (d.name.to_lowercase(), d.address.clone()))
            .collect();
        found.sort();
        let found: Vec<String> = found.into_iter().map(|(_, address)| address).collect();
        if let Some(search) = &mut self.search {
            // New ones go to the end, where they push nothing away.
            search.order.retain(|address| found.contains(address));
            for address in found {
                if !search.order.contains(&address) {
                    search.order.push(address);
                }
            }
        }
    }

    fn stop_looking(&mut self) -> Vec<Ask> {
        let mut asks = self.no();
        if self.search.take().is_some() {
            asks.push(Ask::Rest);
        }
        asks
    }

    /// It worked: the new device is in the list and selected, and nobody has to look any longer.
    fn paired(&mut self, address: String) -> Vec<Ask> {
        self.search = None;
        self.last_seen.insert(address.clone(), self.today);
        if let Some(seen) = self.known.seen_mut() {
            for device in seen.devices.iter_mut().filter(|d| d.address == address) {
                device.paired = true;
            }
        }
        if !self.order.contains(&address) {
            self.order.push(address.clone());
        }
        self.picked = Some(address);
        vec![Ask::Rest]
    }
}

fn shown_name(device: &Device) -> String {
    match device.name.trim() {
        "" => plain(&device.address),
        name => plain(name),
    }
}

/// `493021` is easier to compare as `493 021`.
fn spaced(code: &str) -> String {
    let code = plain(code);
    match code.char_indices().nth(3) {
        Some((at, _)) if code.chars().count() == 6 => format!("{} {}", &code[..at], &code[at..]),
        _ => code,
    }
}

/// A day as people say it: today, yesterday, Monday, 12 December.
fn said(day: jiff::civil::Date, today: jiff::civil::Date) -> String {
    let days = today.since(day).map_or(0, |span| span.get_days());
    match days {
        i32::MIN..=0 => "today".into(),
        1 => "yesterday".into(),
        2..=6 => day.strftime("%A").to_string(),
        _ if day.year() == today.year() => day.strftime("%-d %B").to_string(),
        _ => day.strftime("%-d %B %Y").to_string(),
    }
}
