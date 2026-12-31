//! The window against the real service: what it types is sealed on the disk, and what it shows comes from there.

mod common;
#[path = "../../../services/keys/tests/common/mod.rs"]
mod pc;

use common::{Pretended, all_of};
use doma_keys::fake::asker;
use doma_keys::{Asker, Role, State, door};
use doma_keys_app::app::{APP, Keys};
use doma_keys_app::editor::WINDOW;
use doma_keys_app::part;
use doma_keys_app::view::{MAIN, SURE};
use doma_keys_service::service::Service;
use doma_toolkit::*;
use pc::{Pc, SECRET, sign_in};
use std::os::unix::net::UnixListener;
use std::sync::Arc;

const PASSWORD: &str = "amber";

fn window(pc: &Pc, service: &Arc<Service>) -> Harness<Keys> {
    let socket = pc.folder.path().join("owner");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let core = service.clone();
    // The guard has found out who this is.
    let who = |peer: &door::Peer| {
        Some(Asker {
            process: Some(peer.process()),
            ..asker(Role::Window)
        })
    };
    std::thread::spawn(move || door::serve(listener, core, who));
    part::at(&socket);
    let guard = Pretended::default();
    let mut app = Harness::new(APP, move |start, cx| Keys::with(guard.clone(), start, cx));
    app.wait_until("it says something", |app| {
        app.has("keys.empty") || app.has("keys.title") || app.has("keys.closed")
    });
    app
}

fn write(app: &mut Harness<Keys>, id: &str, text: &str) {
    app.click(id);
    app.press("Ctrl+A");
    app.type_text(text);
}

fn is_open(app: &Harness<Keys>, window: &str) -> bool {
    app.windows().iter().any(|open| open.key == window)
}

#[test]
fn an_entry_goes_all_the_way_to_the_disk_and_back() {
    let pc = Pc::new();
    let service = pc.service();
    let mut app = window(&pc, &service);
    assert_eq!(
        app.node("keys.closed").name,
        "Doma Keys begins with your next sign-in"
    );
    assert_eq!(sign_in(&service, PASSWORD), State::Open);
    app.wait_until("it is open and empty", |app| app.has("keys.empty"));

    app.click("keys.new");
    app.click("keys.new.login");
    app.activate_window(WINDOW);
    app.type_text("Shop");
    write(&mut app, "keys.editor.website", "https://shop.example");
    write(&mut app, "keys.editor.user", "sam");
    write(&mut app, "keys.editor.password", SECRET);
    app.click("keys.editor.save");
    // It leads to the 24 words, because nothing would bring it back without them.
    app.wait_until("it is saved", |app| {
        !is_open(app, WINDOW) && is_open(app, "words")
    });
    for window in app
        .windows()
        .iter()
        .map(|open| open.key.clone())
        .collect::<Vec<_>>()
    {
        if window != MAIN {
            app.close(&window);
        }
    }
    app.wait_until("it is in the list", |app| app.has("keys.title"));
    assert_eq!(app.node("keys.title").name, "Shop");
    assert!(app.has("keys.no-words"));
    assert!(!all_of(&app, MAIN).contains(SECRET));
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        app.node("keys.field.password").value.as_deref() == Some(SECRET)
    });
    app.click("keys.copy.password");
    app.wait_until("it is copied", |app| app.clipboard() == SECRET);

    // While somebody changes it, the screen locks.
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.user", "sam-at-home");
    app.wait();
    app.activate_window(MAIN);
    app.click("keys.lock");
    app.wait_until("it is closed", |app| app.has("keys.closed"));
    app.wait();
    assert_eq!(app.clipboard(), "");
    assert!(!all_of(&app, MAIN).contains("Shop"));
    pc.never_shows(SECRET);
    pc.is_never_on_the_disk("sam-at-home");

    app.click("keys.unlock");
    app.activate_window("unlock");
    app.type_text("ember");
    app.press("Return");
    app.wait_until("that is wrong", |app| {
        app.node("unlock.note").name == "That isn't your password."
    });
    app.click("unlock.field");
    app.type_text(PASSWORD);
    app.press("Return");
    app.wait_until("it is open, and what was typed is there", |app| {
        is_open(app, WINDOW)
    });
    app.activate_window(WINDOW);
    assert_eq!(
        app.node("keys.editor.user").value.as_deref(),
        Some("sam-at-home")
    );
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| !is_open(app, WINDOW));
    app.activate_window(MAIN);
    app.wait_until("it shows", |app| {
        app.has("keys.field.user")
            && app.node("keys.field.user").value.as_deref() == Some("sam-at-home")
    });
    app.click("keys.tabs.3");
    app.wait();
    assert!(
        app.node("keys.earlier.0")
            .name
            .starts_with("User name until")
    );
}

#[test]
fn what_is_deleted_comes_back_or_leaves_the_disk() {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, PASSWORD);
    pc::put_in(&service, pc::login(SECRET));
    pc::put_in(&service, pc::token("ghcr", "docker:ghcr.io", "made-up"));
    let mut app = window(&pc, &service);
    app.wait();
    app.press("Ctrl+F");
    app.type_text("shop");
    app.wait();
    app.click("keys.items");
    app.press("Delete");
    app.wait_until("it is deleted", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("1")
    });
    app.click("keys.place.deleted");
    app.wait();
    app.click("keys.bring-back");
    app.wait_until("it is back", |app| {
        app.node("keys.place.all").value.as_deref() == Some("2")
    });
    app.click("keys.place.login");
    app.wait();
    app.press("Delete");
    app.wait_until("it is deleted", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("1")
    });
    app.click("keys.place.deleted");
    app.wait();
    app.click("keys.erase");
    app.activate_window(SURE);
    app.click("keys.sure.yes");
    app.wait_until("it is gone", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("")
    });
}
