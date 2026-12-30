//! The window without a display: the mouse, the keyboard, the dialogs, the clock and the win. The toolkit looks for mistakes in
//! the layout of whatever shows here, at every scale.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-solitaire --test window` writes a picture of every state.

use doma_solitaire::game::{Game, Pile, Rules};
use doma_solitaire::*;
use doma_toolkit::*;
use serde_json::{Value as Json, json};
use std::time::Duration;

type Window = Harness<Solitaire>;

/// A game that is won, but for its last move: the same as in the tests of the rules.
const SEED: u64 = 62;
const NEARLY: &str = "p4-p3 t4 p6-p2 t6 d d o-p7 d d o-p4 o-p5 d d o-p3 o-p6 o-s1 o-p6 p5-p6*2 t5 p5-p2 t5 p5-p4 t5 p3-p5*3 t3 p5-p4*4 t5 d \
     p5-p6 p7-p6*2 t7 p4-p7*7 t4 p2-p5*3 t2 p1-p2 o-p6 o-p1 p6-p1*9 t6 p4-s1 t4 o-p2 p7-p2*8 t7 d p4-s2 p7-s2 t7 o-p1 r d d \
     d d o-s2 o-s3 p2-s3 p1-s3 p6-s3 t6 p6-s4 t6 o-s4 p7-s3 t7 p2-s4 p1-s2 d p7-s2 t7 p7-s1 t7 p2-p7*9 p7-s1 p1-s1 p1-s2 \
     p3-s2 t3 o-s2 o-s2 o-s2 o-s4 p7-s4 o-s4 o-s3 p7-s1 p1-s1 p7-s4 p7-s1 p1-s4 p1-s1 p7-s4 p6-p1 t6 r d o-s3 o-p2 o-s1 \
     p6-s3 p1-s3 p7-s3 p7-s2 p3-p7 d p5-s3 p5-s2 p1-s4 p7-s4 p7-s3 p1-s1 p1-s4 p2-s4 p7-s2 p5-s3 o-s1";

fn start(saved: Json, args: &[&str]) -> Window {
    let args = args.iter().map(|arg| arg.to_string()).collect();
    Harness::with(APP, 1.0, saved, args, Solitaire::new)
}

fn deal(seed: u64) -> Window {
    start(Json::Null, &["--seed", &seed.to_string()])
}

/// The game after its first so many moves.
fn played(moves: usize) -> Window {
    let moves: Vec<&str> = NEARLY.split(' ').take(moves).collect();
    let (seed, moves) = (SEED.to_string(), moves.join(" "));
    start(Json::Null, &["--seed", &seed, "--play", &moves])
}

/// The card on top of this pile, counted from 1, right after the deal.
fn top(pile: usize) -> String {
    let game = Game::deal(SEED, Rules::default());
    card_id(*game.table().rows[pile - 1].cards.last().unwrap())
}

fn value(app: &Window, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

fn pile(app: &Window, pile: usize) -> String {
    value(app, &pile_id(Pile::Row(pile - 1)))
}

fn score(app: &Window) -> String {
    app.node(ids::SCORE).name
}

/// How many cards are on their suits.
fn home(app: &Window) -> usize {
    let suits = (0..4).map(|at| value(app, &pile_id(Pile::Suit(at))));
    suits
        .filter_map(|words| words.split(' ').next()?.parse::<usize>().ok())
        .sum()
}

/// Holds a card where it shows, and lets go of it over something else.
fn drag(app: &mut Window, from: &str, to: &str) {
    app.point_at(from, 0.5, 0.5);
    app.press_button(MouseButton::Left);
    app.point_at(to, 0.5, 0.4);
    app.point_at(to, 0.5, 0.5);
    app.release_button(MouseButton::Left);
}

/// A command from the Game menu.
fn choose(app: &mut Window, words: &str) {
    app.click("solitaire.menu.game");
    let items = app.open_menu();
    let item = items.iter().find(|item| item.text == words);
    let id = item.unwrap_or_else(|| panic!("no {words}")).id.clone();
    app.click(&id);
}

fn picture(app: &mut Window, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = std::path::PathBuf::from(folder).join(format!("solitaire-{name}.png"));
        app.save_picture(path).unwrap();
    }
}

#[test]
fn a_deal_fills_the_table_and_every_place_has_a_name() {
    let mut app = deal(SEED);
    picture(&mut app, "deal");
    assert_eq!(value(&app, "solitaire.pack"), "24 cards");
    assert_eq!(value(&app, "solitaire.open"), "Empty");
    assert_eq!(pile(&app, 1), "1 card");
    for at in 2..=7 {
        assert_eq!(pile(&app, at), format!("{at} cards"));
        assert!(app.has(&closed_id(at, at - 1)) && app.has(&top(at)));
        assert!(!app.has(&closed_id(at, at)));
    }
    assert_eq!(home(&app), 0);
    // The view and the layout agree about how large the table is.
    let look = Look::built_in();
    let table = app.node(TABLE).bounds;
    assert_eq!(table.y, f64::from(look.size.menu.bar));
    let bottom = look.size.open.solitaire[1] - look.size.list.status;
    assert_eq!(table.y + table.height, f64::from(bottom));
}

#[test]
fn the_mouse_takes_cards_and_only_the_right_places_keep_them() {
    let mut app = deal(SEED);
    // The won game begins with a card from the fourth pile on the third one.
    let (taken, below) = (top(4), top(3));
    for wrong in ["solitaire.suit.1", "solitaire.pack", &closed_id(7, 3)] {
        drag(&mut app, &taken, wrong);
        assert_eq!(pile(&app, 4), "4 cards", "{wrong} kept it");
    }
    // While it hangs on the mouse, a mark shows where it would land.
    app.point_at(&taken, 0.5, 0.5);
    app.press_button(MouseButton::Left);
    app.point_at(&below, 0.4, 0.3);
    assert!(!app.has(&taken), "it is in the hand and not on the table");
    picture(&mut app, "drag");
    app.press_button(MouseButton::Right);
    app.release_button(MouseButton::Right);
    assert!(!app.has(&taken), "the other button lets go of nothing");
    let differ = app.repaint(MAIN);
    assert!(differ.1 <= 2, "{differ:?}");
    app.release_button(MouseButton::Left);
    assert_eq!(pile(&app, 3), "4 cards");
    // The closed card that is on top now is turned over with a click.
    assert_eq!(score(&app), "Score: 0");
    app.click(&closed_id(4, 3));
    assert!(!app.has(&closed_id(4, 3)));
    assert_eq!(score(&app), "Score: 5");
    // Undo goes back to the deal.
    app.press("Ctrl+Z");
    assert!(app.has(&closed_id(4, 3)));
    assert_eq!(score(&app), "Score: 0");
    app.press("Ctrl+Z");
    app.press("Ctrl+Z");
    assert_eq!(
        (pile(&app, 3), pile(&app, 4)),
        ("3 cards".into(), "4 cards".into())
    );
}

#[test]
fn the_pack_opens_three_cards_and_starts_again_when_it_is_empty() {
    let mut app = deal(SEED);
    for _ in 0..8 {
        app.click("solitaire.pack");
    }
    assert_eq!(value(&app, "solitaire.pack"), "Empty");
    assert_eq!(value(&app, "solitaire.open"), "24 cards");
    picture(&mut app, "empty-pack");
    app.click("solitaire.pack");
    assert_eq!(value(&app, "solitaire.pack"), "24 cards");
    assert_eq!(value(&app, "solitaire.open"), "Empty");
}

#[test]
fn a_double_click_sends_a_card_to_its_suit_and_a_right_click_all_of_them() {
    // One of the first steps that brings a card to its suit, and the one before it.
    let to_suit = |one: &&str| one.starts_with('p') && one.contains("-s");
    let at = NEARLY.split(' ').position(|one| to_suit(&one)).unwrap();
    let mut game = Game::deal(SEED, Rules::default());
    let moves: Vec<&str> = NEARLY.split(' ').take(at).collect();
    game.play_all(&moves.join(" ")).unwrap();
    let from = NEARLY.split(' ').nth(at).unwrap()[1..2]
        .parse::<usize>()
        .unwrap();
    let card = card_id(*game.table().rows[from - 1].cards.last().unwrap());
    let mut app = played(at);
    let before = home(&app);
    app.click(&card);
    app.pass(Duration::from_secs(1));
    app.click(&card);
    assert_eq!(home(&app), before, "these are two clicks");
    app.pass(Duration::from_secs(1));
    app.double_click(&card);
    assert_eq!(home(&app), before + 1);
    // Near the end, everything goes there that can.
    let mut app = played(108);
    let before = home(&app);
    app.right_click(TABLE);
    assert!(home(&app) > before);
}

#[test]
fn the_keyboard_can_do_all_of_it() {
    let mut app = deal(SEED);
    let calm = app.picture();
    // The first key only shows where it is: at the pack.
    app.press("Space");
    assert_eq!(value(&app, "solitaire.pack"), "24 cards");
    assert!(app.picture() != calm);
    app.press("Space");
    assert_eq!(value(&app, "solitaire.pack"), "21 cards");
    // From the fourth pile to the third, as with the mouse.
    for keys in ["Ctrl+Z", "Down", "Right", "Right", "Right", "Space"] {
        app.press(keys);
    }
    picture(&mut app, "keyboard");
    for keys in ["Escape", "Space", "Left", "Space"] {
        app.press(keys);
    }
    assert_eq!(pile(&app, 3), "4 cards");
    app.press("Right");
    app.press("Space");
    assert_eq!(score(&app), "Score: 5");
    assert!(!app.has(&closed_id(4, 3)));
}

#[test]
fn what_is_chosen_and_the_game_are_still_there_after_a_restart() {
    let mut app = played(40);
    let was = (value(&app, "solitaire.pack"), score(&app), home(&app));
    let saved = app.saved();
    let mut app = start(saved, &[]);
    assert_eq!(
        (value(&app, "solitaire.pack"), score(&app), home(&app)),
        was
    );
    app.press("Ctrl+Z");
    choose(&mut app, "Deck…");
    assert_eq!(app.active_window(), DECK);
    assert_eq!(app.node(&back_id(Back::Weave)).checked, Some(true));
    app.click(&back_id(Back::Lake));
    app.press("Right");
    assert_eq!(app.node(&back_id(Back::Lighthouse)).checked, Some(true));
    picture(&mut app, "decks");
    app.press("Return");
    assert_eq!(app.active_window(), MAIN);
    choose(&mut app, "Options…");
    picture(&mut app, "options");
    app.click(ids::STATUS_BAR);
    app.click(ids::OPTIONS_OK);
    assert!(!app.has(ids::SCORE));
    assert_eq!(
        app.preferences(),
        json!({
            "back":"lighthouse", "rules":{"draw":"three","scoring":"standard","timed":true}, "status-bar":false
        })
    );
    assert_eq!(app.saved()["app"].as_object().unwrap().len(), 1);
    let cards = value(&app, "solitaire.pack");
    app.restart();
    assert!(!app.has(ids::SCORE));
    assert_eq!(value(&app, "solitaire.pack"), cards, "the same game");
    choose(&mut app, "Deck…");
    assert_eq!(app.node(&back_id(Back::Lighthouse)).checked, Some(true));
}

#[test]
fn a_profile_switch_preserves_the_deal_and_only_new_games_use_the_new_rules() {
    let mut saved = played(40).saved();
    let deal = saved["app"]["game"].clone();
    saved["app"]["rules"] = json!({"scoring":"none"});
    saved["app"]["back"] = json!("houses");
    saved["app"]["status-bar"] = json!(false);
    let choices = json!({"back":"lake","rules":{"scoring":"vegas","draw":"one"}});
    let mut app = Harness::with_preferences(APP, 1.0, saved, Vec::new(), choices, Solitaire::new);
    assert_eq!(app.saved()["app"], json!({"game":deal}));
    assert!(app.has(ids::SCORE));
    assert_eq!(app.preferences()["back"], "lake");
    assert_eq!(app.preferences()["rules"]["timed"], true);
    app.set_preferences(json!({"status-bar":false}));
    assert!(!app.has(ids::SCORE));
    assert_eq!(app.preferences()["back"], "weave");
    app.set_preferences(json!({"rules":{"scoring":"vegas","timed":false}}));
    assert_eq!(app.saved()["app"]["game"], deal);
    assert!(app.has(ids::TIME));
    app.press("F2");
    assert_eq!(score(&app), "Score: -$52");
    assert!(!app.has(ids::TIME));
    app.set_preferences(json!({}));
    assert_eq!(score(&app), "Score: 0");
    assert!(app.has(ids::TIME));

    choose(&mut app, "Options…");
    app.click(ids::DRAW_ONE);
    app.set_preferences(json!({"status-bar":false,"rules":{"timed":false}}));
    app.click(ids::OPTIONS_OK);
    app.restart();
    assert_eq!(
        app.preferences(),
        json!({
            "back":"weave", "rules":{"draw":"one","scoring":"standard","timed":false}, "status-bar":false
        })
    );
}

#[test]
fn other_rules_deal_new_cards_and_vegas_counts_dollars() {
    let mut app = played(40);
    let game = (pile(&app, 1), pile(&app, 7), score(&app));
    let vegas = |app: &mut Window, button: &str| {
        choose(app, "Options…");
        app.click(ids::VEGAS);
        app.click(ids::DRAW_ONE);
        app.click(button);
    };
    vegas(&mut app, ids::OPTIONS_CANCEL);
    assert_eq!(app.preferences()["rules"]["scoring"], "standard");
    assert_eq!((pile(&app, 1), pile(&app, 7), score(&app)), game);
    vegas(&mut app, ids::OPTIONS_OK);
    assert_eq!(app.preferences()["rules"]["scoring"], "vegas");
    assert_eq!(
        (pile(&app, 1), pile(&app, 7)),
        ("1 card".into(), "7 cards".into())
    );
    assert_eq!(score(&app), "Score: -$52");
    assert_eq!(app.node(ids::PASS).name, "Pass 1 of 1 through the pack");
    for _ in 0..24 {
        app.click("solitaire.pack");
    }
    picture(&mut app, "vegas");
    // There is no second time.
    app.click("solitaire.pack");
    assert_eq!(value(&app, "solitaire.pack"), "Empty");
}

#[test]
fn the_clock_runs_with_the_game_and_only_while_somebody_can_see_it() {
    let time = |app: &Window| app.node(ids::TIME).name;
    let minute = Duration::from_secs(60);
    let mut app = deal(SEED);
    app.pass(minute);
    assert_eq!(time(&app), "Time: 0", "it waits for the first move");
    app.click("solitaire.pack");
    app.pass(Duration::from_millis(3500));
    assert_eq!(time(&app), "Time: 3");
    app.show_window(MAIN, false);
    app.pass(minute);
    let before = app.counts();
    app.pass(minute);
    assert_eq!(app.counts().views, before.views, "nobody sees it");
    app.show_window(MAIN, true);
    assert_eq!(time(&app), "Time: 123");
    app.pass(Duration::from_secs(1));
    assert_eq!(time(&app), "Time: 124");
    // It stands still while the app isn't open.
    app.close(MAIN);
    app.restart();
    app.pass(minute);
    assert_eq!(time(&app), "Time: 124");
    app.click("solitaire.pack");
    app.pass(Duration::from_secs(2));
    assert_eq!(time(&app), "Time: 126");
}

const PICTURE: Duration = Duration::from_micros(16_667);

/// Plays the last move, and the cards begin to jump.
fn win() -> Window {
    let seed = SEED.to_string();
    let mut app = start(Json::Null, &["--seed", &seed, "--play", NEARLY]);
    assert_eq!(home(&app), 51);
    app.right_click(TABLE);
    assert_eq!(value(&app, TABLE), "The cards jump");
    app
}

#[test]
fn a_profile_switch_during_a_win_keeps_the_finished_deal() {
    let mut app = win();
    app.set_preferences(json!({"rules":{"scoring":"vegas"}}));
    assert_eq!(home(&app), 52);
    app.click(TABLE);
    app.click(ids::AGAIN_DEAL);
    assert_eq!(score(&app), "Score: -$52");
}

#[test]
fn after_a_win_the_cards_jump_and_only_what_moves_is_drawn() {
    let mut app = win();
    app.pass(PICTURE);
    let (mut most, mut before) = (0, app.counts());
    for _ in 0..600 {
        app.pass(PICTURE);
        let now = app.counts();
        most = most.max(now.damaged_pixels - before.damaged_pixels);
        assert_eq!(now.views, before.views, "the app has nothing to do");
        before = now;
    }
    // One card, or two of them if a picture came late.
    assert!((88 * 124..=2 * 88 * 124).contains(&most), "{most} pixels");
    assert_eq!(app.repaint(MAIN), (0, 0), "the trails stay");
    picture(&mut app, "win");
    app.click(TABLE);
    assert_eq!(app.active_window(), AGAIN);
    picture(&mut app, "again");
    let still = app.picture_of(MAIN);
    app.pass(Duration::from_secs(5));
    assert!(app.picture_of(MAIN) == still, "something still moves");
    app.click(ids::AGAIN_DEAL);
    assert_eq!(pile(&app, 7), "7 cards");
    assert_eq!((score(&app), home(&app)), ("Score: 0".into(), 0));
}

#[test]
fn the_win_ends_by_itself_when_all_cards_are_gone() {
    let mut app = win();
    let mut pictures = 0;
    while app.active_window() == MAIN {
        app.pass(PICTURE);
        pictures += 1;
        assert!(pictures < 60 * 60 * 5, "they jump for five minutes");
    }
    // Between half a minute and three.
    assert!((60 * 30..60 * 180).contains(&pictures), "{pictures}");
    picture(&mut app, "all-gone");
    app.press("Escape");
    assert_eq!(value(&app, TABLE), "Won");
    assert_eq!(home(&app), 52);
    app.press("F2");
    assert_eq!(value(&app, TABLE), "Running");
}

#[test]
fn a_game_in_the_middle_fits_into_every_window() {
    let mut app = played(38);
    let [wide, high] = Look::built_in().size.solitaire.least;
    for (name, wide, high) in [("small", wide, high), ("large", 1280.0, 663.0)] {
        app.resize(MAIN, wide, high);
        picture(&mut app, name);
        let table = app.node(TABLE).bounds;
        assert_eq!(table.width, f64::from(wide));
        let pack = app.node("solitaire.pack").bounds;
        assert!(pack.x >= table.x + 8.0);
    }
    app.resize(MAIN, 728.0, 560.0);
    for scale in [1.5, 2.0] {
        app.set_scale(scale);
        picture(&mut app, &format!("middle-{}", scale * 100.0));
        assert_eq!(app.repaint(MAIN), (0, 0));
    }
}
