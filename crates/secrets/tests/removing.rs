//! docs/SECURITY.md: "When you remove a computer from your profile, Doma encrypts the secrets again without it."
//! And what happens if it comes back.

mod common;

use common::*;
use doma_secrets::{Access, Error, For, Reason, RecoveryKey};

/// A desktop and an old laptop that can both read a password.
fn two(host: &mut Host) -> (Computer, Computer, RecoveryKey) {
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("bank", b"first", &For::All)
        .unwrap();
    desktop.push(host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, host);
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    (desktop, laptop, recovery)
}

#[test]
fn a_removed_computer_reads_nothing_new() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, recovery) = two(&mut host);
    let before = host.files["secrets/bank.age"].clone();

    let renewed = desktop.secrets.remove_computer("laptop").unwrap();
    // This is also what it could read, and what has to be changed if it was stolen.
    assert_eq!(renewed.renewed, ["secrets/bank.age"]);
    desktop
        .secrets
        .encrypt_password("wifi", b"new", &For::All)
        .unwrap();
    desktop.push(&mut host);

    // By its key alone, whatever the list says.
    let old_key = &laptop.secrets;
    assert!(old_key.decrypt("secrets/bank.age", &before).is_ok());
    for path in ["secrets/bank.age", "secrets/wifi.age"] {
        assert!(matches!(
            old_key.decrypt(path, &host.files[path]),
            Err(Error::NotAllowed(_))
        ));
    }
    laptop.get_changes(&host);
    assert_eq!(laptop.secrets.access().unwrap(), Access::Removed);
    assert!(laptop.secrets.refresh().is_err());

    // The others go on, and so does the recovery key.
    assert_eq!(desktop.password("bank").unwrap(), b"first");
    let mut new = Computer::new("new");
    new.get_changes(&host);
    new.secrets.recover("new", &recovery).unwrap();
    assert_eq!(new.password("wifi").unwrap(), b"new");
}

#[test]
fn a_removed_computer_can_ask_again_and_gets_a_new_key() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, _) = two(&mut host);
    let old_key = std::fs::read(laptop.key()).unwrap();
    desktop.secrets.remove_computer("laptop").unwrap();
    desktop.push(&mut host);

    laptop.get_changes(&host);
    let code = laptop.secrets.ask("laptop").unwrap().code;
    assert_ne!(std::fs::read(laptop.key()).unwrap(), old_key);
    laptop.push(&mut host);
    desktop.get_changes(&host);
    let request = desktop.request();
    assert_eq!((&request.code, request.reason), (&code, Reason::New));
    desktop.secrets.allow(&request).unwrap();
    desktop.push(&mut host);
    laptop.get_changes(&host);
    laptop.restart();
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    assert!(laptop.secrets.unfinished().unwrap().is_empty());
}

#[test]
fn a_removed_computer_that_was_away_doesnt_sneak_back_in() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, _) = two(&mut host);
    let mut third = Computer::new("third");
    desktop.let_in(&mut third, &mut host);
    laptop.get_changes(&host);

    // Removed while it was switched off. It has changes of its own that nobody has seen.
    laptop
        .secrets
        .encrypt_password("cafe", b"x", &For::All)
        .unwrap();
    laptop.secrets.rename_computer("laptop", "travel").unwrap();
    desktop.secrets.remove_computer("laptop").unwrap();
    desktop.push(&mut host);

    laptop.get_changes(&host);
    assert_eq!(laptop.secrets.access().unwrap(), Access::Removed);
    laptop.push(&mut host);
    for computer in [&mut desktop, &mut third] {
        computer.get_changes(&host);
        assert_eq!(computer.secrets.computers().unwrap(), ["desktop", "third"]);
        // What it brought along is there, and after this it can't read it any more either.
        assert_eq!(computer.password("cafe").unwrap(), b"x");
    }
    desktop.secrets.refresh().unwrap();
    let file = &desktop.repository()["secrets/cafe.age"];
    assert!(laptop.secrets.decrypt("secrets/cafe.age", file).is_err());
}

#[test]
fn the_list_from_before_doesnt_bring_it_back() {
    let mut host = Host::default();
    let (mut desktop, laptop, _) = two(&mut host);
    let before = host.files.clone();
    desktop.secrets.remove_computer("laptop").unwrap();
    desktop.push(&mut host);

    // A stolen laptop pushes the old list, with every signature in order and without a trace of the removal.
    host.files.insert(KEYS.into(), before[KEYS].clone());
    desktop.set_repository(&host.files);
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop"]);
    assert_eq!(desktop.request().reason, Reason::RemovedBefore);
    desktop
        .secrets
        .encrypt_password("bank", b"second", &For::All)
        .unwrap();
    let file = &desktop.repository()["secrets/bank.age"];
    assert!(laptop.secrets.decrypt("secrets/bank.age", file).is_err());

    // The owner has the last word: if it was a mistake to remove it, one click takes it back.
    desktop.secrets.allow(&desktop.request()).unwrap();
    let file = &desktop.repository()["secrets/bank.age"];
    assert!(laptop.secrets.decrypt("secrets/bank.age", file).is_ok());
    assert!(desktop.secrets.asking().unwrap().is_empty());
}

#[test]
fn a_declined_computer_isnt_asked_about_again() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut stranger = Computer::new("stranger");
    stranger.get_changes(&host);
    stranger.secrets.ask("stranger").unwrap();
    stranger.push(&mut host);
    desktop.get_changes(&host);
    desktop.secrets.decline(&desktop.request()).unwrap();
    assert!(desktop.secrets.asking().unwrap().is_empty());
    desktop.push(&mut host);
    stranger.get_changes(&host);
    assert_eq!(stranger.secrets.access().unwrap(), Access::Removed);
}

#[test]
fn removing_the_first_computer_leaves_the_others_trusted() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, _) = two(&mut host);
    let mut third = Computer::new("third");
    desktop.let_in(&mut third, &mut host);
    laptop.get_changes(&host);

    // The one that has let in everybody else goes.
    laptop.secrets.remove_computer("desktop").unwrap();
    laptop.push(&mut host);
    third.get_changes(&host);
    assert_eq!(third.secrets.computers().unwrap(), ["laptop", "third"]);
    let mut fourth = Computer::new("fourth");
    third.let_in(&mut fourth, &mut host);
    assert_eq!(
        fourth.secrets.computers().unwrap(),
        ["fourth", "laptop", "third"]
    );
    assert!(fourth.secrets.asking().unwrap().is_empty());
    assert!(fourth.secrets.notices().unwrap().is_empty());
    laptop.get_changes(&host);
    assert_eq!(
        laptop.secrets.computers().unwrap(),
        ["fourth", "laptop", "third"]
    );
}

#[test]
fn the_recovery_key_doesnt_lock_out_computers_it_cant_vouch_for() {
    let mut host = Host::default();
    let (_, mut laptop, recovery) = two(&mut host);
    laptop.secrets.remove_computer("desktop").unwrap();
    laptop.push(&mut host);

    // Nobody but the removed desktop had a signature from the recovery key.
    let mut new = Computer::new("new");
    new.get_changes(&host);
    new.secrets.recover("new", &recovery).unwrap();
    assert_eq!(new.request().computer, "laptop");
    assert_eq!(new.request().reason, Reason::NobodyVouches);
    assert!(new.secrets.unfinished().unwrap().is_empty());
    new.secrets
        .encrypt_password("later", b"x", &For::All)
        .unwrap();
    new.push(&mut host);

    // The laptop keeps what it had, and doesn't get anything new before the owner has said yes.
    laptop.get_changes(&host);
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    assert!(laptop.password("later").is_none());
    let renewed = new.secrets.allow(&new.request()).unwrap();
    assert_eq!(renewed.renewed, ["secrets/later.age"]);
    new.push(&mut host);
    laptop.get_changes(&host);
    assert_eq!(laptop.password("later").unwrap(), b"x");
}

#[test]
fn removing_a_computer_without_a_key_or_this_very_one() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, _) = two(&mut host);
    let renewed = desktop.secrets.remove_computer("never-asked").unwrap();
    assert!(renewed.renewed.is_empty());

    desktop.secrets.remove_computer("desktop").unwrap();
    assert_eq!(desktop.secrets.access().unwrap(), Access::Removed);
    desktop.push(&mut host);
    laptop.get_changes(&host);
    assert_eq!(laptop.secrets.computers().unwrap(), ["laptop"]);
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    assert!(
        desktop
            .secrets
            .decrypt("secrets/bank.age", &host.files["secrets/bank.age"])
            .is_err()
    );
}

#[test]
fn a_replacement_with_the_same_name_goes_on_asking() {
    let mut host = Host::default();
    let (mut desktop, stolen, _) = two(&mut host);
    let mut new = Computer::new("laptop");
    new.get_changes(&host);
    let code = new.secrets.ask("laptop").unwrap().code;
    new.push(&mut host);
    desktop.get_changes(&host);
    assert_eq!(desktop.request().reason, Reason::SameName);
    desktop.secrets.remove_computer("laptop").unwrap();
    let request = desktop.request();
    assert_eq!((&request.code, request.reason), (&code, Reason::New));
    desktop.secrets.allow(&request).unwrap();
    desktop.push(&mut host);
    new.get_changes(&host);
    assert_eq!(new.password("bank").unwrap(), b"first");
    let file = &host.files["secrets/bank.age"];
    assert!(stolen.secrets.decrypt("secrets/bank.age", file).is_err());
}

#[test]
fn a_computer_with_the_name_of_this_one_cant_push_it_out() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut new = Computer::new("desktop");
    new.get_changes(&host);
    new.secrets.ask("desktop").unwrap();
    new.push(&mut host);
    desktop.get_changes(&host);
    let request = desktop.request();
    let error = desktop.secrets.allow(&request).unwrap_err();
    assert_eq!(
        error.to_string(),
        "This computer is called desktop too. Give one of them another name first."
    );
    assert_eq!(desktop.repository(), host.files);
    // The way out it names works.
    desktop
        .secrets
        .rename_computer("desktop", "studio")
        .unwrap();
    desktop.secrets.allow(&desktop.request()).unwrap();
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "studio"]);
}
