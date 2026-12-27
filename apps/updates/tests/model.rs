//! Doma Update without a window: what it asks for, and what it shows, however late or badly the answers come.

use doma_bus::types::JobState;
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Told, Trouble};
use doma_updates_app::model::{Main, Model, Window, when};
use jiff::ZonedDateTime;
use std::collections::VecDeque;

struct World {
    app: Model,
    doma: FakeDoma,
    mail: VecDeque<Told>,
}

fn now() -> ZonedDateTime {
    "2026-12-24T14:05:00+01:00[Europe/Berlin]"
        .parse()
        .expect("a time")
}

impl World {
    fn new(doma: FakeDoma) -> World {
        let mut world = World {
            app: Model::start(None),
            doma,
            mail: VecDeque::from([Told::Ready]),
        };
        world.settle();
        world
    }

    fn carry_out(&mut self) {
        for ask in self.app.asks() {
            let answer = self.doma.answer(&ask);
            self.mail.push_back(answer);
        }
        self.mail.extend(self.doma.news.drain(..));
    }

    fn settle(&mut self) {
        for _ in 0..200 {
            self.carry_out();
            match self.mail.pop_front() {
                Some(told) => self.app.told(told),
                None => return,
            }
        }
        panic!("Doma Update never comes to rest");
    }

    fn window(&self) -> Window {
        self.app.window(&now())
    }

    fn times(&self, ask: &Ask) -> usize {
        self.doma.asked.iter().filter(|asked| *asked == ask).count()
    }
}

#[test]
fn it_says_what_is_new_and_when_it_looked() {
    let world = World::new(FakeDoma::new());
    let window = world.window();
    assert_eq!(window.title, "2 security fixes and 8 new versions");
    assert_eq!(
        window.under,
        "Checked today 13:30. All your computers get them."
    );
    assert_eq!(window.rows.len(), 10);
    let first = &window.rows[0];
    assert_eq!(
        [&first.title, &first.from, &first.to].map(String::as_str),
        ["Firefox", "149.0", "149.0.2"]
    );
    assert_eq!(
        (first.kind, window.rows[2].kind),
        ("Security fix", "New version")
    );
    assert_eq!(
        (window.main, window.can_main, window.can_check),
        (Main::Update, true, true)
    );
    // Looking at the window looks for nothing and changes nothing.
    assert_eq!(
        world.times(&Ask::LookForUpdates) + world.times(&Ask::Update),
        0
    );
}

#[test]
fn a_window_without_answers_still_says_something() {
    let app = Model::start(None);
    let window = app.window(&now());
    assert_eq!(
        (window.title.as_str(), window.nothing.as_deref()),
        ("Doma Update", Some("Asking what is new"))
    );
    assert!(!window.can_main && !window.can_check);
}

#[test]
fn a_service_that_cant_say_what_is_new_says_so() {
    let mut doma = FakeDoma::new();
    let sentence = "Doma can't look for updates on this computer.";
    // It is asked at the start, and again with the first state.
    for _ in 0..2 {
        doma.refuse.push_back((
            |ask| *ask == Ask::Updates,
            Trouble::new(Kind::Gone, sentence),
        ));
    }
    let mut world = World::new(doma);
    assert_eq!(world.window().nothing.as_deref(), Some(sentence));
    world.app.told(Told::Changed);
    world.settle();
    assert_eq!(world.window().rows.len(), 10);
    world.doma.refuse.push_back((
        |ask| *ask == Ask::Updates,
        Trouble::new(Kind::Gone, sentence),
    ));
    world.app.told(Told::Changed);
    world.settle();
    assert_eq!(
        world.window().rows.len(),
        10,
        "what was found before is still true"
    );
}

#[test]
fn one_of_each_is_said_in_the_singular() {
    let mut doma = FakeDoma::with(&["desktop"]);
    doma.updates.list.truncate(3);
    doma.updates.list.remove(0);
    let window = World::new(doma.clone()).window();
    assert_eq!(window.title, "1 security fix and 1 new version");
    assert_eq!(
        window.under, "Checked today 13:30.",
        "there is only this computer"
    );
    doma.updates.list.remove(0);
    assert_eq!(World::new(doma.clone()).window().title, "1 new version");
    doma.updates.list.clear();
    let window = World::new(doma.clone()).window();
    assert_eq!(
        (window.title.as_str(), window.can_main),
        ("Everything is up to date", false)
    );
    assert_eq!(window.nothing.as_deref(), Some("Nothing new"));
    doma.updates.checked = None;
    let window = World::new(doma).window();
    assert_eq!(
        (window.title.as_str(), window.nothing.as_deref()),
        ("Not checked yet", Some("New versions are listed here."))
    );
}

/// The owner may be on the internet through a phone (docs/DECISIONS.md).
#[test]
fn it_says_how_much_there_is_to_download() {
    let mut doma = FakeDoma::new();
    doma.updates.download = Some(130_400_000);
    let mut world = World::new(doma);
    let window = world.window();
    assert_eq!(
        window.under,
        "Checked today 13:30. The download is about 130 MB."
    );
    assert_eq!((window.progress, window.stop), (None, None));
    // Checking starts nothing else.
    world.app.check();
    world.settle();
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    let window = world.window();
    assert_eq!((window.progress, window.can_main), (None, true));
    assert_eq!(world.times(&Ask::Update), 0);
}

#[test]
fn a_doma_without_finished_programs_is_only_compiled_after_a_second_click() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.settle();
    world.doma.updates.compiles = true;
    world
        .doma
        .finish("job-1", JobState::Failed, Some("They aren't there."));
    world.doma.news.pop();
    let mut job = world.doma.jobs["job-1"].clone();
    job.code = Some("unfinished".into());
    world.app.told(Told::JobChanged(Box::new(job)));
    world.settle();
    // Whatever is selected, this is said first.
    world.app.select(0);
    let window = world.window();
    assert_eq!(
        window.note.as_deref(),
        Some(
            "There are newer changes, but their finished programs aren't there yet. Update compiles Doma on this \
             computer, which takes long."
        )
    );
    assert_eq!(window.trouble, None, "it is said once");
    assert_eq!((window.main, window.can_main), (Main::Update, true));
    world.app.main();
    world.settle();
    assert_eq!(world.times(&Ask::Update), 2);
    assert_eq!(
        world.window().rows.len(),
        10,
        "all of them are on their way"
    );
}

#[test]
fn an_update_shows_how_far_it_is_and_can_be_stopped() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    // Nobody can stop what hasn't begun.
    assert_eq!(world.window().stop, None);
    world.settle();
    world
        .doma
        .progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    world.settle();
    let window = world.window();
    assert_eq!(
        (window.title.as_str(), window.under.as_str()),
        ("Getting the new versions", "Downloading, 52 MB of 130 MB")
    );
    assert_eq!((window.progress, window.stop), (Some(Some(40)), Some(true)));
    assert!(!window.can_main && !window.can_check);

    world.app.stop();
    let window = world.window();
    assert_eq!(
        (window.under.as_str(), window.stop),
        ("Stopping", Some(false))
    );
    world.app.stop();
    world.settle();
    assert_eq!(world.times(&Ask::Cancel("job-1".into())), 1);
    // As before the click.
    let window = world.window();
    assert_eq!(window.title, "2 security fixes and 8 new versions");
    assert_eq!((window.progress, window.stop), (None, None));
    assert_eq!((window.trouble, window.note), (None, None));
    assert_eq!(window.rows.len(), 10);
    assert_eq!((window.main, window.can_main), (Main::Update, true));
    assert_eq!(world.times(&Ask::Build), 0);
    // And nothing begins again by itself.
    assert_eq!(world.times(&Ask::Update), 1);
    world.app.main();
    world.settle();
    assert_eq!(world.times(&Ask::Update), 2);
}

#[test]
fn an_update_that_another_window_began_shows_here_too() {
    let mut world = World::new(FakeDoma::new());
    world.doma.job("update");
    world
        .doma
        .progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    world.settle();
    let window = world.window();
    assert_eq!((window.progress, window.stop), (Some(Some(40)), Some(true)));
    assert!(!window.can_main && !window.can_check);
    world.doma.finish("job-1", JobState::Cancelled, None);
    world.settle();
    let window = world.window();
    assert_eq!((window.progress, window.stop), (None, None));
    assert!(window.can_main);
    // The other one goes on with it.
    world.doma.job("update");
    world.doma.finish("job-2", JobState::Done, None);
    world.settle();
    assert_eq!(world.times(&Ask::Build), 0);
}

#[test]
fn versions_that_dont_work_together_say_why() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.settle();
    let why = "The new Krita doesn't start:\n  it ended at once, with a crash";
    world.doma.updates.trouble = Some(why.into());
    let mut job = world.doma.jobs["job-1"].clone();
    job.state = JobState::Failed;
    job.error = Some(format!("The new versions don't work together yet. {why}"));
    job.code = Some("not-together".into());
    world.app.told(Told::JobChanged(Box::new(job)));
    world.settle();
    let note = "These didn't work together on this computer. The new Krita doesn't start: it ended at once, with a \
                crash. Nothing has changed, and Update tries it again.";
    let window = world.window();
    assert_eq!((window.note.as_deref(), window.trouble), (Some(note), None));
    assert_eq!((window.main, window.can_main), (Main::Update, true));

    // Whoever opens another window sees that as well, and once other versions are found, it says nothing about those.
    let mut again = World::new(world.doma);
    assert_eq!(again.window().note.as_deref(), Some(note));
    again.doma.updates.trouble = None;
    again.mail.push_back(Told::Ready);
    again.settle();
    assert_eq!(again.window().note, None);
}

#[test]
fn a_version_for_another_computer_only_says_so() {
    let mut doma = FakeDoma::new();
    for update in &mut doma.updates.list[..3] {
        update.elsewhere = true;
    }
    let window = World::new(doma).window();
    assert_eq!(
        (window.rows[2].kind, window.can_main),
        ("On the others", true)
    );
    assert_eq!(window.rows[0].kind, "Security fix");
    assert_eq!(window.note, None);
}

#[test]
fn checking_looks_once_and_shows_the_result() {
    let mut doma = FakeDoma::new();
    let found = std::mem::take(&mut doma.updates);
    let mut world = World::new(doma);
    world.app.check();
    world.app.check();
    assert_eq!(world.window().under, "Checking");
    assert!(!world.window().can_check);
    world.settle();
    assert_eq!(world.times(&Ask::LookForUpdates), 1);
    world.doma.updates = found;
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    let window = world.window();
    assert_eq!(
        window.under,
        "Checked just now. All your computers get them."
    );
    assert_eq!(window.rows.len(), 10);
}

#[test]
fn without_a_network_the_last_result_stays() {
    let mut world = World::new(FakeDoma::new());
    world.app.check();
    world.settle();
    world.doma.finish(
        "job-1",
        JobState::Failed,
        Some("There is no network. Connect and check again."),
    );
    world.settle();
    let window = world.window();
    assert_eq!(
        window.trouble.as_deref(),
        Some("There is no network. Connect and check again.")
    );
    assert_eq!((window.rows.len(), window.can_check), (10, true));
    assert_eq!(
        window.under,
        "Checked today 13:30. All your computers get them."
    );
    world.app.check();
    assert_eq!(world.window().trouble, None);
}

#[test]
fn an_update_is_built_and_waits_for_the_owner() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.app.main();
    assert_eq!(world.window().title, "Getting the new versions");
    assert_eq!(world.window().progress, Some(None));
    world.settle();
    assert_eq!(world.times(&Ask::Update), 1);
    assert_eq!(
        world.times(&Ask::Build),
        0,
        "the new versions aren't in the profile yet"
    );
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    assert_eq!(world.times(&Ask::Build), 1);
    world.doma.progress("job-2", 55, "Building");
    world.settle();
    let window = world.window();
    assert_eq!(
        (window.title.as_str(), window.progress),
        ("Building and testing", Some(Some(55)))
    );
    assert_eq!(window.rows.len(), 10, "still says what is coming");
    assert!(!window.can_main);

    world.doma.finish("job-2", JobState::Done, None);
    world.settle();
    let window = world.window();
    assert_eq!(
        (window.title.as_str(), window.main, window.can_main),
        ("Ready to activate", Main::Activate, true)
    );
    assert_eq!(window.note, None);
    assert_eq!(world.times(&Ask::Activate("sha256-job-2".into())), 0);

    world.app.main();
    assert_eq!(world.window().title, "Activating");
    world.settle();
    world.doma.finish("job-3", JobState::Done, None);
    world.settle();
    let window = world.window();
    assert_eq!(
        (window.title.as_str(), window.rows.len()),
        ("Everything is up to date", 0)
    );
}

#[test]
fn a_late_answer_doesnt_build_twice() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.carry_out();
    let late = world.mail.pop_front().expect("the answer");
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    world.app.told(late);
    world.settle();
    assert_eq!(world.times(&Ask::Build), 1);
}

#[test]
fn a_failed_update_can_be_tried_again_or_taken_back() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.settle();
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    world.doma.finish(
        "job-2",
        JobState::Failed,
        Some("Graphics 26.3.2 doesn't start on this computer."),
    );
    world.settle();
    let window = world.window();
    assert_eq!(
        (window.title.as_str(), window.main, window.can_undo),
        ("The update didn't work", Main::Retry, true)
    );
    assert_eq!(
        window.trouble.as_deref(),
        Some("Graphics 26.3.2 doesn't start on this computer.")
    );
    world.app.main();
    assert_eq!(world.window().title, "Building and testing");
    world.settle();
    world.doma.finish("job-3", JobState::Failed, None);
    world.settle();
    world.app.undo();
    world.settle();
    assert_eq!(
        world.times(&Ask::Open("history".into())),
        1,
        "it is committed"
    );
    assert_eq!(world.window().main, Main::Retry);
    let uncommitted = doma_bus::types::Uncommitted {
        id: "update".into(),
        difference: world.doma.status.pending[0].difference.clone(),
        files: vec!["flake.lock".into()],
        when: None,
    };
    world.doma.status.uncommitted.push(uncommitted);
    world.doma.news.push(Told::Changed);
    world.settle();
    world.app.undo();
    world.settle();
    assert_eq!(world.times(&Ask::Undo("update".into())), 1);
    assert_eq!(world.window().main, Main::Update);
}

#[test]
fn an_update_that_cant_be_taken_changes_nothing() {
    let mut world = World::new(FakeDoma::new());
    world.doma.refuse.push_back((
        |ask| *ask == Ask::Update,
        Trouble::new(Kind::Refused, "The profile has a mistake."),
    ));
    world.app.main();
    world.settle();
    let window = world.window();
    assert_eq!(
        window.trouble.as_deref(),
        Some("The profile has a mistake.")
    );
    assert_eq!((window.main, window.can_main), (Main::Update, true));
    world.app.main();
    world.settle();
    world
        .doma
        .finish("job-1", JobState::Failed, Some("There is no network."));
    world.settle();
    assert_eq!(
        world.window().trouble.as_deref(),
        Some("There is no network.")
    );
    assert_eq!(world.times(&Ask::Build), 0);
}

#[test]
fn what_else_takes_effect_is_named() {
    let mut world = World::new(FakeDoma::new());
    let blender = doma_profile::Change::AddApp {
        app: "blender".into(),
        computers: doma_profile::Computers::All,
    };
    world.doma.answer(&Ask::Apply(vec![blender]));
    world.settle();
    world.app.main();
    world.settle();
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    world.doma.finish("job-2", JobState::Done, None);
    world.settle();
    assert_eq!(
        world.window().note.as_deref(),
        Some("Takes effect with it: Blender installed.")
    );
}

#[test]
fn a_selected_update_says_what_changes() {
    let mut world = World::new(FakeDoma::new());
    world.app.select(0);
    assert_eq!(world.app.selected(), Some(0));
    let note = world.window().note.expect("a sentence");
    assert_eq!(
        note,
        "Closes a hole that let a web page read memory it shouldn't."
    );
    // Nobody has said what this one changes.
    world.app.select(2);
    assert_eq!(
        world.window().note.as_deref(),
        Some("Doma 1.0.1 comes in place of 1.0.")
    );
}

#[test]
fn the_way_back_leads_to_history() {
    let mut world = World::new(FakeDoma::new());
    world.app.open_history();
    world.settle();
    assert_eq!(world.times(&Ask::Open("history".into())), 1);
}

#[test]
fn an_update_during_a_visit_keeps_that_version_first() {
    let mut world = World::new(FakeDoma::new());
    world.doma.visit("Firefox and printing");
    world.settle();
    world.app.main();
    assert_eq!(world.app.question(), Some("Firefox and printing"));
    world.settle();
    assert_eq!(world.times(&Ask::Update), 0);
    world.app.dismiss();
    assert_eq!(world.app.question(), None);
    world.app.main();
    world.app.keep_version();
    world.settle();
    assert_eq!(
        (world.times(&Ask::KeepVersion), world.times(&Ask::Update)),
        (1, 1)
    );
}

#[test]
fn a_service_that_vanishes_comes_back() {
    let mut world = World::new(FakeDoma::new());
    world.app.check();
    world.settle();
    world.app.told(Told::Gone(Trouble::new(
        Kind::Gone,
        "Doma's profile service has stopped.",
    )));
    let window = world.window();
    assert_eq!(
        world.app.service_trouble(),
        Some("Doma's profile service has stopped.")
    );
    assert!(!window.can_main && !window.can_check);
    assert_eq!(window.rows.len(), 10, "what was found is still true");
    world.app.told(Told::Ready);
    world.settle();
    assert_eq!(world.app.service_trouble(), None);
    assert!(world.window().can_main && world.window().can_check);
}

#[test]
fn what_is_coming_is_still_known_after_a_restart() {
    let mut world = World::new(FakeDoma::new());
    world.app.main();
    world.settle();
    world.doma.finish("job-1", JobState::Done, None);
    world.settle();
    world.app = Model::start(Some(world.app.save()));
    world.mail.push_back(Told::Ready);
    world.settle();
    assert_eq!(
        (world.window().title.as_str(), world.window().rows.len()),
        ("Building and testing", 10)
    );
    for saved in [serde_json::json!({ "taken": 7 }), serde_json::json!([])] {
        assert_eq!(
            Model::start(Some(saved)).window(&now()).title,
            "Doma Update"
        );
    }
}

#[test]
fn times_are_said_as_people_say_them() {
    for (time, words) in [
        ("2026-12-24T13:30:00+01:00", "today 13:30"),
        ("2026-12-24T12:30:00Z", "today 13:30"),
        ("2026-12-23T23:59:00+01:00", "yesterday 23:59"),
        ("2026-12-21T08:05:00+01:00", "on Monday 08:05"),
        ("2026-12-12T08:05:00+01:00", "on 12 December"),
        ("2025-12-31T08:05:00+01:00", "on 31 December 2025"),
        ("2026-12-25T00:05:00+01:00", "today 00:05"),
    ] {
        assert_eq!(when(time, &now()).as_deref(), Some(words), "{time}");
    }
    assert_eq!(when("nonsense", &now()), None);
}

#[test]
fn at_rest_nothing_is_asked() {
    let mut world = World::new(FakeDoma::new());
    let asked = world.doma.asked.len();
    world.settle();
    assert_eq!((world.doma.asked.len(), world.app.asks().len()), (asked, 0));
}
