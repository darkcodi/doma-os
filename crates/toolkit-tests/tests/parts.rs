//! Bars, the field of Search and the lock screen in Doma's compositor.

mod stage;

use stage::Stage;

const A: u32 = 30;
const K: u32 = 37;
const O: u32 = 24;
const ESC: u32 = 1;

/// Clicks a control of a bar. The places in its tree count from the corner of its surface, which begins with the room for
/// the shadow. The first button is one pixel inside of what shows.
fn click(stage: &Stage, bar: &stage::Program, id: &str) {
    let first = bar.node("part.more").bounds;
    let (left, top, ..) = stage.lit().expect("the bar shows");
    let place = bar.node(id).bounds;
    stage.click_at(
        f64::from(left) + 1.0 + place.x - first.x + place.width / 2.0,
        f64::from(top) + place.y - first.y + place.height / 2.0,
    );
    bar.sync();
}

#[test]
fn a_bar_sits_at_its_corner_and_is_as_high_as_its_content() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("bar", "bar");
    let (left, top, right, bottom) = stage.lit().expect("the bar shows");
    // Its shadow is around it, and doesn't move it.
    assert_eq!((left, top, right), (1000 - 6 - 164, 4, 1000 - 6));

    click(&stage, &bar, "part.more");
    let after = stage.lit().expect("the bar shows");
    assert_eq!(after, (left, top, right, bottom + 20));
    assert!(bar.repaint("bar").largest_difference <= 2);
}

/// Each request wakes the compositor, and the taskbar wakes up for much that doesn't change its place.
#[test]
fn a_bar_says_where_it_is_only_when_that_changes() {
    let stage = Stage::new("1000x700");
    stage.listen();
    let bar = stage.start_part("bar", "bar");
    bar.idle();
    let before = stage.asked_for("set_anchor");
    assert!(before > 0, "the bar has said it once");
    for _ in 0..5 {
        bar.sync();
    }
    assert_eq!(stage.asked_for("set_anchor"), before);

    click(&stage, &bar, "part.more");
    assert!(stage.asked_for("set_anchor") > before, "it is higher now");
}

#[test]
fn a_bar_moves_even_if_it_looks_the_same() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("two", "bar");
    // Below the first one, which begins at 4, is the second one at 240.
    let lowest = |stage: &Stage| stage.lit().map_or(0, |(.., bottom)| bottom);
    stage.wait_for("both show", || lowest(&stage) > 240);
    let before = lowest(&stage);
    click(&stage, &bar, "part.more");
    stage.wait_for("the second one has moved", || lowest(&stage) == before + 20);
}

#[test]
fn a_menu_opens_from_a_bar_and_stays_on_the_display() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("bar", "bar");
    let (_, _, right, _) = stage.lit().expect("the bar shows");
    click(&stage, &bar, "part.menu");
    assert!(bar.has("part.many"));
    let (_, _, edge, _) = stage.lit().expect("both show");
    assert!(edge <= 1000);
    click(&stage, &bar, "part.many");
    assert!(!bar.has("part.many"));
    let (_, top, after, bottom) = stage.lit().expect("the bar shows");
    assert_eq!(after, right);
    // Two buttons and five rows of 20.
    assert!(bottom - top > 140 && bottom - top < 170);
}

/// As when the tray finds another network while its list is open.
#[test]
fn a_popup_that_grows_stays_on_the_display() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("low", "bar");
    let alone = stage.lit().expect("the bar shows");
    let place = (alone.0 + 10, (alone.1 + alone.3) / 2);
    stage.click_at(f64::from(place.0), f64::from(place.1));
    bar.sync();
    stage.wait_for("the popup shows above", || {
        stage.lit().is_some_and(|(_, top, ..)| top < alone.1 - 40)
    });
    let before = stage.lit().expect("both show");
    assert_eq!(before.3, alone.3);
    for more in 1..=3 {
        // Its first line is the button.
        let top = stage.lit().expect("both show").1;
        stage.click_at(f64::from(place.0), f64::from(top + 10));
        bar.sync();
        stage.wait_for("it is larger", || {
            stage.lit().map(|(_, top, ..)| top) == Some(before.1 - 20 * more)
        });
        assert_eq!(stage.lit().map(|lit| lit.3), Some(alone.3));
    }
    assert!(bar.repaint("popup").largest_difference <= 2);
}

/// A preview hands on every key as it is, and has to know when one is let go.
#[test]
fn a_control_with_all_keys_hears_when_they_are_let_go() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("keys", "keys");
    let typed = |expected: &str| {
        stage.wait_for("the keys have arrived", || {
            bar.sync();
            bar.node("part.typed").name.trim() == expected
        });
    };
    // A key that no layout has a letter for on a US keyboard: the one beside the left Shift.
    stage.press(&[86]);
    typed("+86 -86");
    // The way out needs both, and nothing else.
    stage.press(&[29, 56]);
    typed("+86 -86 +29 +56 out -56 -29");
}

#[test]
fn search_opens_where_the_design_has_it_and_types_at_once() {
    let stage = Stage::new("1000x700");
    let search = stage.start_part("search", "search");
    let (left, top, right, bottom) = stage.lit().expect("it shows");
    assert_eq!((left, right, bottom - top), (350, 650, 60));
    assert_eq!(top, 119, "17 % of 700");
    search.press(&[O]);
    search.press(&[K]);
    assert_eq!(search.node("part.typed").name, "ok");
    stage.press(&[ESC]);
    assert!(search.ended(), "it ends without a complaint");
    assert_eq!(stage.lit(), None);
}

#[test]
fn a_lock_screen_covers_the_display_until_the_secret_is_right() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    let lock = stage.start_part("lock", "lock@HEADLESS-1");
    assert!(stage.is_covered());
    assert_eq!(stage.lit(), Some((0, 0, 1000, 700)));
    assert_eq!(lock.node("part.where").name, "(1000.0, 700.0)");
    lock.press(&[A]);
    assert!(stage.is_covered());
    let clicks = app.node("sample.clicks").name;
    stage.press(&[O]);
    stage.press(&[K]);
    assert!(lock.ended());
    assert!(!stage.is_covered());
    // Nothing of it reached the app below.
    assert_eq!(app.node("sample.clicks").name, clicks);
}

#[test]
fn nothing_but_the_secret_opens_the_session() {
    let stage = Stage::new("1000x700");
    let lock = stage.start_part("lock", "lock@HEADLESS-1");
    lock.stop();
    assert!(stage.is_covered(), "a signal doesn't unlock");
    let lock = stage.start_part("lock", "lock@HEADLESS-1");
    lock.crash();
    assert!(stage.is_covered(), "a crash doesn't unlock");
    let lock = stage.start_part("lock", "lock@HEADLESS-1");
    stage.press(&[ESC]);
    lock.ended();
    assert!(stage.is_covered(), "ending doesn't unlock");
}

#[test]
fn a_second_lock_screen_ends_with_an_error() {
    let stage = Stage::new("1000x700");
    let first = stage.start_part("lock", "lock@HEADLESS-1");
    let second = stage.spawn("part", "lock@HEADLESS-1", &["lock"]);
    assert!(!second.ended(), "it can't lock and says so");
    assert!(stage.is_covered());
    stage.press(&[O]);
    stage.press(&[K]);
    assert!(first.ended());
    assert!(!stage.is_covered());
}

#[test]
fn a_bar_waits_for_its_display() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("second", "bar");
    assert_eq!(stage.lit(), None, "it doesn't take another display");
    stage.set_displays(&["1000x700", "600x400"]);
    let shows = |stage: &Stage| {
        let picture = stage.picture_of_display("HEADLESS-2");
        // One pixel inside of its corner.
        picture.pixel(600 - 6 - 164 + 40, 4 + 5) != Some(stage::DESK)
    };
    stage.wait_for("the bar is on its display", || shows(&stage));
    assert_eq!(stage.lit(), None);
    // Unplugged and plugged in again.
    stage.set_displays(&["1000x700"]);
    bar.sync();
    stage.set_displays(&["1000x700", "600x400"]);
    stage.wait_for("the bar is back", || shows(&stage));
}

/// The taskbar does this while somebody sees a window, so that the sign for it can't be covered.
#[test]
fn a_bar_can_come_in_front_of_a_window_that_fills_the_display() {
    let stage = Stage::new("1000x700");
    let bar = stage.start_part("rises", "bar");
    let (left, top, ..) = stage.lit().expect("the bar shows");
    let first = bar.node("part.more").bounds;
    let menu = bar.node("part.menu").bounds;
    let middle = f64::from(top) + menu.y - first.y + menu.height / 2.0;
    // The row below the buttons looks the same wherever the pointer is.
    let below = (f64::from(top) + menu.y - first.y + menu.height) as u32 + 2;
    let row = move |stage: &Stage| {
        let picture = stage.display();
        let row = (below..below + 16).flat_map(|y| (left + 4..left + 160).map(move |x| (x, y)));
        row.map(|(x, y)| picture.pixel(x, y)).collect::<Vec<_>>()
    };
    let shown = row(&stage);
    let app = stage.start();
    let fill = |on| {
        stage.call(move |state| {
            let window = state.windows.wm.windows().next().map(|info| info.id);
            let window = window.expect("the window");
            state.windows.wm.set_fullscreen(window, on, None);
            state.windows_changed();
        });
        app.sync();
    };
    fill(true);
    stage.wait_for("the window covers the bar", || row(&stage) != shown);
    fill(false);
    stage.wait_for("the bar is back", || row(&stage) == shown);

    stage.click_at(f64::from(left) + 20.0, f64::from(top) + first.height / 2.0);
    bar.sync();
    fill(true);
    stage.wait_for("the window fills the display", || {
        stage.place("Sample") == Some((0, 0, 1000, 700))
    });
    assert!(row(&stage) == shown, "the bar is in front");
    stage.click_at(f64::from(left) + 20.0, middle);
    bar.sync();
    stage.wait_for("the window covers it again", || row(&stage) != shown);
}
