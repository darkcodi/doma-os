//! Clicks and keys through the first tab in the properties of an app, with programs that exist only here.

use super::program::{PROGRAM, SHOW, UNKNOWN};
use super::tests::Screen;
use crate::program::{Numbers, Program, Programs};
use crate::service::Answer;
use crate::testing::Fake;
use doma_permissions::{App, Kind};
use doma_taskbar::program::{Came, Unknown};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const FIREFOX: &str = "/nix/store/sdgxhc02473f2mjsjriq30mvb20g7md4-firefox-162.0.2/bin/firefox";
/// Its window is the one of the real Firefox, as far as the kernel says.
const SURE: u32 = 1;
/// The same after a longer look.
const LATER: u32 = 2;
/// Another program that says it is Firefox.
const LIAR: u32 = 3;
const ENDED: u32 = 4;

#[derive(Default)]
pub struct MadeUp;

thread_local! {
    /// What **Open in Explorer** was clicked for.
    static SHOWN: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

impl Programs for MadeUp {
    fn is_surely(&self, _: &str, process: u32) -> bool {
        process == SURE
    }

    fn look(&self, app: &str, process: Option<u32>) -> Program {
        let of = |path: Result<&str, Unknown>, about: &str, version: &str| Program {
            path: path.map(PathBuf::from),
            is_apps: true,
            came: Came::Usual,
            about: about.into(),
            version: version.into(),
        };
        let stranger = |path| Program {
            is_apps: false,
            ..of(path, "", "")
        };
        match (process, app) {
            (Some(LIAR), _) => stranger(Ok("/home/ana/Projects/\u{202e}xoferif\n/run")),
            (Some(ENDED), _) => stranger(Err(Unknown::Ended)),
            (_, "firefox") => of(Ok(FIREFOX), "Web Browser", "162.0.2"),
            (_, "explorer") => of(
                Ok(
                    "/nix/store/n28lmchi0zq9yzvyndpsfbw0w2azhmmf-doma-explorer-0.2.5/bin/doma-explorer",
                ),
                "",
                "0.2.5",
            ),
            (_, "steam") => of(
                Ok("/nix/store/m0v8xdy5rkbq2bc7fy3l4kqbz9wahn2j-steam-1.0.0.85/bin/steam"),
                "Application for managing and playing games on Steam",
                "1.0.0.85",
            ),
            (_, "download.stranger.0123456789ab") => of(
                Ok(&format!("/home/ana/{}", "very-long\u{7}/".repeat(400))),
                &"w ".repeat(100),
                &"1.".repeat(100),
            ),
            _ => of(Err(Unknown::NoEntry), "", ""),
        }
    }

    fn count(&self, program: &Program) -> Numbers {
        let size = match program.about.as_str() {
            "Web Browser" => 1_610_240_504,
            "" => 101_407_920,
            _ => 2_900_000_000,
        };
        Numbers {
            size: program.path.is_ok().then_some(size),
            with_all: program.is_apps,
            // 19 December 2026, five days before the clock of these tests.
            since: (program.is_apps && program.path.is_ok()).then_some(1_797_690_000),
        }
    }

    fn show(&self, file: PathBuf) -> Answer<()> {
        SHOWN.with_borrow_mut(|shown| shown.push(file));
        Box::pin(async { Ok(()) })
    }
}

fn open(address: &str) -> Screen {
    let mut screen = Screen::at(Fake::new(), address);
    let firefox = App {
        app: "firefox".into(),
        name: "Firefox".into(),
        decided: true,
        ..App::default()
    };
    screen
        .answers
        .world()
        .apps
        .insert("firefox".into(), firefox);
    screen.answers.tell();
    screen.app.wait();
    screen
}

#[test]
fn the_path_is_copied_whole_and_shown_in_explorer() {
    let mut screen = open("doma:settings/app/firefox");
    assert_eq!(screen.value(PROGRAM), FIREFOX);
    assert_eq!(screen.name("settings.app.type"), "App from nixpkgs");
    assert_eq!(screen.name("settings.app.version"), "162.0.2");
    assert_eq!(
        screen.name("settings.app.size"),
        "1.6 GB with everything it needs"
    );
    assert_eq!(screen.name("settings.app.since"), "19 December 2026, 14:20");
    screen.pictures("app-general");
    screen.press("Ctrl+C");
    assert_eq!(screen.app.clipboard(), FIREFOX);
    screen.app.clipboard().clear();
    // With the mouse, too, after the keyboard was somewhere else.
    screen.press("Tab");
    screen.click(PROGRAM);
    screen.press("Ctrl+C");
    assert_eq!(screen.app.clipboard(), FIREFOX);
    screen.click(SHOW);
    assert_eq!(SHOWN.take(), [Path::new(FIREFOX)]);
}

/// The path of a program is no secret, so nothing has to be asked or allowed to see it.
#[test]
fn domas_own_apps_have_both_tabs_without_the_permission_service() {
    let mut screen = open("doma:settings/app/explorer");
    screen.answers.world().gone = true;
    screen.answers.tell();
    screen.app.wait();
    assert!(screen.value(PROGRAM).ends_with("/bin/doma-explorer"));
    assert_eq!(screen.name("settings.app.type"), "Part of Doma");
    assert!(!screen.app.has("settings.app.note"));
    screen.pictures("app-of-doma-general");
    screen.click("settings.app.1");
    assert!(screen.name("settings.app.note").contains("a part of Doma"));
    for kind in Kind::ALL {
        let level = format!(
            "settings.app.level.{}",
            doma_permission_windows::words::kind_key(kind)
        );
        assert_eq!(screen.value(&level), "Yes");
        assert!(screen.app.node(&level).disabled);
    }
    // Nothing that does nothing.
    for button in [
        "open.internet",
        "open.folders",
        "open.programs",
        "everything",
        "forget",
    ] {
        assert!(
            !screen.app.has(&format!("settings.app.{button}")),
            "{button}"
        );
    }
    screen.pictures("app-of-doma");
    assert!(!screen.app.has("settings.app.trouble"));
    screen.click("settings.app.ok");
    assert!(screen.app.has_quit());
}

/// Paint can't do what it never needs. Picture Viewer opens pictures in other apps, so that line says Yes.
#[test]
fn an_app_of_doma_that_gives_something_up_says_so() {
    for (app, given_up, words) in [
        (
            "paint",
            &[Kind::Internet, Kind::Home, Kind::Programs][..],
            "gives up the internet, devices at home and other programs.",
        ),
        (
            "viewer",
            &[Kind::Internet, Kind::Home],
            "gives up the internet and devices at home.",
        ),
    ] {
        let mut screen = open(&format!("doma:settings/app/{app}"));
        screen.app.wait();
        screen.click("settings.app.1");
        assert!(screen.name("settings.app.note").contains(words));
        for kind in Kind::ALL {
            let kind_key = doma_permission_windows::words::kind_key(kind);
            let level = format!("settings.app.level.{kind_key}");
            let answer = if given_up.contains(&kind) {
                "No"
            } else {
                "Yes"
            };
            assert_eq!(screen.value(&level), answer, "{app}: {kind_key}");
            assert!(screen.app.node(&level).disabled);
        }
        screen.pictures(&format!("app-of-doma-{app}"));
        screen.click("settings.app.ok");
        assert!(screen.app.has_quit());
    }
}

#[test]
fn the_window_of_a_process_shows_its_own_program() {
    // The same window as from the Start menu.
    let mut screen = open(&format!("doma:settings/app/firefox?process={SURE}"));
    assert_eq!(screen.app.active_window(), "app.of:firefox");
    screen.app.call(&["doma:settings/app/firefox"]);
    screen.app.wait();
    assert_eq!(screen.app.windows().len(), 1);

    let screen = open(&format!("doma:settings/app/firefox?process={LATER}"));
    assert_eq!(screen.value(PROGRAM), FIREFOX);
    let mut screen = screen;
    screen.click("settings.app.1");
    assert!(screen.app.has("settings.app.everything"));

    // Nobody sees the path or the answers of Firefox here.
    let mut screen = open(&format!("doma:settings/app/firefox?process={LIAR}"));
    let shown = "/home/ana/Projects/\u{fffd}xoferif\u{fffd}/run";
    assert_eq!(screen.value(PROGRAM), shown);
    assert_eq!(
        screen.name("settings.app.type"),
        "Program that Doma hasn't installed"
    );
    screen.pictures("app-stranger-general");
    screen.click(SHOW);
    let real = "/home/ana/Projects/\u{202e}xoferif\n/run";
    assert_eq!(SHOWN.take(), [Path::new(real)]);
    screen.click("settings.app.1");
    let note = screen.name("settings.app.note");
    assert!(note.contains("wasn't opened from the Start menu"), "{note}");
    assert!(!screen.app.has("settings.app.everything"));
    // Another Control Panel takes over with the same window.
    screen.app.restart();
    screen.app.wait();
    screen.click("settings.app.0");
    assert_eq!(screen.value(PROGRAM), shown);
}

#[test]
fn what_nobody_knows_is_said() {
    for (address, why) in [
        (format!("doma:settings/app/?process={ENDED}"), "has ended"),
        (
            "doma:settings/app/something-else".into(),
            "Nothing in the Start menu",
        ),
    ] {
        let mut screen = open(&address);
        let said = screen.name(UNKNOWN);
        assert!(said.contains(why), "{said}");
        assert!(!screen.app.has(PROGRAM));
        assert!(screen.app.node(SHOW).disabled);
        assert!(!screen.app.has("settings.app.size"));
        screen.pictures("app-unknown");
        // It has no name either.
        if address.contains('?') {
            assert_eq!(screen.name("settings.app.name"), "App");
        }
    }
}
