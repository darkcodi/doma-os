//! The wizard itself: clicked, used with the keyboard alone and looked at, without a compositor. Each window that shows is
//! also reviewed for mistakes in its layout.
//!
//! `DOMA_PICTURES=/some/folder cargo test -p doma-try --test window` leaves a picture of every page there.

use doma_toolkit::Harness;
use doma_try::fake::{self, Pretended, SCENARIOS, scenario};
use doma_try::window::{APP, MAIN, SETTINGS, Try, ids};
use doma_try::work::{Ended, Stage};
use std::path::PathBuf;
use std::sync::Arc;

type App = Harness<Try>;

fn open_with(own_frame: bool, pretended: Pretended) -> (App, Arc<Pretended>) {
    let work = Arc::new(pretended);
    let own = work.clone();
    let mut app = Harness::new(APP, move |_, cx| Try::new(own.clone(), own_frame, cx));
    app.set_scale(1.5);
    app.wait();
    (app, work)
}

fn open(name: &str) -> (App, Arc<Pretended>) {
    open_with(true, Pretended::new(scenario(name).unwrap()))
}

/// At every scale that matters. Settling reviews what shows.
fn look(app: &mut App, name: &str) {
    for scale in [1.0, 2.0, 1.5] {
        app.set_scale(scale);
        app.settle();
        let findings = app.review();
        assert!(findings.is_empty(), "{name} at {scale}: {findings:?}");
    }
    let window = app.active_window().to_owned();
    assert!(app.repaint(&window).1 <= 2, "{name}");
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let picture = app.picture_of(&window);
        doma_toolkit::write_png(&picture, PathBuf::from(folder).join(format!("{name}.png")))
            .unwrap();
    }
}

fn next(app: &mut App) {
    app.click(ids::NEXT);
    app.wait();
}

fn title(app: &App) -> String {
    let mut rest = vec![app.tree_of(MAIN)];
    while let Some(node) = rest.pop() {
        let role = format!("{:?}", node.role).to_lowercase();
        if node.id == ids::TITLE || role.contains("heading") {
            return node.name;
        }
        rest.extend(node.children);
    }
    String::new()
}

#[test]
fn from_the_first_page_to_the_start_by_mouse() {
    let (mut app, work) = open("fine");
    look(&mut app, "1-first");
    assert!(app.node(ids::BACK).disabled);
    next(&mut app);
    look(&mut app, "2-computer");
    assert_eq!(title(&app), "This computer can do it");
    assert!(work.asked().is_empty(), "nothing is downloaded yet");
    next(&mut app);
    look(&mut app, "3-downloaded");
    next(&mut app);
    look(&mut app, "4-save");
    // Without the tick, there is no way on, whatever is pressed.
    assert!(app.node(ids::NEXT).disabled);
    app.press("Return");
    assert_eq!(title(&app), "Save your work");
    app.click(ids::SAVED);
    look(&mut app, "4-saved");
    next(&mut app);
    look(&mut app, "5-ready");
    assert_eq!(work.asked(), ["fetch"]);
    app.click(ids::START);
    app.wait();
    assert_eq!(work.asked(), ["fetch", "start"]);
    assert_eq!(app.node(ids::STATUS).name, "All programs are closing.");
    assert!(app.node(ids::CANCEL).disabled);
    look(&mut app, "6-starting");
}

#[test]
fn return_alone_never_starts_doma() {
    let (mut app, work) = open("fine");
    for _ in 0..12 {
        app.press("Return");
        app.wait();
    }
    assert_eq!(title(&app), "Save your work");
    // The keyboard gets to the box and ticks it.
    while !app.node(ids::SAVED).focused {
        app.press("Tab");
    }
    app.press("Space");
    for _ in 0..12 {
        app.press("Return");
        app.wait();
    }
    assert_eq!(title(&app), "Ready to start Doma");
    assert_eq!(work.asked(), ["fetch"]);
    // Only whoever goes to the button on purpose.
    while !app.node(ids::START).focused {
        app.press("Tab");
    }
    app.press("Return");
    app.wait();
    assert_eq!(work.asked(), ["fetch", "start"]);
}

#[test]
fn whatever_is_in_the_way_shows_before_the_download() {
    for name in SCENARIOS.into_iter().filter(|name| *name != "fine") {
        let (mut app, work) = open(name);
        next(&mut app);
        assert_eq!(title(&app), "This computer can't do it yet", "{name}");
        assert!(app.node(ids::NEXT).disabled, "{name}");
        look(&mut app, &format!("cannot-{name}"));
        app.press("Return");
        app.wait();
        assert!(work.asked().is_empty(), "{name}");
        assert_eq!(
            app.has(ids::HELP),
            !["arm", "no-uefi"].contains(&name),
            "{name}"
        );
    }
}

#[test]
fn what_is_in_the_way_can_go_away() {
    let (mut app, work) = open("busy-memory");
    next(&mut app);
    assert_eq!(app.node(ids::HELP).name, "Look Again");
    *work.computer.lock().unwrap() = fake::laptop();
    app.click(ids::HELP);
    app.wait();
    assert_eq!(title(&app), "This computer can do it");

    let (mut app, work) = open("little-memory");
    next(&mut app);
    app.click(ids::HELP);
    app.wait();
    assert!(work.asked()[0].starts_with("open https://github.com/"));
}

#[test]
fn a_restart_into_the_settings_is_asked_about() {
    let (mut app, work) = open("secure-boot");
    next(&mut app);
    app.click(ids::HELP);
    assert_eq!(app.active_window(), SETTINGS);
    look(&mut app, "settings");
    // Return means no.
    app.press("Return");
    app.wait();
    assert!(work.asked().is_empty() && app.windows().len() == 1);
    app.click(ids::HELP);
    app.click(ids::RESTART);
    app.wait();
    assert_eq!(work.asked(), ["restart into the settings"]);
}

#[test]
fn a_download_that_stops_goes_on() {
    let pretended = Pretended::new(fake::laptop());
    let why = "The connection failed: github.com can't be reached.";
    *pretended.breaks.lock().unwrap() = Some(why.into());
    let (mut app, work) = open_with(true, pretended);
    next(&mut app);
    next(&mut app);
    assert_eq!(app.node(ids::STATUS).name, why);
    assert!(app.node(ids::NEXT).disabled);
    look(&mut app, "3-broke");
    app.click(ids::AGAIN);
    app.wait();
    assert_eq!(title(&app), "Doma is downloaded");
    assert_eq!(work.asked(), ["fetch", "fetch"]);
}

/// Work that holds until it is stopped, so there is nothing to wait for.
fn until(app: &mut App, id: &'static str, words: &'static str) {
    app.wait_until(words, |app| {
        app.has(id) && app.node(id).name.starts_with(words)
    });
}

#[test]
fn the_download_goes_on_behind_other_pages_and_ends_with_the_window() {
    let (mut app, work) = open_with(
        true,
        Pretended {
            holds_download: true,
            ..Pretended::new(fake::laptop())
        },
    );
    next(&mut app);
    app.click(ids::NEXT);
    until(
        &mut app,
        ids::STATUS,
        "820 MB of 1.9 GB, about 3 minutes left",
    );
    look(&mut app, "3-download");
    app.click(ids::BACK);
    assert_eq!(title(&app), "This computer can do it");
    app.click(ids::NEXT);
    until(&mut app, ids::STATUS, "820 MB of 1.9 GB");
    assert_eq!(work.asked(), ["fetch"]);
    app.press("Escape");
    app.wait();
    assert!(app.has_quit());
}

fn ready(app: &mut App) {
    next(app);
    next(app);
    next(app);
    app.click(ids::SAVED);
    next(app);
}

#[test]
fn each_moment_of_starting_can_be_stopped() {
    for (name, stage, words) in [
        ("6-password", Stage::Password, "Your Linux asks"),
        (
            "6-preparing",
            Stage::Preparing(60),
            "Doma is being prepared",
        ),
        (
            "6-signing-out",
            Stage::SigningOut,
            "You are being signed out",
        ),
        ("6-loading", Stage::Loading, "Doma is being loaded"),
    ] {
        let (mut app, _) = open_with(
            true,
            Pretended {
                ends: Err(stage),
                ..Pretended::new(fake::laptop())
            },
        );
        ready(&mut app);
        app.click(ids::START);
        until(&mut app, ids::STATUS, words);
        look(&mut app, name);
        app.click(ids::CANCEL);
        app.wait();
        assert!(app.has_quit(), "{name}");
    }
}

#[test]
fn a_start_that_fails_says_why_and_can_be_tried_again() {
    let why = "The downloaded image isn't the right one any more. Go back, and download it again.";
    let (mut app, work) = open_with(
        true,
        Pretended {
            ends: Ok(Ended::Failed(why.into())),
            ..Pretended::new(fake::laptop())
        },
    );
    ready(&mut app);
    app.click(ids::START);
    app.wait();
    assert_eq!(title(&app), "Doma didn't start");
    assert_eq!(app.node(ids::STATUS).name, why);
    look(&mut app, "7-failed");
    app.click(ids::BACK);
    // The image is looked at again on the way there.
    assert_eq!(title(&app), "This computer can do it");
    next(&mut app);
    assert_eq!(work.asked(), ["fetch", "start", "fetch"]);
    // And there may be new work to save.
    next(&mut app);
    assert_eq!(title(&app), "Save your work");
    assert!(app.node(ids::NEXT).disabled);

    // Nobody typed the password.
    let (mut app, _) = open_with(
        true,
        Pretended {
            ends: Ok(Ended::Stopped),
            ..Pretended::new(fake::laptop())
        },
    );
    ready(&mut app);
    app.click(ids::START);
    app.wait();
    assert_eq!(title(&app), "Ready to start Doma");
    assert!(!app.has_quit());
}

#[test]
fn the_next_window_says_why_the_last_one_failed() {
    let (mut app, _) = open_with(
        true,
        Pretended {
            last_time: Some(
                "This Linux couldn't load Doma into memory: kexec: Operation not permitted.".into(),
            ),
            ..Pretended::new(fake::laptop())
        },
    );
    assert_eq!(title(&app), "Doma didn't start");
    look(&mut app, "7-last-time");
    app.click(ids::BACK);
    assert_eq!(title(&app), "Try Doma");
}

#[test]
fn its_own_frame_moves_minimizes_and_closes_the_window() {
    let (mut app, _) = open("fine");
    app.click("main.frame.move");
    assert_eq!(app.moves, 1);
    app.click("main.frame.minimize");
    app.activate_window(MAIN);
    app.click("main.frame.close");
    app.wait();
    assert!(app.has_quit());

    // On Doma's own desktop, it has none, and the same room for the page.
    let (mut framed, _) = open("fine");
    let (mut app, _) = open_with(false, Pretended::new(fake::laptop()));
    assert!(!app.has("main.frame.close"));
    look(&mut app, "without-frame");
    let sizes = (framed.picture_of(MAIN), app.picture_of(MAIN));
    assert!(sizes.0.width > sizes.1.width && sizes.0.height > sizes.1.height);
}

#[test]
fn every_page_can_be_left_again() {
    let (mut app, _) = open("fine");
    ready(&mut app);
    for page in [
        "Save your work",
        "Doma is downloaded",
        "This computer can do it",
        "Try Doma",
    ] {
        app.click(ids::BACK);
        app.wait();
        assert_eq!(title(&app), page);
    }
}

#[test]
fn signing_out_may_close_this_window_first() {
    let (mut app, _) = open_with(
        true,
        Pretended {
            ends: Err(Stage::SigningOut),
            ..Pretended::new(fake::laptop())
        },
    );
    ready(&mut app);
    app.click(ids::START);
    until(&mut app, ids::STATUS, "You are being signed out");
    // It goes at once. After Cancel, it would wait until everything is put back.
    app.close(MAIN);
    assert!(app.has_quit());
}
