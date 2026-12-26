//! Tabs and frames look like the approved design, do what they promise, and cost nothing while windows only move.

mod common;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use common::{
    app::{App, Seen},
    *,
};
use doma_compositor::{
    decor::{Answer, Decor, Dress, Paint, Pointer, Spot},
    options::Options,
    picture::Picture,
    seat::LEFT,
    tabs::Tabs,
    wm::{Frame, Point, Rect, Size, StackId, Take, WindowId, Wm},
};
use doma_look::LookPlace;
use doma_screens::protocol::Node;

/// The ground that the pictures of the design have.
const GROUND: [u8; 4] = [0x6f, 0x8a, 0x9e, 255];

/// The real tabs. From outside, one can see how many pictures they have painted.
struct Counted(Tabs, Arc<AtomicU64>);

impl Counted {
    fn count(&self) {
        self.1.store(self.0.painted(), Relaxed);
    }
}

/// Every stack looks as if a window were held over its tabs.
struct Target(Tabs);

impl Target {
    fn changed(dress: &Dress) -> Dress {
        Dress {
            drop: Some(0),
            ..dress.clone()
        }
    }
}

impl Decor for Target {
    fn usual(&self) -> (Frame, Rect) {
        self.0.usual()
    }
    fn layout(&mut self, dress: &Dress) -> Frame {
        self.0.layout(&Target::changed(dress))
    }
    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        self.0.paint(&Target::changed(dress), scale)
    }
    fn over(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        self.0.over(dress, scale)
    }
    fn controls(&self, dress: &Dress) -> Vec<Node> {
        self.0.controls(dress)
    }
    fn forget(&mut self, stack: StackId) {
        self.0.forget(stack);
    }
}

impl Decor for Counted {
    fn usual(&self) -> (Frame, Rect) {
        self.0.usual()
    }
    fn layout(&mut self, dress: &Dress) -> Frame {
        self.0.layout(dress)
    }
    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let paints = self.0.paint(dress, scale);
        self.count();
        paints
    }
    fn over(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        self.0.over(dress, scale)
    }
    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        self.0.pointer(dress, spot, event)
    }
    fn controls(&self, dress: &Dress) -> Vec<Node> {
        self.0.controls(dress)
    }
    fn forget(&mut self, stack: StackId) {
        self.0.forget(stack);
    }
    fn reload(&mut self) {
        self.0.reload();
    }
}

struct Desk {
    session: Session,
    painted: Arc<AtomicU64>,
}

impl Desk {
    fn new(display: &str) -> Desk {
        let session = Session::with(&[display], |options: &mut Options| {
            options.backdrop =
                [GROUND[0], GROUND[1], GROUND[2]].map(|part| f32::from(part) / 255.0);
        });
        let painted = Arc::new(AtomicU64::new(0));
        let count = painted.clone();
        session.call(move |state| {
            let tabs = Tabs::new(&LookPlace::find()).expect("the fonts are there");
            state.set_decor(Box::new(Counted(tabs, count)));
        });
        Desk { session, painted }
    }

    fn painted(&self) -> u64 {
        self.painted.load(Relaxed)
    }

    fn style(&self, title: &str, style: &'static str) {
        let id = self.session.window(title);
        self.session
            .call(move |state| state.set_window_style(id, style));
    }

    fn stack(&self, title: &str, onto: &str) {
        let (id, onto) = (self.session.window(title), self.session.window(onto));
        self.session.call(move |state| {
            state.windows.wm.stack(id, onto, None).expect("a stack");
            state.windows_changed();
        });
    }

    fn activate(&self, title: Option<&str>) {
        let id = title.map(|title| self.session.window(title));
        self.session.call(move |state| match id {
            Some(id) => state.activate_window(id),
            None => state.activate_desktop(),
        });
    }

    fn controls(&self, title: &str) -> Vec<Node> {
        let id = self.session.window(title);
        self.session.call(move |state| {
            let stack = state.windows.wm.info(id).expect("the window").stack;
            let dress = state.dress(stack).expect("its frame");
            state.decor.controls(&dress)
        })
    }

    /// The middle of a control on the desktop.
    fn middle(&self, title: &str, control: &str, name: &str) -> (f64, f64) {
        let controls = self.controls(title);
        let found = controls
            .iter()
            .find(|node| node.id.ends_with(control) && (name.is_empty() || node.name == name))
            .unwrap_or_else(|| panic!("no {control} in {controls:?}"));
        let (x, y) = found.bounds.center();
        let place = self.session.place(title);
        (f64::from(place.0) + x, f64::from(place.1) + y)
    }
}

/// The window of the design's pictures, with its frame at 40, 50 and 360 × 200 pixels large.
fn as_designed(scale: u32, titles: &[&str], fixed: bool) -> (Desk, App) {
    let desk = Desk::new(&format!("{}x{}*{scale}", 440 * scale, 300 * scale));
    let mut app = desk.session.app();
    let size = (350, 190);
    for title in titles {
        app.prepare_window(title, size, WHITE);
        if fixed {
            app.toplevel(title).set_min_size(size.0, size.1);
            app.toplevel(title).set_max_size(size.0, size.1);
        }
        app.show_window(title);
    }
    app.roundtrip();
    for title in &titles[1..] {
        desk.stack(title, titles[0]);
    }
    desk.session.put(titles[0], 45, 55);
    (desk, app)
}

/// How far a picture of ours is from the one of the design, which a browser has made: the number of pixels that differ by more
/// than a little, outside of the letters. Browsers smooth letters in another way.
fn compare(name: &str, scale: u32, ours: &Picture, letters: &[(i32, i32, i32, i32)]) -> usize {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/design/{name}@{scale}.png"));
    let design = image::open(&path)
        .expect("the picture of the design")
        .into_rgba8();
    assert_eq!((ours.width, ours.height), design.dimensions(), "{name}");
    let mut wrong = 0;
    let mut shown = image::RgbaImage::new(ours.width, ours.height * 3);
    for (x, y, wanted) in design.enumerate_pixels() {
        let own = ours.pixel(x, y).expect("the same size");
        let far = (0..3).map(|part| own[part].abs_diff(wanted[part])).max();
        let far = far.unwrap_or(0);
        let (left, top) = ((x / scale) as i32, (y / scale) as i32);
        let on_letters = letters
            .iter()
            .any(|(x, y, w, h)| left >= *x && left < x + w && top >= *y && top < y + h);
        shown.put_pixel(x, y, image::Rgba(own));
        shown.put_pixel(x, y + ours.height, *wanted);
        let mark = far.saturating_mul(8);
        shown.put_pixel(x, y + 2 * ours.height, image::Rgba([mark, mark, mark, 255]));
        if !on_letters && far > 6 {
            wrong += 1;
        }
    }
    // For somebody who wants to see it: ours, the design, and the difference below each other.
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = Path::new(&folder).join(format!("{name}@{scale}.png"));
        shown.save(file).expect("a folder for the pictures");
    }
    wrong
}

/// For somebody who wants to see what a test has seen.
fn keep(picture: &Picture, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = Path::new(&folder).join(format!("{name}.png"));
        picture.save(&file).expect("a folder for the pictures");
    }
}

/// Compares at both scales. At twice the size, the browser gives letters widths that aren't whole pixels, so a tab with
/// several buttons is up to a pixel wider there. Only the frame and the left edge are compared then.
fn looks_like(name: &str, titles: &[&str], fixed: bool, prepare: impl Fn(&Desk)) {
    looks_almost_like(name, titles, fixed, [12, 12], prepare);
}

/// The same with the number of pixels that may differ at each scale.
fn looks_almost_like(
    name: &str,
    titles: &[&str],
    fixed: bool,
    most: [usize; 2],
    prepare: impl Fn(&Desk),
) {
    let mut wrongs = Vec::new();
    for scale in [1, 2] {
        let (desk, _app) = as_designed(scale, titles, fixed);
        prepare(&desk);
        desk.session.rest();
        let picture = desk.session.picture("HEADLESS-1");
        let row: Vec<(i32, i32, i32, i32)> = desk
            .controls(titles[0])
            .iter()
            .filter(|node| node.id.ends_with(".tab"))
            .map(|node| {
                let (x, y) = (45 + node.bounds.x as i32, 55 + node.bounds.y as i32);
                let after_title = if fixed { 30 } else { 50 };
                match scale {
                    1 => (x + 24, y, node.bounds.width as i32 - after_title, 21),
                    _ => (x + 24, y - 3, node.bounds.width as i32 - 20, 26),
                }
            })
            .collect();
        let wrong = compare(name, scale, &picture, &row);
        wrongs.push(wrong);
    }
    assert!(
        wrongs.iter().zip(most).all(|(wrong, most)| *wrong <= most),
        "{name}: {wrongs:?} pixels differ from the design"
    );
}

#[test]
fn a_window_looks_like_the_design() {
    looks_like("front", &["Renders"], false, |_| {});
    looks_like("idle", &["Renders"], false, |desk| desk.activate(None));
    looks_like("dialog", &["New display layout"], true, |_| {});
    let long = "A very long title of a document that nobody could ever read in a tab.txt";
    looks_like("long", &[long], false, |_| {});
}

#[test]
fn a_stack_looks_like_the_design() {
    let titles = ["Renders", "Projects", "notes.txt"];
    looks_like("stack", &titles, false, |desk| {
        desk.activate(Some("Projects"))
    });
    looks_like("stack-idle", &titles, false, |desk| {
        desk.activate(Some("Projects"));
        desk.activate(None);
    });
}

#[test]
fn tabs_that_a_window_can_join_look_like_the_design() {
    looks_like("target", &["Renders", "Projects"], false, |desk| {
        desk.session.call(|state| {
            let tabs = Tabs::new(&LookPlace::find()).expect("the fonts are there");
            state.set_decor(Box::new(Target(tabs)));
        });
        desk.activate(None);
    });
}

#[test]
fn a_window_that_will_not_last_has_a_hatched_tab() {
    // At twice the size, the browser draws the hatching with steps, and Doma with lines.
    looks_almost_like("temporary", &["Downloads"], false, [12, 120], |desk| {
        desk.style("Downloads", "temporary");
    });
}

/// The frame of the design's preview is at the same place and as large as the others. What the window draws itself is left out:
/// the bar and the line below it, and the picture.
#[test]
fn a_preview_looks_like_the_design() {
    for scale in [1, 2] {
        let desk = Desk::new(&format!("{}x{}*{scale}", 440 * scale, 300 * scale));
        let mut app = desk.session.app();
        let (place, size) = ((50, 51), (340, 189));
        app.window("Mira’s desktop", size, WHITE);
        desk.session.put("Mira’s desktop", place.0, place.1);
        desk.style("Mira’s desktop", "preview");
        desk.session.rest();
        let mut picture = desk.session.picture("HEADLESS-1");
        // Where the stripes begin is up to the browser. Everywhere else, both colors of them count as one.
        let stripes = |picture: &mut Picture| {
            for pixel in picture.pixels.as_chunks_mut::<4>().0 {
                let [red, green, blue, _] = pixel;
                if let (0x7c..=0x8f, 0x24..=0x2f, 0x59..=0x6b) = (red, green, blue) {
                    *pixel = [0x8f, 0x2f, 0x6b, 255];
                }
            }
        };
        stripes(&mut picture);
        let title = (64, 28, 110, 24);
        let bar = (place.0, place.1, size.0, 31);
        let wrong = compare("preview", scale, &picture, &[title, bar]);
        // At twice the size, the browser draws the hatching with steps, and Doma with lines.
        let most = if scale == 1 { 12 } else { 120 };
        assert!(wrong <= most, "{wrong} pixels differ at {scale}");
    }
}

/// Wherever a frame is put together from pieces, its stripes go on.
#[test]
fn the_stripes_of_a_preview_go_around_the_window_without_a_break() {
    for (display, scale) in [("1500x500", 1), ("3000x1000*2", 2)] {
        let desk = Desk::new(display);
        let mut app = desk.session.app();
        app.window("One", (1311, 217), WHITE);
        desk.session.put("One", 60, 70);
        desk.style("One", "preview");
        let picture = desk.session.picture("HEADLESS-1");
        keep(&picture, &format!("stripes@{scale}"));
        // Below, and around the corner on the right. Between the lines there are 8 pixels of stripes.
        let (right, bottom) = (scale * (60 + 1311), scale * (70 + 217));
        let from = 3 * scale..7 * scale;
        let inside = |x: i32, y: i32| {
            let (x, y) = (x - right, y - bottom);
            from.contains(&x) && y < 7 * scale || from.contains(&y) && x < 7 * scale
        };
        let mut colors = std::collections::HashSet::new();
        for y in 80 * scale..bottom + 7 * scale {
            for x in 60 * scale..right + 7 * scale {
                if inside(x, y) && inside(x + 1, y - 1) && y > 81 * scale {
                    // The dots of the corner that resizes.
                    if right - x < 8 * scale && bottom - y < 8 * scale {
                        continue;
                    }
                    let one = picture.pixel(x as u32, y as u32);
                    let next = picture.pixel(x as u32 + 1, y as u32 - 1);
                    assert_eq!(one, next, "{x}, {y} at {scale}");
                    colors.insert(one);
                }
            }
        }
        assert!(
            colors.contains(&Some([0x8f, 0x2f, 0x6b, 255])),
            "{colors:?}"
        );
        assert!(
            colors.contains(&Some([0x7c, 0x24, 0x59, 255])),
            "{colors:?}"
        );
    }
}

#[test]
fn moving_a_window_paints_nothing_and_resizing_it_neither() {
    let desk = Desk::new("800x600*1.5");
    let mut app = desk.session.app();
    app.window("One", (300, 200), WHITE);
    app.window("Two", (200, 150), WHITE);
    desk.session.put("One", 40, 60);
    desk.session.rest();
    let before = desk.painted();
    for step in 1..20 {
        desk.session.put("One", 40 + 3 * step, 60 + 2 * step);
        desk.session.rest();
    }
    assert_eq!(desk.painted(), before, "after moving");
    let (x, y) = desk.middle("One", ".resize", "");
    desk.activate(Some("One"));
    desk.session.rest();
    let before = desk.painted();
    desk.session.inputs([motion(x, y), press(LEFT)]);
    for step in 1..10 {
        desk.session
            .input(motion(x + 7.0 * f64::from(step), y + 5.0 * f64::from(step)));
        app.roundtrip();
        desk.session.rest();
    }
    desk.session.input(release(LEFT));
    app.roundtrip();
    let (_, _, width, height) = desk.session.place("One");
    assert_eq!((width, height), (363, 245), "the corner resizes");
    assert_eq!(desk.painted(), before, "after resizing");
}

/// The panel is never drawn from nothing. After every step it has to look like a picture that is.
#[test]
fn frames_leave_nothing_behind() {
    for display in ["700x500", "900x700*1.25", "960x720*1.5"] {
        let desk = Desk::new(display);
        let mut app = desk.session.app();
        app.window("One", (250, 160), RED);
        app.window("Two", (220, 140), GREEN);
        let check = |step: &str| {
            desk.session.rest();
            let panel = desk.session.panel("HEADLESS-1");
            let fresh = desk.session.call(|state| {
                let view = state.view_of_display("HEADLESS-1", true).expect("a view");
                state.picture(&view).expect("a picture")
            });
            if panel.pixels != fresh.pixels {
                keep(&panel, "panel");
                keep(&fresh, "fresh");
                panic!("{display}: {step}");
            }
        };
        check("at first");
        for (x, y) in [(41, 40), (57, 61), (-120, 33), (333, 200)] {
            desk.session.put("One", x, y);
            check(&format!("a window at {x}, {y}"));
        }
        desk.activate(Some("One"));
        check("another window in front");
        desk.style("One", "preview");
        check("as a preview");
        desk.stack("Two", "One");
        check("stacked");
        desk.activate(None);
        check("with no window in front");
        app.close("Two");
        check("without one of them");
        // Their frames are made of the same pictures as the one that goes.
        for (name, size, at) in [
            ("Behind", (380, 230), (60, 90)),
            ("Beside", (150, 120), (90, 130)),
            ("Active", (150, 100), (300, 60)),
        ] {
            app.window(name, size, BLUE);
            desk.session.put(name, at.0, at.1);
        }
        check("with windows behind the active one");
        app.close("Behind");
        check("without the one at the back");
    }
}

#[test]
fn the_frame_meets_the_content_at_every_scale() {
    for scale in ["1", "1.25", "1.5", "1.75", "2"] {
        let desk = Desk::new(&format!("900x700*{scale}"));
        let mut app = desk.session.app();
        app.window("One", (221, 143), WHITE);
        for x in 40..48 {
            desk.session.put("One", x, 50);
            let picture = desk.session.picture("HEADLESS-1");
            let factor: f64 = scale.parse().expect("a number");
            // From the ground through frame and content to the ground again: nothing of the ground in between.
            let y = (130.0 * factor) as u32;
            let row: Vec<bool> = (0..picture.width)
                .map(|x| {
                    picture
                        .pixel(x, y)
                        .is_some_and(|pixel| pixel[0] >= 0x80 || pixel[0] < 0x56)
                })
                .collect();
            let first = row.iter().position(|inside| *inside).expect("a window");
            let last = row.iter().rposition(|inside| *inside).expect("a window");
            assert!(
                row[first..=last].iter().all(|inside| *inside),
                "{scale}, {x}"
            );
        }
    }
}

#[test]
fn buttons_work_when_they_are_let_go() {
    let (desk, mut app) = as_designed(1, &["One"], false);
    let session = &desk.session;
    let (x, y) = desk.middle("One", ".zoom", "");
    let before = session.place("One");
    session.input(motion(x, y));
    session.rest();
    let painted = desk.painted();
    session.input(press(LEFT));
    session.rest();
    assert!(desk.painted() > painted, "it shows that it is held down");
    session.inputs([motion(x - 40.0, y), release(LEFT)]);
    assert_eq!(
        session.place("One"),
        before,
        "not if the pointer has left it"
    );
    session.click(x, y);
    app.roundtrip();
    assert_ne!(session.place("One"), before, "zoomed");
    let (x, y) = desk.middle("One", ".zoom", "");
    session.click(x, y);
    app.roundtrip();
    assert_eq!(session.place("One"), before, "and back");
    let (x, y) = desk.middle("One", ".close", "");
    session.click(x, y);
    app.until("it is asked to close", |app| {
        app.saw(&Seen::CloseWindow("One".into()))
    });
}

#[test]
fn a_button_of_a_window_behind_leaves_it_there() {
    let desk = Desk::new("800x600");
    let mut app = desk.session.app();
    app.window("One", (250, 160), RED);
    app.window("Two", (250, 160), GREEN);
    desk.session.put("One", 40, 60);
    desk.session.put("Two", 400, 60);
    let (x, y) = desk.middle("One", ".close", "");
    desk.session.click(x, y);
    app.until("it is asked to close", |app| {
        app.saw(&Seen::CloseWindow("One".into()))
    });
    let two = desk.session.window("Two");
    let active = desk.session.call(|state| state.windows.wm.active());
    assert_eq!(active, Some(two));
}

#[test]
fn a_double_click_on_a_tab_hides_the_window() {
    let (desk, _app) = as_designed(1, &["One"], false);
    let (x, y) = (45.0 + 30.0, 55.0 - 12.0);
    desk.session.click(x, y);
    desk.session.click(x, y);
    let id = desk.session.window("One");
    let hidden = desk
        .session
        .call(move |state| state.windows.wm.info(id).map(|info| info.minimized));
    assert_eq!(hidden, Some(true));
}

fn stack_of(session: &Session, id: WindowId) -> StackId {
    session.call(move |state| state.windows.wm.info(id).expect("the window").stack)
}

#[test]
fn a_tab_dropped_on_another_stacks_and_dragged_off_it_separates() {
    let desk = Desk::new("900x700");
    let session = &desk.session;
    let mut app = session.app();
    app.window("One", (250, 160), RED);
    app.window("Two", (250, 160), GREEN);
    session.put("One", 40, 60);
    session.put("Two", 400, 60);
    let (one, two) = (session.window("One"), session.window("Two"));

    // The second tab goes onto the first. Before it is let go, the first shows it.
    let (x, y) = desk.middle("Two", ".tab", "");
    let (to_x, to_y) = desk.middle("One", ".tab", "");
    session.inputs([motion(x, y), press(LEFT), motion(x - 20.0, y)]);
    // Beside the middle, so that the dragged window doesn't hide the left edge of the other tab.
    session.input(motion(to_x + 24.0, to_y));
    session.rest();
    let place = session.place("One");
    let picture = session.picture("HEADLESS-1");
    keep(&picture, "dropping");
    let ring = picture.pixel((place.0 - 6) as u32, (place.1 - 12) as u32);
    assert_eq!(
        ring,
        Some([0x2f, 0x5c, 0x8f, 255]),
        "the ring around the tab"
    );
    session.input(release(LEFT));
    assert_eq!(stack_of(session, one), stack_of(session, two));
    let names: Vec<(String, bool)> = desk
        .controls("One")
        .into_iter()
        .filter(|node| node.role == "tab")
        .map(|node| (node.id, node.selected))
        .collect();
    assert!(
        names.contains(&("window.One.tab".into(), false)),
        "{names:?}"
    );
    assert!(
        names.contains(&("window.Two.tab".into(), true)),
        "{names:?}"
    );

    // The tab in front takes the whole stack along.
    let (x, y) = desk.middle("One", ".tab", "Two");
    session.inputs([
        motion(x, y),
        press(LEFT),
        motion(x + 30.0, y + 40.0),
        release(LEFT),
    ]);
    assert_eq!(stack_of(session, one), stack_of(session, two));
    assert_eq!(session.place("One").1, place.1 + 40);

    // The one behind it comes out.
    let (x, y) = desk.middle("One", ".tab", "One");
    session.inputs([motion(x, y), press(LEFT), motion(x + 5.0, y + 5.0)]);
    session.inputs([motion(x + 200.0, y + 200.0), release(LEFT)]);
    assert_ne!(stack_of(session, one), stack_of(session, two));
    let active = session.call(|state| state.windows.wm.active());
    assert_eq!(active, Some(one));
}

/// With `Shift`, tabs move along the top of their window, but never beyond it. The window and the order of the tabs stay.
#[test]
fn tabs_slide_along_their_window_with_shift() {
    const SHIFT: u32 = 42;
    const ESCAPE: u32 = 1;
    let (desk, mut app) = as_designed(1, &["One", "Two"], false);
    let session = &desk.session;
    let before = session.place("One");
    let left = |desk: &Desk| {
        let controls = desk.controls("One");
        let tabs = controls.iter().filter(|node| node.role == "tab");
        let all: Vec<f64> = tabs.map(|node| node.bounds.x).collect();
        all
    };
    let first = left(&desk);
    assert_eq!(first[0], -5.0);
    let moved = |by: f64| -> Vec<f64> { first.iter().map(|x| x + by).collect() };

    let (x, y) = desk.middle("One", ".tab", "One");
    session.input(key_down(SHIFT));
    session.inputs([motion(x, y), press(LEFT), motion(x + 60.0, y + 30.0)]);
    assert_eq!(left(&desk), moved(60.0));
    assert_eq!(session.place("One"), before, "the window stays");
    session.inputs([release(LEFT), key_up(SHIFT)]);
    assert_eq!(left(&desk), moved(60.0));
    let (one, two) = (session.window("One"), session.window("Two"));
    assert_eq!(stack_of(session, one), stack_of(session, two));
    let active = session.call(|state| state.windows.wm.active());
    assert_eq!(active, Some(one), "the tab came to the front");

    // The desktop shows where the row began, and a click there goes to it.
    session.rest();
    assert_eq!(
        session.picture("HEADLESS-1").pixel(60, 40),
        Some([GROUND[0], GROUND[1], GROUND[2], 255])
    );
    session.click(60.0, 40.0);
    assert_eq!(session.call(|state| state.windows.wm.active()), None);

    // Not farther than the frame, and back with Esc.
    session.input(key_down(SHIFT));
    session.inputs([motion(x + 60.0, y), press(LEFT), motion(x + 400.0, y)]);
    let controls = desk.controls("One");
    let last = controls.iter().rfind(|node| node.role == "tab");
    let bounds = &last.expect("a tab").bounds;
    assert_eq!(bounds.x + bounds.width, 355.0, "where the frame ends");
    session.tap(ESCAPE);
    assert_eq!(left(&desk), moved(60.0));
    session.input(release(LEFT));
    // Elsewhere on the tab, or it would be a double-click.
    session.inputs([motion(x + 50.0, y), press(LEFT), motion(x + 150.0, y)]);
    session.inputs([release(LEFT), key_up(SHIFT)]);
    assert_eq!(left(&desk), moved(160.0));

    // A narrow window pushes them back, and a wide one lets them return. So does the next compositor after a restart.
    let mut resize = |width: i32| {
        app.roundtrip();
        session.call(move |state| {
            state.windows.wm.resize_to(one, Size::new(width, 190));
            state.windows_changed();
        });
        app.roundtrip();
        session.rest();
        left(&desk)
    };
    let narrow = resize(215);
    assert!(narrow[0] > -5.0 && narrow[0] < 80.0, "{narrow:?}");
    assert_eq!(resize(350), moved(160.0));
    let saved = session.call(|state| state.windows.wm.save());
    assert_eq!(Wm::restore(saved).save().stacks[0].slide, 160);
}

/// Between two pixels a tab can be a pixel wider or narrower than at the place where it was painted first.
#[test]
fn a_tab_that_slides_is_whole_at_every_scale() {
    for scale in ["1.25", "1.5", "1.75"] {
        let desk = Desk::new(&format!("900x700*{scale}"));
        let mut app = desk.session.app();
        app.window("One", (400, 160), WHITE);
        app.window("Another one", (400, 160), WHITE);
        desk.stack("Another one", "One");
        desk.session.put("One", 41, 60);
        let id = desk.session.window("One");
        for to in 0..9 {
            desk.session.call(move |state| {
                let tab = state.windows.wm.info(id).expect("the window").tab;
                let at = Point::new(tab.x + 30, tab.y + 5);
                state.windows.wm.begin_move(id, at, Take::Row);
                state.windows.wm.drag_to(at.plus(Point::new(1, 0)));
                state.windows.wm.end_drag();
                state.windows_changed();
            });
            desk.session.rest();
            let slid = desk.session.picture("HEADLESS-1");
            desk.session.call(|state| state.reload_decor());
            let fresh = desk.session.picture("HEADLESS-1");
            assert!(slid.pixels == fresh.pixels, "{scale}, step {to}");
        }
    }
}

#[test]
fn a_dialog_can_only_be_closed_and_moved() {
    let (desk, _app) = as_designed(1, &["One"], true);
    let names: Vec<String> = desk
        .controls("One")
        .into_iter()
        .map(|node| node.id)
        .collect();
    assert_eq!(names, ["window.One.tab", "window.One.close"]);
    let (_, _, width, height) = desk.session.place("One");
    let corner = (45.0 + 349.0, 55.0 + 189.0);
    desk.session.inputs([
        motion(corner.0, corner.1),
        press(LEFT),
        motion(corner.0 + 50.0, corner.1 + 50.0),
        release(LEFT),
    ]);
    assert_eq!(desk.session.place("One"), (45, 55, width, height));
}

/// Somebody who works on the design sees a change at once.
#[test]
fn a_changed_look_shows_after_reading_it_again() {
    let desk = Desk::new("440x300");
    let folder = desk.session.folder().join("look");
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/look/assets");
    for part in ["", "fonts", "icons", "icons/16", "icons/32", "glyphs"] {
        std::fs::create_dir_all(folder.join(part)).expect("a folder");
        for file in std::fs::read_dir(assets.join(part)).expect("the look") {
            let file = file.expect("a file").path();
            if let Some(name) = file.file_name().filter(|_| file.is_file()) {
                std::fs::copy(&file, folder.join(part).join(name)).expect("a copy");
            }
        }
    }
    let place = LookPlace::folder(&folder);
    desk.session.call(move |state| {
        let tabs = Tabs::new(&place).expect("the fonts are there");
        state.set_decor(Box::new(tabs));
    });
    let mut app = desk.session.app();
    app.window("One", (300, 150), WHITE);
    desk.session.put("One", 45, 55);
    let tab = |desk: &Desk| desk.session.picture("HEADLESS-1").pixel(75, 48);
    assert_eq!(tab(&desk), Some([0xff, 0xca, 0x1c, 255]));

    let file = folder.join("look.toml");
    let look = std::fs::read_to_string(&file).expect("the look");
    let look = look.replace("tab = \"#ffca1c\"", "tab = \"#20ca1c\"");
    let look = look.replace("height = 21 ", "height = 29 ");
    std::fs::write(&file, look).expect("the look");
    desk.session.call(|state| state.reload_decor());
    assert_eq!(tab(&desk), Some([0x20, 0xca, 0x1c, 255]));
    let height = desk.controls("One")[0].bounds.height;
    assert_eq!(height, 29.0);
    std::fs::write(&file, "nonsense").expect("the look");
    desk.session.call(|state| state.reload_decor());
    assert_eq!(
        tab(&desk),
        Some([0x20, 0xca, 0x1c, 255]),
        "a broken file changes nothing"
    );
}

#[test]
fn nobody_can_make_a_window_smaller_than_the_design_allows_and_small_ones_stay_small() {
    let desk = Desk::new("800x600");
    let session = &desk.session;
    let mut app = session.app();
    app.window("One", (300, 200), WHITE);
    app.window("Tiny", (90, 40), WHITE);
    session.put("One", 40, 60);
    session.put("Tiny", 450, 60);
    app.roundtrip();
    let (_, _, width, height) = session.place("Tiny");
    assert_eq!((width, height), (90, 40));
    let (x, y) = desk.middle("One", ".resize", "");
    session.inputs([motion(x, y), press(LEFT), motion(x - 60.0, y - 40.0)]);
    app.roundtrip();
    session.inputs([motion(x - 250.0, y - 180.0), release(LEFT)]);
    app.roundtrip();
    let (_, _, width, height) = session.place("One");
    assert_eq!((width, height), (210, 110), "220 x 120 with the frame");
}
