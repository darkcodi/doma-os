//! Frames and frames look like the approved design, do what they promise, and cost nothing while windows only move.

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
    frame::{
        Frames,
        menu::{Menu, Offers},
        switch::{Entry, SwitchBox},
    },
    options::Options,
    picture::Picture,
    seat::{LEFT, RIGHT},
    thirdparty::icon::Icon,
    wm::{self, WindowId},
};
use doma_look::LookPlace;
use doma_screens::protocol::Node;
use smithay::{backend::renderer::element::memory::MemoryRenderBuffer, input::pointer::CursorIcon};

/// The ground of the desktop.
const GROUND: [u8; 4] = [0x3a, 0x6e, 0xa5, 255];

/// The real frames. From outside, one can see how many pictures they have painted.
struct Counted(Frames, Arc<AtomicU64>);

impl Counted {
    fn count(&self) {
        self.1.store(self.0.painted(), Relaxed);
    }
}

impl Decor for Counted {
    fn frames(&self) -> wm::Frames {
        self.0.frames()
    }
    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let paints = self.0.paint(dress, scale);
        self.count();
        paints
    }
    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        self.0.pointer(dress, spot, event)
    }
    fn controls(&self, dress: &Dress) -> Vec<Node> {
        self.0.controls(dress)
    }
    fn menu(&mut self, dress: &Dress, minimized: bool, offers: Offers) -> Option<Menu> {
        self.0.menu(dress, minimized, offers)
    }
    fn paint_menu(&mut self, menu: &Menu, scale: f64) -> Option<MemoryRenderBuffer> {
        self.0.paint_menu(menu, scale)
    }
    fn switch_box(&mut self, entries: Vec<Entry>, at: usize) -> Option<SwitchBox> {
        self.0.switch_box(entries, at)
    }
    fn paint_switch(&mut self, shown: &SwitchBox, scale: f64) -> Option<MemoryRenderBuffer> {
        self.0.paint_switch(shown, scale)
    }
    fn forget(&mut self, window: WindowId) {
        self.0.forget(window);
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
            let frames = Frames::new(&LookPlace::find()).expect("the fonts are there");
            state.set_decor(Box::new(Counted(frames, count)));
        });
        Desk { session, painted }
    }

    fn painted(&self) -> u64 {
        self.painted.load(Relaxed)
    }

    fn preview(&self, title: &str) {
        let id = self.session.window(title);
        self.session
            .call(move |state| state.set_window_preview(id, true));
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
            let dress = state.dress(id).expect("its frame");
            let mut controls = state.decor.controls(&dress);
            if let Some(menu) = state.seat.window_menu() {
                let content = state.windows.info(id).expect("the window").content;
                controls.extend(menu.controls(&dress.app, content.origin()));
            }
            controls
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

/// The corner of the first window with its frame, on the desktop of these tests.
const CORNER: (i32, i32) = (10, 10);

/// A window whose outer size is the one in the design.
fn as_designed(title: &str, outer: (i32, i32), scale: &str) -> (Desk, App) {
    let desk = Desk::new(&format!("1440x900*{scale}"));
    let mut app = desk.session.app();
    app.window(title, (outer.0 - 8, outer.1 - 27), WHITE);
    app.roundtrip();
    desk.session.put(title, CORNER.0 + 4, CORNER.1 + 23);
    (desk, app)
}

/// Compares a window with a picture of it in the design that the owner approved. What is clear there is the inside of the
/// window. The number of pixels that differ by more than a little is the answer.
fn compare(name: &str, ours: &Picture, (left, top): (i32, i32)) -> usize {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/design/{name}.png"));
    let design = image::open(&path).expect("the picture of the design");
    let design = design.into_rgba8();
    let mut wrong = 0;
    let (width, height) = design.dimensions();
    let mut shown = image::RgbaImage::new(width, height * 3);
    for (x, y, wanted) in design.enumerate_pixels() {
        let own = ours
            .pixel(x + left as u32, y + top as u32)
            .expect("large enough");
        let far = (0..3).map(|part| own[part].abs_diff(wanted[part])).max();
        let far = if wanted[3] == 0 { 0 } else { far.unwrap_or(0) };
        shown.put_pixel(x, y, image::Rgba(own));
        shown.put_pixel(x, y + height, *wanted);
        let mark = far.saturating_mul(8);
        shown.put_pixel(x, y + 2 * height, image::Rgba([mark, mark, mark, 255]));
        wrong += usize::from(far > 2);
    }
    // For somebody who wants to see it: ours, the design, and the difference below each other.
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = Path::new(&folder).join(format!("{name}.png"));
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

fn icon(desk: &Desk, title: &str, name: &'static str) {
    let id = desk.session.window(title);
    desk.session.call(move |state| {
        let icon = Icon {
            name: Some(name.into()),
            ..Icon::default()
        };
        state.set_window_icon(id, Some(icon));
    });
}

#[test]
fn a_window_looks_like_the_design() {
    let (desk, _app) = as_designed("Home", (752, 418), "1");
    icon(&desk, "Home", "home");
    let front = compare("front", &desk.session.picture("HEADLESS-1"), CORNER);

    let (desk, _app) = as_designed("script.txt - Text Editor", (512, 304), "1");
    icon(&desk, "script.txt - Text Editor", "editor");
    desk.activate(None);
    let idle = compare("idle", &desk.session.picture("HEADLESS-1"), CORNER);

    let title = "The Harbor Museum - Firefox";
    let (desk, mut app) = as_designed(title, (400, 300), "1");
    icon(&desk, title, "browser");
    let id = desk.session.window(title);
    desk.session.call(move |state| state.toggle_maximized(id));
    app.roundtrip();
    let maximized = compare("maximized", &desk.session.picture("HEADLESS-1"), (0, 0));
    assert_eq!(
        (front, idle, maximized),
        (0, 0, 0),
        "pixels differ from the design"
    );
}

#[test]
fn a_dialog_looks_like_the_design_and_can_only_be_closed() {
    let desk = Desk::new("1440x900");
    let mut app = desk.session.app();
    app.window("Home", (900, 700), WHITE);
    let title = "Scratch Properties";
    app.prepare_window(title, (404, 417), WHITE);
    app.toplevel(title).set_parent(Some(app.toplevel("Home")));
    app.show_window(title);
    app.roundtrip();
    desk.session.put(title, CORNER.0 + 4, CORNER.1 + 23);
    let wrong = compare("dialog", &desk.session.picture("HEADLESS-1"), CORNER);
    assert_eq!(wrong, 0, "pixels differ from the design");
    let names: Vec<String> = desk
        .controls(title)
        .into_iter()
        .map(|node| node.id)
        .collect();
    let all = ["title", "close", "resize"];
    assert_eq!(names, all.map(|what| format!("window.{title}.{what}")));
}

#[test]
fn a_preview_is_plum() {
    let (desk, _app) = as_designed("Mira’s desktop", (400, 200), "1");
    desk.preview("Mira’s desktop");
    let picture = desk.session.picture("HEADLESS-1");
    keep(&picture, "preview");
    let (x, y) = (CORNER.0 as u32, CORNER.1 as u32);
    assert_eq!(picture.pixel(x + 4, y + 5), Some([0x5e, 0x1a, 0x43, 255]));
    assert_eq!(picture.pixel(x + 395, y + 5), Some([0xc9, 0x83, 0xae, 255]));
}

/// Between whole scales, lines still end on whole pixels.
#[test]
fn every_scale_has_sharp_lines() {
    for scale in ["1.25", "1.5", "1.75", "2"] {
        let (desk, _app) = as_designed("Home", (300, 120), scale);
        icon(&desk, "Home", "home");
        let picture = desk.session.picture("HEADLESS-1");
        keep(&picture, &format!("scale-{scale}"));
        let factor: f64 = scale.parse().expect("a number");
        // From the desktop through the lower edge into the window: only the colors of the frame, in their order.
        let x = (100.0 * factor) as u32;
        let bottom = (128.0 * factor) as u32;
        let mut colors: Vec<_> = (bottom - 12..bottom + 12)
            .filter_map(|y| picture.pixel(x, y))
            .collect();
        colors.dedup();
        let gray = |part: u8| [part, part, part, 255];
        let face = [0xd4, 0xd0, 0xc8, 255];
        assert_eq!(
            colors,
            [WHITE, face, gray(0x80), gray(0x40), GROUND],
            "{scale}"
        );
    }
}

/// The colors on each button of a title, without the lines around it. The window is at 40, 59 and 300 wide.
fn signs(picture: &Picture, scale: f64) -> [Vec<[u8; 4]>; 3] {
    let edge = |logical: f64| (logical * scale).round() as u32;
    let (left, top, line) = (edge(340.0) - edge(52.0), edge(40.0), scale.round() as u32);
    [0.0, 16.0, 34.0].map(|button| {
        let (from, to) = (left + edge(button), left + edge(button + 16.0));
        (top + edge(2.0) + line..top + edge(16.0) - 2 * line)
            .flat_map(|y| (from + line..to - 2 * line).map(move |x| (x, y)))
            .filter_map(|(x, y)| picture.pixel(x, y))
            .collect()
    })
}

/// Nothing but its color changes when a window can't be maximized. A light copy of the sign, as words have it, would be a second
/// square inside of the first.
#[test]
fn a_button_that_is_off_has_the_same_sign_in_grey() {
    for scale in ["1", "1.25", "1.5", "2"] {
        let factor: f64 = scale.parse().expect("a number");
        let show = |fixed: bool| {
            let desk = Desk::new(&format!("900x700*{scale}"));
            let mut app = desk.session.app();
            app.prepare_window("One", (300, 200), WHITE);
            if fixed {
                app.toplevel("One").set_min_size(300, 200);
                app.toplevel("One").set_max_size(300, 200);
            }
            app.show_window("One");
            app.roundtrip();
            desk.session.put("One", 40, 59);
            let picture = desk.session.picture("HEADLESS-1");
            keep(&picture, &format!("signs-{scale}-{fixed}"));
            let (x, y) = desk.middle("One", ".close", "");
            desk.session.inputs([motion(x, y), press(LEFT)]);
            keep(
                &desk.session.picture("HEADLESS-1"),
                &format!("signs-{scale}-{fixed}-held"),
            );
            signs(&picture, factor)
        };
        let ([minimize, on, close], [_, off, _]) = (show(false), show(true));
        let (face, ink) = ([0xd4, 0xd0, 0xc8, 255], [0x80, 0x80, 0x80, 255]);
        let grey: Vec<_> = on
            .iter()
            .map(|pixel| if *pixel == BLACK { ink } else { *pixel })
            .collect();
        assert!(off == grey, "{scale}: it isn't the same sign");
        // The straight lines of the signs are sharp.
        for sharp in [minimize, on] {
            let mut colors = sharp;
            colors.sort_unstable();
            colors.dedup();
            assert_eq!(colors, [BLACK, face], "{scale}");
        }
        assert!(close.contains(&BLACK), "{scale}");
    }
}

/// A title gets another width, and is painted for it. Edges and buttons stay the same.
#[test]
fn moving_a_window_paints_nothing_and_resizing_it_only_its_title() {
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
    assert!(desk.painted() <= before + 9, "after resizing");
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
        desk.preview("One");
        check("as a preview");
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
    let (desk, mut app) = as_designed("One", (350, 190), "1");
    let session = &desk.session;
    let (x, y) = desk.middle("One", ".maximize", "Maximize");
    let before = session.place("One");
    session.input(motion(x, y));
    session.rest();
    let painted = desk.painted();
    session.input(press(LEFT));
    session.rest();
    assert!(desk.painted() > painted, "it shows that it is held down");
    keep(&session.picture("HEADLESS-1"), "pressed");
    session.inputs([motion(x - 60.0, y), release(LEFT)]);
    assert_eq!(
        session.place("One"),
        before,
        "not if the pointer has left it"
    );
    session.click(x, y);
    app.roundtrip();
    assert_eq!(
        session.place("One"),
        (0, 19, 1440, 881),
        "everything there is"
    );
    let (x, y) = desk.middle("One", ".maximize", "Restore");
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
fn a_double_click_maximizes_and_one_on_the_icon_closes() {
    let (desk, mut app) = as_designed("One", (350, 190), "1");
    let session = &desk.session;
    let before = session.place("One");
    let (x, y) = desk.middle("One", ".title", "");
    session.click(x, y);
    session.click(x, y);
    app.roundtrip();
    assert_eq!(session.place("One"), (0, 19, 1440, 881));
    session.click(700.0, 9.0);
    session.click(700.0, 9.0);
    app.roundtrip();
    assert_eq!(session.place("One"), before);
    let (x, y) = desk.middle("One", ".icon", "");
    session.click(x, y);
    session.click(x, y);
    app.until("it is asked to close", |app| {
        app.saw(&Seen::CloseWindow("One".into()))
    });
}

#[test]
fn a_window_of_one_size_has_no_edges_to_drag_and_maximizing_is_off() {
    let desk = Desk::new("800x600");
    let mut app = desk.session.app();
    app.prepare_window("One", (300, 200), WHITE);
    app.toplevel("One").set_min_size(300, 200);
    app.toplevel("One").set_max_size(300, 200);
    app.show_window("One");
    app.roundtrip();
    desk.session.put("One", 45, 55);
    keep(&desk.session.picture("HEADLESS-1"), "fixed");
    let controls = desk.controls("One");
    let off: Vec<&str> = controls
        .iter()
        .filter(|node| node.disabled)
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(off, ["Maximize"]);
    let place = desk.session.place("One");
    let (x, y) = desk.middle("One", ".maximize", "");
    desk.session.click(x, y);
    let corner = (45.0 + 301.0, 55.0 + 201.0);
    desk.session.inputs([
        motion(corner.0, corner.1),
        press(LEFT),
        motion(corner.0 + 50.0, corner.1 + 50.0),
        release(LEFT),
    ]);
    app.roundtrip();
    assert_eq!(desk.session.place("One"), place);
}

/// The edges beside the title resize to the side, and only near a corner to both.
#[test]
fn every_part_of_the_edge_resizes_where_its_pointer_shows() {
    let (desk, _app) = as_designed("One", (350, 190), "1");
    let session = &desk.session;
    // From the corner of the frame.
    for ((x, y), cursor) in [
        ((1, 1), Some(CursorIcon::NwseResize)),
        ((348, 1), Some(CursorIcon::NeswResize)),
        ((348, 188), Some(CursorIcon::NwseResize)),
        ((1, 188), Some(CursorIcon::NeswResize)),
        ((1, 100), Some(CursorIcon::EwResize)),
        ((348, 100), Some(CursorIcon::EwResize)),
        ((1, 21), Some(CursorIcon::EwResize)),
        ((170, 1), Some(CursorIcon::NsResize)),
        ((170, 188), Some(CursorIcon::NsResize)),
        ((170, 12), None),
        ((170, 100), None),
    ] {
        session.input(motion(f64::from(CORNER.0 + x), f64::from(CORNER.1 + y)));
        let shown = session.call(|state| state.cursor.forced);
        assert_eq!(shown, cursor, "at {x}, {y}");
    }
}

#[test]
fn nobody_can_make_a_window_smaller_than_its_buttons_and_small_ones_stay_small() {
    let desk = Desk::new("800x600");
    let session = &desk.session;
    let mut app = session.app();
    app.window("One", (300, 200), WHITE);
    app.window("Tiny", (90, 20), WHITE);
    session.put("One", 40, 60);
    session.put("Tiny", 450, 60);
    app.roundtrip();
    let (_, _, width, height) = session.place("Tiny");
    assert_eq!((width, height), (90, 20));
    let (x, y) = desk.middle("One", ".resize", "");
    session.inputs([motion(x, y), press(LEFT), motion(x - 60.0, y - 40.0)]);
    app.roundtrip();
    session.inputs([motion(x - 250.0, y - 190.0), release(LEFT)]);
    app.roundtrip();
    let (_, _, width, height) = session.place("One");
    assert_eq!((width, height), (172, 53), "180 × 80 with the frame");
}

/// The window menu, and what is in it: a name, and whether it can be chosen.
fn menu(desk: &Desk, title: &str) -> Vec<(String, bool)> {
    let controls = desk.controls(title);
    let lines = controls.iter().filter(|node| node.role == "menu-item");
    lines
        .map(|node| (node.name.clone(), !node.disabled))
        .collect()
}

fn click_in_menu(desk: &Desk, title: &str, name: &str) {
    let (x, y) = desk.middle(title, &format!(".menu.{}", name.to_lowercase()), "");
    desk.session.click(x, y);
}

#[test]
fn a_right_click_on_the_title_opens_the_menu_of_the_window() {
    let (desk, mut app) = as_designed("One", (350, 190), "1");
    let session = &desk.session;
    let before = session.place("One");
    let (x, y) = desk.middle("One", ".title", "");
    let right_click = |x: f64, y: f64| session.inputs([motion(x, y), press(RIGHT), release(RIGHT)]);
    right_click(x, y);
    let on = |name: &str, on: bool| (name.to_owned(), on);
    let normal = [
        on("Restore", false),
        on("Move", true),
        on("Size", true),
        on("Minimize", true),
        on("Maximize", true),
        on("Close", true),
    ];
    assert_eq!(menu(&desk, "One"), normal);
    let (at_x, at_y) = desk.middle("One", ".menu.maximize", "");
    session.input(motion(at_x, at_y));
    keep(&session.picture("HEADLESS-1"), "menu");
    session.click(at_x, at_y);
    app.roundtrip();
    assert_eq!(session.place("One"), (0, 19, 1440, 881));
    assert_eq!(menu(&desk, "One"), []);

    right_click(700.0, 9.0);
    let possible: Vec<String> = menu(&desk, "One")
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect();
    assert_eq!(possible, ["Restore", "Minimize", "Close"]);
    click_in_menu(&desk, "One", "Restore");
    app.roundtrip();
    assert_eq!(session.place("One"), before);

    // A click beside it closes it and goes on, and so does a second one on the icon: together they close the window.
    let (x, y) = desk.middle("One", ".icon", "");
    session.click(x, y);
    assert_eq!(menu(&desk, "One"), normal);
    session.click(200.0, 150.0);
    assert_eq!(menu(&desk, "One"), []);
    app.until("the click arrives", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    right_click(150.0, 20.0);
    click_in_menu(&desk, "One", "Close");
    app.until("it is asked to close", |app| {
        app.saw(&Seen::CloseWindow("One".into()))
    });
}

#[test]
fn keys_choose_in_the_menu_and_move_and_resize() {
    const ENTER: u32 = 28;
    const ESCAPE: u32 = 1;
    const M: u32 = 50;
    const UP: u32 = 103;
    const LEFT_KEY: u32 = 105;
    const RIGHT_KEY: u32 = 106;
    const DOWN: u32 = 108;
    let (desk, mut app) = as_designed("One", (350, 190), "1");
    let session = &desk.session;
    let (x, y, width, height) = session.place("One");
    let open = || {
        let (x, y) = desk.middle("One", ".title", "");
        session.inputs([motion(x, y), press(RIGHT), release(RIGHT)]);
    };
    open();
    session.tap(M);
    for key in [RIGHT_KEY, RIGHT_KEY, DOWN, ENTER] {
        session.tap(key);
    }
    app.roundtrip();
    assert_eq!(session.place("One"), (x + 20, y + 10, width, height));

    // Down twice, over Restore, which is off: Move, Size. Then the next click lets it go.
    open();
    for key in [DOWN, DOWN, ENTER, LEFT_KEY, UP, UP] {
        session.tap(key);
        app.roundtrip();
    }
    let corner = session.call(|state| state.cursor.forced);
    assert_eq!(corner, Some(CursorIcon::NwseResize));
    session.inputs([press(LEFT), release(LEFT)]);
    app.roundtrip();
    let smaller = (x + 20, y + 10, width - 10, height - 20);
    assert_eq!(session.place("One"), smaller);
    assert_eq!(session.call(|state| state.cursor.forced), None);

    // Escape puts it back, and closes the menu.
    open();
    session.tap(M);
    session.tap(DOWN);
    session.tap(ESCAPE);
    assert_eq!(session.place("One"), smaller);
    open();
    session.tap(ESCAPE);
    assert_eq!(menu(&desk, "One"), []);
    assert_eq!(app.count(|seen| matches!(seen, Seen::Key(..))), 0);
}

#[test]
fn the_box_of_alt_tab_shows_the_windows_while_alt_is_held() {
    let desk = Desk::new("800x600");
    let session = &desk.session;
    let mut app = session.app();
    let titles = [
        ("Home", "home"),
        ("script.txt - Text Editor", "editor"),
        ("The Harbor Museum - Firefox", "browser"),
    ];
    for (title, name) in titles {
        app.window(title, (200, 100), WHITE);
        icon(&desk, title, name);
    }
    session.rest();
    let before = session.picture("HEADLESS-1");
    session.input(key_down(keys::ALT));
    session.tap(keys::TAB);
    session.rest();
    let shown = session.panel("HEADLESS-1");
    keep(&shown, "switcher");
    // The second of three cells has the frame of the chosen one.
    let navy = Some([0x0a, 0x24, 0x6a, 255]);
    let (width, height) = (5 * 44 + 24, 44 + 8 + 22 + 24);
    let (left, top) = ((800 - width) / 2, (600 - height) / 2);
    let cell = left + (width - 3 * 44) / 2;
    assert_eq!(shown.pixel(cell + 44, top + 12), navy);
    assert_ne!(shown.pixel(cell + 1, top + 12), navy);
    session.tap(keys::ESC);
    session.input(key_up(keys::ALT));
    session.rest();
    let after = session.panel("HEADLESS-1");
    assert!(after.pixels == before.pixels, "nothing is left of it");
}

#[test]
fn taskbar_pins_only_appear_when_requested_and_leave_window_actions_intact() {
    let (desk, _app) = as_designed("One", (350, 190), "1");
    let id = desk.session.window("One");
    for (pinned, text) in [(false, "Pin to taskbar"), (true, "Unpin from taskbar")] {
        desk.session.call(move |state| {
            let offers = Offers {
                pinned: Some(pinned),
                explorer: true,
                properties: true,
            };
            state.window_menu_at(id, (60., 400.).into(), offers)
        });
        let names: Vec<_> = menu(&desk, "One")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "Restore",
                "Move",
                "Size",
                "Minimize",
                "Maximize",
                text,
                "Open in Explorer",
                "Properties",
                "Close"
            ]
        );
        click_in_menu(&desk, "One", if pinned { "unpin" } else { "pin" });
        assert!(menu(&desk, "One").is_empty());
    }
}
