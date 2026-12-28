//! System Properties as a person sees it: clicks and keys through the real layout, against a service that answers when told.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-about --test look` writes a picture of every state.

use doma_about::app::{APP, AboutApp, Msg};
use doma_about::ask::{Ask, Code, Failure, News};
use doma_about::fake::{Fake, REPOSITORY, StandIn, difference, studio};
use doma_about::link::Link;
use doma_about::offers::{Offers, Place, fake as offers};
use doma_bus::types::{BuildsAt, Opened, Pending, PendingState};
use doma_profile::{Account, Change, Computers};
use doma_toolkit::Harness;
use serde_json::{Value, json};

type App = Harness<AboutApp>;

fn start(fake: Fake, args: &[&str]) -> (App, StandIn) {
    start_with(fake, offers::StandIn::default(), args)
}

/// A made-up one.
fn laptop() -> doma_hardware::Machine {
    let root = tempfile::tempdir().unwrap();
    doma_hardware::fake::machine(root.path()).unwrap()
}

fn start_with(fake: Fake, offers: offers::StandIn, args: &[&str]) -> (App, StandIn) {
    start_all(1.0, fake, offers, args)
}

fn start_at(scale: f32, fake: Fake, args: &[&str]) -> (App, StandIn) {
    start_all(scale, fake, offers::StandIn::default(), args)
}

fn start_all(scale: f32, fake: Fake, offers: offers::StandIn, args: &[&str]) -> (App, StandIn) {
    let service = StandIn::new(fake);
    let theirs = service.clone();
    let args = args.iter().map(|a| a.to_string()).collect();
    let mut app = Harness::with(APP, scale, Value::Null, args, move |start, cx| {
        let link = Link::to_a_stand_in(theirs.clone(), cx, Msg::Back);
        let offers = Offers::Fake(offers.clone());
        AboutApp::with(link, offers, laptop, start, cx)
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

/// The tab with what runs and what is newer.
const UPDATES: &str = "doma:system/updates";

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
    let (mut app, service) = start_with(fake, offered(), &[]);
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

    click(&mut app, "about.tab.updates");
    picture(&mut app, "system-updates");
    let build = names(&app, &["about.build", "about.build-from", "about.newer"]);
    let expected = [
        "Official releases",
        "darkcodi/doma-os",
        "Doma 1.0.1 is available",
    ];
    assert_eq!(build, expected);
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
fn a_newer_doma_is_a_click_away() {
    let (mut app, _) = start_with(Fake::default(), offered(), &[]);
    assert!(!app.has("about.update"));
    click(&mut app, "about.new-version");
    assert!(app.has("about.update"));
    // And there is nothing to click if there is none.
    let (app, _) = open(Fake::default());
    assert!(!app.has("about.new-version"));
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
        AboutApp::with(link, Offers::Fake(offered()), laptop, start, cx)
    });
    app.wait();
    assert_eq!(app.windows()[0].key, "about");
    assert_eq!(app.node("about.version").name, "1.0");
}

#[test]
fn a_newer_doma_on_its_way_shows_how_far_it_is_and_a_button_to_stop() {
    let (mut app, service) = start_with(Fake::default(), offered(), &[UPDATES]);
    let getting = json!({
        "id": "update-1", "kind": "update", "state": "running", "text": "Downloading, 52 MB of 130 MB", "percent": 40,
    });
    service.tell(News::Job(serde_json::from_value(getting).unwrap()));
    app.wait();
    picture(&mut app, "about-getting");
    assert_eq!(app.node("about.newer").name, "Getting the new version");
    let text = app.node("about.newer-text").name;
    assert!(text.starts_with("Downloading, 52 MB of 130 MB."), "{text}");
    assert!(app.has("about.getting") && !app.has("about.update"));
    assert!(!app.node("about.stop").disabled);
}

#[test]
fn a_doma_without_finished_programs_says_so_before_the_click() {
    let offers = offered();
    offers.with(|fake| {
        let updates = fake.updates.as_mut().unwrap();
        updates.compiles = true;
    });
    let (mut app, _) = start_with(Fake::default(), offers, &[UPDATES]);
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
    let (mut app, service) = start_with(Fake::default(), offers.clone(), &[UPDATES]);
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
    let (mut app, _) = start_with(Fake::default(), offered(), &[UPDATES]);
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
    let (mut app, service) = start_with(Fake::default(), offered(), &[UPDATES]);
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
    let (mut app, service) = start(Fake::default(), &[UPDATES]);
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
