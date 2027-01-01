//! Through real clicks and keys, against services on a bus of their own.

use super::*;
use crate::fake::World;
use crate::fake_bus::Stage;
use crate::service::{Call, Code, Failure};
use doma_bus::types::{Pending, PendingState, Question};
use doma_screens::protocol::Node;

fn open(stage: &Stage) -> Harness<YourChanges> {
    let bus = stage.address().to_owned();
    let mut app = Harness::new(APP, move |start, cx| {
        YourChanges::on(Some(bus.clone()), start, cx)
    });
    app.wait();
    app
}

fn focus(app: &Harness<YourChanges>) -> String {
    fn find(node: &Node) -> Option<String> {
        let own = node.focused.then(|| node.id.clone());
        own.or_else(|| node.children.iter().find_map(find))
    }
    find(&app.tree()).unwrap_or_default()
}

fn windows(app: &Harness<YourChanges>) -> Vec<String> {
    app.windows()
        .iter()
        .map(|window| window.key.clone())
        .collect()
}

/// Presses `Tab` until this control has the keyboard.
fn tab_to(app: &mut Harness<YourChanges>, id: &str) {
    for _ in 0..40 {
        if focus(app) == id {
            return;
        }
        app.press("Tab");
    }
    panic!(
        "{id} can't be reached with Tab, only as far as {}",
        focus(app)
    );
}

/// Where pictures go for somebody to look at them.
fn picture(app: &mut Harness<YourChanges>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = std::path::Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(&file).expect("a picture");
    }
}

#[test]
fn commit_and_push_by_clicking() {
    let mut world = World::studio();
    world.remote.clear();
    let stage = Stage::new(world);
    let mut app = open(&stage);
    app.click("changes.change.wallpaper");
    app.click("changes.message");
    app.type_text("Set up my animation studio");
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
    app.click("changes.commit");
    app.wait_until("the version", |app| {
        app.node("changes.not-pushed").name == "Set up my animation studio"
    });
    app.wait();
    assert!(!app.has("changes.change.app-blender"));
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
    assert!(app.node("changes.commit").disabled);
    app.click("changes.push");
    app.wait_until("the push", |app| {
        app.node("changes.not-pushed").name == "Pushed just now."
    });
    picture(&mut app, "changes-pushed");
    assert_eq!(stage.world.with(|world| world.pushed), 7);
}

#[test]
fn it_looks_like_the_design() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.click("changes.message");
    app.type_text("Set up my animation studio");
    tab_to(&mut app, "changes.show-diff");
    picture(&mut app, "changes");
    app.click("changes.show-diff");
    app.wait();
    assert_eq!(
        app.node("diff.footer").name,
        "3 changes since “Warmer evenings”"
    );
    picture(&mut app, "diff");
    app.close("diff");
    app.click("changes.get-changes");
    app.wait();
    picture(&mut app, "merge");
    app.click("merge.theirs");
    app.click("merge.confirm");
    app.wait_until("the changes", |app| windows(app) == ["main"]);
    app.wait();
    assert_eq!(app.node("changes.new").name, "Checked just now");
    assert_eq!(
        stage
            .world
            .with(|world| world.work.common.night_light.warmth),
        2700
    );
}

#[test]
fn everything_works_by_keyboard() {
    let mut world = World::studio();
    world.remote.clear();
    let stage = Stage::new(world);
    let mut app = open(&stage);
    // In the list, the arrow keys go through the changes, and Space ticks.
    tab_to(&mut app, "changes.changes");
    app.press("End");
    app.press("Space");
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
    assert_eq!(focus(&app), "changes.changes");
    tab_to(&mut app, "changes.message");
    app.type_text("Studio");
    // `Return` in the message commits.
    app.press("Return");
    app.wait_until("the version", |app| {
        app.node("changes.not-pushed").name == "Studio"
    });
    app.wait();
    tab_to(&mut app, "changes.push");
    app.press("Space");
    app.wait_until("the push", |app| {
        app.node("changes.not-pushed").name == "Pushed just now."
    });
    tab_to(&mut app, "changes.show-diff");
    app.press("Return");
    app.wait();
    assert_eq!(windows(&app), ["main", "diff"]);
    app.press("Escape");
    assert_eq!(windows(&app), ["main"]);
}

#[test]
fn a_build_fails_and_works_the_second_time() {
    let mut world = World::studio();
    let log = (0..40)
        .map(|at| format!("building step {at} of a very long log with long lines in it\n"))
        .collect();
    world.breaks = Some((
        "Steam couldn't be built, because the disk is full. Free some space, then try again."
            .into(),
        log,
    ));
    world.wait_for("software.apps.steam", PendingState::Waiting);
    let stage = Stage::new(world);
    let mut app = open(&stage);
    app.click("changes.build");
    app.wait_until("the failure", |app| app.has("changes.retry"));
    app.wait();
    picture(&mut app, "changes-failed");
    app.click("changes.details.software-apps-steam");
    assert_eq!(windows(&app), ["main", "details"]);
    picture(&mut app, "changes-failed-details");
    app.press("Escape");
    assert_eq!(windows(&app), ["main"]);
    app.click("changes.retry");
    app.wait_until("the build", |app| app.has("changes.activate"));
    app.click("changes.activate");
    app.wait_until("the switch", |app| {
        app.node("changes.waiting").name == "Everything is active."
    });
}

#[test]
fn what_needs_a_restart_says_so_before_and_after_the_click() {
    let mut world = World::new();
    world.edit_all(|setup| setup.system.kernel = doma_profile::Kernel::Latest);
    world.wait_for("system.kernel", PendingState::Built);
    let stage = Stage::new(world);
    let mut app = open(&stage);
    assert_eq!(
        app.node("changes.needs-restart").name,
        "It needs a restart, because the kernel is new."
    );
    picture(&mut app, "changes-needs-restart");
    app.click("changes.activate");
    app.wait_until("the switch", |app| app.has("alert.later"));
    picture(&mut app, "alert-restart");
    app.click("alert.later");
    app.wait_until("the restart", |app| app.has("changes.restart"));
    assert!(!app.has("changes.needs-restart"));
    picture(&mut app, "changes-waits");
}

#[test]
fn a_part_that_shows_at_the_next_start_is_there_with_the_restart() {
    let part = |key: &str, text: &str| Pending {
        difference: doma_profile::Difference {
            key: format!("{}{key}", Pending::NEXT_START),
            text: text.into(),
            activation: doma_profile::Activation::Reboot,
            sensitive: false,
            computers: Vec::new(),
        },
        state: PendingState::NeedsRestart,
        snapshot: None,
        error: None,
        log: None,
    };
    let mut world = World::new();
    world.pending = vec![part("screen", "The unlock screen")];
    let stage = Stage::new(world);
    let mut app = open(&stage);
    let state = "changes.state.next-start-screen";
    assert_eq!(app.node(state).name, "Starts after a restart");
    assert!(app.has("changes.restart"));
    picture(&mut app, "changes-next-start");

    let mut world = World::new();
    world.pending = vec![
        part("screen", "The unlock screen"),
        part("microcode", "Microcode of the processor"),
        part("initrd", "What starts the computer"),
    ];
    let stage = Stage::new(world);
    let mut app = open(&stage);
    picture(&mut app, "changes-next-start-all");
}

#[test]
fn a_build_shows_how_far_it_is() {
    let mut world = World::studio();
    world.wait_for("software.apps.steam", PendingState::Waiting);
    let stage = Stage::still(world);
    let mut app = open(&stage);
    app.click("changes.build");
    app.wait_until("the build", |app| {
        app.has("changes.progress.software-apps-steam")
    });
    // The look when the window opened comes first: both halves of it, and then the first half of the build.
    stage
        .world
        .with(|world| (0..3).for_each(|_| assert!(world.step())));
    app.wait_until("half of it", |app| {
        app.has("changes.progress.software-apps-steam")
            && app
                .node("changes.progress.software-apps-steam")
                .value
                .as_deref()
                == Some("50")
    });
    picture(&mut app, "changes-building");
}

#[test]
fn an_app_on_its_way_shows_how_far_it_is_and_then_is_active() {
    let mut world = World::studio();
    world.pending.clear();
    world.wait_for("software.apps.blender", PendingState::Building);
    let stage = Stage::still(world);
    let mut app = open(&stage);
    let (state, bar) = (
        "changes.state.software-apps-blender",
        "changes.progress.software-apps-blender",
    );
    assert_eq!(app.node(state).name, "Downloading");
    assert_eq!(
        app.node("changes.status").name,
        "1 change is not active yet."
    );
    stage.world.with(|world| assert!(world.step()));
    app.wait_until("half of it", |app| {
        app.has(bar) && app.node(bar).value.as_deref() == Some("50")
    });
    assert!(!app.has("changes.activate") && !app.has("changes.build"));
    picture(&mut app, "changes-on-its-way");
    stage.world.with(|world| assert!(world.step()));
    app.wait_until("the app", |app| {
        app.has("changes.waiting") && app.node("changes.waiting").name == "Everything is active."
    });
}

#[test]
fn a_visit_and_its_end() {
    let mut world = World::studio();
    let there = world.versions[1].version.id.clone();
    let _ = world.answer(&Call::Visit(there));
    while world.step() {}
    let stage = Stage::new(world);
    let mut app = open(&stage);
    assert_eq!(
        app.node("changes.visiting").value.as_deref(),
        Some("Firefox and printing")
    );
    picture(&mut app, "changes-visit");
    app.click("changes.return");
    app.wait_until("the return", |app| !app.has("changes.return"));
}

#[test]
fn empty_and_loading_look_right() {
    let stage = Stage::new(World::new());
    let mut app = open(&stage);
    picture(&mut app, "changes-empty");
    assert_eq!(app.node("changes.waiting").name, "Everything is active.");
    app.click("changes.show-diff");
    app.wait();
    picture(&mut app, "diff-empty");

    // Somebody is there and never says a word.
    let folder = tempfile::tempdir().expect("a folder");
    let socket = folder.path().join("bus");
    let _silent = std::os::unix::net::UnixListener::bind(&socket).expect("a socket");
    let address = format!("unix:path={}", socket.display());
    let mut app = Harness::new(APP, move |start, cx| {
        YourChanges::on(Some(address.clone()), start, cx)
    });
    assert_eq!(app.node("changes.nothing").name, "Reading your profile");
    picture(&mut app, "changes-loading");

    // Nobody answers on this bus.
    let bus = crate::fake_bus::TestBus::start();
    let address = bus.address().to_owned();
    let mut app = Harness::new(APP, move |start, cx| {
        YourChanges::on(Some(address.clone()), start, cx)
    });
    app.wait();
    assert!(app.has("changes.notice"));
    picture(&mut app, "changes-gone");
}

#[test]
fn very_much_of_everything_still_fits() {
    let mut world = World::studio();
    world.pushed -= 1;
    let long =
        "a-name-that-somebody-made-much-longer-than-any-window-could-ever-be-wide-".repeat(3);
    for at in 0..300 {
        let app = format!("{long}{at}");
        world.edit_all(|setup| setup.software.apps.push(app.clone()));
        if at < 30 {
            world.wait_for(&format!("software.apps.{app}"), PendingState::Waiting);
        }
    }
    for at in 0..12 {
        world.questions.push(Question {
            id: format!("q{at}"),
            about: format!("~/{long}"),
            here: long.clone(),
            there: long.clone(),
            from: "thinkpad".into(),
        });
    }
    let stage = Stage::new(world);
    let mut app = open(&stage);
    picture(&mut app, "changes-long");
    app.click("changes.push");
    picture(&mut app, "alert-push");
    app.click("alert.get-changes");
    app.wait();
    let (width, height) = app.size_of("merge");
    assert!(width < 500.0 && height < 800.0, "{width} × {height}");
    picture(&mut app, "merge-long");
}

#[test]
fn the_message_survives_a_restart_and_nothing_is_drawn_twice() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.click("changes.message");
    app.type_text("Half a sen");
    app.restart();
    app.wait();
    assert_eq!(
        app.node("changes.message").value.as_deref(),
        Some("Half a sen")
    );
    assert!(app.repaint("main").1 <= 2);
}

#[test]
fn at_rest_nothing_happens() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.pass(std::time::Duration::from_secs(120));
    let before = app.counts();
    app.pass(std::time::Duration::from_secs(3600));
    assert_eq!(app.counts().frames, before.frames);
}

#[test]
fn a_small_window_and_long_words_leave_everything_in_reach() {
    let mut world = World::studio();
    world.versions[1].version.message = "A very long message about everything I changed on that \
        long evening, with darktable, OBS Studio and so on, and nobody will ever read it to the end"
        .into();
    world.wait_for("software.apps.blender", PendingState::Failed);
    let mut another = world.pending[1].clone();
    another.difference.key = "software.apps.krita".into();
    another.difference.text = "Krita installed".into();
    world.pending.push(another);
    world.pending.remove(0);
    for pending in &mut world.pending {
        pending.error =
            Some("This version couldn't be built. The running system is unchanged.".into());
        pending.log = Some("error: builder failed".into());
    }
    let there = world.versions[1].version.id.clone();
    let stage = Stage::new(world);
    let mut app = open(&stage);
    let bottom = |app: &Harness<YourChanges>, id: &str| {
        let place = app.node(id).bounds;
        place.y + place.height
    };
    let inside = |app: &Harness<YourChanges>, height: f32, what: &str| {
        assert!(bottom(app, "changes.push") <= f64::from(height), "{what}");
        assert!(
            bottom(app, "changes.commit") <= app.node("changes.not-pushed").bounds.y,
            "{what}"
        );
        assert!(app.node("changes.changes").bounds.height >= 40.0, "{what}");
    };
    let (_, usual) = app.size_of("main");
    picture(&mut app, "changes-failed");
    inside(&app, usual, "at first");
    let spec = app.windows()[0].min_size;
    app.resize("main", spec.0, spec.1);
    app.settle();
    picture(&mut app, "changes-failed-small");
    inside(&app, spec.1, "small");
    fn named(node: &doma_screens::protocol::Node, name: &str) -> Option<f64> {
        let own = (node.name == name && node.role == "label").then_some(node.bounds.width);
        own.or_else(|| node.children.iter().find_map(|child| named(child, name)))
    }
    let name = named(&app.tree(), "Blender").expect("the name of the app");
    assert!(name >= 45.0, "{name} pixels for a name");

    stage.world.with(|world| {
        let _ = world.answer(&Call::Visit(there));
    });
    app.wait_until("the visit", |app| app.has("changes.visiting"));
    app.wait();
    picture(&mut app, "changes-visit-small");
    inside(&app, spec.1, "small, on a visit");
    app.resize("main", 442.0, usual);
    app.settle();
    picture(&mut app, "changes-visit-long");
    inside(&app, usual, "on a visit");
}

#[test]
fn a_right_click_discards_what_is_selected_after_a_question() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.right_click("changes.change.app-blender");
    picture(&mut app, "discard-menu");
    assert!(app.has("changes.include") && !app.has("changes.discard-all"));
    app.click("changes.discard");
    picture(&mut app, "discard-question");
    assert_eq!(windows(&app), ["main", "alert"]);
    // Nothing has happened yet.
    app.press("Escape");
    assert!(app.has("changes.change.app-blender"));
    app.press("Delete");
    app.click("alert.discard");
    app.wait_until("the end of the change", |app| {
        !app.has("changes.change.app-blender")
    });
    assert!(app.has("changes.change.wallpaper"));
    // What has moved up isn't selected, so the key does nothing now.
    app.press("Delete");
    assert_eq!(windows(&app), ["main"]);
}

#[test]
fn all_changes_go_with_one_question() {
    // Keep the check for new versions from refreshing the list while the question is open.
    let stage = Stage::still(World::studio());
    let mut app = open(&stage);
    // Beside the name it is still about this one change, and not about all of them.
    app.point_at("changes.changes", 0.9, 0.33);
    app.press_button(MouseButton::Right);
    app.release_button(MouseButton::Right);
    assert!(app.has("changes.discard") && !app.has("changes.discard-all"));
    app.press("Escape");
    // On the ground below the rows.
    app.point_at("changes.changes", 0.5, 0.9);
    app.press_button(MouseButton::Right);
    app.release_button(MouseButton::Right);
    app.click("changes.discard-all");
    app.click("alert.discard");
    app.wait_until("the end of all changes", |app| app.has("changes.nothing"));
}

/// Two changes can begin with the same words, and the end says what they do.
#[test]
fn a_change_that_is_cut_off_shows_all_of_it_in_a_tooltip() {
    let tip = |name: &str| {
        let mut world = World::studio();
        world.edit_all(|setup| {
            let wallpaper = setup.appearance.wallpaper.get_or_insert_default();
            wallpaper.file = format!("assets/{name}.jpg");
        });
        let stage = Stage::new(world);
        let mut app = open(&stage);
        let row = app.node("changes.change.wallpaper").bounds;
        app.move_to(row.x + row.width + 60.0, row.y + row.height / 2.0);
        app.pass(std::time::Duration::from_secs(1));
        let tree = app.tree();
        let tip = tree.children.iter().find(|node| node.role == "tooltip");
        tip.map(|node| node.name.clone())
    };
    assert_eq!(tip("harbor"), None);
    let long = "the harbor in the morning, seen from the lighthouse";
    let whole = format!("Wallpaper: {long}.jpg");
    assert_eq!(tip(long), Some(whole));
}

/// The harness looks at each window in its least size, too, so nothing is compared here.
fn show_bad_news(name: &str, shows: &str, change: impl Fn(&mut World)) {
    let mut world = World::studio();
    change(&mut world);
    let stage = Stage::new(world);
    let mut app = open(&stage);
    assert!(app.has(shows), "{name}");
    picture(&mut app, name);
    let (width, height) = app.windows()[0].min_size;
    app.resize("main", width, height);
    app.settle();
    picture(&mut app, &format!("{name}-small"));
}

#[test]
fn long_bad_news_fit_into_a_small_window() {
    let unread = |world: &mut World| {
        let text = "Your profile can't be read, so this session uses the copy from when this version \
            was built. common.toml, line 12: \"warmth\" has to be a number.";
        world.notice = Some(text.into());
    };
    let offline = |world: &mut World| {
        let text = "The Git host can't be reached: Could not resolve hostname github.com: Name or \
            service not known.";
        let failure = Failure::new(Code::Timeout, text);
        world.remote.clear();
        world.refuse.push((Call::Look, failure));
    };
    let failed = |world: &mut World| {
        let text = "This version couldn't be built. The running system is unchanged. ".repeat(5);
        world.pending.clear();
        world.wait_for("software.apps.blender", PendingState::Failed);
        world.pending[0].error = Some(text);
        world.pending[0].log = Some("error: builder failed".into());
    };
    let firefox = |world: &mut World| {
        let sentences = [
            "Firefox is open. It takes what has changed in your profile once you close it.",
            "firefox-settings.\"network.proxy.type\" in firefox.toml doesn't count. It has no such value.",
            "Your profile has other bookmarks than Firefox. Doma doesn't change them there, because one of them would get lost.",
            "Something else.",
            "And more.",
        ];
        world.firefox = sentences.map(String::from).to_vec();
    };
    show_bad_news("changes-firefox", "changes.firefox", |world| {
        world.remote.clear();
        world.firefox = vec![
            "Firefox is open. It takes what has changed in your profile once you close it.".into(),
        ];
    });
    show_bad_news("changes-firefox-much", "changes.firefox", firefox);
    show_bad_news("changes-unread", "changes.notice", unread);
    show_bad_news("changes-offline", "changes.new.button", offline);
    show_bad_news("changes-long-error", "changes.retry", failed);
    show_bad_news("changes-all-bad", "changes.notice", |world| {
        unread(world);
        firefox(world);
        offline(world);
        failed(world);
    });
}

#[test]
fn only_a_recovery_key_warning_opens_users_and_passwords() {
    for needed in [false, true] {
        let mut world = World::new();
        world.needs_recovery_key = needed;
        world.notice = Some(if needed {
            "This profile has no recovery key yet.".into()
        } else {
            "~/Documents/recovery key.txt is in the profile, but the file is gone.".into()
        });
        let stage = Stage::new(world);
        let mut app = open(&stage);
        assert_eq!(app.has("changes.recovery"), needed);
        if needed {
            app.click("changes.recovery");
            app.wait();
            assert_eq!(
                stage.world.with(|world| world.session.clone()),
                [Call::OpenApp(
                    "settings",
                    vec!["doma:settings/users/recovery-key".into()]
                )]
            );
        }
    }
}

#[test]
fn git_author_cancel_and_commit_the_original_selection_once() {
    let mut world = World::studio();
    world.remote.clear();
    world.author.email.clear();
    let stage = Stage::new(world);
    let mut app = open(&stage);
    app.click("changes.change.wallpaper");
    app.click("changes.message");
    app.type_text("Studio");
    app.press("Return");
    app.wait();
    assert_eq!(app.node("author.name").value.as_deref(), Some("Mira"));
    assert!(app.node("author.save").disabled);
    app.press("Escape");
    assert_eq!(app.node("changes.message").value.as_deref(), Some("Studio"));
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
    assert!(stage.world.with(|w| w.author.email.is_empty()));
    app.click("changes.commit");
    app.wait();
    app.click("author.email");
    app.type_text("12345678+miravale@users.noreply.github.com");
    picture(&mut app, "git-author-dialog");
    app.click("author.save");
    app.wait();
    assert_eq!(windows(&app), ["main"]);
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
    assert!(!app.has("changes.change.app-blender"));
    assert_eq!(
        stage.world.with(|w| w.versions[0].version.message.clone()),
        "Studio"
    );
    app.click("changes.change.wallpaper");
    app.click("changes.message");
    app.type_text("Wallpaper");
    app.click("changes.commit");
    app.wait();
    assert_eq!(windows(&app), ["main"]);
    assert_eq!(
        stage.world.with(|w| w.versions[0].version.message.clone()),
        "Wallpaper"
    );
}

#[test]
fn profile_folder_uses_only_an_absolute_override() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    assert_eq!(profile_folder(None), "~/.config/doma");
    assert_eq!(profile_folder(Some("relative".into())), "~/.config/doma");
    assert_eq!(
        profile_folder(Some("/data/My profile".into())),
        "file:///data/My%20profile"
    );
    let odd = OsString::from_vec(b"/tmp/link/../100%\xff".to_vec());
    assert_eq!(profile_folder(Some(odd)), "file:///tmp/link/../100%25%FF");
}

#[test]
fn profile_folder_opens_in_explorer_even_without_changes() {
    let stage = Stage::new(World::new());
    let mut app = open(&stage);
    app.resize("main", 360.0, 303.0);
    app.click("changes.profile-folder");
    app.wait();
    let expected = profile_folder(std::env::var_os("DOMA_PROFILE"));
    assert_eq!(
        stage.world.with(|world| world.session.clone()),
        [Call::OpenApp("explorer", vec![expected])]
    );
}

#[test]
fn history_button_keeps_the_draft_and_ticks_in_a_narrow_window() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.click("changes.change.wallpaper");
    app.click("changes.message");
    app.type_text("Studio");
    app.resize("main", 360.0, 360.0);
    app.click("changes.history");
    app.wait();
    assert_eq!(
        stage.world.with(|world| world.session.clone()),
        [Call::OpenApp("history", vec![])]
    );
    app.call(&[]);
    assert_eq!(app.node("changes.message").value.as_deref(), Some("Studio"));
    assert_eq!(app.node("changes.change.wallpaper").checked, Some(false));
}
