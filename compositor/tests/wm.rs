//! Windows, stacks, workspaces and displays, without a compositor around them.
//!
//! The first part goes through the promises one by one, with frames of made-up sizes: a border of 4 and tabs of 20 by 100. The
//! second part does thousands of things at random and checks after each one that the rules in `src/wm/mod.rs` hold.

use doma_compositor::wm::{
    Ask, Changes, Direction, Display, Drawn, Edges, Frame, Hints, Hit, Info, Insets, NewWindow,
    Part, Point, Rect, Refusal, SavedPlaces, SavedWindows, Size, Take, WindowId, Wm,
};

const BORDER: i32 = 4;
const TAB: Size = Size::new(100, 20);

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

/// The compositor around the window logic, as far as it matters here: it lays out frames and answers for well-behaved apps.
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
        wm.set_usual_frame(frame(&[]), tab_at(0));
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

    /// One turn of the loop: frames are laid out, and every app draws what it was asked for.
    fn turn(&mut self) -> Changes {
        let mut all = self.frames();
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
            let more = self.frames();
            all = join(all, more);
        }
        self.seen.push(all.clone());
        all
    }

    fn frames(&mut self) -> Changes {
        let mut all = self.wm.take_changes();
        for stack in all.frames.clone() {
            if let Some(info) = self.wm.stack_info(stack) {
                let tabs: Vec<WindowId> = info.tabs.iter().map(|tab| tab.window).collect();
                self.wm.set_frame(stack, frame(&tabs));
            }
        }
        let more = self.wm.take_changes();
        all = join(all, more);
        all
    }

    fn info(&self, id: WindowId) -> Info {
        self.wm.info(id).expect("the window is there")
    }

    fn content(&self, id: WindowId) -> Rect {
        self.info(id).content
    }

    /// The middle of a window's tab.
    fn tab(&self, id: WindowId) -> Point {
        let tab = self.info(id).tab;
        Point::new(tab.x + tab.width / 2, tab.y + tab.height / 2)
    }

    fn drag(&mut self, id: WindowId, from: Point, to: Point) {
        assert!(self.wm.begin_move(id, from, Take::Stack));
        self.wm.drag_to(to);
        self.wm.end_drag();
        self.turn();
    }

    /// Puts `id` onto the tab of `onto`, with the mouse.
    fn stack(&mut self, id: WindowId, onto: WindowId) {
        let onto = self.info(onto).tab;
        self.drag(id, self.tab(id), Point::new(onto.right() - 2, onto.y + 5));
    }

    fn tabs(&self, id: WindowId) -> Vec<WindowId> {
        let stack = self.wm.stack_info(self.info(id).stack).unwrap();
        stack.tabs.iter().map(|tab| tab.window).collect()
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
    first.frames.extend(next.frames);
    first.damage.extend(next.damage);
    first.asks.extend(next.asks);
    first.active = next.active.or(first.active);
    first.workspace = next.workspace.or(first.workspace);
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
        ..new("files")
    }
}

fn tab_at(index: i32) -> Rect {
    Rect::new(
        -BORDER + index * TAB.width,
        -BORDER - TAB.height,
        TAB.width,
        TAB.height,
    )
}

fn frame(windows: &[WindowId]) -> Frame {
    Frame {
        border: Insets::new(BORDER, BORDER, BORDER, BORDER),
        tabs: (0..)
            .zip(windows)
            .map(|(at, id)| (*id, tab_at(at)))
            .collect(),
        margin: 3,
        corner: 16,
        smallest: Size::new(80, 40),
        ..Frame::default()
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
    let a = desk.open("files");
    let b = desk.open("editor");
    assert_eq!(desk.wm.active(), Some(b));
    assert_eq!(desk.visible(), [a, b]);
    assert!(desk.info(b).active && !desk.info(a).active);
    let area = desk.wm.displays()[0].area();
    for drawn in desk.wm.drawn() {
        assert!(drawn.pieces().all(|piece| area.covers(piece)));
    }
}

#[test]
fn a_window_nobody_asked_for_opens_behind_and_is_marked() {
    let mut desk = Desk::new();
    let a = desk.open("files");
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
    let a = desk.open("files");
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

#[test]
fn a_window_in_the_back_goes_behind_all_others() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    let c = desk.open("c");
    desk.wm.send_to_back(c);
    assert_eq!(desk.visible(), [c, a, b]);
    assert_eq!(desk.wm.active(), Some(b));
}

// Dialogs

#[test]
fn a_dialog_opens_over_the_middle_of_its_window_and_stays_in_front_of_it() {
    let mut desk = Desk::new();
    let a = desk.open("files");
    let b = desk.open("editor");
    desk.wm.activate(a);
    let dialog = desk.dialog(a, false);
    let (window, over) = (desk.content(a), desk.content(dialog));
    assert_eq!(window.x + window.width / 2, over.x + over.width / 2);
    desk.wm.activate(b);
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [b, a, dialog]);
    assert_eq!(desk.wm.active(), Some(a), "it isn't modal");
}

#[test]
fn a_modal_dialog_comes_first() {
    let mut desk = Desk::new();
    let a = desk.open("files");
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
    let a = desk.open("files");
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
    let a = desk.open("files");
    let dialog = desk.dialog(a, false);
    desk.wm.send_to_workspace(dialog, 2).unwrap();
    assert_eq!(desk.info(a).workspace, 2);
    assert!(desk.visible().is_empty());
    desk.wm.switch_workspace(2).unwrap();
    assert_eq!(desk.visible(), [a, dialog]);
    desk.wm.minimize(dialog);
    assert!(desk.info(a).minimized && desk.info(dialog).minimized);
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [a, dialog]);
}

#[test]
fn a_dialog_of_a_hidden_window_never_pulls_it_into_view() {
    let mut desk = Desk::new();
    let a = desk.open("mail");
    desk.wm.send_to_workspace(a, 1).unwrap();
    let b = desk.open("editor");
    let dialog = desk.dialog(a, true);
    assert_eq!(desk.wm.workspace(), 0);
    assert_eq!(desk.wm.active(), Some(b));
    assert!(desk.info(dialog).attention);
    desk.wm.activate(dialog);
    assert_eq!(desk.wm.workspace(), 1);
    assert_eq!(desk.visible(), [a, dialog]);
}

#[test]
fn dialogs_go_on_without_their_window() {
    let mut desk = Desk::new();
    let a = desk.open("files");
    let middle = desk.dialog(a, false);
    let last = desk.dialog(middle, false);
    desk.wm.close(middle);
    assert_eq!(desk.info(last).parent, Some(a), "its parent's parent");
    desk.wm.send_to_workspace(a, 3).unwrap();
    desk.wm.close(a);
    assert_eq!(desk.info(last).parent, None);
    assert_eq!(desk.info(last).workspace, 3, "it stays where it was");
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

// Stacks

#[test]
fn dropping_a_tab_on_a_tab_makes_a_stack() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open_as(NewWindow {
        size: Size::new(500, 200),
        ..new("b")
    });
    let onto = desk.info(a).tab;
    assert!(desk.wm.begin_move(b, desk.tab(b), Take::Stack));
    desk.wm.drag_to(Point::new(onto.x + 90, onto.y + 5));
    let drop = desk
        .wm
        .drop_target()
        .expect("the target shows it beforehand");
    assert_eq!((drop.onto, drop.index), (desk.info(a).stack, 1));
    assert!(!desk.info(b).stacked, "not before the button is released");
    desk.wm.end_drag();
    desk.turn();

    assert_eq!(desk.tabs(a), [a, b]);
    assert!(desk.info(a).stacked && desk.info(b).stacked);
    assert_eq!(desk.visible(), [b], "only the one in front is seen");
    assert_eq!(desk.wm.active(), Some(b));
    assert_eq!(desk.content(a), desk.content(b), "one place, one size");
    assert_eq!(desk.content(b).size(), Size::new(400, 300));

    let hit = desk.wm.hit(desk.tab(a)).unwrap();
    assert_eq!((hit.window, hit.part), (a, Part::Tab));
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [a]);
    assert!(desk.wm.drop_target().is_none());
}

#[test]
fn a_tab_dropped_on_the_left_half_goes_first() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    let onto = desk.info(a).tab;
    desk.drag(b, desk.tab(b), Point::new(onto.x + 10, onto.y + 5));
    assert_eq!(desk.tabs(a), [b, a]);
}

#[test]
fn a_whole_stack_can_be_dropped_on_another() {
    let mut desk = Desk::new();
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|app| desk.open(app));
    desk.stack(b, a);
    desk.wm.move_to(c, Point::new(1000, 500));
    desk.turn();
    desk.stack(d, c);
    desk.stack(d, a);
    assert_eq!(
        desk.tabs(a),
        [a, c, d, b],
        "side by side, after the tab it was dropped on"
    );
    assert_eq!(desk.wm.active(), Some(d));
}

#[test]
fn only_a_tab_that_can_be_seen_takes_a_drop() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let cover = desk.open("cover");
    let c = desk.open("c");
    let tab = desk.tab(a);
    desk.wm.move_to(cover, Point::new(tab.x - 50, tab.y - 50));
    desk.turn();
    desk.drag(c, desk.tab(c), tab);
    assert!(!desk.info(c).stacked);
}

#[test]
fn moving_and_resizing_a_stack_concerns_all_of_it() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.stack(b, a);
    let before = desk.content(a);
    let tab = desk.tab(a);
    desk.drag(a, tab, tab.plus(Point::new(30, 40)));
    assert_eq!(desk.content(a), before.moved(Point::new(30, 40)));
    desk.wm.resize_to(b, Size::new(600, 350));
    desk.turn();
    assert_eq!(desk.content(a).size(), Size::new(600, 350));
    assert_eq!(desk.content(b), desk.content(a));
    assert_eq!(desk.wm.ask(a).unwrap().size, Some(Size::new(600, 350)));
}

#[test]
fn closing_a_tab_shows_the_one_that_was_used_before() {
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    let other = desk.open("other");
    desk.stack(b, a);
    desk.stack(c, a);
    desk.wm.activate(a);
    desk.wm.activate(c);
    desk.wm.close(c);
    assert_eq!(desk.wm.active(), Some(a), "not its neighbor");
    desk.wm.activate(other);
    desk.wm.close(a);
    assert_eq!(desk.wm.active(), Some(other));
    assert!(desk.visible().contains(&b));
    assert!(!desk.info(b).stacked);
}

#[test]
fn a_tab_changes_places_in_its_row_and_leaves_it_outside() {
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    desk.stack(b, a);
    desk.stack(c, a);
    desk.wm.move_tab(c, 2);
    desk.turn();
    assert_eq!(desk.tabs(a), [a, b, c]);
    let place = desk.content(a);

    let grip = desk.tab(a);
    assert!(desk.wm.begin_move(a, grip, Take::Tab));
    desk.wm.drag_to(grip.plus(Point::new(160, 3)));
    desk.turn();
    assert_eq!(desk.tabs(a), [b, a, c]);
    assert_eq!(desk.content(a), place, "the windows stay where they are");

    let out = grip.plus(Point::new(300, 200));
    desk.wm.drag_to(out);
    desk.turn();
    assert_eq!(desk.tabs(a), [a]);
    assert_eq!(desk.tabs(b), [b, c]);
    assert_eq!(desk.wm.active(), Some(a));
    assert!(desk.info(a).tab.contains(out), "the pointer still holds it");
    assert_eq!(desk.content(a).size(), place.size());
    desk.wm.drag_to(out.plus(Point::new(5, 5)));
    assert!(desk.info(a).tab.contains(out.plus(Point::new(5, 5))));

    desk.wm.cancel_drag();
    desk.turn();
    assert_eq!(desk.tabs(a), [a, b, c], "Esc puts it back where it was");
    assert_eq!(desk.content(a), place);
}

#[test]
fn dialogs_are_never_stacked() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    let dialog = desk.dialog(a, false);
    assert_eq!(desk.wm.stack(dialog, b, None), Err(Refusal::Dialog));
    assert_eq!(desk.wm.stack(b, dialog, None), Err(Refusal::Dialog));
    desk.drag(dialog, desk.tab(dialog), desk.tab(b));
    assert!(!desk.info(b).stacked);
    desk.wm.stack(b, a, None).unwrap();
    assert_eq!(desk.wm.stack(b, a, None), Err(Refusal::Same));
    desk.turn();
    assert_eq!(desk.visible(), [b], "a dialog is seen with its window");
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [a, dialog]);
    desk.wm.set_parent(a, Some(b));
    assert!(
        !desk.info(a).stacked,
        "a window that becomes a dialog leaves its stack"
    );
}

#[test]
fn a_window_that_becomes_a_dialog_while_it_is_dragged_stays_out_of_stacks() {
    // Pulled out of its stack, and Esc would put it back.
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    desk.stack(b, a);
    let grip = desk.tab(b);
    desk.wm.begin_move(b, grip, Take::Tab);
    desk.wm.drag_to(grip.plus(Point::new(0, 300)));
    desk.wm.set_parent(b, Some(c));
    desk.wm.cancel_drag();
    assert!(!desk.info(a).stacked && !desk.info(b).stacked);

    // Held over another tab.
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    desk.wm.begin_move(c, desk.tab(c), Take::Stack);
    desk.wm.drag_to(desk.tab(a));
    assert!(desk.wm.drop_target().is_some());
    desk.wm.set_parent(c, Some(b));
    desk.wm.end_drag();
    assert!(!desk.info(a).stacked && !desk.info(c).stacked);
}

#[test]
fn a_window_taken_out_of_a_stack_opens_next_to_it() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.stack(b, a);
    desk.wm.unstack(b);
    desk.turn();
    assert_eq!(desk.visible(), [a, b]);
    assert_eq!(desk.content(a).size(), desk.content(b).size());
    assert_ne!(desk.content(a).origin(), desk.content(b).origin());
}

#[test]
fn a_stack_respects_the_limits_of_all_its_windows() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.wm
        .set_hints(a, limits(Size::new(300, 200), Size::default()));
    desk.wm
        .set_hints(b, limits(Size::default(), Size::new(700, 500)));
    desk.stack(b, a);
    desk.wm.resize_to(a, Size::new(10, 10));
    desk.turn();
    assert_eq!(desk.content(b).size(), Size::new(300, 200));
    desk.wm.resize_to(a, Size::new(5000, 5000));
    desk.turn();
    assert_eq!(desk.content(a).size(), Size::new(700, 500));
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
    let changes = desk.frames();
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
    desk.frames();
    let corner = desk.content(a).origin();
    desk.wm.committed(a, Size::new(600, 400), true);
    assert_eq!(desk.content(a).origin(), corner, "now it grows by itself");
}

#[test]
fn resizing_works_at_any_window_of_a_stack() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.stack(b, a);
    let before = desk.content(b);
    desk.wm.begin_resize(a, before.origin(), TOP_LEFT);
    desk.wm.drag_to(before.origin().plus(Point::new(-90, -70)));
    let asks = desk.frames().asks;
    assert!(
        asks.iter().all(|(id, _)| *id == b),
        "the one behind waits: {asks:?}"
    );
    // The one in front follows late, and in steps.
    desk.wm.committed(b, Size::new(430, 330), true);
    assert_eq!(desk.content(b).right(), before.right());
    assert_eq!(desk.content(b).bottom(), before.bottom());
    desk.wm.committed(b, Size::new(490, 370), true);
    desk.wm.end_drag();
    let asks = desk.turn().asks;
    let size = Size::new(490, 370);
    assert!(
        asks.iter()
            .any(|(id, ask)| *id == a && ask.size == Some(size))
    );
    assert_eq!(desk.content(b).right(), before.right());
    assert_eq!(desk.content(a), desk.content(b));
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
    desk.frames();
    desk.wm.committed(a, Size::new(500, 300), true);
    for _ in 0..5 {
        let tab = desk.tab(a);
        desk.wm.begin_move(a, tab, Take::Stack);
        desk.wm.drag_to(tab.plus(Point::new(3, 3)));
        desk.wm.end_drag();
        desk.frames();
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
    let changes = desk.frames();
    assert_eq!(desk.content(a), Rect::at(corner, Size::new(450, 320)));
    assert!(changes.asks.is_empty(), "{:?}", changes.asks);
    let dialog = desk.dialog(a, false);
    desk.wm.committed(dialog, Size::new(300, 200), true);
    let (window, over) = (desk.content(a), desk.content(dialog));
    assert_eq!(window.x + window.width / 2, over.x + over.width / 2);
}

#[test]
fn part_of_the_tab_always_stays_within_reach() {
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
        let seen = desk.info(a).tab.common(area).expect("some of it is seen");
        assert!(seen.width >= 32 && seen.height >= 12, "{seen:?}");
        desk.drag(a, desk.tab(a), Point::new(x, y));
        assert!(desk.info(a).tab.common(area).is_some());
    }
}

// Zoom, minimize, fill the display

#[test]
fn zooming_fills_the_display_and_goes_back() {
    let mut desk = Desk::new();
    desk.wm.reserve("main", Insets::new(0, 0, 100, 0));
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.zoom(a);
    let changes = desk.turn();
    let (_, ask) = changes.asks[0];
    assert!(ask.zoomed);
    assert_eq!(
        desk.content(a),
        Rect::new(
            BORDER,
            BORDER + TAB.height,
            1500 - 2 * BORDER,
            1000 - 2 * BORDER - TAB.height
        ),
        "with its tab, and beside what is reserved"
    );
    desk.wm.zoom(a);
    desk.turn();
    assert_eq!(desk.content(a), before);
}

#[test]
fn zooming_goes_to_the_size_that_shows_everything() {
    let mut desk = Desk::new();
    let a = desk.open_as(NewWindow {
        hints: Hints {
            fit: Some(Size::new(640, 200)),
            ..Hints::default()
        },
        ..folder("~")
    });
    let before = desk.content(a);
    desk.wm.zoom(a);
    let changes = desk.turn();
    assert_eq!(
        desk.content(a),
        Rect::at(before.origin(), Size::new(640, 200))
    );
    assert!(!changes.asks[0].1.zoomed, "it doesn't fill anything");
    desk.wm.set_hints(
        a,
        Hints {
            fit: Some(Size::new(9000, 200)),
            ..Hints::default()
        },
    );
    desk.wm.zoom(a);
    desk.wm.zoom(a);
    desk.turn();
    let content = desk.content(a);
    assert_eq!(content.x, BORDER, "it moves over to make room");
    assert_eq!(content.right(), 1600 - BORDER);
}

#[test]
fn a_zoomed_window_that_was_moved_still_goes_back() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let before = desk.content(a);
    desk.wm.zoom(a);
    desk.turn();
    let zoomed = desk.content(a);
    let tab = desk.tab(a);
    desk.drag(a, tab, tab.plus(Point::new(50, 60)));
    assert_eq!(desk.content(a), zoomed.moved(Point::new(50, 60)));
    desk.wm.zoom(a);
    desk.turn();
    assert_eq!(desk.content(a), before);

    desk.wm.zoom(a);
    desk.turn();
    let corner = Point::new(desk.content(a).right(), desk.content(a).bottom());
    desk.wm.begin_resize(a, corner, BOTTOM_RIGHT);
    desk.wm.drag_to(corner);
    assert!(
        desk.info(a).zoomed,
        "a click on the corner isn't a resize yet"
    );
    desk.wm.drag_to(corner.plus(Point::new(-100, -100)));
    desk.wm.end_drag();
    assert!(!desk.info(a).zoomed);
}

#[test]
fn a_window_that_opens_zoomed_can_choose_its_size_later() {
    let mut desk = Desk::new();
    let wish = NewWindow {
        zoomed: true,
        size: Size::default(),
        ..new("browser")
    };
    let ask = desk.wm.first_ask(&wish);
    assert!(ask.zoomed);
    let size = ask.size.unwrap();
    let a = desk.open_as(NewWindow { size, ..wish });
    desk.wm.zoom(a);
    let changes = desk.frames();
    assert_eq!(changes.asks[0].1.size, None, "it may choose");
    desk.wm.committed(a, Size::new(900, 600), true);
    desk.turn();
    let content = desk.content(a);
    assert_eq!(content.size(), Size::new(900, 600));
    assert!(
        desk.wm.displays()[0]
            .area()
            .covers(content.grown(Insets::new(4, 24, 4, 4)))
    );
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
fn a_minimized_stack_is_only_in_the_deskbar() {
    let mut desk = Desk::new();
    let [a, b, c] = ["a", "b", "c"].map(|app| desk.open(app));
    desk.stack(b, a);
    let place = desk.content(b);
    desk.wm.minimize(b);
    let changes = desk.turn();
    assert_eq!(desk.visible(), [c]);
    assert_eq!(desk.wm.active(), Some(c), "the next one takes over");
    assert_eq!(changes.hidden, [b]);
    assert!(
        desk.info(a).minimized && desk.info(b).minimized,
        "all of it"
    );
    assert!(desk.wm.ask(b).unwrap().hidden, "it can stop drawing");
    desk.wm.activate(a);
    assert_eq!(desk.visible(), [c, a]);
    assert_eq!(desk.content(a), place);
}

#[test]
fn the_deskbar_hides_and_shows_all_windows_of_an_app() {
    let mut desk = Desk::new();
    let a = desk.open("files");
    let b = desk.open_as(folder("~/Music"));
    let c = desk.open("editor");
    desk.wm.minimize_app("files");
    assert_eq!(desk.visible(), [c]);
    desk.wm.restore_app("files");
    assert_eq!(desk.visible(), [a, c, b], "the one used last is in front");
    assert_eq!(desk.wm.active(), Some(b));
    assert_eq!(desk.wm.windows_of("files"), [b, a]);
    desk.wm.restore_app("nobody");
    assert_eq!(desk.wm.active(), Some(b));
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
    assert!(drawn.tabs.is_empty() && drawn.frame().next().is_none());
    let corner = desk.wm.hit(Point::new(1600, 0)).unwrap();
    assert_eq!(corner.part, Part::Content);
    assert!(!desk.wm.begin_move(a, Point::new(1700, 5), Take::Stack));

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

// Workspaces

#[test]
fn every_workspace_has_its_own_windows_and_focus() {
    let mut desk = Desk::new();
    let [a, b] = ["a", "b"].map(|app| desk.open(app));
    desk.wm.switch_workspace(1).unwrap();
    let changes = desk.turn();
    assert_eq!(changes.workspace, Some((0, 1)));
    assert_eq!(changes.hidden, [a, b]);
    assert_eq!(desk.wm.active(), None);
    let c = desk.open("c");
    desk.wm.switch_workspace(0).unwrap();
    assert_eq!(desk.wm.active(), Some(b));
    assert_eq!(desk.visible(), [a, b]);
    desk.wm.activate(c);
    assert_eq!(desk.wm.workspace(), 1, "a choice in the Deskbar goes there");
    assert_eq!(desk.wm.switch_workspace(9), Err(Refusal::NoWorkspace));
    assert_eq!(desk.wm.send_to_workspace(a, 4), Err(Refusal::NoWorkspace));
}

#[test]
fn a_window_that_is_being_moved_comes_along() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let b = desk.open("b");
    desk.wm.begin_move(b, desk.tab(b), Take::Stack);
    desk.wm.switch_workspace(2).unwrap();
    assert_eq!(desk.visible(), [b]);
    assert_eq!(desk.wm.active(), Some(b));
    desk.wm.end_drag();
    desk.wm.switch_workspace(0).unwrap();
    assert_eq!(desk.visible(), [a]);
}

#[test]
fn workspaces_are_laid_out_in_rows() {
    let mut wm = Wm::new();
    wm.set_workspaces(5, 3);
    let from = |wm: &mut Wm, at| {
        wm.switch_workspace(at).unwrap();
        [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ]
        .map(|way| wm.neighbor(way))
    };
    assert_eq!(from(&mut wm, 0), [None, Some(1), None, Some(3)]);
    assert_eq!(from(&mut wm, 2), [Some(1), None, None, None]);
    assert_eq!(from(&mut wm, 4), [Some(3), None, Some(1), None]);
}

#[test]
fn windows_of_a_workspace_that_goes_away_stay() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    desk.wm.send_to_workspace(a, 3).unwrap();
    desk.wm.set_workspaces(2, 2);
    assert_eq!(desk.info(a).workspace, 1);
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
    desk.wm.zoom(ids[1]);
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

/// An app can put a window anywhere. What is saved has to be what comes back.
#[test]
fn a_window_that_is_far_away_is_sent_and_saved_as_it_is() {
    let mut main = Display::new("main", 1600, 1000);
    main.x = 1000;
    let mut desk = Desk::with(vec![main, second("tv", 2600)]);
    let a = desk.open("a");
    desk.wm.move_to(a, Point::new(-1_048_000, 0));
    desk.wm.send_to_display(a, "tv").unwrap();
    let saved = desk.wm.save();
    assert_eq!(Wm::restore(saved.clone()).save(), saved);
}

#[test]
fn a_window_can_be_sent_to_another_display() {
    let mut desk = Desk::with(vec![Display::new("main", 1600, 1000), second("tv", 1600)]);
    let a = desk.open("a");
    let at = desk.content(a).origin();
    desk.wm.send_to_display(a, "tv").unwrap();
    desk.turn();
    assert_eq!(desk.wm.display_of(a).unwrap().name, "tv");
    assert_eq!(desk.content(a).origin(), at.plus(Point::new(1600, 0)));
    desk.wm.zoom(a);
    desk.wm.send_to_display(a, "main").unwrap();
    desk.turn();
    assert!(desk.content(a).width > 1500, "it fills the other one now");
    assert_eq!(desk.wm.send_to_display(a, "gone"), Err(Refusal::NoDisplay));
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

    desk.wm.rename_key("files", "~/Music", "~/Sound");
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
fn next_to_the_tab_there_is_nothing() {
    let mut desk = Desk::new();
    let a = desk.open("a");
    let content = desk.content(a);
    let hit = |x, y| desk.wm.hit(Point::new(x, y));
    let at = |hit: Option<Hit>| hit.map(|hit| hit.part);
    assert_eq!(at(hit(content.x + 5, content.y + 5)), Some(Part::Content));
    assert_eq!(at(hit(content.x + 5, content.y - 10)), Some(Part::Tab));
    assert_eq!(
        hit(content.x + 150, content.y - 15),
        None,
        "clicks go through"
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
    let near = content.grown(Insets::new(BORDER, BORDER + TAB.height, BORDER, BORDER));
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
    let zoomed = desk.open("browser");
    let away = desk.open("mail");
    let hidden = desk.open("chat");
    desk.stack(music, docs);
    desk.wm.zoom(zoomed);
    desk.wm.send_to_workspace(away, 2).unwrap();
    desk.wm.minimize(hidden);
    desk.wm.activate(editor);
    desk.turn();
    let before: Vec<Info> = desk.wm.windows().collect();
    let order = desk.visible();

    let text = serde_json::to_string(&desk.wm.save()).unwrap();
    let mut wm = Wm::restore(serde_json::from_str(&text).unwrap());
    wm.set_usual_frame(frame(&[]), tab_at(0));
    wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let mut desk = Desk {
        wm,
        seen: Vec::new(),
    };
    desk.turn();
    assert_eq!(desk.wm.missing().count(), 7);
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
        assert_eq!(new.workspace, old.workspace);
        assert_eq!(new.minimized, old.minimized);
        assert_eq!(new.parent, old.parent);
        assert_eq!(new.zoomed, old.zoomed);
        assert_eq!(new.stacked, old.stacked);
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
    desk.wm.send_to_workspace(two, 1).unwrap();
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
        r#"{"version": 9, "workspaces": 6, "tiles": [], "stacks": [
            {"windows": [{"id": 3, "app": "files", "key": "~", "color": "blue"}], "spot": {
                "display": "main", "x": 100, "y": 80, "width": 300.4, "height": 200,
                "display-width": 1600, "display-height": 1000, "depth": 1}},
            {"windows": [{"id": 4, "app": "chat"}], "spot": "somewhere"}]}"#,
    )
    .unwrap();
    let mut desk = Desk::new();
    desk.wm = Wm::restore(saved);
    desk.wm.set_usual_frame(frame(&[]), tab_at(0));
    desk.wm.set_displays(vec![Display::new("main", 1600, 1000)]);
    let files = desk.open_as(folder("~"));
    assert_eq!(files, WindowId(3));
    assert_eq!(desk.content(files), Rect::new(100, 80, 300, 200));
    let chat = desk.open("chat");
    assert_eq!(chat, WindowId(4), "it only forgot where it was");
    assert_eq!(desk.content(chat).size(), Size::new(400, 300));
    assert!(desk.wm.displays()[0].area().covers(desk.content(chat)));
    assert_eq!(desk.wm.workspaces(), 6);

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
        Back(usize),
        Minimize(usize),
        MinimizeApp(u8),
        RestoreApp(u8),
        Parent(usize, Option<usize>),
        Modal(usize, bool),
        Hints(usize, (i32, i32), (i32, i32), (i32, i32)),
        Title(usize, u8),
        Key(usize, Option<u8>),
        Rename(u8, u8),
        Attention(usize),
        Committed(usize, (i32, i32), bool),
        Stack(usize, usize, Option<usize>),
        Unstack(usize),
        MoveTab(usize, usize),
        Frame(usize, i32, i32),
        Zoom(usize),
        Fullscreen(usize, bool, Option<u8>),
        MoveTo(usize, (i32, i32)),
        ResizeTo(usize, (i32, i32)),
        SendToDisplay(usize, u8),
        SendToWorkspace(usize, u32),
        Workspace(u32),
        Workspaces(u32, u32),
        Displays(Vec<(u8, i32, i32, u32, u32, u8, u8)>),
        Reserve(u8, i32, i32),
        BeginMove(usize, bool),
        BeginResize(usize, u8),
        DragTo(i32, i32),
        DragOnto(usize),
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
            2 => id().prop_map(Op::Back),
            2 => id().prop_map(Op::Minimize),
            1 => (0..5u8).prop_map(Op::MinimizeApp),
            1 => (0..5u8).prop_map(Op::RestoreApp),
            3 => (id(), proptest::option::weighted(0.8, id())).prop_map(|(a, b)| Op::Parent(a, b)),
            2 => (id(), any::<bool>()).prop_map(|(id, modal)| Op::Modal(id, modal)),
            2 => (id(), pair(), pair(), pair()).prop_map(|(id, a, b, c)| Op::Hints(id, a, b, c)),
            1 => (id(), any::<u8>()).prop_map(|(id, title)| Op::Title(id, title)),
            1 => (id(), proptest::option::of(0..4u8)).prop_map(|(id, key)| Op::Key(id, key)),
            1 => (0..4u8, 0..4u8).prop_map(|(from, to)| Op::Rename(from, to)),
            1 => id().prop_map(Op::Attention),
            6 => (id(), pair(), any::<bool>()).prop_map(|(id, size, up)| Op::Committed(id, size, up)),
            6 => (id(), id(), proptest::option::of(0..6usize)).prop_map(|(a, b, at)| Op::Stack(a, b, at)),
            3 => id().prop_map(Op::Unstack),
            2 => (id(), 0..6usize).prop_map(|(id, at)| Op::MoveTab(id, at)),
            2 => (id(), 0..60i32, 0..400i32).prop_map(|(id, border, tab)| Op::Frame(id, border, tab)),
            4 => id().prop_map(Op::Zoom),
            2 => (id(), any::<bool>(), proptest::option::of(0..4u8)).prop_map(|(id, on, d)| Op::Fullscreen(id, on, d)),
            4 => (id(), spot()).prop_map(|(id, to)| Op::MoveTo(id, to)),
            4 => (id(), pair()).prop_map(|(id, to)| Op::ResizeTo(id, to)),
            2 => (id(), 0..4u8).prop_map(|(id, to)| Op::SendToDisplay(id, to)),
            3 => (id(), 0..6u32).prop_map(|(id, to)| Op::SendToWorkspace(id, to)),
            3 => (0..6u32).prop_map(Op::Workspace),
            1 => (0..8u32, 0..8u32).prop_map(|(count, columns)| Op::Workspaces(count, columns)),
            3 => proptest::collection::vec(display, 0..4).prop_map(Op::Displays),
            1 => (0..4u8, 0..300i32, 0..300i32).prop_map(|(d, a, b)| Op::Reserve(d, a, b)),
            5 => (id(), any::<bool>()).prop_map(|(id, tab)| Op::BeginMove(id, tab)),
            5 => (id(), 0..16u8).prop_map(|(id, edges)| Op::BeginResize(id, edges)),
            10 => spot().prop_map(|(x, y)| Op::DragTo(x, y)),
            6 => id().prop_map(Op::DragOnto),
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
        workspace: u32,
        told: std::collections::BTreeMap<WindowId, Ask>,
        drawn: Vec<Drawn>,
        displays: Vec<Display>,
    }

    impl Trial {
        fn new() -> Self {
            let mut wm = Wm::new();
            wm.set_usual_frame(frame(&[]), tab_at(0));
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
                Op::Back(id) => self.wm.send_to_back(self.pick(id)),
                Op::Minimize(id) => self.wm.minimize(self.pick(id)),
                Op::MinimizeApp(app) => wm.minimize_app(&name(app)),
                Op::RestoreApp(app) => wm.restore_app(&name(app)),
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
                        fit: (min.0 % 2 == 0).then_some(size(max)),
                        ..Hints::default()
                    };
                    self.wm.set_hints(self.pick(id), hints);
                }
                Op::Title(id, title) => self.wm.set_title(self.pick(id), &title.to_string()),
                Op::Key(id, to) => self.wm.set_key(self.pick(id), to.map(key)),
                Op::Rename(from, to) => wm.rename_key("1", key(from), key(to)),
                Op::Attention(id) => self.wm.want_attention(self.pick(id)),
                Op::Committed(id, to, up) => self.wm.committed(self.pick(id), size(to), up),
                Op::Stack(id, onto, index) => {
                    let _ = self.wm.stack(self.pick(id), self.pick(onto), index);
                }
                Op::Unstack(id) => self.wm.unstack(self.pick(id)),
                Op::MoveTab(id, index) => self.wm.move_tab(self.pick(id), index),
                Op::Frame(id, border, tab) => {
                    let Some(info) = self.wm.info(self.pick(id)) else {
                        return;
                    };
                    let tabs = self.wm.stack_info(info.stack).unwrap().tabs;
                    let tabs = (0..).zip(tabs).map(|(at, other)| {
                        (other.window, Rect::new(at * tab, -border - 20, tab, 20))
                    });
                    let sizes = Frame {
                        border: Insets::new(border, border, border, border),
                        tabs: tabs.collect(),
                        ..frame(&[])
                    };
                    self.wm.set_frame(info.stack, sizes);
                }
                Op::Zoom(id) => self.wm.zoom(self.pick(id)),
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
                Op::SendToWorkspace(id, to) => {
                    let _ = self.wm.send_to_workspace(self.pick(id), to);
                }
                Op::Workspace(to) => {
                    let _ = wm.switch_workspace(to);
                }
                Op::Workspaces(count, columns) => wm.set_workspaces(count, columns),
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
                Op::BeginMove(id, tab) => {
                    let id = self.pick(id);
                    let take = if tab { Take::Tab } else { Take::Stack };
                    if let Some(info) = self.wm.info(id) {
                        let at = info.tab.origin().plus(Point::new(5, 5));
                        self.wm.begin_move(id, at, take);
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
                Op::DragOnto(id) => {
                    if let Some(info) = self.wm.info(self.pick(id)) {
                        self.wm.drag_to(info.tab.origin().plus(Point::new(5, 5)));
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
                zoomed: flag(3) && flag(4),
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
            self.wm.set_usual_frame(frame(&[]), tab_at(0));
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
            if let Some((from, to)) = changes.workspace {
                assert_eq!(mirror.workspace, from);
                mirror.workspace = to;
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
            assert_eq!(mirror.workspace, self.wm.workspace());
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

            for stack in changes.frames {
                let info = self.wm.stack_info(stack).expect("the stack is there");
                assert!(self.wm.drawn().iter().any(|drawn| drawn.stack == stack));
                let tabs: Vec<WindowId> = info.tabs.iter().map(|tab| tab.window).collect();
                self.wm.set_frame(stack, frame(&tabs));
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
                let seen = if info.fullscreen || info.tab.is_empty() {
                    info.content.common(area)
                } else {
                    info.tab.common(area)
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
                .find(|drawn| drawn.pieces().any(|piece| piece.contains(at)))?;
            let on_content =
                top.content.contains(at) && !top.tabs.iter().any(|(_, tab)| tab.contains(at));
            let inside = at.minus(top.content.origin());
            // Around a window that fills the display it is black, active or not.
            let plain = on_content || top.fullscreen.is_some();
            Some((top.window, on_content, inside, plain || top.active))
        };
        let corners = |drawn: &Drawn| {
            drawn
                .pieces()
                .chain([drawn.content])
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
            for window in saved.stacks.into_iter().flat_map(|stack| stack.windows) {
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
        assert_eq!(trial.wm.save().stacks.len(), 0);
        assert_eq!(trial.wm.active(), None);
        assert!(trial.wm.drawn().is_empty());
    }
}
