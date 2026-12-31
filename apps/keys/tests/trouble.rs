//! What goes wrong around the window: a service that is replaced, a guard that says nothing, and a screen that locks in the wrong moment.

mod common;

use common::{Between, World, all_of, picture};
use doma_desktop::{LockState, ToProgram};
use doma_keys::fake::Fake;
use doma_keys::{
    Core, Event, NewEntry, Refusal, Reply, Request, Secret, State, Status, door, field,
};
use doma_keys_app::app::Keys;
use doma_keys_app::editor::WINDOW;
use doma_keys_app::view::{MAIN, SURE};
use doma_toolkit::*;
use serde_json::Value as Json;
use std::os::unix::net::UnixListener;
use std::time::Duration;

const PASSWORD: &str = "made-up password, 16";
const COVERED: ToProgram = ToProgram::Lock {
    state: LockState::Covered,
};
const FREE: ToProgram = ToProgram::Lock {
    state: LockState::Open,
};

fn value(app: &Harness<Keys>, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

fn open(world: &World, between: &Between) -> Harness<Keys> {
    let mut app = world.open_with(&between.place, &[], Json::Null);
    app.wait_until("it is open", |app| app.has("keys.title"));
    app.wait();
    app
}

#[test]
fn what_happened_while_the_service_was_replaced_is_there_afterwards() {
    let world = World::of_the_pictures();
    let mut between = Between::new(&world);
    let mut app = open(&world, &between);
    between.hangs_up();
    world.keys.wish("add Phone").unwrap();
    between.answers();
    app.wait_until("the new one is there", |app| {
        value(app, "keys.place.all") == "18"
    });
    // The connections of before are over, and nobody notices that.
    world.choose(&mut app, "GitHub");
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.password") == PASSWORD
    });
}

/// With `keys.close-with-screen = false`, Doma Keys stays open behind the lock screen.
#[test]
fn an_answer_that_comes_behind_the_lock_screen_shows_nothing() {
    let world = World::of_the_pictures();
    let between = Between::new(&world);
    let mut app = open(&world, &between);
    world.choose(&mut app, "GitHub");
    between.holds(true);
    app.click("keys.show.password");
    app.click("keys.copy.password");
    app.from_desktop(&COVERED);
    between.holds(false);
    app.wait();
    assert_eq!(
        world.keys.revealed().len(),
        2,
        "{:?}",
        world.keys.revealed()
    );
    assert_eq!(value(&app, "keys.field.password"), "hidden");
    assert_eq!(app.clipboard(), "");
    app.from_desktop(&FREE);
    app.wait();
    assert_eq!(value(&app, "keys.field.password"), "hidden");
    assert_eq!(app.clipboard(), "");
}

#[test]
fn behind_the_lock_screen_no_code_comes_and_no_clock_runs() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    assert_eq!(app.node("keys.field.code").name, "492 031");
    app.from_desktop(&COVERED);
    app.pass(Duration::from_secs(5));
    app.wait();
    assert!(!all_of(&app, MAIN).contains("492 031"));
    let before = app.counts().views;
    app.pass(Duration::from_secs(300));
    assert_eq!(app.counts().views, before);
    app.from_desktop(&FREE);
    app.wait_until("there is one again", |app| app.has("keys.field.code"));
}

#[test]
fn a_password_in_the_editor_hides_behind_the_lock_screen() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.click("keys.editor.password.show");
    app.wait_until("it shows", |app| {
        value(app, "keys.editor.password") == PASSWORD
    });
    app.from_desktop(&COVERED);
    app.wait();
    assert_eq!(value(&app, "keys.editor.password"), "hidden");
}

#[test]
fn without_a_guard_nobody_says_that_nothing_was_used() {
    let world = World::of_the_pictures();
    world.guard.0.lock().unwrap().fails = Some("A part of Doma doesn't answer.".into());
    let mut app = world.open();
    for place in ["log", "allowed"] {
        app.click(&format!("keys.place.{place}"));
        app.wait();
        picture(&mut app, MAIN, &format!("no-guard-{place}"));
        let said = all_of(&app, MAIN);
        for wrong in [
            "Nothing yet",
            "No program is allowed",
            "Nothing allowed",
            "0 uses",
            "0 permissions",
        ] {
            assert!(!said.contains(wrong), "{place}: {wrong}");
        }
        assert!(said.contains("A part of Doma doesn't answer."), "{said}");
    }
    app.click("keys.place.all");
    world.choose(&mut app, "PC");
    for tab in [1, 2] {
        app.click(&format!("keys.tabs.{tab}"));
        let said = all_of(&app, MAIN);
        for wrong in ["Nothing has used it", "No program is allowed"] {
            assert!(!said.contains(wrong), "{tab}: {wrong}");
        }
    }
    // It is there again.
    world.guard.0.lock().unwrap().fails = None;
    app.press("F5");
    app.pass(Duration::from_secs(2));
    app.click("keys.place.log");
    app.wait_until("the log is there", |app| {
        app.node("keys.status").name == "214 uses, 3 not allowed"
    });
}

#[test]
fn passwords_of_apps_that_are_closed_arent_gone() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.keys.set_apps_open(false);
    app.invoke(MAIN, "keys.apps", "click", None).unwrap();
    app.wait();
    assert_eq!(app.node("keys.empty").name, "They are still closed");
    world.keys.set_apps_open(true);
    app.wait_until("they are there", |app| value(app, "keys.place.apps") == "3");
}

#[test]
fn the_entries_are_there_also_if_nobody_can_say_what_to_look_at() {
    let world = World::of_the_pictures();
    let why = "The disk can't be read.";
    world.keys.has_no_hints(Some(Refusal::Other(why.into())));
    let mut app = world.open_with(&world.socket(), &[], Json::Null);
    app.wait_until("they are there", |app| app.has("keys.title"));
    app.click("keys.place.to-look-at");
    app.wait();
    let said = all_of(&app, MAIN);
    assert!(
        !said.contains("Everything is fine") && said.contains(why),
        "{said}"
    );
    world.keys.has_no_hints(None);
    app.wait_until("they are there again", |app| {
        value(app, "keys.place.to-look-at") == "3"
    });
}

/// The window would end before the service had heard it, and what somebody threw away would be there again.
#[test]
fn what_somebody_threw_away_doesnt_come_back() {
    let world = World::of_the_pictures();
    let between = Between::new(&world);
    let mut app = open(&world, &between);
    app.click("keys.new");
    app.click("keys.new.note");
    app.activate_window(WINDOW);
    app.type_text("Diary");
    app.click("keys.editor.note");
    app.type_text("nobody's business");
    app.pass(Duration::from_secs(4));
    app.wait();
    assert!(!world.draft().is_empty());
    app.close(MAIN);
    app.activate_window(SURE);
    between.holds(true);
    app.click("keys.sure.no");
    assert!(!app.has_quit(), "the service still has it");
    between.holds(false);
    app.wait_until("it has ended", |app| app.has_quit());
    assert_eq!(world.draft(), "");
}

/// A slow disk, and somebody closes the lid right after **Save**. The entry is there, and its draft was sealed a moment before the lock.
#[test]
fn what_was_saved_as_the_screen_locked_isnt_half_typed_afterwards() {
    for quits in [false, true] {
        let world = World::of_the_pictures();
        let between = Between::new(&world);
        let mut app = open(&world, &between);
        app.click("keys.new");
        app.click("keys.new.note");
        app.activate_window(WINDOW);
        app.type_text("Diary");
        app.click("keys.editor.note");
        app.type_text("nobody's business");
        between.holds_answers(true);
        match quits {
            false => app.click("keys.editor.save"),
            true => {
                app.close(MAIN);
                app.activate_window(SURE);
                app.click("keys.sure.yes");
            }
        }
        let is_there = || world.keys.rows().iter().any(|row| row.title == "Diary");
        app.wait_until("it is on the disk", |_| is_there());
        world.keys.lock();
        app.wait_until("it is locked", |app| app.has("keys.closed"));
        between.holds_answers(false);
        app.wait();
        world.keys.set_state(State::Open);
        match quits {
            false => {
                app.wait_until("it is in the list", |app| {
                    app.activate_window(MAIN);
                    app.has("keys.place.all") && value(app, "keys.place.all") == "18"
                });
                app.wait();
                assert_eq!(app.windows().len(), 1, "it asks to save it once more");
            }
            true => app.wait_until("it has ended", |app| app.has_quit()),
        }
        assert_eq!(world.draft(), "");
    }
}

#[test]
fn a_service_that_never_answers_doesnt_keep_the_window_open() {
    let world = World::of_the_pictures();
    let between = Between::new(&world);
    let mut app = open(&world, &between);
    app.click("keys.new");
    app.click("keys.new.note");
    app.activate_window(WINDOW);
    app.type_text("Diary");
    app.close(MAIN);
    app.activate_window(SURE);
    between.holds(true);
    app.click("keys.sure.no");
    app.pass(Duration::from_secs(3));
    assert!(app.has_quit());
}

#[test]
fn a_full_disk_is_said_and_what_was_typed_stays() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Bank");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.click("keys.editor.user");
    app.press("Ctrl+A");
    app.type_text("sam-2");
    world.keys.has_a_full_disk(true);
    app.click("keys.editor.save");
    app.wait_until("it says so", |app| {
        app.node("keys.editor.problem")
            .name
            .contains("The disk is full")
    });
    world.keys.has_a_full_disk(false);
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| app.windows().len() == 1);
    let user = world.keys.value(&world.id("Bank"), field::USER);
    assert_eq!(user, Some(Secret::new("sam-2")));
}

#[test]
fn keys_for_a_text_are_for_the_text() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.press("Ctrl+F");
    app.type_text("github");
    app.press("Home");
    app.press("Delete");
    app.wait();
    assert_eq!(value(&app, "keys.find"), "ithub");
    assert_eq!(value(&app, "keys.place.deleted"), "1");
    app.press("Ctrl+A");
    app.press("Ctrl+C");
    app.wait();
    assert_eq!(app.clipboard(), "ithub");
}

#[test]
fn a_kind_without_entries_leads_to_the_ways_in() {
    let keys = Fake::new();
    keys.add(NewEntry::note("Safe", Secret::new("made-up")));
    let world = World::new(keys);
    let mut app = world.open();
    for place in ["login", "ssh-key", "token", "project"] {
        app.click(&format!("keys.place.{place}"));
        app.wait();
        let said = all_of(&app, MAIN);
        let is_cut = said.lines().any(|line| line.ends_with("comes in here:"));
        assert!(!is_cut || app.has("keys.import"), "{place}: {said}");
    }
}

/// A newer service, while this window is still from before the update: it is open, and what it says about its entries can't be read here.
#[test]
fn a_service_that_nobody_here_understands_has_a_way_out() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            std::thread::spawn(move || {
                door::greet(&stream, &door::Peer::of(&stream)?)?;
                while let Some((request, _)) = door::receive::<Request>(&stream, 1 << 20)? {
                    let Request::Watch = request else {
                        let answer = serde_json::json!({"Ok": {"entries-3": []}});
                        door::send(&stream, &answer, &[])?;
                        continue;
                    };
                    door::send(&stream, &Ok::<_, Refusal>(Reply::Done), &[])?;
                    let status = Status {
                        state: State::Open,
                        ..Status::default()
                    };
                    door::send(&stream, &Event::Status(status), &[])?;
                }
                std::io::Result::Ok(())
            });
        }
    });
    let world = World::of_the_pictures();
    let mut app = world.open_with(&socket, &[], Json::Null);
    app.wait_until("it says so", |app| {
        app.has("keys.closed") && app.node("keys.closed").name == "Your entries can't be read"
    });
    picture(&mut app, MAIN, "unread");
    assert!(app.has("keys.refresh") && app.has("keys.problem"));
    assert_eq!(app.windows().len(), 1);
    assert_eq!(app.node("keys.status").name, "");
}

/// The docs say that it is there again after the screen was locked, and with a full disk it won't be.
#[test]
fn what_cant_be_kept_is_said_while_somebody_types() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.new");
    app.click("keys.new.note");
    app.activate_window(WINDOW);
    world.keys.has_a_full_disk(true);
    app.type_text("Diary");
    app.pass(Duration::from_secs(4));
    app.wait_until("it says so", |app| {
        let problem = app.node("keys.editor.problem").name;
        problem.starts_with("If the screen locks now, this is lost.") && problem.contains("full")
    });
    picture(&mut app, WINDOW, "editor-not-kept");
    // It goes on, and once there is room again, nothing is said any more.
    world.keys.has_a_full_disk(false);
    app.type_text(" of Sam");
    app.pass(Duration::from_secs(4));
    app.wait();
    assert_eq!(app.node("keys.editor.problem").name, "");
    assert!(!world.draft().is_empty());
}
