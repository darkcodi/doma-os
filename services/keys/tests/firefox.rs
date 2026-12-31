//! What Firefox needs from the real service. The rest of that conversation is in `src/firefox/tests.rs`, and with a real Firefox in
//! `services/keys-firefox/examples`.

mod common;
use common::*;
use doma_keys::firefox::{Choice, Offer, Place, What};
use doma_keys::*;

/// Otherwise it would offer to save what is there already.
#[test]
fn it_knows_a_password_without_saying_so_to_anybody() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let core = core(&service);
    let window = core.watch();
    let has = |field: &str, value: &str| core.has(&id, field, &value.into());
    assert!(has(field::PASSWORD, SECRET));
    assert!(!has(field::PASSWORD, "another one") && !has(field::NEW_PASSWORD, SECRET));
    assert!(!has(field::PASSWORD, ""));
    let row = core.rows().into_iter().find(|row| row.id == id).unwrap();
    assert!(row.used.is_none(), "comparing is no use");
    ask(&service, Role::Window, Request::Lock).unwrap();
    waits_for(&window, is_state(State::Locked));
    assert!(!has(field::PASSWORD, SECRET), "it is locked");
    computer.never_shows(SECRET);
}

#[test]
fn a_row_can_come_while_the_list_is_open() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let desk = core(&service).desk(Vec::new());
    let choices = vec![Choice::of(What::Login, "sam")];
    let list = Offer::new(Place::Pointer, 1, "shop.example", choices);
    let (offer, waits) = (list.number, service.clone());
    let click = std::thread::spawn(move || core(&waits).offer(list));
    waits_for(&desk, |event| matches!(event, Event::Offer(_)));
    core(&service).add_rows(offer, vec![Choice::of(What::Login, "sam-phone")]);
    waits_for(&desk, |event| matches!(event, Event::Rows { .. }));
    let chosen = |row| Request::Chosen { offer, row };
    ask(&service, Role::Desk, chosen(Some(1))).unwrap();
    assert_eq!(click.join().unwrap(), Some(1));
    // Afterwards, nothing comes any more.
    core(&service).add_rows(offer, vec![Choice::of(What::Login, "late")]);
    core(&service).open(None);
    let next = waits_for(&desk, |event| {
        matches!(event, Event::Rows { .. } | Event::Open { .. })
    });
    assert!(matches!(next, Event::Open { id: None, .. }));
}
