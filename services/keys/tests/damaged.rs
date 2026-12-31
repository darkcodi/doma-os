//! A disk that damages files, one or both of two. **What there is twice opens as if nothing had happened. What is damaged in both places says so, and
//! nothing is written over it.** Nobody has typed the 24 words here, unless the test says so, so nothing else would bring anything back.

mod common;
use common::*;
use doma_keys::*;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

type Damage<'a> = &'a dyn Fn(&Path);

/// What a disk or a power cut makes of a file.
const DAMAGES: [(&str, Damage); 5] = [
    ("gone", &|file| fs::remove_file(file).unwrap()),
    ("empty", &|file| fs::write(file, b"").unwrap()),
    ("half", &|file| {
        let good = fs::read(file).unwrap();
        fs::write(file, &good[..good.len() / 2]).unwrap();
    }),
    ("another byte", &|file| {
        let mut bytes = fs::read(file).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 4;
        fs::write(file, bytes).unwrap();
    }),
    // Btrfs knows the checksum of what it reads, and gives an error instead of something wrong.
    ("an error", &|file| {
        fs::set_permissions(file, fs::Permissions::from_mode(0o000)).unwrap();
    }),
];

/// Everything in the folder, with what is inside of its folders.
fn all(computer: &Pc) -> BTreeMap<String, Option<Vec<u8>>> {
    let (mut all, mut folders) = (BTreeMap::new(), vec![computer.path("")]);
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(&folder).unwrap().flatten() {
            let path = file.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            all.insert(path.display().to_string(), fs::read(&path).ok());
        }
    }
    all
}

fn with_a_login() -> (Pc, Id) {
    let computer = Pc::new();
    let service = computer.service();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let id = put_in(&service, login(SECRET));
    (computer, id)
}

/// The key of the entries, the one of this computer, and whom it trusts.
const SMALL: [&str; 3] = ["vault-key", "computer", "trusts"];

#[test]
fn a_damaged_key_opens_from_its_second_copy_and_is_whole_again() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let (mut computer, id) = with_a_login();
    for name in SMALL {
        let good = fs::read(computer.path(name)).unwrap();
        for place in [name.to_owned(), format!("second/{name}")] {
            for (what, damage) in DAMAGES {
                damage(&computer.path(&place));
                let service = computer.restarts();
                assert_eq!(sign_in(&service, "amber"), State::Open, "{place}: {what}");
                assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
                // Both of them, or the next damage would be the last one.
                for place in [name.to_owned(), format!("second/{name}")] {
                    assert!(
                        fs::read(computer.path(&place)).unwrap() == good,
                        "{place}: {what}"
                    );
                }
            }
        }
    }
}

#[test]
fn what_is_damaged_in_both_places_says_so_and_stays() {
    if rustix::process::getuid().is_root() {
        return;
    }
    for name in SMALL {
        // Without the last one of them: if both are gone and nothing says that they were there, that is another story.
        for (what, damage) in &DAMAGES[1..] {
            let (mut computer, _) = with_a_login();
            for place in [name.to_owned(), format!("second/{name}")] {
                damage(&computer.path(&place));
            }
            let before = all(&computer);
            for _ in 0..2 {
                let service = computer.restarts();
                assert_eq!(sign_in(&service, "amber"), State::Damaged, "{name}: {what}");
                assert!(!service.status().problem.is_empty());
                assert_eq!(all(&computer), before, "{name}: {what}");
            }
        }
    }
}

/// When something was used last, and how far the others were, isn't worth a closed vault. The list of what oo7 had only saves work.
#[test]
fn a_note_that_the_disk_cant_read_closes_nothing() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let (mut computer, id) = with_a_login();
    for name in ["seen", "here.sealed", "check", "old/list"] {
        for (what, damage) in &DAMAGES[1..] {
            if fs::read(computer.path(name)).unwrap_or_default().is_empty() {
                fs::write(computer.path(name), "a list").unwrap();
            }
            damage(&computer.path(name));
            let service = computer.restarts();
            assert_eq!(sign_in(&service, "amber"), State::Open, "{name}: {what}");
            assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
            assert!(core(&service).apps().is_ok(), "{name}: {what}");
            // For the next one.
            let mode = fs::Permissions::from_mode(0o600);
            fs::set_permissions(computer.path(name), mode).unwrap();
        }
    }
}

/// The words open the entries again, whichever of the small files is damaged in both places.
#[test]
fn the_words_repair_what_is_damaged_twice() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    let typed = |service: &_| {
        let words = words.clone();
        ask(service, Role::Window, Request::Words { words })
    };
    for name in SMALL {
        let (mut computer, id) = with_a_login();
        let service = computer.service();
        assert_eq!(sign_in(&service, "amber"), State::Open);
        assert_eq!(typed(&service), Ok(Reply::Done));
        for (what, damage) in &DAMAGES[1..] {
            for place in [name.to_owned(), format!("second/{name}")] {
                damage(&computer.path(&place));
            }
            let service = computer.restarts();
            assert_eq!(sign_in(&service, "amber"), State::Damaged, "{name}: {what}");
            assert_eq!(typed(&service), Ok(Reply::Done), "{name}: {what}");
            assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
            let service = computer.restarts();
            assert_eq!(sign_in(&service, "amber"), State::Open, "{name}: {what}");
            assert!(service.status().files_may_go(), "{name}: {what}");
        }
    }
}

fn the_only_file_in(computer: &Pc, folder: &str) -> String {
    let mut folders = vec![folder.to_owned()];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(computer.path(&folder)).unwrap().flatten() {
            let name = format!("{folder}/{}", file.file_name().to_string_lossy());
            match file.path().is_dir() {
                true => folders.push(name),
                false => found.push(name),
            }
        }
    }
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// Nobody else has an entry before the words are typed, and a password of an app is never anywhere else.
#[test]
fn a_damaged_entry_and_a_damaged_password_of_an_app_come_from_their_second_copies() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let (mut computer, id) = with_a_login();
    let service = computer.service();
    sign_in(&service, "amber");
    let app = NewEntry::new(Kind::App, "Mail").with_secret(field::SAVED, "bWFpbA==".into());
    let keep = Use::Keep {
        fields: Vec::new(),
        changes: false,
    };
    let kept = core(&service).keep(&who(Role::Program), app, false, &keep, None);
    let app = kept.unwrap().id;
    let entry = the_only_file_in(&computer, "set/entries");
    let second = entry.replacen("set/", "set/second/", 1);
    let app_file = format!("apps/{app}");
    let app_second = format!("second/apps/{app}");
    for (first, other) in [(&entry, &second), (&app_file, &app_second)] {
        let good = fs::read(computer.path(first)).unwrap();
        for place in [first, other] {
            for (what, damage) in DAMAGES {
                damage(&computer.path(place));
                let service = computer.restarts();
                assert_eq!(sign_in(&service, "amber"), State::Open);
                let shown = show(&service, &id, field::PASSWORD);
                assert_eq!(shown.as_deref(), Ok(SECRET), "{place}: {what}");
                let apps = core(&service).apps().unwrap();
                assert_eq!(apps.len(), 1, "{place}: {what}");
                for place in [first, other] {
                    let now = fs::read(computer.path(place)).unwrap();
                    assert!(now == good, "{place}: {what}");
                }
            }
        }
    }
}

/// The owner has typed the words, and there is no repository yet. So these are only here, too.
#[test]
fn a_damaged_list_or_key_of_the_set_closes_nothing_and_the_words_still_open_it() {
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    let typed = |service: &_| {
        let words = words.clone();
        ask(service, Role::Window, Request::Words { words })
    };
    let slots = ["slots.json", "slots.last.json"];
    for (lost, apps) in [
        (&["set/secrets/keys.toml"][..], &[][..]),
        (&["set/secrets/vault.age"], &[]),
        (&["for-the-words"], &slots),
        (&["set/secrets/keys.toml"], &slots),
        (&["set/secrets/vault.age"], &slots),
        // Now the words have nothing but the set.
        (
            &[
                "set/secrets/vault.age",
                "for-the-words",
                "second/for-the-words",
            ],
            &slots,
        ),
        (
            &[
                "set/secrets/keys.toml",
                "for-the-words",
                "second/for-the-words",
            ],
            &slots,
        ),
    ] {
        let (mut computer, id) = with_a_login();
        let service = computer.service();
        sign_in(&service, "amber");
        assert_eq!(typed(&service), Ok(Reply::Done));
        for name in lost {
            fs::write(computer.path(name), b"[[").unwrap();
        }
        for name in apps {
            fs::write(computer.path(name), b"{").unwrap();
        }
        let service = computer.restarts();
        let state = sign_in(&service, "amber");
        if apps.is_empty() {
            assert_eq!(state, State::Open, "{lost:?}");
        } else {
            assert_eq!(state, State::Damaged, "{lost:?}");
            assert_eq!(typed(&service), Ok(Reply::Done), "{lost:?}");
        }
        assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
        assert!(service.status().files_may_go(), "{lost:?}");
    }
}
