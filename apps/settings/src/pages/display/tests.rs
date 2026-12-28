//! The window as a person uses it, through layout and hit test. What each tab decides is tested with its page.
//!
//! With `DOMA_PICTURES` set to a folder, each state leaves a picture there to look at.

use super::*;
use crate::testing::{Fake, PROFILE};
use crate::view::tests::Screen;
use doma_platform::power::{FakePower, Power as _};
use std::fs;

const LINE: &str = "settings.screen-saver.line";
const WAIT: &str = "settings.screen-saver.wait";
const PASSWORD: &str = "settings.screen-saver.password";
const AFTER: &str = "settings.screen-saver.password-after";
const SHOWS: &str = "settings.screen-saver.shows";
const TROUBLE: &str = "settings.screen-saver.trouble";

/// One computer with these lines in its profile.
fn one(more: &str) -> Fake {
    Fake::with(&format!("{PROFILE}\n{more}"), &["desktop"])
}

fn open(fake: Fake, battery: bool, address: &str) -> Screen {
    let mut screen = Screen::at(fake, address);
    if battery {
        let laptop = FakePower::laptop().state().borrow().clone();
        screen.power.set(laptop);
        screen
            .app
            .wait_until("a battery", |app| said(app, LINE).contains("On battery"));
    }
    screen
}

fn said(app: &doma_toolkit::Harness<crate::app::ControlPanel>, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

fn saver(fake: Fake, battery: bool) -> Screen {
    open(fake, battery, "doma:settings/display/screen-saver")
}

fn tab(screen: &Screen) -> usize {
    let front = |at: &usize| screen.app.node(&format!("settings.sheet.{at}")).selected;
    (0..4).find(front).expect("a tab in front")
}

/// The picture at every scale. Each is looked at by the review of the layout, too.
fn pictures(screen: &mut Screen, name: &str) {
    for scale in [1.0, 1.5, 2.0] {
        screen.app.set_scale(scale);
        screen.app.wait();
        screen.picture(&format!("{name}-{scale}"));
    }
    screen.app.set_scale(1.5);
    screen.app.wait();
}

#[test]
fn the_line_of_time_says_what_happens() {
    let mut screen = saver(one(""), true);
    assert_eq!(
        screen.value(LINE),
        "Plugged in: Desktop, 5 min Screen saver, 10 min password needed, 15 min Display off. \
         On battery: Desktop, 5 min Screen saver, 10 min Display off, 10 min password needed, 20 min Asleep."
    );
    assert!(!screen.app.has(TROUBLE));
    pictures(&mut screen, "display-saver");
}

#[test]
fn a_computer_without_a_battery_has_no_word_about_it() {
    let mut screen = saver(one("[away]\nsleep = 60"), false);
    assert_eq!(
        screen.value(LINE),
        "Desktop, 5 min Screen saver, 10 min password needed, 15 min Display off, 1 hour Asleep."
    );
    pictures(&mut screen, "display-no-battery");
}

#[test]
fn a_screen_saver_that_nobody_sees_is_said() {
    let early = "displays-off = 3";
    for (name, more, words) in [
        (
            "battery",
            format!("[away-on-battery]\n{early}"),
            "On battery, the screen saver comes too late.",
        ),
        (
            "plugged-in",
            format!("[away]\n{early}"),
            "Plugged in, the screen saver comes too late.",
        ),
        (
            "both",
            format!("[away]\n{early}\n[away-on-battery]\n{early}"),
            "The screen saver comes too late.",
        ),
    ] {
        let mut screen = saver(one(&more), true);
        assert_eq!(screen.app.node(TROUBLE).name, words);
        pictures(&mut screen, &format!("display-too-late-{name}"));
    }
}

/// Only the profile can turn the password off for one of the two. Nothing here may say then that it is needed for both.
#[test]
fn a_password_that_is_off_for_one_of_both_is_said() {
    let never = "password = \"never\"";
    for (name, more, words, line) in [
        (
            "plugged-in",
            format!("[away]\n{never}"),
            "Plugged in, a password is only needed after sleep.",
            "Plugged in: Desktop, 5 min Screen saver, 15 min Display off, no password needed. \
             On battery: Desktop, 5 min Screen saver, 10 min Display off, 10 min password needed, 20 min Asleep.",
        ),
        (
            "on-battery",
            format!("[away-on-battery]\n{never}\nsleep = \"never\""),
            "On battery, a password is only needed after sleep.",
            "Plugged in: Desktop, 5 min Screen saver, 10 min password needed, 15 min Display off. \
             On battery: Desktop, 5 min Screen saver, 10 min Display off, no password needed.",
        ),
    ] {
        let mut screen = saver(one(&more), true);
        assert_eq!(screen.app.node(TROUBLE).name, words);
        assert_eq!(screen.value(LINE), line);
        pictures(&mut screen, &format!("display-half-a-password-{name}"));
    }
}

#[test]
fn times_are_typed_and_count_after_a_moment() {
    let mut screen = saver(one(""), true);
    screen.app.click(WAIT);
    screen.app.press("Ctrl+A");
    screen.app.type_text("12");
    screen.app.settle();
    assert!(
        screen.value(LINE).contains("12 min Screen saver"),
        "at once"
    );
    assert_eq!(screen.value(AFTER), "12", "it moves along");
    assert!(!screen.fake.file("doma.toml").contains("[away]"));
    screen.app.pass(std::time::Duration::from_secs(1));
    screen.app.wait();
    let profile = screen.fake.file("doma.toml");
    assert!(profile.contains("picture = 12"), "{profile}");
    assert!(profile.contains("password = 12"), "{profile}");
    // Esc takes back what isn't written, and only then closes the window.
    screen.app.press("Up");
    assert_eq!(screen.value(WAIT), "13");
    screen.press("Escape");
    assert_eq!(screen.value(WAIT), "12");
    // The password can't come before the picture, so an earlier one takes that along.
    screen.fill(AFTER, "3");
    assert!(screen.value(LINE).contains("3 min password"));
    screen.press("Tab");
    assert_eq!([AFTER, WAIT].map(|id| screen.value(id)), ["3", "3"]);
    // What is typed last is written before the window closes.
    screen.fill(WAIT, "6");
    screen.app.close(KEY);
    screen.app.wait();
    assert!(screen.fake.file("doma.toml").contains("picture = 6"));
}

#[test]
fn what_was_typed_counts_on_another_tab() {
    let mut screen = saver(one(""), true);
    screen.fill(WAIT, "9");
    screen.click("settings.sheet.3");
    assert!(screen.fake.file("doma.toml").contains("picture = 9"));
}

#[test]
fn without_a_password_it_says_what_that_means() {
    let mut screen = saver(one(""), true);
    screen.click(PASSWORD);
    assert!(screen.app.node(AFTER).disabled);
    let line = screen.value(LINE);
    assert_eq!(line.matches("no password needed").count(), 2, "{line}");
    let profile = screen.fake.file("doma.toml");
    assert_eq!(
        profile.matches("password = \"never\"").count(),
        2,
        "{profile}"
    );
    pictures(&mut screen, "display-no-password");
    screen.click(PASSWORD);
    assert_eq!(screen.value(AFTER), "10");
}

#[test]
fn nothing_shows_and_a_password_is_needed_all_the_same() {
    let mut screen = saver(one(""), true);
    screen.app.click(SHOWS);
    let list: Vec<String> = screen
        .app
        .open_menu()
        .into_iter()
        .map(|one| one.text)
        .collect();
    let expected = [
        "None",
        "Doma at night",
        "Village",
        "Lighthouse",
        "My photos",
        "Plain blue",
    ];
    assert_eq!(list, expected);
    screen.picture("display-list");
    screen.click(&format!("{SHOWS}.none"));
    assert!(screen.app.node(WAIT).disabled);
    assert!(screen.app.node("settings.screen-saver.preview").disabled);
    assert!(!screen.app.node("settings.screen-saver.lock").disabled);
    assert!(screen.value(LINE).contains("10 min Sign-in"));
    assert!(screen.fake.file("doma.toml").contains("shows = \"none\""));
    pictures(&mut screen, "display-none");
}

/// With nothing but the keyboard: to the list, another picture, the field, a number, and the tick.
#[test]
fn the_keyboard_is_enough() {
    let mut screen = saver(one(""), true);
    assert!(screen.app.node(SHOWS).focused);
    while !screen.app.node("settings.sheet.1").focused {
        screen.press("Shift+Tab");
    }
    screen.press("Right");
    assert_eq!(tab(&screen), NIGHT_LIGHT);
    screen.press("Left");
    while !screen.app.node(SHOWS).focused {
        screen.press("Tab");
    }
    for keys in ["Down", "Down", "Return"] {
        screen.press(keys);
    }
    assert_eq!(screen.value(SHOWS), "Village");
    // Settings… is off, so the next ones are Preview and Lock now.
    for _ in 0..3 {
        screen.press("Tab");
    }
    assert!(screen.app.node(WAIT).focused);
    screen.press("Up");
    screen.press("Tab");
    assert!(screen.app.node(PASSWORD).focused);
    screen.press("space");
    let profile = screen.fake.file("doma.toml");
    for line in ["shows = \"village\"", "picture = 6", "password = \"never\""] {
        assert!(profile.contains(line), "{line} in {profile}");
    }
}

#[test]
fn the_buttons_ask_for_what_they_say() {
    let mut screen = saver(one(""), true);
    screen.click("settings.screen-saver.preview");
    screen.click("settings.screen-saver.lock");
    screen.click("settings.screen-saver.power");
    assert_eq!(screen.fake.sent("preview_screen_saver").len(), 1);
    assert_eq!(screen.fake.sent("lock").len(), 1);
    assert_eq!(screen.opened(), ["settings doma:settings/power"]);
}

#[test]
fn photos_are_chosen_in_a_window_of_their_own() {
    doma_picture_reader::testing::read_here("gallery::tests::reads_pictures");
    let mut screen = saver(one(""), true);
    let norway = screen.home().join("Pictures/Norway");
    fs::create_dir_all(&norway).unwrap();
    let sea = image::RgbImage::from_fn(320, 180, |_, y| match y {
        0..100 => image::Rgb([150, 180, 200]),
        _ => image::Rgb([60, 90, 110]),
    });
    sea.save(norway.join("fjord.jpg")).unwrap();
    screen.click(SHOWS);
    screen.click(&format!("{SHOWS}.photos"));
    screen.click("settings.screen-saver.settings");
    assert_eq!(screen.app.active_window(), "display.photos");
    assert!(screen.app.node("settings.photos.file").focused);
    assert_eq!(screen.value("settings.photos.file"), "Pictures");
    screen.click("settings.photos.browse");
    assert_eq!(screen.app.active_window(), "display.photos-chooser");
    screen.picture("display-photos-chooser");
    screen.app.double_click("settings.chooser.item.Norway");
    screen.app.wait();
    screen.click("settings.photos.this-folder");
    assert_eq!(screen.app.active_window(), "display.photos");
    assert_eq!(screen.value("settings.photos.file"), "Pictures/Norway");
    screen.click("settings.photos.every");
    let times: Vec<String> = screen
        .app
        .open_menu()
        .into_iter()
        .map(|one| one.text)
        .collect();
    assert_eq!(
        times,
        [
            "10 seconds",
            "30 seconds",
            "1 minute",
            "5 minutes",
            "1 hour"
        ]
    );
    screen.click("settings.photos.every.1");
    screen.click("settings.photos.random");
    pictures(&mut screen, "display-photos");
    let profile = screen.fake.file("doma.toml");
    for line in [
        "photos = \"~/Pictures/Norway\"",
        "next-photo = 30",
        "random = true",
    ] {
        assert!(profile.contains(line), "{line} in {profile}");
    }
    screen.fill("settings.photos.file", "/etc");
    screen.press("Return");
    screen.picture("display-photos-refused");
    assert_eq!(screen.app.active_window(), "display.photos");
    screen.fill("settings.photos.file", "Pictures/Sweden");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), KEY);
    assert_eq!(
        screen.app.node(TROUBLE).name,
        "“Sweden” isn't there, so plain blue shows."
    );
    pictures(&mut screen, "display-photos-gone");
    // Esc closes it without what was typed.
    screen.click("settings.screen-saver.settings");
    screen.fill("settings.photos.file", "Pictures/Norway");
    screen.press("Escape");
    assert_eq!(screen.app.active_window(), KEY);
    assert!(screen.fake.file("doma.toml").contains("Sweden"));
}

#[test]
fn with_several_computers_there_is_one_more_line() {
    let mut screen = saver(Fake::new(), true);
    pictures(&mut screen, "display-several");
    screen.click("settings.scope.screen-saver");
    screen.click("settings.scope.here");
    screen.fill(WAIT, "8");
    screen.press("Tab");
    pictures(&mut screen, "display-several-here");
    let own = "hosts/desktop/doma.toml";
    assert!(screen.fake.file(own).contains("picture = 8"));
    screen.click("settings.same-as-others");
    assert!(!screen.fake.file(own).contains("picture"));
    assert_eq!(screen.value(WAIT), "5");
    // The other tabs have a line of their own.
    screen.click("settings.sheet.2");
    screen.click("settings.scope.night-light");
    screen.click("settings.scope.here");
    screen.click("settings.night-light.warmer");
    assert!(screen.fake.file(own).contains("warmth"));
    screen.click("settings.same-as-others");
    assert!(!screen.fake.file(own).contains("warmth"));
    // Without a battery there is one strip less, and room for the usual monitor.
    const MONITOR: &str = "settings.screen-saver.monitor";
    let small = saver(Fake::new(), true).app.node(MONITOR).bounds.height;
    let mut screen = saver(Fake::new(), false);
    assert!(screen.app.node(MONITOR).bounds.height > small + 20.0);
    pictures(&mut screen, "display-several-no-battery");
}

/// Otherwise the window would jump, and the button to close it would move away.
#[test]
fn every_tab_is_as_high_as_the_others() {
    for (name, fake) in [("one", one("")), ("several", Fake::new())] {
        let mut screen = saver(fake, true);
        let mut heights = Vec::new();
        for tab in 0..4 {
            screen.click(&format!("settings.sheet.{tab}"));
            screen.picture(&format!("display-tab-{name}-{tab}"));
            heights.push(screen.app.size_of(KEY));
        }
        heights.dedup();
        assert_eq!(heights.len(), 1, "{name}: {heights:?}");
    }
}

/// The addresses that keys, menus and other programs have.
#[test]
fn old_addresses_open_their_tab() {
    for (address, expected) in [
        ("doma:settings/appearance", BACKGROUND),
        ("doma:settings/appearance/wallpaper", BACKGROUND),
        ("doma:settings/displays", SETTINGS),
        ("doma:settings/displays/night-light", NIGHT_LIGHT),
        ("doma:settings/display/screen-saver", SAVER),
        ("doma:settings/display/password", SAVER),
        ("doma:settings/display", BACKGROUND),
    ] {
        let screen = open(one(""), false, address);
        assert_eq!(tab(&screen), expected, "{address}");
        let windows = screen.app.windows();
        let titles: Vec<&str> = windows.iter().map(|window| window.title.as_str()).collect();
        assert_eq!(titles, ["Display Properties"], "{address}");
    }
}

#[test]
fn an_update_brings_the_two_old_windows_along() {
    let saved = |shown: Value, tabs: Value| {
        json!({
            "shown": shown,
            "pages": { "appearance": { "only-here": true }, "displays": { "night-light-only-here": true } },
            "window": { "open": false, "tabs": tabs },
        })
    };
    for (shown, tabs, windows, front) in [
        (
            json!(["displays"]),
            json!({}),
            json!([KEY]),
            json!(SETTINGS),
        ),
        (
            json!(["displays", "git"]),
            json!({ "displays": 1 }),
            json!([KEY, "git"]),
            json!(NIGHT_LIGHT),
        ),
        (
            json!(["displays", "git", "appearance"]),
            json!({}),
            json!(["git", KEY]),
            json!(BACKGROUND),
        ),
        (json!(["git"]), json!({}), json!(["git"]), Value::Null),
    ] {
        let now = brought_along(&saved(shown, tabs));
        assert_eq!(now["shown"], windows);
        assert_eq!(now["window"]["tabs"][KEY], front);
        assert_eq!(now["pages"][KEY]["appearance"]["only-here"], true);
        assert_eq!(brought_along(&now), now, "only once");
    }
    assert!(brought_along(&Value::Null)["shown"].is_null());
}

#[test]
fn a_wide_line_still_has_room_for_its_words() {
    let more = "[away]\npicture = 7\npassword = 25\ndisplays-off = 90\nsleep = 180\n\
                [away-on-battery]\npicture = 7\npassword = 25\ndisplays-off = 35\nsleep = 1439";
    let mut screen = saver(one(more), true);
    pictures(&mut screen, "display-many-stops");
}
