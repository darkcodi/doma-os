//! The first tab in the properties of an app, and the designs that the owner chooses from, with programs that exist only here.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-settings --lib program_tests` writes a picture of each.

use super::program::{PROGRAM, SHOW};
use super::tests::Screen;
use crate::pages::app::{First, Free, Rights, Trial};
use crate::program::{Program, Programs, is_domas};
use crate::service::Answer;
use crate::testing::Fake;
use doma_permission_windows::fake::{address as site, folder, pictures};
use doma_permissions::{App as Answers, Kind, Level, May};
use doma_toolkit::{
    App, AppInfo, Cx, Event, Fit, Harness, Look, Picture, View, ViewCx, WindowSpec, image,
    own_frame,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

/// 19 December 2026, five days before the clock of these tests.
const SINCE: i64 = 1_797_690_000;

#[derive(Default)]
pub struct MadeUp;

thread_local! {
    /// What **Open in Explorer** was clicked for.
    static SHOWN: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

impl Programs for MadeUp {
    fn look(&self, app: &str) -> Program {
        let store = |rest: &str| Some(PathBuf::from("/nix/store").join(rest));
        let usual = Program {
            since: Some(SINCE),
            is_domas: is_domas(app),
            ..Program::default()
        };
        match app {
            "firefox" => Program {
                path: store("sdgxhc02473f2mjsjriq30mvb20g7md4-firefox-162.0.2/bin/firefox"),
                about: "Web Browser".into(),
                version: "162.0.2".into(),
                size: Some(1_610_240_504),
                entry: Some("/etc/profiles/per-user/ana/share/applications/firefox.desktop".into()),
                home: Some("/home/ana/.local/share/doma/rooms/firefox/home".into()),
                ..usual
            },
            "explorer" => Program {
                path: store(
                    "n28lmchi0zq9yzvyndpsfbw0w2azhmmf-doma-explorer-0.2.5/bin/doma-explorer",
                ),
                version: "0.2.5".into(),
                size: Some(101_407_920),
                ..usual
            },
            "steam" => Program {
                path: store("m0v8xdy5rkbq2bc7fy3l4kqbz9wahn2j-steam-1.0.0.85/bin/steam"),
                about: "Application for managing and playing games on Steam".into(),
                version: "1.0.0.85".into(),
                size: Some(2_900_000_000),
                entry: Some("/run/current-system/sw/share/applications/steam.desktop".into()),
                ..usual
            },
            _ => Program::default(),
        }
    }

    fn show(&self, file: PathBuf) -> Answer<()> {
        SHOWN.with_borrow_mut(|shown| shown.push(file));
        Box::pin(async { Ok(()) })
    }
}

fn firefox(now: i64) -> Answers {
    let soon = Some(now - 7 * 60);
    let yesterday = Some(now - 24 * 3600);
    let blender = pictures(now).into_iter().next().unwrap();
    Answers {
        app: "firefox".into(),
        name: "Firefox".into(),
        icon: "firefox".into(),
        addresses: vec![
            site("*.ads.example.com", false, soon),
            site("*.example.net", false, yesterday),
        ],
        files: vec![
            folder("~/Downloads", May::ReadAndChange, soon),
            folder("~/Pictures", May::Read, yesterday),
        ],
        levels: [
            (Kind::Internet, Level::Yes),
            (Kind::Microphone, Level::Ask),
            (Kind::Camera, Level::Ask),
        ]
        .into(),
        last_opened: soon,
        ..blender
    }
}

fn open(trial: Trial, address: &str) -> Screen {
    trial.choose();
    let mut screen = Screen::at(Fake::new(), address);
    let now: jiff::Timestamp = "2026-12-24T14:05:00Z".parse().unwrap();
    let firefox = firefox(now.as_second());
    let mut world = screen.answers.world();
    world.apps.insert("firefox".into(), firefox);
    world.apps.get_mut("steam").unwrap().last_opened = Some(now.as_second() - 26 * 3600);
    drop(world);
    screen.answers.tell();
    screen.app.wait();
    screen
}

/// What the owner chooses from. The first tab three times, the permissions three times, and what has no room twice.
#[test]
fn every_design_shows() {
    let usual = Trial::default();
    for (first, name) in [
        (First::General, "first-a-general"),
        (First::Shortcut, "first-b-shortcut"),
        (First::Places, "first-c-places"),
    ] {
        let mut screen = open(Trial { first, ..usual }, "doma:settings/app/firefox");
        screen.framed(name, "firefox", "Firefox Properties");
    }
    let rights = |rights| Trial { rights, ..usual };
    let mut screen = open(
        rights(Rights::Tabs),
        "doma:settings/app/firefox?permissions",
    );
    screen.framed("rights-a-tabs", "firefox", "Firefox Properties");
    let mut screen = open(
        rights(Rights::Buttons),
        "doma:settings/app/firefox?permissions",
    );
    screen.framed("rights-b-buttons", "firefox", "Firefox Properties");
    screen.click("settings.app.open.internet");
    screen.framed(
        "rights-b-buttons-list",
        "firefox",
        "Internet addresses of Firefox",
    );
    let mut screen = open(
        rights(Rights::Below),
        "doma:settings/app/firefox?permissions",
    );
    screen.framed("rights-c-below", "firefox", "Firefox Properties");
    screen.click("settings.app.kinds.2");
    screen.framed("rights-c-below-folders", "firefox", "Firefox Properties");
    screen.click("settings.app.kinds.6");
    screen.framed("rights-c-below-camera", "firefox", "Firefox Properties");
    for (app, title) in [
        ("explorer", "Doma Explorer Properties"),
        ("steam", "Steam Properties"),
    ] {
        let page = format!("doma:settings/app/{app}");
        let free = |free| Trial { free, ..usual };
        open(free(Free::Sentence), &page).framed(&format!("free-a-sentence-{app}"), app, title);
        let mut screen = open(free(Free::Tab), &page);
        screen.framed(&format!("free-b-tab-{app}-first"), app, title);
        screen.click("settings.app.1");
        screen.framed(&format!("free-b-tab-{app}"), app, title);
    }
    usual.choose();
}

#[test]
fn the_path_is_copied_whole_and_shown_in_explorer() {
    for first in [First::General, First::Shortcut, First::Places] {
        let trial = Trial {
            first,
            ..Trial::default()
        };
        let mut screen = open(trial, "doma:settings/app/firefox");
        let path = "/nix/store/sdgxhc02473f2mjsjriq30mvb20g7md4-firefox-162.0.2/bin/firefox";
        assert_eq!(screen.value(PROGRAM), path);
        screen.press("Ctrl+C");
        assert_eq!(screen.app.clipboard(), path);
        screen.app.clipboard().clear();
        // With the mouse, too, after the keyboard was somewhere else.
        screen.press("Tab");
        screen.click(PROGRAM);
        screen.press("Ctrl+C");
        assert_eq!(screen.app.clipboard(), path);
        screen.click(SHOW);
        assert_eq!(SHOWN.take(), [PathBuf::from(path)]);
    }
    Trial::default().choose();
}

/// The path of a program is no secret, so nothing has to be asked or allowed to see it.
#[test]
fn domas_own_apps_have_properties_without_the_permission_service() {
    Trial::default().choose();
    let mut screen = Screen::at(Fake::new(), "doma:settings/app/explorer");
    screen.answers.world().gone = true;
    screen.answers.tell();
    screen.app.wait();
    assert!(screen.value(PROGRAM).ends_with("/bin/doma-explorer"));
    assert!(screen.name("settings.app.note").contains("a part of Doma"));
    assert!(!screen.app.has("settings.app.trouble"));
    screen.press("Return");
    assert!(screen.app.has_quit());
}

/// A picture of a window with the frame that the compositor draws around it, for the page with the options.
struct Framed {
    inside: Arc<Picture>,
    size: (f32, f32),
    icon: String,
    title: String,
}

const WINDOW: &str = "framed";

impl App for Framed {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let sizes = Look::built_in().size.window.clone();
        let [width, height] = [self.size.0, self.size.1].map(|side| side + sizes.frame * 2.0);
        let height = height + sizes.title + sizes.title_below;
        let window = WindowSpec::new(WINDOW, self.title.as_str(), width, height);
        vec![window.own_frame(true)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let (width, height) = self.size;
        let inside = image(self.inside.clone(), Fit::Stretch)
            .size(width, height)
            .rigid();
        own_frame(WINDOW, &self.icon, &self.title, true, false, inside)
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}
}

impl Screen {
    /// Keeps the window as it would be on the desktop, at normal size and at twice as large.
    fn framed(&mut self, name: &str, icon: &str, title: &str) {
        let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) else {
            return self.pictures(name);
        };
        for (scale, end) in [(1.0, ""), (2.0, "@2x")] {
            self.app.set_scale(scale);
            self.app.settle();
            let window = self.app.active_window().to_owned();
            let (size, inside) = (self.app.size_of(&window), Arc::new(self.app.picture()));
            let (icon, title) = (icon.to_owned(), title.to_owned());
            let info = AppInfo {
                id: "framed",
                name: "Framed",
            };
            let mut around = Harness::unreviewed(info, move |_, _| Framed {
                inside: inside.clone(),
                size,
                icon: icon.clone(),
                title: title.clone(),
            });
            around.set_scale(scale);
            around.settle();
            around
                .save_picture(folder.join(format!("{name}{end}.png")))
                .unwrap();
        }
        self.app.set_scale(1.0);
    }
}
