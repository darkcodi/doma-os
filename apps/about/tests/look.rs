//! About Doma as a person sees it: clicks and keys through the real layout, against a service that answers when told.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-about --test look` writes a picture of every state.

use doma_about::app::{APP, AboutApp, Msg};
use doma_about::offers::{Offers, Place, fake as offers};
use doma_about::screen::fake::FakeMachine;
use doma_bus::types::{BuildsAt, Opened, Pending, PendingState};
use doma_desktop::ToCompositor;
use doma_profile::{Change, Computers};
use doma_share::ask::{Ask, Code, Failure, News};
use doma_share::fake::{Fake, MIRA, StandIn, difference, file, mira};
use doma_share::link::Link;
use doma_toolkit::{Harness, Input, Key, KeyPress, Mods};
use serde_json::{Value, json};
use std::os::unix::net::UnixListener;

type App = Harness<AboutApp>;

fn start(fake: Fake, args: &[&str]) -> (App, StandIn) {
    start_with(fake, offers::StandIn::default(), args)
}

fn start_with(fake: Fake, offers: offers::StandIn, args: &[&str]) -> (App, StandIn) {
    let service = StandIn::new(fake);
    let theirs = service.clone();
    let args = args.iter().map(|a| a.to_string()).collect();
    let mut app = Harness::with(APP, 1.0, Value::Null, args, move |start, cx| {
        let link = Link::to_a_stand_in(theirs.clone(), cx, Msg::Back);
        let offers = Offers::Fake(offers.clone());
        let mut app = AboutApp::with(link, offers, start, cx);
        app.decoder = env!("CARGO_BIN_EXE_doma-about").into();
        app
    });
    app.wait();
    (app, service)
}

fn open(fake: Fake) -> (App, StandIn) {
    start(fake, &[])
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = std::path::Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(path).unwrap();
    }
}

fn click(app: &mut App, id: &str) {
    app.click(id);
    app.wait();
}

/// A profile with a wallpaper that is really there.
fn with_wallpaper(folder: &tempfile::TempDir) -> Fake {
    let path = folder.path().join("meadow.png");
    let meadow = image::RgbImage::from_fn(640, 400, |x, y| {
        let light = (x / 40 + y / 25) % 2 == 0;
        image::Rgb(if light {
            [150, 170, 110]
        } else {
            [140, 160, 100]
        })
    });
    meadow.save(&path).unwrap();
    let mut fake = Fake::default();
    let opened = Opened {
        wallpaper: Some(path.display().to_string()),
        ..mira()
    };
    fake.opened.insert(MIRA.into(), opened);
    fake
}

fn opened(fake: Fake) -> (App, StandIn) {
    let (mut app, service) = start(fake, &[&format!("doma:sources?open={MIRA}")]);
    click(&mut app, "source.try");
    (app, service)
}

/// What the design shows: a newer release, and a repository with a few branches.
fn offered() -> offers::StandIn {
    let time = "2026-12-24T10:00:00+01:00";
    let builds = |repository: &str, branches: [&str; 3]| BuildsAt {
        repository: repository.into(),
        releases: vec![
            offers::build("1.0.1", "1.0.1", "b", time),
            offers::build("1.0", "1.0", "a", time),
        ],
        branches: branches.map(String::from).into(),
        commits: Vec::new(),
    };
    let place = |repository: &str| Place {
        repository: repository.into(),
        branch: String::new(),
    };
    let fork = "https://github.com/mira/doma";
    offers::StandIn::new(offers::Fake {
        updates: Some(offers::newer()),
        at: [
            (place(""), builds("", ["main", "touchpad", "browser"])),
            (place(fork), builds(fork, ["main", "next", "big-icons"])),
        ]
        .into(),
        ..offers::Fake::default()
    })
}

#[test]
fn it_looks_like_the_design() {
    let (mut app, _) = start_with(Fake::default(), offered(), &[]);
    picture(&mut app, "about");
    assert_eq!(app.node("about.version").name, "1.0");
    assert_eq!(app.node("about.build").name, "Official releases");
    assert_eq!(app.node("about.build-from").name, "darkcodi/doma-os");
    assert_eq!(app.node("about.newer").name, "Doma 1.0.1 is available");
    assert_eq!(app.node("about.profile-revision").name, "176c0b7");
}

#[test]
fn a_newer_doma_shows_at_once_and_how_far_its_trial_is() {
    let offers = offered();
    offers.with(|fake| fake.updates.as_mut().unwrap().list[0].tested = false);
    let (mut app, service) = start_with(Fake::default(), offers, &[]);
    let trial = json!({
        "id": "try-1", "kind": "try-updates", "state": "running", "text": "Downloading Settings", "percent": 40,
    });
    service.tell(News::Job(serde_json::from_value(trial).unwrap()));
    app.wait();
    picture(&mut app, "about-trying");
    assert_eq!(app.node("about.newer").name, "Doma 1.0.1 is available");
    let text = app.node("about.newer-text").name;
    assert!(
        text.ends_with("Doma tries it out: Downloading Settings."),
        "{text}"
    );
    assert!(app.has("about.trying") && !app.node("about.update").disabled);
}

#[test]
fn a_doma_without_finished_programs_says_so_before_the_click() {
    let offers = offered();
    offers.with(|fake| {
        let updates = fake.updates.as_mut().unwrap();
        updates.compiles = true;
        updates.list[0].tested = false;
    });
    let (mut app, _) = start_with(Fake::default(), offers, &[]);
    picture(&mut app, "about-compiles");
    let title = "Doma 1.0.1 is available, but its finished programs aren’t there yet.";
    assert_eq!(app.node("about.newer").name, title);
    let text = app.node("about.newer-text").name;
    assert!(
        text.starts_with("Update compiles Doma on this computer"),
        "{text}"
    );
    assert!(!app.node("about.update").disabled);
}

#[test]
fn where_doma_comes_from() {
    let offers = offered();
    let asked = |offers: &offers::StandIn| {
        let is_place = |ask: &&offers::Ask| matches!(ask, offers::Ask::At(_));
        offers.with(|f| f.asked.iter().filter(is_place).count())
    };
    let (mut app, service) = start_with(Fake::default(), offers.clone(), &[]);
    click(&mut app, "about.change-build");
    picture(&mut app, "origin");
    assert_eq!(app.node("origin.official").checked, Some(true));
    click(&mut app, "origin.main");
    picture(&mut app, "origin-main");
    click(&mut app, "origin.folder");
    picture(&mut app, "origin-folder");
    click(&mut app, "origin.fork");
    click(&mut app, "origin.repo");
    app.type_text("mira/doma");
    picture(&mut app, "origin-fork");
    // Return only says that the address is complete.
    assert_eq!(asked(&offers), 1, "the official one");
    app.press("Return");
    app.wait();
    assert_eq!(asked(&offers), 2);
    assert!(app.has("origin.use") && service.with(|f| f.done.is_empty()));
    click(&mut app, "origin.forkMain");
    click(&mut app, "origin.their-branch");
    click(&mut app, "origin.their-branch.1");
    assert_eq!(app.node("origin.forkMain").name, "Fork, next branch");
    picture(&mut app, "origin-fork-main");
    click(&mut app, "origin.use");
    let set = Change::Set {
        key: "build".into(),
        value: "https://github.com/mira/doma#next".into(),
        computers: Computers::All,
    };
    assert_eq!(
        service.with(|f| f.done.clone()),
        [Ask::Apply(vec![set]), Ask::Build]
    );
    assert!(!app.has("origin.use"));
}

#[test]
fn opening_the_menu_of_branches_asks_for_them() {
    let (mut app, _) = start_with(Fake::default(), offered(), &[]);
    click(&mut app, "about.change-build");
    click(&mut app, "origin.forkMain");
    click(&mut app, "origin.repo");
    app.type_text("mira/nothing");
    assert!(!app.has("origin.status"));
    click(&mut app, "origin.their-branch");
    app.press("Escape");
    let status = app.node("origin.status").name;
    assert_eq!(status, "There is no repository.");
    picture(&mut app, "origin-nothing-there");
    assert!(!app.node("origin.use").disabled);
}

#[test]
fn a_menu_has_the_other_versions() {
    let (mut app, service) = start_with(Fake::default(), offered(), &[]);
    click(&mut app, "about.versions");
    let lines: Vec<String> = app.open_menu().into_iter().map(|item| item.text).collect();
    assert_eq!(
        lines,
        ["1.0.1  24 December", "1.0  24 December  (you have it)"]
    );
    picture(&mut app, "about-versions");
    click(&mut app, "about.versions.0");
    let done = service.with(|f| f.done.clone());
    assert!(matches!(&done[..], [Ask::Apply(_), Ask::Build]), "{done:?}");
}

#[test]
fn a_new_build_waits_for_a_click() {
    let (mut app, service) = open(Fake::default());
    let pending = |state| Pending {
        difference: difference("build", "Doma from codeberg.org/mira/doma", true),
        state,
        snapshot: Some("sha256-77".into()),
        error: Some(
            "The build of doma-compositor failed. Its last lines are in Your changes.".into(),
        ),
        log: None,
    };
    service.with(|f| {
        f.setup.build = "https://codeberg.org/mira/doma".into();
        f.status.pending = vec![pending(PendingState::Built)];
    });
    service.tell(News::Changed);
    app.wait();
    picture(&mut app, "about-next-build");
    assert!(!app.has("about.needs-restart"));
    let why = "It needs a restart, because the kernel is new.";
    service.with(|f| f.status.restart = Some(why.into()));
    service.tell(News::StatusChanged);
    app.wait();
    assert_eq!(app.node("about.needs-restart").name, why);
    picture(&mut app, "about-needs-restart");
    click(&mut app, "about.activate");
    assert_eq!(
        service.with(|f| f.done.last().cloned()),
        Some(Ask::Activate("sha256-77".into()))
    );
    service.with(|f| f.status.pending = vec![pending(PendingState::NeedsRestart)]);
    service.tell(News::StatusChanged);
    let done = json!({"id": "activate-1", "kind": "activate", "state": "done", "text": ""});
    service.tell(News::Job(serde_json::from_value(done).unwrap()));
    app.wait();
    assert_eq!(
        app.node("about.next-build").name,
        "codeberg.org/mira/doma starts with the next restart"
    );
    assert!(!app.has("about.needs-restart"));
    picture(&mut app, "about-waits");
    service.with(|f| f.status.pending = vec![pending(PendingState::Failed)]);
    service.tell(News::StatusChanged);
    app.wait();
    picture(&mut app, "about-build-failed");
    assert!(!app.has("about.activate"));
}

#[test]
fn the_question_for_an_address() {
    let mut fake = Fake::default();
    let several = Opened {
        computers: vec!["attic".into(), "studio".into()],
        ..mira()
    };
    fake.opened.insert(MIRA.into(), several);
    let (mut app, _) = open(fake);
    click(&mut app, "about.open-someones");
    picture(&mut app, "source-profile");
    assert!(app.node("source.try").disabled, "there is no address yet");
    app.type_text("~/x");
    let address = app.node("source.address").value;
    assert_eq!(address.as_deref(), Some("~/x"), "it has the keyboard again");
    click(&mut app, "source.browse");
    picture(&mut app, "source-browse");
    app.press("Escape");
    app.press("Escape");
    app.wait();
    assert!(!app.has("source.address"));
}

#[test]
fn only_the_question_opens_for_another_program() {
    let (mut app, _) = start(Fake::default(), &["doma:sources?open="]);
    assert!(app.has("source.address") && !app.has("about.version"));
    app.press("Escape");
    app.wait();
    assert!(app.windows().is_empty());
}

#[test]
fn how_it_differs() {
    let folder = tempfile::tempdir().unwrap();
    let (mut app, service) = opened(with_wallpaper(&folder));
    picture(&mut app, "review");
    assert!(app.has("review.picture"), "the wallpaper is decoded");
    assert_eq!(app.node("review.name").name, "Music room");
    assert_eq!(
        app.node("review.list.1").value.as_deref(),
        Some("sensitive")
    );
    assert!(service.with(|f| f.done.is_empty()));
    click(&mut app, "review.save-as");
    picture(&mut app, "alert-save");
}

#[test]
fn a_profile_made_to_look_harmless_or_endless() {
    let mut fake = Fake::default();
    let long = "Runs a very long command that somebody hopes nobody reads to the end ".repeat(6);
    let mut nasty = mira();
    nasty.name = "x".repeat(300);
    nasty.source = format!("https://example.org/{}/{}", "y".repeat(80), "z".repeat(200));
    nasty.build = "https://example.org/somebody/doma".into();
    nasty.official_build = false;
    nasty.differences.insert(
        0,
        difference(
            "build",
            "Doma from example.org/somebody/doma, not an official release",
            true,
        ),
    );
    nasty
        .differences
        .insert(1, difference("startup.run.x", &long, true));
    nasty.missing = vec!["A sign-in to Tailscale".into()];
    nasty.gone = vec!["~/diary.txt".into()];
    fake.opened.insert(MIRA.into(), nasty);
    let (mut app, _) = opened(fake);
    picture(&mut app, "review-nasty");
    let command = app.node("review.list.4");
    assert_eq!(command.name, long, "nothing hides behind dots");
    assert!(command.bounds.height > 80.0);
    assert!(app.has("review.build.mine"));
}

#[test]
fn use_on_this_machine() {
    let folder = tempfile::tempdir().unwrap();
    let (mut app, service) = opened(with_wallpaper(&folder));
    click(&mut app, "review.use");
    picture(&mut app, "alert-use");
    click(&mut app, "alert.review");
    picture(&mut app, "use");
    assert_eq!(app.node("use.computer.desktop").checked, Some(true));
    assert_eq!(app.node("use.computer.thinkpad").checked, Some(false));
    click(&mut app, "use.confirm");
    service.job(|job| {
        job.text = "Building Ardour".into();
        job.percent = Some(62);
    });
    app.wait();
    picture(&mut app, "use-working");
    service.finish(json!({ "generation": 13, "needs-restart": true }));
    app.wait();
    picture(&mut app, "use-done");
    click(&mut app, "use.show-changes");
    assert!(service.with(|f| {
        f.done
            .iter()
            .any(|a| matches!(a, Ask::Show { app, .. } if app == "changes"))
    }));
}

#[test]
fn use_that_fails_says_why() {
    let (mut app, service) = opened(Fake::default());
    click(&mut app, "review.use");
    click(&mut app, "alert.review");
    click(&mut app, "use.confirm");
    service.fail(
        "failed",
        "Activating it didn’t work, so the version from before is back.",
    );
    app.wait();
    picture(&mut app, "use-failed");
    assert!(!app.node("use.confirm").disabled);
}

/// A preview with a machine behind it that shows this picture.
fn preview(app: &mut App, service: &StandIn, folder: &tempfile::TempDir) -> Machine {
    let socket = folder.path().join("display.sock");
    let door = UnixListener::bind(&socket).unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let machine = runtime.spawn(FakeMachine::answer(door));
    click(app, "review.try");
    service.job(|job| job.result = Some(json!({ "display": socket })));
    app.wait();
    let machine = runtime.block_on(machine).unwrap().unwrap();
    let (width, height) = (882u32, 551u32);
    let meadow: Vec<u8> = (0..width * height)
        .flat_map(|n| match (n % width / 60 + n / width / 40) % 2 {
            0 => [150, 170, 110, 255],
            _ => [140, 160, 100, 255],
        })
        .collect();
    runtime
        .block_on(machine.show(width, height, &meadow))
        .unwrap();
    app.wait_until("the picture shows", |app| app.has("preview.screen"));
    Machine { machine, runtime }
}

struct Machine {
    machine: FakeMachine,
    runtime: tokio::runtime::Runtime,
}

impl Machine {
    fn hears(&mut self) -> String {
        let heard = self.machine.heard.recv();
        let limit = std::time::Duration::from_secs(10);
        self.runtime
            .block_on(async { tokio::time::timeout(limit, heard).await })
            .unwrap()
            .unwrap()
    }
}

#[test]
fn a_preview_from_start_to_end() {
    let folder = tempfile::tempdir().unwrap();
    let (mut app, service) = opened(Fake::default());
    let mut machine = preview(&mut app, &service, &folder);
    picture(&mut app, "preview");
    // The desktop inside is as large as the place it is shown in, so no pixel is stretched.
    let place = app.node("preview.screen").bounds;
    let size = format!("size {}×{}", place.width, place.height);
    let frames: Vec<&str> = app
        .told_desktop
        .iter()
        .filter_map(|line| match line {
            ToCompositor::Frame { window, style, .. } if window.as_deref() == Some("preview-1") => {
                Some(style.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(frames, ["preview"]);
    assert_eq!(machine.hears(), size);
    click(&mut app, "preview.screen");
    assert_eq!(app.node("preview.screen").value.as_deref(), Some("inside"));
    picture(&mut app, "preview-inside");
    while machine.hears() != "button 0 up" {}
    // Keys go in as they are on the keyboard, whatever is written on them, and stay down until they are let go.
    let key = |app: &mut App, code: u32, down: bool| {
        let press = KeyPress {
            code: Some(code),
            ..KeyPress::new(Key::Modifier, Mods::NONE)
        };
        app.write(&match down {
            true => Input::Key(press),
            false => Input::KeyUp(code),
        });
        app.wait();
    };
    key(&mut app, 125, true);
    assert_eq!(machine.hears(), "press 0xdb", "Super goes in, too");
    key(&mut app, 125, false);
    assert_eq!(machine.hears(), "release 0xdb");
    assert!(app.wants_all_keys());
    // The way out, as the bar says.
    for (code, down) in [(29, true), (56, true), (56, false)] {
        key(&mut app, code, down);
    }
    assert!(!app.wants_all_keys());
    assert_eq!(app.node("preview.screen").value.as_deref(), Some("outside"));
    let heard = [(); 4].map(|()| machine.hears());
    assert_eq!(
        heard,
        ["press 0x1d", "press 0x38", "release 0x38", "release 0x1d"],
        "and nothing stays down inside"
    );

    service.with(|f| f.inside = vec![file("~/notes.txt", 100)]);
    click(&mut app, "preview.save-as");
    picture(&mut app, "preview-save-as");
    app.press("Escape");
    app.close("preview-1");
    app.wait();
    picture(&mut app, "alert-one-file");
    click(&mut app, "alert.take-it-with-me");
    assert!(
        app.windows().is_empty(),
        "and the app has nothing more to do"
    );
}

#[test]
fn a_preview_on_its_way_and_after_a_crash() {
    let (mut app, service) = opened(Fake::default());
    click(&mut app, "review.try");
    service.job(|job| {
        job.text = "Downloading Ardour and 14 more".into();
        job.percent = Some(30);
    });
    app.wait();
    picture(&mut app, "preview-starting");
    service.job(|job| job.result = Some(json!({})));
    app.wait();
    service.with(|f| {
        f.inside = (1..=9)
            .map(|n| file(&format!("~/Recordings/take-{n}.flac"), n * 1_300_000))
            .collect();
    });
    service.fail("crashed", "The system in the preview has stopped working.");
    app.wait();
    picture(&mut app, "preview-stopped");
    click(&mut app, "preview.close");
    picture(&mut app, "alert-files");
    click(&mut app, "alert.take.~/Recordings/take-2.flac");
    click(&mut app, "alert.take-it-with-me");
    let taken = service.with(|f| {
        f.done.iter().find_map(|a| match a {
            Ask::TakeFiles { paths, .. } => Some(paths.len()),
            _ => None,
        })
    });
    assert_eq!(taken, Some(8));
}

#[test]
fn what_cant_be_opened_says_why() {
    let mut fake = Fake::default();
    let text =
        "doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \"wallpaper\"?";
    fake.refuse
        .push(("Open", Failure::new(Code::Refused, text)));
    let (mut app, _) = opened(fake);
    picture(&mut app, "source-failed");
    assert_eq!(app.node("source.trouble").name, text);
    assert!(!app.node("source.try").disabled);
}

#[test]
fn without_a_service_the_window_says_so() {
    let mut fake = Fake::default();
    fake.refuse.push(("Sources", Failure::gone()));
    let (mut app, service) = open(fake);
    picture(&mut app, "about-gone");
    assert!(app.has("about.try-again"));
    service.tell(News::Back);
    app.wait();
    assert!(!app.has("about.try-again"));
}
