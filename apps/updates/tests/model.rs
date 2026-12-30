//! Doma Update without a window: what it asks for, and what it shows, however late or badly the answers come.

use doma_bus::types::{JobState, News, Updates};
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Told, Trouble};
use doma_updates_app::model::{Button, Link, Model, Phase, Sign, Window, when};
use jiff::ZonedDateTime;
use std::collections::VecDeque;

struct World {
    app: Model,
    doma: FakeDoma,
    mail: VecDeque<Told>,
}

fn now() -> ZonedDateTime {
    "2026-12-24T14:05:00Z[UTC]".parse().expect("a time")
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

    /// One whose service found this.
    fn found(change: impl FnOnce(&mut Updates)) -> World {
        let mut doma = FakeDoma::new();
        change(&mut doma.updates);
        World::new(doma)
    }

    fn settle(&mut self) {
        for _ in 0..200 {
            for ask in self.app.asks() {
                let answer = self.doma.answer(&ask);
                self.mail.push_back(answer);
            }
            self.mail.extend(self.doma.news.drain(..));
            match self.mail.pop_front() {
                Some(told) => {
                    self.app.told(told);
                    self.app.look_once(&now());
                }
                None => return,
            }
        }
        panic!("Doma Update never comes to rest");
    }

    fn window(&self) -> Window {
        self.app.window(&now())
    }

    fn press(&mut self, button: Button) {
        self.app.press(button);
        self.settle();
    }

    fn finish(&mut self, job: &str, state: JobState, error: Option<&str>) {
        self.doma.finish(job, state, error);
        self.settle();
    }

    /// A job ends like this, with a code.
    fn fail(&mut self, job: &str, code: &str, error: &str) {
        self.doma.jobs.get_mut(job).expect("the job").code = Some(code.into());
        self.finish(job, JobState::Failed, Some(error));
    }

    fn progress(&mut self, job: &str, percent: u8, text: &str) {
        self.doma.progress(job, percent, text);
        self.settle();
    }

    /// What the window says: its state, the large words and the sentences.
    fn says(&self) -> (Phase, String, Vec<String>) {
        let window = self.window();
        (window.phase, window.title, window.under)
    }

    fn times(&self, is_it: impl Fn(&Ask) -> bool) -> usize {
        self.doma.asked.iter().filter(|asked| is_it(asked)).count()
    }
}

fn installs(ask: &Ask) -> bool {
    matches!(ask, Ask::Install(_))
}

fn said(sentences: &[&str]) -> Vec<String> {
    sentences.iter().map(|text| text.to_string()).collect()
}

/// Adds an app to the profile.
fn add(doma: &mut FakeDoma, app: &str) {
    doma.answer(&Ask::Apply(vec![doma_profile::Change::AddApp {
        app: app.into(),
        computers: doma_profile::Computers::All,
    }]));
}

/// Adds one that needs a part of the system, and waits to take effect.
fn steam(doma: &mut FakeDoma) {
    add(doma, "steam");
}

#[test]
fn it_says_everything_before_the_click() {
    let world = World::new(FakeDoma::new());
    let window = world.window();
    assert_eq!((window.phase, window.sign), (Phase::Ready, Sign::Doma));
    assert_eq!(window.title, "10 updates are ready");
    assert_eq!(
        window.under,
        [
            "About 130 MB to download.",
            "2 of them are security fixes.",
            "A restart may be needed at the end.",
        ]
    );
    let news = window.news.expect("what is new");
    assert_eq!(news.title, "New in Doma 1.0.1");
    assert_eq!(
        (news.lines.len(), news.more, news.has_page),
        (3, None, true)
    );
    assert_eq!(window.buttons, [Button::Install]);
    assert_eq!(window.looked, "Looked today at 14:00");
    assert_eq!(window.origin, "Official releases");
    let first = &window.rows[0];
    assert_eq!(
        (&*first.title, &*first.versions, &*first.about),
        (
            "Firefox",
            "149.0 → 149.0.2",
            "Security fix. Closes a hole that let a web page read memory it shouldn't."
        )
    );
    assert_eq!(window.rows[2].about, "New version.");
    // The last look was a moment ago, and nothing else happens by itself.
    assert_eq!(
        world.times(|ask| *ask == Ask::LookForUpdates || installs(ask)),
        0
    );
}

#[test]
fn sizes_and_restarts_are_never_promised() {
    let says = |change: fn(&mut Updates)| World::found(change).window().under;
    let one = |updates: &mut Updates| updates.list.truncate(1);
    assert_eq!(
        says(|updates| {
            updates.kept = Some(33_000_000);
            updates.download = Some(12_000_000);
            updates.restart = Some("It needs a restart, because the kernel is new.".into());
        }),
        [
            "About 12 MB to download. The other 33 MB are here already.",
            "2 of them are security fixes.",
            "A restart is needed at the end, because the kernel is new.",
        ]
    );
    assert_eq!(
        World::found(|updates| {
            one(updates);
            updates.download = None;
            updates.at_least = Some(68_000_000);
        })
        .window()
        .under[..2],
        [
            "More than 68 MB to download. The exact size shows once it begins.",
            "It is a security fix.",
        ]
    );
    // An earlier service doesn't know even that.
    assert_eq!(
        says(|updates| {
            updates.list = updates.list.split_off(2);
            updates.download = None;
        })[0],
        "How much there is to download shows once it begins."
    );
    let tried = |updates: &mut Updates| updates.list.iter_mut().for_each(|one| one.tested = true);
    let world = World::found(tried);
    assert!(world.window().under[0].starts_with("Everything is downloaded already."));
}

#[test]
fn a_window_without_answers_still_says_something() {
    let app = Model::start(None);
    let window = app.window(&now());
    assert_eq!(
        (window.phase, &*window.title),
        (Phase::Starting, "Doma Update")
    );
    assert_eq!(window.buttons, [Button::Close]);
    assert!(!window.can_look && window.news.is_none() && window.rows.is_empty());

    // From an earlier Doma, which can't be asked.
    let mut doma = FakeDoma::new();
    let old = "The running Doma can't do this yet. Sign out and in again to finish its update.";
    let refusal = Trouble::new(Kind::Unsupported, old);
    doma.refuse
        .push_back((|ask| *ask == Ask::Updates, refusal.clone()));
    doma.refuse.push_back((|ask| *ask == Ask::Updates, refusal));
    let world = World::new(doma);
    let failed = "Doma can't say what is new".to_owned();
    assert_eq!(world.says(), (Phase::LookFailed, failed, said(&[old])));
}

#[test]
fn it_looks_by_itself_if_nobody_has_done_so_lately() {
    let mut world = World::found(|updates| {
        updates.checked = Some("2026-12-24T13:54:00Z".into());
        updates.list.clear();
    });
    assert_eq!(world.times(|ask| *ask == Ask::LookForUpdates), 1);
    let window = world.window();
    assert_eq!(
        (window.phase, window.progress),
        (Phase::Looking, Some(None))
    );
    assert_eq!(window.looked, "Looking now");
    world.progress("job-1", 50, "Looking for new versions");
    assert_eq!(
        world.says(),
        (
            Phase::Looking,
            "Looking for updates".into(),
            said(&[
                "Looking for new versions.",
                "This only asks, and downloads nothing."
            ])
        )
    );
    assert_eq!(world.window().progress, Some(Some(50)));
    world.finish("job-1", JobState::Done, None);
    let window = world.window();
    assert_eq!((window.phase, window.sign), (Phase::Nothing, Sign::Good));
    assert_eq!(
        window.under,
        ["You have Doma 1.0 and the newest version of every app."]
    );
    assert!(window.news.is_some(), "what the present version brought");
    // Once is enough for a window.
    world.doma.updates.checked = Some("2026-12-23T13:54:00Z".into());
    world.doma.news.push(Told::Changed);
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::LookForUpdates), 1);
    world.app.look();
    world.settle();
    assert_eq!(world.times(|ask| *ask == Ask::LookForUpdates), 2);
}

#[test]
fn one_click_does_everything() {
    let mut world = World::new(FakeDoma::new());
    world.press(Button::Install);
    assert_eq!(world.times(installs), 1);
    world.progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    assert_eq!(
        world.says(),
        (
            Phase::Downloading,
            "Downloading the updates".into(),
            said(&[
                "52 MB of 130 MB",
                "Go on working, or close this window. Stop is safe at any time."
            ])
        )
    );
    let window = world.window();
    assert_eq!((window.progress, window.can_stop), (Some(Some(40)), true));
    assert!(window.news.is_some(), "can be read meanwhile");
    world.progress("job-1", 10, "Starting Firefox");
    assert_eq!(world.window().phase, Phase::Installing);
    world.finish("job-1", JobState::Done, None);
    let window = world.window();
    assert_eq!((window.phase, window.can_stop), (Phase::Installing, false));
    assert_eq!(
        window.under,
        ["Switching to the new versions. Your windows stay open."]
    );
    world.finish("job-2", JobState::Done, None);
    assert_eq!(
        world.says(),
        (
            Phase::Done,
            "The updates are installed".into(),
            said(&["Nothing was closed. Apps are new when you open them again."])
        )
    );
    let window = world.window();
    assert_eq!((window.rows.len(), window.sign), (10, Sign::Good));
    assert!(window.news.is_some());
    // The service has done all of it.
    let steps = |ask: &Ask| matches!(ask, Ask::Update | Ask::Build | Ask::Activate(_));
    assert_eq!((world.times(steps), world.times(installs)), (0, 1));
}

fn clocks() -> doma_bus::types::Update {
    doma_bus::types::Update {
        name: "flathub.org.gnome.clocks".into(),
        title: "Clocks".into(),
        from: "50.0".into(),
        to: "51.0".into(),
        text: Some("New version from Flathub.".into()),
        ..Default::default()
    }
}

#[test]
fn apps_from_flathub_are_new_without_the_system() {
    let mut doma = FakeDoma::new();
    // This one waits for something else.
    steam(&mut doma);
    doma.updates.list = vec![clocks()];
    doma.updates.download = None;
    let mut world = World::new(doma);
    assert_eq!(
        world.says(),
        (
            Phase::Ready,
            "1 update is ready".into(),
            said(&["How much there is to download shows once it begins."])
        )
    );
    let row = &world.window().rows[0];
    assert_eq!(
        (&*row.title, &*row.versions, &*row.about),
        ("Clocks", "50.0 → 51.0", "New version from Flathub.")
    );
    world.press(Button::Install);
    world.progress("job-1", 40, "Downloading, Clocks from Flathub");
    let window = world.window();
    assert_eq!(
        (window.phase, &*window.under[0], window.can_stop),
        (Phase::Downloading, "Clocks from Flathub", true)
    );
    world.finish("job-1", JobState::Done, None);
    assert_eq!(
        world.says(),
        (
            Phase::Done,
            "The updates are installed".into(),
            said(&["Nothing was closed. Apps are new when you open them again."])
        )
    );
    assert_eq!(world.window().rows.len(), 1);
}

#[test]
fn apps_from_flathub_come_even_if_the_system_doesnt() {
    let mut world = World::found(|updates| updates.list.push(clocks()));
    world.press(Button::Install);
    // The service has taken them into the profile by then.
    world.doma.updates.list.pop();
    world.fail(
        "job-1",
        "not-together",
        "The new versions don't work together yet. Mesa is broken.",
    );
    let (phase, _, under) = world.says();
    assert_eq!(phase, Phase::Failed);
    assert_eq!(
        under,
        [
            "Mesa is broken.",
            "The apps from Flathub are new. Nothing else has changed."
        ]
    );
    world.press(Button::TryAgain);
    world.fail(
        "job-2",
        "not-together",
        "The new versions don't work together yet. Mesa is broken.",
    );
    assert_eq!(world.says().2[1], "Nothing has changed.");
}

#[test]
fn what_flathub_didnt_say_is_said() {
    let note = "Flathub didn't answer, so there may be newer versions of its apps.";
    let mut world = World::found(|updates| updates.notes = vec![note.into()]);
    assert_eq!(world.window().under.last().unwrap(), note);
    world.press(Button::Install);
    world.finish("job-1", JobState::Done, None);
    world.finish("job-2", JobState::Done, None);
    let (phase, _, under) = world.says();
    assert_eq!((phase, &*under[1]), (Phase::Done, note));

    let world = World::found(|updates| {
        updates.list.clear();
        updates.notes = vec![note.into()];
    });
    let (phase, _, under) = world.says();
    assert_eq!(phase, Phase::Nothing);
    assert_eq!(under, ["Nothing newer was found.", note]);

    let world = World::found(|updates| {
        updates.list.iter_mut().for_each(|one| one.tested = true);
        updates.list.push(clocks());
    });
    assert_eq!(
        world.window().under[0],
        "Only the apps from Flathub are left to download."
    );
}

#[test]
fn a_restart_is_one_more_click_and_loses_nothing_unseen() {
    let mut doma = FakeDoma::new();
    doma.needs_restart = true;
    doma.at_risk = vec!["~/Scratch".into()];
    let mut world = World::new(doma);
    world.press(Button::Install);
    world.finish("job-1", JobState::Done, None);
    world.finish("job-2", JobState::Done, None);
    let window = world.window();
    assert_eq!((window.phase, window.sign), (Phase::Restart, Sign::Restart));
    assert_eq!(window.buttons, [Button::Restart, Button::Later]);
    assert_eq!(
        window.under,
        ["Everything is ready, and takes effect with the next restart."]
    );
    world.press(Button::Restart);
    let leaves = |ask: &Ask| matches!(ask, Ask::Leave(_));
    assert_eq!(world.times(leaves), 0);
    let alert = world.app.alert().expect("a question");
    assert_eq!(alert.text, "Scratch is temporary and will be erased.");
    world.app.answer("alert.cancel");
    assert_eq!(
        (world.app.alert(), world.window().phase),
        (None, Phase::Restart)
    );

    // A program that is in the middle of something.
    world.doma.at_risk.clear();
    world.doma.refuse.push_back((
        |ask| matches!(ask, Ask::Leave(_)),
        Trouble::new(
            Kind::Refused,
            "Brasero asks to wait: A disc is being written.",
        ),
    ));
    world.press(Button::Restart);
    world.app.answer("alert.restart-anyway");
    world.settle();
    let asked = [
        Ask::Leave("restart".into()),
        Ask::Leave("restart-anyway".into()),
    ];
    assert_eq!(asked.map(|ask| world.times(|asked| *asked == ask)), [1, 1]);
}

#[test]
fn an_update_can_be_stopped() {
    let mut world = World::new(FakeDoma::new());
    world.press(Button::Install);
    world.progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    world.app.press(Button::Stop);
    let window = world.window();
    assert_eq!(
        (window.can_stop, window.under),
        (false, said(&["Stopping."]))
    );
    world.doma.updates.kept = Some(52_000_000);
    world.doma.updates.download = Some(78_000_000);
    world.settle();
    let window = world.window();
    assert_eq!(window.phase, Phase::Ready);
    assert!(
        window.under[0].starts_with("About 78 MB to download. The other 52 MB are here already."),
        "{window:?}"
    );
    assert_eq!(world.times(|ask| *ask == Ask::Cancel("job-1".into())), 1);
    world.press(Button::Install);
    assert_eq!(world.times(installs), 2);
}

#[test]
fn changes_of_the_owner_never_slip_in_unseen() {
    // One from before the click is said, and goes along.
    let mut doma = FakeDoma::new();
    steam(&mut doma);
    let mut world = World::new(doma);
    let also = "Your other changes take effect with it: Steam installed.";
    assert_eq!(world.window().under[3], also);
    world.press(Button::Install);
    let known = Ask::Install(vec!["software.apps.steam".into()]);
    assert_eq!(world.times(|ask| *ask == known), 1);
    world.finish("job-1", JobState::Done, None);
    world.finish("job-2", JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Done);

    // One that was made meanwhile waits for another click.
    let mut world = World::new(FakeDoma::new());
    world.press(Button::Install);
    steam(&mut world.doma);
    world.settle();
    world.finish("job-1", JobState::Done, None);
    let window = world.window();
    assert_eq!(
        (window.phase, &*window.title),
        (Phase::Halfway, "One step is left")
    );
    assert_eq!(
        window.under,
        [
            "The new versions are in your profile, and wait to take effect.",
            also
        ]
    );
    assert_eq!(window.buttons, [Button::Finish]);
    let activates = |ask: &Ask| matches!(ask, Ask::Activate(_));
    assert_eq!(world.times(activates), 0);
    world.press(Button::Finish);
    assert_eq!(world.times(activates), 1);
    world.finish("job-2", JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Done);
}

#[test]
fn an_app_on_its_way_is_in_nobodys_way() {
    // One from before the click, and one from meanwhile.
    let mut doma = FakeDoma::new();
    add(&mut doma, "blender");
    let mut world = World::new(doma);
    let under = world.window().under;
    assert!(
        !under.iter().any(|text| text.contains("Blender")),
        "{under:?}"
    );
    world.press(Button::Install);
    assert_eq!(world.times(|ask| *ask == Ask::Install(Vec::new())), 1);
    add(&mut world.doma, "gimp");
    world.settle();
    let job = |doma: &FakeDoma, kind: &str| {
        let mut jobs = doma.jobs.values();
        let job = jobs.find(|job| job.kind == kind && job.state == JobState::Running);
        job.expect("it runs").id.clone()
    };
    let update = job(&world.doma, "update");
    world.finish(&update, JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Installing);
    let activation = job(&world.doma, "activate");
    world.finish(&activation, JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Done);
    assert!(world.doma.job_about("blender").is_some(), "it still comes");

    // Somebody asks for it once more, and another computer brings an update that nobody has built.
    let mut world = World::new(FakeDoma::new());
    add(&mut world.doma, "blender");
    let job = world.doma.job_about("blender").expect("on its way");
    world.doma.finish(&job, JobState::Failed, None);
    world.doma.answer(&Ask::Build);
    let mut jobs = world.doma.jobs.values();
    let build = jobs
        .find(|job| job.kind == "build")
        .map(|job| job.id.clone());
    let build = build.expect("it waits for Blender");
    world.doma.progress(&build, 40, "Downloading blender-5.1");
    let mut lock = world.doma.status.pending[0].clone();
    lock.difference.key = "lock".into();
    lock.difference.activation = doma_profile::Activation::Rebuild;
    lock.state = doma_bus::types::PendingState::Waiting;
    world.doma.status.pending.push(lock);
    world.settle();
    assert_eq!(world.window().phase, Phase::Halfway);
    let builds = world.times(|ask| *ask == Ask::Build);
    world.press(Button::Finish);
    assert_eq!(world.times(|ask| *ask == Ask::Build), builds + 1);

    // One that can't be had doesn't make the update look as if it had failed.
    let mut world = World::new(FakeDoma::new());
    add(&mut world.doma, "blender");
    let job = world.doma.job_about("blender").expect("on its way");
    world
        .doma
        .finish(&job, JobState::Failed, Some("There is no such app."));
    world.settle();
    assert_eq!(world.window().phase, Phase::Ready);
}

#[test]
fn an_earlier_service_is_led_through_all_steps() {
    let mut doma = FakeDoma::new();
    let old = Trouble::new(Kind::Unsupported, "The running Doma can't do this yet.");
    doma.refuse.push_back((installs, old));
    let mut world = World::new(doma);
    world.press(Button::Install);
    assert_eq!(world.times(|ask| *ask == Ask::Update), 1);
    world.finish("job-1", JobState::Done, None);
    assert_eq!(world.times(|ask| *ask == Ask::Build), 1);
    assert_eq!(world.window().phase, Phase::Installing);
    world.finish("job-2", JobState::Done, None);
    assert_eq!(world.times(|ask| matches!(ask, Ask::Activate(_))), 1);
    world.finish("job-3", JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Done);
}

#[test]
fn a_window_that_is_replaced_shows_the_end() {
    let doma = || {
        let mut world = World::new(FakeDoma::new());
        world.press(Button::Install);
        world.finish("job-1", JobState::Done, None);
        world
    };
    // The service goes first, and the window right after it.
    let mut world = doma();
    world
        .app
        .told(Told::Gone(Trouble::new(Kind::Gone, "It stopped.")));
    let calm = said(&["Switching to the new versions. Your windows stay open."]);
    let window = world.window();
    assert_eq!((window.phase, window.under), (Phase::Installing, calm));
    world.app = Model::start(Some(world.app.save()));
    world.doma.finish("job-2", JobState::Done, None);
    world.doma.news.clear();
    // The next one knows of nothing newer, and an old look isn't a reason to begin again.
    world.doma.updates.checked = None;
    world.mail = VecDeque::from([Told::Ready]);
    world.settle();
    let window = world.window();
    assert_eq!((window.phase, window.rows.len()), (Phase::Done, 10));
    assert_eq!(world.times(|ask| *ask == Ask::LookForUpdates), 0);
    // And if it is replaced once more.
    world.app = Model::start(Some(world.app.save()));
    world.mail.push_back(Told::Ready);
    world.settle();
    assert_eq!(world.window().phase, Phase::Done);
    // Whoever closes it has seen that.
    world.app.close();
    let saved = world.app.save();
    world.doma.updates.checked = Some("2026-12-24T14:05:00Z".into());
    world.app = Model::start(Some(saved));
    world.mail.push_back(Told::Ready);
    world.settle();
    assert_eq!(world.window().phase, Phase::Nothing);
    for saved in [serde_json::json!({ "taken": 7 }), serde_json::json!([])] {
        assert_eq!(Model::start(Some(saved)).phase(), Phase::Starting);
    }
}

#[test]
fn an_update_that_another_window_began_shows_here_too() {
    let mut world = World::new(FakeDoma::new());
    world.doma.job("update");
    world.progress("job-1", 12, "Downloading, 12 MB of 100 MB");
    assert_eq!(world.window().phase, Phase::Downloading);
    world.finish("job-1", JobState::Done, None);
    // That one goes on with it.
    assert_eq!(world.times(|ask| *ask == Ask::Build), 0);
    assert_eq!(world.window().phase, Phase::Halfway);
}

#[test]
fn every_trouble_has_one_sentence_and_one_button() {
    let after = |code: &str, error: &str, download: Option<u64>| {
        let mut world = World::new(FakeDoma::new());
        world.press(Button::Install);
        world.doma.updates.download = download;
        world.fail("job-1", code, error);
        world.window()
    };
    let window = after(
        "not-reachable",
        "cache.nixos.org doesn't answer.",
        Some(78_000_000),
    );
    assert_eq!(window.title, "The download broke off");
    assert_eq!(
        window.under,
        ["Nothing has changed. What has arrived is kept, 78 MB are left."]
    );
    assert_eq!(
        (window.buttons, window.link),
        (vec![Button::TryAgain], None)
    );
    let window = after("disk-full", "There isn't enough room.", None);
    assert_eq!(window.title, "The disk is full");
    assert_eq!(window.link, Some(Link::Storage));
    let window = after(
        "not-together",
        "The new versions don't work together yet. The new Krita doesn't start: no such option",
        None,
    );
    assert_eq!(window.title, "The new versions don't work together yet");
    assert_eq!(
        window.under,
        [
            "The new Krita doesn't start: no such option.",
            "Nothing has changed."
        ]
    );
    let window = after(
        "failed",
        &"error: something with many words ".repeat(20),
        None,
    );
    assert_eq!((window.phase, window.sign), (Phase::Failed, Sign::Error));
    assert!(window.under[0].len() < 230 && window.under[0].ends_with('…'));

    // Without a network, what was found last can't be had.
    let mut world = World::found(|updates| {
        updates.checked = Some("2026-12-21T18:20:00Z".into());
    });
    world.fail("job-1", "not-reachable", "github.com doesn't answer.");
    let window = world.window();
    assert_eq!((window.phase, window.sign), (Phase::Offline, Sign::Warning));
    assert_eq!(window.under, ["Connect, then look again."]);
    assert_eq!(window.looked, "Looked on Monday at 18:20");
    assert_eq!(window.buttons, [Button::LookAgain]);
    world.press(Button::LookAgain);
    world.fail("job-2", "failed", "Nix isn't there.");
    assert_eq!(world.window().phase, Phase::Ready, "it is still true");
}

#[test]
fn a_doma_without_finished_programs_is_only_compiled_on_purpose() {
    let mut world = World::new(FakeDoma::new());
    world.press(Button::Install);
    world.doma.updates.compiles = true;
    world.fail(
        "job-1",
        "unfinished",
        "Their finished programs aren't there yet.",
    );
    let window = world.window();
    assert_eq!(
        (window.phase, &*window.title),
        (Phase::Unfinished, "The new Doma isn't finished yet")
    );
    assert_eq!(
        (window.buttons, window.link),
        (vec![Button::LookAgain], Some(Link::Compile))
    );
    world.app.press(Button::Install);
    world.settle();
    assert_eq!(world.times(installs), 1, "there is no such button now");
    world.app.follow(Link::Compile);
    world.settle();
    assert_eq!(world.times(installs), 2);
}

#[test]
fn a_failed_build_can_be_tried_again_or_taken_back() {
    let mut world = World::new(FakeDoma::new());
    world.press(Button::Install);
    steam(&mut world.doma);
    world.settle();
    world.finish("job-1", JobState::Done, None);
    world.doma.job("build");
    world.finish("job-2", JobState::Failed, Some("Steam doesn't build."));
    let window = world.window();
    assert_eq!(window.phase, Phase::BuildFailed);
    assert_eq!(window.under, ["Steam doesn't build."]);
    assert_eq!(window.buttons, [Button::TryAgain, Button::Undo]);
    world.press(Button::TryAgain);
    assert_eq!(world.window().phase, Phase::Installing);
    world.finish("job-3", JobState::Done, None);
    // This time the owner knows about Steam.
    world.finish("job-4", JobState::Done, None);
    assert_eq!(world.window().phase, Phase::Done);
}

#[test]
fn the_titles_of_commits_say_how_many_more_there_are() {
    let says = |more: Option<u64>| {
        let mut doma = FakeDoma::new();
        doma.setup.build = "https://github.com/darkcodi/doma-os#main".into();
        doma.updates.news = Some(News {
            version: None,
            lines: vec!["Refuse import cycles".into()],
            more,
            page: None,
        });
        let window = World::new(doma).window();
        let news = window.news.expect("what is new");
        assert_eq!(window.origin, "The main branch");
        assert_eq!((&*news.title, news.has_page), ("New in Doma", false));
        news.more
    };
    assert_eq!(says(Some(12)).as_deref(), Some("and 12 more"));
    assert_eq!(says(None).as_deref(), Some("and more"));
    assert_eq!(says(Some(0)), None);
    // An update of apps alone has nothing to say about Doma.
    let world = World::found(|updates| updates.list.retain(|update| update.name != "doma"));
    assert_eq!(world.window().news, None);
}

#[test]
fn every_link_leads_somewhere() {
    let mut world = World::new(FakeDoma::new());
    world.app.open_history();
    world.app.open_origin();
    world.app.open_page();
    world.settle();
    let page = "https://github.com/darkcodi/doma-os/releases/tag/v1.0.1";
    for ask in [
        Ask::Open("history".into()),
        Ask::OpenAt("about".into(), "doma:system/updates".into()),
        Ask::OpenPage(page.into()),
    ] {
        assert_eq!(world.times(|asked| *asked == ask), 1, "{ask:?}");
    }
    world.doma.refuse.push_back((
        |ask| matches!(ask, Ask::OpenPage(_)),
        Trouble::new(Kind::NotFound, "No browser is installed here."),
    ));
    world.app.open_page();
    world.settle();
    assert_eq!(
        world.app.alert().expect("bad news").text,
        "No browser is installed here."
    );
}

#[test]
fn an_update_during_a_visit_keeps_that_version_first() {
    let mut world = World::new(FakeDoma::new());
    world.doma.visit("Firefox and printing");
    world.settle();
    world.app.press(Button::Install);
    assert_eq!(world.app.question(), Some("Firefox and printing"));
    world.settle();
    assert_eq!(world.times(installs), 0);
    world.app.dismiss();
    assert_eq!(world.app.question(), None);
    world.app.press(Button::Install);
    world.app.keep_version();
    world.settle();
    assert_eq!(
        (
            world.times(|ask| *ask == Ask::KeepVersion),
            world.times(installs)
        ),
        (1, 1)
    );
}

#[test]
fn a_service_that_vanishes_comes_back() {
    let mut world = World::new(FakeDoma::new());
    world.app.look();
    world.settle();
    let gone = "Doma's profile service has stopped.";
    world.app.told(Told::Gone(Trouble::new(Kind::Gone, gone)));
    let window = world.window();
    assert_eq!(
        (window.phase, window.under),
        (Phase::Trouble, said(&[gone]))
    );
    assert_eq!(
        (window.buttons, window.can_look),
        (vec![Button::AskAgain], false)
    );
    world.press(Button::AskAgain);
    assert_eq!(world.window().phase, Phase::Ready);
}

#[test]
fn times_are_said_as_people_say_them() {
    let now: ZonedDateTime = "2026-12-24T14:05:00+01:00[Europe/Berlin]"
        .parse()
        .expect("a time");
    for (time, words) in [
        ("2026-12-24T13:30:00+01:00", "today at 13:30"),
        ("2026-12-24T12:30:00Z", "today at 13:30"),
        ("2026-12-23T23:59:00+01:00", "yesterday at 23:59"),
        ("2026-12-21T08:05:00+01:00", "on Monday at 08:05"),
        ("2026-12-12T08:05:00+01:00", "on 12 December"),
        ("2025-12-31T08:05:00+01:00", "on 31 December 2025"),
        ("2026-12-25T00:05:00+01:00", "today at 00:05"),
    ] {
        assert_eq!(when(time, &now).as_deref(), Some(words), "{time}");
    }
    assert_eq!(when("nonsense", &now), None);
}

#[test]
fn at_rest_nothing_is_asked() {
    let mut world = World::new(FakeDoma::new());
    let asked = world.doma.asked.len();
    world.settle();
    assert_eq!(world.doma.asked.len(), asked);
}

#[test]
fn folder_updates_offer_one_install_and_explain_the_local_build() {
    let mut world = World::found(|updates| {
        updates.from_folder = true;
        updates.list = vec![doma_bus::types::Update {
            name: "doma".into(),
            ..Default::default()
        }];
        updates.news = None;
        updates.download = None;
    });
    let window = world.window();
    assert_eq!(window.origin, "A folder on this computer");
    assert_eq!(window.buttons, [Button::Install]);
    assert!(window.under[0].contains("compiles"));
    world.press(Button::Install);
    assert_eq!(world.times(installs), 1);
}

#[test]
fn folder_updates_show_the_build_server_chosen_in_the_profile() {
    let offer = "Doma has changed in its folder. Install compiles it on your paired build server.";
    let world = World::found(|updates| {
        updates.from_folder = true;
        updates.list = vec![doma_bus::types::Update {
            name: "doma".into(),
            text: Some(offer.into()),
            ..Default::default()
        }];
    });
    assert_eq!(world.window().under[0], offer);
}

#[test]
fn finish_keeps_download_details_after_the_update_job_ends() {
    let mut doma = FakeDoma::new();
    steam(&mut doma);
    let pending = &mut doma.status.pending[0];
    pending.difference.key = "lock".into();
    pending.difference.activation = doma_profile::Activation::Rebuild;
    pending.state = doma_bus::types::PendingState::Waiting;
    let mut world = World::new(doma);
    assert_eq!(world.window().phase, Phase::Halfway);
    world.press(Button::Finish);
    let job = world
        .doma
        .jobs
        .values_mut()
        .find(|job| job.kind == "build")
        .unwrap();
    let id = job.id.clone();
    job.percent = None;
    job.text = "Downloading, 52 MB downloaded. Downloading doma-explorer and 2 more".into();
    world
        .doma
        .news
        .push(Told::JobChanged(Box::new(job.clone())));
    world.settle();
    let window = world.window();
    assert_eq!(window.phase, Phase::Downloading);
    assert_eq!(window.progress, None);
    assert!(!window.can_stop);
    assert_eq!(
        window.under,
        ["52 MB downloaded", "Downloading doma-explorer and 2 more"]
    );
    world.progress(
        &id,
        40,
        "Downloading, 52 MB of 130 MB. Downloading doma-explorer",
    );
    let window = world.window();
    assert_eq!(window.title, "Downloading the updates");
    assert_eq!(window.progress, Some(Some(40)));
    assert_eq!(
        window.under,
        ["52 MB of 130 MB", "Downloading doma-explorer"]
    );
    world.progress(
        &id,
        60,
        "Compiling Doma. 18 of 30 packages built. Building doma-explorer",
    );
    assert_eq!(world.window().title, "Compiling Doma");
}
