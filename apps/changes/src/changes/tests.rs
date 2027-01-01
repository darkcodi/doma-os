use super::*;
use crate::fake::{Bench, World};
use doma_bus::types::{JobState, Question};
use doma_profile::{Activation, Difference};

fn open(world: World) -> (Bench, Changes) {
    let mut bench = Bench::new(world);
    let (mut changes, asks) = Changes::start(Saved::default());
    bench.run(asks, &mut changes);
    (bench, changes)
}

/// The owner does something, and everything that follows from it happens.
fn act(bench: &mut Bench, changes: &mut Changes, action: Action) {
    let asks = changes.act(action, &bench.world.now);
    bench.run(asks, changes);
}

fn shown(bench: &Bench, changes: &Changes) -> Shown {
    changes.shown(&bench.world.now)
}

fn texts(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.text.as_str()).collect()
}

fn count_of(bench: &Bench, like: impl Fn(&Call) -> bool) -> usize {
    bench.calls.iter().filter(|call| like(call)).count()
}

// The window.

#[test]
fn it_shows_the_design() {
    let (bench, mut changes) = open(World::studio());
    changes.act(
        Action::Message("Set up my animation studio".into()),
        &bench.world.now,
    );
    let shown = shown(&bench, &changes);
    assert_eq!(
        (shown.new.title.as_str(), shown.new.text.as_str()),
        ("New from thinkpad", "2 versions, pushed yesterday")
    );
    assert!(shown.new.enabled);
    let steam = &shown.waiting[0];
    assert_eq!(
        (steam.name.as_str(), steam.state.as_str(), steam.tone),
        ("Steam", "Built", Tone::Good)
    );
    assert_eq!(steam.app.as_deref(), Some("steam"));
    assert_eq!(steam.buttons.len(), 1);
    assert_eq!(
        (steam.buttons[0].id.as_str(), steam.buttons[0].label),
        ("changes.activate", "Activate")
    );
    assert_eq!(shown.waiting.len(), 1, "Blender is there already");
    assert_eq!(
        texts(&shown.changes),
        [
            "Blender installed",
            "Super + B opens Blender",
            "Wallpaper: harbor.jpg"
        ]
    );
    let blender = &shown.changes[0];
    assert_eq!(
        (blender.place.as_str(), blender.time.as_str()),
        ("desktop", "Today 13:31")
    );
    assert_eq!(shown.changes[1].place, "every computer");
    assert!(shown.changes.iter().all(|row| row.ticked));
    assert!(shown.can_commit && shown.can_show_diff);
    assert_eq!(
        (shown.not_pushed.text.as_str(), shown.not_pushed.enabled),
        ("Nothing to push.", false)
    );
    assert_eq!(shown.visit, None);
    assert_eq!(shown.notice, None);
}

#[test]
fn it_opens_before_anything_is_known() {
    let (changes, asks) = Changes::start(Saved::default());
    assert!(asks.contains(&Ask::Call(1, Call::Status)));
    let shown = changes.shown(&crate::fake::noon());
    assert_eq!(shown.changes_empty, "Reading your profile");
    // Nothing is claimed that isn't known, and nothing can be clicked that has no meaning yet.
    assert_eq!(shown.active, "");
    assert_eq!(
        (shown.new.text.as_str(), shown.not_pushed.text.as_str()),
        ("", "")
    );
    assert!(
        !shown.new.enabled
            && !shown.not_pushed.enabled
            && !shown.can_commit
            && !shown.can_show_diff
    );
}

#[test]
fn with_nothing_to_do_it_says_so() {
    let (bench, changes) = open(World::new());
    let shown = shown(&bench, &changes);
    assert_eq!(shown.new.title, "New from your repository");
    assert_eq!(shown.new.text, "Checked just now");
    assert_eq!(shown.active, "Everything is active.");
    assert_eq!(
        shown.changes_empty,
        "Nothing. Your profile is as you last committed it"
    );
    assert_eq!(shown.not_pushed.text, "Nothing to push.");
    assert_eq!(shown.hint, "");
    assert!(!shown.can_commit);
}

#[test]
fn opening_looks_for_new_versions_once() {
    let mut world = World::new();
    world.news();
    let (mut bench, mut changes) = open(world);
    assert_eq!(count_of(&bench, |call| *call == Call::Look), 1);
    assert_eq!(
        shown(&bench, &changes).new.text,
        "2 versions, pushed yesterday"
    );
    assert_eq!(
        changes.windows(),
        [Window::Main],
        "nobody asked to see them"
    );
    bench.say(Signal::Setup, &mut changes);
    bench.finish(&mut changes);
    assert_eq!(count_of(&bench, |call| *call == Call::Look), 1);
}

#[test]
fn times_are_true_at_rest_and_nothing_keeps_waking_up() {
    let (bench, mut changes) = open(World::new());
    assert_eq!(bench.ticks, [REST_AFTER], "one tick, not one a minute");
    changes.tick();
    assert_eq!(shown(&bench, &changes).new.text, "Checked at 14:05");
    // Somebody is there again.
    let asks = changes.act(Action::Seen, &bench.world.now);
    assert_eq!(asks, [Ask::Tick(REST_AFTER)]);
    assert_eq!(shown(&bench, &changes).new.text, "Checked just now");
}

#[test]
fn coming_back_after_a_while_looks_again() {
    let (mut bench, mut changes) = open(World::new());
    act(&mut bench, &mut changes, Action::Seen);
    assert_eq!(
        count_of(&bench, |call| *call == Call::Look),
        1,
        "it has looked just now"
    );
    bench.world.now = bench
        .world
        .now
        .saturating_add(jiff::SignedDuration::from_mins(11));
    bench.world.news();
    act(&mut bench, &mut changes, Action::Seen);
    assert_eq!(count_of(&bench, |call| *call == Call::Look), 2);
    assert_eq!(
        shown(&bench, &changes).new.text,
        "2 versions, pushed yesterday"
    );
    assert_eq!(
        changes.windows(),
        [Window::Main],
        "nobody asked to see them"
    );
}

// Not committed.

#[test]
fn what_is_ticked_is_what_gets_committed() {
    let (mut bench, mut changes) = open(World::studio());
    let wallpaper = shown(&bench, &changes).changes[2].clone();
    act(&mut bench, &mut changes, Action::Tick(wallpaper.id.clone()));
    assert!(
        !shown(&bench, &changes).can_commit,
        "a version needs a message"
    );
    act(
        &mut bench,
        &mut changes,
        Action::Message("  Blender\nand its keys ".into()),
    );
    let asks = changes.act(Action::Commit, &bench.world.now);
    assert_eq!(
        changes.saved().message,
        "",
        "the window can close before the answer comes"
    );
    bench.run(asks, &mut changes);
    let Some(Call::Commit {
        message,
        changes: ids,
    }) = bench
        .calls
        .iter()
        .find(|call| matches!(call, Call::Commit { .. }))
    else {
        panic!("nothing was committed");
    };
    assert_eq!((message.as_str(), ids.len()), ("Blender and its keys", 2));
    let shown = shown(&bench, &changes);
    assert_eq!(texts(&shown.changes), ["Wallpaper: harbor.jpg"]);
    assert!(!shown.changes[0].ticked, "it stays as the owner left it");
    assert_eq!(shown.message, "");
    assert_eq!(shown.not_pushed.text, "Blender and its keys");
}

#[test]
fn every_change_has_a_name_of_its_own() {
    let mut world = World::studio();
    // Each computer gets another picture.
    world.edit("thinkpad", |setup| {
        if let Some(wallpaper) = &mut setup.appearance.wallpaper {
            wallpaper.file = "assets/meadow.jpg".into();
        }
    });
    let (bench, changes) = open(world);
    let rows = shown(&bench, &changes).changes;
    let controls: Vec<&str> = rows.iter().map(|row| row.control.as_str()).collect();
    assert_eq!(
        controls,
        [
            "changes.change.app-blender",
            "changes.change.cut-Super-B",
            "changes.change.wallpaper",
            "changes.change.wallpaper.2"
        ]
    );
}

#[test]
fn nothing_ticked_never_means_everything() {
    let (mut bench, mut changes) = open(World::studio());
    act(&mut bench, &mut changes, Action::Message("All".into()));
    for row in shown(&bench, &changes).changes {
        act(&mut bench, &mut changes, Action::Tick(row.id));
    }
    assert!(!shown(&bench, &changes).can_commit);
    act(&mut bench, &mut changes, Action::Commit);
    assert_eq!(
        count_of(&bench, |call| matches!(call, Call::Commit { .. })),
        0
    );
}

#[test]
fn a_double_click_commits_once_and_a_late_status_allows_no_second_one() {
    let (mut bench, mut changes) = open(World::studio());
    act(&mut bench, &mut changes, Action::Message("Studio".into()));
    let now = bench.world.now.clone();
    let asks = changes.act(Action::Commit, &now);
    bench.take(asks);
    let asks = changes.act(Action::Commit, &now);
    bench.take(asks);
    assert_eq!(
        count_of(&bench, |call| matches!(call, Call::Commit { .. })),
        1
    );
    // The commit is done, but the list on screen is still the one from before.
    bench.answer(0, &mut changes);
    changes.act(Action::Message("Again".into()), &now);
    assert!(!shown(&bench, &changes).can_commit);
    bench.finish(&mut changes);
    assert_eq!(
        shown(&bench, &changes).message,
        "Again",
        "what was typed meanwhile stays"
    );
}

#[test]
fn a_commit_that_fails_loses_nothing() {
    let (mut bench, mut changes) = open(World::studio());
    let failure = Failure::new(
        Code::Failed,
        "The disk is full.\nFree some space and try again.",
    );
    let any = Call::Commit {
        message: String::new(),
        changes: Vec::new(),
    };
    bench.world.refuse.push((any, failure));
    act(&mut bench, &mut changes, Action::Message("Studio".into()));
    act(&mut bench, &mut changes, Action::Commit);
    let alert = changes.alert().expect("bad news");
    assert_eq!(
        (alert.title.as_str(), alert.text.as_str()),
        ("Commit", "The disk is full.")
    );
    assert_eq!(alert.more, "Free some space and try again.");
    act(&mut bench, &mut changes, Action::Choose(Choice::Nothing));
    let shown = shown(&bench, &changes);
    assert_eq!(
        (
            shown.message.as_str(),
            shown.changes.len(),
            shown.can_commit
        ),
        ("Studio", 3, true)
    );
}

#[test]
fn an_edit_during_a_status_call_isnt_missed() {
    let (mut bench, mut changes) = open(World::new());
    bench.say(Signal::Status, &mut changes);
    let (ticket, _) = bench.held.remove(0);
    let old = bench.world.answer(&Call::Status);
    bench
        .world
        .edit_all(|setup| setup.software.apps.push("gimp".into()));
    bench.world.signals.clear();
    bench.say(Signal::Status, &mut changes);
    bench.reply(ticket, old, &mut changes);
    assert!(shown(&bench, &changes).changes.is_empty());
    bench.finish(&mut changes);
    assert_eq!(texts(&shown(&bench, &changes).changes), ["GIMP installed"]);
}

// Not active yet.

#[test]
fn a_build_goes_from_waiting_to_active() {
    let mut world = World::studio();
    world.remote.clear();
    world.wait_for("software.apps.steam", PendingState::Waiting);
    let (mut bench, mut changes) = open(world);
    let row = |bench: &Bench, changes: &Changes| shown(bench, changes).waiting[0].clone();
    assert_eq!(row(&bench, &changes).state, "Not built yet");
    assert_eq!(row(&bench, &changes).buttons[0].id, "changes.build");

    let asks = changes.act(Action::Build, &bench.world.now);
    bench.take(asks);
    bench.quiet(&mut changes);
    bench.world.step();
    bench.quiet(&mut changes);
    let building = row(&bench, &changes);
    assert_eq!(
        (building.state.as_str(), building.percent),
        ("Building", Some(50))
    );
    assert!(building.buttons.is_empty());

    bench.finish(&mut changes);
    assert_eq!(row(&bench, &changes).state, "Built");
    act(&mut bench, &mut changes, Action::Activate);
    assert!(shown(&bench, &changes).waiting.is_empty());
    assert!(
        bench
            .calls
            .contains(&Call::Activate("sha256-studio".into())),
        "a snapshot, never a name"
    );
}

#[test]
fn several_changes_have_one_button() {
    let mut world = World::studio();
    world.edit_all(|setup| setup.software.apps.push("bleachbit".into()));
    world.wait_for("software.apps.bleachbit", PendingState::Built);
    let (bench, changes) = open(world);
    let waiting = shown(&bench, &changes).waiting;
    let buttons: Vec<usize> = waiting.iter().map(|row| row.buttons.len()).collect();
    assert_eq!(buttons, [1, 0], "where it shows, however long the list is");
    assert_eq!(waiting[1].app.as_deref(), Some("bleachbit"));
}

/// `Krita: Downloading 50`, with the buttons behind it.
fn rows(bench: &Bench, changes: &Changes) -> Vec<String> {
    let row = |row: &Waiting| {
        let percent = row.percent.map(|percent| format!(" {percent}"));
        let labels = row
            .buttons
            .iter()
            .map(|button| format!(" [{}]", button.label));
        let text = row.error.as_ref().unwrap_or(&row.state);
        let buttons: String = labels.collect();
        format!(
            "{}: {text}{}{buttons}",
            row.name,
            percent.unwrap_or_default()
        )
    };
    shown(bench, changes).waiting.iter().map(row).collect()
}

#[test]
fn an_app_of_the_set_is_on_its_way_by_itself() {
    let mut world = World::studio();
    world.remote.clear();
    world.edit_all(|setup| setup.software.apps.retain(|app| app != "firefox"));
    world.wait_for("software.apps.blender", PendingState::Building);
    world.wait_for("software.apps.firefox", PendingState::Building);
    let mut bench = Bench::new(world);
    let (mut changes, asks) = Changes::start(Saved::default());
    bench.take(asks);
    bench.quiet(&mut changes);
    // One job after the other, so that each row has only its own.
    bench.world.step();
    bench.quiet(&mut changes);
    assert_eq!(
        rows(&bench, &changes),
        [
            "Steam: Built [Activate]",
            "Blender: Downloading 50",
            "Firefox: Being removed 0"
        ]
    );
    bench.world.step();
    bench.quiet(&mut changes);
    assert_eq!(
        rows(&bench, &changes),
        ["Steam: Built [Activate]", "Firefox: Being removed 0"]
    );
    // What was built goes on without waiting for them, and they without waiting for that.
    let asks = changes.act(Action::Activate, &bench.world.now);
    bench.take(asks);
    bench.quiet(&mut changes);
    assert_eq!(
        rows(&bench, &changes),
        ["Steam: Activating 0", "Firefox: Being removed 0"]
    );
    bench.finish(&mut changes);
    assert_eq!(rows(&bench, &changes), [""; 0]);
    assert_eq!(count_of(&bench, |call| *call == Call::Build), 0);
}

#[test]
fn an_app_that_cant_be_had_is_tried_again_beside_a_build() {
    let mut world = World::studio();
    world.remote.clear();
    let error = "The download broke off. Nothing has changed, and what has arrived is kept.";
    world.breaks = Some((error.into(), String::new()));
    world.wait_for("software.apps.blender", PendingState::Building);
    let (mut bench, mut changes) = open(world);
    let failed = format!("Blender: {error} [Undo] [Retry]");
    assert_eq!(
        rows(&bench, &changes),
        ["Steam: Built [Activate]".to_owned(), failed.clone()]
    );

    // Something is built. That takes long, and has nothing to do with it.
    bench
        .world
        .wait_for("software.apps.steam", PendingState::Building);
    bench.world.signals.push_back(Signal::Status);
    bench.quiet(&mut changes);
    assert_eq!(rows(&bench, &changes)[0], failed);
    assert_eq!(rows(&bench, &changes)[1], "Steam: Building");

    let asks = changes.act(Action::Build, &bench.world.now);
    assert!(changes.act(Action::Build, &bench.world.now).is_empty());
    let trying = rows(&bench, &changes);
    assert_eq!(trying[0], "Blender: Downloading", "at once");
    bench.world.breaks = Some((error.into(), String::new()));
    bench.take(asks);
    bench.quiet(&mut changes);
    assert_eq!(rows(&bench, &changes)[0], "Blender: Downloading 0");
    // It fails once more, while the build that began with the same click goes on.
    (0..2).for_each(|_| assert!(bench.world.step()));
    bench.quiet(&mut changes);
    assert!(!bench.world.is_idle());
    assert_eq!(rows(&bench, &changes)[0], failed);
}

/// **Retry** for an app is a job of the same kind as a build, and it goes on for as long as the download does.
#[test]
fn a_job_that_waits_for_an_app_is_no_build_of_the_system() {
    let mut world = World::studio();
    world.remote.clear();
    world.pending.clear();
    world.wait_for("software.apps.blender", PendingState::Waiting);
    let (mut bench, mut changes) = open(world);
    let asks = changes.act(Action::Build, &bench.world.now);
    bench.take(asks);
    bench.quiet(&mut changes);
    bench.world.step();
    bench.quiet(&mut changes);
    assert_eq!(rows(&bench, &changes), ["Blender: Downloading 50"]);

    // Something comes along that nobody has built.
    let others = World::studio().pending;
    let steam = |state| Pending {
        state,
        snapshot: None,
        error: (state == PendingState::Failed).then(|| "Steam is broken.".into()),
        ..others[0].clone()
    };
    for (state, row) in [
        (PendingState::Waiting, "Steam: Not built yet [Build]"),
        (
            PendingState::Failed,
            "Steam: Steam is broken. [Undo] [Retry]",
        ),
    ] {
        bench.world.pending.truncate(1);
        bench.world.pending.push(steam(state));
        bench.say(Signal::Status, &mut changes);
        bench.quiet(&mut changes);
        assert_eq!(rows(&bench, &changes), ["Blender: Downloading 50", row]);
    }
    // That button does something, too.
    let builds = count_of(&bench, |call| *call == Call::Build);
    let asks = changes.act(Action::Build, &bench.world.now);
    assert_eq!(rows(&bench, &changes)[1], "Steam: Waiting", "at once");
    bench.take(asks);
    bench.quiet(&mut changes);
    assert_eq!(count_of(&bench, |call| *call == Call::Build), builds + 1);
    assert!(rows(&bench, &changes)[1].starts_with("Steam: Building"));
}

#[test]
fn an_app_that_comes_with_the_next_system_isnt_built() {
    let mut world = World::studio();
    world.remote.clear();
    world.wait_for("software.apps.blender", PendingState::Waiting);
    world.pending[1].snapshot = world.pending[0].snapshot.clone();
    let (bench, changes) = open(world);
    assert_eq!(
        rows(&bench, &changes),
        ["Steam: Built [Activate]", "Blender: Waiting"]
    );
}

#[test]
fn what_went_wrong_with_a_build_is_said_once() {
    for code in ["not-reachable", "disk-full", "unavailable", "build-failed"] {
        let mut world = World::studio();
        world.remote.clear();
        world.pending.clear();
        world.wait_for("software.apps.blender", PendingState::Waiting);
        let (mut bench, mut changes) = open(world);
        let asks = changes.act(Action::Build, &bench.world.now);
        bench.take(asks);
        bench.quiet(&mut changes);
        let error = "The download broke off.";
        let jobs = bench.world.jobs.values_mut();
        for job in jobs.filter(|job| job.kind == "build") {
            job.state = JobState::Failed;
            (job.code, job.error) = (Some(code.into()), Some(error.into()));
            let signal = Signal::Job(Box::new(job.clone()));
            bench.world.signals.push_back(signal);
        }
        bench.quiet(&mut changes);
        assert_eq!(changes.alert(), None, "{code}");
    }

    // One that is refused shows nowhere else.
    let mut world = World::studio();
    world.pending[0].state = PendingState::Waiting;
    let (mut bench, mut changes) = open(world);
    let asks = changes.act(Action::Build, &bench.world.now);
    let refused = Failure::new(Code::Failed, "Your profile has problems.");
    bench.take(asks);
    let (ticket, _) = bench.held.remove(0);
    bench.reply(ticket, Err(refused), &mut changes);
    bench.quiet(&mut changes);
    assert!(changes.alert().is_some());
}

#[test]
fn an_app_that_nobody_works_on_waits_for_a_click() {
    let mut world = World::studio();
    world.remote.clear();
    world.pending.clear();
    world.wait_for("software.apps.blender", PendingState::Waiting);
    let (mut bench, mut changes) = open(world);
    assert_eq!(rows(&bench, &changes), ["Blender: Waiting [Build]"]);
    act(&mut bench, &mut changes, Action::Build);
    assert_eq!(rows(&bench, &changes), [""; 0]);
}

#[test]
fn a_failed_build_says_why_and_offers_retry_and_undo() {
    let mut world = World::studio();
    world.breaks = Some((
        "Steam needs more space on the disk.".into(),
        "error: no space left\n".into(),
    ));
    let (mut bench, mut changes) = open(world);
    act(&mut bench, &mut changes, Action::Build);
    let row = shown(&bench, &changes).waiting[0].clone();
    assert_eq!(
        row.error.as_deref(),
        Some("Steam needs more space on the disk.")
    );
    assert_eq!(row.tone, Tone::Bad);
    assert_eq!(
        changes.alert(),
        None,
        "it stands next to the change already"
    );
    let labels: Vec<&str> = row.buttons.iter().map(|button| button.label).collect();
    assert_eq!(labels, ["Show details", "Undo", "Retry"]);
    act(&mut bench, &mut changes, row.buttons[0].action.clone());
    let details = (
        "Steam installed".to_owned(),
        "error: no space left".to_owned(),
    );
    assert_eq!(changes.details_shown(), Some(details));
    assert_eq!(changes.windows(), [Window::Main, Window::Details]);

    act(&mut bench, &mut changes, Action::Build);
    assert_eq!(shown(&bench, &changes).waiting[0].state, "Built");
    assert_eq!(
        changes.windows(),
        [Window::Main],
        "the old failure is no news any more"
    );
}

#[test]
fn undo_takes_the_change_out_of_the_profile() {
    let mut world = World::studio();
    world.pending.clear();
    world.breaks = Some(("There is no such app.".into(), String::new()));
    world.wait_for("software.apps.blender", PendingState::Building);
    let (mut bench, mut changes) = open(world);
    let row = shown(&bench, &changes).waiting[0].clone();
    assert_eq!(row.buttons[0].label, "Undo", "there are no details to show");
    act(&mut bench, &mut changes, row.buttons[0].action.clone());
    let shown = shown(&bench, &changes);
    assert!(shown.waiting.is_empty());
    assert_eq!(
        texts(&shown.changes),
        ["Super + B opens Blender", "Wallpaper: harbor.jpg"]
    );
}

#[test]
fn discard_waits_for_fresh_status_and_only_undoes_confirmed_changes() {
    for replaced in [false, true] {
        let (mut bench, mut changes) = open(World::studio());
        let id = changes.uncommitted()[0].id.clone();
        act(&mut bench, &mut changes, Action::Discard(vec![id.clone()]));

        // The check for new versions ends and announces a change during the first read.
        bench.say(Signal::Status, &mut changes);
        bench.say(Signal::Status, &mut changes);
        bench.answer(0, &mut changes);
        assert!(!changes.can_discard());
        let choice = changes.alert().unwrap().choice("alert.discard").unwrap();
        bench.take(changes.act(Action::Choose(choice), &bench.world.now));
        assert_eq!(count_of(&bench, |call| matches!(call, Call::Undo(_))), 0);

        let (ticket, call) = bench.held.remove(0);
        assert_eq!(call, Call::Status);
        let mut status = bench.world.status();
        if replaced {
            // Another edit of the same setting can have the same ID.
            status.uncommitted[0].difference.text = "A different edit".into();
        }
        bench.reply(ticket, Ok(Reply::Status(Box::new(status))), &mut changes);
        bench.finish(&mut changes);
        let undos = count_of(&bench, |call| matches!(call, Call::Undo(_)));
        assert_eq!(undos, usize::from(!replaced));
        assert_eq!(bench.calls.contains(&Call::Undo(id)), !replaced);
    }
}

#[test]
fn discarding_builds_only_what_it_causes_itself() {
    let discard = |bench: &mut Bench, changes: &mut Changes, app: &str| {
        let key = format!("software.apps.{app}");
        let mut all = changes.uncommitted().iter();
        let change = all.find(|change| change.difference.key == key);
        let id = change.unwrap().id.clone();
        act(bench, changes, Action::Discard(vec![id]));
        let question = changes.alert().unwrap().buttons[0].choice.clone();
        act(bench, changes, Action::Choose(question));
    };
    // It is active, so it has to go from the system, too.
    let studio = || {
        let mut world = World::studio();
        world.pending.clear();
        world.edit_all(|setup| setup.software.apps.push("steam".into()));
        world
    };
    let (mut bench, mut changes) = open(studio());
    discard(&mut bench, &mut changes, "steam");
    assert_eq!(count_of(&bench, |call| *call == Call::Build), 1);

    // An app of the set goes by itself.
    let (mut bench, mut changes) = open(studio());
    discard(&mut bench, &mut changes, "blender");
    assert_eq!(count_of(&bench, |call| *call == Call::Build), 0);
    assert!(shown(&bench, &changes).waiting.is_empty());

    // Another one that waits has a reason, and is none to build nothing.
    let mut world = studio();
    world.wait_for("software.apps.blender", PendingState::Waiting);
    let (mut bench, mut changes) = open(world);
    discard(&mut bench, &mut changes, "steam");
    assert_eq!(count_of(&bench, |call| *call == Call::Build), 1);

    // Something else waits, and nobody has asked for that yet.
    let mut world = studio();
    world.edit_all(|setup| setup.system.kernel = doma_profile::Kernel::Latest);
    world.wait_for("system.kernel", PendingState::Waiting);
    let (mut bench, mut changes) = open(world);
    discard(&mut bench, &mut changes, "steam");
    assert_eq!(count_of(&bench, |call| *call == Call::Build), 0);
}

#[test]
fn a_kernel_waits_for_a_restart_and_nothing_is_lost_on_the_way() {
    let mut world = World::new();
    world.edit_all(|setup| setup.system.kernel = doma_profile::Kernel::Latest);
    world.wait_for("system.kernel", PendingState::Built);
    world.at_risk = vec!["~/Scratch".into()];
    let (mut bench, mut changes) = open(world);
    assert_eq!(
        shown(&bench, &changes).waiting[0].note.as_deref(),
        Some("It needs a restart, because the kernel is new.")
    );
    act(&mut bench, &mut changes, Action::Activate);
    assert_eq!(
        changes.alert().map(|alert| alert.title.as_str()),
        Some("Restart")
    );
    let row = shown(&bench, &changes).waiting[0].clone();
    assert_eq!(
        (row.state.as_str(), row.buttons[0].id.as_str()),
        ("Starts after a restart", "changes.restart")
    );

    // What would be erased stands in the same question.
    assert_eq!(
        changes.alert().map(|alert| alert.more.as_str()),
        Some("Scratch is temporary and will be erased.")
    );
    assert!(
        bench.world.session.is_empty(),
        "not before the owner has seen the list"
    );
    act(&mut bench, &mut changes, Action::Choose(Choice::Restart));
    assert_eq!(bench.world.session, [Call::Restart { anyway: false }]);
}

// Not pushed.

fn committed() -> (Bench, Changes) {
    let mut world = World::studio();
    world.remote.clear();
    let (mut bench, mut changes) = open(world);
    act(
        &mut bench,
        &mut changes,
        Action::Message("Set up my animation studio".into()),
    );
    act(&mut bench, &mut changes, Action::Commit);
    (bench, changes)
}

#[test]
fn a_push_says_how_it_goes() {
    let (mut bench, mut changes) = committed();
    assert_eq!(
        shown(&bench, &changes).not_pushed.text,
        "Set up my animation studio"
    );
    let asks = changes.act(Action::Push, &bench.world.now);
    bench.take(asks);
    bench.quiet(&mut changes);
    let line = shown(&bench, &changes).not_pushed;
    assert_eq!((line.button.as_str(), line.enabled), ("Pushing", false));
    bench.finish(&mut changes);
    assert_eq!(shown(&bench, &changes).not_pushed.text, "Pushed just now.");
}

#[test]
fn a_push_from_somewhere_else_shows_too() {
    let (mut bench, mut changes) = committed();
    let _ = bench.world.answer(&Call::Push);
    bench.quiet(&mut changes);
    assert_eq!(shown(&bench, &changes).not_pushed.button, "Pushing");
    bench.finish(&mut changes);
    assert_eq!(shown(&bench, &changes).not_pushed.button, "Push");
}

#[test]
fn the_others_come_first() {
    // Nobody has looked since thinkpad pushed, so only the push finds out.
    let (mut bench, mut changes) = committed();
    bench.world.news();
    act(&mut bench, &mut changes, Action::Push);
    let alert = changes.alert().expect("a question").clone();
    assert_eq!(
        alert.text,
        "Your repository has versions that this computer doesn't have."
    );
    act(&mut bench, &mut changes, Action::Choose(Choice::Nothing));
    act(&mut bench, &mut changes, Action::Push);
    let alert = changes.alert().expect("a question");
    assert_eq!(alert.text, "thinkpad pushed 2 versions first.");
    assert_eq!(alert.more, "Get them, then push yours on top.");
    assert_eq!(
        count_of(&bench, |call| *call == Call::Push),
        1,
        "the second time it is known"
    );
    act(&mut bench, &mut changes, Action::Choose(Choice::GetChanges));
    assert_eq!(changes.windows(), [Window::Main, Window::Merge]);
}

#[test]
fn strangers_are_mentioned_before_the_first_push() {
    let (mut bench, mut changes) = committed();
    bench.world.open_to_strangers = true;
    act(&mut bench, &mut changes, Action::Push);
    assert_eq!(
        changes.alert().map(|a| a.text.as_str()),
        Some("Strangers can read this repository.")
    );
    assert_eq!(count_of(&bench, |call| *call == Call::Push), 0);
    act(&mut bench, &mut changes, Action::Choose(Choice::PushAnyway));
    assert_eq!(shown(&bench, &changes).not_pushed.text, "Pushed just now.");
    // The owner has the last word, and is asked once.
    assert_eq!(
        changes.saved().checked.as_deref(),
        Some("git@example.org:ana/doma.git")
    );
}

#[test]
fn without_a_repository_settings_is_one_click_away() {
    let mut world = World::studio();
    world.remote.clear();
    world.edit_all(|setup| setup.git.private = None);
    let (mut bench, mut changes) = open(world);
    assert_eq!(count_of(&bench, |call| *call == Call::Look), 0);
    assert_eq!(
        shown(&bench, &changes).new.text,
        "There is no repository yet"
    );
    act(&mut bench, &mut changes, Action::GetChanges);
    assert_eq!(
        changes.alert().map(|a| a.text.as_str()),
        Some("There is no repository yet.")
    );
    act(
        &mut bench,
        &mut changes,
        Action::Choose(Choice::GitSettings),
    );
    assert_eq!(
        bench.world.session,
        [Call::OpenApp("settings", vec!["doma:settings/git".into()])]
    );
}

// New from the repository. The profile here holds two computers, so it says which one it was.

#[test]
fn getting_changes_asks_and_takes_the_answers() {
    let (mut bench, mut changes) = open(World::studio());
    act(&mut bench, &mut changes, Action::GetChanges);
    let merge = changes.merge_shown().expect("the questions");
    assert_eq!(
        merge.text,
        "2 versions from thinkpad would change this on desktop:"
    );
    let coming: Vec<&str> = merge.changes.iter().map(|one| one.text.as_str()).collect();
    assert_eq!(
        coming,
        ["Thunderbird installed", "Super + M opens Thunderbird"]
    );
    assert_eq!(
        merge.questions[0].title,
        "Changed here and in your repository: night light"
    );
    let sides: Vec<_> = merge.questions[0]
        .sides
        .iter()
        .map(|s| {
            (
                s.control.as_str(),
                s.text.as_str(),
                s.from.as_str(),
                s.picked,
            )
        })
        .collect();
    assert_eq!(
        sides,
        [
            ("merge.mine", "Warm", "desktop", true),
            ("merge.theirs", "Warmer", "thinkpad", false)
        ]
    );
    assert_eq!(merge.note, "Your own changes stay.");
    assert!(merge.can_take);

    act(
        &mut bench,
        &mut changes,
        Action::Pick("night".into(), "there".into()),
    );
    act(&mut bench, &mut changes, Action::Take);
    assert_eq!(changes.windows(), [Window::Main]);
    assert_eq!(bench.world.work.common.night_light.warmth, 2700);
    let shown = shown(&bench, &changes);
    assert_eq!(shown.new.text, "Checked just now");
    // Thunderbird has come by itself.
    assert_eq!(rows(&bench, &changes), ["Steam: Built [Activate]"]);
    assert_eq!(
        shown.changes.len(),
        3,
        "the owner's own changes are still there"
    );
}

/// Whoever takes them agrees to all of it.
#[test]
fn what_could_do_harm_comes_first_when_changes_arrive() {
    let one = |text: &str, sensitive| Difference {
        key: "in-firefox.sites".into(),
        text: text.into(),
        activation: Activation::Immediate,
        sensitive,
        computers: Vec::new(),
    };
    let merge = Merge {
        incoming: Some(Incoming {
            versions: Vec::new(),
            differences: vec![
                one("Firefox: 3 websites", false),
                one("Firefox: a@b\u{a0}\u{a0}\u{a0} added", true),
            ],
            questions: vec![Question {
                id: "bar".into(),
                about: "Firefox: toolbar".into(),
                here: "The one on this computer".into(),
                there: "The one from thinkpad".into(),
                from: "thinkpad".into(),
            }],
        }),
        ..Merge::default()
    };
    let changes = Changes {
        merge: Some(merge),
        ..Changes::default()
    };
    let merge = changes.merge_shown().expect("the changes");
    let coming: Vec<&str> = merge.changes.iter().map(|one| one.text.as_str()).collect();
    assert_eq!(coming, ["Firefox: a@b added", "Firefox: 3 websites"]);
    assert_eq!(
        merge.questions[0].title,
        "Changed here and in your repository: Firefox: toolbar"
    );
}

/// No version has the file, so there is nothing that Firefox could go back to.
#[test]
fn discarding_all_of_firefox_says_what_it_does() {
    let (bench, mut changes) = open(World::studio());
    let status = changes.status.as_mut().expect("a status");
    let first = &mut status.uncommitted[0];
    first.difference.key = "in-firefox.first-settings".into();
    let id = first.id.clone();
    changes.act(Action::Discard(vec![id]), &bench.world.now);
    let alert = changes.alert().expect("a question");
    assert!(
        alert.more.starts_with("Firefox keeps it,"),
        "{}",
        alert.more
    );
}

#[test]
fn what_there_is_to_say_about_firefox_stands_beside_everything_else() {
    let mut world = World::studio();
    let waits = "Firefox is open. It takes what has changed in your profile once you close it.";
    world.notice = Some("Something else.".into());
    world.firefox = vec![waits.into()];
    let (bench, changes) = open(world);
    let shown = shown(&bench, &changes);
    assert_eq!(shown.firefox, [waits]);
    assert_eq!(shown.notice, Some(("Something else.".into(), false)));
    assert_eq!(
        (changes.there().strips, changes.there().more_sentences),
        (2, 0)
    );

    let mut world = World::studio();
    world.firefox = (0..200)
        .map(|at| format!("Line {at} doesn't count."))
        .collect();
    let (bench, changes) = open(world);
    let said = self::shown(&bench, &changes).firefox;
    assert_eq!(said.len(), 4);
    assert_eq!(said[3], "There are 197 more things like this.");
}

#[test]
fn clicking_get_changes_shows_what_is_found() {
    let (mut bench, mut changes) = open(World::new());
    act(&mut bench, &mut changes, Action::GetChanges);
    assert_eq!(changes.windows(), [Window::Main], "nothing was found");
    bench.world.news();
    act(&mut bench, &mut changes, Action::GetChanges);
    assert_eq!(changes.windows(), [Window::Main, Window::Merge]);
}

#[test]
fn an_unreachable_repository_is_explained_and_stops_nothing() {
    let mut world = World::studio();
    (world.found, world.looked) = (false, Some("2026-12-24T13:45:00+01:00".into()));
    world.refuse.push((
        Call::Look,
        Failure::new(Code::Failed, "Doma can't reach example.org."),
    ));
    let (bench, mut changes) = open(world);
    let line = shown(&bench, &changes).new;
    assert_eq!(
        (line.text.as_str(), line.tone),
        ("Doma can't reach example.org.", Tone::Bad)
    );
    assert!(line.enabled);
    changes.act(Action::Message("Studio".into()), &bench.world.now);
    assert!(shown(&bench, &changes).can_commit);
}

#[test]
fn a_question_that_appears_late_is_asked() {
    let (mut bench, mut changes) = open(World::studio());
    let question = bench.world.questions.pop().expect("a question");
    act(&mut bench, &mut changes, Action::GetChanges);
    assert!(
        changes
            .merge_shown()
            .is_some_and(|merge| merge.questions.is_empty())
    );
    bench.world.questions.push(question);
    act(&mut bench, &mut changes, Action::Take);
    let merge = changes.merge_shown().expect("still open");
    assert_eq!(merge.questions.len(), 1);
    assert_eq!(merge.tone, Tone::Bad);
    act(&mut bench, &mut changes, Action::Take);
    assert_eq!(changes.windows(), [Window::Main]);
}

#[test]
fn closing_the_questions_changes_nothing() {
    let (mut bench, mut changes) = open(World::studio());
    let before = bench.world.work.clone();
    act(&mut bench, &mut changes, Action::GetChanges);
    act(&mut bench, &mut changes, Action::Close(Window::Merge));
    assert_eq!(bench.world.work, before);

    // While it is under way, closing stops it.
    act(&mut bench, &mut changes, Action::GetChanges);
    let asks = changes.act(Action::Take, &bench.world.now);
    bench.take(asks);
    bench.quiet(&mut changes);
    let merge = changes.merge_shown().expect("open");
    assert_eq!(
        (merge.note.as_str(), merge.can_take),
        ("Getting the changes", false)
    );
    act(&mut bench, &mut changes, Action::Close(Window::Merge));
    assert_eq!(bench.world.work, before);
    assert_eq!(
        changes.alert(),
        None,
        "the owner stopped it, so that is no news"
    );
}

#[test]
fn files_can_both_stay_and_settings_cant() {
    let mut world = World::studio();
    let ask = |id: &str, about: &str, there: &str| doma_bus::types::Question {
        id: id.into(),
        about: about.into(),
        here: "The one on this computer".into(),
        there: there.into(),
        from: "thinkpad".into(),
    };
    world.questions = vec![
        ask("a", "Wallpaper", "The one from thinkpad"),
        ask("b", "~/notes.txt", "The one from thinkpad"),
        ask("c", "~/gone.txt", "Removed"),
    ];
    let (mut bench, mut changes) = open(world);
    act(&mut bench, &mut changes, Action::GetChanges);
    let questions = changes.merge_shown().expect("open").questions;
    let sides: Vec<usize> = questions
        .iter()
        .map(|question| question.sides.len())
        .collect();
    assert_eq!(sides, [2, 3, 2]);
    assert_eq!(
        questions[0].title,
        "Changed here and in your repository: the wallpaper"
    );
    assert_eq!(
        questions[1].title,
        "Changed here and in your repository: ~/notes.txt"
    );
    let said: Vec<(&str, &str)> = questions[2]
        .sides
        .iter()
        .map(|side| (side.text.as_str(), side.from.as_str()))
        .collect();
    assert_eq!(
        said,
        [("The one on this computer", ""), ("Removed", "thinkpad")],
        "no computer is named twice"
    );
    assert_eq!(questions[1].sides[2].control, "merge.both.2");
    let controls: BTreeSet<String> = questions
        .iter()
        .flat_map(|q| q.sides.iter().map(|s| s.control.clone()))
        .collect();
    assert_eq!(controls.len(), 7, "every control has a name of its own");
}

#[test]
fn a_version_with_nothing_but_questions_isnt_called_nothing() {
    let mut world = World::studio();
    // thinkpad changed night light, and so did this computer.
    let mut theirs = world.versions[0].setups.clone();
    theirs.common.night_light.warmth = 2700;
    world.remote.truncate(1);
    world.remote[0].setups = theirs;
    let (mut bench, mut changes) = open(world);
    act(&mut bench, &mut changes, Action::GetChanges);
    let merge = changes.merge_shown().expect("the question");
    assert_eq!((merge.changes.len(), merge.questions.len()), (0, 1));
    assert_eq!(
        merge.text,
        "1 version from thinkpad changes only what desktop has changed, too."
    );
}

// A visit.

fn visiting() -> (Bench, Changes) {
    let mut world = World::studio();
    let there = world.versions[1].version.id.clone();
    let _ = world.answer(&Call::Visit(there));
    while world.step() {}
    open(world)
}

#[test]
fn a_visit_shows_here_too_and_ends_here() {
    let (mut bench, mut changes) = visiting();
    let now = shown(&bench, &changes);
    assert_eq!(
        now.visit,
        Some(VisitBar {
            title: "Firefox and printing".into(),
            enabled: true
        })
    );
    changes.act(Action::Message("Studio".into()), &bench.world.now);
    assert!(!shown(&bench, &changes).can_commit);
    act(&mut bench, &mut changes, Action::Return);
    let now = shown(&bench, &changes);
    assert_eq!(now.visit, None);
    assert_eq!(now.changes.len(), 3, "what was uncommitted is back");
}

#[test]
fn a_version_can_be_kept_from_here() {
    let (mut bench, mut changes) = visiting();
    act(&mut bench, &mut changes, Action::KeepVersion);
    let shown = shown(&bench, &changes);
    assert_eq!(shown.visit, None);
    assert_eq!(shown.not_pushed.text, "Back to \"Firefox and printing\"");
}

#[test]
fn on_a_visit_getting_changes_returns_first() {
    let (mut bench, mut changes) = visiting();
    act(&mut bench, &mut changes, Action::GetChanges);
    let alert = changes.alert().expect("a question");
    assert_eq!(
        alert.text,
        "You are looking at an earlier version, “Firefox and printing”."
    );
    act(&mut bench, &mut changes, Action::Choose(Choice::Return));
    assert_eq!(
        changes.windows(),
        [Window::Main, Window::Merge],
        "and goes on by itself"
    );
}

// Show diff.

#[test]
fn the_diff_shows_what_would_be_committed() {
    let (mut bench, mut changes) = open(World::studio());
    act(&mut bench, &mut changes, Action::ShowDiff);
    let diff = changes.diff_shown().expect("open");
    assert_eq!(diff.footer, "3 changes since “Warmer evenings”");
    assert_eq!(
        diff::names(&diff.diff),
        ["doma.toml", "hosts/desktop/doma.toml"]
    );

    let blender = shown(&bench, &changes).changes[0].id.clone();
    act(&mut bench, &mut changes, Action::Tick(blender));
    let diff = changes.diff_shown().expect("open");
    assert_eq!(
        (diff.footer.as_str(), diff::names(&diff.diff).len()),
        ("2 of 3 changes since “Warmer evenings”", 1)
    );

    // It follows the list.
    act(&mut bench, &mut changes, Action::Message("Keys".into()));
    act(&mut bench, &mut changes, Action::Commit);
    assert_eq!(
        changes.diff_shown().expect("open").footer,
        "1 change since “Keys”"
    );
}

#[test]
fn an_empty_diff_says_so() {
    let (mut bench, mut changes) = open(World::new());
    act(&mut bench, &mut changes, Action::ShowDiff);
    let diff = changes.diff_shown().expect("open");
    assert_eq!(diff.empty, "Nothing to show. Everything is committed.");
    assert_eq!(diff.footer, "Same as “Warmer evenings”");
}

// When the service is away.

#[test]
fn it_survives_a_service_that_vanishes() {
    let (mut bench, mut changes) = open(World::studio());
    act(&mut bench, &mut changes, Action::Message("Studio".into()));
    let asks = changes.act(Action::Commit, &bench.world.now);
    bench.take(asks);
    bench.held.clear();
    bench.say(Signal::Gone, &mut changes);
    let now = shown(&bench, &changes);
    assert_eq!(
        now.notice,
        Some(("Doma can't reach your profile right now.".into(), true))
    );
    assert_eq!(
        (now.changes.len(), now.message.as_str()),
        (3, "Studio"),
        "what was there stays"
    );
    assert!(!now.can_commit && !now.new.enabled && !now.can_show_diff);
    assert!(now.waiting.iter().all(|row| row.buttons.is_empty()));
    assert_eq!(changes.alert(), None, "one message is enough");
    assert!(bench.held.is_empty(), "it doesn't keep knocking");

    bench.say(Signal::Here, &mut changes);
    bench.finish(&mut changes);
    let now = shown(&bench, &changes);
    assert_eq!(now.notice, None);
    assert!(now.can_commit);
}

#[test]
fn a_helper_that_is_missing_isnt_the_service() {
    let (mut bench, mut changes) = open(World::studio());
    let missing = "The part of Doma that switches versions isn't running.";
    let refused = Failure::new(crate::service::code_named("unavailable"), missing);
    bench
        .world
        .refuse
        .push((Call::Activate(String::new()), refused));
    act(&mut bench, &mut changes, Action::Activate);
    assert_eq!(
        changes.alert().map(|alert| alert.text.as_str()),
        Some(missing)
    );
    let shown = shown(&bench, &changes);
    assert_eq!(shown.notice, None);
    assert!(shown.new.enabled, "everything else still works");
}

#[test]
fn asking_again_helps() {
    let mut world = World::studio();
    world.refuse.push((
        Call::Status,
        Failure::new(Code::Failed, "Doma can't read your profile."),
    ));
    let mut bench = Bench::new(world);
    let (mut changes, asks) = Changes::start(Saved::default());
    bench.take(asks);
    bench.world.signals.clear();
    bench.answer(0, &mut changes);
    assert_eq!(
        shown(&bench, &changes).notice,
        Some(("Doma can't read your profile.".into(), true))
    );
    act(&mut bench, &mut changes, Action::Again);
    assert_eq!(shown(&bench, &changes).notice, None);
}

#[test]
fn the_profile_has_something_to_say() {
    let mut world = World::studio();
    world.notice = Some("doma.toml:7: unknown key \"wallpapper\".".into());
    let (bench, changes) = open(world);
    assert_eq!(
        shown(&bench, &changes).notice,
        Some(("doma.toml:7: unknown key \"wallpapper\".".into(), false))
    );
}

// Saved state.

#[test]
fn it_comes_back_as_it_was() {
    let (mut bench, mut changes) = open(World::studio());
    act(
        &mut bench,
        &mut changes,
        Action::Message("Set up my".into()),
    );
    let id = shown(&bench, &changes).changes[1].id.clone();
    act(&mut bench, &mut changes, Action::Tick(id));
    act(&mut bench, &mut changes, Action::ShowDiff);
    act(&mut bench, &mut changes, Action::GetChanges);
    act(
        &mut bench,
        &mut changes,
        Action::Pick("night".into(), "there".into()),
    );
    let saved = serde_json::to_value(changes.saved()).expect("JSON");

    let (mut again, asks) = Changes::start(serde_json::from_value(saved).expect("the same"));
    bench.run(asks, &mut again);
    assert_eq!(shown(&bench, &again), shown(&bench, &changes));
    assert_eq!(again.windows(), changes.windows());
    assert_eq!(again.merge_shown(), changes.merge_shown());
    assert_eq!(again.diff_shown(), changes.diff_shown());
}

/// Somebody clicks **Commit** and closes the window, before the version is there.
#[test]
fn the_message_of_a_commit_on_its_way_is_no_draft() {
    let (mut bench, mut changes) = open(World::studio());
    let now = bench.world.now.clone();
    changes.act(Action::Message("Studio ".into()), &now);
    assert_eq!(changes.saved().message, "Studio ");
    let asks = changes.act(Action::Commit, &now);
    assert_eq!(changes.saved().message, "");
    // The next one is a draft again, and so is this one if it couldn't be made.
    changes.act(Action::Message("Harbor".into()), &now);
    assert_eq!(changes.saved().message, "Harbor");
    changes.act(Action::Message("Studio ".into()), &now);
    let [Ask::Call(_, commit)] = &asks[..] else {
        panic!("{asks:?}");
    };
    let failure = Failure::new(Code::Failed, "The disk is full.");
    bench.world.refuse.push((commit.clone(), failure));
    bench.take(asks);
    bench.answer(0, &mut changes);
    assert_eq!(changes.saved().message, "Studio ");
}

#[test]
fn state_from_another_version_is_read_as_far_as_it_goes() {
    let saved: Saved =
        serde_json::from_str(r#"{"message":"Hi","from-the-future":{"a":1}}"#).expect("state");
    assert_eq!(
        saved,
        Saved {
            message: "Hi".into(),
            ..Saved::default()
        }
    );
}

/// Somebody turns Doma Keys off. Programs would look for their keys in files that are gone.
#[test]
fn putting_the_keys_back_comes_before_doma_keys_goes() {
    let mut world = World::studio();
    world.edit_all(|setup| setup.security.doma_keys = false);
    world.wait_for("security.doma-keys", PendingState::Built);
    let (mut bench, mut changes) = open(world);
    act(&mut bench, &mut changes, Action::Activate);
    let alert = changes.alert().expect("it says what is about to happen");
    assert_eq!(alert.text, "This turns Doma Keys off.");
    let activates = |bench: &Bench| {
        let mut calls = bench.calls.iter();
        calls.any(|call| matches!(call, Call::Activate(_)))
    };
    assert!(!activates(&bench));
    act(
        &mut bench,
        &mut changes,
        Action::Choose(Choice::PutKeysBack),
    );
    let opens = Call::OpenApp("keys", vec!["--page=put-back".into()]);
    assert!(bench.calls.contains(&opens));
    assert!(!activates(&bench));
    // Later on, and without a second question.
    act(&mut bench, &mut changes, Action::Activate);
    act(
        &mut bench,
        &mut changes,
        Action::Choose(Choice::WithoutKeys),
    );
    assert!(activates(&bench));
}
