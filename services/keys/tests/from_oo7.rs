//! What oo7 had, with the real service instead of the made-up one: the password of the sign-in opens it, the owner's window and the desk hear of
//! it, and it goes back again. The files are from oo7's own library.

mod common;
use common::*;
use doma_guard::Answer;
use doma_keys::*;
use doma_keys_service::saved::to_bytes;
use doma_keys_service::service::{Service, Typer};
use oo7::file::UnlockedKeyring;
use std::path::Path;

fn ring(folder: &Path, password: &str, items: &[(&str, &str)]) -> Vec<OldFile> {
    let path = folder.join("login.keyring");
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    runtime.unwrap().block_on(async {
        let password = Some(oo7::Secret::text(password));
        let ring = UnlockedKeyring::load(&path, password).await.unwrap();
        for (app, secret) in items {
            let own = [("application", *app)];
            let secret = oo7::Secret::text(secret);
            ring.create_item(app, &own, secret, true).await.unwrap();
        }
        ring.write().await.unwrap();
    });
    vec![OldFile {
        name: "login.keyring".into(),
        bytes: std::fs::read(path).unwrap(),
    }]
}

/// The password of this app, if it is there.
fn of(service: &dyn Core, app: &str) -> Option<String> {
    let all = service.apps().unwrap().into_iter();
    let entry = all
        .into_iter()
        .find(|entry| apps::attributes(entry)["application"] == app)?;
    let what = Use::AppPassword {
        of: app.into(),
        label: app.into(),
        stays: false,
    };
    let values = service.click(&who(Role::Program), &entry.row.id, &what, &[field::SAVED]);
    let (_, value) = values.unwrap().pop().unwrap();
    Some(String::from_utf8(to_bytes(&value).unwrap().to_vec()).unwrap())
}

#[test]
fn the_password_of_the_sign_in_opens_what_oo7_had() {
    let home = tempfile::tempdir().unwrap();
    let file = ring(
        home.path(),
        "amber",
        &[("chromium", SECRET), ("doma-mail", "t")],
    );
    let mut computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    core(&service).take_old(file.clone());
    assert_eq!(of(core(&service), "chromium").as_deref(), Some(SECRET));
    assert!(!core(&service).old_waits());
    computer.never_shows(SECRET);
    computer.is_never_on_the_disk("chromium");
    computer.is_never_on_the_disk("GnomeKeyring");

    // The next day, without the file. The screen is locked, and Mail goes on.
    let service = computer.restarts();
    sign_in(&service, "amber");
    core(&service).take_old(Vec::new());
    service.lock();
    assert_eq!(of(core(&service), "doma-mail").as_deref(), Some("t"));
    assert_eq!(core(&service).apps().unwrap().len(), 2);
    let closed = ask(&service, Role::Window, Request::OldFiles);
    assert_eq!(closed, Err(Refusal::Locked));
    sign_in(&service, "amber");
    let back = ask(&service, Role::Window, Request::OldFiles).unwrap();
    let Reply::Files(files) = back else {
        panic!("{back:?}")
    };
    assert_eq!(files.0["login.keyring"].0, file[0].bytes);
    for role in [Role::Program, Role::Typed, Role::Desk, Role::Finder] {
        let refused = ask(&service, role, Request::OldFiles);
        assert_eq!(refused, Err(Refusal::NotForYou), "{role:?}");
    }
}

#[test]
fn another_password_is_asked_for_in_to_look_at() {
    let home = tempfile::tempdir().unwrap();
    let file = ring(home.path(), "ember", &[("chromium", SECRET)]);
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    core(&service).take_old(file);
    assert!(core(&service).old_waits() && of(core(&service), "chromium").is_none());
    let hints = || {
        let hints = ask(&service, Role::Window, Request::ToLookAt).unwrap();
        let Reply::Hints(hints) = hints else {
            panic!("{hints:?}")
        };
        hints.iter().any(|hint| hint.about == About::OldPasswords)
    };
    assert!(hints());
    let old = |password: &str| Request::OldPassword {
        password: password.into(),
    };
    assert!(ask(&service, Role::Window, old("amber")).is_err());
    assert_eq!(
        ask(&service, Role::Program, old("ember")),
        Err(Refusal::NotForYou)
    );
    assert_eq!(ask(&service, Role::Window, old("ember")), Ok(Reply::Done));
    assert!(!hints() && !core(&service).old_waits());
    assert_eq!(of(core(&service), "chromium").as_deref(), Some(SECRET));
    computer.never_shows("ember");
}

#[test]
fn a_room_has_one_key_that_nobody_else_gets_and_a_program_asks_for_a_password() {
    let mut computer = Pc::new();
    let service = computer.service();
    let room = || Request::RoomKey {
        app: "org.signal.Signal".into(),
    };
    sign_in(&service, "amber");
    let key = ask(&service, Role::Portal, room()).unwrap();
    assert_eq!(ask(&service, Role::Portal, room()).unwrap(), key);
    let service = computer.restarts();
    sign_in(&service, "amber");
    assert_eq!(ask(&service, Role::Portal, room()).unwrap(), key);
    assert_eq!(
        ask(&service, Role::Program, room()),
        Err(Refusal::NotForYou)
    );

    // The window lists it, and another program would have to ask for it.
    let entry = core(&service).apps().unwrap().remove(0);
    let what = Use::AppPassword {
        of: apps::of(&entry),
        label: entry.row.title.clone(),
        stays: false,
    };
    let ids = [entry.row.id.clone()];
    for answer in [Answer::No, Answer::Once] {
        computer.guard.will_say(answer);
        let given = core(&service).use_apps(&who(Role::Program), &ids, &what);
        assert_eq!(given.is_ok(), answer == Answer::Once, "{given:?}");
    }
    let asked = computer.guard.asked();
    assert_eq!(asked[0].wants, "have the passwords of Signal");
    assert_eq!(asked.len(), 2);
}

/// The log has room for half a year of what people do. Some apps save something new every few minutes.
#[test]
fn an_app_that_saves_all_the_time_leaves_no_line_and_nothing_behind() {
    let computer = Pc::new();
    let service = computer.service();
    sign_in(&service, "amber");
    let core = core(&service);
    let app = who(Role::Program);
    let what = Use::Keep {
        fields: Vec::new(),
        changes: false,
    };
    let new = NewEntry::new(Kind::App, "Chat").with_secret(field::SAVED, "eA==".into());
    let kept = core.keep(&app, new, false, &what, None).unwrap();
    core.own_app(&app, &kept.id).unwrap();
    let value = |text: &str| vec![(field::SAVED.to_owned(), Some(Secret::from(text)))];
    let changes = Use::Change { fields: Vec::new() };
    core.change(&app, &kept.id, value("eQ=="), &changes)
        .unwrap();
    // The owner in the window is somebody else.
    let window = who(Role::Window);
    core.change(&window, &kept.id, value("eg=="), &changes)
        .unwrap();
    core.delete(&app, std::slice::from_ref(&kept.id)).unwrap();
    let log = computer.guard.logged();
    let log: Vec<&str> = log.iter().map(|line| line.program.as_str()).collect();
    assert_eq!(log, ["Changed"]);
    assert!(core.apps().unwrap()[0].row.used.is_none());
}

/// The update arrives in the middle of a session, and nobody signs in for days. Whoever unlocks the screen has typed the same password.
#[test]
fn unlocking_the_screen_opens_what_oo7_had_as_well() {
    let home = tempfile::tempdir().unwrap();
    let file = ring(home.path(), "amber", &[("chromium", SECRET)]);
    let hints = |service: &std::sync::Arc<Service>| {
        let hints = ask(service, Role::Window, Request::ToLookAt).unwrap();
        let Reply::Hints(hints) = hints else {
            panic!("{hints:?}")
        };
        hints.iter().any(|hint| hint.about == About::OldPasswords)
    };
    let computer = Pc::new();
    let service = computer.service();
    // The desk was here first.
    std::thread::scope(|scope| {
        scope.spawn(|| core(&service).take_old(file.clone()));
        assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
    });
    assert!(!core(&service).old_waits() && !hints(&service));
    assert_eq!(of(core(&service), "chromium").as_deref(), Some(SECRET));

    // This one came when no password was at hand any more.
    let file = ring(home.path(), "amber", &[("doma-mail", "t")]);
    core(&service).take_old(Vec::new());
    core(&service).take_old(file);
    assert!(core(&service).old_waits() && hints(&service));
    service.lock();
    assert_eq!(service.unlock(Typer::Window, b"wrong"), State::Locked);
    assert!(core(&service).old_waits());
    assert_eq!(service.unlock(Typer::Window, b"amber"), State::Open);
    assert!(!core(&service).old_waits() && !hints(&service));
    assert_eq!(of(core(&service), "doma-mail").as_deref(), Some("t"));
}
