//! Software without a window: what it asks for, and what it shows, however late or badly the answers come.

use doma_bus::types::{JobState, PendingState};
use doma_profile::{Change, Computers, Shortcut};
use doma_software::fake::{FakeDoma, FakeShelf};
use doma_software::model::{Button, Effect, Going, Model};
use doma_software::service::{Ask, Kind, Told, Trouble};
use doma_software::shelf::Shelf;
use std::collections::VecDeque;
use std::sync::Arc;

/// Software with its services. Answers wait in `mail` until the test delivers them.
struct World {
    app: Model,
    doma: FakeDoma,
    shelf: FakeShelf,
    mail: VecDeque<Told>,
    searches: VecDeque<String>,
}

impl World {
    fn new(doma: FakeDoma) -> World {
        World::restored(doma, None)
    }

    fn restored(doma: FakeDoma, saved: Option<serde_json::Value>) -> World {
        let mut world = World {
            app: Model::start(saved, None),
            doma,
            shelf: FakeShelf::new(),
            mail: VecDeque::from([Told::Ready]),
            searches: VecDeque::new(),
        };
        world.settle();
        world
    }

    /// Carries out what the app wants done. Nothing is delivered.
    fn carry_out(&mut self) {
        for effect in self.app.effects() {
            match effect {
                Effect::Ask(ask) => {
                    let answer = self.doma.answer(&ask);
                    self.mail.push_back(answer);
                }
                Effect::ReadShelf => self.app.shelf(Ok(Arc::new(self.shelf.clone()))),
                Effect::Search { words } => self.searches.push_back(words),
            }
        }
        self.mail.extend(self.doma.news.drain(..));
    }

    /// Delivers everything until nothing is left to do.
    fn settle(&mut self) {
        for _ in 0..200 {
            self.carry_out();
            if let Some(words) = self.searches.pop_front() {
                self.app.found(&words, self.shelf.search(&words));
            } else if let Some(told) = self.mail.pop_front() {
                self.app.told(told);
            } else {
                return;
            }
        }
        panic!("Software never comes to rest");
    }

    fn select(&mut self, app: &str) {
        let row = self.app.row_of(app).expect("in the list");
        self.app.select(row);
    }

    fn label(&self, app: &str) -> String {
        let row = self.app.row_of(app).expect("in the list");
        self.app.row(row).expect("a row").label
    }

    fn going(&self) -> Option<Going> {
        self.app.detail().expect("an app is selected").going
    }

    fn titles(&self) -> Vec<String> {
        (0..self.app.count())
            .map(|row| self.app.row(row).expect("a row").title)
            .collect()
    }

    fn applied(&self) -> Vec<Vec<Change>> {
        let asked = self.doma.asked.iter();
        asked
            .filter_map(|ask| match ask {
                Ask::Apply(changes) => Some(changes.clone()),
                _ => None,
            })
            .collect()
    }

    fn times(&self, is: impl Fn(&Ask) -> bool) -> usize {
        self.doma.asked.iter().filter(|ask| is(ask)).count()
    }

    fn install_here(&mut self, app: &str) {
        self.select(app);
        self.app.install();
        self.settle();
    }
}

/// A service that builds every app and waits for **Activate**, as it does today only for those that need a part of the system.
fn older() -> FakeDoma {
    let mut doma = FakeDoma::new();
    doma.knows_no_set = true;
    doma
}

fn working(text: &str, percent: Option<u8>) -> Option<Going> {
    Some(Going::Working {
        text: text.into(),
        percent,
    })
}

const ON: Option<Button> = Some(Button {
    enabled: true,
    default: false,
});
const DEFAULT: Option<Button> = Some(Button {
    enabled: true,
    default: true,
});

// Finding.

#[test]
fn the_list_is_in_the_order_of_names_and_the_rest_is_a_search_away() {
    let world = World::new(FakeDoma::new());
    assert_eq!(world.app.count(), 11);
    assert_eq!(world.titles()[..3], ["Audacity", "Blender", "Firefox"]);
    assert_eq!(world.app.hint(), "Search finds 3 more.");
    assert_eq!(world.app.nothing(), None);
    assert_eq!(world.app.selected(), None, "none looks recommended");
}

#[test]
fn the_window_says_something_before_anyone_has_answered() {
    let mut app = Model::start(None, None);
    assert_eq!(app.effects(), [Effect::ReadShelf]);
    assert_eq!(app.nothing().as_deref(), Some("Reading the list of apps"));
    assert_eq!(app.detail(), None);
    app.shelf(Ok(Arc::new(FakeShelf::new())));
    // Apps can be looked at while the profile service is still silent. Installing has to wait.
    app.select(0);
    let detail = app.detail().expect("the first app");
    assert_eq!(detail.app.title, "Audacity");
    assert_eq!(
        detail.install,
        Some(Button {
            enabled: false,
            default: true
        })
    );
    app.install();
    assert_eq!(app.dialog(), None);
}

#[test]
fn a_broken_catalog_says_so_and_can_be_read_again() {
    let mut app = Model::start(None, None);
    app.effects();
    app.shelf(Err("Software can't read its list of apps.".into()));
    assert!(app.shelf_failed());
    assert_eq!(
        app.nothing().as_deref(),
        Some("Software can't read its list of apps.")
    );
    app.read_shelf_again();
    assert_eq!(app.effects(), [Effect::ReadShelf]);
    assert_eq!(app.nothing().as_deref(), Some("Reading the list of apps"));
}

#[test]
fn typing_finds_everything_in_nixpkgs() {
    let mut world = World::new(FakeDoma::new());
    world.app.find("bl");
    world.settle();
    assert_eq!(world.titles(), ["Blender", "Blobby"]);
    assert_eq!(world.app.hint(), "2 found");
    world.select("blobby");
    let facts = world.app.detail().expect("blobby").facts;
    assert_eq!(
        facts,
        [("Version", "1.0".into()), ("Website", "example.org".into())]
    );
    world.app.find("nothing like it");
    world.settle();
    assert_eq!(
        world.app.nothing().as_deref(),
        Some("Nothing by that name. Try a shorter word.")
    );
    assert_eq!(world.app.hint(), "0 found");
    assert_eq!(world.app.detail(), None);
    world.app.find("  ");
    world.settle();
    assert_eq!(world.app.count(), 11);
}

#[test]
fn a_slow_search_never_replaces_a_newer_one_and_searches_dont_pile_up() {
    let mut world = World::new(FakeDoma::new());
    for words in ["b", "bl", "ble", "blender"] {
        world.app.find(words);
    }
    world.carry_out();
    // One search at a time, however fast someone types.
    assert_eq!(world.searches, ["b"]);
    let words = world.searches.pop_front().expect("the first");
    let places = world.shelf.search(&words);
    world.app.found(&words, places);
    world.carry_out();
    assert_eq!(world.searches, ["blender"]);
    world.settle();
    assert_eq!(world.titles(), ["Blender"]);

    // The result arrives after the field was cleared.
    world.app.find("gimp");
    world.carry_out();
    world.app.find("");
    world.settle();
    assert_eq!(world.app.count(), 11);
}

#[test]
fn the_selected_app_stays_selected_while_the_list_changes() {
    let mut world = World::new(FakeDoma::new());
    world.select("blender");
    world.app.find("bl");
    world.settle();
    assert_eq!(world.app.detail().expect("one").app.name, "blender");
    // It isn't in this list, so the first one is shown. It comes back with its list.
    world.app.find("gimp");
    world.settle();
    assert_eq!(world.app.detail().expect("one").app.name, "gimp");
    world.app.find("");
    assert_eq!(world.app.detail().expect("one").app.name, "blender");
}

#[test]
fn installed_apps_can_be_shown_alone() {
    let mut doma = FakeDoma::new();
    doma.setup.software.apps.push("my-own-tool".into());
    let mut world = World::new(doma);
    world.app.find("bl");
    world.settle();
    world.app.show_only_installed(true);
    assert_eq!(world.app.count(), 0);
    world.app.find("");
    assert_eq!(world.titles(), ["Firefox", "My-own-tool"]);
    assert_eq!(world.app.hint(), "2 installed");
    // Someone wrote it into the profile by hand, and the catalog has never heard of it.
    assert_eq!(
        world.app.row(1).expect("a row").summary,
        "Not in the list of apps"
    );
    world.app.find("bl");
    world.app.show_only_installed(false);
    world.settle();
    assert_eq!(world.titles(), ["Blender", "Blobby"]);
}

#[test]
fn another_program_can_ask_for_an_app() {
    let mut app = Model::start(None, Some("blobby".into()));
    app.effects();
    let shelf = FakeShelf::new();
    app.shelf(Ok(Arc::new(shelf.clone())));
    let words = match app.effects().as_slice() {
        [Effect::Search { words }] => words.clone(),
        other => panic!("{other:?}"),
    };
    app.found(&words, shelf.search(&words));
    assert_eq!(app.query(), "Blobby");
    assert_eq!(app.detail().expect("one").app.name, "blobby");
    app.show("doma:software");
    assert_eq!(app.query(), "Blobby", "the window alone");
    app.show("doma:software/blender");
    assert_eq!(app.query(), "");
    assert_eq!(app.detail().expect("one").app.name, "blender");
}

#[test]
fn unfree_software_is_named_as_such() {
    let mut world = World::new(FakeDoma::new());
    assert_eq!(world.label("steam"), "Unfree");
    world.select("steam");
    let facts = world.app.detail().expect("steam").facts;
    assert!(
        facts
            .iter()
            .any(|(name, value)| *name == "License" && value.starts_with("Unfree")),
        "{facts:?}"
    );
}

#[test]
fn an_app_that_needs_the_system_says_so_before_installing() {
    let sentence =
        "It becomes a part of the system. That takes some minutes, and you activate it at the end.";
    let mut world = World::new(FakeDoma::new());
    let says = |world: &World| {
        let facts = world.app.detail().expect("an app").facts;
        facts.contains(&("System", sentence.into()))
    };
    world.select("blender");
    assert!(!says(&world));

    // Before the click, which asks nothing.
    world.select("steam");
    assert!(says(&world));
    world.app.install();
    assert_eq!(world.app.dialog(), None);
    world.settle();
    assert!(!says(&world), "it is on its way, and says so itself");
}

#[test]
fn holes_that_nobody_has_fixed_are_named_before_installing() {
    let mut world = World::new(FakeDoma::new());
    world.shelf.apps[2].insecure = true;
    world.app.shelf(Ok(Arc::new(world.shelf.clone())));
    world.select("gimp");
    let facts = world.app.detail().expect("gimp").facts;
    assert!(
        facts.iter().any(|(name, _)| *name == "Caution"),
        "{facts:?}"
    );
}

// Installing.

#[test]
fn installing_builds_and_activates() {
    let mut world = World::new(FakeDoma::new());
    world.select("blender");
    let detail = world.app.detail().expect("blender");
    assert_eq!(
        (detail.install, detail.remove, detail.open),
        (DEFAULT, None, None)
    );

    world.app.install();
    assert_eq!(world.app.dialog(), None);
    assert_eq!(world.going(), working("Adding it to your profile", None));
    world.settle();
    assert_eq!(
        world.applied(),
        [[Change::AddApp {
            app: "blender".into(),
            computers: Computers::All,
        }]]
    );
    assert_eq!(world.label("blender"), "Downloading");
    assert_eq!(world.going(), working("Getting Blender ready", None));
    let detail = world.app.detail().expect("blender");
    assert_eq!((detail.open, detail.remove), (None, ON));

    world.doma.progress("job-1", 40, "Downloading blender-5.1");
    world.settle();
    assert_eq!(world.going(), working("Downloading blender-5.1", Some(40)));

    world.doma.arrived("blender");
    world.settle();
    assert_eq!(
        (world.label("blender"), world.going()),
        ("Installed".into(), None)
    );
    let detail = world.app.detail().expect("blender");
    assert_eq!(
        (detail.open, detail.remove, detail.install),
        (DEFAULT, ON, None)
    );
    let more = |ask: &Ask| matches!(ask, Ask::Build | Ask::Activate(_));
    assert_eq!(world.times(more), 0, "one click was enough");
}

#[test]
fn what_needs_the_system_is_built_and_waits_for_activate() {
    // An older service builds every app.
    for (app, title, doma) in [
        ("steam", "Steam", FakeDoma::new()),
        ("blender", "Blender", older()),
    ] {
        let mut world = World::new(doma);
        world.install_here(app);
        assert_eq!(world.label(app), "Building");
        assert_eq!(world.going(), working("Building", None));

        world.doma.progress("job-1", 40, "Building something");
        world.settle();
        assert_eq!(world.going(), working("Building", Some(40)));

        world.doma.finish("job-1", JobState::Done, None);
        world.settle();
        assert_eq!(world.label(app), "Built, not active yet");
        assert_eq!(
            world.going(),
            Some(Going::Built {
                changes: vec![format!("{title} installed")],
                restart: None,
            })
        );
        // Not before the owner says so.
        assert_eq!(world.times(|ask| matches!(ask, Ask::Activate(_))), 0);

        world.app.activate();
        world.app.activate();
        assert_eq!(world.going(), working("Activating", None));
        world.settle();
        assert_eq!(
            world.times(|ask| *ask == Ask::Activate("sha256-job-1".into())),
            1
        );
        world.doma.finish("job-2", JobState::Done, None);
        world.settle();
        assert_eq!(world.label(app), "Installed");
        assert_eq!(world.app.detail().expect(app).open, DEFAULT);
    }
}

#[test]
fn several_apps_arrive_side_by_side() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    world.install_here("gimp");
    world.install_here("steam");
    let job = |app: &str| world.doma.job_about(app).expect("on its way");
    let (blender, gimp) = (job("blender"), job("gimp"));
    let build = world.doma.jobs.values().find(|job| job.kind == "build");
    let build = build.expect("Steam needs one").id.clone();
    world.doma.progress(&blender, 10, "Downloading blender-5.1");
    world.doma.progress(&gimp, 80, "Downloading gimp-3.2");
    world.doma.progress(&build, 50, "Building steam-1.0");
    world.settle();
    // Each says how far it is itself, and not how far the others are.
    assert_eq!(world.going(), working("Building", Some(50)));
    world.select("blender");
    assert_eq!(world.going(), working("Downloading blender-5.1", Some(10)));
    world.select("gimp");
    assert_eq!(world.going(), working("Downloading gimp-3.2", Some(80)));

    world.doma.arrived("gimp");
    world.settle();
    let labels = |world: &World| ["blender", "gimp", "steam"].map(|app| world.label(app));
    assert_eq!(labels(&world), ["Downloading", "Installed", "Building"]);

    // The same for the switch to what was built.
    world.doma.finish(&build, JobState::Done, None);
    world.settle();
    world.select("steam");
    world.app.activate();
    world.settle();
    assert_eq!(world.going(), working("Activating", None));
    world.select("blender");
    assert_eq!(world.going(), working("Downloading blender-5.1", Some(10)));
    world.doma.arrived("blender");
    world.settle();
    assert_eq!(labels(&world)[0], "Installed");
}

#[test]
fn an_app_that_cant_be_had_stands_in_nobodys_way() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    world.install_here("steam");
    world.install_here("gimp");
    let job = world.doma.job_about("gimp").expect("on its way");
    let error = "The download broke off. Nothing has changed, and what has arrived is kept.";
    world.doma.finish(&job, JobState::Failed, Some(error));
    world.settle();
    let labels = |world: &World| ["blender", "gimp", "steam"].map(|app| world.label(app));
    assert_eq!(labels(&world), ["Downloading", "Not installed", "Building"]);
    let Some(Going::Failed { text, .. }) = world.going() else {
        panic!("{:?}", world.going())
    };
    assert_eq!(text, error);
    assert_eq!(world.app.detail().expect("gimp").open, None);

    // The build for Steam goes on meanwhile, and one click is one question.
    let builds = world.times(|ask| *ask == Ask::Build);
    world.app.build();
    world.app.build();
    assert_eq!(world.going(), working("Getting GIMP ready", None));
    assert_eq!(world.label("gimp"), "Downloading");
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::Build), builds + 1);
    assert_eq!(labels(&world), ["Downloading", "Downloading", "Building"]);

    let job = world.doma.job_about("gimp").expect("once more");
    world.doma.finish(&job, JobState::Failed, Some(error));
    world.settle();
    assert_eq!(
        world.label("gimp"),
        "Not installed",
        "the build still goes on"
    );
    world.app.undo();
    world.settle();
    assert_eq!((world.label("gimp"), world.going()), (String::new(), None));
    // Nothing of that has to do with the system.
    assert_eq!(world.times(|ask| *ask == Ask::Build), builds + 1);
}

/// **Retry** for an app is a job of the same kind as a build, and it goes on for as long as the download does.
#[test]
fn a_job_that_waits_for_an_app_is_no_build_of_the_system() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    let job = world.doma.job_about("blender").expect("on its way");
    world.doma.finish(&job, JobState::Failed, None);
    world.settle();
    world.app.build();
    world.settle();
    let builds = world.times(|ask| *ask == Ask::Build);
    let build = world.doma.jobs.values().find(|job| job.kind == "build");
    let build = build.expect("it waits for Blender").id.clone();
    world.doma.progress(&build, 40, "Downloading blender-5.1");
    // Somebody adds Steam in a terminal, and nobody builds it.
    world.doma.answer(&Ask::Apply(vec![Change::AddApp {
        app: "steam".into(),
        computers: Computers::All,
    }]));
    world.settle();
    world.select("steam");
    assert_eq!(world.label("steam"), "Not active yet");
    assert_eq!(world.going(), Some(Going::Waiting));
    // The button does something.
    world.app.build();
    world.app.build();
    assert_eq!(world.going(), working("Building", None));
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::Build), builds + 1);
    assert_eq!(world.going(), working("Building", None));
}

#[test]
fn an_app_that_comes_with_the_next_system_is_activated_with_it() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("steam");
    let build = world.doma.jobs.values().find(|job| job.kind == "build");
    let build = build.expect("Steam needs one").id.clone();
    world.install_here("blender");
    let job = world.doma.job_about("blender").expect("on its way");
    world.doma.finish(&build, JobState::Done, None);
    world.doma.finish(&job, JobState::Cancelled, None);
    let pending = &mut world.doma.status.pending;
    let snapshot = pending[0].snapshot.clone();
    assert!(snapshot.is_some());
    pending[1].snapshot = snapshot.clone();
    world.settle();
    assert_eq!(world.label("blender"), "Not active yet");
    let Some(Going::Built { changes, .. }) = world.going() else {
        panic!("{:?}", world.going())
    };
    assert_eq!(changes, ["Steam installed", "Blender installed"]);
    world.app.activate();
    assert_eq!(world.going(), working("Activating", None));
    world.settle();
    let activates = Ask::Activate(snapshot.expect("built"));
    assert_eq!(world.times(|ask| *ask == activates), 1);
}

#[test]
fn an_app_that_couldnt_be_removed_still_opens() {
    let mut world = World::new(FakeDoma::with(&["desktop"]));
    world.select("firefox");
    world.app.remove();
    world.app.confirm();
    world.settle();
    let job = world.doma.job_about("firefox").expect("on its way");
    let error = "The disk is full. Nothing has changed.";
    world.doma.finish(&job, JobState::Failed, Some(error));
    world.settle();
    assert_eq!(world.label("firefox"), "Installed");
    let detail = world.app.detail().expect("firefox");
    assert!(matches!(detail.going, Some(Going::Failed { .. })));
    assert_eq!(
        (detail.open, detail.install, detail.remove),
        (DEFAULT, None, None),
        "the rest is Undo and Retry beside the reason"
    );
}

#[test]
fn removing_an_app_on_its_way_ends_that() {
    let mut world = World::new(FakeDoma::with(&["desktop"]));
    world.select("blender");
    world.app.install();
    world.settle();
    let job = world.doma.job_about("blender").expect("on its way");
    world.app.remove();
    world.app.confirm();
    world.settle();
    assert_eq!(world.doma.jobs[&job].state, JobState::Cancelled);
    assert_eq!(
        (world.label("blender"), world.going()),
        (String::new(), None)
    );
}

#[test]
fn an_app_that_somebody_has_cancelled_waits_until_it_is_asked_for() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    let job = world.doma.job_about("blender").expect("on its way");
    world.doma.finish(&job, JobState::Cancelled, None);
    world.settle();
    assert_eq!(world.going(), Some(Going::Waiting));
    // Taking another one back is no reason to go on with it.
    world.install_here("gimp");
    let job = world.doma.job_about("gimp").expect("on its way");
    world.doma.finish(&job, JobState::Failed, None);
    world.settle();
    world.app.undo();
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::Build), 0);
    world.select("blender");
    assert_eq!(world.going(), Some(Going::Waiting));
    world.app.build();
    world.settle();
    assert_eq!(world.label("blender"), "Downloading");
}

#[test]
fn installing_asks_nothing_and_removing_asks_once() {
    let mut world = World::new(FakeDoma::with(&["desktop"]));
    world.select("blender");
    world.app.install();
    assert_eq!(world.app.dialog(), None);
    world.settle();
    assert_eq!(
        world.applied(),
        [[Change::AddApp {
            app: "blender".into(),
            computers: Computers::All
        }]]
    );
    world.select("firefox");
    let detail = world.app.detail().expect("firefox");
    assert!(!detail.facts.iter().any(|(name, _)| *name == "On"));
    assert_eq!(detail.install, None);
    world.app.remove();
    let dialog = world.app.dialog().expect("the question");
    assert_eq!(dialog.heading, "Remove Firefox?");
}

#[test]
fn several_apps_share_a_build_and_activate_together() {
    let mut world = World::new(older());
    world.install_here("blender");
    world.install_here("gimp");
    // The first build was replaced by the second, and says so late.
    world.doma.finish("job-2", JobState::Done, None);
    world.settle();
    let late = world.doma.jobs["job-1"].clone();
    world
        .app
        .told(Told::JobChanged(Box::new(doma_bus::types::Job {
            state: JobState::Cancelled,
            ..late
        })));
    world.settle();
    assert_eq!(
        world.going(),
        Some(Going::Built {
            changes: vec!["Blender installed".into(), "GIMP installed".into()],
            restart: None,
        })
    );
}

#[test]
fn a_failed_build_can_be_tried_again_or_taken_back() {
    let mut world = World::new(older());
    world.install_here("blender");
    world.doma.finish(
        "job-1",
        JobState::Failed,
        Some("Blender couldn't be downloaded. Check the network."),
    );
    world.settle();
    assert_eq!(world.label("blender"), "Build failed");
    let Some(Going::Failed { text, log }) = world.going() else {
        panic!("{:?}", world.going())
    };
    assert_eq!(text, "Blender couldn't be downloaded. Check the network.");
    assert_eq!(log.as_deref(), Some("error: builder failed\n"));

    world.app.build();
    world.app.build();
    assert_eq!(
        world.going(),
        working("Building", None),
        "shows before the service has answered"
    );
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::Build), 2);
    world
        .doma
        .finish("job-2", JobState::Failed, Some("Still no network."));
    world.settle();

    world.app.undo();
    assert_eq!(world.going(), working("Taking the change back", None));
    world.settle();
    assert_eq!(
        world.times(|ask| matches!(ask, Ask::Undo(id) if id.starts_with("change-"))),
        1
    );
    assert_eq!(world.label("blender"), "");
    assert_eq!(world.going(), None);
}

#[test]
fn taking_one_change_back_builds_the_others_again() {
    let mut world = World::new(older());
    world.install_here("gimp");
    world.install_here("blender");
    world
        .doma
        .finish("job-2", JobState::Failed, Some("Blender is broken."));
    for pending in &mut world.doma.status.pending {
        if pending.difference.key.ends_with("gimp") {
            pending.state = PendingState::Waiting;
        }
    }
    world.settle();
    let builds = world.times(|ask| *ask == Ask::Build);
    world.app.undo();
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::Build), builds + 1);
}

#[test]
fn a_committed_change_is_taken_back_by_another_change() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    world.doma.finish("job-1", JobState::Failed, None);
    world.doma.status.uncommitted.clear();
    world.settle();
    world.app.undo();
    world.settle();
    let here = Computers::All;
    assert_eq!(
        world.applied()[1],
        [Change::RemoveApp {
            app: "blender".into(),
            computers: here
        }]
    );
}

#[test]
fn a_change_that_nobody_builds_can_be_built_here() {
    let mut doma = older();
    doma.answer(&Ask::Apply(vec![Change::AddApp {
        app: "gimp".into(),
        computers: Computers::All,
    }]));
    let mut world = World::new(doma);
    world.select("gimp");
    assert_eq!(world.label("gimp"), "Not active yet");
    assert_eq!(world.going(), Some(Going::Waiting));
    world.app.build();
    world.settle();
    assert_eq!(world.label("gimp"), "Building");
}

#[test]
fn a_restart_or_a_sign_in_can_be_left_to_do() {
    let mut world = World::new(FakeDoma::new());
    world.install_here("blender");
    world.doma.status.pending[0].state = PendingState::NeedsRestart;
    world.doma.news.push(Told::Changed);
    world.settle();
    assert_eq!(world.label("blender"), "After a restart");
    assert_eq!(
        world.going(),
        Some(Going::Note("Ready. The next restart finishes it.".into()))
    );
    world.app.activate();
    assert!(world.app.effects().is_empty());
}

// Removing.

#[test]
fn removing_works_the_same_way_in_reverse() {
    let mut doma = FakeDoma::new();
    doma.setup.shortcuts.push(Shortcut {
        keys: "Super+B".into(),
        open: Some("firefox".into()),
        action: None,
        run: None,
    });
    let mut world = World::new(doma);
    world.select("firefox");
    world.app.remove();
    let dialog = world.app.dialog().expect("the question");
    assert_eq!(dialog.title, "Remove Firefox");
    assert_eq!(dialog.heading, "Remove Firefox?");
    assert_eq!(
        dialog.more,
        [
            "Your files stay. The version before this one stays in History.",
            "Super + B goes with it."
        ]
    );
    world.app.confirm();
    world.settle();
    let here = Computers::All;
    assert_eq!(
        world.applied(),
        [[
            Change::RemoveApp {
                app: "firefox".into(),
                computers: here.clone()
            },
            Change::RemoveShortcut {
                keys: "Super+B".into(),
                computers: here
            },
        ]]
    );
    assert_eq!(world.label("firefox"), "Being removed");
    assert_eq!(world.going(), working("Taking Firefox out", None));
    world.doma.arrived("firefox");
    world.settle();
    assert_eq!(world.label("firefox"), "");
    assert_eq!(world.times(|ask| *ask == Ask::Build), 0);
}

// Late answers, refusals, and services that go away.

#[test]
fn a_look_from_before_a_change_doesnt_hide_the_change() {
    let mut world = World::new(FakeDoma::new());
    world.app.told(Told::Changed);
    world.carry_out();
    let old = world
        .mail
        .pop_front()
        .expect("a look at the state from before");
    world.select("blender");
    world.app.install();
    world.app.confirm();
    world.carry_out();
    let applied = world.mail.pop_front().expect("the answer");
    world.app.told(applied);
    world.app.told(old);
    // Without Blender on its way in it, this state is too old to end anything.
    assert_eq!(world.going(), working("Adding it to your profile", None));
    assert_eq!(
        world.app.detail().expect("blender").install,
        Some(Button {
            enabled: false,
            default: true
        })
    );
    world.settle();
    assert_eq!(world.label("blender"), "Downloading");
}

#[test]
fn a_refusal_is_said_where_it_belongs_and_nothing_is_built() {
    let mut world = World::new(FakeDoma::new());
    world.doma.refuse.push_back((
        |ask| matches!(ask, Ask::Apply(_)),
        Trouble::new(
            Kind::Refused,
            "doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \"wallpaper\"?",
        ),
    ));
    world.install_here("blender");
    let detail = world.app.detail().expect("blender");
    assert!(
        detail
            .trouble
            .expect("a sentence")
            .starts_with("doma.toml:7")
    );
    assert_eq!((detail.install, detail.going), (DEFAULT, None));
    assert_eq!(world.times(|ask| *ask == Ask::Build), 0);
    // Trying again clears it.
    world.install_here("blender");
    assert_eq!(world.app.detail().expect("blender").trouble, None);
    assert_eq!(world.label("blender"), "Downloading");
}

#[test]
fn a_refused_activation_leaves_the_button() {
    let mut world = World::new(older());
    world.install_here("blender");
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    world.doma.refuse.push_back((
        |ask| matches!(ask, Ask::Activate(_)),
        Trouble::new(Kind::Refused, "The owner said no."),
    ));
    world.app.activate();
    world.settle();
    assert_eq!(
        world.app.detail().expect("blender").trouble.as_deref(),
        Some("The owner said no.")
    );
    assert!(matches!(world.going(), Some(Going::Built { .. })));
    // The next one starts and fails on the way.
    world.app.activate();
    world.settle();
    world.doma.finish(
        "job-2",
        JobState::Failed,
        Some("Doma went back to the version before."),
    );
    world.settle();
    assert_eq!(
        world.app.detail().expect("blender").trouble.as_deref(),
        Some("Doma went back to the version before.")
    );
}

#[test]
fn a_service_that_vanishes_ends_what_was_going_on_and_comes_back() {
    let mut world = World::new(FakeDoma::new());
    world.select("blender");
    world.app.install();
    world.app.confirm();
    // It stops before it has answered.
    world.doma.gone = true;
    world.app.effects();
    world.app.told(Told::Gone(Trouble::new(
        Kind::Gone,
        "Doma's profile service has stopped.",
    )));
    assert_eq!(
        world.app.service_trouble(),
        Some("Doma's profile service has stopped.")
    );
    let detail = world.app.detail().expect("blender");
    assert_eq!(
        detail.install,
        Some(Button {
            enabled: false,
            default: true
        })
    );
    assert!(detail.trouble.is_some());
    // Apps can still be looked at and found.
    world.app.find("gimp");
    world.settle();
    assert_eq!(world.titles(), ["GIMP"]);
    world.app.try_service_again();
    world.settle();
    assert_eq!(
        world.app.service_trouble(),
        Some("Doma's profile service isn't running.")
    );

    world.doma.gone = false;
    world.app.told(Told::Ready);
    world.settle();
    assert_eq!(world.app.service_trouble(), None);
    assert_eq!(world.app.detail().expect("gimp").install, DEFAULT);
}

#[test]
fn an_answer_from_before_the_service_came_back_changes_nothing() {
    let mut world = World::new(FakeDoma::new());
    let trouble = Trouble::new(Kind::Gone, "Doma's profile service isn't running.");
    world.app.told(Told::Gone(trouble.clone()));
    world.app.told(Told::Ready);
    world.settle();
    world.app.told(Told::Answer {
        ask: Ask::State,
        reply: Err(trouble),
    });
    assert_eq!(world.app.service_trouble(), None);
}

#[test]
fn without_a_profile_apps_can_be_tried_but_not_installed() {
    let mut doma = FakeDoma::new();
    doma.refuse.push_back((
        |ask| *ask == Ask::State,
        Trouble::new(Kind::NotFound, "There is no profile."),
    ));
    let mut world = World::new(doma);
    world.select("firefox");
    let detail = world.app.detail().expect("firefox");
    assert!(
        world
            .app
            .service_trouble()
            .expect("a sentence")
            .starts_with("There is no profile yet.")
    );
    assert_eq!(
        detail.install,
        Some(Button {
            enabled: false,
            default: true
        })
    );
}

// On a visit.

#[test]
fn changing_something_during_a_visit_asks_to_keep_that_version_first() {
    let mut world = World::new(FakeDoma::new());
    world.doma.visit("Firefox and printing");
    world.settle();
    world.select("blender");
    world.app.install();
    let dialog = world.app.dialog().expect("the question");
    assert_eq!(dialog.title, "Keep this version?");
    assert_eq!(
        dialog.heading,
        "You are looking at an earlier version, \u{201c}Firefox and printing\u{201d}."
    );
    world.settle();
    assert!(world.applied().is_empty(), "nothing before the answer");
    world.app.confirm();
    assert_eq!(world.going(), working("Keeping this version", None));
    world.settle();
    let order: Vec<_> = world
        .doma
        .asked
        .iter()
        .filter(|ask| !matches!(ask, Ask::State))
        .collect();
    assert!(
        matches!(order[..], [Ask::KeepVersion, Ask::Apply(_)]),
        "{order:?}"
    );
}

#[test]
fn a_visit_can_stay_a_visit() {
    let mut world = World::new(FakeDoma::new());
    world.doma.visit("Firefox and printing");
    world.settle();
    world.select("firefox");
    world.app.remove();
    world.app.confirm();
    world.app.dismiss();
    world.settle();
    assert_eq!(world.times(|ask| !matches!(ask, Ask::State)), 0);
    assert_eq!(world.app.detail().expect("firefox").going, None);
}

// Being closed and opened again.

#[test]
fn everything_is_where_it_was_after_a_restart() {
    let mut world = World::new(FakeDoma::new());
    world.app.find("bl");
    world.settle();
    world.select("blobby");
    world.app.show_only_installed(false);
    let (saved, dialog) = (world.app.save(), world.app.dialog());

    let doma = world.doma.clone();
    let world = World::restored(doma, Some(saved));
    assert_eq!(world.app.query(), "bl");
    let detail = world.app.detail().expect("blobby");
    assert_eq!(detail.app.name, "blobby");
    assert_eq!(world.app.dialog(), dialog);
}

#[test]
fn saved_state_from_another_version_is_read_as_far_as_possible() {
    for saved in [
        serde_json::json!({ "query": "bl", "later": { "x": 1 }, "dialog": { "ask": "something-new" } }),
        serde_json::json!({ "query": 7 }),
        serde_json::json!("nonsense"),
    ] {
        let world = World::restored(FakeDoma::new(), Some(saved));
        assert_eq!(world.app.dialog(), None);
        assert!(world.app.count() > 0);
    }
}

#[test]
fn at_rest_nothing_is_asked() {
    let mut world = World::new(FakeDoma::new());
    let asked = world.doma.asked.len();
    world.settle();
    assert_eq!(world.doma.asked.len(), asked);
    // One look at the start is enough.
    assert_eq!(asked, 1);
}

const PAINTER: &str = "flathub.org.example.Paint";

/// With an app from Flathub in the catalog, and one from a file on the computer.
fn with_other_sources() -> World {
    let mut doma = FakeDoma::new();
    doma.downloads = vec![doma_downloads::Download {
        id: "download.converter.0123456789abcdef0123456789abcdef".into(),
        kind: doma_downloads::Kind::AppImage,
        title: "Free Converter".into(),
        comment: String::new(),
        version: "2.1".into(),
        sha256: "0123456789abcdef0123456789abcdef".into(),
        file: "free-converter.AppImage".into(),
        size: 80_000_000,
        icon: None,
        added: 0,
        address: None,
        instead_of: None,
    }];
    let mut world = World::new(doma);
    world.shelf.apps.push(doma_software::shelf::App {
        name: PAINTER.into(),
        title: "Painter".into(),
        summary: "Draws".into(),
        ..Default::default()
    });
    world.app.read_shelf_again();
    world.settle();
    world
}

#[test]
fn an_app_from_flathub_says_so_and_comes_and_goes_like_any_other() {
    let mut world = with_other_sources();
    world.app.find("painter");
    world.settle();
    assert_eq!(world.app.row(0).unwrap().label, "Flathub");
    let detail = world.app.detail().unwrap();
    assert!(
        detail.facts.contains(&("From", "Flathub".into())),
        "{:?}",
        detail.facts
    );
    world.app.install();
    world.settle();
    let id = "org.example.Paint".to_owned();
    assert!(
        world
            .doma
            .asked
            .contains(&Ask::InstallFromFlathub(id.clone()))
    );
    assert_eq!(world.app.row(0).unwrap().label, "Installed");
    world.app.open();
    world.settle();
    // The ID of its desktop file.
    assert!(world.doma.asked.contains(&Ask::Open(PAINTER.into())));
    world.app.show_only_installed(true);
    assert!(world.app.row_of(PAINTER).is_some());

    world.app.remove();
    world.app.confirm();
    world.settle();
    let out = Change::Unset {
        key: format!("software.flathub.{id}"),
        computers: Computers::All,
    };
    assert!(
        world.doma.asked.contains(&Ask::Apply(vec![out])),
        "{:?}",
        world.doma.asked
    );
}

#[test]
fn an_app_from_a_file_is_among_the_installed_ones_and_goes_with_all_it_kept() {
    let mut world = with_other_sources();
    world.app.show_only_installed(true);
    world.app.find("free converter");
    world.settle();
    let row = world.app.row(0).unwrap();
    assert_eq!((&*row.title, &*row.label), ("Free Converter", "Installed"));
    let detail = world.app.detail().unwrap();
    assert!(
        detail
            .facts
            .contains(&("From", "free-converter.AppImage".into()))
    );
    world.app.remove();
    let dialog = world.app.dialog().unwrap();
    assert_eq!(
        dialog.more,
        [
            "Your files stay. Its settings go with it, and so does Doma's copy of free-converter.AppImage."
        ]
    );
    world.app.confirm();
    world.settle();
    assert!(world.doma.downloads.is_empty());
    assert_eq!(world.app.count(), 0);
}

#[test]
fn a_debian_app_can_be_installed_updated_and_removed_after_the_source_is_gone() {
    const ID: &str = "download.debian.0123456789abcdef0123456789abcdef";
    let mut world = World::new(FakeDoma::new());
    world.shelf.apps.push(doma_software::shelf::App {
        name: ID.into(),
        title: "Sketch".into(),
        summary: "Paint pictures".into(),
        version: Some("2.0".into()),
        repository: Some("Debian".into()),
        ..Default::default()
    });
    world.app.read_shelf_again();
    world.app.find("Sketch");
    world.settle();
    assert_eq!(world.app.row(0).unwrap().label, "Debian package");
    assert!(
        world
            .app
            .detail()
            .unwrap()
            .facts
            .contains(&("From", "Debian".into()))
    );
    world.app.install();
    world.settle();
    assert!(
        world
            .doma
            .asked
            .contains(&Ask::InstallFromDebian(ID.into()))
    );
    assert_eq!(world.app.row(0).unwrap().label, "Installed");
    assert!(world.app.detail().unwrap().install.is_none());
    world.app.show_only_installed(true);
    world.doma.downloads[0].version = "1.9".into();
    world.app.told(Told::Changed);
    world.settle();
    let update = world.app.detail().unwrap();
    assert!(update.facts.contains(&("Version", "1.9".into())));
    assert!(update.facts.contains(&("Available", "2.0".into())));
    assert!(
        update
            .install
            .is_some_and(|button| button.enabled && !button.default)
    );
    world.app.install();
    world.settle();
    assert_eq!(world.doma.downloads.len(), 1);
    assert!(world.app.detail().unwrap().install.is_none());
    world.shelf.apps.pop();
    world.app.read_shelf_again();
    world.settle();
    assert_eq!(world.app.count(), 1);
    world.app.open();
    world.settle();
    assert!(world.doma.asked.contains(&Ask::Open(ID.into())));
    world.app.remove();
    world.app.confirm();
    world.settle();
    assert!(world.doma.asked.contains(&Ask::RemoveDownload(ID.into())));
    assert!(world.doma.downloads.is_empty());
}

#[test]
fn an_app_from_a_file_in_the_profile_comes_and_goes_with_it() {
    const KEY: &str = "converter.0123456789abcdef0123456789abcdef";
    let mut world = with_other_sources();
    let named = doma_profile::FileApp {
        title: "Free Converter".into(),
        version: Some("2.1".into()),
        address: "https://example.org/a.AppImage".into(),
        sha256: "0".repeat(64),
    };
    let there = std::mem::take(&mut world.doma.downloads);
    world.doma.setup.software.files.insert(KEY.into(), named);
    let waits = |text: &str| doma_bus::types::Pending {
        difference: doma_profile::Difference {
            key: format!("software.files.{KEY}"),
            text: text.into(),
            activation: doma_profile::Activation::Live,
            sensitive: false,
            computers: Vec::new(),
        },
        state: PendingState::Building,
        snapshot: None,
        error: None,
        log: None,
    };
    world.doma.status.pending = vec![waits("Free Converter installed from a file")];
    let mut app = World::new(world.doma);
    app.app.show_only_installed(true);
    app.settle();
    app.app.find("free converter");
    app.settle();
    assert_eq!(app.app.count(), 1);
    let row = app.app.row(0).unwrap();
    assert_eq!(
        (&*row.title, &*row.label),
        ("Free Converter", "Downloading")
    );
    let detail = app.app.detail().unwrap();
    assert!(detail.remove.is_some() && detail.open.is_none());

    // Gone from the profile, and still on the disk.
    let mut doma = app.doma;
    doma.setup.software.files.clear();
    doma.downloads = there;
    doma.status.pending = vec![waits("Free Converter removed")];
    let mut app = World::new(doma);
    app.app.show_only_installed(true);
    app.app.find("free converter");
    app.settle();
    assert_eq!(app.app.row(0).unwrap().label, "Being removed");
    assert!(app.app.detail().unwrap().remove.is_none());
}
