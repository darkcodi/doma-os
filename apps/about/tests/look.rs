//! System Properties as a person sees it: clicks and keys through the real layout, against a service that answers when told.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-about --test look` writes a picture of every state.

use doma_about::app::{APP, AboutApp, Msg};
use doma_about::ask::{Ask, Code, Failure, News};
use doma_about::fake::{Fake, REPOSITORY, StandIn, difference, studio};
use doma_about::link::Link;
use doma_bus::types::Opened;
use doma_profile::Account;
use doma_toolkit::Harness;
use serde_json::{Value, json};

type App = Harness<AboutApp>;

fn start(fake: Fake, args: &[&str]) -> (App, StandIn) {
    start_at(1.0, fake, args)
}

/// A made-up one.
fn laptop() -> doma_hardware::Machine {
    let root = tempfile::tempdir().unwrap();
    doma_hardware::fake::machine(root.path()).unwrap()
}

fn start_at(scale: f32, fake: Fake, args: &[&str]) -> (App, StandIn) {
    let service = StandIn::new(fake);
    let theirs = service.clone();
    let args = args.iter().map(|a| a.to_string()).collect();
    let mut app = Harness::with(APP, scale, Value::Null, args, move |start, cx| {
        let link = Link::to_a_stand_in(theirs.clone(), cx, Msg::Back);
        AboutApp::with(link, laptop, start, cx)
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

fn opened(fake: Fake) -> (App, StandIn) {
    let (mut app, service) = start(fake, &[&format!("doma:sources?open={REPOSITORY}")]);
    click(&mut app, "source.go");
    (app, service)
}

/// The names of the controls whose IDs begin like this, in their order.
fn names(app: &App, ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| app.node(id).name).collect()
}

#[test]
fn system_properties_say_what_this_computer_is() {
    let mut fake = Fake::default();
    fake.setup.account = Some(Account {
        name: "ana".into(),
        full_name: Some("Ana Moreau".into()),
        picture: None,
    });
    let (mut app, service) = start(fake, &[]);
    picture(&mut app, "system-general");
    let system = [
        "about.system",
        "about.version",
        "about.build-revision",
        "about.nixos",
        "about.owner",
    ];
    let expected = [
        "Doma OS",
        "1.0",
        "4f1c9e2, 20 December 2026",
        "NixOS 26.05",
        "Ana Moreau",
    ];
    assert_eq!(names(&app, &system), expected);
    let computer = [
        "about.model",
        "about.processor",
        "about.memory",
        "about.graphics",
        "about.running",
    ];
    let expected = [
        "Lenovo ThinkPad T460s",
        "Intel Core i5-6300U, 2 cores",
        "20 GB of memory",
        "Intel HD Graphics 520",
        "Running since today 09:12",
    ];
    assert_eq!(names(&app, &computer), expected);

    click(&mut app, "about.tab.name");
    picture(&mut app, "system-name");
    let field = app.node("about.name").value.clone();
    assert_eq!(field.as_deref(), Some("desktop"));
    assert_eq!(names(&app, &["about.host"]), ["thinkpad"]);
    assert!(app.has("about.new-name"), "the network doesn’t know it yet");
    assert!(app.node("about.rename").disabled);

    click(&mut app, "about.tab.hardware");
    picture(&mut app, "system-hardware");
    let batteries = names(&app, &["about.built.battery", "about.built.battery-2"]);
    assert_eq!(batteries[1], "Holds 80% of what it held when new");
    assert_ne!(batteries[0], batteries[1]);
    click(&mut app, "about.device-manager");
    let show = |app: &str, what: &[&str]| Ask::Show {
        app: app.into(),
        what: what.iter().map(|what| what.to_string()).collect(),
    };
    let asked = [show("devices", &[])];
    assert_eq!(service.with(|f| f.done.clone()), asked);

    assert!(!app.has("about.tab.updates"));
    click(&mut app, "about.tab.advanced");
    picture(&mut app, "system-advanced");
    app.press("Escape");
    app.wait();
    assert!(app.windows().is_empty());
}

const ADVANCED: &str = "doma:system/advanced";

/// What the three buttons of the tab Advanced open.
fn windows_behind_advanced() -> [(&'static str, Ask); 3] {
    let show = |app: &str, what: &[&str]| Ask::Show {
        app: app.into(),
        what: what.iter().map(|what| what.to_string()).collect(),
    };
    [
        ("about.history", show("history", &[])),
        (
            "about.recovery-key",
            show("settings", &["doma:settings/users/recovery-key"]),
        ),
        ("about.event-viewer", show("events", &[])),
    ]
}

#[test]
fn advanced_leads_to_history_the_recovery_key_and_the_event_viewer() {
    for scale in [1.0, 1.5, 2.0] {
        let (mut app, service) = start_at(scale, Fake::default(), &[ADVANCED]);
        picture(&mut app, &format!("advanced-{scale}"));
        assert_eq!(
            names(&app, &["about.profile", "about.profile-revision"]),
            ["Set up my animation studio", "176c0b7"]
        );
        for (button, asked) in windows_behind_advanced() {
            click(&mut app, button);
            assert_eq!(service.with(|f| f.done.pop()), Some(asked), "{button}");
        }
        assert!(!app.has("about.trouble"));
    }
}

#[test]
fn the_keyboard_alone_gets_to_everything_on_advanced() {
    let (mut app, service) = start(Fake::default(), &[ADVANCED]);
    // The five tabs come first.
    (0..5).for_each(|_| app.press("Tab"));
    assert!(app.node("about.tab.advanced").focused);
    for (button, asked) in windows_behind_advanced() {
        app.press("Tab");
        assert!(app.node(button).focused, "{button} comes next");
        app.press("Space");
        app.wait();
        assert_eq!(service.with(|f| f.done.pop()), Some(asked), "{button}");
    }
}

#[test]
fn a_window_behind_advanced_that_cant_be_opened_says_so() {
    for (button, _) in windows_behind_advanced() {
        let mut fake = Fake::default();
        let text = "Event Viewer doesn’t start.";
        fake.refuse.push(("Show", Failure::new(Code::Failed, text)));
        let (mut app, _) = start(fake, &[ADVANCED]);
        click(&mut app, button);
        picture(&mut app, "advanced-trouble");
        assert_eq!(app.node("about.trouble").name, text, "{button}");
    }
}

#[test]
fn a_profile_without_a_commit_and_one_with_a_very_long_message() {
    let fake = Fake {
        profile: None,
        ..Fake::default()
    };
    let (mut app, _) = start(fake, &[ADVANCED]);
    picture(&mut app, "advanced-no-commit");
    assert_eq!(app.node("about.profile").name, "Not committed yet");
    assert!(!app.has("about.profile-revision"));

    let mut fake = Fake::default();
    let long = "Add Blender, printing and everything else that the studio needs ".repeat(5);
    if let Some(version) = &mut fake.profile {
        version.message = long;
    }
    let plain = start(Fake::default(), &[ADVANCED]).0;
    let (mut app, _) = start(fake, &[ADVANCED]);
    picture(&mut app, "advanced-long");
    // The commit is still there to read, and the button stays where it is.
    assert_eq!(app.node("about.profile-revision").name, "176c0b7");
    let place = |app: &App| app.node("about.history").bounds;
    assert_eq!(place(&app), place(&plain));
}
#[test]
fn system_properties_leads_to_the_single_update_window() {
    let (mut app, service) = open(Fake::default());
    assert!(!app.has("about.tab.updates"));
    click(&mut app, "about.new-version");
    assert_eq!(
        service.with(|f| f.done.clone()),
        [Ask::Show {
            app: "updates".into(),
            what: vec![]
        }]
    );
    assert!(!app.has("about.change-build"));
}

#[test]
fn the_old_updates_address_opens_only_doma_update() {
    let held = StandIn::new(Fake::default());
    held.be_silent(true);
    let waiting = Harness::with(
        APP,
        1.0,
        Value::Null,
        vec!["doma:system/updates".into()],
        move |start, cx| {
            let link = Link::to_a_stand_in(held.clone(), cx, Msg::Back);
            AboutApp::with(link, laptop, start, cx)
        },
    );
    assert!(waiting.windows().is_empty());
    assert!(
        !waiting.has_quit(),
        "wait for the session to open Doma Update"
    );

    let (app, service) = start(Fake::default(), &["doma:system/updates"]);
    assert_eq!(
        service.with(|f| f.done.clone()),
        [Ask::Show {
            app: "updates".into(),
            what: vec![]
        }]
    );
    assert!(app.windows().is_empty());
    assert!(app.has_quit(), "the handoff has finished");
}

/// A computer that updates Doma has this window open, and an address can name a tab of another version.
#[test]
fn what_an_older_doma_left_open_stays_open() {
    let (mut app, _) = start(Fake::default(), &["doma:system/no-such-tab"]);
    assert!(app.has("about.version"));
    click(&mut app, "about.tab.hardware");
    app.restart();
    app.wait();
    assert!(app.has("about.built"), "the tab is still in front");
    let older = json!({"about-closed": false, "address": null, "origin": null, "desktops": []});
    let mut app = Harness::with(APP, 1.0, older, Vec::new(), |start, cx| {
        let link = Link::to_a_stand_in(StandIn::new(Fake::default()), cx, Msg::Back);
        AboutApp::with(link, laptop, start, cx)
    });
    app.wait();
    assert_eq!(app.windows()[0].key, "about");
    assert_eq!(app.node("about.version").name, "1.0");
}

#[test]
fn the_question_for_an_address() {
    let mut fake = Fake::default();
    let several = Opened {
        computers: vec!["attic".into(), "studio".into()],
        ..studio()
    };
    fake.opened.insert(REPOSITORY.into(), several);
    let (mut app, _) = start(fake, &["doma:sources?open="]);
    picture(&mut app, "source-profile");
    assert!(app.node("source.go").disabled, "there is no address yet");
    app.type_text("~/x");
    let address = app.node("source.address").value;
    assert_eq!(address.as_deref(), Some("~/x"), "it has the keyboard again");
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
fn a_profile_made_to_look_harmless_or_endless() {
    let mut fake = Fake::default();
    let long = "Runs a very long command that somebody hopes nobody reads to the end ".repeat(6);
    let mut nasty = studio();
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
    fake.opened.insert(REPOSITORY.into(), nasty);
    let (mut app, _) = opened(fake);
    picture(&mut app, "use-nasty");
    let command = app.node("use.list.2");
    assert_eq!(command.name, long, "nothing hides behind dots");
    assert!(command.bounds.height > 80.0);
}

#[test]
fn everything_comes_back() {
    let (mut app, service) = opened(Fake::default());
    picture(&mut app, "use");
    assert_eq!(app.node("use.list.1").value.as_deref(), Some("sensitive"));
    assert!(service.with(|f| f.done.is_empty()));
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

/// Such as the public repository that version 0.2 had.
#[test]
fn a_repository_that_strangers_can_read_is_not_the_one_to_push_to() {
    let (mut app, service) = opened(Fake::default());
    click(&mut app, "use.confirm");
    service.finish(json!({ "needs-restart": false, "pushes": false }));
    app.wait();
    picture(&mut app, "use-done-strangers");
    let words = format!("{:?}", app.tree());
    assert!(words.contains("nothing gets pushed there"), "{words}");
}

#[test]
fn use_that_fails_says_why() {
    let (mut app, service) = opened(Fake::default());
    click(&mut app, "use.confirm");
    service.fail(
        "failed",
        "Activating it didn’t work, so the version from before is back.",
    );
    app.wait();
    picture(&mut app, "use-failed");
    assert!(!app.node("use.confirm").disabled);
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
    assert!(!app.node("source.go").disabled);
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
