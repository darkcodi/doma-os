//! Windows and displays, without a compositor around them.
//!
//! The first part goes through the promises one by one, with frames of made-up sizes: 4 on all sides and a title bar of 20. The
//! second part does thousands of things at random and checks after each one that the rules in `src/wm/mod.rs` hold.

use doma_compositor::wm::{
    Ask, Changes, Display, Drawn, Edges, Frame, Frames, Half, Hints, Hit, Info, Insets, NewWindow,
    Part, Point, Rect, Refusal, SavedPlaces, SavedWindows, Side, Size, WindowId, Wm,
};

const BORDER: i32 = 4;
const TITLE: i32 = 20;

const LEFT: Edges = edges(true, false, false, false);
const TOP_LEFT: Edges = edges(true, true, false, false);
const RIGHT: Edges = edges(false, false, true, false);
const BOTTOM_RIGHT: Edges = edges(false, false, true, true);

const fn edges(left: bool, top: bool, right: bool, bottom: bool) -> Edges {
    Edges {
        left,
        top,
        right,
        bottom,
    }
}

/// The compositor around the window logic, as far as it matters here: it answers for well-behaved apps.
struct Desk {
    wm: Wm,
    /// How many apps at the end of a size draw something else than they were asked for.
    seen: Vec<Changes>,
}

impl Desk {
    fn new() -> Self {
        Self::with(vec![Display::new("main", 1600, 1000)])
    }

    fn with(displays: Vec<Display>) -> Self {
        let mut wm = Wm::new();
        wm.set_frames(frames());
        wm.set_displays(displays);
        wm.take_changes();
        Desk {
            wm,
            seen: Vec::new(),
        }
    }

    fn open(&mut self, app: &str) -> WindowId {
        self.open_as(new(app))
    }

    fn open_as(&mut self, new: NewWindow) -> WindowId {
        let id = self.wm.open(new);
        self.turn();
        id
    }

    fn dialog(&mut self, parent: WindowId, modal: bool) -> WindowId {
        self.open_as(NewWindow {
            parent: Some(parent),
            modal,
            size: Size::new(200, 100),
            ..new("dialog")
        })
    }

    /// One turn of the loop: every app draws what it was asked for.
    fn turn(&mut self) -> Changes {
        let mut all = self.wm.take_changes();
        for _ in 0..4 {
            let asks: Vec<_> = all.asks.clone();
            let mut asked = false;
            for (id, ask) in asks {
                if let Some(size) = ask.size {
                    asked |= self
                        .wm
                        .info(id)
                        .is_some_and(|info| info.content.size() != size);
                    self.wm.committed(id, size, true);
                }
            }
            if !asked {
                break;
            }
            let more = self.wm.take_changes();
            all = join(all, more);
        }
        self.seen.push(all.clone());
        all
    }

    fn info(&self, id: WindowId) -> Info {
        self.wm.info(id).expect("the window is there")
    }

    fn content(&self, id: WindowId) -> Rect {
        self.info(id).content
    }

    /// The middle of a window's title bar.
    fn title(&self, id: WindowId) -> Point {
        let title = self.info(id).title_bar;
        Point::new(title.x + title.width / 2, title.y + title.height / 2)
    }

    fn drag(&mut self, id: WindowId, from: Point, to: Point) {
        assert!(self.wm.begin_move(id, from));
        self.wm.drag_to(to);
        self.wm.end_drag();
        self.turn();
    }

    fn visible(&self) -> Vec<WindowId> {
        self.wm.drawn().iter().map(|drawn| drawn.window).collect()
    }
}

fn join(mut first: Changes, next: Changes) -> Changes {
    first.opened.extend(next.opened);
    first.closed.extend(next.closed);
    first.shown.extend(next.shown);
    first.hidden.extend(next.hidden);
    first.moved.extend(next.moved);
    first.changed.extend(next.changed);
    first.damage.extend(next.damage);
    first.asks.extend(next.asks);
    first.active = next.active.or(first.active);
    first.places |= next.places;
    first
}

fn new(app: &str) -> NewWindow {
    NewWindow {
        app: app.into(),
        title: app.into(),
        size: Size::new(400, 300),
        ..NewWindow::default()
    }
}

fn folder(path: &str) -> NewWindow {
    NewWindow {
        key: Some(path.into()),
        ..new("explorer")
    }
}

fn frames() -> Frames {
    let normal = Frame {
        border: Insets::new(BORDER, BORDER + TITLE, BORDER, BORDER),
        title: TITLE,
        margin: 3,
        corner: 16,
        smallest: Size::new(80, 40),
    };
    Frames {
        normal,
        maximized: Frame {
            border: Insets::new(0, TITLE, 0, 0),
            ..normal
        },
    }
}

fn second(name: &str, x: i32) -> Display {
    Display {
        x,
        ..Display::new(name, 1280, 800)
    }
}

// Opening and focus

#[test]
fn a_new_window_opens_in_front_and_is_active() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open("editor");
    assert_eq!(desk.wm.active(), Some(b));
    assert_eq!(desk.visible(), [a, b]);
    assert!(desk.info(b).active && !desk.info(a).active);
    let area = desk.wm.displays()[0].area();
    for drawn in desk.wm.drawn() {
        assert!(area.covers(drawn.whole()));
    }
}

#[test]
fn a_window_nobody_asked_for_opens_behind_and_is_marked() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open_as(NewWindow {
        quiet: true,
        ..new("chat")
    });
    assert_eq!(desk.wm.active(), Some(a));
    assert_eq!(desk.visible(), [b, a]);
    assert!(desk.info(b).attention);
    desk.wm.activate(b);
    assert!(!desk.info(b).attention, "it was looked at");
}

#[test]
fn clicking_a_window_raises_it_and_the_desktop_takes_the_focus_away() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open("editor");
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [b, a]);
    desk.wm.activate_desktop();
    assert_eq!(desk.wm.active(), None);
    assert_eq!(desk.visible(), [b, a], "everything stays where it is");
    desk.wm.close(b);
    assert_eq!(
        desk.wm.active(),
        None,
        "closing another one changes nothing"
    );
    desk.wm.activate(a);
    assert_eq!(desk.wm.active(), Some(a));
}

#[test]
fn after_closing_the_window_in_front_takes_over() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    let c = desk.open("c");
    desk.wm.activate(a);
    desk.wm.close(a);
    assert_eq!(desk.wm.active(), Some(c));
    desk.wm.close(b);
    assert_eq!(desk.wm.active(), Some(c), "one in the back changes nothing");
    desk.wm.close(c);
    assert_eq!(desk.wm.active(), None);
    desk.wm.close(c);
    assert_eq!(desk.wm.info(c), None, "closing twice is harmless");
}

// Dialogs

#[test]
fn a_dialog_opens_over_the_middle_of_its_window_and_stays_in_front_of_it() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open("editor");
    desk.wm.activate(a);
    let dialog = desk.dialog(a, false);
    let (window, over) = (desk.content(a), desk.content(dialog));
    assert_eq!(window.x + window.width / 2, over.x + over.width / 2);
    desk.wm.activate(b);
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [b, a, dialog]);
    assert_eq!(desk.wm.active(), Some(a), "it isn't modal");
    // Alt+Tab goes through the windows, and doma screen lists the dialogs too.
    assert_eq!(desk.wm.by_use(), [a, b]);
    assert!(desk.wm.all_by_use().contains(&dialog));
}

#[test]
fn a_modal_dialog_comes_first() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open("editor");
    let first = desk.dialog(a, true);
    let second = desk.dialog(first, true);
    desk.wm.activate(b);
    desk.wm.activate(a);
    assert_eq!(desk.wm.active(), Some(second));
    assert_eq!(desk.visible(), [b, a, first, second]);
    desk.wm.close(second);
    assert_eq!(desk.wm.active(), Some(first));
    desk.wm.close(first);
    assert_eq!(
        desk.wm.active(),
        Some(a),
        "back to the window it belongs to"
    );
}

#[test]
fn a_window_that_becomes_modal_later_takes_the_focus() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let dialog = desk.dialog(a, false);
    desk.wm.activate(a);
    desk.wm.set_modal(dialog, true);
    assert_eq!(desk.wm.active(), Some(dialog));
    let late = desk.open("late");
    desk.wm.set_parent(late, Some(dialog));
    desk.wm.set_modal(late, true);
    desk.wm.activate(a);
    assert_eq!(desk.wm.active(), Some(late));
}

#[test]
fn a_dialog_goes_where_its_window_goes() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let dialog = desk.dialog(a, false);
    desk.wm.minimize(dialog);
    assert!(desk.visible().is_empty());
    assert!(desk.info(a).minimized && desk.info(dialog).minimized);
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [a, dialog]);
}

#[test]
fn a_dialog_of_a_hidden_window_never_pulls_it_into_view() {
    let mut desk = Desk::new();
    let a = desk.open("mail");
    desk.wm.minimize(a);
    let b = desk.open("editor");
    let dialog = desk.dialog(a, true);
    assert_eq!(desk.wm.active(), Some(b));
    assert!(desk.info(dialog).attention);
    desk.wm.activate(dialog);
    assert_eq!(desk.visible(), [b, a, dialog]);
}

#[test]
fn dialogs_go_on_without_their_window() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let middle = desk.dialog(a, false);
    let last = desk.dialog(middle, false);
    desk.wm.close(middle);
    assert_eq!(desk.info(last).parent, Some(a), "its parent's parent");
    desk.wm.minimize(a);
    desk.wm.close(a);
    assert_eq!(desk.info(last).parent, None);
    assert!(desk.info(last).minimized, "it stays as it was");
}

#[test]
fn an_app_cannot_make_circles_or_endless_chains_of_dialogs() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.dialog(a, false);
    desk.wm.set_parent(a, Some(b));
    desk.wm.set_parent(a, Some(a));
    assert_eq!(desk.info(a).parent, None);
    let mut last = b;
    for _ in 0..200 {
        last = desk.dialog(last, true);
    }
    desk.wm.check().unwrap();
    assert_eq!(desk.wm.active(), Some(last));
}

#[test]
fn a_dialog_can_neither_be_maximized_nor_minimized_alone() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let dialog = desk.dialog(a, false);
    let info = desk.info(dialog);
    assert!(!info.can_minimize && !info.can_maximize && info.can_resize);
    desk.wm.set_maximized(dialog, true);
    assert!(!desk.info(dialog).maximized);
    desk.wm.set_maximized(a, true);
    let late = desk.open("late");
    desk.wm.set_parent(a, Some(late));
    assert!(!desk.info(a).maximized, "it has become a dialog");
}

fn limits(min: Size, max: Size) -> Hints {
    Hints {
        min,
        max,
        ..Hints::default()
    }
}

// Moving and resizing

#[test]
fn every_edge_moves_alone_and_the_opposite_one_stays() {
    for (left, top, right, bottom) in [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
        (true, true, false, false),
        (false, true, true, false),
        (true, false, false, true),
        (false, false, true, true),
    ] {
        let mut desk = Desk::new();
        let a = desk.open("a");
        let before = desk.content(a);
        let from = Point::new(before.x, before.y);
        assert!(
            desk.wm
                .begin_resize(a, from, edges(left, top, right, bottom))
        );
        desk.wm.drag_to(from.plus(Point::new(-30, -20)));
        desk.turn();
        desk.wm.drag_to(from.plus(Point::new(40, 50)));
        desk.turn();
        desk.wm.end_drag();
        desk.turn();
        let after = desk.content(a);
        let by = |moves: bool, way: i32| if moves { way } else { 0 };
        assert_eq!(after.x, before.x + by(left, 40));
        assert_eq!(after.y, before.y + by(top, 50));
        assert_eq!(after.right(), before.right() + by(right, 40));
        assert_eq!(after.bottom(), before.bottom() + by(bottom, 50));
    }
}

#[test]
fn the_right_edge_stays_put_while_a_slow_app_is_resized_from_the_left() {
    let mut desk = Desk::new();
    let a = desk.open("slow");
    let right = desk.content(a).right();
    let from = desk.content(a).origin();
    desk.wm.begin_resize(a, from, LEFT);
    desk.wm.drag_to(from.plus(Point::new(-100, 0)));
    let changes = desk.wm.take_changes();
    let (_, ask) = changes.asks[0];
    assert_eq!(ask.size, Some(Size::new(500, 300)));
    assert!(ask.resizing);
    assert_eq!(desk.content(a).size(), Size::new(400, 300), "not drawn yet");
    assert_eq!(desk.content(a).right(), right);
    for width in [420, 480, 500] {
        desk.wm.committed(a, Size::new(width, 300), false);
        assert_eq!(desk.content(a).right(), right);
    }
    desk.wm.end_drag();
    desk.wm.committed(a, Size::new(496, 300), true);
    assert_eq!(desk.content(a).right(), right, "it chose a little less");
    desk.wm.take_changes();
    let corner = desk.content(a).origin();
    desk.wm.committed(a, Size::new(600, 400), true);
    assert_eq!(desk.content(a).origin(), corner, "now it grows by itself");
}

#[test]
fn a_window_never_gets_smaller_or_larger_than_the_app_allows() {
    let mut desk = Desk::new();
    let a = desk.open_as(NewWindow {
        hints: limits(Size::new(200, 150), Size::new(600, 450)),
        ..new("a")
    });
    let before = desk.content(a);
    desk.wm.begin_resize(a, before.origin(), TOP_LEFT);
    desk.wm.drag_to(Point::new(5000, 5000));
    desk.turn();
    assert_eq!(desk.content(a).size(), Size::new(200, 150));
    assert_eq!(desk.content(a).right(), before.right());
    assert_eq!(desk.content(a).bottom(), before.bottom());
    desk.wm.drag_to(Point::new(-5000, -5000));
    desk.turn();
    assert_eq!(desk.content(a).size(), Size::new(600, 450));
    desk.wm.cancel_drag();
    desk.turn();
    assert_eq!(desk.content(a), before, "Esc takes it back");
}

#[test]
fn a_terminal_is_resized_in_whole_lines() {
    let mut desk = Desk::new();
    let a = desk.open_as(NewWindow {
        hints: Hints {
            step: Size::new(8, 16),
            base: Size::new(0, 12),
            ..Hints::default()
        },
        ..new("terminal")
    });
    let from = Point::new(0, 0);
    desk.wm.begin_resize(a, from, BOTTOM_RIGHT);
    desk.wm.drag_to(Point::new(13, 21));
    desk.turn();
    let size = desk.content(a).size();
    assert_eq!(size.width % 8, 0);
    assert_eq!((size.height - 12) % 16, 0);
}

#[test]
fn an_app_that_rounds_its_size_does_not_shrink_when_it_is_moved() {
    let mut desk = Desk::new();
    let a = desk.open("terminal");
    desk.wm.resize_to(a, Size::new(505, 305));
    desk.wm.take_changes();
    desk.wm.committed(a, Size::new(500, 300), true);
    for _ in 0..5 {
        let title = desk.title(a);
        desk.wm.begin_move(a, title);
        desk.wm.drag_to(title.plus(Point::new(3, 3)));
        desk.wm.end_drag();
        desk.wm.take_changes();
    }
    assert_eq!(desk.wm.ask(a).unwrap().size, Some(Size::new(505, 305)));
    assert_eq!(desk.content(a).size(), Size::new(500, 300));
}

#[test]
fn an_app_that_resizes_itself_is_not_told_its_own_size() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let corner = desk.content(a).origin();
    desk.wm.committed(a, Size::new(450, 320), true);
    let changes = desk.wm.take_changes();
    assert_eq!(desk.content(a), Rect::at(corner, Size::new(450, 320)));
    assert!(changes.asks.is_empty(), "{:?}", changes.asks);
    let dialog = desk.dialog(a, false);
    desk.wm.committed(dialog, Size::new(300, 200), true);
    let (window, over) = (desk.content(a), desk.content(dialog));
    assert_eq!(window.x + window.width / 2, over.x + over.width / 2);
}

/// Such as Minesweeper after another level was chosen.
#[test]
fn a_window_that_makes_itself_larger_does_not_grow_out_of_sight() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let room = desk.wm.displays()[0].usable();
    let (small, large) = (Size::new(200, 200), Size::new(500, 400));
    // How far the window hangs over the right and the lower edge.
    let over = |desk: &Desk| {
        let content = desk.content(a);
        let right = content.right() + BORDER - room.right();
        (right, content.bottom() + BORDER - room.bottom())
    };
    for hangs in [0, 50] {
        desk.wm.committed(a, small, true);
        let inside = Point::new(small.width + BORDER, small.height + BORDER);
        let corner = Point::new(room.right() + hangs, room.bottom() + hangs).minus(inside);
        let way = corner.minus(desk.content(a).origin());
        let title = desk.title(a);
        desk.drag(a, title, title.plus(way));
        desk.turn();
        assert_eq!(over(&desk), (hangs, hangs));
        desk.wm.committed(a, large, true);
        desk.turn();
        assert_eq!(desk.content(a).size(), large);
        assert_eq!(over(&desk), (hangs, hangs));
        // It becomes smaller where it is.
        let corner = desk.content(a).origin();
        desk.wm.committed(a, small, true);
        desk.turn();
        assert_eq!(desk.content(a).origin(), corner);
    }
    desk.wm.committed(a, Size::new(9000, 9000), true);
    desk.turn();
    let corner = desk.content(a).origin();
    assert!(room.contains(corner), "its title is in sight: {corner:?}");
}

#[test]
fn part_of_the_title_always_stays_within_reach() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let area = desk.wm.displays()[0].area();
    for (x, y) in [
        (-9000, 0),
        (9000, 0),
        (0, -9000),
        (0, 9000),
        (i32::MIN, i32::MAX),
        (i32::MAX, i32::MIN),
    ] {
        desk.wm.move_to(a, Point::new(x, y));
        desk.turn();
        let seen = desk
            .info(a)
            .title_bar
            .common(area)
            .expect("some of it is seen");
        assert!(seen.width >= 32 && seen.height >= 12, "{seen:?}");
        desk.drag(a, desk.title(a), Point::new(x, y));
        assert!(desk.info(a).title_bar.common(area).is_some());
    }
}

// Maximize, minimize, fill the display

#[test]
fn a_maximized_window_takes_all_the_room_above_the_taskbar_and_goes_back() {
    let mut desk = Desk::new();
    desk.wm.reserve("main", Insets::new(0, 0, 0, 30));
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.toggle_maximized(a);
    let changes = desk.turn();
    assert!(changes.asks[0].1.maximized);
    assert_eq!(desk.content(a), Rect::new(0, TITLE, 1600, 970 - TITLE));
    assert_eq!(desk.info(a).title_bar, Rect::new(0, 0, 1600, TITLE));
    assert!(changes.places, "it opens like this the next time");

    let at = desk.title(a);
    assert!(!desk.wm.begin_resize(a, at, BOTTOM_RIGHT));
    desk.wm.move_to(a, Point::new(5, 5));
    desk.wm.resize_to(a, Size::new(500, 500));
    assert_eq!(desk.content(a).size(), Size::new(1600, 950));

    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), before);
}

#[test]
fn a_maximized_window_that_is_dragged_gets_its_size_back_below_the_pointer() {
    let mut desk = Desk::new();
    desk.wm.reserve("main", Insets::new(0, 0, 0, 30));
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.set_maximized(a, true);
    desk.turn();
    // At three quarters of the title.
    let from = Point::new(1200, 8);
    assert!(desk.wm.begin_move(a, from));
    desk.wm.drag_to(Point::new(1210, 108));
    let asks = desk.turn().asks;
    assert!(!asks[0].1.maximized);
    let info = desk.info(a);
    assert_eq!(info.content.size(), before.size());
    let title = info.title_bar;
    assert_eq!(1210 - title.x, title.width * 3 / 4);
    assert!((title.y..title.y + title.height).contains(&108));

    // `Esc` puts it back.
    desk.wm.cancel_drag();
    desk.turn();
    assert!(desk.info(a).maximized);
    assert_eq!(desk.content(a).size(), Size::new(1600, 970 - TITLE));
    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), before);

    // A dialog can't be maximized, also not by going back.
    let b = desk.open("b");
    desk.wm.set_maximized(b, true);
    desk.turn();
    assert!(desk.wm.begin_move(b, from));
    desk.wm.set_parent(b, Some(a));
    desk.wm.cancel_drag();
    desk.turn();
    assert!(!desk.info(b).maximized);
    desk.wm.close(b);

    // It stays where it was let go, and opens there the next time.
    desk.wm.set_maximized(a, true);
    desk.turn();
    desk.drag(a, from, Point::new(700, 300));
    assert!(!desk.info(a).maximized);
    assert_eq!(desk.content(a).size(), before.size());

    // What fills the display can't be dragged away.
    desk.wm.set_fullscreen(a, true, None);
    desk.turn();
    assert!(!desk.wm.begin_move(a, from));
}

#[test]
fn a_maximized_window_can_be_minimized_and_comes_back_maximized() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.set_maximized(a, true);
    desk.turn();
    desk.wm.minimize(a);
    let info = desk.info(a);
    assert!(info.minimized && info.maximized && !info.visible);
    desk.wm.restore_window(a);
    desk.turn();
    assert!(desk.info(a).maximized && desk.info(a).active);
    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), before);
}

#[test]
fn a_window_of_a_fixed_size_can_not_be_maximized() {
    let mut desk = Desk::new();
    let size = Size::new(400, 300);
    let a = desk.open_as(NewWindow {
        hints: limits(size, size),
        maximized: true,
        ..new("calculator")
    });
    let info = desk.info(a);
    assert!(info.can_minimize && !info.can_maximize && !info.can_resize);
    assert!(!info.maximized);
    desk.wm.toggle_maximized(a);
    assert_eq!(desk.content(a), info.content);
    let edge = Point::new(info.content.right() + 1, info.content.y + 50);
    let part = desk.wm.hit(edge).map(|hit| hit.part);
    assert_eq!(part, Some(Part::Border(Edges::default())));
}

#[test]
fn a_window_that_opens_maximized_can_choose_its_size_later() {
    let mut desk = Desk::new();
    let wish = NewWindow {
        maximized: true,
        size: Size::default(),
        ..new("browser")
    };
    let ask = desk.wm.first_ask(&wish);
    assert!(ask.maximized);
    let size = ask.size.unwrap();
    let a = desk.open_as(NewWindow { size, ..wish });
    desk.wm.toggle_maximized(a);
    let changes = desk.wm.take_changes();
    assert_eq!(changes.asks[0].1.size, None, "it may choose");
    desk.wm.committed(a, Size::new(900, 600), true);
    desk.turn();
    assert_eq!(desk.content(a).size(), Size::new(900, 600));
    let area = desk.wm.displays()[0].area();
    assert!(area.covers(desk.wm.drawn()[0].outer));
}

// Halves of a display

/// The half of the room above a taskbar of 30, as content inside of the frame.
fn left_half() -> Rect {
    Rect::new(
        BORDER,
        BORDER + TITLE,
        800 - 2 * BORDER,
        970 - 2 * BORDER - TITLE,
    )
}

fn right_half() -> Rect {
    left_half().moved(Point::new(800, 0))
}

fn with_taskbar() -> Desk {
    let mut desk = Desk::new();
    desk.wm.reserve("main", Insets::new(0, 0, 0, 30));
    desk
}

/// Two displays side by side, the taskbar on the first.
fn with_dock() -> Desk {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("dock", 1600)]);
    desk.wm.reserve("main", Insets::new(0, 0, 0, 30));
    desk
}

#[test]
fn a_window_takes_half_of_the_room_with_its_frame_and_goes_back() {
    let mut desk = with_taskbar();
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.to_half(a, Half::Left);
    let changes = desk.turn();
    let ask = changes.asks[0].1;
    assert!(ask.tiled && !ask.maximized);
    assert!(changes.places, "it opens like this the next time");
    assert_eq!(desk.content(a), left_half());
    let drawn = &desk.wm.drawn()[0];
    assert_eq!(drawn.outer, Rect::new(0, 0, 800, 970), "beside the taskbar");
    assert_eq!(desk.info(a).title_bar.height, TITLE);
    assert!(desk.turn().is_empty());

    // The same key again: there is no display on that side.
    desk.wm.to_half(a, Half::Left);
    desk.turn();
    assert_eq!(desk.content(a), left_half());
    // The other direction takes it back, and only then goes on to the other half.
    desk.wm.to_half(a, Half::Right);
    assert!(!desk.turn().asks[0].1.tiled);
    assert_eq!(desk.content(a), before);
    desk.wm.to_half(a, Half::Right);
    desk.turn();
    assert_eq!(desk.content(a), right_half());

    // Up makes all of it out of half, and from there it goes back to its place.
    desk.wm.toggle_maximized(a);
    desk.turn();
    assert!(desk.info(a).maximized && desk.info(a).half.is_none());
    desk.wm.to_half(a, Half::Right);
    desk.turn();
    assert!(!desk.info(a).maximized);
    assert_eq!(desk.content(a), right_half());
    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), before);

    // What neither an app nor somebody else moves, as with a maximized one.
    desk.wm.to_half(a, Half::Right);
    desk.turn();
    desk.wm.move_to(a, Point::new(5, 5));
    desk.wm.resize_to(a, Size::new(300, 300));
    desk.turn();
    assert_eq!(desk.content(a), right_half());
    // A terminal draws whole lines. It keeps to the edge of the display.
    desk.wm.committed(a, Size::new(781, 930), true);
    assert_eq!(desk.content(a).right(), right_half().right());
    desk.wm.minimize(a);
    desk.wm.restore_window(a);
    assert_eq!(desk.info(a).half, Some(Half::Right));
    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), before);
}

#[test]
fn the_same_key_again_goes_on_to_the_nearer_half_of_the_next_display() {
    let mut desk = with_dock();
    let a = desk.open("a");
    let before = desk.content(a);
    let dock = |half: Half| {
        let left = Rect::new(1600 + BORDER, BORDER + TITLE, 632, 772);
        match half {
            Half::Left => left,
            Half::Right => left.moved(Point::new(640, 0)),
        }
    };
    let mut steps = |keys: &[Half]| {
        for half in keys {
            desk.wm.to_half(a, *half);
            desk.turn();
        }
        desk.content(a)
    };
    use Half::*;
    assert_eq!(steps(&[Right]), right_half());
    assert_eq!(steps(&[Right]), dock(Left));
    let on_dock = steps(&[Right]);
    assert!(
        on_dock.x > 1600 && on_dock.width < 632,
        "its own place there"
    );
    assert_eq!(steps(&[Right]), dock(Right));
    assert_eq!(steps(&[Right]), dock(Right), "nothing is behind it");
    assert_eq!(steps(&[Left]), on_dock);
    assert_eq!(steps(&[Left]), dock(Left));
    assert_eq!(steps(&[Left]), right_half());
    // Nobody has touched it since, so it is exactly where it was.
    assert_eq!(steps(&[Left]), before);
}

#[test]
fn a_half_stays_a_half_on_another_display_and_when_displays_come_and_go() {
    let mut desk = with_dock();
    let a = desk.open("a");
    desk.wm.to_half(a, Half::Left);
    desk.wm.send_to_display(a, "dock").unwrap();
    desk.turn();
    let on_dock = Rect::new(1600 + BORDER, BORDER + TITLE, 632, 772);
    assert_eq!(desk.content(a), on_dock);
    // The lid of a laptop closes, another scale, and the display above the other one.
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    desk.turn();
    assert_eq!(desk.wm.drawn()[0].outer, Rect::new(0, 0, 800, 1000));
    desk.wm.to_half(a, Half::Left);
    let above = Display {
        x: 100,
        y: -533,
        scale: 1.5,
        ..Display::new("dock", 1280, 800)
    };
    desk.wm
        .set_displays(vec![Display::new("main", 1600, 1000), above]);
    desk.turn();
    assert_eq!(desk.wm.drawn()[0].outer, Rect::new(100, -533, 426, 533));
    desk.wm.to_half(a, Half::Left);
    desk.turn();
    assert_eq!(
        desk.wm.drawn()[0].outer,
        Rect::new(100, -533, 426, 533),
        "a display below isn't one beside it"
    );
    desk.wm
        .set_displays(vec![Display::new("main", 1600, 1000), second("dock", 1600)]);
    desk.turn();
    assert_eq!(desk.content(a), on_dock);
}

#[test]
fn an_edge_of_a_half_can_be_dragged_and_then_it_is_a_window_like_any_other() {
    let mut desk = with_taskbar();
    let a = desk.open("a");
    desk.wm.to_half(a, Half::Left);
    desk.turn();
    let edge = Point::new(798, 500);
    assert_eq!(desk.wm.hit(edge).unwrap().part, Part::Border(RIGHT));
    assert!(desk.wm.begin_resize(a, edge, RIGHT));
    desk.wm.drag_to(edge);
    assert_eq!(desk.info(a).half, Some(Half::Left), "only a click");
    desk.wm.drag_to(Point::new(898, 500));
    desk.turn();
    let wider = Rect {
        width: left_half().width + 100,
        ..left_half()
    };
    assert_eq!((desk.content(a), desk.info(a).half), (wider, None));
    desk.wm.cancel_drag();
    desk.turn();
    assert_eq!(desk.info(a).half, Some(Half::Left), "after Esc");
    assert!(desk.wm.begin_resize(a, edge, RIGHT));
    desk.wm.drag_to(Point::new(898, 500));
    desk.wm.end_drag();
    desk.turn();
    desk.wm.restore_window(a);
    desk.turn();
    assert_eq!(desk.content(a), wider);
}

#[test]
fn an_app_that_needs_more_than_a_half_gets_it_from_the_edge_and_stays_in_reach() {
    let mut desk = with_taskbar();
    let wide = desk.open("wide");
    let hints = |width| limits(Size::new(width, 100), Size::default());
    desk.wm.set_hints(wide, hints(1000));
    for (half, x) in [(Half::Left, 0), (Half::Right, 1600 - 1008)] {
        desk.wm.set_half(wide, Some(half));
        desk.turn();
        let outer = desk.wm.drawn()[0].outer;
        assert_eq!(outer, Rect::new(x, 0, 1008, 970));
    }
    desk.wm.set_hints(wide, hints(3000));
    desk.turn();
    assert_eq!(desk.wm.drawn()[0].outer.x, 0, "its title begins in sight");

    let fixed = desk.open("fixed");
    let size = Size::new(400, 300);
    desk.wm.set_hints(fixed, limits(size, size));
    let dialog = desk.dialog(wide, false);
    let question = desk.open_as(NewWindow {
        modal: true,
        ..new("question")
    });
    for id in [fixed, dialog, question] {
        let before = desk.content(id);
        desk.wm.to_half(id, Half::Left);
        let title = desk.title(id);
        desk.wm.begin_move(id, title);
        desk.wm.drag_to(Point::new(0, 400));
        assert_eq!(desk.wm.outline(), None);
        desk.wm.cancel_drag();
        desk.turn();
        assert_eq!((desk.content(id), desk.info(id).half), (before, None));
    }
    // One that becomes a dialog goes back to its place, too.
    let a = desk.open("a");
    desk.wm.to_half(a, Half::Left);
    desk.wm.set_parent(a, Some(wide));
    desk.turn();
    assert_eq!(desk.info(a).half, None);
    // A film stays what it is.
    let film = desk.open("film");
    desk.wm.set_fullscreen(film, true, None);
    desk.wm.to_half(film, Half::Left);
    assert_eq!(desk.info(film).half, None);
}

#[test]
fn a_title_dragged_to_an_edge_of_the_screen_gets_what_the_outline_shows() {
    let mut desk = with_taskbar();
    let a = desk.open("a");
    let before = desk.content(a);
    let title = desk.title(a);
    for (at, outline, half) in [
        (
            Point::new(0, 500),
            Rect::new(0, 0, 800, 970),
            Some(Half::Left),
        ),
        (
            Point::new(1599, 500),
            Rect::new(800, 0, 800, 970),
            Some(Half::Right),
        ),
        (Point::new(700, 0), Rect::new(0, 0, 1600, 970), None),
    ] {
        assert!(desk.wm.begin_move(a, title));
        desk.wm.drag_to(Point::new(300, 300));
        desk.turn();
        assert_eq!(desk.wm.outline(), None);
        desk.wm.drag_to(at);
        let changes = desk.turn();
        assert_eq!(desk.wm.outline(), Some(outline));
        let shown = Rect::new(outline.x, outline.y, outline.width, BORDER);
        let drawn = |changes: &Changes| changes.damage.iter().any(|rect| rect.covers(shown));
        assert!(drawn(&changes), "{changes:?}");
        // Away from the edge, it is gone.
        desk.wm.drag_to(Point::new(300, 300));
        let changes = desk.turn();
        assert!(drawn(&changes) && desk.wm.outline().is_none());
        desk.wm.drag_to(at);
        desk.wm.end_drag();
        desk.turn();
        assert_eq!(desk.wm.outline(), None);
        assert_eq!(desk.wm.drawn()[0].outer.size(), outline.size());
        assert_eq!(desk.info(a).half, half);
        assert_eq!(desk.info(a).maximized, half.is_none());
        desk.wm.restore_window(a);
        desk.turn();
        assert_eq!(desk.content(a), before, "not half out of sight");
    }
    // After `Esc`, nothing has happened.
    assert!(desk.wm.begin_move(a, title));
    desk.wm.drag_to(Point::new(0, 500));
    desk.wm.cancel_drag();
    desk.turn();
    assert_eq!((desk.content(a), desk.wm.outline()), (before, None));
}

#[test]
fn a_window_that_is_pulled_off_a_half_gets_its_size_back_below_the_pointer() {
    let mut desk = with_taskbar();
    let a = desk.open("a");
    let size = desk.content(a).size();
    desk.wm.to_half(a, Half::Right);
    desk.turn();
    // At three quarters of the title.
    let title = desk.info(a).title_bar;
    let from = Point::new(title.x + title.width * 3 / 4, title.y + 8);
    assert!(desk.wm.begin_move(a, from));
    let to = Point::new(700, 300);
    desk.wm.drag_to(to);
    desk.turn();
    let info = desk.info(a);
    assert_eq!((info.content.size(), info.half), (size, None));
    assert_eq!(to.x - info.title_bar.x, size.width * 3 / 4);
    assert!(info.title_bar.contains(to));
    desk.wm.cancel_drag();
    desk.turn();
    assert_eq!(desk.content(a), right_half());
}

#[test]
fn a_drag_can_cross_a_shared_edge_in_either_direction_and_keep_going() {
    let mut desk = with_dock();
    let a = desk.open("a");
    let original = desk.content(a).size();
    for (near, over, onward, outline) in [
        (1599, 1605, 2100, Rect::new(800, 0, 800, 970)),
        (1600, 1594, 900, Rect::new(1600, 0, 640, 800)),
    ] {
        assert!(desk.wm.begin_move(a, desk.title(a)));
        for x in [near, over] {
            desk.wm.drag_to(Point::new(x, 500));
            assert_eq!(desk.wm.outline(), Some(outline));
        }
        let to = Point::new(onward, 500);
        desk.wm.drag_to(to);
        assert_eq!(desk.wm.outline(), None);
        desk.wm.end_drag();
        desk.turn();
        assert_eq!(desk.title(a), to);
        assert_eq!(desk.content(a).size(), original);
        assert_eq!(desk.info(a).half, None);
    }
}

#[test]
fn a_goal_is_on_its_own_display_and_goes_away_with_it() {
    let mut desk = with_dock();
    let a = desk.open("a");
    let before = desk.content(a);
    let title = desk.title(a);
    assert!(desk.wm.begin_move(a, title));
    desk.wm.drag_to(Point::new(1599, 900));
    assert!(desk.wm.outline().is_some(), "the other display ends above");
    desk.wm.drag_to(Point::new(1600 + 1279, 500));
    assert_eq!(desk.wm.outline(), Some(Rect::new(2240, 0, 640, 800)));
    desk.wm.end_drag();
    desk.turn();
    assert_eq!(desk.wm.drawn()[0].outer, Rect::new(2240, 0, 640, 800));
    // Its own place is on this display now, in proportion.
    desk.wm.restore_window(a);
    desk.turn();
    let after = desk.content(a);
    assert!(after.x > 1600 && after.width < before.width);
    // If the display goes in the middle of it, so does the outline.
    let title = desk.title(a);
    assert!(desk.wm.begin_move(a, title));
    desk.wm.drag_to(Point::new(1600 + 1279, 500));
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    assert_eq!(desk.wm.outline(), None);
    desk.wm.end_drag();
    assert_eq!(desk.info(a).half, None);
}

#[test]
fn a_half_that_somebody_drags_to_belongs_to_that_display_from_then_on() {
    let mut desk = with_dock();
    let a = desk.open("a");
    desk.wm.send_to_display(a, "dock").unwrap();
    desk.turn();
    let both = desk.wm.displays().to_vec();
    // The dock is unplugged, and the window is on the first display. There, somebody puts it onto a half.
    desk.wm.set_displays(both[..1].to_vec());
    desk.turn();
    let title = desk.title(a);
    desk.drag(a, title, Point::new(0, 500));
    let half = desk.content(a);
    assert_eq!(desk.info(a).half, Some(Half::Left));
    desk.wm.set_displays(both);
    desk.turn();
    assert_eq!(desk.content(a), half, "as after any other drag");
}

#[test]
fn dialogs_stay_in_reach_when_their_window_goes_to_a_half() {
    let mut desk = with_dock();
    let a = desk.open("a");
    let (modal, moved) = (desk.dialog(a, false), desk.dialog(a, false));
    let title = desk.title(moved);
    desk.drag(moved, title, Point::new(300, 700));
    let title = desk.title(a);
    desk.drag(a, title, Point::new(1600 + 1279, 500));
    desk.wm.check().unwrap();
    for dialog in [modal, moved] {
        desk.wm.to_half(dialog, Half::Left);
        let title = desk.title(dialog);
        assert!(desk.wm.begin_move(dialog, title));
        desk.wm.drag_to(Point::new(0, 400));
        assert_eq!(desk.wm.outline(), None);
        desk.wm.cancel_drag();
        assert_eq!(desk.info(dialog).half, None);
    }
}

#[test]
fn a_half_is_remembered_with_the_size_before() {
    let mut desk = with_taskbar();
    let a = desk.open("editor");
    let before = desk.content(a);
    desk.wm.to_half(a, Half::Right);
    desk.turn();
    let places = serde_json::to_string(&desk.wm.save_places()).unwrap();
    let windows = serde_json::to_string(&desk.wm.save()).unwrap();

    // An update of the desktop.
    let mut wm = Wm::restore(serde_json::from_str(&windows).unwrap());
    wm.set_frames(frames());
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    wm.reserve("main", Insets::new(0, 0, 0, 30));
    let mut desk = Desk {
        wm,
        seen: Vec::new(),
    };
    let back = desk.open_as(NewWindow {
        size: right_half().size(),
        ..new("editor")
    });
    assert_eq!((back, desk.content(back)), (a, right_half()));
    desk.wm.restore_window(back);
    desk.turn();
    assert_eq!(desk.content(back), before);

    // A new session. The app hears before its first picture how large it is.
    let mut desk = with_taskbar();
    desk.wm
        .restore_places(serde_json::from_str(&places).unwrap());
    let unknown = NewWindow {
        size: Size::default(),
        ..new("editor")
    };
    let ask = desk.wm.first_ask(&unknown);
    assert!(ask.tiled);
    assert_eq!(ask.size, Some(right_half().size()));
    let first = desk.open_as(NewWindow {
        size: right_half().size(),
        ..new("editor")
    });
    assert_eq!(desk.content(first), right_half());
    // A second one doesn't hide it.
    assert!(!desk.wm.first_ask(&unknown).tiled);
    let second = desk.open("editor");
    assert_eq!(desk.info(second).half, None);
    assert_eq!(desk.content(second).size(), before.size());
    desk.wm.restore_window(first);
    desk.turn();
    assert_eq!(desk.content(first), before);

    // What another version writes there is no reason to lose the window.
    let odd = places.replace("\"half\":\"right\"", "\"half\":\"upper\"");
    assert_ne!(odd, places);
    let mut desk = with_taskbar();
    desk.wm.restore_places(serde_json::from_str(&odd).unwrap());
    let a = desk.open("editor");
    assert_eq!(desk.content(a), before);
}

#[test]
fn the_desktop_is_shown_and_all_windows_come_back() {
    let mut desk = Desk::new();
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|app| desk.open(app));
    let dialog = desk.dialog(c, true);
    desk.wm.minimize(a);
    desk.wm.activate(b);
    let order = desk.visible();
    desk.wm.toggle_desktop();
    assert!(desk.visible().is_empty());
    assert_eq!(desk.wm.active(), None);
    desk.wm.toggle_desktop();
    assert_eq!(
        desk.visible(),
        order,
        "as before, and without the other one"
    );
    assert_eq!(desk.wm.active(), Some(b));

    desk.wm.toggle_desktop();
    desk.wm.activate(d);
    desk.wm.toggle_desktop();
    assert!(desk.visible().is_empty(), "the new one goes as well");
    desk.wm.toggle_desktop();
    assert_eq!(desk.wm.active(), Some(d));
    assert_eq!(desk.visible().len(), 4);
    assert!(desk.info(dialog).visible && desk.info(a).minimized);
}

#[test]
fn a_player_that_opens_on_the_whole_display_goes_back_to_its_old_size() {
    let mut desk = Desk::new();
    let a = desk.open("player");
    desk.wm.resize_to(a, Size::new(480, 270));
    desk.turn();
    let place = desk.content(a);
    desk.wm.close(a);
    let a = desk.open_as(NewWindow {
        fullscreen: true,
        size: Size::new(1600, 1000),
        ..new("player")
    });
    assert_eq!(desk.wm.covering("main"), Some(a));
    desk.wm.set_fullscreen(a, false, None);
    desk.turn();
    assert_eq!(desk.content(a), place);
}

#[test]
fn a_minimized_window_is_only_in_the_taskbar() {
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    let place = desk.content(c);
    desk.wm.minimize(c);
    let changes = desk.turn();
    assert_eq!(desk.visible(), [a, b]);
    assert_eq!(desk.wm.active(), Some(b), "the next one takes over");
    assert_eq!(changes.hidden, [c]);
    assert!(desk.wm.ask(c).unwrap().hidden, "it can stop drawing");
    desk.wm.activate(c);
    assert_eq!(desk.visible(), [a, b, c]);
    assert_eq!(desk.content(c), place);
}

#[test]
fn windows_are_known_in_the_order_of_their_use() {
    let mut desk = Desk::new();
    let a = desk.open("explorer");
    let b = desk.open_as(folder("~/Music"));
    let c = desk.open("editor");
    let dialog = desk.dialog(a, false);
    assert_eq!(desk.wm.windows_of("explorer"), [b, a]);
    assert_eq!(
        desk.wm.by_use(),
        [a, c, b],
        "a dialog counts for its window"
    );
    desk.wm.activate(b);
    assert_eq!(desk.wm.by_use(), [b, a, c]);
    assert!(desk.info(dialog).visible);
}

#[test]
fn a_window_that_fills_the_display_has_no_frame() {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("tv", 1600)]);
    let a = desk.open("player");
    let before = desk.content(a);
    desk.wm.set_fullscreen(a, true, Some("tv"));
    let changes = desk.turn();
    assert!(changes.asks[0].1.fullscreen);
    let tv = Rect::new(1600, 0, 1280, 800);
    assert_eq!(desk.content(a), tv);
    assert_eq!(desk.wm.covering("tv"), Some(a));
    assert_eq!(desk.wm.covering("main"), None);
    let drawn = &desk.wm.drawn()[0];
    assert!(drawn.title.is_empty() && drawn.frame().next().is_none());
    let corner = desk.wm.hit(Point::new(1600, 0)).unwrap();
    assert_eq!(corner.part, Part::Content);
    assert!(!desk.wm.begin_move(a, Point::new(1700, 5)));

    let dialog = desk.dialog(a, false);
    assert_eq!(
        desk.wm.covering("tv"),
        Some(a),
        "its own dialog may lie on it"
    );
    desk.wm.close(dialog);
    let other = desk.open_as(NewWindow {
        display: Some("tv".into()),
        ..new("other")
    });
    desk.wm.move_to(other, Point::new(1700, 100));
    desk.turn();
    assert_eq!(desk.wm.covering("tv"), None);
    desk.wm.set_fullscreen(a, false, None);
    desk.turn();
    assert_eq!(desk.content(a), before);
}

// Displays

#[test]
fn windows_come_back_with_their_display() {
    let both = || vec![Display::new("main", 1600, 1000), second("desk", 1600)];
    let mut desk = Desk::with(both());
    let a = desk.open_as(NewWindow {
        display: Some("desk".into()),
        ..new("a")
    });
    let b = desk.open_as(NewWindow {
        display: Some("desk".into()),
        ..new("b")
    });
    desk.wm.resize_to(b, Size::new(1000, 700));
    desk.wm.move_to(b, Point::new(1700, 60));
    desk.turn();
    let places = [desk.content(a), desk.content(b)];
    assert_eq!(desk.wm.display_of(a).unwrap().name, "desk");

    for _ in 0..3 {
        desk.wm.set_displays(vec![Display::new("main", 800, 600)]);
        desk.turn();
        let area = Rect::new(0, 0, 800, 600);
        for id in [a, b] {
            let content = desk.content(id);
            assert!(area.covers(content), "{content:?} can be used completely");
        }
        desk.wm.set_displays(Vec::new());
        desk.turn();
        assert!(desk.visible().is_empty());
        assert!(desk.wm.active().is_some(), "typing still goes somewhere");
        desk.wm.set_displays(both());
        desk.turn();
        assert_eq!([desk.content(a), desk.content(b)], places);
    }

    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    desk.turn();
    desk.wm.move_to(a, Point::new(200, 200));
    desk.turn();
    desk.wm.set_displays(both());
    desk.turn();
    assert_eq!(
        desk.content(a).origin(),
        Point::new(200, 200),
        "it was moved since"
    );
    assert_eq!(desk.content(b), places[1]);
}

#[test]
fn a_layout_that_is_taken_back_leaves_no_trace() {
    let mut desk = Desk::new();
    let ids = ["a", "b", "c"].map(|app| desk.open(app));
    desk.wm.move_to(ids[2], Point::new(1100, 700));
    desk.wm.toggle_maximized(ids[1]);
    desk.turn();
    let before = ids.map(|id| desk.content(id));
    let mut turned = Display::new("main", 1600, 1000);
    turned.rotation = 90;
    turned.scale = 1.25;
    turned.x = -300;
    desk.wm.set_displays(vec![turned.clone()]);
    desk.turn();
    assert_eq!(turned.size(), Size::new(800, 1280));
    for id in ids {
        assert!(turned.area().covers(desk.content(id)));
    }
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    desk.turn();
    assert_eq!(ids.map(|id| desk.content(id)), before);
}

#[test]
fn a_window_can_be_sent_to_another_display() {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("tv", 1600)]);
    let a = desk.open("a");
    // The right half of the display.
    let half = Rect::new(800 + BORDER, BORDER + TITLE, 800, 1000);
    let half = Rect {
        width: half.width - 2 * BORDER,
        height: half.height - 2 * BORDER - TITLE,
        ..half
    };
    desk.wm.move_to(a, half.origin());
    desk.wm.resize_to(a, half.size());
    desk.turn();
    assert_eq!(desk.content(a), half);
    let dialog = desk.dialog(a, true);
    desk.wm.send_to_display(dialog, "tv").unwrap();
    desk.turn();
    let there = desk.wm.drawn()[0].outer;
    assert_eq!(there, Rect::new(1600 + 640, 0, 640, 800));
    let over = desk.wm.drawn()[1].outer;
    assert_eq!(there.x + there.width / 2, over.x + over.width / 2);
    desk.wm.close(dialog);

    assert_eq!(desk.wm.display_beside(a, Side::Right), None);
    assert_eq!(desk.wm.display_beside(a, Side::Left).unwrap().name, "main");
    assert_eq!(desk.wm.other_display(a).unwrap().name, "main");
    desk.wm.send_to_display(a, "main").unwrap();
    desk.turn();
    assert_eq!(desk.content(a), half, "exactly as before");

    desk.wm.toggle_maximized(a);
    desk.wm.send_to_display(a, "tv").unwrap();
    desk.turn();
    assert!(desk.info(a).maximized);
    assert_eq!(desk.content(a).width, 1280, "it fills the other one now");
    desk.wm.set_fullscreen(a, true, None);
    desk.wm.send_to_display(a, "main").unwrap();
    desk.turn();
    assert_eq!(desk.wm.covering("main"), Some(a));
    desk.wm.set_fullscreen(a, false, None);
    desk.wm.toggle_maximized(a);
    desk.turn();
    assert_eq!(desk.content(a), half);
    assert_eq!(desk.wm.send_to_display(a, "gone"), Err(Refusal::NoDisplay));
}

#[test]
fn a_window_that_is_larger_than_the_other_display_fits_on_it_and_gets_its_size_back() {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("tv", 1600)]);
    let a = desk.open("a");
    desk.wm.resize_to(a, Size::new(1900, 990));
    desk.wm.move_to(a, Point::new(-300, 40));
    desk.turn();
    let before = desk.content(a);
    desk.wm.send_to_display(a, "tv").unwrap();
    desk.turn();
    let tv = desk.wm.displays()[1].area();
    assert!(tv.covers(desk.wm.drawn()[0].outer));
    desk.wm.send_to_display(a, "main").unwrap();
    desk.turn();
    assert_eq!(desk.content(a), before);
    // A calculator is as large everywhere, and stays in its corner.
    let size = Size::new(200, 150);
    let b = desk.open_as(NewWindow {
        size,
        hints: limits(size, size),
        ..new("calculator")
    });
    let corner = Point::new(1600 - BORDER, 1000 - BORDER).minus(Point::new(200, 150));
    desk.wm.move_to(b, corner);
    desk.turn();
    desk.wm.send_to_display(b, "tv").unwrap();
    desk.turn();
    let there = desk.content(b);
    assert_eq!(there.size(), size);
    assert_eq!(
        (there.right(), there.bottom()),
        (2880 - BORDER, 800 - BORDER)
    );
}

/// The taskbar is in between, and beside the lower display is nothing.
#[test]
fn a_window_that_is_dragged_from_one_display_to_another_never_jumps() {
    let below = Display {
        x: 300,
        y: 1000,
        ..Display::new("below", 1280, 800)
    };
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), below]);
    desk.wm.reserve("main", Insets::new(0, 0, 0, 30));
    let a = desk.open("a");
    desk.wm.move_to(a, Point::new(260, 600));
    desk.turn();
    let from = desk.title(a);
    let start = desk.content(a);
    assert!(desk.wm.begin_move(a, from));
    for way in 0..500 {
        desk.wm.drag_to(from.plus(Point::new(0, way)));
        desk.turn();
        assert_eq!(desk.content(a), start.moved(Point::new(0, way)));
    }
    desk.wm.end_drag();
    desk.turn();
    assert_eq!(desk.wm.display_of(a).unwrap().name, "below");

    // Let go behind the taskbar, its title comes back into sight.
    let from = desk.title(a);
    desk.drag(a, from, Point::new(from.x, 985));
    let title = desk.info(a).title_bar;
    let seen = |display: &Display| title.common(display.usable());
    let seen: Vec<_> = desk.wm.displays().iter().filter_map(seen).collect();
    assert!(seen.iter().any(|seen| seen.height >= 12), "{title:?}");
}

/// Such as an app that rounds to other pixels at the scale of the next display.
#[test]
fn an_app_that_changes_its_size_while_it_is_dragged_keeps_it() {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("tv", 1600)]);
    let a = desk.open("a");
    let from = desk.title(a);
    desk.wm.begin_move(a, from);
    desk.wm.drag_to(from.plus(Point::new(1000, 0)));
    desk.turn();
    let corner = desk.content(a).origin();
    desk.wm.committed(a, Size::new(380, 290), true);
    desk.wm.take_changes();
    assert_eq!(desk.content(a).origin(), corner);
    desk.wm.drag_to(from.plus(Point::new(1010, 0)));
    let changes = desk.wm.take_changes();
    assert!(
        changes
            .asks
            .iter()
            .all(|(_, ask)| ask.size == Some(Size::new(380, 290))),
        "nobody asks for the old size: {:?}",
        changes.asks
    );
    assert_eq!(
        desk.content(a),
        Rect::at(corner.plus(Point::new(10, 0)), Size::new(380, 290))
    );
}

#[test]
fn a_display_that_goes_ends_a_resize_and_a_drag_goes_on() {
    let main = || Display::new("main", 1600, 1000);
    let mut desk = Desk::with(vec![main(), second("tv", 1600)]);
    let a = desk.open_as(NewWindow {
        display: Some("tv".into()),
        ..new("a")
    });
    let before = desk.content(a);
    let corner = Point::new(before.right(), before.bottom());
    assert!(desk.wm.begin_resize(a, corner, BOTTOM_RIGHT));
    desk.wm.set_displays(vec![main()]);
    desk.turn();
    assert_eq!(desk.wm.dragging(), None);
    desk.wm.drag_to(Point::new(1599, 700));
    desk.turn();
    assert_eq!(desk.content(a).size(), before.size());

    desk.wm.set_displays(vec![main(), second("tv", 1600)]);
    desk.turn();
    assert_eq!(desk.content(a), before);
    let from = desk.title(a);
    assert!(desk.wm.begin_move(a, from));
    desk.wm.set_displays(vec![main()]);
    desk.turn();
    // The pointer is on the display that is left, and holds the title where it did.
    desk.wm.drag_to(Point::new(1000, 500));
    desk.turn();
    assert_eq!(desk.title(a), Point::new(1000, 500));
}

// Remembered places

#[test]
fn a_folder_opens_where_it_was_at_its_size() {
    let mut desk = Desk::new();
    let music = desk.open_as(folder("~/Music"));
    desk.wm.move_to(music, Point::new(700, 300));
    desk.wm.resize_to(music, Size::new(520, 340));
    let changes = desk.turn();
    assert!(changes.places, "the file has to be written");
    let place = desk.content(music);
    desk.wm.close(music);
    let other = desk.open_as(folder("~/Projects"));
    assert_ne!(desk.content(other).origin(), place.origin());

    let saved = serde_json::to_string(&desk.wm.save_places()).unwrap();
    let mut desk = Desk::new();
    desk.wm
        .restore_places(serde_json::from_str(&saved).unwrap());
    let ask = desk.wm.first_ask(&NewWindow {
        size: Size::default(),
        ..folder("~/Music")
    });
    assert_eq!(ask.size, Some(place.size()), "the first picture has it");
    let ask = desk.wm.first_ask(&NewWindow {
        size: Size::default(),
        ..folder("~/New")
    });
    assert_eq!(ask.size, None);
    let again = desk.open_as(NewWindow {
        size: place.size(),
        ..folder("~/Music")
    });
    assert_eq!(desk.content(again), place);

    desk.wm.rename_key("explorer", "~/Music", "~/Sound");
    assert_eq!(desk.info(again).key.as_deref(), Some("~/Sound"));
    desk.wm.close(again);
    let renamed = desk.open_as(NewWindow {
        size: place.size(),
        ..folder("~/Sound")
    });
    assert_eq!(desk.content(renamed), place);
}

#[test]
fn a_second_window_of_an_app_does_not_hide_the_first() {
    let mut desk = Desk::new();
    let a = desk.open("editor");
    desk.wm.move_to(a, Point::new(300, 200));
    desk.turn();
    let b = desk.open("editor");
    assert_ne!(desk.content(a).origin(), desk.content(b).origin());
    desk.wm.close(b);
    desk.wm.close(a);
    let c = desk.open("editor");
    assert_eq!(desk.content(c).origin(), Point::new(300, 200));
}

#[test]
fn the_place_on_a_display_that_is_gone_is_not_forgotten() {
    let both = || vec![Display::new("main", 1600, 1000), second("desk", 1600)];
    let mut desk = Desk::with(both());
    let a = desk.open_as(folder("~"));
    desk.wm.move_to(a, Point::new(2000, 300));
    desk.turn();
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    desk.wm.close(a);
    let a = desk.open_as(folder("~"));
    assert!(desk.wm.displays()[0].area().covers(desk.content(a)));
    desk.wm.set_displays(both());
    desk.turn();
    assert_eq!(desk.content(a).origin(), Point::new(2000, 300));
}

// Hits

#[test]
fn every_part_of_a_window_can_be_hit() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let content = desk.content(a);
    let hit = |x, y| desk.wm.hit(Point::new(x, y));
    let at = |hit: Option<Hit>| hit.map(|hit| hit.part);
    assert_eq!(at(hit(content.x + 5, content.y + 5)), Some(Part::Content));
    assert_eq!(at(hit(content.x + 5, content.y - 10)), Some(Part::Title));
    assert_eq!(
        at(hit(content.x + 150, content.y - TITLE - 1)),
        Some(Part::Border(edges(false, true, false, false)))
    );
    assert_eq!(
        at(hit(content.x - 1, content.y - TITLE)),
        Some(Part::Border(TOP_LEFT)),
        "beside the title bar, near the corner"
    );
    assert_eq!(
        at(hit(content.right() + BORDER + 2, content.y + 150)),
        Some(Part::Border(RIGHT)),
        "a little outside still counts"
    );
    assert_eq!(hit(content.right() + BORDER + 3, content.y + 150), None);
    assert_eq!(
        at(hit(content.right() + 1, content.bottom() - 5)),
        Some(Part::Border(BOTTOM_RIGHT))
    );
}

#[test]
fn what_lies_behind_can_be_asked_for() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.wm.move_to(b, desk.content(a).origin());
    desk.turn();
    let at = desk.content(a).origin().plus(Point::new(50, 50));
    let hits: Vec<WindowId> = desk.wm.hits(at).map(|hit| hit.window).collect();
    assert_eq!(hits, [b, a]);
}

// Changes

#[test]
fn nothing_changed_means_nothing_to_do() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    assert!(desk.wm.take_changes().is_empty());
    desk.wm.activate(b);
    desk.wm.set_title(b, "b");
    desk.wm.committed(b, desk.content(b).size(), true);
    let at = desk.content(a).origin();
    desk.wm.move_to(a, at.plus(Point::new(10, 0)));
    desk.wm.move_to(a, at);
    desk.wm.activate(a);
    desk.wm.activate(b);
    let changes = desk.wm.take_changes();
    assert!(changes.damage.is_empty(), "{changes:?}");
    assert!(changes.asks.is_empty() && changes.changed.is_empty());
}

#[test]
fn only_what_changed_is_drawn_again() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.wm.move_to(a, Point::new(100, 100));
    desk.wm.move_to(b, Point::new(900, 100));
    desk.turn();

    desk.wm.set_title(a, "another");
    let changes = desk.turn();
    assert_eq!(changes.changed, [a]);
    let content = desk.content(a);
    let near = content.grown(frames().normal.border);
    for piece in &changes.damage {
        assert!(
            near.covers(*piece) && piece.common(content).is_none(),
            "{piece:?}"
        );
    }
    assert!(!changes.damage.is_empty());

    desk.wm.activate(a);
    let changes = desk.turn();
    assert_eq!(changes.active, Some((Some(b), Some(a))));
    assert_eq!(changes.changed, [a, b]);
    assert!(changes.moved.is_empty() && changes.shown.is_empty());
    for id in [a, b] {
        let content = desk.content(id);
        assert!(
            changes
                .damage
                .iter()
                .all(|piece| piece.common(content).is_none())
        );
    }
}

#[test]
fn raising_a_window_draws_only_what_was_covered() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.wm.move_to(a, Point::new(100, 100));
    desk.wm.move_to(b, Point::new(400, 300));
    desk.turn();
    desk.wm.activate(a);
    let changes = desk.turn();
    let both = desk.content(a).common(desk.content(b)).unwrap();
    assert!(changes.damage.iter().any(|piece| piece.covers(both)));
    let inside = Point::new(110, 110);
    assert!(!changes.damage.iter().any(|piece| piece.contains(inside)));
}

// Replacing the desktop in place

#[test]
fn a_new_compositor_puts_every_window_back() {
    let mut desk = Desk::new();
    let docs = desk.open_as(folder("~/Documents"));
    let music = desk.open_as(folder("~/Music"));
    let editor = desk.open("editor");
    let dialog = desk.dialog(editor, true);
    let large = desk.open("browser");
    let hidden = desk.open("chat");
    desk.wm
        .move_to(music, desk.content(docs).origin().plus(Point::new(30, 0)));
    desk.wm.toggle_maximized(large);
    desk.wm.minimize(hidden);
    desk.wm.activate(editor);
    desk.turn();
    let before: Vec<Info> = desk.wm.windows().collect();
    let order = desk.visible();

    let text = serde_json::to_string(&desk.wm.save()).unwrap();
    let mut wm = Wm::restore(serde_json::from_str(&text).unwrap());
    wm.set_frames(frames());
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let mut desk = Desk {
        wm,
        seen: Vec::new(),
    };
    desk.turn();
    assert_eq!(desk.wm.missing().count(), 6);
    assert_eq!(desk.wm.windows().count(), 0, "nobody is there yet");
    assert_eq!(desk.wm.active(), None);
    let half: SavedWindows = desk.wm.save();
    assert_eq!(
        serde_json::to_string(&half).unwrap(),
        text,
        "nothing is lost if it is replaced again now"
    );

    // The apps come back in any order.
    for old in before.iter().rev() {
        let id = desk.open_as(NewWindow {
            app: old.app.to_string(),
            key: old.key.as_deref().map(str::to_owned),
            title: old.title.to_string(),
            modal: old.modal,
            size: old.content.size(),
            ..NewWindow::default()
        });
        assert_eq!(id, old.id);
    }
    assert_eq!(desk.wm.missing().count(), 0);
    assert_eq!(desk.visible(), order);
    assert_eq!(desk.wm.active(), Some(dialog));
    for old in before {
        let new = desk.info(old.id);
        assert_eq!(new.content, old.content, "{}", old.title);
        assert_eq!(new.minimized, old.minimized);
        assert_eq!(new.parent, old.parent);
        assert_eq!(new.maximized, old.maximized);
    }
    let next = desk.open("one more");
    assert!(next > hidden, "no ID is used twice");
}

#[test]
fn a_choice_after_the_restart_wins_over_the_old_focus() {
    let mut desk = Desk::new();
    desk.open("a");
    desk.open("b");
    let saved = desk.wm.save();
    let mut desk = Desk::new();
    desk.wm = Wm::restore(saved);
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let a = desk.open("a");
    assert_eq!(desk.wm.active(), Some(a), "until the other one is back");
    let mut undecided = desk.wm.clone();
    desk.wm.activate(a);
    let b = desk.open("b");
    assert_eq!(desk.wm.active(), Some(a));
    assert_eq!(desk.visible(), [b, a]);

    assert_eq!(undecided.open(new("b")), b);
    assert_eq!(undecided.active(), Some(b));
    undecided.minimize(b);
    assert_eq!(undecided.active(), Some(a));
    undecided.close(b);
    assert_eq!(undecided.active(), Some(a));
}

#[test]
fn a_window_with_a_number_never_takes_the_place_of_another() {
    let numbered = |number, title: &str| NewWindow {
        number: Some(number),
        title: title.into(),
        ..new("terminal")
    };
    let mut desk = Desk::new();
    let one = desk.open_as(numbered(1, "~"));
    let two = desk.open_as(numbered(2, "~"));
    let saved = serde_json::to_string(&desk.wm.save()).unwrap();
    let mut wm = Wm::restore(serde_json::from_str(&saved).unwrap());
    // In the other order, and with titles that say nothing or the wrong thing.
    assert_eq!(wm.open(numbered(2, "top")), two);
    assert_eq!(wm.open(numbered(1, "~")), one);
    // The desktop before this one gave no numbers.
    let mut desk = Desk::new();
    let old = desk.open("terminal");
    let mut wm = Wm::restore(desk.wm.save());
    assert_eq!(wm.open(numbered(7, "terminal")), old);
}

/// After an update, the apps connect in any order. What `Alt+Tab` goes through is still what the owner used last.
#[test]
fn the_order_of_use_outlives_a_restart() {
    let mut desk = Desk::new();
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|app| desk.open(app));
    let saved = serde_json::to_string(&desk.wm.save()).unwrap();
    let mut wm = Wm::restore(serde_json::from_str(&saved).unwrap());
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    for app in ["b", "a", "d", "c"] {
        wm.open(new(app));
    }
    assert_eq!(wm.active(), Some(d));
    assert_eq!(wm.all_by_use(), [d, c, b, a]);
    // If the active one stays away, the one that stands in for it is the one in use.
    let mut wm = Wm::restore(serde_json::from_str(&saved).unwrap());
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    for app in ["a", "c", "b"] {
        wm.open(new(app));
    }
    wm.forget_missing();
    assert_eq!(wm.active(), wm.all_by_use().first().copied());
}

#[test]
fn windows_that_do_not_come_back_are_forgotten() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    desk.dialog(a, true);
    desk.open("b");
    let mut wm = Wm::restore(desk.wm.save());
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let dialog = wm.open(NewWindow {
        modal: true,
        ..new("dialog")
    });
    wm.forget_missing();
    assert_eq!(wm.missing().count(), 0);
    assert_eq!(wm.active(), Some(dialog));
    assert_eq!(wm.info(dialog).unwrap().parent, None);
}

#[test]
fn files_of_other_versions_are_read_as_far_as_possible() {
    let saved: SavedWindows = serde_json::from_str(
        r#"{"version": 9, "tiles": [], "windows": [
            {"id": 3, "app": "explorer", "key": "~", "color": "blue", "spot": {
                "display": "main", "x": 100, "y": 80, "width": 300.4, "height": 200,
                "display-width": 1600, "display-height": 1000, "depth": 1}},
            {"id": 4, "app": "chat", "spot": "somewhere"}]}"#,
    )
    .unwrap();
    let mut desk = Desk::new();
    desk.wm = Wm::restore(saved);
    desk.wm.set_frames(frames());
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let files = desk.open_as(folder("~"));
    assert_eq!(files, WindowId(3));
    assert_eq!(desk.content(files), Rect::new(100, 80, 300, 200));
    let chat = desk.open("chat");
    assert_eq!(chat, WindowId(4), "it only forgot where it was");
    assert_eq!(desk.content(chat).size(), Size::new(400, 300));
    assert!(desk.wm.displays()[0].area().covers(desk.content(chat)));

    let places: SavedPlaces = serde_json::from_str(r#"{"places": [{"app": 5}, {}]}"#).unwrap();
    assert!(places.places.is_empty());
    assert_eq!(desk.wm.first_ask(&new("x")), desk.wm.first_ask(&new("x")));
}

mod random {
    //! Long random sequences.

    use super::*;
    use proptest::prelude::*;

    #[derive(Debug, Clone)]
    enum Op {
        Open(Opening),
        Close(usize),
        Activate(usize),
        Click(i32, i32),
        Desktop,
        Minimize(usize),
        Restore(usize),
        ShowDesktop,
        Parent(usize, Option<usize>),
        Modal(usize, bool),
        Hints(usize, (i32, i32), (i32, i32), (i32, i32)),
        Title(usize, u8),
        Key(usize, Option<u8>),
        Rename(u8, u8),
        Attention(usize),
        Committed(usize, (i32, i32), bool),
        Frame(i32, i32),
        Maximize(usize, bool),
        Half(usize, bool),
        Fullscreen(usize, bool, Option<u8>),
        MoveTo(usize, (i32, i32)),
        ResizeTo(usize, (i32, i32)),
        SendToDisplay(usize, u8),
        Displays(Vec<(u8, i32, i32, u32, u32, u8, u8)>),
        Reserve(u8, i32, i32),
        BeginMove(usize),
        BeginResize(usize, u8),
        DragTo(i32, i32),
        /// To an edge of a display, where it may get a half.
        DragToEdge(usize, u8, u16),
        EndDrag,
        CancelDrag,
        Replace,
        ForgetMissing,
        Turn,
    }

    #[derive(Debug, Clone)]
    struct Opening {
        app: u8,
        key: Option<u8>,
        size: (i32, i32),
        parent: Option<usize>,
        flags: u8,
        display: Option<u8>,
    }

    fn length() -> impl Strategy<Value = i32> {
        prop_oneof![
            12 => 1..1500,
            1 => Just(0),
            1 => any::<i32>(),
        ]
    }

    fn position() -> impl Strategy<Value = i32> {
        prop_oneof![
            12 => -400..4000,
            1 => any::<i32>(),
        ]
    }

    fn opening() -> impl Strategy<Value = Opening> {
        (
            0..5u8,
            proptest::option::of(0..4u8),
            (length(), length()),
            proptest::option::weighted(0.3, 0..64usize),
            any::<u8>(),
            proptest::option::of(0..4u8),
        )
            .prop_map(|(app, key, size, parent, flags, display)| Opening {
                app,
                key,
                size,
                parent,
                flags,
                display,
            })
    }

    fn op() -> impl Strategy<Value = Op> {
        let id = || 0..64usize;
        let pair = || (length(), length());
        let spot = || (position(), position());
        let display = (
            0..4u8,
            -3000..3000i32,
            -3000..3000i32,
            1..4000u32,
            1..3000u32,
            0..6u8,
            0..4u8,
        );
        prop_oneof![
            10 => opening().prop_map(Op::Open),
            6 => id().prop_map(Op::Close),
            6 => id().prop_map(Op::Activate),
            6 => spot().prop_map(|(x, y)| Op::Click(x, y)),
            1 => Just(Op::Desktop),
            2 => id().prop_map(Op::Minimize),
            2 => id().prop_map(Op::Restore),
            3 => Just(Op::ShowDesktop),
            3 => (id(), proptest::option::weighted(0.8, id())).prop_map(|(a, b)| Op::Parent(a, b)),
            2 => (id(), any::<bool>()).prop_map(|(id, modal)| Op::Modal(id, modal)),
            2 => (id(), pair(), pair(), pair()).prop_map(|(id, a, b, c)| Op::Hints(id, a, b, c)),
            1 => (id(), any::<u8>()).prop_map(|(id, title)| Op::Title(id, title)),
            1 => (id(), proptest::option::of(0..4u8)).prop_map(|(id, key)| Op::Key(id, key)),
            1 => (0..4u8, 0..4u8).prop_map(|(from, to)| Op::Rename(from, to)),
            1 => id().prop_map(Op::Attention),
            6 => (id(), pair(), any::<bool>()).prop_map(|(id, size, up)| Op::Committed(id, size, up)),
            1 => (0..60i32, 0..60i32).prop_map(|(border, title)| Op::Frame(border, title)),
            4 => (id(), any::<bool>()).prop_map(|(id, on)| Op::Maximize(id, on)),
            4 => (id(), any::<bool>()).prop_map(|(id, left)| Op::Half(id, left)),
            2 => (id(), any::<bool>(), proptest::option::of(0..4u8)).prop_map(|(id, on, d)| Op::Fullscreen(id, on, d)),
            4 => (id(), spot()).prop_map(|(id, to)| Op::MoveTo(id, to)),
            4 => (id(), pair()).prop_map(|(id, to)| Op::ResizeTo(id, to)),
            2 => (id(), 0..4u8).prop_map(|(id, to)| Op::SendToDisplay(id, to)),
            3 => proptest::collection::vec(display, 0..4).prop_map(Op::Displays),
            1 => (0..4u8, 0..300i32, 0..300i32).prop_map(|(d, a, b)| Op::Reserve(d, a, b)),
            5 => id().prop_map(Op::BeginMove),
            5 => (id(), 0..16u8).prop_map(|(id, edges)| Op::BeginResize(id, edges)),
            10 => spot().prop_map(|(x, y)| Op::DragTo(x, y)),
            6 => (0..4usize, 0..3u8, any::<u16>()).prop_map(|(display, edge, along)| Op::DragToEdge(display, edge, along)),
            6 => Just(Op::EndDrag),
            2 => Just(Op::CancelDrag),
            1 => Just(Op::Replace),
            1 => Just(Op::ForgetMissing),
            12 => Just(Op::Turn),
        ]
    }

    /// The window logic, next to a plain list of what has to be there.
    struct Trial {
        wm: Wm,
        open: Vec<WindowId>,
        /// Put together from nothing but the changes.
        mirror: Mirror,
    }

    #[derive(Default)]
    struct Mirror {
        windows: std::collections::BTreeSet<WindowId>,
        visible: std::collections::BTreeSet<WindowId>,
        active: Option<WindowId>,
        told: std::collections::BTreeMap<WindowId, Ask>,
        drawn: Vec<Drawn>,
        displays: Vec<Display>,
    }

    impl Trial {
        fn new() -> Self {
            let mut wm = Wm::new();
            wm.set_frames(frames());
            wm.set_displays(vec![Display::new("0", 1600, 1000)]);
            Trial {
                wm,
                open: Vec::new(),
                mirror: Mirror::default(),
            }
        }

        fn pick(&self, index: usize) -> WindowId {
            match self.open.len() {
                0 => WindowId(9_999),
                // Now and then a window that is gone, or never was there.
                count if index > 60 => WindowId((index - 60 + count) as u64),
                count => self.open[index % count],
            }
        }

        fn apply(&mut self, op: Op) {
            let size = |(width, height)| Size::new(width, height);
            let point = |(x, y)| Point::new(x, y);
            let name = |display: u8| display.to_string();
            let key = |key: u8| ["~", "~/a", "~/a/b", "~/c"][usize::from(key % 4)];
            let wm = &mut self.wm;
            match op {
                Op::Open(opening) => return self.open(opening),
                Op::Close(id) => {
                    let id = self.pick(id);
                    self.wm.close(id);
                    self.open.retain(|other| *other != id);
                }
                Op::Activate(id) => {
                    let id = self.pick(id);
                    self.wm.activate(id);
                    if self.open.contains(&id) {
                        assert!(self.wm.active().is_some());
                    }
                }
                Op::Click(x, y) => {
                    if let Some(hit) = wm.hit(Point::new(x, y)) {
                        wm.activate(hit.window);
                    }
                }
                Op::Desktop => {
                    wm.activate_desktop();
                    assert_eq!(wm.active(), None);
                }
                Op::Minimize(id) => self.wm.minimize(self.pick(id)),
                Op::Restore(id) => self.wm.restore_window(self.pick(id)),
                Op::ShowDesktop => wm.toggle_desktop(),
                Op::Parent(id, parent) => {
                    let parent = parent.map(|parent| self.pick(parent));
                    self.wm.set_parent(self.pick(id), parent);
                }
                Op::Modal(id, modal) => self.wm.set_modal(self.pick(id), modal),
                Op::Hints(id, min, max, step) => {
                    let hints = Hints {
                        min: size(min),
                        max: size(max),
                        step: size(step),
                        ..Hints::default()
                    };
                    self.wm.set_hints(self.pick(id), hints);
                }
                Op::Title(id, title) => self.wm.set_title(self.pick(id), &title.to_string()),
                Op::Key(id, to) => self.wm.set_key(self.pick(id), to.map(key)),
                Op::Rename(from, to) => wm.rename_key("1", key(from), key(to)),
                Op::Attention(id) => self.wm.want_attention(self.pick(id)),
                Op::Committed(id, to, up) => self.wm.committed(self.pick(id), size(to), up),
                Op::Frame(border, title) => {
                    let side = |frame: Frame, border: i32| Frame {
                        border: Insets::new(border, border + title, border, border),
                        title,
                        ..frame
                    };
                    let all = frames();
                    wm.set_frames(Frames {
                        normal: side(all.normal, border),
                        maximized: side(all.maximized, 0),
                    });
                }
                Op::Maximize(id, on) => self.wm.set_maximized(self.pick(id), on),
                Op::Half(id, left) => {
                    let half = if left { Half::Left } else { Half::Right };
                    self.wm.to_half(self.pick(id), half);
                }
                Op::Fullscreen(id, on, display) => {
                    let display = display.map(name);
                    self.wm
                        .set_fullscreen(self.pick(id), on, display.as_deref());
                }
                Op::MoveTo(id, to) => self.wm.move_to(self.pick(id), point(to)),
                Op::ResizeTo(id, to) => self.wm.resize_to(self.pick(id), size(to)),
                Op::SendToDisplay(id, to) => {
                    let _ = self.wm.send_to_display(self.pick(id), &name(to));
                }
                Op::Displays(displays) => {
                    let displays = displays
                        .into_iter()
                        .map(|(id, x, y, width, height, scale, turn)| Display {
                            x,
                            y,
                            scale: [1.0, 1.25, 1.5, 2.0, 3.0, f64::NAN][usize::from(scale)],
                            rotation: u16::from(turn) * 90,
                            ..Display::new(name(id), width, height)
                        })
                        .collect();
                    wm.set_displays(displays);
                }
                Op::Reserve(display, side, top) => {
                    wm.reserve(&name(display), Insets::new(side, top, 0, 0));
                }
                Op::BeginMove(id) => {
                    let id = self.pick(id);
                    if let Some(info) = self.wm.info(id) {
                        let at = info.title_bar.origin().plus(Point::new(5, 5));
                        self.wm.begin_move(id, at);
                    }
                }
                Op::BeginResize(id, bits) => {
                    let id = self.pick(id);
                    let edges = edges(bits & 1 > 0, bits & 2 > 0, bits & 4 > 0, bits & 8 > 0);
                    if let Some(info) = self.wm.info(id) {
                        self.wm.begin_resize(id, info.content.origin(), edges);
                    }
                }
                Op::DragTo(x, y) => wm.drag_to(Point::new(x, y)),
                Op::DragToEdge(display, edge, along) => {
                    let all = wm.displays();
                    if let Some(display) = all.get(display % all.len().max(1)) {
                        let area = display.area();
                        let part =
                            |side: i32| (f64::from(side) * f64::from(along) / 65536.0) as i32;
                        let (x, y) = (area.x + part(area.width), area.y + part(area.height));
                        wm.drag_to(match edge {
                            0 => Point::new(area.x, y),
                            1 => Point::new(area.right() - 1, y),
                            _ => Point::new(x, area.y),
                        });
                    }
                }
                Op::EndDrag => wm.end_drag(),
                Op::CancelDrag => wm.cancel_drag(),
                Op::Replace => return self.replace(),
                Op::ForgetMissing => wm.forget_missing(),
                Op::Turn => return self.turn(),
            }
            self.check();
        }

        fn open(&mut self, opening: Opening) {
            let flag = |bit: u8| opening.flags & (1 << bit) != 0;
            let new = NewWindow {
                app: opening.app.to_string(),
                key: opening.key.map(|key| format!("~/{key}")),
                parent: opening.parent.map(|parent| self.pick(parent)),
                size: Size::new(opening.size.0, opening.size.1),
                display: opening.display.map(|display| display.to_string()),
                modal: flag(0),
                quiet: flag(1) && flag(2),
                maximized: flag(3) && flag(4),
                fullscreen: flag(5) && flag(6) && flag(7),
                ..NewWindow::default()
            };
            let before = self.wm.save();
            self.wm.first_ask(&new);
            assert_eq!(self.wm.save(), before, "asking opens nothing");
            let id = self.wm.open(new);
            assert!(!self.open.contains(&id), "{id} was given out twice");
            self.open.push(id);
            self.check();
        }

        /// The compositor stops, and another version takes over. Half of the apps are back at once.
        fn replace(&mut self) {
            let text = serde_json::to_string(&self.wm.save()).unwrap();
            let places = serde_json::to_string(&self.wm.save_places()).unwrap();
            let displays = self.wm.displays().to_vec();
            let before: Vec<Info> = self.wm.windows().collect();
            self.wm = Wm::restore(serde_json::from_str(&text).unwrap());
            self.wm
                .restore_places(serde_json::from_str(&places).unwrap());
            assert_eq!(serde_json::to_string(&self.wm.save()).unwrap(), text);
            assert_eq!(
                serde_json::to_string(&self.wm.save_places()).unwrap(),
                places
            );
            self.wm.set_frames(frames());
            self.wm.set_displays(displays);
            self.mirror = Mirror::default();
            self.open.clear();
            for old in before.into_iter().filter(|old| old.id.0 % 2 == 0) {
                self.open.push(self.wm.open(NewWindow {
                    app: old.app.to_string(),
                    key: old.key.as_deref().map(str::to_owned),
                    title: old.title.to_string(),
                    size: old.content.size(),
                    ..NewWindow::default()
                }));
            }
            self.check();
        }

        /// Takes the changes, and checks that they tell the whole story.
        fn turn(&mut self) {
            let changes = self.wm.take_changes();
            let mirror = &mut self.mirror;
            for id in &changes.opened {
                assert!(mirror.windows.insert(*id), "{id} opened twice");
            }
            for id in &changes.closed {
                assert!(mirror.windows.remove(id), "{id} closed twice");
                mirror.told.remove(id);
            }
            for id in &changes.shown {
                assert!(mirror.visible.insert(*id), "{id} was visible already");
            }
            for id in &changes.hidden {
                assert!(mirror.visible.remove(id), "{id} wasn't visible");
            }
            if let Some((from, to)) = changes.active {
                assert_eq!(mirror.active, from);
                mirror.active = to;
            }
            for (id, ask) in &changes.asks {
                mirror.told.insert(*id, *ask);
            }
            assert!(mirror.windows.iter().copied().eq(sorted(&self.open)));
            let visible = self.wm.windows().filter(|info| info.visible);
            assert!(
                mirror
                    .visible
                    .iter()
                    .copied()
                    .eq(visible.map(|info| info.id))
            );
            assert_eq!(mirror.active, self.wm.active());
            let drawn = self.wm.drawn();
            let displays = match self.wm.windows().any(|info| info.visible) {
                true => self.wm.displays().to_vec(),
                false => Vec::new(),
            };
            check_damage(&mirror.drawn, &drawn, &changes, &displays, mirror);
            mirror.drawn = drawn;
            mirror.displays = displays;
            for id in &self.open {
                if let (Some(told), Some(ask)) = (mirror.told.get(id), self.wm.ask(*id)) {
                    // The size may be missing in what was told, if the app chose it by itself.
                    assert_eq!(
                        Ask {
                            size: ask.size,
                            ..*told
                        },
                        ask
                    );
                }
            }

            for (id, ask) in changes.asks {
                if let Some(size) = ask.size.filter(|_| id.0 % 3 != 0) {
                    self.wm.committed(id, size, true);
                }
            }
            self.check();
        }

        fn check(&self) {
            self.wm.check().unwrap();
            let ids: Vec<WindowId> = self.wm.windows().map(|info| info.id).collect();
            assert_eq!(ids, sorted(&self.open), "no window is lost");
            let active: Vec<Info> = self.wm.windows().filter(|info| info.active).collect();
            assert!(active.len() <= 1);
            assert_eq!(active.first().map(|info| info.id), self.wm.active());
        }

        /// Every window can be brought to the front, seen and grabbed.
        fn check_all_reachable(&self) {
            for id in &self.open {
                let mut wm = self.wm.clone();
                wm.set_displays(vec![Display::new("last", 1024, 768)]);
                wm.activate(*id);
                wm.check().unwrap();
                let info = wm.info(*id).unwrap();
                assert!(info.visible, "{info:?}");
                let area = Rect::new(0, 0, 1024, 768);
                let seen = if info.title_bar.is_empty() {
                    info.content.common(area)
                } else {
                    info.title_bar.common(area)
                };
                assert!(seen.is_some(), "{info:?} can't be grabbed");
            }
        }
    }

    fn sorted(ids: &[WindowId]) -> Vec<WindowId> {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    }

    /// Wherever the screen looks different, there is damage. What a spot looks like: which window, which part of it, and where
    /// in it.
    fn check_damage(
        before: &[Drawn],
        now: &[Drawn],
        changes: &Changes,
        displays: &[Display],
        mirror: &Mirror,
    ) {
        if displays != mirror.displays {
            return;
        }
        let look = |drawn: &[Drawn], at: Point| {
            let top = drawn
                .iter()
                .rev()
                .find(|drawn| drawn.whole().contains(at))?;
            let on_content = top.content.contains(at);
            let inside = at.minus(top.content.origin());
            // Around a window that fills the display it is black, active or not.
            let plain = on_content || top.fullscreen.is_some();
            Some((top.window, on_content, inside, plain || top.active))
        };
        let corners = |drawn: &Drawn| {
            [drawn.whole(), drawn.content, drawn.title]
                .into_iter()
                .flat_map(|piece| {
                    [
                        piece.origin(),
                        Point::new(piece.right() - 1, piece.bottom() - 1),
                        Point::new(piece.x + piece.width / 2, piece.y + piece.height / 2),
                        Point::new(piece.right(), piece.y),
                        Point::new(piece.x, piece.bottom()),
                    ]
                })
                .collect::<Vec<_>>()
        };
        for at in before.iter().chain(now).flat_map(corners) {
            if displays.iter().any(|display| display.area().contains(at))
                && look(before, at) != look(now, at)
            {
                assert!(
                    changes.damage.iter().any(|piece| piece.contains(at)),
                    "{at:?} looks different: {:?} and {:?}",
                    look(before, at),
                    look(now, at)
                );
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

        #[test]
        fn the_rules_hold_whatever_happens(ops in proptest::collection::vec(op(), 1..400)) {
            let mut trial = Trial::new();
            for op in ops {
                trial.apply(op);
            }
            trial.turn();
            trial.check_all_reachable();
        }

        #[test]
        fn no_file_can_break_the_rules(
            ops in proptest::collection::vec(op(), 1..60),
            cuts in proptest::collection::vec((any::<proptest::sample::Index>(), 0..12u8), 1..12),
        ) {
            let mut trial = Trial::new();
            for op in ops {
                trial.apply(op);
            }
            let mut saved = serde_json::to_value(trial.wm.save()).unwrap();
            for (index, with) in cuts {
                spoil(&mut saved, index, with);
            }
            let Ok(saved) = serde_json::from_value::<SavedWindows>(saved) else {
                // Only a file that holds something else altogether.
                return Ok(());
            };
            let mut wm = Wm::restore(saved.clone());
            wm.check().unwrap();
            wm.set_displays(vec![Display::new("0", 1600, 1000)]);
            for window in saved.windows {
                let id = wm.open(NewWindow {
                    app: window.app,
                    key: window.key,
                    size: Size::new(300, 200),
                    ..NewWindow::default()
                });
                wm.check().unwrap();
                wm.activate(id);
                wm.take_changes();
            }
            wm.forget_missing();
            wm.check().unwrap();
        }
    }

    /// Replaces one value somewhere in the file by another one.
    fn spoil(value: &mut serde_json::Value, index: proptest::sample::Index, with: u8) {
        fn count(value: &serde_json::Value) -> usize {
            1 + match value {
                serde_json::Value::Array(list) => list.iter().map(count).sum(),
                serde_json::Value::Object(map) => map.values().map(count).sum(),
                _ => 0,
            }
        }
        fn at<'a>(
            value: &'a mut serde_json::Value,
            index: &mut usize,
        ) -> Option<&'a mut serde_json::Value> {
            if *index == 0 {
                return Some(value);
            }
            *index -= 1;
            match value {
                serde_json::Value::Array(list) => {
                    list.iter_mut().find_map(|value| at(value, index))
                }
                serde_json::Value::Object(map) => {
                    map.values_mut().find_map(|value| at(value, index))
                }
                _ => None,
            }
        }
        // Not the file as a whole.
        let mut index = 1 + index.index((count(value) - 1).max(1));
        if let Some(place) = at(value, &mut index) {
            *place = match with {
                0 => serde_json::Value::Null,
                1 => serde_json::json!(-1),
                2 => serde_json::json!(u64::MAX),
                3 => serde_json::json!(1e300),
                4 => serde_json::json!("text"),
                5 => serde_json::json!([]),
                6 => serde_json::json!({}),
                7 => serde_json::json!(true),
                8 => serde_json::json!(i32::MAX),
                n => serde_json::json!(n - 8),
            };
        }
    }

    /// One very long session, always the same one.
    #[test]
    fn a_day_of_use_leaves_nothing_behind() {
        use proptest::strategy::ValueTree;
        use proptest::test_runner::TestRunner;
        let mut runner = TestRunner::deterministic();
        let ops = op();
        let mut trial = Trial::new();
        for _ in 0..30_000 {
            let op = ops.new_tree(&mut runner).unwrap().current();
            trial.apply(op);
            // Nobody has more windows than this.
            while trial.open.len() > 25 {
                trial.apply(Op::Close(0));
            }
        }
        trial.wm.forget_missing();
        while !trial.open.is_empty() {
            trial.apply(Op::Close(0));
        }
        trial.turn();
        assert_eq!(trial.wm.save().windows.len(), 0);
        assert_eq!(trial.wm.active(), None);
        assert!(trial.wm.drawn().is_empty());
    }
}
