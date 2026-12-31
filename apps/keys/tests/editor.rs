//! Making entries and changing them. `DOMA_PICTURES=folder` writes pictures.

mod common;

use common::{World, all_of, picture};
use doma_keys::fake::Fake;
use doma_keys::{Core, Id, Kind, Secret, State, field};
use doma_keys_app::app::Keys;
use doma_keys_app::editor::WINDOW;
use doma_keys_app::view::{MAIN, SURE, TROUBLE};
use doma_toolkit::*;
use std::time::Duration;

const PASSWORD: &str = "made-up password, 16";

fn new(app: &mut Harness<Keys>, kind: &str) {
    app.click("keys.new");
    app.click(&format!("keys.new.{kind}"));
    app.activate_window(WINDOW);
}

fn write(app: &mut Harness<Keys>, id: &str, text: &str) {
    app.click(id);
    app.press("Ctrl+A");
    app.type_text(text);
}

fn save(app: &mut Harness<Keys>) {
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| {
        app.windows().iter().all(|window| window.key != WINDOW)
    });
    app.wait();
}

fn text(world: &World, id: &Id, name: &str) -> String {
    let value = world.keys.value(id, name);
    value
        .map(|value| value.reveal().to_owned())
        .unwrap_or_default()
}

#[test]
fn a_new_login() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "login");
    picture(&mut app, WINDOW, "editor-login-new");
    // Nothing is lost, so nobody is asked.
    app.press("Escape");
    assert_eq!(app.windows().len(), 1);

    new(&mut app, "login");
    app.click("keys.editor.save");
    assert_eq!(app.node("keys.editor.problem").name, "It needs a name.");
    app.type_text("Codeberg");
    write(&mut app, "keys.editor.website", " https://codeberg.org ");
    write(&mut app, "keys.editor.user", "sam");
    write(&mut app, "keys.editor.password", "correct horse");
    write(&mut app, "keys.editor.code", "0189 not a code");
    app.click("keys.editor.save");
    assert!(app.node("keys.editor.problem").name.len() > 5);
    picture(&mut app, WINDOW, "editor-login-wrong");
    write(&mut app, "keys.editor.code", "JBSW Y3DP EHPK 3PXP");
    save(&mut app);
    // It is chosen, wherever the list was.
    assert_eq!(app.node("keys.title").name, "Codeberg");
    let id = world.id("Codeberg");
    assert_eq!(text(&world, &id, field::PASSWORD), "correct horse");
    assert_eq!(text(&world, &id, field::WEBSITE), "https://codeberg.org");
    assert_eq!(text(&world, &id, field::CODE), "JBSW Y3DP EHPK 3PXP");
    assert!(app.has("keys.field.code"));
}

#[test]
fn a_secret_comes_only_if_somebody_wants_to_see_it() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.press("Alt+Return");
    app.activate_window(WINDOW);
    picture(&mut app, WINDOW, "editor-login");
    assert_eq!(app.windows()[1].title, "Edit login");
    write(&mut app, "keys.editor.user", "sam-too");
    save(&mut app);
    assert!(
        world.keys.revealed().is_empty(),
        "{:?}",
        world.keys.revealed()
    );
    let id = world.id("GitHub");
    assert_eq!(text(&world, &id, field::USER), "sam-too");
    assert_eq!(text(&world, &id, field::PASSWORD), PASSWORD);

    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.click("keys.editor.password.show");
    app.wait_until("it shows", |app| {
        app.node("keys.editor.password").value.as_deref() == Some(PASSWORD)
    });
    assert_eq!(world.keys.revealed(), ["GitHub: password"]);
    app.click("keys.editor.password");
    app.press("End");
    app.type_text("!");
    save(&mut app);
    assert_eq!(text(&world, &id, field::PASSWORD), format!("{PASSWORD}!"));
}

#[test]
fn what_is_typed_over_the_dots_takes_their_place() {
    for (keys, then) in [
        ("Ctrl+A", "new one"),
        ("End", "new one"),
        ("Home", "new one"),
    ] {
        let world = World::of_the_pictures();
        let mut app = world.open();
        world.choose(&mut app, "GitHub");
        app.click("keys.edit");
        app.activate_window(WINDOW);
        app.click("keys.editor.password");
        app.press(keys);
        app.type_text(then);
        save(&mut app);
        assert_eq!(
            text(&world, &world.id("GitHub"), field::PASSWORD),
            then,
            "{keys}"
        );
    }
}

#[test]
fn a_new_password_is_made_and_shows() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Library");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.click("keys.editor.password.new");
    let made = app.node("keys.editor.password").value.unwrap();
    assert_eq!(made.len(), 20);
    save(&mut app);
    let id = world.id("Library");
    assert_eq!(text(&world, &id, field::PASSWORD), made);
    // The one before is still there.
    assert_eq!(
        world
            .keys
            .details(&id)
            .unwrap()
            .fields
            .iter()
            .find(|field| field.name == "password")
            .unwrap()
            .earlier
            .len(),
        1
    );
}

#[test]
fn more_websites_have_numbers_and_one_that_goes_leaves_no_gap() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    for site in ["gist.github.com", "docs.github.com"] {
        app.click("keys.editor.add");
        app.click("keys.editor.add-website");
        app.type_text(site);
    }
    picture(&mut app, WINDOW, "editor-websites");
    save(&mut app);
    let id = world.id("GitHub");
    assert_eq!(text(&world, &id, "website 2"), "gist.github.com");
    assert_eq!(text(&world, &id, "website 3"), "docs.github.com");
}

#[test]
fn a_project_from_its_env() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "project");
    app.type_text("blog");
    write(&mut app, "keys.editor.folder", "/home/sam/Projects/blog");
    *app.clipboard() =
        "# Local\nPORT=8080\nexport DATABASE_URL=\"postgres://localhost/blog\"\n".into();
    app.click("keys.editor.paste-env");
    app.wait();
    picture(&mut app, WINDOW, "editor-project");
    app.click("keys.editor.add-value");
    app.type_text("not a name");
    app.click("keys.editor.save");
    assert!(
        app.node("keys.editor.problem")
            .name
            .contains("letters, digits and _")
    );
    app.press("Ctrl+A");

    app.type_text("API_KEY");
    save(&mut app);
    let id = world.id("blog");
    assert_eq!(text(&world, &id, "env/PORT"), "8080");
    assert_eq!(
        text(&world, &id, "env/DATABASE_URL"),
        "postgres://localhost/blog"
    );
    // It has a name and no value, so it isn't kept.
    assert_eq!(text(&world, &id, "env/API_KEY"), "");
    assert_eq!(
        text(&world, &id, field::FROM),
        "project:/home/sam/Projects/blog"
    );
}

#[test]
fn a_value_gets_another_name_and_keeps_what_it_is() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "weather-bot");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    picture(&mut app, WINDOW, "editor-values");
    let line = all_of(&app, WINDOW);
    let id = line
        .lines()
        .find(|line| line.starts_with("keys.editor.line.") && line.ends_with(".label"))
        .unwrap()
        .to_owned();
    let was = app.node(&id).value.unwrap();
    write(&mut app, &id, "TOKEN_OF_THE_BOT");
    app.wait();
    save(&mut app);
    let entry = world.id("weather-bot");
    assert_eq!(text(&world, &entry, &format!("env/{was}")), "");
    assert_eq!(
        text(&world, &entry, "env/TOKEN_OF_THE_BOT"),
        format!("made-up weather-bot {was}")
    );
    // Only this one was looked at.
    assert_eq!(world.keys.revealed(), [format!("weather-bot: env/{was}")]);
}

#[test]
fn a_token_says_what_it_is_for() {
    let world = World::new(Fake::new());
    let mut app = world.open();
    new(&mut app, "token");
    app.click("keys.editor.use");
    app.click("keys.editor.use.2");
    picture(&mut app, WINDOW, "editor-token");
    assert_eq!(
        app.node("keys.editor.title").value.as_deref(),
        Some("crates.io")
    );
    app.click("keys.editor.save");
    assert_eq!(
        app.node("keys.editor.problem").name,
        "The token itself is missing."
    );
    write(&mut app, "keys.editor.token", "made-up token");
    write(&mut app, "keys.editor.ends", "tomorrow");
    app.click("keys.editor.save");
    assert_eq!(
        app.node("keys.editor.problem").name,
        "Write the day like this: 2027-01-31."
    );
    write(&mut app, "keys.editor.ends", "2027-01-31");
    save(&mut app);
    // One forgotten password would lose it, so the first entry leads to the 24 words.
    app.wait_until("they are asked for", |app| app.active_window() == "words");
    app.close("words");
    app.activate_window(MAIN);
    let id = world.id("crates.io");
    assert_eq!(text(&world, &id, field::FROM), "cargo:crates-io");

    // The same program again would lose the first one.
    new(&mut app, "token");
    app.click("keys.editor.use");
    app.click("keys.editor.use.2");
    write(&mut app, "keys.editor.token", "another one");
    app.click("keys.editor.save");
    app.wait_until("it asks", |app| {
        app.windows().iter().any(|window| window.key == SURE)
    });
    picture(&mut app, SURE, "replace");
    app.activate_window(SURE);
    app.click("keys.sure.yes");
    app.wait_until("it is saved", |app| app.windows().len() == 1);
    assert_eq!(text(&world, &id, field::TOKEN), "another one");
}

#[test]
fn a_new_ssh_key_never_comes_out() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "ssh-key");
    picture(&mut app, WINDOW, "editor-ssh-key");
    app.type_text("Backup server");
    write(&mut app, "keys.editor.website", "backup.example");
    write(&mut app, "keys.editor.user", "sam");
    save(&mut app);
    let id = world.id("Backup server");
    assert_eq!(text(&world, &id, field::WEBSITE), "backup.example");
    assert!(world.keys.revealed().is_empty());
    assert!(
        app.node("keys.field.public-key")
            .value
            .unwrap()
            .starts_with("ssh-ed25519 ")
    );

    new(&mut app, "ssh-key");
    app.type_text("Old one");
    app.click("keys.editor.has-one");
    picture(&mut app, WINDOW, "editor-ssh-key-own");
    app.click("keys.editor.save");
    assert_eq!(
        app.node("keys.editor.problem").name,
        "The key itself is missing."
    );
}

#[test]
fn a_note_comes_with_its_text() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Wi-Fi at home");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.wait_until("it is there", |app| {
        app.node("keys.editor.note").value.as_deref() == Some("made-up name and password")
    });
    picture(&mut app, WINDOW, "editor-note");
    app.click("keys.editor.note");
    app.press("Ctrl+End");
    app.type_text(" and more");
    save(&mut app);
    let id = world.id("Wi-Fi at home");
    assert_eq!(
        text(&world, &id, field::NOTE),
        "made-up name and password and more"
    );
}

#[test]
fn what_is_half_typed_is_there_again_after_a_lock() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.password", "half a horse");
    write(&mut app, "keys.editor.note", "Changed on the train");
    // The screen locks while somebody types.
    world.keys.wish("lock").unwrap();
    app.wait_until("it is closed", |app| {
        app.has("keys.closed") && app.windows().len() == 1
    });
    app.wait();
    let all = all_of(&app, MAIN);
    assert!(!all.contains("horse") && !all.contains("train"), "{all}");
    world.keys.set_state(State::Open);
    app.wait_until("it is there again", |app| {
        app.windows().iter().any(|window| window.key == WINDOW)
    });
    app.activate_window(WINDOW);
    assert_eq!(app.windows()[1].title, "Edit login");
    app.click("keys.editor.password.show");
    assert_eq!(
        app.node("keys.editor.password").value.as_deref(),
        Some("half a horse")
    );
    save(&mut app);
    let id = world.id("GitHub");
    assert_eq!(text(&world, &id, field::PASSWORD), "half a horse");
    assert_eq!(text(&world, &id, field::NOTE), "Changed on the train");
    // Nothing of it is kept any longer.
    app.restart();
    app.wait_until("it is open", |app| app.has("keys.title"));
    app.wait();
    assert_eq!(app.windows().len(), 1);
}

#[test]
fn what_is_typed_survives_a_new_doma() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "note");
    app.type_text("Safe");
    write(&mut app, "keys.editor.note", "4 8 15 16 23 42");
    // Nobody has said that it is about to end.
    app.pass(Duration::from_secs(4));
    app.wait();
    assert!(!app.saved().to_string().contains("23 42"));
    app.restart();
    app.wait_until("it is there again", |app| {
        app.windows().iter().any(|window| window.key == WINDOW)
    });
    app.activate_window(WINDOW);
    assert_eq!(
        app.node("keys.editor.note").value.as_deref(),
        Some("4 8 15 16 23 42")
    );
    app.press("Escape");
    assert_eq!(
        app.node("keys.sure.question").name,
        "Save the changes to “Safe”?"
    );
    picture(&mut app, SURE, "unsaved");
    app.click("keys.sure.no");
    app.wait();
    assert!(world.keys.rows().iter().all(|row| row.title != "Safe"));
}

#[test]
fn whoever_closes_the_window_with_something_unsaved_is_asked() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Bank");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.user", "sam-2");
    app.close(MAIN);
    assert!(!app.has_quit());
    app.activate_window(SURE);
    app.click("keys.sure.cancel");
    assert_eq!(app.windows().len(), 2);
    app.close(MAIN);
    app.activate_window(SURE);
    app.click("keys.sure.yes");
    app.wait_until("it has ended", |app| app.has_quit());
    assert_eq!(text(&world, &world.id("Bank"), field::USER), "sam-2");
}

#[test]
fn what_an_import_has_brought_can_be_changed() {
    let world = World::of_the_pictures();
    let card = doma_keys::NewEntry::note("Card", Secret::new("made-up"))
        .with(field::WAS, "Credit card")
        .with_secret("hidden/PIN", Secret::new("1234"))
        .with("more/Bank", "Bank of Sam")
        .with(field::TAG, "money");
    world.keys.add(card);
    let mut app = world.open();
    world.choose(&mut app, "Card");
    picture(&mut app, MAIN, "general-card");
    assert!(app.has("keys.show.hidden/0") && !app.has("keys.show.hidden/PIN"));
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.wait();
    picture(&mut app, WINDOW, "editor-card");
    let all = all_of(&app, WINDOW);
    assert!(all.contains("PIN") && all.contains("Bank of Sam") && !all.contains("1234"));
    save(&mut app);
    let id = world.id("Card");
    assert_eq!(text(&world, &id, "hidden/PIN"), "1234");
    assert_eq!(world.keys.details(&id).unwrap().row.kind, Kind::Note);
}

/// Fields of 1Password and of tables have such names.
#[test]
fn a_name_with_a_space_at_its_end_loses_nothing() {
    let world = World::of_the_pictures();
    let card = doma_keys::NewEntry::login("Card", "card.example", "sam", Secret::new("made-up"))
        .with_secret("hidden/PIN ", Secret::new("1234"))
        .with_secret("hidden/PIN", Secret::new("5678"))
        .with("more/Bank ", "Bank of Sam");
    let id = world.keys.add(card);
    let mut app = world.open();
    world.choose(&mut app, "Card");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    // Nothing is different, so nobody is asked.
    app.press("Escape");
    assert_eq!(app.windows().len(), 1);
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.user", "sam-2");
    save(&mut app);
    for (name, is) in [
        ("hidden/PIN ", "1234"),
        ("hidden/PIN", "5678"),
        ("more/Bank ", "Bank of Sam"),
        (field::USER, "sam-2"),
    ] {
        assert_eq!(text(&world, &id, name), is, "{name}");
    }
}

/// Its value goes along to the new name, and for that the service has to give it away.
#[test]
fn a_value_that_doesnt_come_keeps_its_name() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "weather-bot");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    let all = all_of(&app, WINDOW);
    let is_label = |line: &&str| line.starts_with("keys.editor.line.") && line.ends_with(".label");
    let id = all.lines().find(is_label).unwrap().to_owned();
    let was = app.node(&id).value.unwrap();
    world.keys.gives_only(Some(0));
    write(&mut app, &id, "X");
    app.wait();
    let problem = app.node("keys.editor.problem").name;
    assert!(problem.contains("too often"), "{problem}");
    assert_eq!(app.node(&id).value.as_deref(), Some(&*was));
    app.click("keys.editor.save");
    app.wait();
    let entry = world.id("weather-bot");
    assert_eq!(
        text(&world, &entry, &format!("env/{was}")),
        format!("made-up weather-bot {was}")
    );
    assert_eq!(world.keys.value(&entry, "env/X"), None);
}

/// It says that others can change the entry, so nobody here may take it away.
#[test]
fn the_vault_of_others_cant_be_typed_over() {
    let world = World::of_the_pictures();
    let router = doma_keys::NewEntry::login("Router", "10.0.0.1", "sam", Secret::new("made-up"))
        .with(field::SHARED, "Family");
    let id = world.keys.add(router);
    let mut app = world.open();
    world.choose(&mut app, "Router");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    let all = all_of(&app, WINDOW);
    assert!(!all.contains("Family"), "{all}");
    write(&mut app, "keys.editor.user", "sam-2");
    save(&mut app);
    assert_eq!(text(&world, &id, field::SHARED), "Family");
    assert_eq!(text(&world, &id, field::USER), "sam-2");
}

/// Making it and saying where it is used are two steps.
#[test]
fn a_key_that_is_half_made_is_finished_and_not_made_twice() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "ssh-key");
    app.type_text("Backup server");
    write(&mut app, "keys.editor.website", "backup.example");
    world.keys.has_a_full_disk(true);
    app.click("keys.editor.save");
    app.wait_until("it says so", |app| {
        app.node("keys.editor.problem").name.contains("full")
    });
    app.wait();
    world.keys.has_a_full_disk(false);
    save(&mut app);
    let rows = world.keys.rows();
    let made = rows.iter().filter(|row| row.title == "Backup server");
    assert_eq!(made.count(), 1);
    let id = world.id("Backup server");
    assert_eq!(text(&world, &id, field::WEBSITE), "backup.example");
}

/// The first one leads there, and then the yellow line says it.
#[test]
fn only_the_first_entry_opens_the_window_of_the_words() {
    let world = World::new(Fake::new());
    let mut app = world.open();
    for (title, leads) in [("Shop", true), ("Library", false), ("Bank", false)] {
        new(&mut app, "login");
        app.type_text(title);
        save(&mut app);
        let has_words = app.windows().iter().any(|window| window.key == "words");
        assert_eq!(has_words, leads, "{title}");
        if leads {
            app.close("words");
        }
        app.activate_window(MAIN);
    }
    assert!(app.has("keys.no-words"));
}

#[test]
fn a_new_password_without_a_place_isnt_lost() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    new(&mut app, "note");
    app.activate_window(MAIN);
    app.invoke(MAIN, "keys.generator", "click", None).unwrap();
    app.activate_window("generator");
    let made = app.node("generator.password").name;
    app.click("generator.use");
    app.wait_until("somebody hears of it", |app| {
        app.windows().iter().any(|window| window.key == TROUBLE)
    });
    assert_eq!(*app.clipboard(), made);
}

/// Otherwise the next `.env` of the old folder ends up in here.
#[test]
fn a_project_that_moves_is_found_in_its_new_folder() {
    let world = World::of_the_pictures();
    let new = doma_keys::NewEntry::project("blog", "/home/sam/blog", []);
    let id = world.keys.add(new);
    let mut app = world.open();
    world.choose(&mut app, "blog");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.folder", "/home/sam/Projects/blog/");
    save(&mut app);
    assert_eq!(
        text(&world, &id, field::FROM),
        "project:/home/sam/Projects/blog"
    );
    assert_eq!(text(&world, &id, field::FOLDER), "/home/sam/Projects/blog");
}

/// The same folder is the same project. It gets the new values, and somebody has to see where they went.
#[test]
fn a_project_that_is_there_already_shows() {
    let world = World::of_the_pictures();
    let blog = doma_keys::NewEntry::project(
        "blog",
        "/home/sam/blog",
        [("PORT".to_owned(), Secret::new("80"))],
    );
    let id = world.keys.add(blog);
    let mut app = world.open();
    app.click("keys.place.note");
    app.wait();
    new(&mut app, "project");
    app.type_text("My blog");
    write(&mut app, "keys.editor.folder", "/home/sam/blog");
    *app.clipboard() = "API_KEY=made-up\n".into();
    app.click("keys.editor.paste-env");
    app.wait();
    save(&mut app);
    assert_eq!(text(&world, &id, "env/API_KEY"), "made-up");
    assert_eq!(text(&world, &id, "env/PORT"), "80");
    app.activate_window(MAIN);
    assert_eq!(app.node("keys.title").name, "blog");
}
