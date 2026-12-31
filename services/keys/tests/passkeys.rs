//! Passkeys in the real service: what a page has heard of is on the disk, and nothing else ever shows.

mod common;
use common::*;
use doma_keys::firefox::{Ask, FromPage, Page, ToPage};
use doma_keys::*;
use doma_keys_firefox::passkeys::site::Website;
use doma_keys_service::passkeys;
use doma_keys_service::service::Service;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread::JoinHandle;

const SHOP: &str = "https://shop.example";

fn asks(ask: Ask, options: Value) -> FromPage {
    FromPage {
        ask,
        number: 7,
        page: Page {
            origin: SHOP.into(),
            top: format!("{SHOP}/login"),
            ..Page::default()
        },
        passkey: "p-1".into(),
        options,
        clicked: true,
        ..FromPage::default()
    }
}

/// The page asks, and waits.
fn starts(service: &Arc<Service>, asked: FromPage) -> JoinHandle<(Option<Value>, Option<String>)> {
    let service = service.clone();
    std::thread::spawn(move || {
        match passkeys::answer(core(&service), &who(Role::Program), &asked) {
            ToPage::Answer {
                credential,
                refused,
                ..
            } => (credential, refused),
            other => panic!("{other:?}"),
        }
    })
}

/// Somebody clicks the first row of the window that opens.
fn clicks(service: &Arc<Service>, desk: &Feed) {
    let Event::Offer(offer) = waits_for(desk, |event| matches!(event, Event::Offer(_))) else {
        unreachable!()
    };
    let chosen = Request::Chosen {
        offer: offer.number,
        row: Some(0),
    };
    ask(service, Role::Desk, chosen).unwrap();
}

fn gets(
    service: &Arc<Service>,
    desk: &Feed,
    ask: Ask,
    options: Value,
) -> (Option<Value>, Option<String>) {
    let page = starts(service, asks(ask, options));
    clicks(service, desk);
    page.join().unwrap()
}

#[test]
fn what_a_page_has_heard_of_is_there_after_a_power_cut() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let desk = core(&service).desk(Vec::new());
    let mut shop = Website::new(SHOP, "shop.example");
    let (made, _) = gets(&service, &desk, Ask::CreatePasskey, shop.wants_one("sam"));
    shop.registers(&made.expect("a passkey")).unwrap();

    // Nothing else has been written since the page has got its answer.
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let desk = core(&service).desk(Vec::new());
    let (got, _) = gets(&service, &desk, Ask::GetPasskey, shop.asks(&[]));
    shop.signs_in(&got.expect("a sign-in")).unwrap();

    // It is in the login of this account, and its key shows nowhere.
    let rows = core(&service).rows();
    assert_eq!((rows.len(), &rows[0].id), (1, &id));
    let field = format!("{}{}", field::PASSKEY, rows[0].passkeys[0].number);
    let passkey: Passkey = serde_json::from_str(&show(&service, &id, &field).unwrap()).unwrap();
    computer.never_shows(passkey.key.reveal());
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
    let log = computer.guard.logged();
    let said: Vec<&str> = log.iter().map(|line| line.program.as_str()).collect();
    assert!(
        said.contains(&"New passkey for shop.example")
            && said.contains(&"Passkey for shop.example"),
        "{said:?}"
    );
    assert!(
        log.iter().all(|line| line.private),
        "that somebody has a login is nobody's business"
    );
}

#[test]
fn a_page_hears_nothing_of_a_passkey_that_isnt_on_the_disk() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let desk = core(&service).desk(Vec::new());
    let mut shop = Website::new(SHOP, "shop.example");
    let rights = |mode| {
        let mut folders = vec![computer.path("set")];
        while let Some(folder) = folders.pop() {
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
            for file in fs::read_dir(&folder).unwrap() {
                let path = file.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                }
            }
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    rights(0o500);
    let (made, refused) = gets(&service, &desk, Ask::CreatePasskey, shop.wants_one("sam"));
    rights(0o700);
    assert_eq!((made, refused.as_deref()), (None, Some("UnknownError")));
    assert!(core(&service).rows().is_empty());
    // The next one works.
    let (made, _) = gets(&service, &desk, Ask::CreatePasskey, shop.wants_one("sam"));
    shop.registers(&made.expect("a passkey")).unwrap();
}

#[test]
fn the_window_goes_when_the_screen_locks() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let desk = core(&service).desk(Vec::new());
    let mut shop = Website::new(SHOP, "shop.example");
    let page = starts(&service, asks(Ask::CreatePasskey, shop.wants_one("sam")));
    waits_for(&desk, |event| matches!(event, Event::Offer(_)));
    ask(&service, Role::Window, Request::Lock).unwrap();
    waits_for(&desk, |event| matches!(event, Event::Gone { .. }));
    let (made, refused) = page.join().unwrap();
    assert_eq!((made, refused.as_deref()), (None, Some("NotAllowedError")));
}
