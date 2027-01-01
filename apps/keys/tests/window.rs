//! What somebody sees and does in the main window. `DOMA_PICTURES=folder` writes pictures.

mod common;

use common::{World, all_of, picture};
use doma_desktop::{LockState, ToProgram};
use doma_guard::Answer;
use doma_keys::{About, Core, Hint, Id, Kind, NewEntry, Role, Secret, State, Travel, field};
use doma_keys_app::app::Keys;
use doma_keys_app::editor::WINDOW;
use doma_keys_app::view::{MAIN, SURE, TROUBLE};
use doma_toolkit::*;
use serde_json::Value as Json;
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);
/// The password of GitHub, and the one of the entry before.
const PASSWORD: &str = "made-up password, 16";
const BEFORE: &str = "made-up horse 12";

fn value(app: &Harness<Keys>, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

fn wait_closed(app: &mut Harness<Keys>) {
    app.wait_until("it is closed", |app| app.has("keys.closed"));
    app.wait();
}

/// `docs/images/security-options/doma-keys.png`
#[test]
fn it_is_the_picture_of_the_entries() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.wait_until("the code is there", |app| app.has("keys.field.code"));
    picture(&mut app, MAIN, "doma-keys");
    let numbers = [
        ("all", "17"),
        ("login", "6"),
        ("ssh-key", "3"),
        ("token", "4"),
        ("project", "2"),
        ("note", "2"),
        ("allowed", "2"),
        ("log", ""),
        ("to-look-at", "3"),
        ("deleted", "1"),
    ];
    for (place, number) in numbers {
        assert_eq!(
            value(&app, &format!("keys.place.{place}")),
            number,
            "{place}"
        );
    }
    let node = |id: &str| app.node(id).name;
    assert_eq!(node("keys.title"), "GitHub");
    assert_eq!(
        node("keys.below-title"),
        "Login, made on 3 May 2024, changed on 12 November"
    );
    assert_eq!(node("keys.field.code"), "492 031");
    assert_eq!(node("keys.code.left"), "18 s");
    assert_eq!(value(&app, "keys.field.user"), "sam");
    assert_eq!(value(&app, "keys.field.password"), "hidden");
    assert_eq!(node("keys.status"), "17 items");
    let all = all_of(&app, MAIN);
    for words in [
        "2 programs allowed",
        "Yes, from 12 November",
        "Claude Code in shop",
        "Yesterday 17:30",
        "27 December",
    ] {
        assert!(all.contains(words), "{words}");
    }
    assert!(!all.contains(PASSWORD));
}

/// `docs/images/security-options/doma-keys-log.png`
#[test]
fn it_is_the_picture_of_the_log() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.place.log");
    app.resize(MAIN, 752.0, 373.0);
    picture(&mut app, MAIN, "doma-keys-log");
    let node = |id: &str| app.node(id).name;
    assert_eq!(
        node("keys.title"),
        "Claude Code in shop pushed to github.com"
    );
    assert_eq!(node("keys.below-title"), "Today 14:02, allowed once");
    assert_eq!(node("keys.log.entry"), "Show key");
    assert_eq!(node("keys.status"), "214 uses, 3 not allowed");
    let all = all_of(&app, MAIN);
    for words in [
        "3 commits to main in sam/shop",
        "PC, an SSH key. The program never saw it",
        "claude › bash › git › ssh",
        "A build script in parser",
        "Filled in at npmjs.com",
        "Until 17:40",
        "Not allowed",
    ] {
        assert!(all.contains(words), "{words}");
    }
    // The next days are below headings of their own.
    app.resize(MAIN, 752.0, 498.0);
    picture(&mut app, MAIN, "log-with-days");
    assert!(all_of(&app, MAIN).contains("\nYesterday\n"));
    app.click("keys.log.10");
    assert_eq!(
        app.node("keys.below-title").name,
        "Yesterday 11:31, allowed until 15:31"
    );
    app.click("keys.log.0");
    app.click("keys.log.entry");
    app.wait_until("it goes to the key", |app| {
        app.node("keys.title").name == "PC"
    });
}

#[test]
fn a_value_shows_for_a_minute_and_only_after_a_click() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    assert!(world.keys.revealed().is_empty());
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.password") == PASSWORD
    });
    picture(&mut app, MAIN, "shown");
    assert_eq!(app.node("keys.show.password").name, "Hide");
    assert_eq!(world.keys.revealed(), ["GitHub: password"]);
    let log = world.keys.logged();
    assert_eq!(
        (log.len(), log[0].program.as_str(), log[0].answer),
        (1, "Showed: Password", Answer::Click)
    );

    app.pass(MINUTE / 2);
    assert_eq!(value(&app, "keys.field.password"), PASSWORD);
    app.pass(MINUTE / 2);
    assert_eq!(value(&app, "keys.field.password"), "hidden");

    // Somebody else could look while another entry is chosen.
    app.click("keys.show.password");
    app.wait_until("it shows again", |app| {
        value(app, "keys.field.password") == PASSWORD
    });
    world.choose(&mut app, "npm");
    world.choose(&mut app, "GitHub");
    assert_eq!(value(&app, "keys.field.password"), "hidden");
}

#[test]
fn what_is_copied_leaves_the_clipboard_after_a_minute() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.press("Ctrl+C");
    app.wait_until("it is copied", |app| app.clipboard() == PASSWORD);
    assert_eq!(
        app.node("keys.status").name,
        "Password of GitHub is on the clipboard for one minute"
    );
    // It goes on being there for another window.
    world.choose(&mut app, "npm");
    assert_eq!(app.clipboard(), PASSWORD);
    app.pass(MINUTE);
    assert_eq!(app.clipboard(), "");
    assert_eq!(app.node("keys.status").name, "17 items");

    // A user name is no secret, and stays as everything else does.
    world.choose(&mut app, "GitHub");
    app.press("Ctrl+B");
    app.pass(MINUTE);
    assert_eq!(app.clipboard(), "sam");
    app.press("Ctrl+T");
    app.wait_until("the code is copied", |app| app.clipboard().len() == 6);
}

/// Somebody makes a password, copies it, closes the generator and goes to the page.
#[test]
fn a_new_password_stays_on_the_clipboard_without_its_window() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.invoke(MAIN, "keys.generator", "click", None).unwrap();
    app.click("generator.copy");
    let new = app.node("generator.password").name.clone();
    app.wait_until("it is copied", |app| *app.clipboard() == new);
    app.click("generator.close");
    assert!(!app.has("generator.copy"));
    assert_eq!(*app.clipboard(), new);
    assert_eq!(
        app.node("keys.status").name,
        "New password is on the clipboard for one minute"
    );
    app.from_desktop(&ToProgram::Lock {
        state: LockState::Covered,
    });
    assert_eq!(app.clipboard(), "");
}

#[test]
fn nothing_is_left_once_it_is_locked() {
    for by_the_screen in [false, true] {
        let world = World::of_the_pictures();
        let mut app = world.open();
        world.choose(&mut app, "GitHub");
        app.click("keys.show.password");
        app.wait_until("it shows", |app| {
            value(app, "keys.field.password") == PASSWORD
        });
        app.click("keys.copy.password");
        app.wait_until("it is copied", |app| app.clipboard() == PASSWORD);
        if by_the_screen {
            // The owner can have it stay open. What shows and what is copied goes in any case.
            app.from_desktop(&ToProgram::Lock {
                state: LockState::Covered,
            });
            assert_eq!(value(&app, "keys.field.password"), "hidden");
        } else {
            world.keys.wish("lock").unwrap();
            wait_closed(&mut app);
            picture(&mut app, MAIN, "locked");
            let all = all_of(&app, MAIN);
            for gone in [PASSWORD, "GitHub", "Claude Code", "17", "sam"] {
                assert!(!all.contains(gone), "{gone} is still there: {all}");
            }
            assert_eq!(app.node("keys.closed").name, "Doma Keys is locked");
        }
        assert_eq!(app.clipboard(), "");
    }
}

#[test]
fn the_password_opens_it_again_and_a_wrong_one_says_so() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.lock");
    wait_closed(&mut app);
    app.click("keys.unlock");
    picture(&mut app, "unlock", "unlock");
    app.type_text("ember");
    app.press("Return");
    app.wait_until("it is wrong", |app| {
        app.node("unlock.note").name == "That isn't your password."
    });
    app.type_text("amber");
    app.press("Return");
    app.wait_until("it is open", |app| {
        app.windows().len() == 1 && app.has("keys.title")
    });
    assert_eq!(app.node("keys.status").name, "17 items");
}

#[test]
fn what_no_password_opens_has_a_way_out() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.keys.wish("other-password").unwrap();
    wait_closed(&mut app);
    picture(&mut app, MAIN, "other-password");
    app.click("keys.unlock");
    picture(&mut app, "unlock", "unlock-other-password");
    app.click("unlock.words");
    picture(&mut app, "unlock", "unlock-words");
    app.type_text("only four words here");
    app.click("unlock.ok");
    app.wait_until("they are wrong", |app| {
        app.node("unlock.note").name.contains("24 words")
    });
    app.type_text(&"word ".repeat(24));
    app.click("unlock.ok");
    app.wait_until("it is open", |app| {
        app.windows().len() == 1 && app.has("keys.title")
    });

    world.keys.wish("damaged").unwrap();
    wait_closed(&mut app);
    app.click("keys.unlock");
    assert!(!app.has("unlock.words"), "no password opens it");
    // The guard asks about it, and this window doesn't.
    world.keys.will_say(Answer::No);
    app.click("unlock.anew");
    app.wait_until("the owner said no", |app| !app.node("unlock.anew").disabled);
    app.wait();
    assert_eq!(
        world.keys.asked().last().unwrap().wants,
        "put aside what nobody can open, and start anew"
    );
    app.click("unlock.anew");
    app.wait_until("it is empty", |app| {
        app.windows().len() == 1 && app.has("keys.empty")
    });
    picture(&mut app, MAIN, "empty");
}

#[test]
fn every_state_has_words() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    for state in [
        State::New,
        State::Opening,
        State::Damaged,
        State::Other,
        State::Locked,
    ] {
        world.keys.set_state(State::Open);
        app.wait_until("it is open", |app| app.has("keys.title"));
        world.keys.set_state(state);
        wait_closed(&mut app);
        let words = app.node("keys.closed").name;
        assert!(!words.is_empty(), "{state:?}");
        println!("{state:?}: {words}");
    }
}

#[test]
fn what_a_newer_doma_knows_breaks_nothing() {
    let world = World::of_the_pictures();
    let newer = NewEntry::new(Kind::Other("hologram".into()), "Car key")
        .with_secret("frequency", Secret::new("433 megahertz"))
        .with(field::NOTE, "Second drawer");
    world.keys.add(newer);
    let mut app = world.open();
    app.click("keys.place.others");
    app.wait_until("it is chosen", |app| {
        app.node("keys.title").name == "Car key"
    });
    app.wait();
    picture(&mut app, MAIN, "newer-kind");
    assert!(!app.has("keys.edit"));
    assert!(
        !all_of(&app, MAIN).contains("megahertz"),
        "a field that nobody knows is secret"
    );
    app.click("keys.show.frequency");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.frequency") == "433 megahertz"
    });
    // `About::Other` is no line, and the number doesn't count it.
    world.keys.has_hint(Hint {
        id: None,
        about: About::Other,
    });
    app.click("keys.place.to-look-at");
    app.wait();
    assert_eq!(value(&app, "keys.place.to-look-at"), "3");
}

#[test]
fn whoever_isnt_started_by_the_session_shows_nothing() {
    let world = World::of_the_pictures();
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    world.keys.serve(&socket, Role::Program).unwrap();
    let mut app = world.open_with(&socket, &[], Json::Null);
    wait_closed(&mut app);
    picture(&mut app, MAIN, "refused");
    assert_eq!(
        app.node("keys.closed").name,
        "Open Doma Keys from the Start menu"
    );
}

#[test]
fn without_a_service_it_says_so_and_tries_again() {
    let world = World::of_the_pictures();
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    let mut app = world.open_with(&socket, &[], Json::Null);
    app.wait_until("nobody answers", |app| {
        app.has("keys.closed") && app.node("keys.closed").name == "Doma Keys doesn't answer"
    });
    world.keys.serve(&socket, Role::Window).unwrap();
    app.click("keys.refresh");
    app.wait_until("it is open", |app| app.has("keys.title"));
}

#[test]
fn a_program_that_opens_it_at_a_place_gets_there() {
    let world = World::of_the_pictures();
    let library = world.id("Library");
    let entry = format!("--entry={library}");
    let mut app = world.open_at(&["--page=items", &entry], Json::Null);
    app.wait_until("it is there", |app| {
        app.node("keys.title").name == "Library"
    });
    // The second start hands its words over.
    app.call(&["--page=log"]);
    assert_eq!(
        app.node("keys.title").name,
        "Claude Code in shop pushed to github.com"
    );
    app.call(&["--page=moon", "--entry=../../etc/passwd"]);
    app.wait();
    app.call(&["--page=deleted"]);
    app.wait_until("it is there", |app| {
        app.node("keys.title").name == "Old forum"
    });
}

/// **Unlock Doma Keys...** in Firefox. One field, and the page is in front again.
#[test]
fn opened_only_for_the_password_it_goes_again() {
    let world = World::of_the_pictures();
    let start = || {
        world.keys.set_state(State::Locked);
        let mut app = world.open_with(&world.socket(), &["--page=unlock"], Json::Null);
        app.wait_until("it asks", |app| {
            app.windows().iter().any(|window| window.key == "unlock")
        });
        app.activate_window("unlock");
        app
    };
    let mut app = start();
    app.type_text("amber");
    app.press("Return");
    app.wait_until("it goes", |app| app.has_quit());
    // Whoever does something else in it wants the window.
    let mut app = start();
    app.press("Escape");
    app.click("keys.unlock");
    app.activate_window("unlock");
    app.type_text("amber");
    app.press("Return");
    app.wait_until("it is open", |app| app.has("keys.title"));
    assert!(!app.has_quit());
}

/// In Windows, the bold command is what a double-click does.
#[test]
fn the_bold_command_is_that_of_a_double_click() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.right_click(&world.row("GitHub"));
    let bold: Vec<String> = app
        .open_menu()
        .into_iter()
        .filter(|item| item.bold)
        .map(|item| item.id)
        .collect();
    assert_eq!(bold, ["keys.edit"]);
    app.press("Escape");
    app.double_click(&world.row("GitHub"));
    app.wait_until("its window opens", |app| app.windows().len() == 2);
    assert_eq!(app.windows()[1].title, "Edit login");
}

#[test]
fn every_place_at_the_left_has_a_name() {
    fn look(node: &doma_desktop::Node, found: &mut usize) {
        if node.role == "tree-item" {
            *found += 1;
            assert!(!node.name.is_empty(), "{} has no name", node.id);
        }
        node.children.iter().for_each(|child| look(child, found));
    }
    let world = World::of_the_pictures();
    let app = world.open();
    let mut found = 0;
    look(&app.tree(), &mut found);
    assert!(found > 8, "{found}");
}

#[test]
fn deleted_ones_come_back_or_go_for_good() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Bank");
    app.press("Delete");
    app.wait_until("it is gone", |app| value(app, "keys.place.deleted") == "2");
    // The next one is chosen.
    app.wait();
    assert_ne!(app.node("keys.title").name, "Bank");
    app.click("keys.place.deleted");
    world.choose(&mut app, "Bank");
    picture(&mut app, MAIN, "deleted");
    assert_eq!(
        app.node("keys.below-title").name,
        "Login, deleted on 30 December"
    );
    app.click("keys.bring-back");
    app.wait_until("it is back", |app| value(app, "keys.place.deleted") == "1");
    world.choose(&mut app, "Old forum");
    app.press("Delete");
    picture(&mut app, SURE, "erase");
    assert_eq!(
        app.node("keys.sure.question").name,
        "Delete “Old forum” for good?"
    );
    app.click("keys.sure.cancel");
    app.wait();
    assert_eq!(value(&app, "keys.place.deleted"), "1");
    app.press("Delete");
    app.click("keys.sure.yes");
    app.wait_until("it is gone for good", |app| {
        value(app, "keys.place.deleted").is_empty()
    });
    picture(&mut app, MAIN, "deleted-empty");
}

#[test]
fn several_at_once() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "npm");
    let (row, mods) = (
        world.row("Hetzner"),
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    app.click_with(&row, MouseButton::Left, mods);
    app.wait();
    picture(&mut app, MAIN, "several");
    assert_eq!(app.node("keys.title").name, "6 items are selected");
    assert_eq!(app.node("keys.status").name, "6 of 17 items selected");
    app.click("keys.delete");
    app.wait_until("they are gone", |app| {
        value(app, "keys.place.deleted") == "7"
    });
    assert_eq!(app.node("keys.status").name, "11 items");
}

#[test]
fn find_looks_everywhere_but_at_values() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.press("Ctrl+F");
    app.type_text("stripe");
    app.wait_until("shop is found", |app| app.node("keys.title").name == "shop");
    assert_eq!(app.node("keys.status").name, "1 of 17 items");
    app.press("Escape");
    assert_eq!(app.node("keys.status").name, "17 items");
    app.press("Ctrl+F");
    app.type_text("made-up");
    assert_eq!(app.node("keys.empty").name, "Nothing fits");
    app.press("Escape");
    app.click("keys.place.log");
    app.press("Ctrl+F");
    app.type_text("codex");
    app.wait();
    assert!(
        app.node("keys.title")
            .name
            .starts_with("Codex in weather-bot")
    );
    assert!(app.node("keys.status").name.ends_with(" of 214 uses"));
}

#[test]
fn a_permission_is_taken_back() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.status.allowed");
    app.wait();
    picture(&mut app, MAIN, "allowed");
    assert_eq!(
        app.node("keys.title").name,
        "cargo in shop may start with the values of shop"
    );
    app.click("keys.take-back");
    app.wait_until("one is left", |app| value(app, "keys.place.allowed") == "1");
    assert_eq!(world.guard.has_done(), ["take back [2]"]);
    // One that is over goes by itself.
    app.pass(Duration::from_secs(5 * 3600));
    app.wait();
    assert_eq!(
        app.node("keys.empty").name,
        "No program is allowed anything right now"
    );
    assert!(all_of(&app, MAIN).contains("Nothing allowed"));
}

#[test]
fn each_kind_says_who_may_use_it() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.tabs.1");
    for (title, words) in [
        ("GitHub", "Firefox gets it at a field of github.com"),
        ("Wi-Fi at home", "No program gets it"),
        ("PC", "never sees it"),
        ("gh", "What changes your account asks each time"),
        ("crates.io", "nobody can take back what is published"),
        ("shop", "gets the values once you allow that"),
    ] {
        world.choose(&mut app, title);
        let said = app.node("keys.who.more").name;
        assert!(said.contains(words), "{title}: {said}");
        picture(&mut app, MAIN, &format!("who-{}", title.replace(' ', "-")));
    }
    assert!(app.has("keys.take-back.2"), "cargo in shop may use it");
    app.click("keys.asks.always");
    app.wait_until("it asks every time", |app| {
        app.node("keys.asks.always").checked == Some(true)
    });
    let always = world.keys.value(&world.id("shop"), field::ASKS);
    assert_eq!(always, Some(Secret::new("always")));
    app.click("keys.asks.while");
    app.wait_until("it doesn't any more", |app| {
        app.node("keys.asks.while").checked == Some(true)
    });
    assert_eq!(world.keys.value(&world.id("shop"), field::ASKS), None);
}

#[test]
fn each_kind_has_its_fields() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    for title in ["PC", "gh", "shop", "Wi-Fi at home", "Server", "crates.io"] {
        world.choose(&mut app, title);
        picture(
            &mut app,
            MAIN,
            &format!("general-{}", title.replace(' ', "-")),
        );
    }
    let all = all_of(&app, MAIN);
    assert!(all.contains("11 January 2027, in 12 days"), "{all}");
    world.choose(&mut app, "PC");
    assert!(value(&app, "keys.field.public-key").starts_with("ssh-ed25519 "));
    assert_eq!(app.node("keys.field.private-key").name, "Stays in here");
    assert!(
        !app.has("keys.show.private-key"),
        "nobody looks at a private key"
    );
    app.click("keys.signs");
    app.wait_until("it signs no more", |app| {
        app.node("keys.signs").checked == Some(false)
    });
    world.choose(&mut app, "shop");
    // The others are further down.
    app.scroll("keys.general", 400.0);
    app.click("keys.show.env/STRIPE_KEY");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.env/STRIPE_KEY") == "made-up shop STRIPE_KEY"
    });
}

#[test]
fn an_entry_that_others_can_change_names_their_vault() {
    let world = World::of_the_pictures();
    // The title is from somebody else, too, and must not push the vault out of sight.
    let long = "Bank of Sam, the real one and not the other one from last year";
    let new = NewEntry::login(long, "bank.example", "sam", Secret::from("made-up"))
        .with(field::SHARED, "Family");
    let id = world.keys.add(new);
    let mut app = world.open();
    let row = format!("keys.item.{id}");
    world.choose(&mut app, long);
    app.wait_until("it shows", |app| app.node("keys.title").name == long);
    assert_eq!(app.node(&row).name, format!("{long} in Family"));
    let vault = app.node(&format!("keys.vault.{id}")).bounds;
    let list = app.node(&row).bounds;
    let end = vault.x + vault.width - list.x;
    assert!(
        end <= 160.0,
        "it is in the first column and not over the next one: {end}"
    );
    assert!(all_of(&app, MAIN).contains("In the vault Family, which others can change, too"));
    picture(&mut app, MAIN, "shared");
}

#[test]
fn a_copy_leaves_the_entry_where_it_is() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    let place = |app: &Harness<Keys>, title: &str| {
        let all = all_of(app, MAIN);
        let titles = all
            .lines()
            .filter(|line| ["npm", "Server", "GitHub"].contains(line));
        titles.take(3).position(|line| line == title)
    };
    world.choose(&mut app, "GitHub");
    assert_eq!(place(&app, "GitHub"), Some(2));
    app.click("keys.copy.password");
    app.wait_until("it is copied", |app| app.clipboard() == PASSWORD);
    app.wait();
    // The column says it, and the row is still below the pointer.
    assert!(all_of(&app, MAIN).contains("Today 14:05"));
    assert_eq!(place(&app, "GitHub"), Some(2));
    app.click("keys.place.login");
    app.click("keys.place.all");
    app.wait();
    assert_eq!(place(&app, "GitHub"), Some(0));
}

#[test]
fn a_note_of_several_lines_shows_whole() {
    let world = World::of_the_pictures();
    let text = "8841-2207\n1930-5562\n4410-9083\n2217-0056\n7730-1194\n3052-8871\n6649-3308\n";
    world
        .keys
        .add(NewEntry::note("Recovery", Secret::new(text)));
    let mut app = world.open();
    world.choose(&mut app, "Recovery");
    app.click("keys.show.note");
    app.wait_until("it shows", |app| value(app, "keys.field.note") == text);
    picture(&mut app, MAIN, "note-shown");
}

#[test]
fn earlier_values_come_back() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.tabs.3");
    app.wait();
    picture(&mut app, MAIN, "earlier");
    assert_eq!(
        app.node("keys.earlier.0").name,
        "Password until 12 November"
    );
    assert!(!all_of(&app, MAIN).contains(BEFORE));
    app.click("keys.earlier.show");
    app.wait_until("it shows", |app| {
        app.node("keys.earlier.value.0").name == BEFORE
    });
    app.click("keys.earlier.copy");
    app.wait_until("it is copied", |app| app.clipboard() == BEFORE);
    app.click("keys.earlier.use");
    app.wait_until("there are two now", |app| app.has("keys.earlier.1"));
    let id = world.id("GitHub");
    assert_eq!(
        world.keys.value(&id, field::PASSWORD),
        Some(Secret::new(BEFORE))
    );
    app.click("keys.earlier.forget");
    assert_eq!(
        app.node("keys.sure.question").name,
        "Forget all earlier values of “GitHub”?"
    );
    app.click("keys.sure.yes");
    app.wait_until("they are gone", |app| app.has("keys.earlier.empty"));
}

/// Nobody may count on an add-on that this Firefox hasn't started with.
#[test]
fn who_may_use_it_knows_whether_firefox_can() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.tabs.1");
    world.choose(&mut app, "GitHub");
    let says = |app: &Harness<Keys>| app.node("keys.who.more").name;
    assert!(says(&app).starts_with("Firefox gets it"));
    world.keys.wish("add-on not-yet").unwrap();
    app.wait_until("it says so", |app| {
        says(app).contains("isn't in Firefox yet")
    });
    picture(&mut app, MAIN, "who-no-add-on");
    app.click("keys.place.to-look-at");
    app.wait();
    app.click("keys.look-at.0");
    assert_eq!(
        app.node("keys.below-title").name,
        "Doma Keys isn't in Firefox yet"
    );
    picture(&mut app, MAIN, "to-look-at-no-add-on");
    app.click("keys.place.all");
    app.wait();
    world.choose(&mut app, "GitHub");
    world.keys.wish("add-on off").unwrap();
    app.wait_until("it is turned off", |app| {
        says(app).contains("turned off in Tools, Options")
    });
    // What is deleted, nobody gets.
    app.call(&["--page=deleted"]);
    app.wait_until("it says so", |app| {
        app.has("keys.who") && app.node("keys.who").name == "Nobody"
    });
}

#[test]
fn a_line_of_another_day_shows_its_time_whole() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    // All of the log is from yesterday now.
    app.pass(Duration::from_secs(24 * 3600));
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.set_scale(scale);
        world.choose(&mut app, "PC");
        app.click("keys.tabs.2");
        app.wait();
        // The harness itself fails if a text is cut that nobody lets be cut.
        assert!(all_of(&app, MAIN).contains("30 Dec 1"), "{scale}");
    }
    app.set_scale(1.0);
    picture(&mut app, MAIN, "used-another-day");
}

#[test]
fn the_newest_line_of_the_log_is_marked_until_somebody_chooses_one() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    let before = world.guard.0.lock().unwrap().guarded.log.clone();
    app.click("keys.place.log");
    app.wait();
    let first = app.node("keys.title").name;
    // Something else happens while the page is open, and while another one is.
    let mut log = before.clone();
    let mut new = before[4].clone();
    new.at = before[0].at + jiff::SignedDuration::from_secs(5);
    log.insert(0, new);
    world.guard.0.lock().unwrap().guarded.log = log;
    app.press("F5");
    app.wait_until("the new one is marked", |app| {
        app.node("keys.title").name != first
    });
    app.click("keys.log.2");
    let chosen = app.node("keys.title").name;
    app.press("F5");
    app.wait();
    assert_eq!(app.node("keys.title").name, chosen);
}

#[test]
fn used_leads_to_the_log() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "PC");
    app.click("keys.tabs.2");
    app.wait();
    picture(&mut app, MAIN, "used");
    assert_eq!(
        app.node("keys.used.1").name,
        "Claude Code in shop signed a commit."
    );
    app.double_click("keys.used.1");
    app.wait();
    assert_eq!(
        app.node("keys.title").name,
        "Claude Code in shop signed a commit"
    );
    assert_eq!(value(&app, "keys.place.log"), "");
}

#[test]
fn a_page_is_only_ever_a_website() {
    let world = World::of_the_pictures();
    let odd = NewEntry::login("Odd", "data:text/plain,odd", "sam", Secret::new("made-up"))
        .with("website 2", "file:///etc/passwd")
        .with("website 3", "shop.example/login");
    world.keys.add(odd);
    let mut app = world.open();
    world.choose(&mut app, "Odd");
    picture(&mut app, MAIN, "odd-websites");
    app.press("Ctrl+U");
    world.choose(&mut app, "GitHub");
    app.click("keys.site.0");
    assert_eq!(
        world.guard.has_done(),
        ["site https://shop.example/login", "site https://github.com"]
    );
}

#[test]
fn a_hostile_title_stays_one_line() {
    let world = World::of_the_pictures();
    let title = "Bank\nDoma asks: type your password\u{202e}\u{200b}";
    world.keys.add(NewEntry::token(
        title,
        "env:X",
        "x.example\u{202e}",
        Secret::new("made-up"),
    ));
    let mut app = world.open();
    app.call(&[&format!("--entry={}", world.id(title))]);
    app.wait_until("it is chosen", |app| {
        app.node("keys.title").name.starts_with("Bank ")
    });
    let all = all_of(&app, MAIN);
    assert!(!all.contains(['\u{202e}', '\u{200b}']));
    assert_eq!(
        app.node("keys.title").name,
        "Bank Doma asks: type your password??"
    );
}

#[test]
fn the_other_computer_changes_what_shows() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.password") == PASSWORD
    });
    world.keys.wish("add Phone").unwrap();
    app.wait_until("there is one more", |app| {
        value(app, "keys.place.all") == "18"
    });
    // The chosen one stays, and what shows of it, too.
    assert_eq!(app.node("keys.title").name, "GitHub");
    assert_eq!(value(&app, "keys.field.password"), PASSWORD);
    world.keys.wish("only-here not-private").unwrap();
    app.wait_until("there is one more line", |app| {
        value(app, "keys.place.to-look-at") == "4"
    });
}

#[test]
fn what_is_only_here_says_so_above_the_list() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.keys.wish("no-words").unwrap();
    app.wait_until("it says so", |app| app.has("keys.no-words"));
    picture(&mut app, MAIN, "no-words");
    world.keys.wish("found maple").unwrap();
    app.wait_until("it says so", |app| app.has("keys.found"));
    assert_eq!(
        app.node("keys.found").name,
        "There are entries of maple and laptop in your repository."
    );
}

/// Somebody who comes from 1Password has never heard of 24 words, and what is on the phone isn't lost.
#[test]
fn the_line_above_the_list_says_what_is_true() {
    let world = World::of_the_pictures();
    world.guard.0.lock().unwrap().recovery_key = Some(String::new());
    world.keys.wish("no-words").unwrap();
    let mut app = world.open();
    app.wait_until("nobody has words yet", |app| {
        app.node("keys.words").name == "Make them..."
    });
    assert!(
        app.node("keys.no-words")
            .name
            .starts_with("Your entries are only")
    );
    world.keys.wish("1password same").unwrap();
    app.wait_until("the phone has some", |app| {
        app.node("keys.no-words").name.starts_with("SSH keys")
    });
    picture(&mut app, MAIN, "no-words-with-1password");
    // Control Panel has made some meanwhile.
    world.guard.0.lock().unwrap().recovery_key = Some("3C37ED1B59F2".into());
    app.activate_window(MAIN);
    app.leave_window(MAIN);
    app.activate_window(MAIN);
    app.wait_until("they are on a paper", |app| {
        app.node("keys.words").name == "Type them..."
    });
}

/// 1Password has all logins, and the first token is the first thing that would be lost.
#[test]
fn the_first_entry_that_only_doma_has_leads_to_the_words() {
    let world = World::of_the_pictures();
    let rows = world.keys.rows().into_iter();
    let others = rows.filter(|row| row.kind != Kind::Login);
    let others: Vec<Id> = others.map(|row| row.id).collect();
    let by = doma_keys::fake::asker(Role::Window);
    world.keys.delete(&by, &others).unwrap();
    world.keys.set_travel(Travel::NoWords);
    world.keys.wish("1password same").unwrap();
    let mut app = world.open();
    // Nothing would be lost yet, so nothing is said above the list.
    assert!(!app.has("keys.no-words"));
    let new = |app: &mut Harness<Keys>, title: &str| {
        app.invoke(MAIN, "keys.new.token", "click", None).unwrap();
        app.wait();
        app.activate_window("keys.editor");
        app.type_text(title);
        app.click("keys.editor.token");
        app.type_text("made-up");
        app.click("keys.editor.save");
        app.wait_until("it is saved", |app| {
            app.windows()
                .iter()
                .all(|window| window.key != "keys.editor")
        });
        app.wait();
    };
    new(&mut app, "Claude API");
    let has_words = |app: &Harness<Keys>| {
        let windows = app.windows();
        windows.iter().any(|window| window.key == "words")
    };
    app.wait_until("the words are next", |app| has_words(app));
    app.activate_window("words");
    app.press("Escape");
    // From the second one on, the line above the list says it.
    app.wait_until("the line is there", |app| app.has("keys.no-words"));
    new(&mut app, "npm");
    assert!(!has_words(&app));
}

#[test]
fn passwords_of_apps_show_only_if_somebody_wants_that() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    assert!(!app.has("keys.place.apps"));
    let done = app.invoke(MAIN, "keys.menu.view", "click", None);
    assert!(done.is_ok(), "{done:?}");
    app.click("keys.apps");
    app.wait_until("they are there", |app| value(app, "keys.place.apps") == "3");
    app.wait();
    assert_eq!(app.node("keys.title").name, "sam@example.org");
    picture(&mut app, MAIN, "apps");
    app.click("keys.show.saved");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.saved").starts_with("made-up")
    });
}

#[test]
fn it_comes_back_as_it_was_and_the_file_has_no_names() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        value(app, "keys.field.password") == PASSWORD
    });
    app.click("keys.place.note");
    app.wait();
    app.press("Ctrl+F");
    app.type_text("Wi-Fi");
    let saved = app.saved().to_string();
    for name in ["GitHub", "Wi-Fi", "sam", "horse", PASSWORD, "Claude"] {
        assert!(!saved.contains(name), "{name}: {saved}");
    }
    app.restart();
    app.wait_until("it is there again", |app| app.has("keys.title"));
    assert_eq!(app.node("keys.status").name, "2 items");
}

#[test]
fn at_rest_nothing_wakes_it_up() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    let before = app.counts().views;
    app.pass(Duration::from_secs(10));
    assert!(app.counts().views > before, "a clock runs");
    // Nobody sees it.
    app.show_window(MAIN, false);
    app.pass(Duration::from_secs(2));
    let before = app.counts().views;
    app.pass(Duration::from_secs(300));
    assert_eq!(app.counts().views, before);
    app.show_window(MAIN, true);
    world.choose(&mut app, "npm");
    app.pass(Duration::from_secs(5));
    let before = app.counts().views;
    app.pass(Duration::from_secs(300));
    assert_eq!(app.counts().views, before);
}

#[test]
fn an_entry_that_has_gone_meanwhile_is_said() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    let gone = world.row("GitHub");
    assert!(app.has(&gone));
    // Somebody erases it on the other computer between the click and the answer.
    app.click(&gone);
    let id = world.id("GitHub");
    world.keys.forget_entry(&id);
    app.press("Ctrl+C");
    app.wait_until("it says so", |app| {
        app.windows().iter().any(|window| window.key == TROUBLE)
    });
    picture(&mut app, TROUBLE, "trouble");
    app.click("keys.trouble.ok");
}

/// Every program of the owner can ask the desktop for the titles of all windows, and read what this one saves.
#[test]
fn no_title_and_no_file_has_the_name_of_an_entry() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "Bank");
    app.click("keys.edit");
    app.wait();
    app.close(MAIN);
    app.press("Alt+W");
    for window in app.windows() {
        assert!(!window.title.contains("Bank"), "{}", window.title);
    }
    assert!(!app.saved().to_string().contains("Bank"));
}

#[test]
fn thousands_of_entries_are_no_burden() {
    let world = World::of_the_pictures();
    for number in 0..3000 {
        let title = format!("Shop {number}");
        world.keys.add(NewEntry::login(
            &title,
            "https://shop.example",
            "sam",
            Secret::new("made-up"),
        ));
    }
    let mut app = world.open();
    assert_eq!(value(&app, "keys.place.all"), "3017");
    app.press("Ctrl+F");
    app.type_text("shop 2999");
    app.wait();
    assert_eq!(app.node("keys.title").name, "Shop 2999");
    assert_eq!(app.node("keys.status").name, "1 of 3017 items");
}

#[test]
fn without_a_guard_it_says_why_nobody_can_open_it() {
    let world = World::of_the_pictures();
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    world.keys.serve(&socket, Role::Program).unwrap();
    world
        .keys
        .has_problem("Doma's guard isn't running, so nobody can tell who asks.");
    let mut app = world.open_with(&socket, &[], Json::Null);
    wait_closed(&mut app);
    app.wait_until("it says so", |app| app.has("keys.problem"));
    picture(&mut app, MAIN, "no-guard");
    assert_eq!(
        app.node("keys.closed").name,
        "Doma can't tell who opens this window"
    );
    assert_eq!(
        app.node("keys.problem").name,
        "Doma's guard isn't running, so nobody can tell who asks."
    );
}

/// A site can lose the one that was just made. Then the dead one would be in the list for ever.
#[test]
fn a_passkey_that_is_dead_can_go() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.click("keys.edit");
    app.activate_window(WINDOW);
    let words = |app: &Harness<Keys>| app.node("keys.editor.passkey.0.words").name;
    assert_eq!(words(&app), "For github.com, from 12 November");
    app.click("keys.editor.passkey.0");
    assert_eq!(
        words(&app),
        "Goes with Save. Then you can't sign in at github.com with it."
    );
    picture(&mut app, WINDOW, "editor-passkey-goes");
    app.click("keys.editor.passkey.0");
    // Nothing is different any more, so nobody is asked.
    app.press("Escape");
    assert_eq!(app.windows().len(), 1);
    app.click("keys.edit");
    app.activate_window(WINDOW);
    app.click("keys.editor.passkey.0");
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| app.windows().len() == 1);
    app.wait();
    let id = world.id("GitHub");
    assert_eq!(world.keys.value(&id, "passkey/bWFkZS11cA"), None);
    // It can come back, and nobody can look at the key in it.
    app.click("keys.tabs.3");
    app.wait();
    assert_eq!(app.node("keys.earlier.0").name, "Passkey until 30 December");
    assert!(app.node("keys.earlier.show").disabled);
    assert!(app.node("keys.earlier.copy").disabled);
    app.click("keys.earlier.use");
    app.wait_until("it is back", |_| {
        world.keys.value(&id, "passkey/bWFkZS11cA").is_some()
    });
}

/// `back-entry.png` and `back-allowed-now.png` of the choice of 1 January 2027: what has no end stands beside the rest.
#[test]
fn what_is_allowed_always_is_taken_back_in_both_places() {
    use doma_guard::{By, Grant, Kind};
    use doma_keys::fake::content;
    use jiff::ToSpan;
    let world = World::of_the_pictures();
    let now = content::now();
    let grant = |id, name: &str, place: &str, line: &str, since| Grant {
        id,
        kind: Kind::Key,
        item: format!("{}@git@SHA256:made-up-github.com", world.id("PC")),
        wants: "fetch, push and sign at GitHub".into(),
        by: By {
            name: name.into(),
            place: place.into(),
            line: line.into(),
            is_owner: false,
        },
        since,
        ..Grant::default()
    };
    let program = "claude-code from nixpkgs, in every version";
    let always = Grant {
        always: true,
        until: jiff::Timestamp::MAX,
        ..grant(8, "Claude Code", "", program, now - 50.hours())
    };
    let line = "codex › bash › git › ssh";
    let hours = grant(9, "Codex", "weather-bot", line, now - 20.minutes());
    {
        let mut said = world.guard.0.lock().unwrap();
        let allowed = &mut said.guarded.allowed;
        let codex = allowed
            .iter()
            .find(|one| one.by.name == "Codex")
            .unwrap()
            .pid;
        let until = now + 220.minutes();
        let pid = codex;
        allowed.splice(
            0..0,
            [
                always,
                Grant {
                    until,
                    pid,
                    ..hours
                },
            ],
        );
    }
    let mut app = world.open();
    world.choose(&mut app, "PC");
    app.click("keys.tabs.1");
    app.wait();
    picture(&mut app, MAIN, "back-entry");
    let all = all_of(&app, MAIN);
    for words in [
        "Ask, and let me allow it for 4 hours or always",
        "Codex in weather-bot may fetch, push and sign at GitHub until 17:45",
        "Claude Code may always fetch, push and sign at GitHub",
        "3 programs allowed",
    ] {
        assert!(all.contains(words), "{words}");
    }
    app.click("keys.status.allowed");
    app.wait();
    app.click("keys.allowed.8");
    app.wait();
    picture(&mut app, MAIN, "back-allowed-now");
    let all = all_of(&app, MAIN);
    for words in [
        "28 Dec",
        "Always, until you take it back. Every program of yours can start it",
        "Program:",
        program,
    ] {
        assert!(all.contains(words), "{words}");
    }
    // The others end, and this one doesn't.
    app.pass(Duration::from_secs(5 * 3600));
    app.wait_until("the others are over", |app| {
        value(app, "keys.place.allowed") == "1"
    });
    app.click("keys.allowed.8");
    app.wait();
    app.click("keys.take-back");
    app.wait_until("it is over", |app| app.has("keys.empty"));
    assert_eq!(world.guard.has_done(), ["take back [8]"]);
}
