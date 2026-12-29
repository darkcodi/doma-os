//! Through real clicks and keys, against services on a bus of their own.

use super::*;
use doma_changes::fake::World;
use doma_changes::fake_bus::Stage;
use doma_changes::service::Call;

fn open(stage: &Stage) -> Harness<History> {
    let bus = stage.address().to_owned();
    let mut app = Harness::new(APP, move |start, cx| {
        History::on(Some(bus.clone()), start, cx)
    });
    app.wait();
    app
}

/// The control that has the keyboard.
fn focus(app: &Harness<History>) -> String {
    fn find(node: &doma_screens::protocol::Node) -> Option<String> {
        let own = node.focused.then(|| node.id.clone());
        own.or_else(|| node.children.iter().find_map(find))
    }
    find(&app.tree()).unwrap_or_default()
}

fn windows(app: &Harness<History>) -> Vec<String> {
    app.windows()
        .iter()
        .map(|window| window.key.clone())
        .collect()
}

/// Where pictures go for somebody to look at them.
fn picture(app: &mut Harness<History>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = std::path::Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(&file).expect("a picture");
    }
}

#[test]
fn a_visit_by_clicking() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.click("history.version.1");
    app.wait();
    assert_eq!(app.node("history.title").name, "Firefox and printing");
    assert_eq!(
        app.node("history.when").name,
        "Monday 18:40, made on desktop"
    );
    picture(&mut app, "history");
    app.click("history.go");
    app.wait_until("the visit", |app| app.has("history.return"));
    app.wait();
    assert_eq!(
        app.node("history.version.2").value.as_deref(),
        Some("You are here")
    );
    assert_eq!(
        app.node("history.effect").name,
        "This is the version you are using."
    );
    assert!(app.node("history.go").disabled);
    picture(&mut app, "history-visit");
    app.click("history.return");
    app.wait_until("the return", |app| !app.has("history.return"));
    app.wait();
    assert_eq!(
        app.node("history.version.0").value.as_deref(),
        Some("You are here")
    );
}

#[test]
fn everything_works_by_keyboard() {
    let stage = Stage::new(World::new());
    let mut app = open(&stage);
    // The list has the keyboard when the window opens.
    app.press("Down");
    app.wait();
    assert_eq!(app.node("history.title").name, "Firefox and printing");
    app.press("Return");
    app.wait_until("the visit", |app| app.has("history.return"));
    app.wait();
    for _ in 0..20 {
        if focus(&app) == "history.keep" {
            break;
        }
        app.press("Tab");
    }
    assert_eq!(focus(&app), "history.keep");
    app.press("Space");
    app.wait_until("the end of the visit", |app| !app.has("history.return"));
    app.wait();
    assert_eq!(
        app.node("history.version.0").name,
        "Back to \"Firefox and printing\""
    );
}

#[test]
fn a_restart_asks_first() {
    let stage = Stage::new(World::new());
    stage
        .world
        .with(|world| world.at_risk = vec!["~/Scratch".into(), "~/Builds".into()]);
    let mut app = open(&stage);
    app.click("history.version.3");
    app.wait();
    assert!(
        app.node("history.effect")
            .name
            .ends_with("It needs a restart, because the kernel is different.")
    );
    picture(&mut app, "history-restart");
    app.click("history.go");
    app.wait_until("the question", |app| app.has("alert.restart-now"));
    app.wait();
    picture(&mut app, "alert-restart");
    assert_eq!(
        app.node("alert.more").name,
        "Scratch and Builds are temporary and will be erased."
    );
    assert!(app.has("alert.show-in-control-panel"));
    // `Return` is the safe way out.
    app.press("Return");
    app.wait();
    assert_eq!(windows(&app), ["main"]);
    assert_eq!(
        stage.world.with(|world| world.session.clone()),
        Vec::<Call>::new()
    );
}

#[test]
fn it_shows_how_far_it_is() {
    let stage = Stage::still(World::new());
    let mut app = open(&stage);
    app.click("history.back");
    app.wait_until("the way", |app| app.has("history.progress"));
    stage.world.with(|world| world.step());
    app.wait_until("half of it", |app| {
        app.node("history.progress").value.as_deref() == Some("50")
    });
    assert_eq!(app.node("history.status").name, "Going there");
    assert!(app.node("history.back").disabled && app.node("history.go").disabled);
    picture(&mut app, "history-going");
}

#[test]
fn a_service_that_is_gone_is_mentioned() {
    let mut stage = Stage::new(World::new());
    let mut app = open(&stage);
    stage.vanish();
    app.wait_until("the notice", |app| app.has("history.notice"));
    assert!(app.has("history.version.0"), "the list stays");
    assert!(app.node("history.back").disabled);
    picture(&mut app, "history-gone");
}

#[test]
fn a_long_history_costs_what_a_short_one_does() {
    let mut world = World::new();
    let old = world.versions[5].clone();
    for at in 0..3000 {
        let mut made = old.clone();
        made.version.id = format!("{:040x}", 1000 + at);
        made.version.message = format!(
            "Change {at} with a message that is much longer than the window is wide, as some are"
        );
        world.versions.push(made);
        world.pushed += 1;
    }
    let stage = Stage::new(world);
    let mut app = open(&stage);
    let list = app.node("history.list");
    assert!(
        list.children.len() < 60,
        "{} rows exist",
        list.children.len()
    );
    app.press("End");
    app.wait();
    assert!(app.has("history.version.3005"));
    // The columns make room for the bar, and long messages don't make the list wider.
    let (list, row) = (
        app.node("history.list").bounds,
        app.node("history.version.3005").bounds,
    );
    assert!(row.x + row.width <= list.x + list.width);
    assert!(
        row.y + row.height > list.y + list.height - 5.0,
        "no bar below"
    );
    picture(&mut app, "history-long");
}

#[test]
fn the_diff_has_a_window_of_its_own() {
    let stage = Stage::new(World::new());
    let mut app = open(&stage);
    app.click("history.version.1");
    app.wait();
    app.click("history.show-diff");
    app.wait();
    assert_eq!(windows(&app), ["main", "diff"]);
    assert_eq!(
        app.node("diff.footer").name,
        "“Firefox and printing”, Monday 18:40"
    );
    picture(&mut app, "history-diff");
}

#[test]
fn it_comes_back_after_a_restart() {
    let stage = Stage::new(World::new());
    let mut app = open(&stage);
    app.click("history.version.2");
    app.wait();
    app.click("history.show-diff");
    app.wait();
    app.restart();
    app.wait();
    assert_eq!(windows(&app), ["main", "diff"]);
    app.activate_window("main");
    assert_eq!(app.node("history.title").name, "System update");
}

const LINE_OF_TEXT: f64 = 16.0;

#[test]
fn what_a_version_does_is_never_cut_off() {
    let mut world = World::studio();
    // Many versions, and one that changes a lot.
    for at in 0..4 {
        let mut more = world.versions[5].clone();
        more.version.id = format!("{at}").repeat(40);
        world.versions.insert(5, more);
        world.pushed += 1;
    }
    let newest = &mut world.versions[0].setups;
    for setup in newest.computers.values_mut().chain([&mut newest.common]) {
        let apps = ["gimp", "inkscape", "krita", "darktable", "audacity"];
        setup.software.apps.extend(apps.map(String::from));
    }
    let stage = Stage::new(world);
    let mut app = open(&stage);
    app.click("history.back");
    app.wait_until("the visit", |app| app.has("history.return"));
    app.wait();
    app.click("history.version.1");
    app.wait();
    let effect = app.node("history.effect").name;
    assert!(effect.contains("brings back"), "{effect}");
    let least = app.windows()[0].min_size;
    for (width, height) in [app.size_of("main"), least] {
        app.resize("main", width, height);
        app.settle();
        picture(&mut app, &format!("history-{height}"));
        let bottom = |app: &Harness<History>, id: &str| {
            let place = app.node(id).bounds;
            place.y + place.height
        };
        let about = app.node("history.about").bounds;
        assert!(about.height >= 48.0, "room for three lines: {about:?}");
        assert!(bottom(&app, "history.go") <= f64::from(height));
        let first = app.node("history.effect").bounds;
        assert!(
            first.y + LINE_OF_TEXT <= about.y + about.height,
            "what going there does shows without scrolling"
        );
        // The end of it is there for whoever scrolls.
        app.scroll("history.about", 1000.0);
        assert!(
            bottom(&app, "history.effect") <= bottom(&app, "history.about") + 1.0,
            "at {width} × {height}"
        );
    }
}

#[test]
fn your_changes_button_keeps_the_selected_version() {
    let stage = Stage::new(World::studio());
    let mut app = open(&stage);
    app.resize("main", 440.0, 403.0);
    app.click("history.version.1");
    app.wait();
    app.click("history.changes");
    app.wait();
    assert_eq!(
        stage.world.with(|world| world.session.clone()),
        [Call::OpenApp("changes", vec![])]
    );
    app.call(&[]);
    assert_eq!(app.node("history.title").name, "Firefox and printing");
}
