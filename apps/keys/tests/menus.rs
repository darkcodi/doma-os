//! No command in the menus is only there to be looked at: each one does something that somebody sees.

mod common;

use common::{World, all_of};

use doma_keys_app::app::Keys;
use doma_keys_app::view::MAIN;
use doma_screens::protocol::Node;
use doma_toolkit::Harness;

/// Everything that a person could notice.
fn notice(world: &World, app: &mut Harness<Keys>) -> String {
    let mut all = app.clipboard().clone();
    let windows: Vec<String> = app
        .windows()
        .iter()
        .map(|window| window.key.clone())
        .collect();
    for window in windows {
        all.push_str(&all_of(app, &window));
        all.push_str(&with_the_keyboard(&app.tree_of(&window)));
    }
    let done = world.guard.has_done().join("\n");
    format!("{all}{done}{}{}", app.has_quit(), app.active_window())
}

fn with_the_keyboard(node: &Node) -> String {
    let own = if node.focused {
        node.id.clone()
    } else {
        String::new()
    };
    node.children
        .iter()
        .map(with_the_keyboard)
        .fold(own, |all, more| all + &more)
}

/// What is chosen already, and what only reads everything again.
const SAME: [&str; 3] = ["keys.tab.0", "keys.go.all", "keys.refresh"];

fn try_all(place: Option<&str>, chosen: &str) -> Vec<String> {
    let commands = {
        let world = World::of_the_pictures();
        let mut app = at(&world, place, chosen);
        app.settle();
        app.commands(MAIN)
    };
    let mut ids: Vec<String> = commands.into_iter().map(|command| command.id).collect();
    let there = place.map(|place| place.replace("keys.place.", "keys.go."));
    // The only one in **Deleted** is chosen.
    let is_same = |id: &str| {
        SAME.contains(&id)
            || there.as_deref() == Some(id)
            || place == Some("keys.place.deleted") && id == "keys.select-all"
    };
    ids.retain(|id| !is_same(id));
    for id in &ids {
        let world = World::of_the_pictures();
        let mut app = at(&world, place, chosen);
        let before = notice(&world, &mut app);
        let done = app.invoke(MAIN, id, "click", None);
        assert!(done.is_ok(), "{id}: {done:?}");
        app.wait();
        let is_different = |app: &mut Harness<Keys>| notice(&world, app) != before;
        app.wait_until(&format!("{id} does something"), is_different);
    }
    ids
}

fn at(world: &World, place: Option<&str>, chosen: &str) -> Harness<Keys> {
    let mut app = world.open();
    if let Some(place) = place {
        app.click(place);
        app.wait();
    }
    if !chosen.is_empty() {
        world.choose(&mut app, chosen);
    }
    app
}

#[test]
fn with_a_login() {
    let ids = try_all(None, "GitHub");
    for id in [
        "keys.copy",
        "keys.copy-user",
        "keys.copy-code",
        "keys.site",
        "keys.edit",
        "keys.delete",
        "keys.new.note",
        "keys.lock",
        "keys.close",
        "keys.about",
        "keys.options",
        "keys.move-in",
        "keys.find-now",
        "keys.select-all",
        "keys.apps",
    ] {
        assert!(ids.iter().any(|one| one == id), "{id} isn't there: {ids:?}");
    }
}

#[test]
fn with_a_project() {
    let ids = try_all(None, "shop");
    assert!(ids.iter().any(|id| id == "keys.asks-always"), "{ids:?}");
    assert!(
        !ids.iter().any(|id| id == "keys.copy"),
        "a project has no value that is the main one"
    );
}

#[test]
fn with_something_deleted() {
    let ids = try_all(Some("keys.place.deleted"), "");
    for id in ["keys.bring-back", "keys.erase", "keys.erase-all"] {
        assert!(ids.iter().any(|one| one == id), "{id} isn't there: {ids:?}");
    }
}

#[test]
fn with_what_is_allowed_and_what_there_is_to_look_at() {
    let ids = try_all(Some("keys.place.allowed"), "");
    assert!(ids.iter().any(|id| id == "keys.take-all-back"), "{ids:?}");
    let ids = try_all(Some("keys.place.to-look-at"), "");
    assert!(ids.iter().any(|id| id == "keys.look.ignore"), "{ids:?}");
}

#[test]
fn while_it_is_locked_there_is_little_to_do() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.keys.lock();
    app.wait_until("it is closed", |app| app.has("keys.closed"));
    let ids: Vec<String> = app
        .commands(MAIN)
        .into_iter()
        .map(|command| command.id)
        .collect();
    assert_eq!(
        ids,
        ["keys.close", "keys.refresh", "keys.options", "keys.about"]
    );
}
