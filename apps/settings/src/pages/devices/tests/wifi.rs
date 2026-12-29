use std::cmp::Reverse;
use std::collections::BTreeMap;

use doma_profile::Computers;

use super::Mood;
use crate::pages::devices::wifi::{
    Ask, CONNECT, DISCONNECT, Details, FORGET, Hand, Link, Listed, Lock, Network, Place, Saved,
    Seen, Wifi,
};
use crate::pages::devices::{Body, Failure, Password, Radio, Switch, Ticket};

/// NetworkManager, the profile service and the neighbours, without any of them.
struct System {
    seen: Seen,
    /// What each network really wants to hear.
    right: BTreeMap<String, String>,
    saved: BTreeMap<String, String>,
    /// `secrets/`.
    repository: BTreeMap<String, String>,
    listed: Vec<Listed>,
    mood: Mood,
    waiting: Vec<Ask>,
    /// Every request, by its first word.
    heard: Vec<&'static str>,
}

fn network(name: &str, waves: u8, lock: Lock) -> Network {
    Network {
        id: format!("{lock:?}:{name}"),
        name: name.into(),
        listed_as: Some(name.into()),
        waves,
        lock,
        saved: false,
        hidden: false,
        in_range: true,
        link: Link::None,
    }
}

fn wrong() -> Failure {
    Failure::WrongPassword("That password didn't work. Check it and try again.".into())
}

fn connected() -> Link {
    Link::Connected {
        address: Some("192.168.1.24".into()),
        speed: Some(866),
    }
}

impl System {
    /// The networks of the mock.
    fn new() -> Self {
        let mut networks = vec![
            network("Printer-7F20", 0, Lock::Open),
            network("Lindqvist", 1, Lock::Password),
            network("Atelier Guests", 3, Lock::Password),
            network("Harbor Cafe", 1, Lock::Open),
            network("Atelier", 3, Lock::Password),
        ];
        networks[4].saved = true;
        networks[4].link = connected();
        let pairs = |list: &[(&str, &str)]| {
            list.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        System {
            seen: Seen {
                radio: Radio::On,
                networks,
            },
            right: pairs(&[
                ("Atelier", "in the drawer"),
                ("Atelier Guests", "welcome in"),
                ("Lindqvist", "no idea at all"),
            ]),
            saved: pairs(&[("Atelier", "in the drawer")]),
            repository: BTreeMap::new(),
            listed: Vec::new(),
            mood: Mood::Prompt,
            waiting: Vec::new(),
            heard: Vec::new(),
        }
    }

    fn network(&mut self, name: &str) -> &mut Network {
        self.seen
            .networks
            .iter_mut()
            .find(|network| network.id == name || network.name == name)
            .expect("a network")
    }

    fn hear(&mut self, page: &mut Wifi, asks: Vec<Ask>) {
        for ask in asks {
            self.heard.push(match ask {
                Ask::Look(_) => "look",
                Ask::Switch { .. } => "switch",
                Ask::Connect { .. } => "connect",
                Ask::ConnectHidden { .. } => "connect-hidden",
                Ask::Disconnect { .. } => "disconnect",
                Ask::Forget { .. } => "forget",
                Ask::Encrypt { .. } => "encrypt",
                Ask::Change(_) => "change",
                Ask::MakeRecoveryKey => "make-recovery-key",
            });
            if let Ask::Change(changes) = &ask {
                self.apply(changes);
                page.profile(self.listed.clone());
                continue;
            }
            match self.mood {
                Mood::Late => self.waiting.push(ask),
                Mood::Silent => {}
                Mood::Refusing(why) => {
                    let asks = page.done(ticket(&ask), Err(Failure::said(why)));
                    self.hear(page, asks);
                }
                Mood::Prompt => self.answer(page, ask),
            }
        }
    }

    /// Everything that was late comes now.
    fn catch_up(&mut self, page: &mut Wifi) {
        self.mood = Mood::Prompt;
        for ask in std::mem::take(&mut self.waiting) {
            self.answer(page, ask);
        }
    }

    fn show(&mut self, page: &mut Wifi) {
        let key = |n: &Network| (n.link == Link::None, !n.in_range, Reverse(n.waves));
        self.seen.networks.sort_by_key(key);
        let asks = page.seen(self.seen.clone());
        self.hear(page, asks);
    }

    fn answer(&mut self, page: &mut Wifi, ask: Ask) {
        let number = ticket(&ask);
        let result = self.carry_out(ask);
        let asks = page.done(number, result);
        self.hear(page, asks);
        self.show(page);
    }

    fn carry_out(&mut self, ask: Ask) -> Result<(), Failure> {
        match ask {
            Ask::Look(_) => {}
            Ask::Switch { on, .. } => {
                self.seen.radio = if on { Radio::On } else { Radio::Off };
                for network in &mut self.seen.networks {
                    network.link = Link::None;
                }
            }
            Ask::Connect {
                network, password, ..
            } => {
                let network = self.network(&network).name.clone();
                let given = password
                    .map(|password| password.reveal().to_owned())
                    .or_else(|| self.saved.get(&network).cloned());
                if self.right.get(&network) != given.as_ref() {
                    return Err(wrong());
                }
                for other in &mut self.seen.networks {
                    other.link = Link::None;
                }
                self.saved
                    .extend(given.map(|given| (network.clone(), given)));
                let network = self.network(&network);
                network.link = connected();
                network.saved = true;
            }
            Ask::ConnectHidden { name, password, .. } => {
                let given = password.map(|password| password.reveal().to_owned());
                if self.right.get(&name) != given.as_ref() {
                    return Err(wrong());
                }
                for other in &mut self.seen.networks {
                    other.link = Link::None;
                }
                let mut found = network(&name, 2, Lock::Password);
                found.id = format!("password:{name}");
                found.link = connected();
                found.saved = true;
                self.seen.networks.push(found);
            }
            Ask::Disconnect { network, .. } => self.network(&network).link = Link::None,
            Ask::Forget { network, .. } => {
                let name = self.network(&network).name.clone();
                self.saved.remove(&name);
                let network = self.network(&network);
                network.link = Link::None;
                network.saved = false;
            }
            Ask::Encrypt {
                network, secret, ..
            } => {
                let name = self.network(&network).name.clone();
                let password = self.saved.get(&name).cloned();
                self.repository
                    .insert(secret, password.expect("a saved password"));
            }
            Ask::Change(_) | Ask::MakeRecoveryKey => {}
        }
        Ok(())
    }

    fn apply(&mut self, changes: &[doma_profile::Change]) {
        for change in changes {
            match change {
                doma_profile::Change::Set {
                    key,
                    value,
                    computers,
                } => {
                    let entry: doma_profile::Wifi =
                        serde_json::from_value(value.clone()).expect("an entry");
                    assert_eq!(*key, format!("wifi.{}", entry.name));
                    let secret = entry.password.as_ref().expect("a password");
                    assert!(self.repository.contains_key(secret), "it is there first");
                    self.listed.retain(|other| other.name != entry.name);
                    self.listed.push(Listed {
                        name: entry.name,
                        account: entry.account,
                        password: entry.password,
                        computers: computers.clone(),
                    });
                }
                doma_profile::Change::Unset { key, computers } => {
                    let name = key.strip_prefix("wifi.").expect("a network");
                    let own = |other: &Listed| other.name == name && other.computers == *computers;
                    self.listed.retain(|other| !own(other));
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

fn ticket(ask: &Ask) -> Ticket {
    match ask {
        Ask::Look(ticket)
        | Ask::Switch { ticket, .. }
        | Ask::Connect { ticket, .. }
        | Ask::ConnectHidden { ticket, .. }
        | Ask::Disconnect { ticket, .. }
        | Ask::Forget { ticket, .. }
        | Ask::Encrypt { ticket, .. } => *ticket,
        Ask::Change(_) | Ask::MakeRecoveryKey => panic!("nobody answers {ask:?}"),
    }
}

fn page(system: &mut System) -> Wifi {
    let mut page = Wifi::new(Saved::default());
    page.profile(system.listed.clone());
    system.show(&mut page);
    let asks = page.open();
    system.hear(&mut page, asks);
    page
}

fn rows(page: &Wifi) -> Vec<(String, &'static str)> {
    match page.body() {
        Body::Rows(rows) => rows.into_iter().map(|row| (row.name, row.status)).collect(),
        Body::Words { text, .. } => panic!("{text}"),
    }
}

fn words(page: &Wifi) -> (String, bool) {
    match page.body() {
        Body::Words { text, again } => (text, again),
        Body::Rows(rows) => panic!("{rows:?}"),
    }
}

fn status(page: &Wifi, name: &str) -> &'static str {
    let rows = rows(page);
    rows.iter().find(|row| row.0 == name).expect("a row").1
}

fn pick(page: &mut Wifi, name: &str) {
    page.select(page.row_of(name).expect("a row"));
}

fn details(page: &Wifi) -> Details {
    page.details().expect("a selected network")
}

fn buttons(page: &Wifi) -> Vec<(&'static str, &'static str, bool)> {
    let buttons = details(page).buttons;
    buttons
        .iter()
        .map(|button| (button.id, button.text, button.enabled))
        .collect()
}

#[test]
fn shows_what_the_mock_shows() {
    let mut system = System::new();
    let page = page(&mut system);
    assert_eq!(
        rows(&page),
        [
            ("Atelier".into(), "Connected"),
            ("Atelier Guests".into(), "Needs a password"),
            ("Lindqvist".into(), "Needs a password"),
            ("Harbor Cafe".into(), "Open"),
            ("Printer-7F20".into(), "Open"),
        ]
    );
    let Body::Rows(list) = page.body() else {
        panic!("rows")
    };
    let ids: Vec<&str> = list.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "settings.wifi.network.atelier",
            "settings.wifi.network.atelier-guests",
            "settings.wifi.network.lindqvist",
            "settings.wifi.network.harbor-cafe",
            "settings.wifi.network.printer-7f20",
        ]
    );
    assert!(list[0].selected);
    let details = details(&page);
    assert_eq!(details.title, "Atelier");
    assert_eq!(
        details.facts,
        [
            ("Address", "192.168.1.24".into()),
            ("Speed", "866 Mbit/s".into())
        ]
    );
    let off = Switch {
        on: false,
        enabled: true,
    };
    assert_eq!(details.include, Some(off));
    assert_eq!(
        buttons(&page),
        [(FORGET, "Forget", true), (DISCONNECT, "Disconnect", true)]
    );
}

#[test]
fn opens_before_anybody_has_answered() {
    let page = Wifi::new(Saved::default());
    assert_eq!(words(&page), ("Looking for networks…".into(), false));
    assert_eq!(
        page.switched(),
        Switch {
            on: false,
            enabled: false
        }
    );
    assert_eq!(page.details(), None);
}

#[test]
fn says_why_there_is_nothing_to_see() {
    let mut page = Wifi::new(Saved::default());
    for (radio, text) in [
        (Radio::Missing, "This computer has no Wi-Fi."),
        (
            Radio::Blocked,
            "Wi-Fi is switched off by a key or a switch on this computer.",
        ),
        (Radio::Off, "Wi-Fi is off."),
        (Radio::On, "No networks in range."),
    ] {
        page.seen(Seen {
            radio,
            networks: Vec::new(),
        });
        assert_eq!(words(&page).0, text);
        assert_eq!(page.details(), None);
    }
}

#[test]
fn connects_with_a_password() {
    let mut system = System::new();
    let mut page = page(&mut system);
    pick(&mut page, "Atelier Guests");
    assert!(details(&page).password);
    assert_eq!(buttons(&page), [(CONNECT, "Connect", false)]);
    page.type_password(Password::new("welcome in"));
    assert_eq!(buttons(&page), [(CONNECT, "Connect", true)]);

    system.mood = Mood::Late;
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Atelier Guests"), "Connecting…");
    assert_eq!(buttons(&page), [(DISCONNECT, "Cancel", true)]);
    assert_eq!(page.connect(), [], "once is enough");

    system.catch_up(&mut page);
    assert_eq!(status(&page, "Atelier Guests"), "Connected");
    assert_eq!(status(&page, "Atelier"), "Saved");
    assert!(page.password().is_empty(), "nobody needs it any more");
    // It comes first now, because nobody is in the list.
    assert_eq!(rows(&page)[0].0, "Atelier Guests");
}

#[test]
fn a_wrong_password_can_be_mended() {
    let mut system = System::new();
    let mut page = page(&mut system);
    pick(&mut page, "Lindqvist");
    page.type_password(Password::new("just a guess"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    let shown = details(&page);
    assert!(shown.password);
    assert_eq!(
        shown.trouble.as_deref(),
        Some("That password didn't work. Check it and try again.")
    );
    assert_eq!(page.password().reveal(), "just a guess");
    assert_eq!(status(&page, "Lindqvist"), "Needs a password");

    page.type_password(Password::new("no idea at all"));
    assert_eq!(details(&page).trouble, None);
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Lindqvist"), "Connected");
}

#[test]
fn a_saved_password_that_stopped_working_is_asked_for_again() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.disconnect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Atelier"), "Saved");
    assert_eq!(details(&page).text, Some("The password is saved."));
    system
        .right
        .insert("Atelier".into(), "a new password".into());
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert!(details(&page).password);
    assert_eq!(status(&page, "Atelier"), "Needs a password");
    page.type_password(Password::new("a new password"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Atelier"), "Connected");
}

#[test]
fn a_late_answer_belongs_to_its_own_question() {
    let mut system = System::new();
    let mut page = page(&mut system);
    system.mood = Mood::Late;
    pick(&mut page, "Lindqvist");
    page.type_password(Password::new("just a guess"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    pick(&mut page, "Harbor Cafe");
    let asks = page.connect();
    system.hear(&mut page, asks);
    // The first attempt fails now. Nobody waits for it any more.
    let first = system.waiting.remove(0);
    page.done(ticket(&first), Err(wrong()));
    assert_eq!(status(&page, "Harbor Cafe"), "Connecting…");
    assert_eq!(details(&page).trouble, None);
    assert_eq!(page.trouble(), None);
}

#[test]
fn an_attempt_can_be_given_up() {
    let mut system = System::new();
    let mut page = page(&mut system);
    system.mood = Mood::Silent;
    pick(&mut page, "Harbor Cafe");
    let asks = page.connect();
    system.hear(&mut page, asks);
    system.mood = Mood::Prompt;
    let asks = page.disconnect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Harbor Cafe"), "Open");
    assert_eq!(buttons(&page), [(CONNECT, "Connect", true)]);
}

#[test]
fn the_list_can_know_before_the_answer_comes() {
    let mut system = System::new();
    let mut page = page(&mut system);
    system.mood = Mood::Silent;
    pick(&mut page, "Harbor Cafe");
    let asks = page.connect();
    system.hear(&mut page, asks);
    system.network("Harbor Cafe").link = connected();
    system.show(&mut page);
    assert_eq!(status(&page, "Harbor Cafe"), "Connected");
    assert!(buttons(&page).contains(&(DISCONNECT, "Disconnect", true)));
}

#[test]
fn a_password_goes_into_the_repository_and_out_again() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.include(true);
    assert!(details(&page).include.expect("a tick box").on, "at once");
    system.hear(&mut page, asks);
    assert_eq!(system.repository["wifi-atelier"], "in the drawer");
    assert_eq!(system.listed[0].password.as_deref(), Some("wifi-atelier"));
    assert!(details(&page).include.expect("a tick box").on);

    let asks = page.include(false);
    system.hear(&mut page, asks);
    assert!(system.listed.is_empty());
    assert!(!details(&page).include.expect("a tick box").on);
}

#[test]
fn a_new_password_replaces_the_one_in_the_repository() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.include(true);
    system.hear(&mut page, asks);
    let asks = page.disconnect();
    system.hear(&mut page, asks);
    system
        .right
        .insert("Atelier".into(), "a new password".into());
    let asks = page.connect();
    system.hear(&mut page, asks);
    page.type_password(Password::new("a new password"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert_eq!(system.repository["wifi-atelier"], "a new password");
    assert_eq!(system.repository.len(), 1);
}

#[test]
fn forgetting_here_shows_that_the_repository_still_has_it() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.include(true);
    system.hear(&mut page, asks);
    let asks = page.forget();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Atelier"), "Needs a password");
    assert!(details(&page).include.expect("a tick box").on);
    assert_eq!(system.listed.len(), 1);
}

#[test]
fn names_of_passwords_never_collide() {
    let mut system = System::new();
    for name in ["Atelier!", "家", "Über Uns"] {
        let mut new = network(name, 3, Lock::Password);
        new.saved = true;
        system.saved.insert(name.into(), "correct horse".into());
        system.seen.networks.push(new);
    }
    let mut page = page(&mut system);
    for name in ["Atelier", "Atelier!", "家", "Über Uns"] {
        pick(&mut page, name);
        let asks = page.include(true);
        system.hear(&mut page, asks);
    }
    let names: Vec<&str> = system.repository.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["wifi", "wifi-atelier", "wifi-atelier-2", "wifi-ber-uns"]
    );
}

#[test]
fn a_refusal_puts_everything_back_and_says_why() {
    let mut system = System::new();
    let mut page = page(&mut system);
    system.mood = Mood::Refusing("The profile service isn't running.");
    let asks = page.include(true);
    system.hear(&mut page, asks);
    let shown = details(&page);
    assert!(!shown.include.expect("a tick box").on);
    assert_eq!(
        shown.trouble.as_deref(),
        Some("The profile service isn't running.")
    );

    system.mood = Mood::Refusing("You may not switch Wi-Fi off.");
    let asks = page.switch(false);
    assert!(!page.switched().on, "at once");
    system.hear(&mut page, asks);
    assert!(page.switched().on);
    assert_eq!(page.trouble(), Some("You may not switch Wi-Fi off."));
}

#[test]
fn off_dims_the_list_and_on_looks_around_again() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.switch(false);
    system.hear(&mut page, asks);
    assert!(page.is_dimmed());
    assert_eq!(status(&page, "Atelier"), "Saved");
    // The system can't see any network then, and the page doesn't say that they are out of range.
    system.network("Atelier").in_range = false;
    system.show(&mut page);
    assert_eq!(status(&page, "Atelier"), "Saved");
    assert_eq!(details(&page).text, Some("The password is saved."));
    assert_eq!(
        buttons(&page),
        [(FORGET, "Forget", true), (CONNECT, "Connect", false)]
    );
    system.heard.clear();
    let asks = page.switch(true);
    system.hear(&mut page, asks);
    assert_eq!(system.heard, ["switch", "look"]);
    assert!(!page.is_dimmed());
}

#[test]
fn the_service_can_vanish_and_come_back() {
    let mut system = System::new();
    let mut page = page(&mut system);
    system.mood = Mood::Silent;
    pick(&mut page, "Harbor Cafe");
    let asks = page.connect();
    system.hear(&mut page, asks);
    page.gone("Wi-Fi can't be reached, because NetworkManager isn't running.".into());
    assert_eq!(
        words(&page),
        (
            "Wi-Fi can't be reached, because NetworkManager isn't running.".into(),
            true
        )
    );
    assert!(!page.switched().enabled);
    assert_eq!(page.details(), None);

    system.mood = Mood::Prompt;
    page.again();
    assert_eq!(words(&page).0, "Looking for networks…");
    system.show(&mut page);
    assert_eq!(status(&page, "Harbor Cafe"), "Open");
}

#[test]
fn a_network_stays_while_its_password_is_typed() {
    let mut system = System::new();
    let mut page = page(&mut system);
    pick(&mut page, "Lindqvist");
    page.type_password(Password::new("no idea at a"));
    system.seen.networks.retain(|n| n.name != "Lindqvist");
    system.show(&mut page);
    assert_eq!(status(&page, "Lindqvist"), "Out of range");
    assert_eq!(page.password().reveal(), "no idea at a");
    assert_eq!(buttons(&page), [(CONNECT, "Connect", false)]);
    // Without anything typed, it goes.
    page.type_password(Password::default());
    system.show(&mut page);
    assert_eq!(page.row_of("Lindqvist"), None);
    assert_eq!(details(&page).title, "Atelier");
}

#[test]
fn saved_networks_out_of_range_come_last_and_can_be_forgotten() {
    let mut system = System::new();
    let mut far = network("Grandma", 0, Lock::Password);
    far.saved = true;
    far.in_range = false;
    system.seen.networks.insert(0, far);
    let mut page = page(&mut system);
    assert_eq!(rows(&page)[5], ("Grandma".into(), "Saved"));
    // The strongest has all waves, the weakest only the dot, and one without a signal has no sign.
    let Body::Rows(list) = page.body() else {
        panic!("rows")
    };
    let waves: Vec<_> = list.iter().map(|row| row.waves).collect();
    assert_eq!(waves, [Some(3), Some(3), Some(1), Some(1), Some(0), None]);
    pick(&mut page, "Grandma");
    assert_eq!(
        buttons(&page),
        [(FORGET, "Forget", true), (CONNECT, "Connect", false)]
    );
}

#[test]
fn networks_that_want_a_user_name_ask_for_it() {
    let mut system = System::new();
    system
        .seen
        .networks
        .push(network("eduroam", 2, Lock::Account));
    system.right.insert("eduroam".into(), "analytical".into());
    let mut page = page(&mut system);
    pick(&mut page, "eduroam");
    assert_eq!(status(&page, "eduroam"), "Needs a user name");
    page.type_password(Password::new("analytical"));
    assert_eq!(buttons(&page), [(CONNECT, "Connect", false)]);
    assert_eq!(page.connect(), []);
    page.type_user("ada");
    let asks = page.connect();
    assert!(matches!(&asks[..], [Ask::Connect { user: Some(user), .. }] if user == "ada"));
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "eduroam"), "Connected");
    assert!(!details(&page).include.expect("a tick box").on);
    let asks = page.include(true);
    system.hear(&mut page, asks);
    assert!(
        system
            .listed
            .iter()
            .any(|entry| entry.name == "eduroam" && entry.account)
    );
}

#[test]
fn a_network_that_hides_its_name_is_joined_by_typing_it() {
    let mut system = System::new();
    system.right.insert("Attic".into(), "correct horse".into());
    let mut page = page(&mut system);
    page.toggle_hidden();
    assert!(!page.offers_hidden());
    assert_eq!(page.connect(), []);
    page.type_name("Attic");
    page.type_password(Password::new("battery staple"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    let details = page.details().unwrap();
    assert_eq!(details.name.as_deref(), Some("Attic"));
    assert!(details.trouble.is_some() && page.trouble().is_none());
    page.type_password(Password::new("correct horse"));
    let asks = page.connect();
    system.hear(&mut page, asks);
    assert_eq!(status(&page, "Attic"), "Connected");
    assert_eq!(page.details().unwrap().title, "Attic");
    assert!(page.offers_hidden());
}

#[test]
fn names_that_look_alike_get_ids_of_their_own() {
    let mut system = System::new();
    system.seen.networks = vec![
        network("Café", 0, Lock::Open),
        network("Cafè", 3, Lock::Open),
        network("a\nb", 1, Lock::Open),
    ];
    let page = page(&mut system);
    let Body::Rows(rows) = page.body() else {
        panic!("rows")
    };
    let mut ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "settings.wifi.network.a-b",
            "settings.wifi.network.caf-",
            "settings.wifi.network.caf-.2",
        ]
    );
    assert!(rows.iter().all(|row| !row.name.contains('\n')));
}

#[test]
fn leaving_the_page_wipes_the_password() {
    let mut system = System::new();
    let mut page = page(&mut system);
    pick(&mut page, "Lindqvist");
    page.type_password(Password::new("no idea at all"));
    page.leave();
    assert!(page.password().is_empty());
    let saved = serde_json::to_string(&page.save()).expect("JSON");
    assert_eq!(saved, r#"{"selected":"Password:Lindqvist"}"#);
    let again = Wifi::new(serde_json::from_str(&saved).expect("what was saved"));
    assert_eq!(again.save(), page.save());
}

#[test]
fn an_open_network_that_borrows_a_name_is_another_one() {
    let mut system = System::new();
    system.seen.networks.push(network("Atelier", 3, Lock::Open));
    let mut page = page(&mut system);
    let Body::Rows(rows) = page.body() else {
        panic!("rows")
    };
    let alike: Vec<(&str, &str)> = rows
        .iter()
        .filter(|row| row.name == "Atelier")
        .map(|row| (row.id.as_str(), row.status))
        .collect();
    assert_eq!(
        alike,
        [
            ("settings.wifi.network.atelier.2", "Connected"),
            ("settings.wifi.network.atelier", "Open")
        ]
    );
    let asks = page.include(true);
    system.hear(&mut page, asks);
    page.select(1);
    assert_eq!(details(&page).include, None, "it has no password");
}

#[test]
fn a_name_that_isnt_text_stays_out_of_the_profile() {
    let mut system = System::new();
    system.network("Atelier").listed_as = None;
    let mut page = page(&mut system);
    assert_eq!(details(&page).include, None);
    assert!(page.include(true).is_empty());
}

/// One that this computer remembers and that is somewhere else.
fn remembered(name: &str, lock: Lock) -> Network {
    Network {
        saved: true,
        in_range: false,
        ..network(name, 0, lock)
    }
}

/// The names in each part of the list.
fn places(page: &Wifi) -> [Vec<String>; 3] {
    let Body::Rows(rows) = page.body() else {
        panic!("rows")
    };
    [Place::Near, Place::Away, Place::New].map(|place| {
        let here = rows.iter().filter(|row| row.place == place);
        here.map(|row| row.name.clone()).collect()
    })
}

#[test]
fn nothing_changes_its_place_while_somebody_may_be_about_to_click() {
    let mut system = System::new();
    system
        .seen
        .networks
        .push(remembered("Grandma", Lock::Password));
    let mut page = page(&mut system);
    let near = [
        "Atelier",
        "Atelier Guests",
        "Lindqvist",
        "Harbor Cafe",
        "Printer-7F20",
    ];
    assert_eq!(places(&page), [near.to_vec(), vec!["Grandma"], vec![]]);

    page.hand(Hand::Pointer, true);
    system.network("Atelier").link = Link::None;
    system.network("Printer-7F20").link = connected();
    system.network("Lindqvist").waves = 3;
    system.network("Grandma").in_range = true;
    system.seen.networks.retain(|n| n.name != "Harbor Cafe");
    system
        .seen
        .networks
        .push(network("Phone", 3, Lock::Password));
    system.show(&mut page);
    assert_eq!(
        places(&page),
        [near.to_vec(), vec!["Grandma"], vec!["Phone"]]
    );
    assert_eq!(status(&page, "Harbor Cafe"), "Out of range");
    assert_eq!(status(&page, "Printer-7F20"), "Connected");
    // The keyboard is somewhere else, but the pointer is still there.
    page.hand(Hand::Keyboard, false);
    assert_eq!(places(&page)[2], ["Phone"]);

    page.hand(Hand::Pointer, false);
    let near = [
        "Printer-7F20",
        "Lindqvist",
        "Atelier Guests",
        "Atelier",
        "Phone",
        "Grandma",
    ];
    assert_eq!(places(&page)[1..], [vec![] as Vec<String>, vec![]]);
    let [mut now, ..] = places(&page);
    assert_eq!(now[0], "Printer-7F20", "the one in use comes first");
    now.sort();
    let mut near = near.to_vec();
    near.sort_unstable();
    assert_eq!(now, near, "and each one is there once");
}

#[test]
fn the_password_of_every_network_that_is_remembered_can_be_included() {
    let mut system = System::new();
    system.network("Lindqvist").saved = true;
    system
        .seen
        .networks
        .push(remembered("Summer House", Lock::Password));
    system
        .seen
        .networks
        .push(remembered("Grandma", Lock::Password));
    for name in ["Lindqvist", "Summer House", "Grandma"] {
        system.saved.insert(name.into(), format!("that of {name}"));
    }
    let mut page = page(&mut system);
    assert_eq!(places(&page)[1], ["Grandma", "Summer House"]);
    assert_eq!(status(&page, "Grandma"), "Saved");
    system.heard.clear();
    for (name, secret) in [
        ("Lindqvist", "wifi-lindqvist"),
        ("Summer House", "wifi-summer-house"),
    ] {
        pick(&mut page, name);
        assert!(!details(&page).include.expect("a tick box").on);
        let asks = page.include(true);
        system.hear(&mut page, asks);
        assert!(details(&page).include.expect("a tick box").on);
        assert_eq!(system.repository[secret], format!("that of {name}"));
    }
    // Nobody had to connect or to type anything for that.
    assert_eq!(system.heard, ["encrypt", "change", "encrypt", "change"]);
    // Those that aren't included say so.
    pick(&mut page, "Grandma");
    assert!(!details(&page).include.expect("a tick box").on);

    // Another computer has taken one out and put another one in.
    system.listed.retain(|listed| listed.name != "Summer House");
    system.listed.push(Listed {
        name: "Grandma".into(),
        account: false,
        password: Some("wifi-grandma".into()),
        computers: Computers::All,
    });
    page.profile(system.listed.clone());
    assert!(details(&page).include.expect("a tick box").on);
    pick(&mut page, "Summer House");
    assert!(!details(&page).include.expect("a tick box").on);
}

#[test]
fn a_password_that_only_the_repository_has_can_be_taken_out_again() {
    let mut system = System::new();
    system.listed.push(Listed {
        name: "Office".into(),
        account: false,
        password: Some("wifi-office".into()),
        computers: Computers::All,
    });
    let mut page = page(&mut system);
    assert_eq!(places(&page)[1], ["Office"]);
    assert_eq!(status(&page, "Office"), "In your repository");
    pick(&mut page, "Office");
    assert!(!details(&page).password, "there is nothing to connect to");
    // It comes into range, and is there once.
    system
        .seen
        .networks
        .push(network("Office", 2, Lock::Password));
    system.show(&mut page);
    assert_eq!(status(&page, "Office"), "Needs a password");
    assert_eq!(places(&page)[1], Vec::<String>::new());
    system.seen.networks.retain(|n| n.name != "Office");
    system.show(&mut page);
    pick(&mut page, "Office");
    let asks = page.include(false);
    system.hear(&mut page, asks);
    assert_eq!(page.row_of("Office"), None);
}

#[test]
fn where_there_is_nothing_to_include_the_page_says_why() {
    let mut system = System::new();
    let mut bytes = remembered("\u{fffd}", Lock::Password);
    bytes.listed_as = None;
    let mut hidden = remembered("Attic", Lock::Password);
    hidden.hidden = true;
    let campus = remembered("Campus", Lock::Account);
    let train = remembered("Train", Lock::Open);
    system.seen.networks.extend([bytes, hidden, campus, train]);
    let mut page = page(&mut system);
    for (name, has_box, about) in [
        ("\u{fffd}", false, "Its name isn't text"),
        (
            "Campus",
            true,
            "The user name and password are encrypted together.",
        ),
        ("Train", false, "It has no password"),
        ("Attic", true, "It hides its name"),
        ("Atelier", true, "Doma then connects by itself after"),
    ] {
        pick(&mut page, name);
        let details = details(&page);
        assert_eq!(details.include.is_some(), has_box, "{name}");
        let words = details.about_include.expect("some words");
        assert!(words.starts_with(about), "{name}: {words}");
    }
    // Before it is joined, there is no password that could be included.
    pick(&mut page, "Atelier Guests");
    assert_eq!(details(&page).about_include, None);
}

#[test]
fn wifi_refresh_ignores_obsolete_answers_and_allows_retry_after_failure() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let old = page.refresh().unwrap();
    page.gone("Service stopped.".into());
    assert!(!page.scanning());
    assert!(page.refresh().is_none());
    page.cooled(old);
    system.show(&mut page);
    let now = page.refresh().unwrap();
    page.done(old, Err(Failure::said("Old answer.")));
    page.cooled(old);
    assert!(page.scanning());
    assert_eq!(page.trouble(), None);
    page.done(now, Err(Failure::said("Can't look for networks.")));
    assert_eq!(page.trouble(), Some("Can't look for networks."));
    assert!(page.refresh().is_none());
    page.cooled(now);
    let retry = page.refresh().unwrap();
    assert_eq!(page.trouble(), None);
    system.seen.radio = Radio::Off;
    system.show(&mut page);
    page.cooled(retry);
    page.done(retry, Err(Failure::said("Too late.")));
    assert_eq!(page.trouble(), None);
    assert!(page.refresh().is_none());
}
