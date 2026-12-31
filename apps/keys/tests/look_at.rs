//! **To look at**: what each line leads to.

mod common;

use common::{World, picture};
use doma_keys::{About, Hint, NewEntry, Secret, Why, field};
use doma_keys_app::app::Keys;
use doma_keys_app::view::{MAIN, SURE};
use doma_toolkit::Harness;

fn open(world: &World) -> Harness<Keys> {
    let mut app = world.open();
    app.click("keys.place.to-look-at");
    app.wait();
    app
}

fn number(app: &Harness<Keys>) -> String {
    app.node("keys.place.to-look-at").value.unwrap_or_default()
}

#[test]
fn a_line_says_what_helps_and_goes_there() {
    let world = World::of_the_pictures();
    let mut app = open(&world);
    picture(&mut app, MAIN, "to-look-at");
    // The token that ends comes first.
    assert_eq!(app.node("keys.title").name, "crates.io");
    assert_eq!(
        app.node("keys.below-title").name,
        "Ends on 11 January 2027, in 12 days"
    );
    app.click("keys.look.edit");
    app.wait_until("its window opens", |app| app.windows().len() == 2);
    assert_eq!(app.windows()[1].title, "Edit token");
    app.activate_window("keys.editor");
    app.press("Escape");
    app.click("keys.look-at.2");
    assert_eq!(
        app.node("keys.below-title").name,
        "This password is easy to guess"
    );
    app.click("keys.look.show");
    app.wait();
    assert_eq!(app.node("keys.title").name, "Library");
}

#[test]
fn ignoring_one_takes_it_away() {
    let world = World::of_the_pictures();
    let mut app = open(&world);
    app.click("keys.look-at.1");
    app.click("keys.look.ignore");
    app.wait_until("there are two", |app| number(app) == "2");
    // The one that has moved up is chosen.
    assert_eq!(app.node("keys.title").name, "Library");
}

#[test]
fn a_lost_computer_leads_to_a_list_of_what_it_knew() {
    let world = World::of_the_pictures();
    for title in ["GitHub", "Bank", "Hetzner", "PC", "shop"] {
        world.keys.has_hint(Hint {
            id: Some(world.id(title)),
            about: About::KnownTo("laptop".into()),
        });
    }
    world.keys.wish("hint still-at-host").unwrap();
    let mut app = open(&world);
    assert_eq!(number(&app), "5");
    assert_eq!(
        app.node("keys.below-title").name,
        "The key of laptop is still at your Git host"
    );
    app.click("keys.look-at.1");
    picture(&mut app, MAIN, "to-look-at-lost");
    assert_eq!(app.node("keys.title").name, "GitHub, Bank and 3 more");
    app.click("keys.look.show");
    app.wait();
    picture(&mut app, MAIN, "only-known");
    assert_eq!(app.node("keys.status").name, "5 of 17 items");
    assert_eq!(app.node("keys.only").name, "laptop knew 5 of these.");
    app.click("keys.show-all");
    assert_eq!(app.node("keys.status").name, "17 items");
}

#[test]
fn a_password_that_doma_made_is_used_or_thrown_away() {
    let world = World::of_the_pictures();
    let made = |title: &str| {
        NewEntry::new(doma_keys::Kind::Login, title)
            .with(field::WEBSITE, "https://new.example")
            .with_secret(field::NEW_PASSWORD, Secret::new("made here"))
    };
    let (good, bad) = (world.keys.add(made("Good")), world.keys.add(made("Bad")));
    for id in [&good, &bad] {
        world.keys.has_hint(Hint {
            id: Some(id.clone()),
            about: About::NotConfirmed,
        });
    }
    let mut app = open(&world);
    picture(&mut app, MAIN, "to-look-at-new-password");
    assert_eq!(app.node("keys.title").name, "Good");
    app.click("keys.look.took-it");
    app.wait_until("it is the password", |_| {
        world.keys.value(&good, field::PASSWORD) == Some(Secret::new("made here"))
    });
    app.wait();
    assert_eq!(world.keys.value(&good, field::NEW_PASSWORD), None);
    app.click("keys.look-at.1");
    app.click("keys.look.did-not");
    app.wait_until("it is deleted", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("2")
    });
}

#[test]
fn old_passwords_of_apps_need_the_password_from_then() {
    let world = World::of_the_pictures();
    world.keys.wish("hint old-passwords").unwrap();
    let mut app = open(&world);
    app.click("keys.look.old-password");
    app.activate_window("old-password");
    picture(&mut app, "old-password", "old-password");
    app.type_text("ember");
    app.press("Return");
    app.wait_until("it has gone", |app| app.windows().len() == 1);
}

#[test]
fn nothing_to_look_at_is_said() {
    let world = World::new(doma_keys::fake::Fake::new());
    let mut app = open(&world);
    picture(&mut app, MAIN, "to-look-at-nothing");
    assert_eq!(app.node("keys.empty").name, "Everything is fine");
    for why in [
        Why::NoRepository,
        Why::NotPrivate,
        Why::NobodyKnows,
        Why::Removed,
        Why::MayNotSend,
        Why::Other,
    ] {
        world.keys.has_hint(Hint {
            id: None,
            about: About::OnlyHere(why),
        });
    }
    app.wait_until("they are there", |app| !number(app).is_empty());
    app.wait();
}

/// Nobody gets a line back, and this one has hundreds of passwords.
#[test]
fn many_at_once_are_ignored_only_after_a_question() {
    let world = World::of_the_pictures();
    for title in ["GitHub", "Bank", "Hetzner", "PC", "shop"] {
        world.keys.has_hint(Hint {
            id: Some(world.id(title)),
            about: About::KnownTo("laptop".into()),
        });
    }
    let mut app = open(&world);
    assert_eq!(app.node("keys.below-title").name, "laptop knew 5 of these");
    app.click("keys.look.ignore");
    assert_eq!(app.node("keys.sure.question").name, "Ignore all of this?");
    let more = app.node("keys.sure.more").name;
    assert!(more.starts_with("laptop knew 5 of these."), "{more}");
    picture(&mut app, SURE, "ignore-many");
    app.click("keys.sure.cancel");
    app.wait();
    assert_eq!(number(&app), "4");
    app.click("keys.look.ignore");
    app.click("keys.sure.yes");
    app.wait_until("it is gone", |app| number(app) == "3");
}

/// Somebody has set up a new computer, and the setup has no place for this question.
#[test]
fn a_computer_that_took_a_place_asks_about_the_one_before() {
    let world = World::of_the_pictures();
    world.keys.wish("hint took-a-place").unwrap();
    let mut app = open(&world);
    assert_eq!(
        app.node("keys.below-title").name,
        "Your computers had another pc before"
    );
    picture(&mut app, MAIN, "f-7-took-a-place");
    app.click("keys.look.was-lost");
    app.wait_until("it says what that one knew", |app| {
        app.node("keys.below-title").name.starts_with("pc knew")
    });
}
