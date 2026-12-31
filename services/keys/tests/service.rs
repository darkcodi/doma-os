//! The service without its sockets: the sign-in, the lock, a new password, and everything that can be wrong with its files.

mod common;
use common::*;
use doma_guard::{Answer, Grant, Kind as Sort};
use doma_keys::*;
use doma_keys_service::service::Typer;
use jiff::{Timestamp, ToSpan};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

/// The window, at nothing in particular.
const OPENS: Event = opens(None);

const fn opens(id: Option<Id>) -> Event {
    Event::Open { id, unlocks: false }
}

#[test]
fn the_first_sign_in_makes_it_and_the_next_one_opens_it() {
    let mut computer = Pc::new();
    let service = computer.service();
    assert_eq!(service.status().state, State::New);
    // Nobody but PAM makes one. A password that somebody claims to have could be any.
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::New);
    assert!(fs::read_dir(computer.path("")).unwrap().next().is_none());

    assert_eq!(sign_in(&service, "amber"), State::Open);
    let status = service.status();
    assert!(status.apps_open && status.problem.is_empty(), "{status:?}");
    assert_eq!(status.travel, Travel::NoWords);
    let id = put_in(&service, login(SECRET));
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
    computer.never_shows(SECRET);
    computer.is_never_on_the_disk("Shop");

    let service = computer.restarts();
    assert_eq!(service.status().state, State::Locked);
    assert_eq!(show(&service, &id, field::PASSWORD), Err(Refusal::Locked));
    assert_eq!(service.unlock(Typer::Window, b"ember"), State::Locked);
    assert_eq!(sign_in(&service, "amber"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
}

#[test]
fn a_new_password_opens_it_and_so_does_the_old_one_after_a_power_cut() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    service.changed(b"horse");
    service.changed(b"horse");
    drop(service);
    // The power failed before the disk had the new list of accounts.
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    // Now it is certain which one the account has.
    let service = computer.restarts();
    assert_eq!(service.unlock(Typer::Terminal, b"horse"), State::Locked);
    assert_eq!(sign_in(&service, "amber"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);

    // Three times in one session, and the disk of accounts has none of them.
    for password in ["b", "c", "d"] {
        service.changed(password.as_bytes());
    }
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
}

#[test]
fn a_password_that_was_changed_while_it_was_closed_waits_for_the_old_one() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let service = computer.restarts();
    // Root has done it with another program.
    assert_eq!(sign_in(&service, "horse"), State::OtherPassword);
    let status = service.status();
    assert!(!status.apps_open && status.is_stuck());
    // The desk opens the window for it, once.
    let desk = core(&service).desk(Vec::new());
    assert_eq!(desk.next(), Some(OPENS));
    assert_eq!(
        service.unlock(Typer::Window, b"horse"),
        State::OtherPassword
    );

    // Also after an update of the service in between.
    assert_eq!(computer.names_held(), ["typed"]);
    let service = computer.service();
    assert_eq!(service.status().state, State::OtherPassword);
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "horse"), State::Open);
    let service = computer.restarts();
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Locked);

    // `passwd` while the screen is locked, by root over the network.
    assert_eq!(sign_in(&service, "horse"), State::Open);
    service.lock();
    service.changed(b"mule");
    assert_eq!(service.status().state, State::OtherPassword);
    assert!(service.status().apps_open, "Mail goes on");
    assert_eq!(service.unlock(Typer::Screen, b"mule"), State::OtherPassword);
    assert_eq!(service.unlock(Typer::Window, b"horse"), State::Open);
    service.lock();
    assert_eq!(service.unlock(Typer::Screen, b"mule"), State::Open);

    // Changed, and right back again. What the account had for a minute never opens this.
    service.lock();
    service.changed(b"1234");
    assert_eq!(service.status().state, State::OtherPassword);
    service.changed(b"mule");
    assert_eq!(service.status().state, State::Locked);
    assert!(!computer.names_held().contains(&"typed".into()));
    assert_eq!(service.unlock(Typer::Window, b"mule"), State::Open);
    service.lock();
    assert_eq!(service.unlock(Typer::Window, b"1234"), State::Locked);
}

/// Whatever happens to `slots.json`: somebody opens it again, or it says that it can't, and nothing is ever made anew over what is there.
#[test]
fn a_file_that_is_gone_empty_or_cut_off_locks_nobody_out() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let slots = computer.path("slots.json");
    let good = fs::read(&slots).unwrap();
    let breaks: [&dyn Fn(&std::path::Path); 4] = [
        &|slots| fs::remove_file(slots).unwrap(),
        &|slots| fs::write(slots, b"").unwrap(),
        &|slots| fs::write(slots, &good[..good.len() / 2]).unwrap(),
        &|slots| fs::write(slots, vec![0; 4096]).unwrap(),
    ];
    for (at, breaks) in breaks.iter().enumerate() {
        breaks(&slots);
        let service = computer.restarts();
        assert_eq!(service.status().state, State::Locked, "{at}");
        assert_eq!(sign_in(&service, "amber"), State::Open, "{at}");
        assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
        assert_ne!(fs::read(&slots).unwrap(), b"", "it is whole again");
    }

    // Now also the last good one is gone.
    for (at, breaks) in breaks.iter().enumerate() {
        breaks(&slots);
        fs::write(computer.path("slots.last.json"), b"{").unwrap();
        let before = files(&computer);
        let service = computer.restarts();
        assert_eq!(service.status().state, State::Damaged, "{at}");
        assert_eq!(sign_in(&service, "amber"), State::Damaged, "{at}");
        // An app that hears that there is nothing makes a new key.
        assert!(!service.wait_open(true, Duration::ZERO));
        assert_eq!(core(&service).apps().err(), Some(Refusal::Locked));
        assert_eq!(files(&computer), before, "nothing was written");
        fs::write(&slots, &good).unwrap();
        assert_eq!(sign_in(&computer.restarts(), "amber"), State::Open);
    }

    // One of a newer Doma stays as it is, whatever happens.
    fs::write(&slots, r#"{"version": 2}"#).unwrap();
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    service.changed(b"horse");
    assert!(service.status().problem.contains("newer"));
    fs::remove_file(computer.path("slots.last.json")).unwrap();
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Damaged);
    assert!(service.status().problem.contains("newer"));
    assert_eq!(fs::read_to_string(&slots).unwrap(), r#"{"version": 2}"#);
}

fn files(computer: &Pc) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for file in fs::read_dir(computer.path("")).unwrap() {
        let file = file.unwrap();
        if file.file_type().unwrap().is_file() {
            let name = file.file_name().into_string().unwrap();
            all.push((name, fs::read(file.path()).unwrap()));
        }
    }
    all.sort();
    all
}

#[test]
fn what_nobody_can_open_is_put_aside_and_never_deleted() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    // While it is open, or only locked, nobody starts anew.
    let anew = |service: &_| ask(service, Role::Window, Request::StartAnew);
    assert_eq!(anew(&service), Err(Refusal::Locked));
    let slots = fs::read(computer.path("slots.json")).unwrap();
    for name in ["slots.json", "slots.last.json"] {
        fs::remove_file(computer.path(name)).unwrap();
    }
    let before = files(&computer);
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Damaged);
    computer.guard.will_say(Answer::No);
    assert_eq!(anew(&service), Err(Refusal::No));
    assert_eq!(files(&computer), before);
    assert_eq!(anew(&service), Ok(Reply::Done));
    // The password of the sign-in opens the new one at once.
    assert_eq!(service.status().state, State::Open);
    assert_eq!(
        ask(&service, Role::Window, Request::Rows { apps: false }),
        Ok(Reply::Rows(vec![]))
    );
    let aside = fs::read_dir(computer.path("")).unwrap().flatten();
    let aside: Vec<_> = aside
        .filter(|file| file.file_name().to_string_lossy().starts_with("before-"))
        .collect();
    assert_eq!(aside.len(), 1);
    for (name, bytes) in before {
        assert_eq!(fs::read(aside[0].path().join(name)).unwrap(), bytes);
    }
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);

    // Somebody remembers the password after all, and brings the folder back as docs/DOMA_KEYS.md says.
    service.signed_out();
    let before = aside[0].path();
    fs::create_dir(computer.path("before-anew")).unwrap();
    for file in fs::read_dir(computer.path("")).unwrap().flatten() {
        let name = file.file_name().into_string().unwrap();
        if !name.starts_with("before-") {
            let to = computer.path("before-anew").join(name);
            fs::rename(file.path(), to).unwrap();
        }
    }
    fs::write(before.join("slots.json"), slots).unwrap();
    for file in fs::read_dir(&before).unwrap().flatten() {
        fs::rename(file.path(), computer.path("").join(file.file_name())).unwrap();
    }
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
}

/// Whatever is lost on this disk, the 24 words bring back the entries, and the passwords of apps as long as anything can.
#[test]
fn the_words_open_what_no_password_opens_any_more() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    let other = Secret::from(doma_vault::RecoveryKey::generate().words());
    let typed = |service: &_, words: &Secret| {
        let words = words.clone();
        ask(service, Role::Window, Request::Words { words })
    };
    let for_the_words = computer.path("for-the-words");
    assert!(!for_the_words.exists());
    assert_eq!(typed(&service, &words), Ok(Reply::Done));
    let asked = computer.guard.asked();
    assert_eq!(asked.last().unwrap().program, "Set the 24 words");
    assert!(for_the_words.exists());
    let app = NewEntry::new(Kind::App, "Mail").with_secret(field::SAVED, "bWFpbA==".into());
    let keep = Use::Keep {
        fields: Vec::new(),
        changes: false,
    };
    let program = who(Role::Program);
    let kept = core(&service).keep(&program, app, false, &keep, None);
    kept.unwrap();

    for (lost, apps) in [
        // Both files with what a password opens.
        (&["slots.json", "slots.last.json"][..], 1),
        // The key of the entries. The password still opens what apps have saved.
        (&["vault-key"], 1),
        (
            &["slots.json", "slots.last.json", "vault-key", "computer"],
            1,
        ),
        // Nothing opens the main key any more. The set for the repository is still there.
        (&["slots.json", "slots.last.json", "for-the-words"], 0),
    ] {
        for name in lost {
            fs::remove_file(computer.path(name)).unwrap();
            let _ = fs::remove_file(computer.path("second").join(name));
        }
        let service = computer.restarts();
        assert_eq!(sign_in(&service, "amber"), State::Damaged, "{lost:?}");
        assert_eq!(
            typed(&service, &other),
            Err(Refusal::WrongWords),
            "{lost:?}"
        );
        let nonsense = typed(&service, &"amber amber".into());
        assert!(matches!(nonsense, Err(Refusal::Other(_))), "{nonsense:?}");
        assert_eq!(typed(&service, &words), Ok(Reply::Done), "{lost:?}");
        assert_eq!(service.status().state, State::Open);
        assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
        assert_eq!(core(&service).apps().unwrap().len(), apps, "{lost:?}");
        // The password of the sign-in opens it from then on.
        let service = computer.restarts();
        assert_eq!(sign_in(&service, "amber"), State::Open, "{lost:?}");
        assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
        assert!(for_the_words.exists());
    }
    computer.never_shows(words.reveal());
}

/// The owner has typed the 24 words in the setup of a new computer.
#[test]
fn what_the_setup_has_left_is_there_after_the_first_sign_in() {
    let computer = Pc::new();
    let words = doma_vault::RecoveryKey::generate();
    let own = std::sync::Arc::new(doma_vault::InMemory::default());
    let set = computer.folder.path().join("setup");
    let mut vault = doma_vault::Vault::begin(&set, own.clone(), "pc").unwrap();
    let at = doma_vault::Stamp {
        time: 1,
        by: "maple".into(),
    };
    let mut entry = doma_vault::Entry::new("login", at.clone());
    entry.set(field::TITLE, Some("Shop"), at.clone());
    entry.set(field::PASSWORD, Some(SECRET), at);
    vault.add(entry).unwrap();
    vault.set_words(&words, 2).unwrap();
    let packed = vault.pack(&*own, b"amber", 2).unwrap();
    fs::write(computer.path("arrive"), &packed).unwrap();
    let service = computer.service();
    assert_eq!(
        service.status().state,
        State::New,
        "it isn't damaged by that"
    );

    // Somebody has changed the password meanwhile. The file waits, and Doma Keys works.
    assert_eq!(sign_in(&service, "horse"), State::Open);
    assert!(
        service
            .status()
            .problem
            .contains("another one in the setup")
    );
    assert!(core(&service).rows().is_empty() && computer.path("arrive").exists());
    service.changed(b"amber");
    service.lock();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let rows = core(&service).rows();
    assert_eq!(rows[0].title, "Shop");
    assert_eq!(
        show(&service, &rows[0].id, field::PASSWORD).unwrap(),
        SECRET
    );
    assert!(!computer.path("arrive").exists());
    // The words open this computer, too.
    assert!(computer.path("for-the-words").exists());
    assert_ne!(service.status().travel, Travel::NoWords);
}

/// A disk that takes nothing more. A folder that nobody can write to is close enough here, and the test in the virtual machine has a full one.
#[test]
fn with_a_full_disk_nothing_is_open_that_a_restart_would_lose() {
    let mut computer = Pc::new();
    let may_write = |computer: &Pc, yes| {
        let mode = if yes { 0o700 } else { 0o500 };
        fs::set_permissions(computer.path(""), fs::Permissions::from_mode(mode)).unwrap();
    };
    if rustix::process::getuid().is_root() {
        return;
    }
    let service = computer.service();
    may_write(&computer, false);
    assert_eq!(sign_in(&service, "amber"), State::New);
    let status = service.status();
    assert!(!status.apps_open && !status.problem.is_empty());
    assert!(!service.wait_open(true, Duration::ZERO));
    may_write(&computer, true);
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let id = put_in(&service, login(SECRET));

    // What is there opens anyway.
    may_write(&computer, false);
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
    // A new password can't be written down, so it gets another chance.
    service.changed(b"horse");
    service.changed(b"horse");
    assert!(!service.status().problem.is_empty());
    may_write(&computer, true);
    service.lock();
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "horse"), State::Open);
}

#[test]
fn a_locked_screen_leaves_only_apps_names_and_what_is_allowed() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let shop = put_in(&service, login(SECRET));
    let docker = put_in(&service, token("Docker", "docker:ghcr.io", "docker-token"));
    let npm = put_in(&service, token("npm", "npm:npmjs.com", "npm-token"));
    let app = NewEntry::new(Kind::App, "Mail").with_secret(field::SAVED, "bWFpbA==".into());
    let keep = Use::Keep {
        fields: Vec::new(),
        changes: false,
    };
    let app = core(&service).keep(&who(Role::Program), app, false, &keep, None);
    let app = app.unwrap().id;
    let allowed = Grant {
        id: 7,
        kind: Sort::Key,
        item: Use::Read {
            server: "ghcr.io".into(),
        }
        .item(&docker),
        until: Timestamp::now().checked_add(1.hour()).unwrap(),
        ..Grant::default()
    };
    computer.guard.has_allowed(allowed);

    let window = core(&service).watch();
    std::thread::scope(|scope| {
        scope.spawn(|| service.lock());
        waits_for(&window, |event| *event == Event::Closing);
        let draft = Some(Secret::new("half typed"));
        let draft = Request::KeepDraft { draft };
        assert_eq!(ask(&service, Role::Window, draft), Ok(Reply::Done));
    });
    waits_for(&window, is_state(State::Locked));
    let status = service.status();
    assert!(status.apps_open && !status.is_open());
    assert_eq!(show(&service, &shop, field::PASSWORD), Err(Refusal::Locked));
    assert_eq!(show(&service, &docker, field::TOKEN), Err(Refusal::Locked));
    let own = core(&service).own_app(&who(Role::Program), &app);
    assert_eq!(own.unwrap().reveal(), "bWFpbA==");
    let titles: Vec<String> = core(&service)
        .rows()
        .into_iter()
        .map(|row| row.title)
        .collect();
    assert_eq!(titles, ["Docker"]);

    let give = |from: &str, server: &str| Request::Give {
        find: Find::From(from.into()),
        fields: Vec::new(),
        wants: Wants::Server {
            name: server.into(),
        },
    };
    let docker_token = Reply::Values(vec![("token".into(), "docker-token".into())]);
    let asked = computer.guard.asked().len();
    assert_eq!(
        ask(&service, Role::Program, give("docker:ghcr.io", "ghcr.io")),
        Ok(docker_token)
    );
    assert_eq!(
        ask(&service, Role::Program, give("npm:npmjs.com", "npmjs.com")),
        Err(Refusal::Locked)
    );
    // For another use, somebody would have to be asked, and nobody could answer.
    let print = Request::Give {
        find: Find::From("docker:ghcr.io".into()),
        fields: Vec::new(),
        wants: Wants::Print,
    };
    assert_eq!(ask(&service, Role::Program, print), Err(Refusal::Locked));
    let mut quiet = computer.guard.asked().into_iter().skip(asked);
    assert!(quiet.all(|question| question.quiet));

    // What was half typed and used is there again.
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    let draft = ask(&service, Role::Window, Request::Draft);
    assert_eq!(draft, Ok(Reply::Secret("half typed".into())));
    let used = core(&service).details(&docker).unwrap().row.used;
    assert_eq!(used.unwrap().by, "Claude Code in shop");
    assert!(core(&service).details(&npm).unwrap().row.used.is_none());
    computer.never_shows("half typed");
    computer.never_shows("docker-token");
}

#[test]
fn what_is_allowed_behind_a_locked_screen_goes_with_its_permission() {
    let computer = Pc::new();
    let service = computer.service();
    computer.spawn(doma_keys_service::lock::watch_permissions(service.clone()));
    sign_in(&service, "amber");
    let read = Use::Read {
        server: "ghcr.io".into(),
    };
    for (id, title) in [(1, "Docker"), (2, "Other")] {
        let entry = put_in(&service, token(title, &format!("docker:{title}"), "value"));
        computer.guard.has_allowed(Grant {
            id,
            kind: Sort::Key,
            item: read.item(&entry),
            until: Timestamp::now().checked_add(1.hour()).unwrap(),
            ..Grant::default()
        });
    }
    service.lock();
    let titles = || {
        let rows = core(&service).rows().into_iter();
        rows.map(|row| row.title).collect::<Vec<_>>()
    };
    assert_eq!(titles().len(), 2);
    let window = core(&service).watch();
    computer.takes_back(1);
    while titles() != ["Other"] {
        waits_for(&window, |event| *event == Event::Changed);
    }
    // A program that has ended, or 4 hours that are over.
    computer.takes_back(2);
    while !titles().is_empty() {
        waits_for(&window, |event| *event == Event::Changed);
    }
}

#[test]
fn whoever_unlocks_it_in_the_last_second_has_it_open() {
    let mut computer = Pc::new();
    computer.times.drafts = Duration::from_secs(3);
    let service = computer.service();
    sign_in(&service, "amber");
    let window = core(&service).watch();
    std::thread::scope(|scope| {
        scope.spawn(|| service.lock());
        waits_for(&window, |event| *event == Event::Closing);
        assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    });
    assert_eq!(service.status().state, State::Open);

    // And whoever locks the screen right after the sign-in, before it is open.
    service.signed_out();
    let trying = service.begins();
    service.lock();
    service.signed_in(trying, b"amber");
    assert_eq!(service.status().state, State::Locked);
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    computer.closes_with_screen = false;
    let service = computer.service();
    service.screen_is_locked();
    assert_eq!(service.status().state, State::Open);
}

#[test]
fn without_a_desktop_it_locks_and_another_desk_keeps_it_open() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let window = core(&service).watch();
    // `doma keys unlock` over SSH works without any desktop.
    std::thread::sleep(computer.times.desk * 3);
    assert_eq!(service.status().state, State::Open);

    let desk = core(&service).desk(Vec::new());
    desk.close();
    waits_for(&window, is_state(State::Locked));
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Open);

    computer.times.desk = Duration::from_secs(600);
    let service = computer.service();
    let desk = core(&service).desk(Vec::new());
    desk.close();
    let desk = core(&service).desk(Vec::new());
    assert_eq!(service.status().state, State::Open);
    // The next service knows that there was one, and waits for it, too.
    assert_eq!(computer.names_held(), ["open-with-desk"]);
    computer.times.desk = Duration::from_millis(100);
    let service = computer.service();
    let window = core(&service).watch();
    waits_for(&window, is_state(State::Locked));
    drop(desk);
}

/// Somebody signs out and in again within the 10 seconds after which a desktop counts as gone.
#[test]
fn the_end_of_the_desktop_before_doesnt_lock_the_next_sign_in() {
    let mut computer = Pc::new();
    // It is over while the password is being tried.
    computer.times.desk = Duration::from_millis(200);
    let service = computer.service();
    sign_in(&service, "amber");
    core(&service).desk(Vec::new()).close();
    service.signed_out();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    std::thread::sleep(computer.times.desk * 3);
    assert_eq!(service.status().state, State::Open);

    // With another password, the window still says what is the matter.
    core(&service).desk(Vec::new()).close();
    service.signed_out();
    assert_eq!(sign_in(&service, "horse"), State::OtherPassword);
    let desk = core(&service).desk(Vec::new());
    assert_eq!(desk.next(), Some(OPENS));
}

#[test]
fn an_update_of_the_service_asks_for_nothing_and_a_sign_out_leaves_nothing() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    assert_eq!(computer.names_held(), ["open"]);
    let service = computer.service();
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);

    // Behind a locked screen, only what apps have saved stays open.
    service.lock();
    assert_eq!(computer.names_held(), ["apps", "names"]);
    let service = computer.service();
    let status = service.status();
    assert_eq!((status.state, status.apps_open), (State::Locked, true));
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    assert_eq!(computer.names_held(), ["open"]);

    service.signed_out();
    assert!(computer.names_held().is_empty());
    assert!(!service.has_something_open() && !service.status().apps_open);
    let service = computer.service();
    assert_eq!(service.status().state, State::Locked);
    // A key from somewhere else opens nothing.
    let shelf = doma_keys_service::shelf::Shelf::at(computer.folder.path().join("notify"));
    // Nor does what only a newer Doma knows, and it must not stay with systemd after a sign-out.
    shelf.put("half", &[8; 32]);
    shelf.put("open", &[7; 32]);
    let service = computer.service();
    assert_eq!(service.status().state, State::Locked);
    assert!(computer.names_held().is_empty());
}

#[test]
fn nobody_can_try_many_passwords_or_take_out_everything() {
    let mut computer = Pc::new();
    computer.times.wrong = Duration::from_millis(200);
    let service = computer.service();
    sign_in(&service, "amber");
    service.lock();
    for _ in 0..3 {
        service.unlock(Typer::Window, b"wrong");
    }
    let begun = std::time::Instant::now();
    service.unlock(Typer::Window, b"wrong");
    service.unlock(Typer::Window, b"wrong");
    assert!(begun.elapsed() >= Duration::from_millis(600));
    // The others don't wait for that.
    assert_eq!(service.unlock(Typer::Terminal, b"amber"), State::Open);
    // A program can only try to lock it, and once is enough.
    let unlock = Request::Unlock {
        password: "amber".into(),
    };
    assert_eq!(
        ask(&service, Role::Program, unlock),
        Err(Refusal::NotForYou)
    );
    assert_eq!(ask(&service, Role::Program, Request::Lock), Ok(Reply::Done));
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    assert_eq!(
        ask(&service, Role::Program, Request::Lock),
        Err(Refusal::TooOften)
    );
    assert_eq!(ask(&service, Role::Window, Request::Lock), Ok(Reply::Done));
    let lines = computer
        .guard
        .logged()
        .into_iter()
        .filter(|line| line.program == "Locked");
    assert_eq!(lines.count(), 1);

    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    let ids: Vec<Id> = (0..21)
        .map(|at| {
            put_in(
                &service,
                token(&format!("t{at}"), &format!("x:{at}"), "value"),
            )
        })
        .collect();
    for id in &ids[..20] {
        show(&service, id, field::TOKEN).unwrap();
    }
    assert_eq!(show(&service, &ids[0], field::TOKEN).unwrap(), "value");
    assert_eq!(
        show(&service, &ids[20], field::TOKEN),
        Err(Refusal::TooOften)
    );
}

/// The password was another one in the setup, and the owner types the words here. What the setup has left isn't needed any more, and no
/// sign-in complains about it.
#[test]
fn what_the_setup_has_left_goes_once_the_words_are_typed_here() {
    let computer = Pc::new();
    let words = doma_vault::RecoveryKey::generate();
    let own = std::sync::Arc::new(doma_vault::InMemory::default());
    let set = computer.folder.path().join("setup");
    let mut vault = doma_vault::Vault::begin(&set, own.clone(), "pc").unwrap();
    vault.set_words(&words, 2).unwrap();
    let packed = vault.pack(&*own, b"amber", 2).unwrap();
    fs::write(computer.path("arrive"), &packed).unwrap();
    let service = computer.service();
    assert_eq!(sign_in(&service, "horse"), State::Open);
    let problem = service.status().problem;
    assert!(problem.contains("Computers…"), "{problem}");
    let words = Secret::from(words.words());
    let typed = ask(&service, Role::Window, Request::Words { words });
    assert_eq!(typed, Ok(Reply::Done));
    service.lock();
    assert_eq!(sign_in(&service, "horse"), State::Open);
    assert_eq!(service.status().problem, "");
    assert!(!computer.path("arrive").exists());
}

/// Whoever has closed the window about it knows it. It doesn't come back each time that the screen is unlocked.
#[test]
fn what_is_wrong_opens_the_window_once_and_again_only_for_something_new() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "horse"), State::OtherPassword);
    let desk = core(&service).desk(Vec::new());
    for typer in [Typer::Screen, Typer::Terminal] {
        assert_eq!(service.unlock(typer, b"horse"), State::OtherPassword);
    }
    core(&service).open(Some(id.clone()));
    assert_eq!(desk.next(), Some(OPENS));
    assert_eq!(desk.next(), Some(opens(Some(id))));

    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Open);
    service.lock();
    service.changed(b"mule");
    assert_eq!(service.unlock(Typer::Screen, b"mule"), State::OtherPassword);
    assert_eq!(
        waits_for(&desk, |event| matches!(event, Event::Open { .. })),
        OPENS
    );
}

/// After three wrong ones, the next one waits. Whoever locks the screen meanwhile must not have it open behind that.
#[test]
fn what_waits_after_wrong_passwords_doesnt_open_it_behind_a_locked_screen() {
    let mut computer = Pc::new();
    computer.times.wrong = Duration::from_secs(2);
    let service = computer.service();
    sign_in(&service, "amber");
    service.lock();
    for _ in 0..3 {
        service.unlock(Typer::Window, b"wrong");
    }
    std::thread::scope(|scope| {
        let begun = std::time::Instant::now();
        scope.spawn(|| service.unlock(Typer::Window, b"amber"));
        while begun.elapsed() < computer.times.wrong / 2 {
            service.lock();
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    assert_eq!(service.status().state, State::Locked);
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
}

/// One of two entries can't be written. Then the other one stays as it was, too, and nobody has half of what they wanted.
#[test]
fn many_are_deleted_together_or_not_at_all() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let first = put_in(&service, token("a", "x:a", "value"));
    let folder = |id: &Id| computer.path("set/entries").join(&id.as_str()[..1]);
    // Entries are in 16 folders.
    let second = (0..)
        .map(|at| put_in(&service, token("b", &format!("x:{at}"), "value")))
        .find(|second| folder(second) != folder(&first))
        .unwrap();
    let may_write = |mode| {
        fs::set_permissions(folder(&second), fs::Permissions::from_mode(mode)).unwrap();
    };
    let delete = || {
        let ids = vec![first.clone(), second.clone()];
        ask(&service, Role::Window, Request::Delete { ids })
    };
    let is_deleted = |id| {
        let details = core(&service).details(id).unwrap();
        details.row.deleted.is_some()
    };
    may_write(0o500);
    assert!(matches!(delete(), Err(Refusal::Other(_))));
    assert!(!is_deleted(&first) && !is_deleted(&second));
    may_write(0o700);
    assert_eq!(delete(), Ok(Reply::Done));
    assert!(is_deleted(&first) && is_deleted(&second));
}

/// With a fingerprint, for example. It can't open without the password, and Chromium throws away what it can't read.
#[test]
fn whoever_signs_in_without_a_password_is_asked_for_it_once() {
    let mut computer = Pc::new();
    computer.times.signs_in = Duration::from_millis(200);
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let service = computer.restarts();
    let desk = core(&service).desk(Vec::new());
    assert_eq!(desk.next(), Some(OPENS));

    // Another desk of the same session, and one after a sign-in with the password. Neither is a reason to ask.
    let says_nothing = |desk: std::sync::Arc<Feed>| {
        std::thread::sleep(computer.times.signs_in * 3);
        core(&service).open(Some(id.clone()));
        let opened = waits_for(&desk, |event| matches!(event, Event::Open { .. }));
        assert_eq!(opened, opens(Some(id.clone())));
    };
    says_nothing(core(&service).desk(Vec::new()));
    service.signed_out();
    sign_in(&service, "amber");
    says_nothing(core(&service).desk(Vec::new()));
}

fn put_aside(computer: &Pc) -> Vec<std::path::PathBuf> {
    let files = fs::read_dir(computer.path("")).unwrap().flatten();
    let aside = files.filter(|file| file.file_name().to_string_lossy().starts_with("before-"));
    aside.map(|file| file.path()).collect()
}

/// The question about **Start anew** can be open for minutes, and somebody remembers the old password meanwhile.
#[test]
fn what_is_open_again_isnt_put_aside() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "horse"), State::OtherPassword);
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Open);
    // Only now comes the yes.
    let late = core(&service).more(&who(Role::Window), Request::StartAnew);
    assert!(matches!(late, Err(Refusal::Other(_))), "{late:?}");
    assert_eq!(put_aside(&computer), Vec::<std::path::PathBuf>::new());
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
    // The same in the moment when the screen is locked again. The old password opens it, so nothing is lost here.
    service.lock();
    let late = core(&service).more(&who(Role::Window), Request::StartAnew);
    assert!(matches!(late, Err(Refusal::Other(_))), "{late:?}");
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "horse"), State::Open);
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
}

/// A disk that gets full while the words repair it must not leave an empty folder. The next sign-in would take that for a new computer, and
/// the words would find nothing any more.
#[test]
fn words_that_come_to_a_full_disk_open_it_once_there_is_room() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    let typed = |service: &_| {
        let words = words.clone();
        ask(service, Role::Window, Request::Words { words })
    };
    assert_eq!(typed(&service), Ok(Reply::Done));
    for name in ["slots.json", "slots.last.json", "for-the-words"] {
        fs::remove_file(computer.path(name)).unwrap();
        let _ = fs::remove_file(computer.path("second").join(name));
    }
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Damaged);
    let set_takes = |mode| {
        let mut folders = vec![computer.path("set")];
        while let Some(folder) = folders.pop() {
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
            let inside = fs::read_dir(folder).unwrap().flatten();
            folders.extend(inside.map(|one| one.path()).filter(|path| path.is_dir()));
        }
    };
    set_takes(0o500);
    let full = typed(&service);
    // With a sentence for the window.
    assert!(matches!(&full, Err(Refusal::Other(why)) if !why.is_empty()));
    assert!(!service.status().problem.is_empty());
    set_takes(0o700);
    let service = computer.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Damaged, "it isn't new");
    assert_eq!(typed(&service), Ok(Reply::Done));
    assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
}

/// How far the other computers were, or when something was used last, isn't worth a closed vault. Nobody has typed the 24 words here, so nothing
/// else would open it.
#[test]
fn a_damaged_note_closes_nothing() {
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login(SECRET));
    for name in ["seen", "here.sealed", "check"] {
        for damaged in ["", "half"] {
            fs::write(computer.path(name), damaged).unwrap();
            let service = computer.restarts();
            assert_eq!(sign_in(&service, "amber"), State::Open, "{name}");
            assert_eq!(show(&service, &id, field::PASSWORD).unwrap(), SECRET);
        }
    }
}

/// Nobody may turn off another password manager in Firefox because of an add-on that a new Firefox doesn't load any more.
#[test]
fn the_add_on_is_there_only_after_this_firefox_has_started_with_it() {
    let mut computer = Pc::new();
    computer.add_on = AddOn::NotYet;
    computer.add_on_mark = "162.0.2 abc";
    let service = computer.service();
    let begins = |service| {
        core(service).has_add_on();
        core(service).add_on_begins();
    };
    // Before the first sign-in, nothing may lie there that looks like entries.
    begins(&service);
    assert!(fs::read_dir(computer.path("")).unwrap().next().is_none());
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let service = computer.restarts();
    sign_in(&service, "amber");
    put_in(&service, login(SECRET));
    let asks = |service| match ask(service, Role::Window, Request::ToLookAt) {
        Ok(Reply::Hints(hints)) => hints.iter().any(|hint| hint.about == About::NoAddOn),
        other => panic!("{other:?}"),
    };
    assert_eq!(service.status().add_on, AddOn::NotYet);
    assert!(asks(&service));
    begins(&service);
    assert_eq!(service.status().add_on, AddOn::There);
    assert!(!asks(&service));

    // The next day, before Firefox has started.
    let service = computer.restarts();
    assert_eq!(service.status().add_on, AddOn::There);

    computer.add_on_mark = "163.0 abc";
    let service = computer.restarts();
    assert_eq!(service.status().add_on, AddOn::NotYet);
    // The Firefox from before the update still runs, and says nothing about the new one.
    core(&service).has_add_on();
    assert_eq!(service.status().add_on, AddOn::There);
    let service = computer.restarts();
    assert_eq!(service.status().add_on, AddOn::NotYet);
}
