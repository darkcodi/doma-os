//! The list, with a made-up Doma Keys behind it and the test in place of the desktop.

use super::*;
use doma_desktop::{Done, Rect, Window};
use doma_keys::fake::Fake;
use doma_keys::firefox::Choice;
use doma_keys::{Core, Event as Keys, Role};
use doma_toolkit::Harness;
use std::sync::mpsc::{Receiver, channel};

const FIREFOX: i32 = 4711;

struct Trial {
    desk: Harness<Desk>,
    to: doma_toolkit::Sender<Msg>,
    keys: Fake,
    _folder: tempfile::TempDir,
}

fn trial() -> Trial {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    let keys = Fake::new();
    keys.serve(&socket, Role::Desk).unwrap();
    let link = Link::at(Some(socket));
    let (tells, hears) = channel();
    let desk = Harness::new(APP, move |_, cx| {
        let _ = tells.send(cx.sender());
        Desk::new(link.clone())
    });
    Trial {
        desk,
        to: hears.recv().unwrap(),
        keys,
        _folder: folder,
    }
}

fn choices() -> Vec<Choice> {
    vec![
        Choice::of(Row::Login, "sam@example.org"),
        Choice::of(Row::Login, "sam-bot"),
        Choice::of(Row::Passkey, "sam"),
        Choice::new(Row::NewPassword),
        Choice::new(Row::Open),
        Choice::new(Row::NotNow),
    ]
}

fn front(pid: i32) -> Front {
    let window = serde_json::json!({
        "id": 1, "app": "firefox", "title": "Sign in", "bounds": Rect { x: 100.0, y: 50.0, width: 620.0, height: 420.0 },
        "shadow": [26.0, 23.0], "active": true, "visible": true, "pid": pid, "has-tree": false,
    });
    Front {
        window: Some(serde_json::from_value::<Window>(window).unwrap()),
        pointer: (400.0, 90.0),
        display: Rect {
            width: 1280.0,
            height: 800.0,
            ..Rect::default()
        },
        scale: 2.0,
    }
}

impl Trial {
    /// The service wants a list. Returns who waits for the click.
    fn offers(&mut self, offer: &Offer) -> Receiver<Option<usize>> {
        let feed = self.keys.desk(Vec::new());
        let (tells, hears) = channel();
        let (keys, mine) = (self.keys.clone(), offer.clone());
        std::thread::spawn(move || tells.send(keys.offer(mine)));
        let Some(event) = feed.next() else { panic!() };
        self.says(event);
        hears
    }

    /// The service says something.
    fn says(&mut self, event: Keys) {
        self.to.send(Msg::Keys(event));
        self.desk.settle();
    }

    fn shows(&mut self, offer: &Offer) -> Receiver<Option<usize>> {
        let hears = self.offers(offer);
        self.is_front(offer, &front(FIREFOX));
        hears
    }

    fn is_front(&mut self, offer: &Offer, front: &Front) {
        let done = Done::new(offer.number, Ok(front));
        self.desk.from_desktop(&ToProgram::Done(done));
    }

    fn key(&mut self, key: ListKey) {
        self.desk.from_desktop(&ToProgram::ListKey { key });
    }

    fn has_list(&self) -> bool {
        !self.desk.windows().is_empty()
    }
}

fn list() -> Offer {
    Offer::new(
        Place::Field([500.0, 300.0, 520.0, 58.0]),
        FIREFOX,
        "shop.example",
        choices(),
    )
}

fn heard(hears: &Receiver<Option<usize>>) -> Option<usize> {
    hears
        .recv_timeout(Duration::from_secs(10))
        .expect("nobody said what was clicked")
}

#[test]
fn a_click_says_which_row_it_was() {
    let mut trial = trial();
    let offer = list();
    let hears = trial.shows(&offer);
    let names: Vec<String> = [0, 1, 2, 3, 4]
        .iter()
        .map(|at| trial.desk.node(&format!("keys-desk.row.{at}")).name)
        .collect();
    assert_eq!(
        names,
        [
            "sam@example.org",
            "sam-bot",
            "Passkey: sam",
            "New password...",
            "Open Doma Keys"
        ]
    );
    assert_eq!(trial.desk.node("keys-desk.site").name, "For shop.example");
    assert!(!trial.desk.has("keys-desk.row.5"));
    // Whoever is typing or clicking hasn't seen it yet.
    trial.desk.click("keys-desk.row.1");
    trial.key(ListKey::Enter);
    trial.desk.pass(Duration::from_millis(400));
    trial.desk.click("keys-desk.row.1");
    assert!(trial.has_list() && hears.try_recv().is_err());
    trial.desk.pass(Duration::from_millis(200));
    trial.desk.click("keys-desk.row.1");
    assert_eq!(heard(&hears), Some(1));
    assert!(!trial.has_list());
}

#[test]
fn the_keys_of_the_real_keyboard_go_through_it() {
    let mut trial = trial();
    let hears = trial.shows(&list());
    let marked =
        |trial: &Trial| (0..5).find(|at| trial.desk.node(&format!("keys-desk.row.{at}")).selected);
    assert_eq!(marked(&trial), Some(0));
    trial.key(ListKey::Up);
    assert_eq!(marked(&trial), Some(4));
    for _ in 0..3 {
        trial.key(ListKey::Down);
    }
    assert_eq!(marked(&trial), Some(2));
    trial.desk.pass(Duration::from_secs(1));
    trial.key(ListKey::Enter);
    assert_eq!(heard(&hears), Some(2));
}

#[test]
fn escape_is_another_answer_than_going_on() {
    let mut trial = trial();
    let hears = trial.shows(&list());
    trial.key(ListKey::Escape);
    assert_eq!(heard(&hears), Some(5));
    let hears = trial.shows(&list());
    trial.key(ListKey::Away);
    assert_eq!(heard(&hears), None);
    assert!(!trial.has_list());
}

#[test]
fn a_firefox_that_isnt_in_front_shows_nothing() {
    let mut trial = trial();
    let offer = list();
    let hears = trial.offers(&offer);
    // Another program is in front, or none at all.
    trial.is_front(&offer, &front(1));
    assert_eq!(heard(&hears), None);
    let offer = list();
    let hears = trial.offers(&offer);
    let nothing = Front {
        window: None,
        ..front(FIREFOX)
    };
    trial.is_front(&offer, &nothing);
    assert_eq!(heard(&hears), None);
    // An older desktop says nothing.
    let hears = trial.offers(&list());
    trial.desk.pass(ANSWERS + FIRST);
    assert_eq!(heard(&hears), None);
    assert!(!trial.has_list());
}

#[test]
fn it_closes_when_the_screen_locks_and_when_the_service_says_so() {
    let mut trial = trial();
    let hears = trial.shows(&list());
    trial.desk.from_desktop(&ToProgram::Lock {
        state: doma_desktop::LockState::Locked,
    });
    assert_eq!(heard(&hears), None);
    let offer = list();
    let _hears = trial.shows(&offer);
    assert!(trial.has_list());
    trial.says(Keys::Gone {
        offer: offer.number,
    });
    assert!(!trial.has_list());
}

#[test]
fn it_is_at_the_field() {
    let offer = list();
    let front = front(FIREFOX);
    // 100 + 500 / 2 - 26, and 50 + (300 + 58) / 2 - 23.
    let list = List::at(&offer, &front).unwrap();
    let place = |list: &List| match list.window().kind {
        doma_toolkit::Kind::Bar(bar) => (bar.sides, bar.margins),
        _ => panic!("no list"),
    };
    let (sides, margins) = place(&list);
    assert_eq!(sides, [true, false, false, true]);
    assert_eq!((margins[0], margins[3]), (206.0.into(), 324.0.into()));
    // Without room below, it is above the field, and rows that come later are at the top.
    let mut low = front.clone();
    low.window.as_mut().unwrap().bounds.y = 540.0;
    let above = List::at(&offer, &low).unwrap();
    let (sides, margins) = place(&above);
    assert_eq!(sides, [false, false, true, true]);
    assert_eq!(margins[2], (800.0_f32 - (540.0 + 150.0 - 23.0)).into());
    // On a second display at the right.
    let mut right = front.clone();
    right.display.x = 90.0;
    let right = List::at(&offer, &right).unwrap();
    assert_eq!(place(&right).1[3], 234.0.into());
    // At the pointer, and never off the display.
    let pointer = Offer {
        place: Place::Pointer,
        ..offer.clone()
    };
    let mut corner = front.clone();
    corner.pointer = (1270.0, 20.0);
    let list = List::at(&pointer, &corner).unwrap();
    assert_eq!(place(&list).1[3], 1040.0.into());
}

#[test]
fn a_row_that_comes_later_moves_no_other_one() {
    let mut trial = trial();
    let offer = list();
    let hears = trial.shows(&offer);
    let place = |trial: &Trial, at: usize| trial.desk.node(&format!("keys-desk.row.{at}")).bounds;
    let before: Vec<Rect> = (0..5).map(|at| place(&trial, at)).collect();
    let more = vec![Choice::of(Row::Login, "sam-phone")];
    trial.keys.add_rows(offer.number, more.clone());
    trial.says(Keys::Rows {
        offer: offer.number,
        more,
    });
    let after: Vec<Rect> = (0..5).map(|at| place(&trial, at)).collect();
    assert_eq!(before, after);
    trial.desk.pass(Duration::from_secs(1));
    trial.desk.click("keys-desk.row.6");
    assert_eq!(heard(&hears), Some(6));
}

#[test]
fn a_program_is_found_below_the_one_that_started_it() {
    let own = std::process::id() as i32;
    let parent = std::os::unix::process::parent_id() as i32;
    assert!(list::is_below(own, own) && list::is_below(own, parent));
    assert!(!list::is_below(parent, own) && !list::is_below(-1, 5));
}

fn passkey(what: Row, site: &str) -> Offer {
    let choices = vec![Choice::of(what, "sam"), Choice::new(Row::AnotherWay)];
    Offer::new(Place::Window, FIREFOX, site, choices)
}

#[test]
fn a_page_that_wants_a_passkey_gets_a_window_of_its_own() {
    let mut trial = trial();
    let hears = trial.shows(&passkey(Row::Passkey, "shop.example"));
    assert_eq!(trial.desk.node("ask.text").name, "Sign in at shop.example?");
    // Nothing counts at first, and no key for a list does anything here.
    trial.desk.click("passkey.yes");
    trial.key(ListKey::Enter);
    trial.key(ListKey::Escape);
    trial.desk.pass(Duration::from_secs(1));
    assert!(trial.has_list());
    trial.desk.pass(Duration::from_secs(2));
    trial.desk.click("passkey.yes");
    assert_eq!(heard(&hears), Some(0));
    assert!(!trial.has_list());
    // The page doesn't wait any more.
    let offer = passkey(Row::NewPasskey, "shop.example");
    let hears = trial.shows(&offer);
    trial.keys.close(offer.number);
    trial.says(Keys::Gone {
        offer: offer.number,
    });
    assert!(!trial.has_list());
    assert_eq!(heard(&hears), None);
    // Nobody works in this Firefox.
    let offer = passkey(Row::Passkey, "shop.example");
    let hears = trial.offers(&offer);
    trial.is_front(&offer, &front(1));
    assert_eq!(heard(&hears), None);
}

#[test]
fn whoever_unlocks_doma_keys_for_a_page_goes_on_there() {
    let mut trial = trial();
    let unlocks = |trial: &mut Trial| {
        let hears = trial.shows(&passkey(Row::Unlock, "shop.example"));
        // It leads to unlocking, so it stays while that is needed.
        let locked = trial.keys.status();
        trial.says(Keys::Status(doma_keys::Status {
            state: doma_keys::State::Locked,
            ..locked
        }));
        trial.desk.pass(Duration::from_secs(1));
        trial.desk.click("passkey.yes");
        assert_eq!(heard(&hears), Some(0));
    };
    unlocks(&mut trial);
    // The window of Doma Keys is in front now, and not Firefox.
    let offer = passkey(Row::Passkey, "shop.example");
    let hears = trial.offers(&offer);
    trial.is_front(&offer, &front(1));
    trial.desk.pass(Duration::from_secs(1));
    trial.desk.click("passkey.yes");
    assert_eq!(heard(&hears), Some(0));
    // Only once, and only for this page.
    let offer = passkey(Row::Passkey, "shop.example");
    let hears = trial.offers(&offer);
    trial.is_front(&offer, &front(1));
    assert_eq!(heard(&hears), None);
    unlocks(&mut trial);
    let other = passkey(Row::Passkey, "bank.example");
    let hears = trial.offers(&other);
    trial.is_front(&other, &front(1));
    assert_eq!(heard(&hears), None);
}

/// Nothing fits here yet, and 1Password is being asked.
fn looks() -> Offer {
    let choices = vec![Choice::new(Row::Looks), Choice::new(Row::NotNow)];
    Offer {
        choices,
        ..Offer::new(
            Place::Field([500.0, 300.0, 520.0, 58.0]),
            FIREFOX,
            "new.example",
            Vec::new(),
        )
    }
}

impl Trial {
    fn brings(&mut self, offer: &Offer, more: Vec<Choice>) {
        self.keys.add_rows(offer.number, more.clone());
        self.says(Keys::Rows {
            offer: offer.number,
            more,
        });
    }

    fn looked(&self) -> String {
        self.desk.node("keys-desk.looks").name
    }
}

#[test]
fn what_comes_from_the_phone_can_be_chosen_once_somebody_has_seen_it() {
    let mut trial = trial();
    let offer = looks();
    let hears = trial.shows(&offer);
    assert_eq!(trial.looked(), "Looking in 1Password...");
    // Nobody can click that line, and no key gets to it.
    assert!(!trial.desk.has("keys-desk.row.0"));
    trial.desk.pass(Duration::from_secs(1));
    trial.desk.click("keys-desk.looks");
    trial.key(ListKey::Down);
    assert!(trial.has_list() && hears.try_recv().is_err());
    let own = Choice::of(Row::Login, "sam-phone");
    trial.brings(&offer, vec![own]);
    assert_eq!(trial.looked(), "From 1Password:");
    let place = trial.desk.node("keys-desk.row.2").bounds;
    assert!(trial.desk.node("keys-desk.row.2").selected);
    // It has just come, so Enter could still be for the page.
    trial.key(ListKey::Enter);
    assert!(trial.has_list() && hears.try_recv().is_err());
    let shared = Choice {
        shared: "Family".into(),
        ..Choice::of(Row::Login, "everybody at home who watches films")
    };
    trial.brings(&offer, vec![shared]);
    let after = trial.desk.node("keys-desk.row.2").bounds;
    assert_eq!((after.x, after.y), (place.x, place.y));
    assert!(after.width > place.width, "the new one needs more room");
    assert_eq!(
        trial.desk.node("keys-desk.row.3").name,
        "everybody at home who watches films, shared in Family"
    );
    trial.desk.pass(Duration::from_secs(1));
    trial.key(ListKey::Enter);
    assert_eq!(heard(&hears), Some(2));
}

#[test]
fn a_list_that_only_looks_lets_enter_go_on() {
    let mut trial = trial();
    let hears = trial.shows(&looks());
    trial.key(ListKey::Enter);
    assert_eq!(heard(&hears), None);
    assert!(!trial.has_list());
}

#[test]
fn a_list_with_other_rows_says_that_nothing_is_new() {
    let mut trial = trial();
    let mut offer = looks();
    offer.choices.insert(1, Choice::new(Row::Open));
    let hears = trial.shows(&offer);
    assert!(trial.desk.node("keys-desk.row.1").selected);
    trial.brings(&offer, Vec::new());
    assert_eq!(trial.looked(), "Nothing new in 1Password");
    trial.desk.pass(Duration::from_secs(1));
    trial.key(ListKey::Enter);
    assert_eq!(heard(&hears), Some(1));
}

/// Somebody signs up, and the service has **New password...** first.
#[test]
fn a_new_password_stands_above_the_accounts_where_one_is_needed() {
    let mut trial = trial();
    let mut offer = list();
    let new = offer.choices.remove(3);
    offer.choices.insert(0, new);
    let hears = trial.shows(&offer);
    let ids = (0..offer.choices.len()).map(|at| format!("keys-desk.row.{at}"));
    let ids: Vec<String> = ids.filter(|id| trial.desk.has(id)).collect();
    let places: Vec<f64> = ids.iter().map(|id| trial.desk.node(id).bounds.y).collect();
    assert!(places.len() > 3 && places.is_sorted(), "{places:?}");
    assert_eq!(trial.desk.node("keys-desk.row.0").name, "New password...");
    trial.desk.pass(Duration::from_secs(1));
    trial.key(ListKey::Enter);
    assert_eq!(heard(&hears), Some(0));
}

#[test]
fn above_a_field_what_comes_first_stays_the_lowest() {
    let mut offer = looks();
    offer
        .choices
        .extend(["first", "second"].map(|name| Choice::of(Row::Login, name)));
    let mut low = front(FIREFOX);
    low.window.as_mut().unwrap().bounds.y = 740.0;
    let mut list = List::at(&looks(), &low).unwrap();
    assert_eq!(list.at, None);
    assert!(list.marks_first(&offer) && !list.marks_first(&offer));
    // From top to bottom it is the second one, and then the first.
    assert_eq!(list.at, Some(3));
    list.go(&offer, 1);
    assert_eq!(list.at, Some(2));
}

#[test]
fn only_1password_that_waits_for_the_owner_asks_what_is_in_front() {
    let mut trial = trial();
    let status = |one_password| {
        Keys::Status(doma_keys::Status {
            state: doma_keys::State::Open,
            one_password,
            ..doma_keys::Status::default()
        })
    };
    // Whoever has the window open sees it there, and it is said only once.
    let mut own = front(1);
    own.window.as_mut().unwrap().app = "keys".into();
    for standing in [Standing::Same, Standing::WantsYou, Standing::Looks] {
        trial.says(status(standing));
    }
    let done = Done::new(IS_LOOKING, Ok(&own));
    trial.desk.from_desktop(&ToProgram::Done(done));
    trial.says(status(Standing::WantsYou));
    trial.desk.pass(ANSWERS + FIRST);
    assert!(!trial.has_list());
}

#[test]
fn whoever_changes_their_mind_about_unlocking_hears_nothing_later() {
    let mut trial = trial();
    let hears = trial.shows(&passkey(Row::Unlock, "shop.example"));
    trial.desk.pass(Duration::from_secs(1));
    trial.desk.click("passkey.yes");
    assert_eq!(heard(&hears), Some(0));
    // They close the window of Doma Keys, and the page has given up long ago. Now they work in another program, and it asks again.
    trial.desk.pass(Place::Window.patience());
    let offer = passkey(Row::Passkey, "shop.example");
    let hears = trial.offers(&offer);
    trial.is_front(&offer, &front(1));
    assert_eq!(heard(&hears), None);
}

#[test]
fn a_narrow_field_has_a_list_in_which_everything_can_be_read() {
    let mut trial = trial();
    // What tells these two apart is at their end.
    let twins = ["10:05", "11:09"].map(|time| {
        Choice::of(
            Row::Passkey,
            &format!("sam@example.org, from 30 December 2026, {time}"),
        )
    });
    let offer = Offer::new(
        Place::Field([500.0, 300.0, 300.0, 58.0]),
        FIREFOX,
        "shop.example",
        twins.to_vec(),
    );
    trial.shows(&offer);
    let (width, _) = trial.desk.size_of("keys-list");
    assert!(width > 330.0, "{width}");
}

#[test]
fn the_picture_of_a_marked_passkey_can_be_seen() {
    let mut trial = trial();
    let offer = Offer::new(
        Place::Field([500.0, 300.0, 520.0, 58.0]),
        FIREFOX,
        "shop.example",
        vec![Choice::of(Row::Passkey, "sam")],
    );
    trial.shows(&offer);
    let row = trial.desk.node("keys-desk.row.0").bounds;
    let picture = trial.desk.picture_of("keys-list");
    // Its 16 dots are at the start of the row.
    let mut colors: Vec<[u8; 4]> = Vec::new();
    for y in row.y as usize + 2..row.y as usize + 16 {
        for x in row.x as usize + 5..row.x as usize + 19 {
            colors.push(picture.pixels[y * picture.width as usize + x]);
        }
    }
    colors.sort();
    colors.dedup();
    assert!(colors.len() > 1, "only {colors:?}");
}
