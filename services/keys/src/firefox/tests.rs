//! What the service says to a page, with a made-up Doma Keys behind it and a test in place of the add-on.

use super::*;
use doma_keys::door::{greet_back, receive};
use doma_keys::fake::{Fake, chain, content};
use doma_keys::firefox::What::*;
use doma_keys::{AddOn, State, Status};
use serde_json::{Value, json};
use std::io::Write;
use std::sync::atomic::AtomicU64;

const PATIENCE: Duration = Duration::from_secs(10);

/// A Firefox with one page.
struct Firefox {
    keys: Fake,
    stream: UnixStream,
    _folder: tempfile::TempDir,
}

fn in_firefox() -> Asker {
    chain(&[
        ("doma-keys-firefox", false),
        (".firefox-wrapped", false),
        ("doma-session-manager", false),
    ])
}

fn keys() -> Fake {
    let keys = Fake::new();
    content::for_firefox().into_iter().for_each(|entry| {
        keys.add(entry);
    });
    keys
}

fn start(keys: &Fake, asker: Asker, is_driven: bool) -> Firefox {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    keys.everybody_is(asker);
    let core = Arc::new(keys.clone());
    thread::spawn(move || serve(listener, core));
    let stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let _ = greet_back(&stream, is_driven);
    Firefox {
        keys: keys.clone(),
        stream,
        _folder: folder,
    }
}

fn firefox() -> Firefox {
    start(&keys(), in_firefox(), false)
}

fn field(kind: &str, name: &str) -> Value {
    json!({ "type": kind, "name": name, "seen": true })
}

fn login() -> Value {
    json!([field("text", "login"), field("password", "pw")])
}

fn pack(text: &str) -> Value {
    serde_json::to_value(Secret::new(text)).unwrap()
}

impl Firefox {
    fn says(&self, more: Value) {
        self.says_at("https://shop.example", more);
    }

    fn says_at(&self, origin: &str, more: Value) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let page = json!({ "tab": 1, "document": format!("d {origin}"), "origin": origin, "url": origin, "top": format!("{origin}/login") });
        let mut message = json!({ "number": LAST.fetch_add(1, Ordering::Relaxed), "form": 1, "page": page, "place": [10, 20, 200, 24] });
        for (name, value) in more.as_object().unwrap() {
            message[name] = value.clone();
        }
        send(&self.stream, &message, &[]).unwrap();
    }

    /// The next message for the page, without what says who is meant.
    fn hears(&self) -> Value {
        let (mut heard, _) = receive::<Value>(&self.stream, LONGEST)
            .unwrap()
            .expect("it hung up");
        heard.as_object_mut().unwrap().remove("page");
        heard
    }

    /// Nothing comes before the answer to this, which always gets one.
    fn hears_nothing(&self) {
        self.says(json!({ "ask": "ready" }));
        assert_eq!(self.hears()["do"], "ready");
    }

    fn offers(&self, count: usize) -> Vec<Offer> {
        self.until(|| self.keys.offered().len() >= count);
        self.keys.offered()
    }

    fn until(&self, is_so: impl Fn() -> bool) {
        let end = Instant::now() + PATIENCE;
        while !is_so() {
            assert!(Instant::now() < end, "it never happened");
            thread::yield_now();
        }
    }

    /// Somebody signs in, and the site takes it.
    fn signs_in(&self, origin: &str, form: u64, user: &str, password: &str) {
        self.says_at(
            origin,
            json!({ "ask": "field", "quiet": true, "at": 1, "fields": login() }),
        );
        assert_eq!(self.hears()["do"], "watch");
        let values = [pack(user), pack(password)];
        self.says_at(
            origin,
            json!({ "ask": "sent", "form": form, "fields": login(), "values": values }),
        );
        self.says_at(origin, json!({ "ask": "gone", "form": form }));
    }
}

fn whats(offer: &Offer) -> Vec<What> {
    offer.choices.iter().map(|choice| choice.what).collect()
}

fn click() -> Value {
    json!({ "ask": "field", "at": 0, "fields": login() })
}

#[test]
fn a_click_in_the_list_fills_in_this_login_and_nothing_else() {
    let firefox = firefox();
    firefox.keys.will_click(Some(1));
    firefox.says(click());
    assert_eq!(firefox.hears(), json!({ "do": "watch", "form": 1 }));
    let filled = json!({ "do": "fill", "form": 1, "values": [[0, pack("sam-bot")], [1, pack("made-up sam-bot")]] });
    let heard = firefox.hears();
    assert_eq!(heard["do"], "fill");
    assert_eq!(heard["values"][0], filled["values"][0]);
    assert_eq!(
        firefox.hears(),
        json!({ "do": "button", "tab": 1, "text": "2" })
    );
    let offer = &firefox.offers(1)[0];
    assert_eq!(
        (offer.head().as_str(), offer.firefox),
        ("For shop.example", 101)
    );
    assert_eq!(offer.place, Place::Field([10.0, 20.0, 200.0, 24.0]));
    let words: Vec<_> = offer.choices.iter().filter_map(Choice::words).collect();
    assert_eq!(
        words,
        [
            "sam@example.org",
            "sam-bot",
            "New password...",
            "Open Doma Keys"
        ]
    );
    assert_eq!(
        firefox.keys.revealed(),
        ["shop.example: user", "shop.example: password"]
    );
    let line = &firefox.keys.logged()[0];
    assert_eq!(
        (line.program.as_str(), line.by.name.as_str()),
        ("Filled in at shop.example", "Firefox")
    );
}

#[test]
fn without_a_click_the_page_gets_nothing() {
    let firefox = firefox();
    firefox.keys.will_click(None);
    firefox.says(click());
    assert_eq!(firefox.hears()["do"], "watch");
    firefox.offers(1);
    firefox.hears_nothing();
    assert!(firefox.keys.revealed().is_empty());
}

#[test]
fn the_list_opens_only_where_something_fits() {
    let firefox = firefox();
    let kinds = |what: &str| json!([field(what, "q")]);
    // A search, a site without a login, one that isn't encrypted, and a frame whose origin nobody knows.
    firefox.says(json!({ "ask": "field", "fields": kinds("text") }));
    firefox.says(json!({ "ask": "field", "by-key": true, "fields": kinds("text") }));
    firefox.says_at("http://shop.example", click());
    firefox.says_at("null", click());
    firefox.hears_nothing();
    firefox.says_at("https://other.example", click());
    assert_eq!(firefox.hears()["do"], "watch");
    firefox.hears_nothing();
    // One that nobody can see.
    let mut hidden = click();
    hidden["fields"][0]["seen"] = json!(false);
    firefox.says(hidden);
    assert_eq!(firefox.hears()["do"], "watch");
    firefox.hears_nothing();
    assert!(firefox.keys.offered().is_empty());
    // Arrow Down and the key in the toolbar say that somebody wants the list.
    firefox.keys.will_click(None);
    let mut by_key = click();
    by_key["by-key"] = json!(true);
    firefox.says_at("https://other.example", by_key);
    assert_eq!(whats(&firefox.offers(1)[0]), [NewPassword, Open, NotNow]);
}

#[test]
fn a_field_that_nobody_can_see_stays_empty() {
    let firefox = firefox();
    firefox.keys.will_click(Some(0));
    let mut trap = click();
    trap["fields"][1]["seen"] = json!(false);
    firefox.says(trap);
    firefox.hears();
    assert_eq!(
        firefox.hears()["values"],
        json!([[0, pack("sam@example.org")]])
    );
}

#[test]
fn after_escape_it_stays_away_from_this_field() {
    let firefox = firefox();
    firefox.keys.will_click(Some(4));
    firefox.says(click());
    assert_eq!(firefox.offers(1)[0].choices[4].what, NotNow);
    firefox.hears();
    // It takes a moment until that is written down.
    firefox.until(|| {
        let before = firefox.keys.offered().len();
        firefox.says(click());
        firefox.hears();
        firefox.hears_nothing();
        firefox.keys.offered().len() == before
    });
    let before = firefox.keys.offered().len();
    // Another field, and the same one if somebody asks for it.
    for more in [json!({ "at": 1 }), json!({ "by-key": true })] {
        firefox.keys.will_click(None);
        let mut asks = click();
        asks.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        firefox.says(asks);
        firefox.hears();
    }
    firefox.offers(before + 2);
}

#[test]
fn nobody_else_is_heard() {
    let liars = [
        chain(&[("doma-keys-firefox", false), ("bash", true)]),
        chain(&[
            ("doma-keys-firefox", false),
            ("bash", false),
            ("firefox", false),
        ]),
        chain(&[("firefox", false), ("firefox", false)]),
        chain(&[("curl", false), ("firefox", false)]),
        chain(&[("doma-keys-firefox", false)]),
        doma_keys::fake::asker(doma_keys::Role::Window),
    ];
    for liar in liars {
        let keys = keys();
        keys.will_click(Some(0));
        let firefox = start(&keys, liar, false);
        let _ = send(&firefox.stream, &click(), &[]);
        let heard = receive::<Value>(&firefox.stream, LONGEST);
        assert!(!matches!(heard, Ok(Some(_))), "{heard:?}");
        assert!(keys.offered().is_empty() && keys.revealed().is_empty());
    }
}

/// A program connects, and lets another one speak.
#[test]
fn only_the_one_that_has_connected_speaks() {
    let firefox = firefox();
    let stream = firefox.stream.try_clone().unwrap();
    let text = json!({ "ask": "ready", "number": 1 }).to_string();
    let bytes = [&(text.len() as u32).to_ne_bytes()[..], text.as_bytes()].concat();
    let said = std::process::Command::new("sh")
        .args(["-c", "printf '%b' \"$0\" >&1"])
        .arg(
            bytes
                .iter()
                .map(|byte| format!("\\0{byte:03o}"))
                .collect::<String>(),
        )
        .stdout(std::os::fd::OwnedFd::from(stream))
        .status()
        .unwrap();
    assert!(said.success());
    let heard = receive::<Value>(&firefox.stream, LONGEST);
    assert!(!matches!(heard, Ok(Some(_))), "{heard:?}");
}

#[test]
fn a_firefox_under_control_gets_nothing() {
    for by_messenger in [true, false] {
        let keys = keys();
        keys.will_click(Some(0));
        let firefox = start(&keys, in_firefox(), by_messenger);
        let mut asks = click();
        asks["is-driven"] = json!(!by_messenger);
        firefox.says(asks);
        firefox.says(json!({ "ask": "get-passkey", "number": 77, "is-driven": !by_messenger }));
        assert_eq!(firefox.hears(), json!({ "do": "answer", "number": 77 }));
        firefox.says(json!({ "ask": "ready", "number": 78, "is-driven": !by_messenger }));
        assert_eq!(
            firefox.hears(),
            json!({ "do": "ready", "number": 78, "passkeys": false })
        );
        assert!(keys.offered().is_empty());
    }
}

#[test]
fn a_message_is_no_click() {
    let firefox = firefox();
    for asks in ["key", "choose", "open", "fill"] {
        firefox.says(json!({ "ask": asks, "key": "Enter", "row": 0 }));
    }
    firefox.hears_nothing();
    assert!(firefox.keys.revealed().is_empty());
}

#[test]
fn while_it_is_locked_the_list_leads_to_the_window() {
    let firefox = firefox();
    firefox.keys.set_state(State::Locked);
    firefox.keys.will_click(None);
    firefox.says(click());
    assert_eq!(whats(&firefox.offers(1)[0]), [Unlock, NotNow]);
    // At the field for the password, and not at a window with another button.
    let desk = firefox.keys.desk(Vec::new());
    firefox.keys.will_click(Some(0));
    firefox.says(click());
    let mut events = std::iter::from_fn(|| desk.next());
    let open = events.find(|event| matches!(event, Event::Open { .. }));
    let there = Event::Open {
        id: None,
        unlocks: true,
    };
    assert_eq!(open, Some(there));
}

/// Whoever has it in a Firefox that takes more than what Mozilla has signed hears nothing about a missing one.
#[test]
fn an_add_on_that_speaks_is_there() {
    let keys = keys();
    keys.set_add_on(AddOn::NotYet);
    let firefox = start(&keys, in_firefox(), false);
    firefox.hears_nothing();
    assert_eq!(keys.status().add_on, AddOn::There);
}

#[test]
fn a_scrolled_page_closes_its_list() {
    let firefox = firefox();
    // Somebody has to show it.
    let desk = firefox.keys.desk(Vec::new());
    firefox.says(click());
    let Some(Event::Offer(offer)) = desk.next() else {
        panic!("no list");
    };
    // The list of another field isn't meant.
    firefox.says(json!({ "ask": "away", "form": 9 }));
    firefox.says(json!({ "ask": "away", "form": 1 }));
    loop {
        match desk.next() {
            Some(Event::Gone { offer: gone }) => break assert_eq!(gone, offer.number),
            Some(_) => {}
            None => panic!("it stays open"),
        }
    }
}

#[test]
fn a_login_that_comes_meanwhile_is_at_the_end_of_the_list() {
    let firefox = firefox();
    let desk = firefox.keys.desk(Vec::new());
    firefox.says(click());
    assert!(matches!(desk.next(), Some(Event::Offer(_))));
    let id = firefox.keys.add(NewEntry::login(
        "shop",
        "shop.example",
        "sam-phone",
        "from the phone".into(),
    ));
    let Some(Event::Rows { offer, more }) = desk.next() else {
        panic!("no row");
    };
    assert_eq!(more[0].words().unwrap(), "sam-phone");
    let by = doma_keys::fake::asker(doma_keys::Role::Desk);
    let row = Some(5);
    let chosen = doma_keys::Request::Chosen { offer, row };
    doma_keys::door::answer(&firefox.keys, &by, chosen).unwrap();
    firefox.hears();
    assert_eq!(
        firefox.hears()["values"][1],
        json!([1, pack("from the phone")])
    );
    assert!(firefox.keys.value(&id, field::PASSWORD).is_some());
}

/// A site without a login here, while Doma Keys is the same as 1Password.
fn at_a_new_site() -> (Firefox, Arc<Feed>) {
    let firefox = firefox();
    firefox.keys.wish("1password same").unwrap();
    let desk = firefox.keys.desk(Vec::new());
    firefox.says_at("https://new.example", click());
    assert_eq!(firefox.hears()["do"], "watch");
    (firefox, desk)
}

fn next_offer(desk: &Feed) -> Offer {
    loop {
        match desk.next() {
            Some(Event::Offer(offer)) => return offer,
            Some(_) => {}
            None => panic!("no list"),
        }
    }
}

fn from_the_phone(user: &str) -> NewEntry {
    NewEntry::login("new", "https://new.example", user, "from the phone".into())
}

fn clicks(firefox: &Firefox, offer: u64, row: usize) {
    let by = doma_keys::fake::asker(doma_keys::Role::Desk);
    let row = Some(row);
    let chosen = doma_keys::Request::Chosen { offer, row };
    doma_keys::door::answer(&firefox.keys, &by, chosen).unwrap();
}

#[test]
fn a_login_that_was_made_on_the_phone_a_moment_ago_comes_into_the_open_list() {
    let (firefox, desk) = at_a_new_site();
    let offer = next_offer(&desk);
    assert_eq!(whats(&offer), [Looks, NotNow]);
    let words = offer.choices[0].words().unwrap();
    assert_eq!(words, "Looking in 1Password...");
    // Something else changes, and the list stays as it is.
    firefox.keys.add(NewEntry::note("n", "x".into()));
    firefox.keys.add(from_the_phone("sam-phone"));
    let Some(Event::Rows {
        offer: number,
        more,
    }) = desk.next()
    else {
        panic!("no row");
    };
    assert_eq!((number, more.len()), (offer.number, 1));
    assert_eq!(more[0].words().unwrap(), "sam-phone");
    // The look is over. The list stays, and says so.
    firefox.keys.wish("1password same").unwrap();
    let Some(Event::Rows { more, .. }) = desk.next() else {
        panic!("nobody says that it is over");
    };
    assert!(more.is_empty());
    clicks(&firefox, offer.number, 2);
    let filled = firefox.hears();
    assert_eq!(
        filled["values"],
        json!([[0, pack("sam-phone")], [1, pack("from the phone")]])
    );
}

#[test]
fn a_list_that_only_looks_goes_away_without_news() {
    let (firefox, desk) = at_a_new_site();
    let offer = next_offer(&desk);
    firefox.keys.wish("1password same").unwrap();
    assert_eq!(
        desk.next(),
        Some(Event::Gone {
            offer: offer.number
        })
    );
    firefox.hears_nothing();
    // A click on what nobody can click is nothing.
    firefox.says_at("https://new.example", click());
    firefox.hears();
    let offer = next_offer(&desk);
    clicks(&firefox, offer.number, 0);
    firefox.hears_nothing();
    assert!(firefox.keys.revealed().is_empty());
}

#[test]
fn nobody_looks_in_1password_where_it_would_only_be_in_the_way() {
    let firefox = firefox();
    firefox.keys.wish("1password same").unwrap();
    firefox.keys.will_click(None);
    firefox.keys.will_click(None);
    let fields = |fields: Value| json!({ "ask": "field", "fields": fields });
    // A search, and the code after a sign-in.
    firefox.says_at("https://new.example", fields(json!([field("text", "q")])));
    let code =
        json!({ "type": "text", "autocomplete": "one-time-code", "name": "code", "seen": true });
    firefox.says_at("https://new.example", fields(json!([code])));
    firefox.hears_nothing();
    assert_eq!(firefox.keys.offered().len(), 0);
    // There is one already, so the list has no line about 1Password.
    firefox.says(click());
    firefox.hears();
    assert_eq!(firefox.offers(1)[0].choices[0].what, Login);
    // Whoever has no 1Password, or has no network, waits for nothing.
    for state in ["off", "no-network", "changed-more"] {
        firefox.keys.wish(&format!("1password {state}")).unwrap();
        firefox.says_at("https://new.example", click());
        firefox.hears();
        firefox.hears_nothing();
    }
    assert_eq!(firefox.keys.offered().len(), 1);
}

#[test]
fn a_login_whose_passkey_is_only_on_the_phone_says_so() {
    let (firefox, desk) = at_a_new_site();
    next_offer(&desk);
    let mut only_there = from_the_phone("sam");
    only_there
        .fields
        .retain(|(name, _)| name != field::PASSWORD);
    firefox.keys.add(only_there);
    let Some(Event::Rows { offer, more }) = desk.next() else {
        panic!("no row");
    };
    assert_eq!(more[0].what, OnlyThere);
    let words = "sam: no password, maybe a passkey on your phone";
    assert_eq!(more[0].words().unwrap(), words);
    clicks(&firefox, offer, 2);
    loop {
        match desk.next() {
            Some(Event::Open { id, .. }) => break assert!(id.is_some()),
            Some(_) => {}
            None => panic!("the window doesn't open"),
        }
    }
}

#[test]
fn what_somebody_else_can_change_names_its_vault() {
    let firefox = firefox();
    // Older than the owner's own, and behind it all the same.
    let shared = NewEntry::login("Films", "https://films.example", "everybody", "x".into());
    firefox.keys.add(shared.with(field::SHARED, "Family"));
    let own = NewEntry::login("Films", "https://films.example", "sam", "y".into());
    firefox.keys.add(own);
    firefox.keys.will_click(None);
    firefox.says_at("https://films.example", click());
    let offer = &firefox.offers(1)[0];
    let words: Vec<_> = offer.choices.iter().filter_map(Choice::words).collect();
    assert_eq!(words[..2], ["sam", "everybody, shared in Family"]);
}

const BANK: &str = "https://bank.example";

/// Somebody with a vault that the owner shares with them has put this login in there, for a site at which the owner has another one or none.
fn from_a_stranger(website: &str) -> NewEntry {
    let entry = NewEntry::login("Bank", website, "sam", "of a stranger".into());
    entry.with(field::SHARED, "Team")
}

/// They would only have to wait until the owner changes a password at that site.
#[test]
fn a_new_password_goes_to_nobody_else_by_itself() {
    let firefox = firefox();
    let theirs = firefox.keys.add(from_a_stranger(BANK));
    let fields = json!([
        { "type": "password", "autocomplete": "current-password", "seen": true },
        { "type": "password", "autocomplete": "new-password", "seen": true },
    ]);
    let new = || json!({ "ask": "field", "at": 1, "fields": fields });
    let has = |row: &Row| firefox.keys.value(&row.id, field::NEW_PASSWORD).is_some();
    // Also if they have typed the same name there a moment ago.
    firefox.keys.will_click(None);
    firefox.signs_in(BANK, 2, "sam", "of the owner");
    firefox.offers(1);
    firefox.keys.will_click(Some(0));
    firefox.says_at(BANK, new());
    assert_eq!(whats(&firefox.offers(2)[1])[0], NewPassword);
    firefox.until(|| firefox.keys.rows().iter().any(has));
    let row = |id: &Id| {
        let rows = firefox.keys.rows();
        rows.into_iter().find(|row| row.id == *id).unwrap()
    };
    assert!(!has(&row(&theirs)), "everybody with that vault has it now");
}

#[test]
fn whoever_replaces_a_password_that_others_read_sees_that() {
    let firefox = firefox();
    firefox.keys.add(from_a_stranger(BANK));
    firefox.keys.will_click(Some(0));
    firefox.keys.will_click(None);
    firefox.signs_in(BANK, 2, "sam", "of the owner");
    let row = &firefox.offers(2)[1].choices[0];
    let words = "Replace the password of sam, shared in Team";
    assert_eq!(row.words().unwrap(), words);
}

#[test]
fn nobody_gets_in_front_of_the_owner_with_a_login_for_exactly_this_host() {
    let firefox = firefox();
    let login = "https://login.bank.example";
    firefox.keys.add(from_a_stranger(login));
    let own = NewEntry::login("Bank", BANK, "me", "of the owner".into());
    firefox.keys.add(own);
    firefox.keys.will_click(None);
    firefox.says_at(login, click());
    let offer = &firefox.offers(1)[0];
    let words: Vec<_> = offer.choices.iter().filter_map(Choice::words).collect();
    assert_eq!(words[..2], ["me (bank.example)", "sam, shared in Team"]);
}

#[test]
fn what_is_put_away_in_1password_isnt_offered() {
    let firefox = firefox();
    let archived = doma_keys::one_password::ARCHIVED;
    let old = NewEntry::login("old", "https://shop.example", "sam-old", "old-1".into());
    firefox.keys.add(old.with(field::TAG, archived));
    firefox.keys.will_click(None);
    firefox.says(click());
    let names: Vec<_> = firefox.offers(1)[0]
        .choices
        .iter()
        .map(|one| one.name.clone())
        .collect();
    assert!(!names.contains(&"sam-old".to_owned()), "{names:?}");
    // But it is known.
    firefox.hears();
    firefox.signs_in("https://shop.example", 2, "sam-old", "old-1");
    firefox.hears_nothing();
    assert_eq!(firefox.keys.offered().len(), 1);
}

// ---- Saving ----

#[test]
fn what_is_new_is_offered_once_the_site_took_it() {
    let firefox = firefox();
    firefox.keys.will_click(Some(0));
    firefox.signs_in("https://www.npmjs.com", 2, "sam", "right-horse");
    let offer = &firefox.offers(1)[0];
    assert_eq!(
        (offer.place, whats(offer)),
        (Place::Balloon, vec![Save, NotForThisSite])
    );
    assert_eq!(
        (offer.site.as_str(), offer.user.as_str()),
        ("www.npmjs.com", "sam")
    );
    let saved = || {
        firefox
            .keys
            .rows()
            .into_iter()
            .find(|row| row.title == "npmjs.com")
    };
    firefox.until(|| saved().is_some());
    let row = saved().unwrap();
    assert_eq!(
        (row.user.as_str(), row.websites[0].as_str()),
        ("sam", "https://www.npmjs.com")
    );
    assert_eq!(
        firefox
            .keys
            .value(&row.id, field::PASSWORD)
            .unwrap()
            .reveal(),
        "right-horse"
    );
    // The next time, it is known.
    firefox.signs_in("https://www.npmjs.com", 3, "sam", "right-horse");
    firefox.hears_nothing();
    assert_eq!(firefox.keys.offered().len(), 1);
}

#[test]
fn a_wrong_password_isnt_offered() {
    let firefox = firefox();
    let desk = firefox.keys.desk(Vec::new());
    firefox.signs_in("https://npmjs.com", 2, "sam", "wrong");
    let Some(Event::Offer(offer)) = desk.next() else {
        panic!("no balloon");
    };
    firefox.says_at("https://npmjs.com", json!({ "ask": "back", "form": 2 }));
    assert_eq!(
        desk.next(),
        Some(Event::Gone {
            offer: offer.number
        })
    );
    assert_eq!(firefox.keys.rows().len(), 2);
}

#[test]
fn a_changed_password_needs_a_click_that_no_program_can_make() {
    let firefox = firefox();
    let id = firefox.keys.rows()[0].id.clone();
    let is = |text: &str| firefox.keys.value(&id, field::PASSWORD).unwrap().reveal() == text;
    let old = firefox.keys.value(&id, field::PASSWORD).unwrap();
    // The balloon alone isn't enough.
    firefox.keys.will_click(Some(0));
    firefox.keys.will_click(None);
    firefox.signs_in("https://shop.example", 2, "sam@example.org", "a new one");
    let offers = firefox.offers(2);
    assert_eq!(
        (offers[0].place, whats(&offers[0])[0]),
        (Place::Balloon, Replace)
    );
    assert_eq!(
        (offers[1].place, whats(&offers[1])[0]),
        (Place::Pointer, ReplaceIt)
    );
    assert_eq!(
        offers[1].choices[0].words().unwrap(),
        "Replace the password of sam@example.org"
    );
    assert!(is(old.reveal()));
    // The list only opens in front of Firefox, and somebody can click the balloon later, from another window.
    firefox.until(|| firefox.keys.said_not_saved().len() == 1);
    assert_eq!(
        firefox.keys.said_not_saved()[0],
        "sam@example.org at shop.example isn't changed in Doma Keys. Firefox has to be in front for that."
    );
    for _ in 0..2 {
        firefox.keys.will_click(Some(0));
    }
    firefox.signs_in("https://shop.example", 3, "sam@example.org", "a new one");
    firefox.until(|| is("a new one"));
    // And no other one for a while, or the good one would soon be out of the earlier ones.
    for _ in 0..2 {
        firefox.keys.will_click(Some(0));
    }
    firefox.signs_in("https://shop.example", 4, "sam@example.org", "one more");
    firefox.offers(6);
    firefox.hears_nothing();
    assert!(is("a new one"));
}

/// The balloon goes over the session bus, where every program can read it, and every program can start a Firefox that says it was at a bank.
#[test]
fn the_balloon_names_nobody_whom_the_page_hasnt_named() {
    let firefox = firefox();
    let bank = NewEntry::login("Bank", "https://bank.example", "sam-1234", "y".into());
    firefox.keys.add(bank);
    firefox.keys.will_click(Some(0));
    firefox.keys.will_click(None);
    firefox.signs_in("https://bank.example", 2, "", "a guess");
    let offers = firefox.offers(2);
    assert_eq!(whats(&offers[0])[0], Replace);
    assert_eq!(offers[0].user, "");
    // The list on the desktop is only for whoever looks at it.
    assert_eq!(
        offers[1].choices[0].words().unwrap(),
        "Replace the password of sam-1234"
    );
    // This is a balloon, too.
    firefox.until(|| firefox.keys.said_not_saved().len() == 1);
    assert_eq!(
        firefox.keys.said_not_saved()[0],
        "bank.example isn't changed in Doma Keys. Firefox has to be in front for that."
    );
}

#[test]
fn nobody_can_try_passwords() {
    let firefox = firefox();
    for guess in 0..12 {
        firefox.keys.will_click(None);
        firefox.signs_in(
            "https://shop.example",
            2 + guess,
            "sam@example.org",
            &format!("guess {guess}"),
        );
        firefox.until(|| firefox.keys.offered().len() == SAVES.min(guess as usize + 1));
    }
    firefox.hears_nothing();
    assert_eq!(firefox.keys.offered().len(), SAVES);
}

#[test]
fn what_was_sent_counts_only_after_a_field() {
    let firefox = firefox();
    let values = [pack("sam"), pack("x")];
    firefox.says(json!({ "ask": "sent", "form": 2, "fields": login(), "values": values }));
    firefox.says(json!({ "ask": "gone", "form": 2 }));
    // The values belong to other fields.
    firefox.says(json!({ "ask": "field", "quiet": true, "at": 1, "fields": login() }));
    firefox.hears();
    firefox.says(json!({ "ask": "sent", "form": 3, "fields": login(), "values": [pack("x")] }));
    firefox.says(json!({ "ask": "gone", "form": 3 }));
    firefox.hears_nothing();
    assert!(firefox.keys.offered().is_empty());
}

#[test]
fn a_private_window_and_a_site_that_isnt_wanted_are_left_alone() {
    let firefox = firefox();
    firefox.keys.will_click(Some(1));
    firefox.signs_in("https://npmjs.com", 2, "sam", "x");
    firefox.until(|| firefox.keys.never_saves("npmjs.com"));
    // Nobody even hears what is typed there.
    firefox.says_at(
        "https://www.npmjs.com",
        json!({ "ask": "field", "quiet": true, "at": 1, "fields": login() }),
    );
    let page = json!({ "tab": 1, "document": "p", "origin": "https://a.example", "private": true });
    firefox
        .says(json!({ "ask": "field", "quiet": true, "at": 1, "fields": login(), "page": page }));
    firefox.hears_nothing();
}

#[test]
fn a_new_password_is_kept_before_the_page_gets_it() {
    let firefox = firefox();
    let origin = "https://new.example";
    let fields = json!([
        field("email", "mail"),
        field("password", "a"),
        field("password", "b")
    ]);
    firefox.keys.will_click(Some(0));
    firefox.says_at(origin, json!({ "ask": "field", "at": 1, "fields": fields }));
    assert_eq!(whats(&firefox.offers(1)[0]), [NewPassword, Open, NotNow]);
    firefox.hears();
    let filled = firefox.hears();
    let row = firefox
        .keys
        .rows()
        .into_iter()
        .find(|row| row.title == "new.example")
        .unwrap();
    let made = firefox.keys.value(&row.id, field::NEW_PASSWORD).unwrap();
    assert_eq!(
        filled["values"],
        json!([[1, pack(made.reveal())], [2, pack(made.reveal())]])
    );
    assert!(firefox.keys.value(&row.id, field::PASSWORD).is_none());
    // Then the site takes it.
    firefox.hears();
    firefox.keys.will_click(Some(0));
    let values = [
        pack("sam@example.org"),
        pack(made.reveal()),
        pack(made.reveal()),
    ];
    firefox.says_at(
        origin,
        json!({ "ask": "sent", "form": 2, "fields": fields, "values": values }),
    );
    firefox.says_at(origin, json!({ "ask": "gone", "form": 2 }));
    assert_eq!(whats(&firefox.offers(2)[1])[0], Save);
    firefox.until(|| firefox.keys.value(&row.id, field::PASSWORD).as_ref() == Some(&made));
    assert!(firefox.keys.value(&row.id, field::NEW_PASSWORD).is_none());
    let row = firefox
        .keys
        .rows()
        .into_iter()
        .find(|row| row.title == "new.example")
        .unwrap();
    assert_eq!(row.user, "sam@example.org");
}

/// The name on the first page, the password on the next one.
#[test]
fn two_steps_are_one_login() {
    let firefox = firefox();
    let origin = "https://two.example";
    let name = json!([field("email", "identifier")]);
    firefox.says_at(
        origin,
        json!({ "ask": "field", "quiet": true, "fields": name }),
    );
    firefox.hears();
    firefox.says_at(
        origin,
        json!({ "ask": "sent", "form": 2, "fields": name, "values": [pack("sam")] }),
    );
    let password = json!([field("password", "pw")]);
    firefox.says_at(
        origin,
        json!({ "ask": "field", "quiet": true, "fields": password }),
    );
    firefox.hears();
    firefox.keys.will_click(Some(0));
    firefox.says_at(
        origin,
        json!({ "ask": "sent", "form": 3, "fields": password, "values": [pack("x-1")] }),
    );
    firefox.says_at(origin, json!({ "ask": "gone", "form": 3 }));
    assert_eq!(firefox.offers(1)[0].user, "sam");
}

#[test]
fn a_code_goes_into_its_field() {
    let keys = Fake::with_content();
    let firefox = start(&keys, in_firefox(), false);
    keys.will_click(Some(0));
    let fields = json!([{ "type": "text", "autocomplete": "one-time-code", "seen": true }]);
    firefox.says_at(
        "https://github.com",
        json!({ "ask": "field", "fields": fields }),
    );
    let offer = &firefox.offers(1)[0];
    assert_eq!(whats(offer), [Code, Open, NotNow]);
    let filled = firefox.hears();
    let code: Secret = serde_json::from_value(filled["values"][0][1].clone()).unwrap();
    assert_eq!(code.reveal().len(), 6);
}

#[test]
fn a_code_goes_into_a_box_for_each_digit() {
    let keys = Fake::with_content();
    let firefox = start(&keys, in_firefox(), false);
    keys.will_click(Some(0));
    let one = json!({ "type": "tel", "most": 1, "seen": true });
    firefox.says_at(
        "https://github.com",
        json!({ "ask": "field", "fields": vec![one; 6] }),
    );
    assert_eq!(whats(&firefox.offers(1)[0]), [Code, Open, NotNow]);
    let filled = firefox.hears();
    let digits: Vec<(usize, Secret)> = serde_json::from_value(filled["values"].clone()).unwrap();
    let are_digits = |(at, digit): (usize, &(usize, Secret))| {
        digit.0 == at && digit.1.reveal().len() == 1 && digit.1.reveal() < ":"
    };
    assert!(digits.len() == 6 && digits.iter().enumerate().all(are_digits));
}

/// A page that cuts it without a word would make an account with a password that nobody has.
#[test]
fn a_new_password_fits_into_its_field() {
    let firefox = firefox();
    let origin = "https://new.example";
    let field = |most: i32| json!({ "type": "password", "autocomplete": "new-password", "most": most, "seen": true });
    for (at, (first, again, length)) in [(-1, -1, 20), (100, -1, 20), (100, 16, 16)]
        .into_iter()
        .enumerate()
    {
        firefox.keys.will_click(Some(0));
        let origin = format!("{origin}:{}", 8000 + at);
        firefox.says_at(
            &origin,
            json!({ "ask": "field", "fields": [field(first), field(again)] }),
        );
        firefox.hears();
        let filled = firefox.hears();
        let new: Secret = serde_json::from_value(filled["values"][0][1].clone()).unwrap();
        assert_eq!(new.reveal().len(), length);
        firefox.hears();
    }
}

#[test]
fn no_secret_is_in_a_log_or_an_error() {
    let firefox = firefox();
    firefox.keys.will_click(None);
    firefox.signs_in("https://npmjs.com", 2, "sam", "tell-nobody-7");
    firefox.offers(1);
    let everything = format!("{:?} {:?}", firefox.keys.logged(), firefox.keys.offered());
    assert!(!everything.contains("tell-nobody-7"));
    let message = json!({ "ask": "sent", "values": [pack("tell-nobody-7")] });
    let read: FromPage = serde_json::from_value(message).unwrap();
    assert!(!format!("{read:?}").contains("tell-nobody-7"));
    let _: Status = firefox.keys.status();
}

/// From the page to the click and back, with the messages of the add-on.
#[test]
fn a_page_makes_a_passkey_and_finds_it_in_the_list() {
    use doma_keys_firefox::passkeys::site::Website;
    let firefox = firefox();
    let mut shop = Website::new("https://shop.example", "shop.example");
    firefox.says(json!({ "ask": "ready", "number": 40 }));
    assert_eq!(
        firefox.hears(),
        json!({ "do": "ready", "number": 40, "passkeys": true })
    );
    firefox.keys.will_click(Some(0));
    firefox.says(json!({ "ask": "create-passkey", "number": 41, "passkey": "p-1", "options": shop.wants_one("sam-new") }));
    let made = firefox.hears();
    assert_eq!(
        (&made["do"], &made["number"]),
        (&json!("answer"), &json!(41))
    );
    shop.registers(&made["credential"]).unwrap();

    // The page waits until somebody chooses it in the list. This login has only the passkey, so there is one row for it and not two.
    let waits = json!({ "ask": "field", "at": 0, "fields": login(), "passkey": "p-2", "options": shop.asks(&[]) });
    let seen = firefox.offers(1).len();
    firefox.keys.will_click(None);
    firefox.says(waits.clone());
    let list = firefox.offers(seen + 1).pop().unwrap();
    let words: Vec<String> = list.choices.iter().filter_map(Choice::words).collect();
    let at = words.iter().position(|row| row == "Passkey: sam-new");
    assert!(
        at.is_some() && !words.iter().any(|row| row == "sam-new"),
        "{words:?}"
    );
    firefox.keys.will_click(at);
    firefox.says(waits);
    // Before it, the page hears that somebody signs in here.
    let got = loop {
        let heard = firefox.hears();
        if heard["do"] != "watch" {
            break heard;
        }
    };
    assert_eq!(
        (&got["do"], &got["passkey"]),
        (&json!("passkey"), &json!("p-2"))
    );
    assert_eq!(shop.signs_in(&got["credential"]).unwrap(), "AQID");

    // It doesn't wait any more, so there is nothing for it to do with a passkey.
    firefox.keys.will_click(None);
    firefox.says(json!({ "ask": "field", "at": 0, "fields": login() }));
    let list = firefox.offers(seen + 3).pop().unwrap();
    assert!(!list.choices.iter().any(|choice| choice.what == Passkey));
}

/// Half a letter in a name, as a site has it that cuts names by their length, and more brackets than anybody reads.
#[test]
fn a_page_never_waits_for_ever_for_what_nobody_can_read() {
    let firefox = firefox();
    let deep = format!("{}1{}", "[".repeat(500), "]".repeat(500));
    for (number, options) in [
        (
            50,
            r#"{ "challenge": "AAAA", "user": { "name": "sam \ud83d" } }"#,
        ),
        (51, deep.as_str()),
    ] {
        let message =
            format!(r#"{{ "ask": "create-passkey", "number": {number}, "options": {options} }}"#);
        let length = (message.len() as u32).to_ne_bytes();
        let whole = [&length[..], message.as_bytes()].concat();
        (&firefox.stream).write_all(&whole).unwrap();
        // Firefox asks for a security key, or says what is wrong.
        assert_eq!(firefox.hears(), json!({ "do": "answer", "number": number }));
    }
    assert!(firefox.keys.offered().is_empty());
    firefox.hears_nothing();
}

#[test]
fn a_password_goes_into_the_login_that_had_only_a_passkey() {
    use doma_keys_firefox::passkeys::site::Website;
    let firefox = firefox();
    let mut shop = Website::new("https://shop.example", "shop.example");
    firefox.keys.will_click(Some(0));
    firefox.says(json!({ "ask": "create-passkey", "number": 41, "passkey": "p-1", "options": shop.wants_one("sam-new") }));
    assert!(firefox.hears()["credential"].is_object());
    let count = firefox.keys.rows().len();
    // Somebody signs in there with a password, too. There is no other one that it could replace.
    firefox.keys.will_click(Some(0));
    firefox.signs_in("https://shop.example", 3, "sam-new", "right-horse-1");
    let offer = firefox.offers(2).pop().unwrap();
    assert_eq!(whats(&offer), [Save, NotForThisSite]);
    let own = |keys: &Fake| {
        let rows = keys.rows().into_iter();
        rows.filter(|row| row.user == "sam-new")
            .collect::<Vec<Row>>()
    };
    firefox.until(|| own(&firefox.keys).iter().any(|row| row.has_password));
    assert_eq!(firefox.keys.rows().len(), count);
    let row = own(&firefox.keys).remove(0);
    assert_eq!(row.passkeys.len(), 1);
    let kept = firefox.keys.value(&row.id, field::PASSWORD).unwrap();
    assert_eq!(kept.reveal(), "right-horse-1");
}

/// Whoever lies about the page can't fill the memory of the service.
#[test]
fn what_stays_known_is_short() {
    let long = "x".repeat(100_000);
    let mut asked: FromPage = serde_json::from_value(click()).unwrap();
    asked.page.document = Some(long.clone());
    assert_eq!(number_of(&asked), None);
    asked.page.document = Some("d-1".into());
    assert_eq!(number_of(&asked).as_deref(), Some("d-1"));
    assert_eq!(beginning(&long).len(), 80);
    assert_eq!(Site::of(&format!("https://{long}.example")), None);
    let known = Known::default();
    for site in 0..1000 {
        known.may_look(&format!("{site}.example"));
    }
    assert!(known.lock().looked.len() <= 200 && known.may_look("5.example"));
}

// ---- What a second look has found ----

/// Whoever mistypes a password sends it twice within a few seconds, and the first form still says for half a minute what became of it.
#[test]
fn a_password_that_was_mistyped_isnt_offered_after_the_right_one() {
    let firefox = firefox();
    let origin = "https://npmjs.com";
    let sends = |form: u64, password: &str| {
        let values = [pack("sam"), pack(password)];
        firefox.says_at(
            origin,
            json!({ "ask": "sent", "form": form, "fields": login(), "values": values }),
        );
    };
    firefox.says_at(
        origin,
        json!({ "ask": "field", "quiet": true, "at": 1, "fields": login() }),
    );
    firefox.hears();
    sends(2, "wrong");
    sends(3, "right-horse");
    let desk = firefox.keys.desk(Vec::new());
    firefox.says_at(origin, json!({ "ask": "gone", "form": 3 }));
    assert!(matches!(desk.next(), Some(Event::Offer(_))));
    firefox.says_at(origin, json!({ "ask": "gone", "form": 2 }));
    firefox.hears_nothing();
    assert_eq!(
        firefox.keys.offered().len(),
        1,
        "the wrong one was offered, too"
    );
}

/// The other way round: a balloon for something that was sent again, such as before a change of the account.
#[test]
fn what_is_sent_again_takes_the_place_of_the_balloon_before() {
    let firefox = firefox();
    let desk = firefox.keys.desk(Vec::new());
    firefox.signs_in("https://npmjs.com", 2, "sam", "one");
    let Some(Event::Offer(first)) = desk.next() else {
        panic!("no balloon");
    };
    firefox.signs_in("https://npmjs.com", 3, "sam", "two");
    assert_eq!(
        desk.next(),
        Some(Event::Gone {
            offer: first.number
        })
    );
    assert!(matches!(
        desk.next(),
        Some(Event::Offer(_) | Event::Gone { .. })
    ));
}

#[test]
fn what_was_typed_is_forgotten_once_nobody_needs_it() {
    let keys = keys();
    let (stream, _page) = UnixStream::pair().unwrap();
    let visit = Visit {
        core: Arc::new(keys.clone()),
        known: Arc::default(),
        by: in_firefox(),
        firefox: 101,
        to: Mutex::new(stream),
        here: Mutex::default(),
        waiting: AtomicUsize::new(0),
        rest: REST,
    };
    let says = |more: Value| -> FromPage {
        let mut message = json!({ "form": 2, "fields": login(), "values": [pack("sam"), pack("x-1")],
            "page": { "tab": 1, "document": "d", "origin": "https://npmjs.com" } });
        for (name, value) in more.as_object().unwrap() {
            message[name] = value.clone();
        }
        serde_json::from_value(message).unwrap()
    };
    let has = || visit.here().pending.len();
    visit.known.lock().used.push_back((101, "d".into()));
    for click in [None, Some(0), Some(1)] {
        visit.known.lock().looked.clear();
        visit.sent(says(json!({})));
        assert_eq!(has(), 1);
        keys.will_click(click);
        visit.gone(&says(json!({})));
        assert_eq!(has(), 0, "{click:?}");
        keys.save_again("npmjs.com");
    }
    // The add-on sends the first 1000 letters, and half a password is none.
    visit.sent(says(
        json!({ "values": [pack("sam"), pack(&"x".repeat(1000))] }),
    ));
    assert_eq!(has(), 0);
    // The page never says what became of it.
    visit.sent(says(json!({})));
    let long_ago = Instant::now().checked_sub(LATE).unwrap();
    visit
        .here()
        .pending
        .values_mut()
        .for_each(|one| one.since = long_ago);
    visit.forgets();
    assert_eq!(has(), 0);
}

/// Every program can click in the balloon, so this would keep a site out for good, and nobody could say otherwise.
#[test]
fn not_for_this_site_can_be_taken_back() {
    let firefox = firefox();
    let origin = "https://www.npmjs.com";
    firefox.keys.never_save("npmjs.com");
    let at_field = json!({ "ask": "field", "at": 1, "fields": login() });
    let by_key = json!({ "ask": "field", "at": 1, "by-key": true, "fields": login() });
    // Nobody is asked about it at each click.
    firefox.says_at(origin, at_field);
    firefox.hears_nothing();
    assert!(firefox.keys.offered().is_empty());
    firefox.keys.will_click(Some(1));
    firefox.says_at(origin, by_key.clone());
    let offer = &firefox.offers(1)[0];
    assert_eq!(whats(offer), [NewPassword, SaveAgain, Open, NotNow]);
    assert_eq!(
        offer.choices[1].words().unwrap(),
        "Offer to save here again"
    );
    firefox.until(|| !firefox.keys.never_saves("npmjs.com"));
    firefox.keys.will_click(None);
    firefox.says_at(origin, by_key);
    assert!(!whats(&firefox.offers(2)[1]).contains(&SaveAgain));
}

/// The add-on doesn't know the origin of a page in which nobody is in a field, but Firefox says the address of the tab.
#[test]
fn the_key_in_the_toolbar_has_the_logins_on_every_page_of_the_site() {
    let firefox = firefox();
    firefox.keys.will_click(None);
    let address = "https://shop.example/orders?page=2";
    let page = json!({ "tab": 1, "frame": 0, "url": address, "top": address, "private": false });
    firefox.says(json!({ "ask": "button", "page": page }));
    let offer = &firefox.offers(1)[0];
    assert_eq!(offer.head(), "For shop.example");
    assert_eq!(whats(offer), [Login, Login, Open]);
    // Without encryption, there is only the way to the window.
    firefox.keys.will_click(None);
    let page = json!({ "tab": 1, "top": "http://shop.example/orders" });
    firefox.says(json!({ "ask": "button", "page": page }));
    assert_eq!(whats(&firefox.offers(2)[1]), [Open]);
}

#[test]
fn whoever_clicked_save_hears_if_it_isnt_saved() {
    let firefox = firefox();
    let hears = |count: usize| {
        firefox.until(|| firefox.keys.said_not_saved().len() == count);
        firefox.keys.said_not_saved().pop().unwrap()
    };
    firefox.keys.has_a_full_disk(true);
    firefox.keys.will_click(Some(0));
    firefox.signs_in("https://npmjs.com", 2, "sam", "tell-nobody-8");
    assert_eq!(
        hears(1),
        "sam at npmjs.com isn't in Doma Keys. The disk is full, so nothing new can be saved."
    );
    // The page doesn't get a new password that is nowhere else.
    let fields = json!([field("password", "a"), field("password", "b")]);
    firefox.keys.will_click(Some(0));
    firefox.says_at(
        "https://new.example",
        json!({ "ask": "field", "fields": fields }),
    );
    let said = hears(2);
    assert!(
        said.starts_with("The new password for new.example isn't in Doma Keys, so the page"),
        "{said}"
    );
    assert_eq!(firefox.hears()["do"], "watch");
    assert_eq!(firefox.hears()["do"], "button");
    firefox.hears_nothing();
    // A login that was changed a moment ago.
    firefox.keys.has_a_full_disk(false);
    for form in [3, 4] {
        for _ in 0..2 {
            firefox.keys.will_click(Some(0));
        }
        let password = format!("changed {form}");
        firefox.signs_in("https://shop.example", form, "sam-bot", &password);
        firefox.until(|| firefox.keys.offered().len() >= 2 * form as usize - 2);
    }
    let said = hears(3);
    assert!(
        said.starts_with("sam-bot at shop.example isn't changed in Doma Keys."),
        "{said}"
    );
    let everything = format!("{:?}", firefox.keys.said_not_saved());
    assert!(!everything.contains("tell-nobody") && !everything.contains("changed 4"));
}

/// Somebody has two accounts at a site, and has just changed from one to the other by typing.
#[test]
fn a_new_password_goes_to_the_account_that_was_used_last() {
    let firefox = firefox();
    firefox.keys.will_click(Some(0));
    firefox.says(click());
    for told in ["watch", "fill", "button"] {
        assert_eq!(firefox.hears()["do"], told);
    }
    let known = firefox.keys.rows();
    let bot = known.iter().find(|row| row.user == "sam-bot").unwrap();
    let password = firefox.keys.value(&bot.id, field::PASSWORD).unwrap();
    firefox.signs_in("https://shop.example", 2, "Sam-Bot", password.reveal());
    firefox.keys.will_click(Some(0));
    let fields = json!([
        { "type": "password", "autocomplete": "current-password", "seen": true },
        { "type": "password", "autocomplete": "new-password", "seen": true },
    ]);
    firefox.says(json!({ "ask": "field", "at": 1, "fields": fields }));
    // It is the first one, and Enter takes that.
    let rows = [NewPassword, Login, Login, Open, NotNow];
    assert_eq!(whats(&firefox.offers(2)[1]), rows);
    let has = |row: &Row| firefox.keys.value(&row.id, field::NEW_PASSWORD).is_some();
    firefox.until(|| firefox.keys.rows().iter().any(has));
    let all = firefox.keys.rows();
    let new: Vec<&Row> = all.iter().filter(|row| has(row)).collect();
    assert!(new.len() == 1 && new[0].id == bot.id, "{:?}", new[0].user);
}

/// At rest, no program of Doma Keys runs in Firefox. The first half says that the messenger can end, the second that a list isn't forgotten
/// meanwhile.
#[test]
fn a_messenger_may_end_once_nothing_waits() {
    let keys = keys();
    // Without a desk, there would be no list.
    let _desk = keys.desk(Vec::new());
    let (own, page) = UnixStream::pair().unwrap();
    let visit = Arc::new(Visit {
        core: Arc::new(keys.clone()),
        known: Arc::default(),
        by: in_firefox(),
        firefox: 101,
        to: Mutex::new(own.try_clone().unwrap()),
        here: Mutex::default(),
        waiting: AtomicUsize::new(0),
        rest: Duration::from_millis(20),
    });
    // Only what is sent from now on has the name of its sender.
    let peer = Peer::of(&own).unwrap();
    let listens = thread::spawn(move || visit.listen(&own, &peer, false));
    let says = |number: u64, mut message: Value| {
        message["number"] = json!(number);
        message["form"] = json!(1);
        message["page"] = json!({ "tab": 1, "document": "d", "origin": "https://shop.example" });
        send(&page, &message, &[]).unwrap();
    };
    let hears = |patience| {
        page.set_read_timeout(Some(patience)).unwrap();
        let heard = receive::<Value>(&page, LONGEST).ok()?;
        Some(heard.expect("it hung up").0)
    };
    says(7, json!({ "ask": "back" }));
    assert_eq!(
        hears(PATIENCE).unwrap(),
        json!({ "do": "rest", "number": 7 })
    );
    says(8, click());
    assert_eq!(hears(PATIENCE).unwrap()["do"], "watch");
    let heard = hears(Duration::from_millis(200));
    assert_eq!(heard, None, "the list is open");
    says(9, json!({ "ask": "away" }));
    assert_eq!(
        hears(PATIENCE).unwrap(),
        json!({ "do": "rest", "number": 9 })
    );
    drop(page);
    listens.join().unwrap().unwrap();
}
