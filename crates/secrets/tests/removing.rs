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
    assert_eq!(renewed.renewed, ["secrets/bank.age"]);
    assert_eq!(renewed.could_read, ["secrets/bank.age"]);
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
    // The laptop doesn't ask, and still has a code to compare.
    assert_eq!(new.request().code, laptop.secrets.code());
    assert!(new.secrets.unfinished().unwrap().is_empty());
    new.secrets
        .encrypt_password("later", b"x", &For::All)
        .unwrap();
    new.push(&mut host);

    // The laptop keeps what it had, and doesn't get anything new before the owner has said yes.
    laptop.get_changes(&host);
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    assert!(laptop.password("later").is_none());
    assert_eq!(laptop.secrets.locked().unwrap(), ["secrets/later.age"]);
    assert_eq!(
        laptop.secrets.notices().unwrap(),
        [
            "This computer can't open later yet. See whether another of your computers asks to allow it. Your recovery \
          key opens everything too."
        ]
    );
    let renewed = new.secrets.allow(&new.request()).unwrap();
    assert_eq!(renewed.renewed, ["secrets/later.age"]);
    new.push(&mut host);
    laptop.get_changes(&host);
    assert_eq!(laptop.password("later").unwrap(), b"x");
    assert!(laptop.secrets.notices().unwrap().is_empty());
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

#[test]
fn everything_that_a_stolen_computer_could_read() {
    let mut host = Host::default();
    let (mut desktop, laptop, _) = two(&mut host);
    for to in [&only("laptop"), &only("desktop")] {
        desktop.secrets.encrypt_password("vpn", b"x", to).unwrap();
    }
    let renewed = desktop.secrets.remove_computer("laptop").unwrap();
    // The desktop can't open the second one itself. The thief can.
    let files = desktop.repository();
    let vpn = "hosts/laptop/secrets/vpn.age";
    assert!(laptop.secrets.decrypt(vpn, &files[vpn]).is_ok());
    assert_eq!(renewed.could_read, ["secrets/bank.age", vpn]);
    let again = desktop.secrets.remove_computer("laptop").unwrap();
    assert!(again.could_read.is_empty());
    desktop.push(&mut host);
}

#[test]
fn a_new_list_doesnt_bring_back_a_removed_computer() {
    let mut host = Host::default();
    let (mut desktop, laptop, _) = two(&mut host);
    let old = host.files[KEYS].clone();
    desktop.secrets.remove_computer("laptop").unwrap();
    desktop.push(&mut host);

    // The list goes away, and the owner makes a new one.
    host.files.remove(KEYS);
    desktop.get_changes(&host);
    assert_eq!(desktop.secrets.access().unwrap(), Access::NotSetUp);
    let recovery = RecoveryKey::generate();
    desktop.secrets.set_up("desktop", &recovery).unwrap();
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    nas.secrets.refresh().unwrap();

    // Somebody puts the old entry into it. The desktop has really signed that one, long ago.
    let table =
        |bytes: &[u8]| -> toml::Table { std::str::from_utf8(bytes).unwrap().parse().unwrap() };
    let entry = table(&old)["computers"]["laptop"].clone();
    let mut keys = table(&host.files[KEYS]);
    let computers = keys["computers"].as_table_mut().unwrap();
    computers.insert("laptop".into(), entry);
    keys.remove("removed").unwrap();
    host.files
        .insert(KEYS.into(), toml::to_string(&keys).unwrap().into_bytes());
    for computer in [&mut desktop, &mut nas] {
        computer.get_changes(&host);
        assert_eq!(computer.secrets.computers().unwrap(), ["desktop", "nas"]);
        assert_eq!(computer.request().reason, Reason::RemovedBefore);
        computer.secrets.refresh().unwrap();
        computer
            .secrets
            .encrypt_password("bank", computer.name.as_bytes(), &For::All)
            .unwrap();
        let file = &computer.repository()["secrets/bank.age"];
        assert!(laptop.secrets.decrypt("secrets/bank.age", file).is_err());
    }
}

#[test]
fn a_removal_that_was_taken_back_on_one_computer_lasts() {
    let mut host = Host::default();
    let (mut desktop, mut laptop, _) = two(&mut host);
    let mut third = Computer::new("third");
    desktop.let_in(&mut third, &mut host);
    let before = host.files.clone();
    desktop.secrets.remove_computer("laptop").unwrap();
    desktop.push(&mut host);
    third.get_changes(&host);
    third.secrets.refresh().unwrap();

    // It was a mistake. The owner goes back to the version before and allows it again.
    desktop.set_repository(&before);
    let renewed = desktop.secrets.allow(&desktop.request()).unwrap();
    assert!(renewed.renewed.is_empty(), "it still says so in the files");
    desktop.push(&mut host);

    // The third computer has seen the removal, so it asks. Meanwhile it takes nothing away.
    third.get_changes(&host);
    assert_eq!(third.request().reason, Reason::RemovedBefore);
    assert!(third.secrets.refresh().unwrap().renewed.is_empty());
    assert!(third.secrets.unfinished().unwrap().is_empty());
    // But it gives it nothing new either. The desktop does that later, and then both leave it as it is.
    third
        .secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    third.push(&mut host);
    laptop.get_changes(&host);
    assert_eq!(laptop.password("bank").unwrap(), b"first");
    assert!(laptop.password("wifi").is_none());
    desktop.get_changes(&host);
    let renewed = desktop.secrets.refresh().unwrap();
    assert_eq!(renewed.renewed, ["secrets/wifi.age"]);
    desktop.push(&mut host);
    for computer in [&mut third, &mut laptop, &mut desktop] {
        computer.get_changes(&host);
        assert!(computer.secrets.refresh().unwrap().renewed.is_empty());
        assert_eq!(computer.password("wifi").unwrap(), b"x");
    }
}
