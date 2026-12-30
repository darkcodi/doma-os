//! The windows without a display: a game with the mouse, one with the keyboard, the clock and the dialogs. The toolkit looks
//! for mistakes in the layout of whatever shows here, at every scale.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-minesweeper --test window` writes pictures of all sizes at 100, 150 and 200%.

use doma_minesweeper::game::Game;
use doma_minesweeper::levels::{Level, Size};
use doma_minesweeper::{
    APP, BEST, BOARD, CUSTOM, FACE, LEFT, MAIN, Minesweeper, NAME, SECONDS, field_id,
};
use doma_toolkit::*;
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;
use std::time::Duration;

type App = Harness<Minesweeper>;

const SEED: u64 = 1;

fn start(scale: f32, choices: Json) -> App {
    let args = vec!["--seed".into(), SEED.to_string()];
    Harness::with_preferences(APP, scale, Json::Null, args, choices, Minesweeper::new)
}

fn beginner() -> App {
    start(1.0, json!({}))
}

fn value(app: &App, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

/// The ID of a field by its number.
fn id(size: Size, at: usize) -> String {
    field_id(at / size.wide, at % size.wide)
}

/// The fields without a mine in the game that shows.
fn free(size: Size) -> Vec<usize> {
    let mines = Game::new(size, SEED).mines();
    let all = 0..size.wide * size.high;
    all.filter(|at| !mines.contains(at)).collect()
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        app.save_picture(folder.join(format!("{name}.png")))
            .unwrap();
    }
}

/// Opens every field without a mine that is still closed.
fn win(app: &mut App, size: Size) {
    for at in free(size) {
        let id = id(size, at);
        if value(app, &id) == "Closed" {
            app.click(&id);
        }
    }
}

#[test]
fn a_game_is_won_with_the_mouse() {
    let size = Level::Beginner.size();
    let mut app = beginner();
    assert_eq!(value(&app, FACE), "ready");
    assert_eq!(
        (value(&app, LEFT), value(&app, SECONDS)),
        ("10".into(), "0".into())
    );
    app.click(&id(size, free(size)[0]));
    assert_eq!(value(&app, FACE), "running");
    assert_eq!(value(&app, SECONDS), "1", "the clock begins with 1");
    app.pass(Duration::from_millis(11_500));
    assert_eq!(value(&app, SECONDS), "12");
    win(&mut app, size);
    assert_eq!(app.active_window(), NAME);
    let words = app.node("fastest.words").name;
    assert_eq!(
        words,
        "You have the fastest time for beginner level. Please enter your name."
    );
    app.press("Ctrl+A");
    app.type_text("Ana\n");
    assert_eq!(app.active_window(), BEST);
    assert_eq!(app.node("best-times.beginner").name, "12 seconds");
    assert_eq!(app.node("best-times.beginner.name").name, "Ana");
    assert_eq!(app.node("best-times.expert").name, "999 seconds");
    app.click("best-times.ok");
    assert_eq!(value(&app, FACE), "won");
    assert_eq!(value(&app, LEFT), "0", "the mines have flags");

    // Then nothing happens any more, after the second that had begun.
    app.pass(Duration::from_secs(1));
    let before = app.counts();
    app.pass(Duration::from_secs(60));
    assert_eq!(app.counts(), before);
    assert_eq!(value(&app, SECONDS), "12");

    // It is still there the next day, and a time that isn't better asks nothing.
    let args = vec!["--seed".into(), SEED.to_string()];
    let mut app = Harness::with(APP, 1.0, app.saved(), args, Minesweeper::new);
    app.click(&id(size, free(size)[0]));
    app.pass(Duration::from_secs(11));
    win(&mut app, size);
    assert_eq!((value(&app, FACE), app.windows().len()), ("won".into(), 1));
    app.invoke(MAIN, "minesweeper.show-best-times", "click", None)
        .unwrap();
    assert_eq!(app.node("best-times.beginner.name").name, "Ana");
    app.click("best-times.reset");
    assert_eq!(app.node("best-times.beginner").name, "999 seconds");
}

#[test]
fn a_mine_ends_the_game_and_the_face_begins_a_new_one() {
    let size = Level::Beginner.size();
    let free = free(size);
    let mine = Game::new(size, SEED).mines()[0];
    let mut app = beginner();
    app.right_click(&id(size, free[0]));
    assert_eq!(value(&app, &id(size, free[0])), "Flag");
    app.click(&id(size, free[0]));
    assert_eq!(value(&app, FACE), "ready", "a flag protects its field");
    app.click(&id(size, *free.last().unwrap()));
    app.click(&id(size, mine));
    assert_eq!(value(&app, FACE), "lost");
    assert_eq!(value(&app, &id(size, mine)), "Mine that was hit");
    assert_eq!(value(&app, &id(size, free[0])), "Wrong flag");
    app.pass(Duration::from_secs(5));
    assert_eq!(value(&app, SECONDS), "1");
    app.click(FACE);
    assert_eq!(value(&app, FACE), "ready");
    assert_eq!(value(&app, SECONDS), "0");
    assert_eq!(value(&app, &id(size, mine)), "Closed");
}

/// A number with all its mines, after a click that opened some fields.
fn number(size: Size) -> (usize, usize, Vec<usize>) {
    let free = free(size);
    let first = Game::new(size, SEED);
    free.iter()
        .find_map(|start| {
            let mut game = first.clone();
            game.open(*start);
            let number = (0..size.wide * size.high).find(|at| {
                let mut closed = game.around(*at).filter(|at| game.can_open(*at));
                game.is_number(*at) && closed.any(|at| free.contains(&at))
            })?;
            let mines = game.around(number).filter(|at| !free.contains(at));
            Some((*start, number, mines.collect()))
        })
        .expect("a number with a field to open")
}

#[test]
fn both_buttons_open_what_is_around_a_number() {
    let size = Level::Beginner.size();
    let (first, at, mines) = number(size);
    let game = Game::new(size, SEED);
    let begun = || {
        let mut app = beginner();
        app.click(&id(size, first));
        app
    };
    let closed = |app: &App| {
        let around = game.around(at).filter(|at| !mines.contains(at));
        around
            .filter(|at| value(app, &id(size, *at)) == "Closed")
            .count()
    };
    let flags = |app: &mut App| mines.iter().for_each(|at| app.right_click(&id(size, *at)));

    // Both ways round, and whichever of them comes up first.
    let (left, right) = (MouseButton::Left, MouseButton::Right);
    for (down, up) in [
        ([left, right], left),
        ([left, right], right),
        ([right, left], left),
        ([right, left], right),
    ] {
        let mut app = begun();
        assert!(closed(&app) > 0);
        flags(&mut app);
        app.hover(&id(size, at));
        let before = app.picture();
        down.into_iter().for_each(|button| app.press_button(button));
        assert_ne!(
            app.picture().pixels,
            before.pixels,
            "what is around it goes down"
        );
        assert!(closed(&app) > 0, "nothing is open yet");
        app.release_button(up);
        assert_eq!(closed(&app), 0, "{down:?}, then {up:?}");
        let after = app.tree();
        app.release_button(if up == left { right } else { left });
        assert_eq!(app.tree(), after, "the other one does nothing");
        assert_ne!(value(&app, FACE), "lost");
    }
    // The same with the middle button, with a double-click for a touchpad, and with the space bar.
    let ways: [fn(&mut App, &str); 2] = [
        |app, id| app.click_with(id, MouseButton::Middle, Mods::NONE),
        |app, id| app.double_click(id),
    ];
    for way in ways {
        let mut app = begun();
        way(&mut app, &id(size, at));
        assert!(closed(&app) > 0, "not without flags");
        flags(&mut app);
        way(&mut app, &id(size, at));
        assert_eq!(closed(&app), 0);
    }
}

#[test]
fn a_field_opens_where_the_button_is_let_go() {
    let size = Level::Beginner.size();
    let free = free(size);
    let mut app = beginner();
    app.hover(&id(size, 40));
    app.press_button(MouseButton::Left);
    app.hover(&id(size, free[0]));
    assert_eq!(value(&app, FACE), "ready");
    // Outside of the board nothing opens.
    app.hover(FACE);
    app.release_button(MouseButton::Left);
    assert_eq!(value(&app, FACE), "ready");
    app.hover(&id(size, 40));
    app.press_button(MouseButton::Left);
    app.hover(&id(size, free[0]));
    app.release_button(MouseButton::Left);
    assert_ne!(value(&app, &id(size, free[0])), "Closed");
}

#[test]
fn the_keyboard_plays_too() {
    let size = Level::Beginner.size();
    let mut app = beginner();
    assert!(app.node(BOARD).focused);
    app.press("Space");
    assert_eq!(
        value(&app, FACE),
        "ready",
        "the first key only shows where it is"
    );
    assert_eq!(value(&app, BOARD), "Row 5, column 5: Closed");
    for keys in ["Home", "Up", "Up", "Up", "Up", "Up", "Right"] {
        app.press(keys);
    }
    assert_eq!(value(&app, BOARD), "Row 1, column 2: Closed");
    app.press("f");
    assert_eq!(value(&app, BOARD), "Row 1, column 2: Flag");
    app.press("Ctrl+Space");
    assert_eq!(value(&app, BOARD), "Row 1, column 2: Question mark");
    app.press("F");
    assert_eq!(value(&app, BOARD), "Row 1, column 2: Closed");
    app.invoke(MAIN, "minesweeper.question-marks", "click", None)
        .unwrap();
    app.press("F");
    app.press("F");
    assert_eq!(
        value(&app, BOARD),
        "Row 1, column 2: Closed",
        "no question marks"
    );
    app.press("End");
    assert_eq!(value(&app, BOARD), "Row 1, column 9: Closed");

    let (first, at, mines) = number(size);
    let go = |app: &mut App, to: usize| {
        app.press("Home");
        (0..size.high).for_each(|_| app.press("Up"));
        (0..to / size.wide).for_each(|_| app.press("Down"));
        (0..to % size.wide).for_each(|_| app.press("Right"));
    };
    go(&mut app, first);
    app.press("Space");
    assert_eq!(value(&app, FACE), "running");
    for mine in &mines {
        go(&mut app, *mine);
        app.press("F");
    }
    go(&mut app, at);
    app.press("Space");
    let around = Game::new(size, SEED).around(at);
    assert_eq!(
        around
            .filter(|at| value(&app, &id(size, *at)) == "Closed")
            .count(),
        0
    );
    app.press("F2");
    assert_eq!(value(&app, FACE), "ready");
}

#[test]
fn the_clock_wakes_nobody_while_the_window_is_hidden() {
    let size = Level::Beginner.size();
    let mut app = beginner();
    let before = app.counts();
    app.pass(Duration::from_secs(60));
    assert_eq!(app.counts(), before, "nothing before the first click");
    app.click(&id(size, free(size)[0]));
    app.pass(Duration::from_secs(3));
    assert_eq!(value(&app, SECONDS), "4");
    app.show_window(MAIN, false);
    // The second that had begun.
    app.pass(Duration::from_secs(1));
    let before = app.counts();
    app.pass(Duration::from_secs(30));
    assert_eq!(app.counts(), before, "hidden");
    app.show_window(MAIN, true);
    assert_eq!(value(&app, SECONDS), "35", "the time went on");
    app.pass(Duration::from_secs(1));
    assert_eq!(value(&app, SECONDS), "36");
    app.pass(Duration::from_secs(2000));
    assert_eq!(value(&app, SECONDS), "999");
    let before = app.counts();
    app.pass(Duration::from_secs(60));
    assert_eq!(app.counts(), before, "it stops at 999");
}

#[test]
fn profile_changes_keep_the_board_in_play_and_its_best_time_local() {
    let mut app = beginner();
    let size = Level::Beginner.size();
    app.click(&id(size, free(size)[0]));
    app.set_preferences(json!({"level":"expert","questions":false}));
    assert_eq!(value(&app, FACE), "running");
    win(&mut app, size);
    assert!(app.node("fastest.words").name.contains("beginner"));
    app.press("Ctrl+A");
    app.type_text("Ana\n");
    app.click("best-times.ok");
    let mut saved = app.saved();
    assert_eq!(saved["app"]["name"], "Ana");
    assert_eq!(saved["app"].as_object().unwrap().len(), 2);
    assert_eq!(
        app.preferences(),
        json!({
            "level":"expert", "own":{"wide":9,"high":9,"mines":10}, "questions":false
        })
    );

    saved["app"]["level"] = json!("intermediate");
    saved["app"]["questions"] = json!(true);
    app.restart_with(saved);
    assert_eq!(value(&app, LEFT), "99");
    let first = field_id(0, 0);
    app.right_click(&first);
    app.right_click(&first);
    assert_eq!(value(&app, &first), "Closed");
    app.invoke(MAIN, "minesweeper.question-marks", "click", None)
        .unwrap();
    app.restart();
    app.right_click(&first);
    app.right_click(&first);
    assert_eq!(value(&app, &first), "Question mark");
    app.set_preferences(json!({"level":"custom","own":{"wide":13,"high":11,"mines":25}}));
    app.invoke(MAIN, "minesweeper.custom-board", "click", None)
        .unwrap();
    assert_eq!(value(&app, "custom.mines"), "25");
    app.press("Escape");
    app.set_preferences(json!({}));
    assert_eq!(value(&app, &first), "Question mark");
    app.press("F2");
    assert_eq!(value(&app, LEFT), "10");
    app.set_preferences(json!({"level":"intermediate"}));
    assert_eq!(value(&app, LEFT), "40");
    app.set_preferences(json!({}));
    assert_eq!(value(&app, LEFT), "10");
    app.invoke(MAIN, "minesweeper.show-best-times", "click", None)
        .unwrap();
    assert_eq!(app.node("best-times.beginner.name").name, "Ana");
}

#[test]
fn a_board_of_your_own_stays_within_its_limits() {
    let mut app = beginner();
    app.invoke(MAIN, "minesweeper.custom-board", "click", None)
        .unwrap();
    assert_eq!(app.active_window(), CUSTOM);
    for (field, number) in [
        ("custom.height", "24"),
        ("custom.width", "30"),
        ("custom.mines", "667"),
    ] {
        app.click(field);
        app.press("Ctrl+A");
        app.type_text(number);
    }
    picture(&mut app, "custom");
    // A smaller board has room for fewer mines.
    app.click("custom.height");
    app.press("Ctrl+A");
    app.type_text("10");
    assert_eq!(value(&app, "custom.mines"), "261");
    app.click("custom.ok");
    assert_eq!(app.preferences()["level"], "custom");
    assert_eq!(
        app.preferences()["own"],
        json!({"wide":30,"high":10,"mines":261})
    );
    assert_eq!(value(&app, LEFT), "261");
    assert!(app.has("minesweeper.field.10.30") && !app.has("minesweeper.field.11.1"));
    // It is there again the next time, and so is a level.
    app.restart();
    assert_eq!(value(&app, LEFT), "261");
    app.invoke(MAIN, "minesweeper.intermediate", "click", None)
        .unwrap();
    app.restart();
    assert_eq!(value(&app, LEFT), "40");
    // Whatever stands in the file, there is a board.
    let own = json!({ "level": "custom", "own": { "wide": 0, "high": 9000, "mines": 9000 } });
    let app = start(1.0, own);
    assert_eq!(value(&app, LEFT), "184");
}

#[test]
fn every_size_is_sharp_at_every_scale() {
    let scales = [1.0, 1.25, 1.5, 1.75, 2.0];
    let small = scales.map(|scale| (Level::Beginner, "beginner", scale));
    let large = [1.0, 1.5, 2.0].map(|scale| (Level::Expert, "expert", scale));
    for (level, name, scale) in small.into_iter().chain(large) {
        let mut app = start(scale, json!({ "level": name }));
        let size = level.size();
        let free = free(size);
        // Some of everything, and then a mine.
        for at in free.iter().step_by(size.mines / 3) {
            app.click(&id(size, *at));
        }
        let closed = |app: &App, at: &usize| value(app, &id(size, *at)) == "Closed";
        let mines = Game::new(size, SEED).mines();
        app.right_click(&id(size, mines[0]));
        app.right_click(&id(size, mines[1]));
        app.right_click(&id(size, mines[1]));
        if let Some(wrong) = free.iter().find(|at| closed(&app, at)) {
            app.right_click(&id(size, *wrong));
        }
        picture(&mut app, &format!("{name}-{scale}"));
        app.click(&id(size, mines[2]));
        assert_eq!(value(&app, FACE), "lost");
        picture(&mut app, &format!("{name}-{scale}-lost"));
        // Nothing on the board is blurred: only the colors of the drawings are in it.
        let shot = app.picture();
        let place = app.node(BOARD).bounds;
        let whole = |logical: f64| (logical * f64::from(scale)).round() as u32;
        let across = whole(place.x)..whole(place.x + place.width);
        let colors: BTreeSet<[u8; 4]> = (whole(place.y)..whole(place.y + place.height))
            .flat_map(|y| across.clone().map(move |x| (x, y)))
            .map(|(x, y)| shot.pixel(x, y))
            .collect();
        assert!(colors.len() < 20, "{} colors at {scale}", colors.len());
        assert_eq!(place.width, size.wide as f64 * 16.0, "a field has 16 units");
    }
}
