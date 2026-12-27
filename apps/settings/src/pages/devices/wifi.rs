//! The page Wi-Fi: what it knows, what it shows and what it asks for.

use std::collections::BTreeMap;

use doma_profile::{Change, Computers};
use serde::{Deserialize, Serialize};

use super::request::{Tickets, plain, settle};
use super::{Body, Button, Failure, Known, Password, Radio, Switch, Ticket};

pub const ON: &str = "settings.wifi.on";
pub const NETWORKS: &str = "settings.wifi.networks";
pub const PASSWORD: &str = "settings.wifi.password";
/// For a network where everybody has an account.
pub const USER: &str = "settings.wifi.user";
/// Opens the box for a network that doesn't tell its name, and closes it.
pub const HIDDEN: &str = "settings.wifi.hidden";
pub const NAME: &str = "settings.wifi.name";
pub const INCLUDE: &str = "settings.wifi.password-in-repo";
pub const CONNECT: &str = "settings.wifi.connect";
/// Also ends an attempt to connect.
pub const DISCONNECT: &str = "settings.wifi.disconnect";
pub const FORGET: &str = "settings.wifi.forget";
pub const AGAIN: &str = "settings.wifi.try-again";
/// Leads to the page Computers, where a recovery key is made.
pub const RECOVERY_KEY: &str = "settings.wifi.recovery-key";
pub const TROUBLE: &str = "settings.wifi.trouble";

/// What the system says about Wi-Fi.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub radio: Radio,
    /// Those in range, and the saved ones that aren't, in the order of the list.
    pub networks: Vec<Network>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    /// Tells it apart from others, also from one that borrows its name.
    pub id: String,
    /// What it calls itself. Anybody can choose any name.
    pub name: String,
    /// Its name in the profile. `None` if it can't be written there, because it isn't text.
    pub listed_as: Option<String>,
    /// 0 to 3.
    pub waves: u8,
    pub lock: Lock,
    /// The system remembers how to connect.
    pub saved: bool,
    pub in_range: bool,
    pub link: Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    Open,
    Password,
    /// Wants a user name as well, as companies and universities do.
    Account,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Link {
    #[default]
    None,
    Connecting,
    Connected {
        address: Option<String>,
        /// Mbit/s.
        speed: Option<u32>,
    },
}

/// Something for the system to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Look around for networks once.
    Look(Ticket),
    Switch {
        ticket: Ticket,
        on: bool,
    },
    /// Without a password, with the one that is saved.
    Connect {
        ticket: Ticket,
        network: String,
        /// Together with a password, for a network with accounts.
        user: Option<String>,
        password: Option<Password>,
    },
    /// One that doesn't tell its name.
    ConnectHidden {
        ticket: Ticket,
        name: String,
        password: Option<Password>,
    },
    Disconnect {
        ticket: Ticket,
        network: String,
    },
    Forget {
        ticket: Ticket,
        network: String,
    },
    /// Hand the saved password to the profile service, which encrypts it and puts it into the repository as `secret`.
    Encrypt {
        ticket: Ticket,
        network: String,
        secret: String,
    },
    /// Change the profile. The profile says itself how that went.
    Change(Vec<Change>),
    /// Go to the place where a recovery key is made.
    MakeRecoveryKey,
}

/// A network in the profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    /// The name of its password in the repository, if that is included.
    pub password: Option<String>,
    /// The computers it is for.
    pub computers: Computers,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The control ID.
    pub id: String,
    pub name: String,
    /// 0 to 3. `None` if it isn't in range, or while Wi-Fi is off.
    pub waves: Option<u8>,
    pub status: &'static str,
    pub selected: bool,
}

/// The box below the list, for the selected network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub title: String,
    /// A label and what it says.
    pub facts: Vec<(&'static str, String)>,
    pub text: Option<&'static str>,
    /// What is in the field for the name, if there is one.
    pub name: Option<String>,
    /// What is in the field for the user name, if there is one.
    pub user: Option<String>,
    pub password: bool,
    pub include: Option<Switch>,
    pub trouble: Option<String>,
    /// What went wrong can be mended elsewhere.
    pub mend: Option<Button>,
    pub buttons: Vec<Button>,
}

/// What stays when Settings closes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub selected: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Connect,
    Disconnect,
    Forget,
}

#[derive(Debug)]
pub struct Wifi {
    known: Known<Seen>,
    order: Vec<String>,
    /// What the person picked. Until then, the connected network is selected.
    picked: Option<String>,
    /// The name of a network that doesn't tell it, as far as it is typed.
    hidden: Option<String>,
    user: String,
    password: Password,
    /// The saved password of this network doesn't work any more.
    retype: Option<String>,
    switch: Option<(Ticket, bool)>,
    doing: Option<(Ticket, String, Doing)>,
    /// A password was typed for the attempt that is going on.
    typed: bool,
    /// What went wrong, and with which network if it was one.
    trouble: Option<(Option<String>, String)>,
    listed: Vec<Listed>,
    /// The last password couldn't be encrypted, because there is no recovery key.
    no_recovery_key: bool,
    /// The password of this network is on its way into the repository.
    encrypting: Option<(Ticket, String, String)>,
    tickets: Tickets,
}

/// A user name and a password have to be typed first.
fn needs_account(network: &Network) -> bool {
    network.lock == Lock::Account && !network.saved
}

impl Wifi {
    pub fn new(saved: Saved) -> Self {
        Wifi {
            known: Known::NotYet,
            order: Vec::new(),
            picked: saved.selected,
            hidden: None,
            user: String::new(),
            password: Password::default(),
            retype: None,
            switch: None,
            doing: None,
            typed: false,
            trouble: None,
            listed: Vec::new(),
            no_recovery_key: false,
            encrypting: None,
            tickets: Tickets::default(),
        }
    }

    /// The password isn't in here, and never will be.
    pub fn save(&self) -> Saved {
        Saved {
            selected: self.picked.clone(),
        }
    }

    // What the person does.

    /// The page is on screen.
    pub fn open(&mut self) -> Vec<Ask> {
        vec![Ask::Look(self.tickets.next())]
    }

    /// The page isn't on screen any more. A password that was only half typed is gone.
    pub fn leave(&mut self) {
        self.password = Password::default();
        self.user.clear();
        if self.doing.is_none() {
            self.trouble = None;
        }
    }

    /// **Try again** after the service was gone.
    pub fn again(&mut self) -> Vec<Ask> {
        self.known = Known::NotYet;
        self.open()
    }

    pub fn switch(&mut self, on: bool) -> Vec<Ask> {
        if !self.switched().enabled || self.switched().on == on {
            return Vec::new();
        }
        let ticket = self.tickets.next();
        self.switch = Some((ticket, on));
        self.trouble = None;
        if !on {
            self.doing = None;
        }
        vec![Ask::Switch { ticket, on }]
    }

    /// Picks a row of the list.
    pub fn select(&mut self, row: usize) {
        let Some(id) = self.order.get(row).cloned() else {
            return;
        };
        if self.hidden.take().is_some() {
            self.password = Password::default();
        }
        if self.selected().is_some_and(|network| network.id == id) {
            self.picked = Some(id);
            return;
        }
        self.picked = Some(id);
        self.password = Password::default();
        self.user.clear();
        self.retype = None;
        if self.doing.is_none() {
            self.trouble = None;
        }
    }

    /// Picks the network with this name. False if it isn't in the list.
    pub fn select_named(&mut self, name: &str) -> bool {
        let row = self
            .order
            .iter()
            .position(|id| self.network(id).is_some_and(|network| network.name == name));
        if let Some(row) = row {
            self.select(row);
        }
        row.is_some()
    }

    /// **Hidden network…** opens the box for one, and closes it.
    pub fn toggle_hidden(&mut self) {
        self.hidden = match self.hidden {
            None => Some(String::new()),
            Some(_) => None,
        };
        self.password = Password::default();
        if self.doing.is_none() {
            self.trouble = None;
        }
    }

    pub fn type_name(&mut self, name: &str) {
        if let Some(hidden) = &mut self.hidden {
            *hidden = name.to_owned();
            self.trouble = None;
        }
    }

    pub fn type_user(&mut self, user: &str) {
        self.picked = self.selected().map(|network| network.id.clone());
        self.user = user.to_owned();
        self.trouble = None;
    }

    pub fn type_password(&mut self, password: Password) {
        // From now on the page stays with this network, whatever connects meanwhile.
        self.picked = self.selected().map(|network| network.id.clone());
        self.password = password;
        self.trouble = None;
    }

    pub fn password(&self) -> &Password {
        &self.password
    }

    /// **Connect**, `Return` in the password field, or a double click on a network.
    pub fn connect(&mut self) -> Vec<Ask> {
        if let Some(name) = self.hidden.clone() {
            let id = self.hidden_id(&name);
            if name.is_empty() || !self.is_on() || self.doing_with(&id).is_some() {
                return Vec::new();
            }
            self.trouble = None;
            let password = (!self.password.is_empty()).then(|| self.password.clone());
            self.typed = password.is_some();
            let ticket = self.start(&id, Doing::Connect);
            return vec![Ask::ConnectHidden {
                ticket,
                name,
                password,
            }];
        }
        let Some(network) = self.selected().cloned() else {
            return Vec::new();
        };
        let busy = self.doing_with(&network.id).is_some();
        if !self.is_on() || !network.in_range || busy || network.link != Link::None {
            return Vec::new();
        }
        let user = needs_account(&network).then(|| self.user.clone());
        let password = match user.is_some() || self.needs_password(&network) {
            _ if user.as_ref().is_some_and(String::is_empty) => return Vec::new(),
            false => None,
            true if self.password.is_empty() => return Vec::new(),
            true => Some(self.password.clone()),
        };
        self.picked = Some(network.id.clone());
        self.trouble = None;
        self.typed = password.is_some();
        let ticket = self.start(&network.id, Doing::Connect);
        vec![Ask::Connect {
            ticket,
            network: network.id,
            user,
            password,
        }]
    }

    /// **Disconnect**, or **Cancel** while it is still connecting.
    pub fn disconnect(&mut self) -> Vec<Ask> {
        let Some(network) = self.selected().cloned() else {
            return Vec::new();
        };
        let connecting = self.doing_with(&network.id) == Some(Doing::Connect);
        if network.link == Link::None && !connecting {
            return Vec::new();
        }
        self.trouble = None;
        let ticket = self.start(&network.id, Doing::Disconnect);
        vec![Ask::Disconnect {
            ticket,
            network: network.id,
        }]
    }

    pub fn forget(&mut self) -> Vec<Ask> {
        let Some(network) = self.selected().filter(|n| n.saved).cloned() else {
            return Vec::new();
        };
        self.trouble = None;
        let ticket = self.start(&network.id, Doing::Forget);
        vec![Ask::Forget {
            ticket,
            network: network.id,
        }]
    }

    /// The tick box **Include the password in my repository, always encrypted**.
    pub fn include(&mut self, on: bool) -> Vec<Ask> {
        let Some(network) = self.selected().cloned() else {
            return Vec::new();
        };
        let now = self.include_switch(&network);
        if !now.is_some_and(|now| now.enabled && now.on != on) {
            return Vec::new();
        }
        self.trouble = None;
        if on {
            return self.encrypt(&network);
        }
        let Some(listed) = self.listed(&network) else {
            return Vec::new();
        };
        vec![Ask::Change(vec![Change::Unset {
            key: format!("wifi.{}", listed.name),
            computers: listed.computers.clone(),
        }])]
    }

    /// **Recovery key…**
    pub fn make_recovery_key(&mut self) -> Vec<Ask> {
        // Whoever comes back has made one, or knows why not.
        self.trouble = None;
        vec![Ask::MakeRecoveryKey]
    }

    // What the system says.

    pub fn seen(&mut self, mut seen: Seen) -> Vec<Ask> {
        // The network somebody is typing a password for doesn't vanish under their hands.
        if let Some(picked) = &self.picked
            && !seen.networks.iter().any(|network| network.id == *picked)
            && let Some(gone) = self.network(picked)
        {
            let gone = Network {
                waves: 0,
                in_range: false,
                link: Link::None,
                ..gone.clone()
            };
            if !self.password.is_empty() || self.doing_with(picked).is_some() {
                seen.networks.push(gone);
            }
        }
        let ids: Vec<String> = seen.networks.iter().map(|n| n.id.clone()).collect();
        settle(&mut self.order, &ids);
        self.known = Known::Seen(seen);

        // The list can know before the answer comes.
        if let Some((_, id, Doing::Connect)) = &self.doing
            && let id = id.clone()
            && let Some(network) = self.network(&id)
            && matches!(network.link, Link::Connected { .. })
        {
            return self.after_connecting(id);
        }
        Vec::new()
    }

    /// The service behind Wi-Fi is gone. Whatever was asked of it is lost.
    pub fn gone(&mut self, why: String) {
        self.known = Known::Gone(why);
        self.switch = None;
        self.doing = None;
        self.trouble = None;
    }

    /// The profile changed, or was read for the first time.
    pub fn profile(&mut self, listed: Vec<Listed>) {
        self.listed = listed;
    }

    /// An answer. One that nobody waits for any more changes nothing.
    pub fn done(&mut self, ticket: Ticket, result: Result<(), Failure>) -> Vec<Ask> {
        if self.switch.is_some_and(|(waiting, _)| waiting == ticket) {
            let on = self.switch.take().is_some_and(|(_, on)| on);
            match result {
                Ok(()) => {
                    if let Some(seen) = self.known.seen_mut() {
                        seen.radio = if on { Radio::On } else { Radio::Off };
                    }
                    if on {
                        return self.open();
                    }
                }
                Err(failure) => self.trouble = Some((None, failure.to_string())),
            }
            return Vec::new();
        }
        if let Some((_, id, secret)) = self.encrypting.take_if(|(waiting, ..)| *waiting == ticket) {
            self.no_recovery_key = result == Err(Failure::NoRecoveryKey);
            if let Err(failure) = result {
                self.trouble = Some((Some(id), failure.to_string()));
                return Vec::new();
            }
            let Some(network) = self.network(&id) else {
                return Vec::new();
            };
            // Only now, so that the profile never names a password that isn't there.
            let listed = self.listed(network);
            let already = listed.and_then(|listed| listed.password.as_ref()) == Some(&secret);
            let Some(name) = network.listed_as.as_ref().filter(|_| !already) else {
                return Vec::new();
            };
            return vec![Ask::Change(vec![Change::Set {
                key: format!("wifi.{name}"),
                value: serde_json::json!({"name": name, "password": secret}),
                computers: listed.map_or(Computers::All, |listed| listed.computers.clone()),
            }])];
        }
        if !self
            .doing
            .as_ref()
            .is_some_and(|(waiting, ..)| *waiting == ticket)
        {
            return Vec::new();
        }
        let Some((_, id, doing)) = self.doing.take() else {
            return Vec::new();
        };
        match (doing, result) {
            (Doing::Connect, Ok(())) => return self.after_connecting(id),
            (Doing::Connect, Err(failure)) => {
                if matches!(failure, Failure::WrongPassword(_)) {
                    self.retype = Some(id.clone());
                }
                if let Some(network) = self.network_mut(&id) {
                    network.link = Link::None;
                }
                self.trouble = Some((Some(id), failure.to_string()));
            }
            (_, Err(failure)) => self.trouble = Some((Some(id), failure.to_string())),
            (Doing::Disconnect, Ok(())) => {
                if let Some(network) = self.network_mut(&id) {
                    network.link = Link::None;
                }
            }
            (Doing::Forget, Ok(())) => {
                if let Some(network) = self.network_mut(&id) {
                    network.link = Link::None;
                    network.saved = false;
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

    /// Whether **Hidden network…** is there. The box it opens has its own button to close it.
    pub fn offers_hidden(&self) -> bool {
        self.is_on() && self.hidden.is_none()
    }

    /// Whether the list is only a memory, because Wi-Fi is off.
    pub fn is_dimmed(&self) -> bool {
        !self.is_on()
    }

    pub fn body(&self) -> Body<Row> {
        let seen = match &self.known {
            Known::NotYet => return Body::words("Looking for networks…"),
            Known::Gone(why) => return Body::failed(why.clone()),
            Known::Seen(seen) => seen,
        };
        match seen.radio {
            Radio::Missing => return Body::words("This computer has no Wi-Fi."),
            Radio::Blocked => {
                return Body::words("Wi-Fi is switched off by a key or a switch on this computer.");
            }
            Radio::Off if self.order.is_empty() => return Body::words("Wi-Fi is off."),
            Radio::On if self.order.is_empty() => {
                return Body::words("No networks in range.");
            }
            _ => {}
        }
        let selected = self.selected().filter(|_| self.hidden.is_none());
        let selected = selected.map(|network| network.id.as_str());
        let ids = self.ids();
        let rows = self.order.iter().filter_map(|id| {
            let network = self.network(id)?;
            Some(Row {
                id: ids.get(id.as_str())?.clone(),
                name: plain(&network.name),
                waves: (network.in_range && self.is_on()).then_some(network.waves.min(3)),
                status: self.status(network),
                selected: selected == Some(id.as_str()),
            })
        });
        Body::Rows(rows.collect())
    }

    /// Where the row with this name or control ID is, for a test that looks for one out of sight.
    pub fn row_of(&self, name: &str) -> Option<usize> {
        let ids = self.ids();
        self.order.iter().position(|id| {
            ids.get(id.as_str()).is_some_and(|control| control == name)
                || self.network(id).is_some_and(|network| network.name == name)
        })
    }

    /// Something that went wrong and isn't about the selected network.
    pub fn trouble(&self) -> Option<&str> {
        let (network, text) = self.trouble.as_ref()?;
        if self.hidden.is_some() && self.hidden_trouble().is_some() {
            return None;
        }
        let shown = self.selected().map(|network| &network.id);
        (network.is_none() || network.as_ref() != shown).then_some(text)
    }

    pub fn details(&self) -> Option<Details> {
        if !matches!(self.known.seen()?.radio, Radio::On | Radio::Off) {
            return None;
        }
        if let Some(name) = &self.hidden {
            let doing = self.doing_with(&self.hidden_id(name)).is_some();
            let can = self.is_on() && !name.is_empty() && !doing;
            return Some(Details {
                title: "Hidden network".into(),
                text: Some(match doing {
                    true => "Connecting…",
                    false => "Type its name exactly. An open network has no password.",
                }),
                name: Some(name.clone()),
                password: true,
                trouble: self.hidden_trouble().map(str::to_owned),
                buttons: vec![
                    Button::new(CONNECT, "Connect").default().when(can),
                    Button::new(HIDDEN, "Cancel"),
                ],
                ..Details::default()
            });
        }
        let network = self.selected()?;
        let on = self.is_on();
        let doing = self.doing_with(&network.id);
        let mut details = Details {
            title: plain(&network.name),
            ..Details::default()
        };
        if let Some((Some(id), text)) = &self.trouble
            && *id == network.id
        {
            details.trouble = Some(text.clone());
            details.mend = self
                .no_recovery_key
                .then(|| Button::new(RECOVERY_KEY, "Recovery key…"));
        }
        let forget = Button::new(FORGET, "Forget").when(doing.is_none());
        let connect = Button::new(CONNECT, "Connect").default();
        let can_connect = on && network.in_range;

        if doing == Some(Doing::Connect) || (on && network.link == Link::Connecting) {
            details.text = Some("Connecting…");
            details.buttons = vec![Button::new(DISCONNECT, "Cancel")];
            return Some(details);
        }
        if let Link::Connected { address, speed } = &network.link
            && on
        {
            if let Some(address) = address {
                details.facts.push(("Address", address.clone()));
            }
            if let Some(speed) = speed {
                details.facts.push(("Speed", format!("{speed} Mbit/s")));
            }
            details.include = self.include_switch(network);
            if network.saved {
                details.buttons.push(forget);
            }
            details
                .buttons
                .push(Button::new(DISCONNECT, "Disconnect").when(doing.is_none()));
            return Some(details);
        }
        if self.needs_password(network) {
            details.password = true;
            details.include = self.include_switch(network);
            if network.saved {
                details.buttons.push(forget);
            }
            details
                .buttons
                .push(connect.when(can_connect && !self.password.is_empty()));
            return Some(details);
        }
        if needs_account(network) {
            details.user = Some(self.user.clone());
            details.password = true;
            details.text = Some(
                "Settings can't check that this network is the real one. A copy of it could learn your password.",
            );
            let typed = !self.user.is_empty() && !self.password.is_empty();
            details.buttons.push(connect.when(can_connect && typed));
            return Some(details);
        }
        // Without a radio, nobody knows what is in range.
        let near = network.in_range || !on;
        details.text = Some(match (network.lock, network.saved, near) {
            (Lock::Open, _, true) => "An open network. Others on it can see which sites you visit.",
            (Lock::Open, _, false) => "An open network. It is out of range.",
            (Lock::Password, _, true) => "The password is saved.",
            (Lock::Password, _, false) => "The password is saved. The network is out of range.",
            (Lock::Account, _, true) => "The sign-in is saved.",
            (Lock::Account, _, false) => "The sign-in is saved. The network is out of range.",
        });
        details.include = self.include_switch(network);
        if network.saved {
            details.buttons.push(forget);
        }
        let known = network.saved || network.lock == Lock::Open;
        details
            .buttons
            .push(connect.when(can_connect && known && doing.is_none()));
        Some(details)
    }

    // The rest is for the functions above.

    fn is_on(&self) -> bool {
        self.switched().on
    }

    fn network(&self, id: &str) -> Option<&Network> {
        let seen = self.known.seen()?;
        seen.networks.iter().find(|network| network.id == id)
    }

    fn network_mut(&mut self, id: &str) -> Option<&mut Network> {
        let seen = self.known.seen_mut()?;
        seen.networks.iter_mut().find(|network| network.id == id)
    }

    fn selected(&self) -> Option<&Network> {
        if let Some(picked) = self.picked.as_deref().and_then(|id| self.network(id)) {
            return Some(picked);
        }
        let connected = self.known.seen()?.networks.iter();
        connected
            .filter(|network| network.link != Link::None)
            .max_by_key(|network| matches!(network.link, Link::Connected { .. }))
            .or_else(|| self.network(self.order.first()?))
    }

    fn doing_with(&self, id: &str) -> Option<Doing> {
        let (_, network, doing) = self.doing.as_ref()?;
        (network == id).then_some(*doing)
    }

    fn start(&mut self, id: &str, doing: Doing) -> Ticket {
        let ticket = self.tickets.next();
        self.doing = Some((ticket, id.to_owned(), doing));
        ticket
    }

    /// How the system calls the hidden network with this name.
    fn hidden_id(&self, name: &str) -> String {
        let kind = if self.password.is_empty() {
            "open"
        } else {
            "password"
        };
        format!("{kind}:{name}")
    }

    fn hidden_trouble(&self) -> Option<&str> {
        let (network, text) = self.trouble.as_ref()?;
        let id = self.hidden_id(self.hidden.as_ref()?);
        (*network == Some(id)).then_some(text)
    }

    fn needs_password(&self, network: &Network) -> bool {
        network.lock == Lock::Password
            && (!network.saved || self.retype.as_ref() == Some(&network.id))
    }

    fn status(&self, network: &Network) -> &'static str {
        let on = self.is_on();
        let connecting = network.link == Link::Connecting
            || self.doing_with(&network.id) == Some(Doing::Connect);
        match network.lock {
            _ if on && matches!(network.link, Link::Connected { .. }) => "Connected",
            _ if on && connecting => "Connecting…",
            _ if on && !network.in_range => "Out of range",
            _ if network.saved && !self.needs_password(network) => "Saved",
            Lock::Open => "Open",
            Lock::Password => "Needs a password",
            Lock::Account => "Needs a user name",
        }
    }

    fn include_switch(&self, network: &Network) -> Option<Switch> {
        let is_in = self.is_included(network);
        // Forgetting a network here leaves its password in the repository, for the other computers. That has to be seen.
        let can_be_in = network.lock == Lock::Password && network.listed_as.is_some();
        if !can_be_in || !(network.saved || is_in) {
            return None;
        }
        let asked = self.encrypting.as_ref();
        Some(Switch {
            on: is_in || asked.is_some_and(|(_, id, _)| *id == network.id),
            enabled: asked.is_none(),
        })
    }

    fn after_connecting(&mut self, id: String) -> Vec<Ask> {
        self.doing = None;
        self.retype = None;
        self.trouble = None;
        if self
            .hidden
            .as_ref()
            .is_some_and(|name| self.hidden_id(name) == id)
        {
            self.hidden = None;
            self.picked = Some(id.clone());
        }
        self.password = Password::default();
        self.user.clear();
        if let Some(network) = self.network_mut(&id) {
            network.saved = true;
            if network.link == Link::None {
                network.link = Link::Connecting;
            }
        }
        // The repository has the old password. The other computers need the new one as well.
        let included = self
            .network(&id)
            .filter(|network| self.is_included(network));
        match included.cloned() {
            Some(network) if self.typed => self.encrypt(&network),
            _ => Vec::new(),
        }
    }

    fn listed(&self, network: &Network) -> Option<&Listed> {
        let name = network.listed_as.as_ref()?;
        self.listed.iter().find(|listed| listed.name == *name)
    }

    fn is_included(&self, network: &Network) -> bool {
        self.listed(network)
            .is_some_and(|listed| listed.password.is_some())
    }

    fn encrypt(&mut self, network: &Network) -> Vec<Ask> {
        let Some(secret) = self.secret_for(network) else {
            return Vec::new();
        };
        let ticket = self.tickets.next();
        self.encrypting = Some((ticket, network.id.clone(), secret.clone()));
        vec![Ask::Encrypt {
            ticket,
            network: network.id.clone(),
            secret,
        }]
    }

    /// The name of the password in the repository: the one it has, or a new one made from the network's.
    fn secret_for(&self, network: &Network) -> Option<String> {
        if let Some(listed) = self.listed(network)
            && let Some(secret) = &listed.password
        {
            return Some(secret.clone());
        }
        let words: String = network
            .listed_as
            .as_ref()?
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
            .collect();
        let words: Vec<String> = words
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        let stem = match words.is_empty() {
            true => "wifi".to_owned(),
            false => format!("wifi-{}", words.join("-")),
        };
        let taken = |secret: &str| {
            let mut listed = self.listed.iter();
            listed.any(|listed| listed.password.as_deref() == Some(secret))
        };
        (1..)
            .map(|n| {
                if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem}-{n}")
                }
            })
            .find(|secret| !taken(secret))
    }

    /// The control ID of each network, by its own ID, as in the mock: `settings.wifi.network.atelier-guests`. Those with names
    /// that come out the same get a number, in an order that doesn't depend on who is nearer.
    fn ids(&self) -> BTreeMap<&str, String> {
        let networks = self.known.seen().map_or(&[][..], |seen| &seen.networks);
        let mut networks: Vec<(&str, &str)> = networks
            .iter()
            .map(|network| (network.name.as_str(), network.id.as_str()))
            .collect();
        networks.sort_unstable();
        let mut ids: BTreeMap<&str, String> = BTreeMap::new();
        let mut taken: BTreeMap<String, u32> = BTreeMap::new();
        for (name, network) in networks {
            let word = |c: char| match c.to_ascii_lowercase() {
                c if c.is_ascii_alphanumeric() || c == '_' => c,
                _ => '-',
            };
            let slug: String = name.chars().map(word).collect();
            let nth = taken.entry(slug.clone()).or_default();
            *nth += 1;
            let id = match *nth {
                1 => format!("settings.wifi.network.{slug}"),
                nth => format!("settings.wifi.network.{slug}.{nth}"),
            };
            ids.insert(network, id);
        }
        ids
    }
}
