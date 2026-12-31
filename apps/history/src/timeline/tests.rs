use super::*;
use doma_changes::fake::{Bench, Model, World, noon};

struct App(Timeline);

impl Model for App {
    fn hear(&mut self, heard: Heard, _now: &ZonedDateTime) -> Vec<Ask> {
        self.0.hear(heard)
    }
}

fn open(world: World) -> (Bench, App) {
    let mut bench = Bench::new(world);
    let (timeline, asks) = Timeline::start(Saved::default());
    let mut app = App(timeline);
    bench.run(asks, &mut app);
    (bench, app)
}

fn act(bench: &mut Bench, app: &mut App, action: Action) {
    let asks = app.0.act(action);
    bench.run(asks, app);
}

fn shown(app: &App) -> Shown {
    app.0.shown(&noon())
}

fn rows(app: &App) -> Vec<Row> {
    (0..app.0.len())
        .filter_map(|at| app.0.row(at, &noon()))
        .collect()
}

fn count_of(bench: &Bench, like: impl Fn(&Call) -> bool) -> usize {
    bench.calls.iter().filter(|call| like(call)).count()
}

fn is_visit(call: &Call) -> bool {
    matches!(call, Call::Visit(_))
}

#[test]
fn it_shows_the_design() {
    let (mut bench, mut app) = open(World::studio());
    act(&mut bench, &mut app, Action::Select(1));
    let rows = rows(&app);
    let said: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.day.as_str(),
                r.title.as_str(),
                r.computer.as_str(),
                r.reach,
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("Today", "Warmer evenings", "desktop", "You are here"),
            ("Monday", "Firefox and printing", "desktop", "Right away"),
            ("Monday", "System update", "thinkpad", "Needs a restart"),
            (
                "12 December",
                "Plain blue wallpaper",
                "desktop",
                "Needs a restart"
            ),
            (
                "30 November",
                "Terminal shortcut",
                "desktop",
                "Needs a restart"
            ),
            ("30 November", "Start fresh", "desktop", "Needs a restart"),
        ]
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row.picked)
            .map(|row| row.control.as_str())
            .collect::<Vec<_>>(),
        ["history.version.1"]
    );
    assert!(rows[0].here && rows.iter().all(|row| row.pushed));

    let shown = shown(&app);
    assert_eq!(shown.status, "Earlier versions stay on the disk for 7 days");
    assert_eq!(
        (shown.title.as_str(), shown.when.as_str()),
        ("Firefox and printing", "Monday 18:40, made on desktop")
    );
    assert_eq!(shown.changed, ["Firefox installed", "Printing on"]);
    assert_eq!(
        shown.sentence,
        "Going there removes Blender and its shortcut, changes the wallpaper to default.jpg and turns night light off."
    );
    assert!(shown.can_go_back && !shown.can_go_forward && shown.can_go && shown.can_show_diff);
}

#[test]
fn what_isnt_committed_stands_on_top() {
    let (mut bench, mut app) = open(World::studio());
    let now = app.0.now_row().expect("a row");
    assert_eq!(
        (now.day.as_str(), now.title.as_str(), now.reach),
        ("Now", "3 changes are not committed", "")
    );
    assert_eq!((app.0.above(), app.0.picked_row()), (1, Some(1)));
    act(&mut bench, &mut app, Action::SelectNow);
    assert_eq!((app.0.picked_at(), app.0.picked_row()), (None, Some(0)));
    let shown_now = shown(&app);
    assert_eq!(shown_now.title, "Not committed");
    assert_eq!(shown_now.changed.len(), 3);
    assert!(shown_now.can_show_diff && !shown_now.can_go);
    act(&mut bench, &mut app, Action::ShowDiff);
    let diff = app.0.diff_shown(&noon()).expect("open");
    assert_eq!(diff.footer, "Not committed");
    assert!(!diff.diff.is_empty());

    let (_, app) = open(World::new());
    assert_eq!((app.0.now_row(), app.0.above()), (None, 0));
}

#[test]
fn versions_have_the_icon_of_what_they_are_about() {
    let (_, app) = open(World::studio());
    let icons: Vec<&str> = rows(&app).iter().map(|row| row.icon).collect();
    assert_eq!(
        icons,
        [
            "settings",
            "software",
            "text",
            "appearance",
            "shortcuts",
            "doma"
        ]
    );
}

#[test]
fn it_opens_before_anything_is_known() {
    let (timeline, asks) = Timeline::start(Saved::default());
    assert!(
        asks.iter()
            .any(|ask| matches!(ask, Ask::Call(_, Call::Versions)))
    );
    let shown = timeline.shown(&noon());
    assert_eq!(
        (shown.empty.as_str(), shown.status.as_str()),
        ("Reading your versions", "")
    );
    assert!(!shown.can_go && !shown.can_go_back && !shown.can_go_forward && !shown.can_show_diff);
}

#[test]
fn there_and_back() {
    let world = World::studio();
    let before = world.work.clone();
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(1));
    act(&mut bench, &mut app, Action::Go);

    // What wasn't committed became a version of its own, on this computer only.
    let list = rows(&app);
    assert_eq!(
        (list[0].title.as_str(), list[0].pushed),
        ("Changes you hadn't committed", false)
    );
    assert_eq!(
        (list[2].reach, list[2].here, list[2].picked),
        ("You are here", true, true)
    );
    let now = shown(&app);
    assert_eq!(now.visit, Some(("Firefox and printing".into(), true)));
    assert_eq!(
        (now.sentence.as_str(), now.soft, now.can_go),
        ("This is the version you are using.", true, false)
    );
    assert!(now.can_go_back && now.can_go_forward);
    act(&mut bench, &mut app, Action::Select(0));
    assert!(
        shown(&app)
            .when
            .ends_with(", made on desktop, not in your repository")
    );

    act(&mut bench, &mut app, Action::Return);
    assert_eq!(bench.world.work, before);
    let now = shown(&app);
    assert_eq!(now.visit, None);
    assert_eq!(
        now.title, "Warmer evenings",
        "the current version is picked again"
    );
    assert_eq!(app.0.len(), 6);
}

#[test]
fn back_and_forward_move_one_version() {
    let (mut bench, mut app) = open(World::new());
    // Whoever has to restart for the next one does.
    let mut step = |app: &mut App, action: Action| {
        act(&mut bench, app, action);
        if app.0.alert().is_some() {
            act(&mut bench, app, Action::Choose(Choice::Restart));
        }
    };
    step(&mut app, Action::Back);
    step(&mut app, Action::Back);
    assert_eq!(rows(&app).iter().position(|row| row.here), Some(2));
    step(&mut app, Action::Forward);
    assert_eq!(rows(&app).iter().position(|row| row.here), Some(1));
    let titles: Vec<_> = rows(&app)
        .into_iter()
        .filter(|row| row.picked)
        .map(|row| row.title)
        .collect();
    assert_eq!(titles, ["Firefox and printing"], "the list follows");
    for _ in 0..10 {
        step(&mut app, Action::Back);
    }
    let now = shown(&app);
    assert!(!now.can_go_back && now.can_go_forward);
    assert_eq!(now.changed, ["The desktop as Doma set it up"]);
    assert!(!now.can_show_diff, "there is nothing before it");
}

#[test]
fn a_click_on_the_way_isnt_forgotten_at_the_end_of_it() {
    let (mut bench, mut app) = open(World::new());
    act(&mut bench, &mut app, Action::Back);
    let asks = app.0.act(Action::Return);
    bench.take(asks);
    // It is still the current one, and won't be any more at the end.
    let asks = app.0.act(Action::Select(1));
    bench.take(asks);
    bench.finish(&mut app);
    let now = shown(&app);
    assert_eq!((now.visit, now.can_go), (None, true));
    assert_eq!(now.title, "Firefox and printing");

    // Without a click, the list follows the desktop as soon as it says where that is.
    act(&mut bench, &mut app, Action::Back);
    let asks = app.0.act(Action::Return);
    bench.take(asks);
    app.0.versions.as_mut().unwrap()[0].current = true;
    app.0.versions.as_mut().unwrap()[1].current = false;
    assert_eq!(shown(&app).title, "Warmer evenings");
}

#[test]
fn while_going_there_nothing_else_starts() {
    let (mut bench, mut app) = open(World::new());
    act(&mut bench, &mut app, Action::Select(1));
    let asks = app.0.act(Action::Go);
    bench.take(asks);
    for action in [Action::Go, Action::Back, Action::Forward] {
        let asks = app.0.act(action);
        bench.take(asks);
    }
    assert_eq!(count_of(&bench, is_visit), 1);
    bench.quiet(&mut app);
    bench.world.step();
    bench.quiet(&mut app);
    let now = shown(&app);
    assert_eq!(
        (now.status.as_str(), now.percent, now.going),
        ("Going there", Some(50), true)
    );
    assert!(!now.can_go && !now.can_go_back && !now.can_stop);
    bench.finish(&mut app);
    assert!(!shown(&app).going);
}

fn asked(app: &App) -> (String, String) {
    let alert = app.0.alert().expect("a question");
    (alert.text.clone(), alert.more.clone())
}

#[test]
fn a_restart_is_asked_for_before_anything_changes() {
    let mut world = World::new();
    world.at_risk = vec!["~/Scratch".into()];
    let before = world.work.clone();
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(3));
    let now = shown(&app);
    assert!(
        now.sentence
            .ends_with("an older system. It needs a restart, because the kernel is different."),
        "{}",
        now.sentence
    );
    act(&mut bench, &mut app, Action::Go);
    let question = (
        "“Plain blue wallpaper” starts after a restart.".to_owned(),
        "Scratch is temporary and will be erased.".to_owned(),
    );
    assert_eq!(asked(&app), question);
    // Later, and whatever else closes the window, leaves everything as it was.
    for no in [
        Action::Choose(Choice::Nothing),
        Action::Close(Window::Alert),
    ] {
        act(&mut bench, &mut app, no);
        assert_eq!((app.0.alert(), shown(&app).visit), (None, None));
        act(&mut bench, &mut app, Action::Go);
        assert_eq!(asked(&app), question);
    }
    act(&mut bench, &mut app, Action::Choose(Choice::Nothing));
    assert_eq!(count_of(&bench, is_visit), 0);
    assert!(bench.world.session.is_empty() && bench.world.work == before);

    // With a restart, the version is in place first.
    act(&mut bench, &mut app, Action::Go);
    act(&mut bench, &mut app, Action::Choose(Choice::Restart));
    assert_eq!(count_of(&bench, is_visit), 1);
    assert_eq!(bench.world.session, [Call::Restart { anyway: false }]);
    assert_eq!(app.0.alert(), None);
    assert_eq!(
        shown(&app).visit,
        Some(("Plain blue wallpaper".into(), true))
    );

    // The way back asks in the same way.
    bench.world.at_risk.clear();
    act(&mut bench, &mut app, Action::Return);
    assert_eq!(
        asked(&app),
        (
            "You are back after a restart.".into(),
            "Nothing changes until then.".into()
        )
    );
    assert!(bench.world.visiting.is_some());
    act(&mut bench, &mut app, Action::Choose(Choice::Restart));
    assert_eq!(bench.world.session.len(), 2);
    assert_eq!(
        (shown(&app).visit, bench.world.work == before),
        (None, true)
    );
}

#[test]
fn a_restart_that_only_the_build_knew_of_can_wait_too() {
    let mut world = World::new();
    world.versions[3].gone = true;
    let before = world.work.clone();
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(3));
    act(&mut bench, &mut app, Action::Go);
    let (text, more) = asked(&app);
    assert_eq!(text, "“Plain blue wallpaper” starts after a restart.");
    // The profile has moved, so it doesn't say that nothing has changed.
    assert!(
        more.starts_with("Only its settings are here already."),
        "{more}"
    );
    assert_eq!(shown(&app).sentence, "This version starts after a restart.");
    act(&mut bench, &mut app, Action::Choose(Choice::Nothing));
    assert_eq!((shown(&app).visit, app.0.alert()), (None, None));
    assert!(bench.world.work == before && bench.world.session.is_empty());

    // On a visit to another version, that is where the owner stays.
    act(&mut bench, &mut app, Action::Back);
    let there = shown(&app).visit;
    act(&mut bench, &mut app, Action::Select(3));
    act(&mut bench, &mut app, Action::Go);
    // So quickly that nobody knows yet where the desktop is.
    act(&mut bench, &mut app, Action::Close(Window::Alert));
    assert_eq!(shown(&app).visit, there);
}

#[test]
fn a_restart_that_is_refused_leaves_nothing_half_done() {
    let mut world = World::new();
    world.refuse.push((
        Call::Restart { anyway: false },
        Failure::new(Code::Busy, "Disc Burner is writing a disc."),
    ));
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(3));
    act(&mut bench, &mut app, Action::Go);
    act(&mut bench, &mut app, Action::Choose(Choice::Restart));
    assert_eq!(asked(&app).0, "Disc Burner is writing a disc.");
    act(&mut bench, &mut app, Action::Choose(Choice::Nothing));
    assert_eq!((shown(&app).visit, app.0.alert()), (None, None));
}

#[test]
fn nobody_goes_before_the_window_says_what_would_change() {
    let (mut bench, mut app) = open(World::new());
    let asks = app.0.act(Action::Select(1));
    bench.take(asks);
    let now = shown(&app);
    assert_eq!(
        (now.sentence.as_str(), now.soft, now.can_go),
        ("Looking at what would change", true, false)
    );
    // `Return` in the list gets here even while the button can't be clicked.
    assert_eq!(app.0.act(Action::Go), Vec::new());
    bench.finish(&mut app);
    assert!(shown(&app).can_go);
    act(&mut bench, &mut app, Action::Go);
    assert_eq!(count_of(&bench, is_visit), 1);
}

#[test]
fn apps_that_become_older_are_named() {
    let mut world = World::new();
    // Firefox is in the older system, too.
    let newer = world.versions[0].setups.clone();
    world.versions[3].setups = newer;
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(3));
    assert_eq!(
        shown(&app).older.as_deref(),
        Some("Firefox would become older, and may not open its newer data.")
    );
}

#[test]
fn a_version_that_is_gone_takes_longer_and_can_be_stopped() {
    let mut world = World::new();
    world.versions[4].gone = true;
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(4));
    assert_eq!(rows(&app)[4].reach, "Takes longer");
    assert!(
        shown(&app)
            .sentence
            .ends_with("It takes longer, because Doma has to download or build it again.")
    );
    let asks = app.0.act(Action::Go);
    bench.take(asks);
    bench.quiet(&mut app);
    assert!(shown(&app).can_stop);
    act(&mut bench, &mut app, Action::Stop);
    let now = shown(&app);
    assert_eq!((now.going, now.visit), (false, None));
    assert_eq!(app.0.alert(), None);
}

#[test]
fn keeping_a_version_puts_it_on_top() {
    let (mut bench, mut app) = open(World::new());
    act(&mut bench, &mut app, Action::Back);
    act(&mut bench, &mut app, Action::KeepVersion);
    let list = rows(&app);
    assert_eq!(
        (list[0].title.as_str(), list[0].reach),
        ("Back to \"Firefox and printing\"", "You are here")
    );
    assert!(list[0].picked && !list[0].pushed);
    assert_eq!(shown(&app).visit, None);
    assert!(shown(&app).when.ends_with(", not pushed"));
}

#[test]
fn holding_an_arrow_key_asks_only_about_where_it_ends() {
    let (mut bench, mut app) = open(World::new());
    bench.calls.clear();
    for at in 1..6 {
        let asks = app.0.act(Action::Select(at));
        bench.take(asks);
    }
    assert_eq!(count_of(&bench, |call| matches!(call, Call::Compare(_))), 1);
    bench.finish(&mut app);
    assert_eq!(
        count_of(&bench, |call| matches!(call, Call::Compare(_))),
        2,
        "the first and the last"
    );
    assert!(shown(&app).sentence.contains("restart"));
}

#[test]
fn a_late_answer_belongs_to_its_own_version() {
    let (mut bench, mut app) = open(World::new());
    let asks = app.0.act(Action::Select(1));
    bench.take(asks);
    let asks = app.0.act(Action::Select(3));
    bench.take(asks);
    let at = bench
        .held
        .iter()
        .position(|(_, call)| matches!(call, Call::Compare(_)))
        .expect("asked");
    bench.answer(at, &mut app);
    let now = shown(&app);
    assert_eq!(
        (now.title.as_str(), now.sentence.as_str()),
        ("Plain blue wallpaper", "Looking at what would change"),
        "nothing, rather than another version's"
    );
    bench.finish(&mut app);
    assert!(shown(&app).sentence.contains("older system"));
}

#[test]
fn a_new_change_is_part_of_the_way() {
    let (mut bench, mut app) = open(World::new());
    act(&mut bench, &mut app, Action::Select(1));
    assert_eq!(shown(&app).sentence, "Going there turns night light off.");
    bench
        .world
        .edit_all(|setup| setup.software.apps.push("gimp".into()));
    bench.finish(&mut app);
    assert_eq!(
        shown(&app).sentence,
        "Going there removes GIMP and turns night light off."
    );
}

#[test]
fn the_diff_belongs_to_the_version_and_stays_open() {
    let (mut bench, mut app) = open(World::new());
    act(&mut bench, &mut app, Action::Select(1));
    act(&mut bench, &mut app, Action::ShowDiff);
    act(&mut bench, &mut app, Action::Select(3));
    let diff = app.0.diff_shown(&noon()).expect("open");
    assert_eq!(diff.footer, "“Firefox and printing”, Monday 18:40");
    assert_eq!(doma_changes::diff::names(&diff.diff), ["doma.toml"]);
    act(&mut bench, &mut app, Action::Close(Window::Diff));
    assert_eq!(app.0.windows(), [Window::Main]);
}

#[test]
fn a_broken_version_says_why() {
    let mut world = World::new();
    let any = Call::Compare(String::new());
    world.refuse.push((
        any,
        Failure::new(
            Code::InvalidProfile,
            "doma.toml:7: unknown key.\ndoma.toml:9: too long.",
        ),
    ));
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(2));
    let now = shown(&app);
    assert_eq!(
        now.sentence,
        "doma.toml:7: unknown key.\ndoma.toml:9: too long."
    );
    assert!(!now.can_go);
}

#[test]
fn going_nowhere_is_explained() {
    let mut world = World::new();
    world.refuse.push((
        Call::Visit(String::new()),
        Failure::new(Code::Busy, "A build is still running."),
    ));
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Back);
    let alert = app.0.alert().expect("bad news");
    assert_eq!(
        (alert.title.as_str(), alert.text.as_str()),
        ("Go to this version", "A build is still running.")
    );
    assert!(shown(&app).can_go_back, "and nothing is stuck");
}

#[test]
fn it_survives_a_service_that_vanishes() {
    let (mut bench, mut app) = open(World::new());
    let asks = app.0.act(Action::Back);
    bench.take(asks);
    bench.held.clear();
    bench.say(Signal::Gone, &mut app);
    let now = shown(&app);
    assert_eq!(
        now.notice.as_deref(),
        Some("Doma can't reach your profile right now.")
    );
    assert!(!now.going && !now.can_go_back && !now.can_go);
    assert_eq!(app.0.len(), 6, "the list stays");
    assert!(bench.held.is_empty(), "it doesn't keep knocking");
    bench.say(Signal::Here, &mut app);
    bench.finish(&mut app);
    assert_eq!((shown(&app).notice, shown(&app).can_go_back), (None, true));
}

#[test]
fn a_profile_without_versions_says_so() {
    let mut world = World::new();
    let any = Call::Versions;
    world
        .refuse
        .push((any, Failure::new(Code::Unavailable, "x")));
    let (mut bench, mut app) = open(world);
    let asks = app.0.hear(Heard::Signal(Signal::Here));
    bench.take(asks);
    let at = bench
        .held
        .iter()
        .position(|(_, call)| *call == Call::Versions)
        .expect("asked again");
    let (ticket, _) = bench.held.remove(at);
    bench.reply(ticket, Ok(Reply::Versions(Vec::new())), &mut app);
    bench.quiet(&mut app);
    let now = shown(&app);
    assert_eq!(
        now.empty,
        "There is no version yet. Your first commit makes one."
    );
    assert_eq!(now.title, "");
    assert!(!now.can_go && !now.can_show_diff);
    // Nothing falls over with an empty list.
    for action in [
        Action::Select(3),
        Action::Back,
        Action::Forward,
        Action::Go,
        Action::ShowDiff,
    ] {
        assert_eq!(app.0.act(action), Vec::new());
    }
}

#[test]
fn it_comes_back_as_it_was() {
    let (mut bench, mut app) = open(World::studio());
    act(&mut bench, &mut app, Action::Select(2));
    act(&mut bench, &mut app, Action::ShowDiff);
    let saved = serde_json::to_value(app.0.saved()).expect("JSON");
    let (timeline, asks) = Timeline::start(serde_json::from_value(saved).expect("the same"));
    let mut again = App(timeline);
    bench.run(asks, &mut again);
    assert_eq!(shown(&again), shown(&app));
    assert_eq!(again.0.diff_shown(&noon()), app.0.diff_shown(&noon()));
}

#[test]
fn versions_with_the_same_message_arent_confused() {
    let mut world = World::new();
    for made in &mut world.versions {
        made.version.message = "Changes".into();
    }
    world.pushed -= 2;
    let (_, app) = open(world);
    let pushed: Vec<bool> = rows(&app).iter().map(|row| row.pushed).collect();
    assert_eq!(pushed, [false, false, true, true, true, true]);
}

/// Every row in the list, as it is on screen.
fn lines(app: &App) -> Vec<String> {
    let now = app.0.now_row().into_iter();
    now.chain(rows(app)).map(|row| row.title).collect()
}

#[test]
fn no_row_moves_away_under_the_pointer() {
    // The versions and what isn't committed are two answers, and either can be the first one.
    for last in [false, true] {
        let next = |bench: &mut Bench, app: &mut App| {
            let at = if last { bench.held.len() - 1 } else { 0 };
            bench.answer(at, app);
        };
        let mut bench = Bench::new(World::studio());
        let (timeline, asks) = Timeline::start(Saved::default());
        let mut app = App(timeline);
        bench.take(asks);
        let mut seen = vec![lines(&app)];
        while !bench.held.is_empty() {
            next(&mut bench, &mut app);
            seen.push(lines(&app));
        }
        seen.dedup();
        assert_eq!(seen.len(), 2, "nothing, and then everything: {seen:#?}");
        assert_eq!(seen[1][0], "3 changes are not committed");

        // What wasn't committed becomes a version in the place where it stood.
        let commit = Call::Commit {
            message: "Blender".into(),
            changes: Vec::new(),
        };
        bench.world.answer(&commit).expect("a version");
        bench.world.signals.clear();
        bench.say(Signal::Status, &mut app);
        let mut seen = vec![lines(&app)];
        while !bench.held.is_empty() {
            next(&mut bench, &mut app);
            seen.push(lines(&app));
        }
        seen.dedup();
        assert_eq!(seen.len(), 2, "before, and after: {seen:#?}");
        assert_eq!(seen[1][0], "Blender");
        assert_eq!(seen[0][1..], seen[1][1..]);
    }
}

#[test]
fn a_version_without_doma_keys_asks_first() {
    let mut world = World::new();
    let setups = &mut world.versions[1].setups;
    setups.common.security.doma_keys = false;
    for setup in setups.computers.values_mut() {
        setup.security.doma_keys = false;
    }
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Select(1));
    act(&mut bench, &mut app, Action::Go);
    assert_eq!(count_of(&bench, is_visit), 0);
    assert!(asked(&app).0.contains("has no Doma Keys"));
    act(&mut bench, &mut app, Action::Choose(Choice::PutKeysBack));
    let opens = Call::OpenApp("keys", vec!["--page=put-back".into()]);
    assert!(bench.calls.contains(&opens));
    assert_eq!(count_of(&bench, is_visit), 0);
    act(&mut bench, &mut app, Action::Go);
    act(&mut bench, &mut app, Action::Choose(Choice::WithoutKeys));
    assert_eq!(count_of(&bench, is_visit), 1);
}

/// The buttons at the top go without picking anything first, so nobody has looked at that version yet.
#[test]
fn one_step_back_to_a_version_without_doma_keys_asks_as_well() {
    let mut world = World::new();
    let setups = &mut world.versions[1].setups;
    setups.common.security.doma_keys = false;
    for setup in setups.computers.values_mut() {
        setup.security.doma_keys = false;
    }
    let (mut bench, mut app) = open(world);
    act(&mut bench, &mut app, Action::Back);
    assert_eq!(count_of(&bench, is_visit), 0);
    assert!(asked(&app).0.contains("has no Doma Keys"));
    act(&mut bench, &mut app, Action::Choose(Choice::Nothing));
    assert_eq!(count_of(&bench, is_visit), 0);
    act(&mut bench, &mut app, Action::Back);
    act(&mut bench, &mut app, Action::Choose(Choice::WithoutKeys));
    assert_eq!(count_of(&bench, is_visit), 1);
}
