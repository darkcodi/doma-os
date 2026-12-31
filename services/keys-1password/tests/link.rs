//! `doma-keys-link` at a made-up service, over the real socket and with the real questions about who it is.

use doma_keys::Refusal;
use doma_keys::Role;
use doma_keys::fake::Fake;
use doma_keys_1password::link::run;
use doma_one_password::app::Places;
use std::time::{Duration, Instant};

fn nothing() -> Places {
    Places {
        socket: "doma-test-link-nobody".into(),
        programs: Vec::new(),
        flathub: Vec::new(),
        proc: "/nowhere".into(),
    }
}

fn until(what: impl Fn() -> bool) {
    let begun = Instant::now();
    while !what() {
        assert!(begun.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn it_comes_again_when_the_service_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path().join("doma-keys");
    let socket = place.join("owner");
    let keys = Fake::new();
    let at = socket.clone();
    std::thread::spawn(move || run(&at, &nothing()));
    std::fs::create_dir(&place).unwrap();
    keys.serve(&socket, Role::Link).unwrap();
    until(|| keys.has_link());
    keys.drops_link();
    until(|| keys.has_link());
}

#[test]
fn nobody_else_gets_in_there() {
    let folder = tempfile::tempdir().unwrap();
    for role in [Role::Program, Role::Typed, Role::Window, Role::Desk] {
        let socket = folder.path().join(format!("{role:?}"));
        let keys = Fake::new();
        keys.serve(&socket, role).unwrap();
        assert_eq!(run(&socket, &nothing()), Err(Refusal::NotForYou));
        assert!(!keys.has_link());
    }
}
