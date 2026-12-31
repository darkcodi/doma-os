//! **1Password…** as a person sees it, with a made-up Doma Keys behind it that knows one made-up account.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-keys-app --test one_password` writes pictures of every page.

mod common;

use common::{World, all_of, picture};
use doma_guard::Answer;
use doma_keys::Core;
use doma_keys::one_password::{Now, OnePassword};
use doma_keys_app::app::Keys;
use doma_keys_app::view::MAIN;
use doma_toolkit::Harness;

const WINDOW: &str = "one-password";

/// With 1Password as this wish says, and its window open.
fn with(state: &str) -> (World, Harness<Keys>) {
    let world = World::of_the_pictures();
    world.keys.wish(&format!("1password {state}")).unwrap();
    let app = open(&world);
    (world, app)
}

fn open(world: &World) -> Harness<Keys> {
    let mut app = world.open();
    app.call(&["--page=1password"]);
    app.wait_until("its window is there", |app| {
        app.has("one-password.says") || app.has("one-password.close")
    });
    app.activate_window(WINDOW);
    app.wait();
    app
}

fn title(app: &Harness<Keys>) -> String {
    let all = all_of(app, WINDOW);
    all.lines()
        .map(str::trim)
        .find(|line| line.len() > 8)
        .unwrap_or_default()
        .into()
}

fn state(world: &World) -> OnePassword {
    let state = doma_keys::Request::OnePassword(doma_keys::one_password::Wish::State);
    let by = doma_keys::fake::asker(doma_keys::Role::Window);
    match doma_keys::door::answer(&world.keys, &by, state) {
        Ok(doma_keys::Reply::OnePassword(state)) => *state,
        other => panic!("{other:?}"),
    }
}

fn says(app: &Harness<Keys>) -> String {
    app.node("one-password.says").name
}

fn has_page(app: &mut Harness<Keys>, words: &str) {
    app.wait_until(words, |app| all_of(app, WINDOW).contains(words));
}

fn types(app: &mut Harness<Keys>, id: &str, text: &str) {
    app.click(id);
    app.type_text(text);
}

/// How it is from now on. The window shows it in a moment.
fn wishes(world: &World, app: &mut Harness<Keys>, state: &str) {
    let before = all_of(app, WINDOW);
    world.keys.wish(&format!("1password {state}")).unwrap();
    app.wait_until(state, |app| all_of(app, WINDOW) != before);
    app.wait();
}

#[test]
fn the_first_way_is_the_app_and_nothing_happens_before_start() {
    let (world, mut app) = with("off");
    picture(&mut app, WINDOW, "f-10-app");
    assert!(all_of(&app, WINDOW).contains("Always the same as 1Password"));
    // No name, no way on.
    assert!(app.node("one-password.next").disabled);
    app.type_text("Sam");
    app.click("one-password.open-app");
    app.click("one-password.next");
    has_page(&mut app, "This happens when you click Start");
    picture(&mut app, WINDOW, "f-10-first");
    assert_eq!(app.node("one-password.first.0").name, "296");
    let entries = world.keys.rows().len();
    // Without the vault of the family, fewer of them come.
    let family = format!("one-password.vault.{}", "t".repeat(26));
    app.click(&family);
    app.wait_until("the numbers are others", |app| {
        app.node("one-password.first.0").name == "282"
    });
    app.click(&family);
    app.wait_until("they are back", |app| {
        app.node("one-password.first.0").name == "296"
    });
    // The guard asks in a window of its own, and a no changes nothing.
    world.keys.will_say(Answer::No);
    app.click("one-password.next");
    app.wait();
    assert!(all_of(&app, WINDOW).contains("This happens when you click Start"));
    assert_eq!(world.keys.asked().len(), 1);
    app.click("one-password.next");
    has_page(&mut app, "Both are the same");
    assert_eq!(world.keys.rows().len(), entries);
    assert_eq!(world.guard.has_done(), ["start OnePassword"]);
    app.click("one-password.close");
    app.wait_until("the status bar says so", |app| {
        app.has("keys.status.one-password")
    });
    assert_eq!(
        app.node("keys.status.one-password").name,
        "Same as 1Password, 14:05"
    );
    picture(&mut app, MAIN, "f-10-status-bar");
    app.click("keys.status.one-password");
    app.wait();
    assert_eq!(app.windows()[1].title, "1Password");
}

#[test]
fn another_name_stays_with_what_was_typed() {
    let (_world, mut app) = with("off");
    app.type_text("Somebody");
    app.press("Return");
    app.wait_until("it says what is wrong", |app| !says(app).is_empty());
    assert_eq!(says(&app), "1Password has no account with this name.");
    assert_eq!(
        app.node("one-password.account").value.as_deref(),
        Some("Somebody")
    );
    picture(&mut app, WINDOW, "f-10-app-other-name");
    app.click("one-password.account");
    app.press("Ctrl+A");
    app.type_text("Sam");
    app.press("Return");
    has_page(&mut app, "This happens when you click Start");
}

#[test]
fn a_wrong_password_stays_on_its_page_and_nothing_secret_does() {
    let (world, mut app) = with("off");
    app.click("one-password.by-doma");
    app.wait();
    picture(&mut app, WINDOW, "f-10-by-doma");
    types(&mut app, "one-password.email", "sam@example.org");
    types(&mut app, "one-password.secret-key", "A3-HUNTER");
    types(&mut app, "one-password.password", "hunter2");
    app.click("one-password.next");
    app.wait_until("it says what is wrong", |app| {
        app.has("one-password.email") && says(app).contains("doesn’t know this email address")
    });
    let value = |app: &Harness<Keys>, id: &str| app.node(id).value.unwrap_or_default();
    assert_eq!(value(&app, "one-password.email"), "sam@example.org");
    assert_eq!(value(&app, "one-password.address"), "my.1password.com");
    assert_eq!(value(&app, "one-password.password"), "");
    assert_eq!(value(&app, "one-password.secret-key"), "");
    assert!(app.node("one-password.next").disabled);
    assert!(!all_of(&app, WINDOW).to_lowercase().contains("hunter"));
    assert!(!app.saved().to_string().to_lowercase().contains("hunter"));
    picture(&mut app, WINDOW, "f-10-by-doma-wrong");
    // The keyboard is where it goes on.
    app.type_text("A3-HUNTER");
    types(&mut app, "one-password.password", "amber");
    app.click("one-password.keeps");
    app.wait();
    assert!(
        app.node("one-password.keeps-words")
            .name
            .contains("keeps no password")
    );
    app.click("one-password.next");
    has_page(&mut app, "This happens when you click Start");
    app.click("one-password.next");
    has_page(&mut app, "sam@example.org at my.1password.com");
    has_page(&mut app, "asks for the password again after half an hour");
    drop(world);
}

#[test]
fn signing_in_anew_stays_on_its_page_too() {
    let (_world, mut app) = with("another-account");
    app.click("one-password.sign-in-again");
    app.wait();
    let email = app.node("one-password.email").value;
    assert_eq!(email.as_deref(), Some("sam@example.org"));
    types(&mut app, "one-password.secret-key", "A3-MADE-UP");
    types(&mut app, "one-password.password", "beryl");
    app.click("one-password.next");
    app.wait_until("it says what is wrong", |app| {
        app.has("one-password.email") && says(app).contains("doesn’t know")
    });
    app.click("one-password.cancel");
    app.wait();
    assert!(app.has("one-password.turn-off"), "it is where it was");
}

/// Somebody has another one from now on. Everything has other numbers there, so the page from before the first time comes again.
#[test]
fn another_account_can_take_the_place_of_the_one_from_before() {
    let (_world, mut app) = with("another-account");
    assert!(app.has("one-password.sign-in-again"));
    picture(&mut app, WINDOW, "f-10-another-account");
    app.click("one-password.go-on");
    has_page(&mut app, "This happens when you click Start");
    app.click("one-password.next");
    has_page(&mut app, "Both are the same");
}

#[test]
fn a_service_account_needs_only_its_token() {
    let (_world, mut app) = with("off");
    app.click("one-password.by-service-account");
    app.wait();
    picture(&mut app, WINDOW, "f-10-service-account");
    app.type_text("ops_wrong");
    app.press("Return");
    app.wait_until("it says what is wrong", |app| {
        app.has("one-password.token") && !says(app).is_empty()
    });
    assert_eq!(app.node("one-password.token").value.unwrap_or_default(), "");
    app.click("one-password.back");
    app.wait();
    assert!(app.has("one-password.account"));
    app.click("one-password.by-service-account");
    app.wait();
    app.type_text("ops_made-up");
    app.press("Return");
    has_page(&mut app, "This happens when you click Start");
}

#[test]
fn a_wrong_code_stays_on_its_page() {
    let (_world, mut app) = with("code");
    picture(&mut app, WINDOW, "f-10-code");
    app.type_text("000 000");
    app.press("Return");
    app.wait_until("it says what is wrong", |app| {
        says(app).contains("the code of this moment")
    });
    app.type_text("123 456");
    app.press("Return");
    has_page(&mut app, "This happens when you click Start");
}

#[test]
fn a_password_that_isnt_kept_is_asked_for_again() {
    let (world, mut app) = with("password");
    picture(&mut app, WINDOW, "f-10-password");
    // How things are stays to be seen, whatever happens meanwhile.
    app.click("one-password.settings");
    app.wait();
    world.keys.tell(doma_keys::Event::Changed);
    app.wait();
    has_page(&mut app, "1Password wants your password");
    app.click("one-password.questions");
    app.wait();
    app.type_text("beryl");
    app.press("Return");
    app.wait_until("it says what is wrong", |app| {
        !says(app).is_empty() && app.node("one-password.next").disabled
    });
    app.type_text("amber");
    app.press("Return");
    has_page(&mut app, "Both are the same");
}

#[test]
fn while_it_reads_the_window_shows_how_far_it_is() {
    let (world, mut app) = with("fetches");
    let words = |app: &Harness<Keys>| app.node("one-password.progress-words").name;
    assert_eq!(
        words(&app),
        "Downloading the program of 1Password: 6 of 15 MB"
    );
    wishes(&world, &mut app, "begins");
    app.wait_until("it reads", |app| {
        words(app) == "Reading what is in 1Password: 120 of 312"
    });
    picture(&mut app, WINDOW, "f-10-begins");
    // Nothing has changed yet, so the sign-in goes with it.
    app.click("one-password.cancel");
    app.wait_until("it has closed", |app| app.windows().len() == 1);
    // The window doesn't wait for that, so this has to.
    app.wait_until("the sign-in is gone", |_| {
        state(&world) == OnePassword::default()
    });
}

#[test]
fn many_at_once_wait_for_a_yes() {
    let (world, mut app) = with("asks-all");
    let words = all_of(&app, WINDOW);
    for heading in [
        "Deleted in 1Password (12)",
        "Another password in 1Password (2)",
        "Deleted here (1)",
        "Another password here (1)",
        "New here (3)",
    ] {
        assert!(words.contains(heading), "{heading}: {words}");
    }
    picture(&mut app, WINDOW, "f-10-asks-all");
    wishes(&world, &mut app, "asks");
    has_page(&mut app, "Deleted in 1Password (3)");
    picture(&mut app, WINDOW, "f-10-asks");
    // How things are is there meanwhile, and the way back, too.
    app.click("one-password.settings");
    app.wait();
    assert_eq!(
        app.node("one-password.title").name,
        "Something waits for you"
    );
    app.click("one-password.questions");
    app.wait();
    app.click("one-password.close");
    app.wait();
    assert_eq!(app.windows().len(), 1);
    assert_eq!(
        app.node("keys.status.one-password").name,
        "1Password needs you"
    );
    app.click("keys.status.one-password");
    has_page(&mut app, "Is this right?");
    app.activate_window(WINDOW);
    app.click("one-password.next");
    has_page(&mut app, "Both are the same");
}

#[test]
fn how_things_are_has_three_tabs() {
    let (world, mut app) = with("same-by-app");
    picture(&mut app, WINDOW, "f-10-same");
    assert_eq!(
        app.node("one-password.whose").name,
        "Sam, through the app of 1Password"
    );
    app.click("one-password.tabs.1");
    app.wait();
    picture(&mut app, WINDOW, "f-10-vaults");
    assert_eq!(
        app.node("one-password.takes-new").name,
        "A login that is new here goes into Personal."
    );
    app.click("one-password.tabs.2");
    app.wait();
    picture(&mut app, WINDOW, "f-10-differences");
    assert!(all_of(&app, WINDOW).contains("Differences (5)"));
    assert!(app.node("one-password.why").name.contains("SSH keys"));
    // The one in the archive never was here.
    app.click("one-password.difference.4");
    app.wait();
    assert!(
        app.node("one-password.why")
            .name
            .contains("only 1Password can read that")
    );
    assert!(app.node("one-password.entry").disabled);
    app.click("one-password.difference.1");
    app.click("one-password.entry");
    app.wait_until("the main window goes there", |app| {
        app.has("keys.title") && app.node("keys.title").name == "GitHub"
    });
    assert!(
        app.node("keys.1password.0")
            .name
            .contains("Change it in 1Password, too")
    );
    picture(&mut app, MAIN, "f-10-at-an-entry");
    app.activate_window(WINDOW);
    app.click("one-password.tabs.0");
    app.wait();
    // On, the four steps come first.
    app.click("one-password.changes");
    app.wait();
    picture(&mut app, WINDOW, "f-10-trial");
    assert!(all_of(&app, WINDOW).contains("webauthn.io"));
    app.click("one-password.cancel");
    app.wait();
    assert_eq!(app.node("one-password.changes").checked, Some(false));
    app.click("one-password.changes");
    app.wait();
    app.click("one-password.next");
    app.wait_until("it counts", |app| {
        app.has("one-password.changes") && app.node("one-password.changes").checked == Some(true)
    });
    app.click("one-password.changes");
    app.wait_until("it is off at once", |app| {
        app.has("one-password.changes") && app.node("one-password.changes").checked == Some(false)
    });
    drop(world);
}

/// The phone has another password for one of them, so neither the window nor the status bar may say that both are the same.
#[test]
fn what_is_different_is_said_first_and_a_click_leads_there() {
    let (_world, mut app) = with("same-by-app");
    has_page(&mut app, "1 entry is different");
    assert!(!all_of(&app, WINDOW).contains("Both are the same"));
    assert_eq!(app.node("one-password.same").name, "314 entries");
    picture(&mut app, WINDOW, "f-differences-first");
    app.click("one-password.close");
    app.wait();
    assert_eq!(
        app.node("keys.status.one-password").name,
        "1 differs from 1Password"
    );
    picture(&mut app, MAIN, "f-differences-status-bar");
    app.click("keys.status.one-password");
    app.wait();
    app.activate_window(WINDOW);
    assert!(app.has("one-password.differences"), "they are right there");
    app.click("one-password.difference.1");
    app.wait();
    // Doing it once more by hand isn't the only way.
    assert!(
        app.node("one-password.why")
            .name
            .contains("Or tick Change passwords in 1Password, too")
    );
    picture(&mut app, WINDOW, "f-differences-helps");
}

/// There can be two add-ons in Firefox from now on, or only that of 1Password, and then it has to stay.
#[test]
fn after_the_start_it_says_what_to_do_in_firefox() {
    for (state, words) in [
        ("there", Some("turn off the add-on of 1Password")),
        ("not-yet", Some("Keep the add-on of 1Password")),
        ("off", None),
    ] {
        let world = World::of_the_pictures();
        world.keys.wish(&format!("add-on {state}")).unwrap();
        world.keys.wish("1password first").unwrap();
        let mut app = open(&world);
        assert!(all_of(&app, WINDOW).contains("make new ones on each site"));
        app.click("one-password.next");
        has_page(&mut app, "Both are the same");
        match words {
            Some(words) => assert!(app.node("one-password.firefox").name.contains(words)),
            None => assert!(!app.has("one-password.firefox")),
        }
        picture(&mut app, WINDOW, &format!("f-after-start-{state}"));
        // Only once.
        app.click("one-password.close");
        app.wait();
        app.call(&["--page=1password"]);
        app.wait_until("its window is there", |app| app.has("one-password.whose"));
        app.activate_window(WINDOW);
        assert!(!app.has("one-password.firefox"));
    }
}

#[test]
fn turned_off_everything_stays() {
    let (world, mut app) = with("same");
    let entries = world.keys.rows().len();
    app.click("one-password.turn-off");
    app.wait();
    picture(&mut app, WINDOW, "f-10-turn-off");
    app.click("one-password.cancel");
    app.wait();
    assert!(app.has("one-password.turn-off"));
    app.click("one-password.turn-off");
    app.wait();
    app.click("one-password.next");
    has_page(&mut app, "Always the same as 1Password");
    assert_eq!(world.keys.rows().len(), entries);
    app.click("one-password.cancel");
    app.wait_until("it has closed", |app| app.windows().len() == 1);
    assert!(!app.has("keys.status.one-password"));
}

#[test]
fn everything_about_the_app_has_a_sentence_and_what_helps() {
    let states = [
        ("not-yet", None),
        ("not-installed", Some("start GetOnePassword")),
        ("not-open", Some("start OnePassword")),
        ("switched-off", Some("start OnePassword")),
        ("waits-for-click", Some("start OnePassword")),
        ("silent", Some("start OnePassword")),
        ("hung-up", Some("start OnePassword")),
        ("in-a-room", Some("start GetOnePassword")),
        ("stranger", None),
        ("not-understood", Some("start OnePassword")),
    ];
    let (world, mut app) = with("same-by-app");
    for (state, does) in states {
        wishes(&world, &mut app, &format!("app {state}"));
        app.wait_until(state, |app| {
            app.node("one-password.title").name != "1 entry is different"
        });
        picture(&mut app, WINDOW, &format!("f-10-app-{state}"));
        let before = world.guard.has_done().len();
        assert_eq!(app.has("one-password.help"), does.is_some(), "{state}");
        if let Some(does) = does {
            app.click("one-password.help");
            app.wait();
            assert_eq!(world.guard.has_done()[before..], [does], "{state}");
        }
        wishes(&world, &mut app, "same-by-app");
        app.wait_until("it is the same", |app| {
            app.node("one-password.title").name == "1 entry is different"
        });
    }
    for state in ["said-no", "ran-out"] {
        wishes(&world, &mut app, &format!("app {state}"));
        app.wait_until(state, |app| app.has("one-password.help"));
        assert_eq!(app.node("one-password.help").name, "Ask again");
        app.click("one-password.help");
        app.wait_until("it goes on", |app| {
            app.node("one-password.title").name == "1 entry is different"
        });
    }
    wishes(&world, &mut app, "app no-such-account");
    app.wait_until("another name", |app| app.has("one-password.help"));
    app.click("one-password.help");
    app.wait();
    assert_eq!(
        app.node("one-password.account").value.as_deref(),
        Some("Sam")
    );
    app.press("Escape");
    app.wait();
    assert!(app.has("one-password.turn-off"), "it is where it was");
}

#[test]
fn before_the_first_time_the_app_is_all_that_stands_in_the_way() {
    let (world, mut app) = with("off");
    let mut waits = |at: doma_keys::one_password::AtApp| {
        let now = Now::Trouble(doma_keys::one_password::Trouble::App(at));
        world.keys.set_one_password(OnePassword {
            now,
            app: Some(Default::default()),
            ..OnePassword::default()
        });
        app.wait_until("it says why", |app| app.has("one-password.why"));
        app.node("one-password.why").name
    };
    use doma_keys::one_password::AtApp;
    let why = waits(AtApp::WaitsForClick);
    assert_eq!(
        why,
        "1Password asks whether Doma Keys may look. Say yes there."
    );
    let _ = waits;
    assert!(all_of(&app, WINDOW).contains("doma-keys-link"));
    // It asks right now, so nobody asks again.
    assert!(!app.has("one-password.look"));
    picture(&mut app, WINDOW, "f-10-waits-for-click");
    let now = Now::Trouble(doma_keys::one_password::Trouble::App(AtApp::NotOpen));
    world.keys.set_one_password(OnePassword {
        now,
        app: Some(Default::default()),
        ..OnePassword::default()
    });
    app.wait_until("it isn't open", |app| app.has("one-password.look"));
    picture(&mut app, WINDOW, "f-10-waits-not-open");
    app.click("one-password.look");
    app.wait();
    assert!(!app.has("one-password.why"));
}

#[test]
fn every_state_has_a_page_and_a_newer_one_doesnt_break_it() {
    let (world, mut app) = with("off");
    let states = [
        "same-by-app",
        "looks",
        "holds",
        "no-network",
        "too-many",
        "changed-more",
        "another-account",
        "empty",
        "wrong",
        "newer",
        "asks-new",
        "first",
    ];
    for state in states {
        wishes(&world, &mut app, state);
        picture(&mut app, WINDOW, &format!("f-10-{state}"));
        assert!(!title(&app).is_empty(), "{state}");
    }
    wishes(&world, &mut app, "holds");
    app.wait_until("it says what waits", |app| app.has("one-password.holds"));
    assert_eq!(
        app.node("one-password.holds").name,
        "12 entries come once this computer has heard from your other ones"
    );
    wishes(&world, &mut app, "changed-more");
    app.wait_until("it asks", |app| app.has("one-password.go-on"));
    app.click("one-password.go-on");
    has_page(&mut app, "Both are the same");
}

#[test]
fn a_lock_takes_it_away_with_what_was_typed() {
    let (world, mut app) = with("off");
    app.click("one-password.by-doma");
    app.wait();
    types(&mut app, "one-password.password", "hunter2");
    world.keys.lock();
    app.wait_until("it is closed", |app| app.has("keys.closed"));
    assert_eq!(app.windows().len(), 1);
    assert!(!app.has("keys.status.one-password"));
    world.keys.set_state(doma_keys::State::Open);
    app.wait_until("it is open", |app| app.has("keys.title"));
    app.call(&["--page=1password"]);
    app.wait_until("its window is there", |app| app.has("one-password.account"));
    app.activate_window(WINDOW);
    app.click("one-password.by-doma");
    app.wait();
    assert_eq!(
        app.node("one-password.password").value.unwrap_or_default(),
        ""
    );
}

#[test]
fn an_empty_window_leads_there() {
    let world = World::new(doma_keys::fake::Fake::new());
    let mut app = world.open();
    picture(&mut app, MAIN, "f-10-first-start");
    app.click("keys.one-password");
    app.wait_until("its window is there", |app| app.windows().len() == 2);
    app.close(WINDOW);
    app.wait();
    app.click("keys.import");
    app.wait_until("the other way in", |app| app.windows().len() == 2);
    assert_eq!(app.windows()[1].title, "Import");
}

#[test]
fn a_new_login_says_where_it_goes() {
    let world = World::of_the_pictures();
    world.keys.wish("1password same").unwrap();
    let mut app = world.open();
    app.invoke(MAIN, "keys.new.login", "click", None).unwrap();
    app.wait();
    app.activate_window("keys.editor");
    assert_eq!(
        app.node("keys.editor.goes-to").name,
        "1Password gets it, too, in the vault Personal."
    );
    picture(&mut app, "keys.editor", "f-10-new-login");
    app.press("Escape");
    app.wait();
    // Notes stay here.
    app.invoke(MAIN, "keys.new.note", "click", None).unwrap();
    app.wait();
    assert!(!app.has("keys.editor.goes-to"));
}

#[test]
fn what_is_shared_names_its_vault() {
    let world = World::of_the_pictures();
    world.keys.wish("1password same").unwrap();
    let mut app = world.open();
    app.wait_until("it knows", |app| app.has("keys.status.one-password"));
    world.choose(&mut app, "Library");
    app.wait_until("its lower half", |app| {
        app.node("keys.title").name == "Library"
    });
    assert_eq!(
        app.node("keys.1password.0").name,
        "In the vault Family, which others can change, too"
    );
    picture(&mut app, MAIN, "f-10-shared");
}

#[test]
fn to_look_at_says_what_waits_and_leads_there() {
    let world = World::of_the_pictures();
    world.keys.wish("1password asks").unwrap();
    let mut app = world.open();
    app.click("keys.place.to-look-at");
    app.wait();
    picture(&mut app, MAIN, "f-10-to-look-at");
    let what = |app: &Harness<Keys>| app.node("keys.below-title").name;
    assert_eq!(what(&app), "3 were deleted in 1Password");
    assert!(!app.has("keys.look.ignore"), "it waits for a yes");
    app.click("keys.look.one-password");
    has_page(&mut app, "Is this right?");
    app.close(WINDOW);
    app.wait();
    // What nobody can change can be ignored.
    let count = |app: &Harness<Keys>| app.node("keys.place.to-look-at").value.unwrap_or_default();
    let before: usize = count(&app).parse().unwrap();
    let at = (0..before).find(|at| {
        app.node(&format!("keys.look-at.{at}"))
            .name
            .contains("different in 1Password")
    });
    app.click(&format!("keys.look-at.{}", at.unwrap()));
    app.wait();
    app.click("keys.look.ignore");
    app.click("keys.sure.yes");
    app.wait_until("it is gone", |app| count(app) == (before - 1).to_string());
    // Without a network, only what waits is worth a line.
    world.keys.wish("1password no-network").unwrap();
    app.wait_until("there is no network", |app| {
        app.has("keys.look-at.0") && app.node("keys.look-at.0").name == "1Password can’t be reached"
    });
    app.click("keys.look-at.0");
    app.wait();
    assert!(
        app.node("keys.look.advice")
            .name
            .contains("A change from here waits for that.")
    );
}

#[test]
fn after_a_restart_nobody_can_think_that_it_never_began() {
    use doma_keys::one_password::{AtApp, Trouble};
    let (world, mut app) = with("off");
    // The first look since the sign-in isn't over yet.
    let begun = |now| OnePassword {
        now,
        has_begun: true,
        app: Some(Default::default()),
        ..OnePassword::default()
    };
    world.keys.set_one_password(begun(Now::Looks));
    has_page(&mut app, "The first time takes a little longer");
    let not_open = Now::Trouble(Trouble::App(AtApp::NotOpen));
    world.keys.set_one_password(begun(not_open));
    has_page(&mut app, "1Password isn’t open");
    // **Cancel** would forget the sign-in, so there is none.
    assert!(!app.has("one-password.cancel"));
    assert_eq!(app.node("one-password.last").name, "Not yet");
    app.press("Escape");
    app.wait_until("it has closed", |app| app.windows().len() == 1);
    assert!(app.has("keys.status.one-password"));
}
