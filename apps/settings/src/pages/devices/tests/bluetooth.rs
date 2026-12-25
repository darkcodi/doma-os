use jiff::civil::{Date, date};

use super::Mood;
use crate::pages::devices::bluetooth::{
    ADD, Answer, Ask, Bluetooth, DISCONNECT, Device, FORGET, NO, PAIR, Question, Saved, Seen, Sort,
    YES,
};
use crate::pages::devices::{Body, Failure, Radio, Switch, Ticket};

const TODAY: Date = date(2026, 12, 24);

/// BlueZ and the things on the desk, without any of them.
struct System {
    seen: Seen,
    looking: bool,
    mood: Mood,
    waiting: Vec<Ask>,
    heard: Vec<String>,
}

fn device(address: &str, name: &str, sort: Sort) -> Device {
    Device {
        address: address.into(),
        name: name.into(),
        sort,
        paired: true,
        connected: false,
        battery: None,
    }
}

impl System {
    /// The devices of the mock.
    fn new() -> Self {
        let mut devices = vec![
            device("33", "Gamepad", Sort::Gamepad),
            device("11", "Studio speaker", Sort::Speaker),
            device("22", "Desk keyboard", Sort::Keyboard),
        ];
        devices[1].connected = true;
        devices[1].battery = Some(82);
        devices[2].connected = true;
        devices[2].battery = Some(64);
        devices[0].battery = Some(90);
        System {
            seen: Seen {
                radio: Radio::On,
                devices,
            },
            looking: false,
            mood: Mood::Prompt,
            waiting: Vec::new(),
            heard: Vec::new(),
        }
    }

    fn device(&mut self, address: &str) -> &mut Device {
        let mut devices = self.seen.devices.iter_mut();
        devices
            .find(|device| device.address == address)
            .expect("a device")
    }

    fn hear(&mut self, page: &mut Bluetooth, asks: Vec<Ask>) {
        for ask in asks {
            let words = format!("{ask:?}");
            let word = words.split([' ', '(']).next().unwrap_or_default();
            self.heard.push(word.to_owned());
            match (&self.mood, ticket(&ask)) {
                (_, None) => {
                    if ask == Ask::Rest {
                        self.looking = false;
                    }
                }
                (Mood::Late, _) => self.waiting.push(ask),
                (Mood::Silent, _) => {}
                (Mood::Refusing(why), Some(ticket)) => {
                    let asks = page.done(ticket, Err(Failure::said(*why)));
                    self.hear(page, asks);
                }
                (Mood::Prompt, Some(ticket)) => {
                    self.carry_out(ask);
                    let asks = page.done(ticket, Ok(()));
                    self.hear(page, asks);
                    let asks = page.seen(self.seen.clone());
                    self.hear(page, asks);
                }
            }
        }
    }

    fn catch_up(&mut self, page: &mut Bluetooth) {
        self.mood = Mood::Prompt;
        let waiting = std::mem::take(&mut self.waiting);
        self.hear(page, waiting);
    }

    fn carry_out(&mut self, ask: Ask) {
        match ask {
            Ask::Switch { on, .. } => {
                self.seen.radio = if on { Radio::On } else { Radio::Off };
                for device in &mut self.seen.devices {
                    device.connected = false;
                }
            }
            Ask::Connect { address, .. } => self.device(&address).connected = true,
            Ask::Disconnect { address, .. } => self.device(&address).connected = false,
            Ask::Forget { address, .. } => {
                self.seen.devices.retain(|device| device.address != address);
            }
            Ask::Look(_) => self.looking = true,
            Ask::Pair { address, .. } => {
                let device = self.device(&address);
                device.paired = true;
                device.connected = true;
            }
            Ask::Rest | Ask::Answer(_) | Ask::GiveUp { .. } | Ask::Enough(_) => {}
        }
    }

    /// Somebody presses the pairing button on something new.
    fn find(&mut self, page: &mut Bluetooth, address: &str, name: &str) {
        let mut found = device(address, name, Sort::Headphones);
        found.paired = false;
        self.seen.devices.push(found);
        page.seen(self.seen.clone());
    }
}

fn ticket(ask: &Ask) -> Option<Ticket> {
    match ask {
        Ask::Switch { ticket, .. }
        | Ask::Connect { ticket, .. }
        | Ask::Disconnect { ticket, .. }
        | Ask::Forget { ticket, .. }
        | Ask::Look(ticket)
        | Ask::Pair { ticket, .. } => Some(*ticket),
        Ask::Rest | Ask::Answer(_) | Ask::GiveUp { .. } | Ask::Enough(_) => None,
    }
}

fn page(system: &System) -> Bluetooth {
    let mut saved = Saved::default();
    // Three days ago was a Monday.
    saved.last_seen.insert("33".into(), date(2026, 12, 21));
    let mut page = Bluetooth::new(saved, TODAY);
    page.seen(system.seen.clone());
    page
}

fn rows(page: &Bluetooth) -> Vec<(String, String, Option<String>)> {
    match page.body() {
        Body::Rows(rows) => rows
            .into_iter()
            .map(|row| (row.name, row.status, row.battery))
            .collect(),
        Body::Words { text, .. } => panic!("{text}"),
    }
}

fn buttons(page: &Bluetooth) -> Vec<(&'static str, &'static str, bool)> {
    let buttons = page.buttons();
    buttons
        .iter()
        .map(|button| (button.id, button.text, button.enabled))
        .collect()
}

fn near(page: &Bluetooth) -> crate::pages::devices::bluetooth::Near {
    page.near().expect("the box Near you")
}

#[test]
fn shows_what_the_mock_shows() {
    let page = page(&System::new());
    let percent = |n: &str| Some(n.to_owned());
    assert_eq!(
        rows(&page),
        [
            ("Desk keyboard".into(), "Connected".into(), percent("64%")),
            ("Studio speaker".into(), "Connected".into(), percent("82%")),
            ("Gamepad".into(), "Last seen Monday".into(), None),
        ]
    );
    assert_eq!(
        buttons(&page),
        [
            (DISCONNECT, "Disconnect", true),
            (FORGET, "Forget", true),
            (ADD, "Add a device…", true)
        ]
    );
    assert_eq!(page.near(), None);
}

#[test]
fn opens_before_anybody_has_answered() {
    let page = Bluetooth::new(Saved::default(), TODAY);
    assert_eq!(
        page.body(),
        Body::Words {
            text: "Looking for your devices…".into(),
            again: false
        }
    );
    assert_eq!(
        page.switched(),
        Switch {
            on: false,
            enabled: false
        }
    );
    assert!(page.buttons().is_empty());
}

#[test]
fn connects_and_disconnects() {
    let mut system = System::new();
    let mut page = page(&system);
    page.select(page.row_of("Gamepad").expect("a row"));
    assert_eq!(buttons(&page)[0], (DISCONNECT, "Connect", true));
    system.mood = Mood::Late;
    let asks = page.toggle();
    system.hear(&mut page, asks);
    assert_eq!(rows(&page)[2].1, "Connecting…");
    assert!(!buttons(&page)[0].2);
    assert!(page.toggle().is_empty(), "once is enough");
    system.catch_up(&mut page);
    // It stays the third one, under the pointer.
    assert_eq!(rows(&page)[2].1, "Connected");
    let asks = page.toggle();
    system.hear(&mut page, asks);
    assert_eq!(rows(&page)[2].1, "Last seen today");
}

#[test]
fn says_why_a_device_didnt_connect() {
    let mut system = System::new();
    let mut page = page(&system);
    page.select(2);
    system.mood = Mood::Refusing("Gamepad didn't answer. Is it switched on?");
    let asks = page.toggle();
    system.hear(&mut page, asks);
    assert_eq!(
        page.trouble(),
        Some("Gamepad didn't answer. Is it switched on?")
    );
    assert_eq!(rows(&page)[2].1, "Last seen Monday");
}

#[test]
fn forgets_a_device() {
    let mut system = System::new();
    let mut page = page(&system);
    page.select(2);
    let asks = page.forget();
    system.hear(&mut page, asks);
    assert_eq!(rows(&page).len(), 2);
    assert!(page.save().last_seen.keys().all(|address| address != "33"));
}

#[test]
fn finds_and_pairs_a_device() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    assert!(system.looking);
    assert_eq!(buttons(&page)[2], (ADD, "Stop looking", true));
    assert_eq!(
        near(&page).text,
        "Looking for devices. Hold the pairing button on yours."
    );
    assert!(near(&page).buttons.is_empty());

    system.find(&mut page, "55", "Red headphones");
    system.find(&mut page, "66", "");
    system.find(&mut page, "44", "A lamp");
    let names: Vec<String> = near(&page).found.into_iter().map(|row| row.name).collect();
    assert_eq!(names, ["Red headphones", "A lamp"], "the new one is last");
    assert_eq!(near(&page).buttons[0].id, PAIR);

    let asks = page.pair();
    system.hear(&mut page, asks);
    assert!(!system.looking);
    assert_eq!(page.near(), None);
    let last = rows(&page).pop().expect("a row");
    assert_eq!(last.0, "Red headphones");
    assert_eq!(last.1, "Connected");
    assert_eq!(page.save().selected.as_deref(), Some("55"));
}

#[test]
fn compares_a_code() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    system.find(&mut page, "55", "Ana's phone");
    system.mood = Mood::Late;
    let asks = page.pair();
    system.hear(&mut page, asks);
    assert_eq!(near(&page).text, "Pairing with Ana's phone…");
    page.question("55", Question::Same("493021".into()));
    assert_eq!(near(&page).text, "Does Ana's phone show the code 493 021?");
    let ids: Vec<&str> = near(&page).buttons.iter().map(|b| b.id).collect();
    assert_eq!(ids, [NO, YES]);
    assert_eq!(page.yes(), [Ask::Answer(Answer::Yes)]);
    system.catch_up(&mut page);
    assert_eq!(page.near(), None);
}

#[test]
fn a_wrong_code_ends_it() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    system.find(&mut page, "55", "Ana's phone");
    system.mood = Mood::Late;
    let asks = page.pair();
    system.hear(&mut page, asks);
    page.question("55", Question::Same("493021".into()));
    assert_eq!(
        page.no(),
        [
            Ask::Answer(Answer::No),
            Ask::GiveUp {
                address: "55".into()
            }
        ]
    );
    // The failure that follows is no news.
    let late = system.waiting.pop().and_then(|ask| ticket(&ask));
    page.done(late.expect("a ticket"), Err(Failure::said("Rejected.")));
    assert_eq!(near(&page).trouble, None);
    assert_eq!(near(&page).found.len(), 1, "it can be tried again");
}

#[test]
fn types_the_code_of_an_old_device() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    system.find(&mut page, "55", "Old printer");
    system.mood = Mood::Silent;
    let asks = page.pair();
    system.hear(&mut page, asks);
    page.question("55", Question::TypeHere);
    assert!(near(&page).code);
    assert!(page.yes().is_empty(), "nothing typed yet");
    page.type_code(" 0000 ");
    assert_eq!(page.yes(), [Ask::Answer(Answer::Code("0000".into()))]);
    page.question("55", Question::TypeThere("118822".into()));
    assert_eq!(
        near(&page).text,
        "Type 118822 on Old printer, then press Return there."
    );
}

#[test]
fn a_question_nobody_waits_for_is_answered_with_no() {
    let mut page = page(&System::new());
    assert_eq!(
        page.question("99", Question::Allow),
        [Ask::Answer(Answer::No)]
    );
}

#[test]
fn looking_ends_by_itself_but_not_while_pairing() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    let Some(Ask::Enough(first)) = asks.get(1).cloned() else {
        panic!("{asks:?}")
    };
    system.hear(&mut page, asks);
    system.find(&mut page, "55", "Red headphones");
    system.mood = Mood::Silent;
    let asks = page.pair();
    system.hear(&mut page, asks);
    assert_eq!(page.enough(first), [Ask::Enough(first)]);
    page.no();
    assert_eq!(page.enough(first), [Ask::Rest]);
    assert_eq!(page.near(), None);
    // The next search has an end of its own.
    page.add();
    assert!(page.enough(first).is_empty());
    assert!(page.near().is_some());
}

#[test]
fn leaving_the_page_stops_everything() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    system.find(&mut page, "55", "Red headphones");
    system.mood = Mood::Silent;
    let asks = page.pair();
    system.hear(&mut page, asks);
    assert_eq!(
        page.leave(),
        [
            Ask::GiveUp {
                address: "55".into()
            },
            Ask::Rest
        ]
    );
    assert_eq!(page.near(), None);
    assert!(page.leave().is_empty());
}

#[test]
fn off_ends_the_search_and_dims_the_list() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    let asks = page.switch(false);
    system.hear(&mut page, asks);
    assert!(!system.looking);
    assert_eq!(page.near(), None);
    assert!(page.is_dimmed());
    assert_eq!(rows(&page)[0].1, "Last seen today");
    assert!(buttons(&page).iter().all(|button| !button.2));
}

#[test]
fn a_refusal_puts_the_switch_back() {
    let mut system = System::new();
    let mut page = page(&system);
    system.mood = Mood::Refusing("You may not switch Bluetooth off.");
    let asks = page.switch(false);
    assert!(!page.switched().on);
    system.hear(&mut page, asks);
    assert!(page.switched().on);
    assert_eq!(page.trouble(), Some("You may not switch Bluetooth off."));
}

#[test]
fn the_service_can_vanish_and_come_back() {
    let mut system = System::new();
    let mut page = page(&system);
    let asks = page.add();
    system.hear(&mut page, asks);
    page.gone("Bluetooth can't be reached, because BlueZ isn't running.".into());
    assert_eq!(
        page.body(),
        Body::Words {
            text: "Bluetooth can't be reached, because BlueZ isn't running.".into(),
            again: true
        }
    );
    assert_eq!(page.near(), None);
    page.again();
    page.seen(system.seen.clone());
    assert_eq!(rows(&page).len(), 3);
}

#[test]
fn says_when_a_device_was_last_seen() {
    let mut system = System::new();
    system.seen.devices.truncate(1);
    for (day, text) in [
        (TODAY, "Last seen today"),
        (date(2026, 12, 23), "Last seen yesterday"),
        (date(2026, 12, 18), "Last seen Friday"),
        (date(2026, 12, 17), "Last seen 17 December"),
        (date(2025, 3, 2), "Last seen 2 March 2025"),
        // The clock was wrong once.
        (date(2027, 1, 1), "Last seen today"),
    ] {
        let mut saved = Saved::default();
        saved.last_seen.insert("33".into(), day);
        let mut page = Bluetooth::new(saved, TODAY);
        page.seen(system.seen.clone());
        assert_eq!(rows(&page)[0].1, text);
    }
}
