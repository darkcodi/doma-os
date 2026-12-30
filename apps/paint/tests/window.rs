//! The window without a display: the way from a picture of the screen to one with a red circle on the clipboard, every tool, and
//! what happens to files. The toolkit looks for mistakes in the layout of whatever shows here, at every scale.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-paint --test window` writes pictures of it.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
};

use doma_paint::{
    APP, MARK, Paint,
    files::{self, Form},
    image::{Flat, Image, Pixel},
    outside::{Chosen, Hold, Outside, Wanted},
};
use doma_toolkit::*;
use serde_json::json;

const RED: Pixel = [255, 0, 0, 255];
const BLACK: Pixel = [0, 0, 0, 255];
const WHITE: Pixel = [255; 4];

type Printed = (String, (i32, i32), Pixel);

/// Somebody who always chooses the same file, and remembers what was asked.
#[derive(Default)]
struct Hand {
    chooses: Mutex<Chosen>,
    asked: Mutex<Vec<(Wanted, String)>>,
    /// Why the computer shouldn't shut down.
    holds: Mutex<Vec<String>>,
    /// What went to the print window: its name, its size, and its first pixel.
    printed: Mutex<Vec<Printed>>,
    folder: PathBuf,
}

impl Outside for Hand {
    fn choose(&self, wanted: Wanted, _: Option<PathBuf>, handle: String) -> Result<Chosen, String> {
        self.asked.lock().unwrap().push((wanted, handle));
        Ok(self.chooses.lock().unwrap().clone())
    }

    fn hold(&self, why: String) -> Pin<Box<dyn Future<Output = Result<Hold, String>> + Send>> {
        self.holds.lock().unwrap().push(why);
        Box::pin(async { Err("There is no computer to hold back in a test.".into()) })
    }

    fn drafts(&self) -> PathBuf {
        self.folder.join("drafts")
    }

    fn print(&self, title: String, picture: Flat, _: String) -> Result<(), String> {
        let size = (picture.width, picture.height);
        self.printed
            .lock()
            .unwrap()
            .push((title, size, picture.pixels[0]));
        Ok(())
    }
}

struct Desk {
    app: Harness<Paint>,
    hand: Arc<Hand>,
    folder: tempfile::TempDir,
}

/// As a display with 150% shows it, such as the one of a small laptop.
const SCALE: f32 = 1.5;

impl Desk {
    fn new() -> Desk {
        Desk::with(|_| Vec::new())
    }

    fn with(args: impl FnOnce(&Path) -> Vec<String>) -> Desk {
        let folder = tempfile::tempdir().unwrap();
        let args = args(folder.path());
        let hand = Arc::new(Hand {
            folder: folder.path().into(),
            ..Hand::default()
        });
        let app = Desk::start(&hand, args, serde_json::Value::Null);
        Desk { app, hand, folder }
    }

    fn start(hand: &Arc<Hand>, args: Vec<String>, saved: serde_json::Value) -> Harness<Paint> {
        let outside = hand.clone();
        let mut app = Harness::with(APP, SCALE, saved, args, move |start, cx| {
            Paint::with(outside.clone(), start, cx)
        });
        app.wait();
        app
    }

    /// As when the desktop is replaced: the session manager ends every app, and starts it again with what it has saved.
    fn starts_again(self) -> Desk {
        let Desk {
            mut app,
            hand,
            folder,
        } = self;
        let saved = app.saved();
        // It writes until its end.
        drop(app);
        let app = Desk::start(&hand, Vec::new(), saved);
        Desk { app, hand, folder }
    }

    /// With a picture of a screen of this size, as the key for it takes it.
    fn with_screen(width: i32, height: i32) -> Desk {
        Desk::with(|folder| {
            let path = folder.join("Screen 2026-12-27 10.41.07.png");
            let bytes = files::encode(screen(width, height), Form::Png, true).unwrap();
            std::fs::write(&path, bytes).unwrap();
            vec![format!("{MARK}{}", path.display())]
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// How many pixels of the screen one of the picture has.
    fn zoom(&self) -> f64 {
        let words = self.name("paint.scale");
        let percent: f64 = words.trim_end_matches('%').parse().unwrap();
        if [50.0, 100.0, 200.0, 400.0].contains(&percent) {
            return percent / 100.0;
        }
        // All of a picture shows, and that has parts of a percent. These tests only do that with one 1920 pixels wide.
        let paper = self.app.node("paint.canvas").bounds.width * f64::from(SCALE);
        (paper - 24.0) / 1920.0
    }

    fn name(&self, id: &str) -> String {
        self.app.node(id).name
    }

    /// Moves the pointer to a pixel of the picture, as it shows at this zoom.
    fn point(&mut self, x: f64, y: f64, zoom: f64) {
        let node = self.app.node("paint.canvas");
        let margin = 9.0;
        let place = |at: f64, start: f64| start + (margin + (at + 0.5) * zoom) / f64::from(SCALE);
        let (x, y) = (place(x, node.bounds.x), place(y, node.bounds.y));
        self.app.move_to(x, y);
    }

    fn pull(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.pull_with(MouseButton::Left, from, to);
    }

    fn pull_with(&mut self, button: MouseButton, from: (f64, f64), to: (f64, f64)) {
        let zoom = self.zoom();
        self.point(from.0, from.1, zoom);
        self.app.press_button(button);
        for part in [0.3, 0.7, 1.0] {
            let at = |from: f64, to: f64| from + (to - from) * part;
            self.point(at(from.0, to.0), at(from.1, to.1), zoom);
        }
        self.app.release_button(button);
    }

    fn click(&mut self, x: f64, y: f64) {
        let zoom = self.zoom();
        self.point(x, y, zoom);
        self.app.press_button(MouseButton::Left);
        self.app.release_button(MouseButton::Left);
    }

    /// What `Ctrl+C` puts on the clipboard.
    fn copied(&mut self) -> Flat {
        self.app.press("Ctrl+C");
        self.app.wait();
        let carried = self.app.copied().expect("something was copied");
        let (_, png) = carried
            .forms
            .iter()
            .find(|(form, _)| form == "image/png")
            .unwrap();
        files::decode(png).unwrap()
    }

    fn picture(&mut self, name: &str) {
        self.picture_of("paint", name);
    }

    fn picture_of(&mut self, window: &str, name: &str) {
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let picture = self.app.picture_of(window);
            write_png(&picture, Path::new(&folder).join(name)).unwrap();
        }
    }
}

/// Something like a desktop: a ground, a window with a title, and lines of text in it.
fn screen(width: i32, height: i32) -> Flat {
    let mut image = Image::plain(width, height, [58, 110, 165, 255]);
    image.fill(300, 160, 900, 620, [212, 208, 200, 255]);
    image.fill(306, 166, 888, 28, [10, 36, 106, 255]);
    for line in 0..20 {
        image.fill(
            330,
            230 + line * 26,
            200 + (line * 97) % 560,
            9,
            [64, 64, 64, 255],
        );
    }
    image.fill(1040, 720, 120, 36, [180, 176, 168, 255]);
    image.fill(0, height - 42, width, 42, [212, 208, 200, 255]);
    image.all()
}

#[test]
fn profile_restores_drawing_tools_separately_from_the_picture() {
    let mut desk = Desk::new();
    let defaults = desk.app.preferences();
    desk.app.click("paint.tool.line");
    desk.app.click("paint.line.3");
    desk.app.click("paint.color.16");
    let choices = desk.app.preferences();
    assert_eq!(choices["tool"], "line");
    assert_eq!(choices["line"], 3);
    assert_eq!(choices["colors"], json!([RED, WHITE]));

    let mut saved = desk.app.saved();
    assert!(saved["app"].get("tools").is_none());
    saved["app"]["tools"] = json!({"tool": "eraser", "bold": true});
    desk.app.restart_with(saved);
    assert!(desk.app.node("paint.tool.line").selected);
    assert!(desk.app.node("paint.line.3").selected);
    assert_eq!(desk.app.preferences(), choices);
    desk.pull((20.0, 20.0), (60.0, 20.0));
    let drawn = desk.copied();
    assert_eq!(drawn.get(40, 20), Some(RED));

    desk.app
        .set_preferences(json!({"tool": "text", "bold": true, "letters": 40}));
    assert!(desk.app.node("paint.tool.text").selected);
    assert_eq!(desk.app.node("paint.bold").checked, Some(true));
    assert_eq!(desk.app.preferences()["line"], defaults["line"]);
    desk.app.set_preferences(json!({}));
    assert_eq!(desk.app.preferences(), defaults);
    assert!(desk.app.node("paint.tool.pencil").selected);
    assert_eq!(desk.copied(), drawn);
    desk.app.press("Ctrl+Z");
    assert_eq!(desk.copied().get(40, 20), Some(WHITE));
}

#[test]
fn profile_remembers_a_mark_without_saving_the_automatic_screenshot_tools() {
    let mut desk = Desk::with_screen(1920, 1080);
    let mut choices = desk.app.preferences();
    assert_eq!(choices["tool"], "pencil");
    assert!(choices.get("mark").is_none());
    desk.pull((100.0, 100.0), (200.0, 200.0));
    choices["mark"] = json!({"tool": "ellipse", "color": RED});
    assert_eq!(desk.app.preferences(), choices);
    desk.app.set_preferences(choices.clone());
    assert!(desk.app.node("paint.tool.ellipse").selected);
    desk.app.click("paint.line.3");
    choices["line"] = json!(3);
    assert_eq!(desk.app.preferences(), choices);
    desk.app.press("Ctrl+A");
    desk.app.click("paint.transparent");
    choices["covers"] = json!(false);
    assert_eq!(desk.app.preferences(), choices);
}

#[test]
fn a_red_circle_on_a_picture_of_the_screen_takes_one_pull_and_one_key() {
    let mut desk = Desk::with_screen(1920, 1080);
    // All of it shows, and the ellipse is there already, in red and as wide as such a picture needs.
    assert_eq!(
        desk.app.windows()[0].title,
        "Screen 2026-12-27 10.41.07.png - Paint"
    );
    assert!(desk.zoom() < 0.8);
    assert!(desk.app.node("paint.tool.ellipse").selected);
    assert!(desk.app.node("paint.line.5").selected);
    desk.pull((1000.0, 690.0), (1200.0, 785.0));
    desk.picture("circle.png");
    let copied = desk.copied();
    assert_eq!((copied.width, copied.height), (1920, 1080));
    assert_eq!(copied.get(1100, 692), Some(RED));
    assert_eq!(
        copied.get(1100, 740),
        Some([180, 176, 168, 255]),
        "it is open inside"
    );
    assert_eq!(copied.get(500, 100), Some([58, 110, 165, 255]));
}

#[test]
fn cropping_takes_a_pull_and_a_key_more() {
    let mut desk = Desk::with_screen(1920, 1080);
    desk.pull((1000.0, 690.0), (1200.0, 785.0));
    desk.app.click("paint.tool.select");
    desk.pull((300.0, 160.0), (1199.0, 779.0));
    let selected = desk.name("paint.dimensions");
    desk.picture("selected.png");
    desk.app.press("Ctrl+Shift+X");
    assert_eq!(desk.name("paint.dimensions"), selected);
    let copied = desk.copied();
    // A pixel of the screen is more than one of the picture here.
    assert!(
        (copied.width - 900).abs() <= 3 && (copied.height - 620).abs() <= 3,
        "{copied:?}"
    );
    assert_eq!(format!("{} × {}", copied.width, copied.height), selected);
    // It is the picture now, so it can be taken back.
    desk.app.press("Ctrl+Z");
    assert_eq!(
        desk.name("paint.dimensions"),
        selected,
        "the selection is back"
    );
    desk.app.press("Escape");
    assert_eq!(desk.name("paint.dimensions"), "1920 × 1080");
}

#[test]
fn an_empty_sheet_becomes_the_picture_that_is_pasted() {
    let mut desk = Desk::new();
    let png = files::encode(screen(1920, 1080), Form::Png, true).unwrap();
    desk.app.others_copy(Carried::new("image/png", &png));
    desk.app.press("Ctrl+V");
    desk.app.wait();
    assert_eq!(desk.name("paint.dimensions"), "1920 × 1080");
    assert!(desk.zoom() < 0.8);
    // The next one lies above it and can be moved.
    let small = files::encode(Image::plain(100, 50, RED).all(), Form::Png, true).unwrap();
    desk.app.others_copy(Carried::new("image/png", &small));
    desk.app.press("Ctrl+V");
    desk.app.wait();
    assert_eq!(desk.name("paint.dimensions"), "100 × 50");
    desk.pull((50.0, 25.0), (650.0, 425.0));
    desk.app.press("Escape");
    let copied = desk.copied();
    let middle = copied.get(650, 425);
    assert_eq!(middle, Some(RED));
    assert_eq!(copied.get(20, 20), Some([58, 110, 165, 255]));
}

/// Every tool on a white sheet at 100%, and a pixel that shows that it did something.
#[test]
fn every_tool_draws_what_it_says() {
    let mut desk = Desk::new();
    assert_eq!(desk.zoom(), 1.0);
    let get = |desk: &mut Desk, x: i32, y: i32| desk.copied().get(x, y);

    desk.pull((20.0, 20.0), (60.0, 20.0));
    assert_eq!(get(&mut desk, 40, 20), Some(BLACK), "the pencil");
    desk.pull_with(MouseButton::Right, (30.0, 20.0), (50.0, 20.0));
    assert_eq!(
        get(&mut desk, 40, 20),
        Some(WHITE),
        "with the background color"
    );

    desk.app.click("paint.color.16");
    for (tool, option, from, to, on, off) in [
        (
            "brush",
            "paint.brush.0.2",
            (100.0, 30.0),
            (160.0, 30.0),
            (130, 35),
            (130, 45),
        ),
        (
            "line",
            "paint.line.3",
            (200.0, 20.0),
            (260.0, 80.0),
            (230, 50),
            (230, 60),
        ),
        (
            "box",
            "paint.filling.outline",
            (300.0, 20.0),
            (360.0, 80.0),
            (300, 50),
            (330, 50),
        ),
        (
            "ellipse",
            "paint.filling.solid",
            (400.0, 20.0),
            (460.0, 80.0),
            (430, 50),
            (401, 21),
        ),
        (
            "rounded",
            "paint.filling.solid",
            (500.0, 20.0),
            (560.0, 80.0),
            (500, 50),
            (500, 20),
        ),
    ] {
        desk.app.click(&format!("paint.tool.{tool}"));
        desk.app.click(option);
        desk.pull(from, to);
        assert_eq!(get(&mut desk, on.0, on.1), Some(RED), "{tool}");
        assert_eq!(get(&mut desk, off.0, off.1), Some(WHITE), "{tool}");
    }

    desk.app.click("paint.tool.fill");
    desk.app.click("paint.color.20");
    desk.click(330.0, 50.0);
    assert_eq!(
        get(&mut desk, 340, 60),
        Some([0, 0, 255, 255]),
        "filled up to the line"
    );
    assert_eq!(get(&mut desk, 380, 60), Some(WHITE));

    desk.app.click("paint.tool.pick");
    desk.click(430.0, 50.0);
    assert!(
        desk.app
            .node("paint.colors")
            .value
            .unwrap()
            .starts_with("#ff0000")
    );
    assert!(
        desk.app.node("paint.tool.fill").selected,
        "back to the tool before"
    );

    desk.app.click("paint.tool.eraser");
    desk.pull((430.0, 30.0), (430.0, 70.0));
    assert_eq!(get(&mut desk, 430, 50), Some(WHITE), "rubbed out");

    desk.app.click("paint.tool.polygon");
    desk.app.click("paint.filling.both");
    desk.pull((100.0, 150.0), (200.0, 150.0));
    desk.click(200.0, 250.0);
    desk.click(100.0, 250.0);
    desk.click(101.0, 151.0);
    assert_eq!(get(&mut desk, 100, 200), Some(RED), "closed where it began");

    desk.app.click("paint.tool.curve");
    desk.pull((300.0, 200.0), (400.0, 200.0));
    desk.pull((350.0, 200.0), (350.0, 280.0));
    assert_eq!(get(&mut desk, 350, 260), Some(RED), "bent once");
    desk.app.press("Ctrl+Z");
    assert_eq!(get(&mut desk, 350, 260), Some(WHITE));

    desk.app.click("paint.tool.spray");
    desk.pull((500.0, 200.0), (540.0, 200.0));
    let copied = desk.copied();
    let dots = (480..560).flat_map(|x| (180..220).map(move |y| (x, y)));
    assert!(
        dots.filter(|(x, y)| copied.get(*x, *y) == Some(RED))
            .count()
            > 20
    );
    desk.picture("tools.png");
}

#[test]
fn shift_keeps_a_line_straight_and_makes_a_circle_round() {
    let mut desk = Desk::new();
    desk.app.hold(Mods::SHIFT);
    desk.pull((20.0, 20.0), (90.0, 45.0));
    desk.app.click("paint.tool.ellipse");
    desk.app.hold(Mods::SHIFT);
    desk.pull((200.0, 100.0), (300.0, 140.0));
    desk.app.hold(Mods::NONE);
    let copied = desk.copied();
    let black = |x: i32, y: i32| copied.get(x, y) != Some(WHITE);
    assert!((20..=90).all(|x| black(x, 20)) && !black(90, 45));
    assert!(black(250, 100) && black(250, 200) && black(200, 150) && black(300, 150));
}

#[test]
fn a_text_is_written_where_it_was_pulled_open() {
    let mut desk = Desk::new();
    desk.app.click("paint.tool.text");
    desk.pull((100.0, 100.0), (400.0, 160.0));
    assert_eq!(desk.app.cursor(), Cursor::Text);
    desk.app.type_text("Doma");
    desk.app.press("Backspace");
    // The keyboard stays with the text.
    desk.app.click("paint.bold");
    desk.app.type_text("a OS");
    assert!(desk.app.node("paint.canvas").focused);
    assert_eq!(desk.app.node("paint.bold").checked, Some(true));
    desk.picture("text.png");
    // `Delete` is for the text here, although a menu has it, too.
    desk.app.press("Home");
    desk.app.press("Delete");
    desk.click(600.0, 400.0);
    let copied = desk.copied();
    let ink = |from: i32, to: i32| {
        let all = (from..to).flat_map(|x| (100..160).map(move |y| (x, y)));
        all.filter(|(x, y)| copied.get(*x, *y) != Some(WHITE))
            .count()
    };
    assert!(ink(100, 400) > 100);
    assert_eq!(ink(401, 700), 0);
    desk.app.press("Ctrl+Z");
    assert!(desk.copied().pixels.iter().all(|pixel| *pixel == WHITE));
}

#[test]
fn undo_goes_back_through_everything_and_forward_again() {
    let mut desk = Desk::new();
    for at in 0..30 {
        let y = 10.0 + f64::from(at) * 10.0;
        desk.pull((10.0, y), (90.0, y));
    }
    let drawn = |desk: &mut Desk| {
        let copied = desk.copied();
        (0..30)
            .filter(|at| copied.get(50, 10 + at * 10) == Some(BLACK))
            .count()
    };
    assert_eq!(drawn(&mut desk), 30);
    (0..30).for_each(|_| desk.app.press("Ctrl+Z"));
    assert_eq!(drawn(&mut desk), 0);
    (0..12).for_each(|_| desk.app.press("Ctrl+Y"));
    assert_eq!(drawn(&mut desk), 12);
}

#[test]
fn a_changed_picture_asks_before_it_closes() {
    let mut desk = Desk::with_screen(1920, 1080);
    let path = desk.path("Screen 2026-12-27 10.41.07.png");
    let before = std::fs::read(&path).unwrap();
    desk.pull((1000.0, 690.0), (1200.0, 785.0));
    let held = desk.hand.holds.lock().unwrap().clone();
    assert_eq!(held, ["Screen 2026-12-27 10.41.07.png isn't saved"]);
    desk.app.close("paint");
    assert!(desk.app.windows().len() == 2, "it asks");
    desk.picture_of("paint.dialog", "question.png");
    desk.app.click("paint.cancel");
    assert_eq!(desk.app.windows().len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), before, "nothing was written");

    desk.app.close("paint");
    desk.app.click("paint.ask.save");
    desk.app.wait();
    assert!(desk.app.windows().is_empty() && desk.app.has_quit());
    let saved = files::read(&path).unwrap();
    assert_eq!(saved.get(1100, 692), Some(RED));
}

#[test]
fn a_new_picture_asks_for_a_name_and_a_kind() {
    let mut desk = Desk::new();
    desk.pull((20.0, 20.0), (60.0, 20.0));
    // Without an ending, it gets that of the kind that was set.
    *desk.hand.chooses.lock().unwrap() = Some((desk.path("drawing"), Some(Form::Jpeg)));
    desk.app.press("Ctrl+S");
    desk.app.wait();
    let asked = desk.hand.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [(
            Wanted::Save("Untitled.png".into(), Form::Png),
            "a-window".to_string()
        )]
    );
    assert_eq!(desk.app.windows()[0].title, "drawing.jpg - Paint");
    assert!(files::read(&desk.path("drawing.jpg")).is_ok());
    // From now on it is known where it belongs, and nothing is lost by closing.
    desk.app.close("paint");
    assert!(desk.app.has_quit());
}

#[test]
fn what_was_copied_is_there_after_the_window_is_closed() {
    let mut desk = Desk::new();
    desk.copied();
    desk.app.close("paint");
    assert!(desk.app.windows().is_empty());
    assert!(
        !desk.app.has_quit(),
        "it goes on until something else is copied"
    );
    desk.app.others_copy(Carried::text("something else"));
    assert!(desk.app.has_quit());
}

/// An update of Doma starts Paint again. The steps back are gone then, and nothing else.
#[test]
fn a_picture_that_is_not_saved_outlives_an_update() {
    let mut desk = Desk::new();
    desk.pull((20.0, 20.0), (90.0, 45.0));
    let drawn = desk.copied();
    // In this very moment, nothing has written it down.
    let mut desk = desk.starts_again();
    assert_eq!(desk.copied(), drawn);
    assert_eq!(
        desk.hand.holds.lock().unwrap().last().unwrap(),
        "Untitled isn't saved"
    );
    // A crash or an empty battery leaves no time to write.
    desk.pull((20.0, 100.0), (90.0, 100.0));
    desk.app.pass(std::time::Duration::from_secs(3));
    desk.app.wait();
    let draft = files::read(&desk.path("drafts/paint.png")).unwrap();
    assert_eq!(draft, desk.copied());
    // Whoever doesn't want it any more is asked once, and never sees it again.
    desk.app.close("paint");
    desk.app.click("paint.ask.dont-save");
    assert_eq!(std::fs::read_dir(desk.path("drafts")).unwrap().count(), 0);
    let mut desk = desk.starts_again();
    assert!(desk.copied().pixels.iter().all(|pixel| *pixel == WHITE));
}

#[test]
fn a_file_that_is_no_picture_says_so_and_harms_nothing() {
    let mut desk = Desk::with(|folder| {
        let path = folder.join("notes.png");
        std::fs::write(&path, "only text").unwrap();
        vec![path.to_str().unwrap().into()]
    });
    assert_eq!(desk.app.windows().len(), 2);
    let question = desk.app.node("paint.problem").name;
    assert_eq!(question, "notes.png can't be opened");
    desk.picture_of("paint.dialog", "problem.png");
    desk.app.click("paint.ok");
    assert_eq!(desk.app.windows()[0].title, "Untitled - Paint");
}

#[test]
fn a_transparent_picture_says_what_a_jpeg_does_to_it() {
    let mut desk = Desk::new();
    let png = files::encode(Image::plain(30, 30, [0; 4]).all(), Form::Png, true).unwrap();
    desk.app.others_copy(Carried::new("image/png", &png));
    desk.app.press("Ctrl+V");
    desk.app.wait();
    *desk.hand.chooses.lock().unwrap() = Some((desk.path("a.jpg"), Some(Form::Jpeg)));
    desk.app.press("Ctrl+S");
    desk.app.wait();
    assert!(!desk.path("a.jpg").exists());
    desk.picture_of("paint.dialog", "transparent.png");
    desk.app.click("paint.ok");
    desk.app.wait();
    assert_eq!(
        files::read(&desk.path("a.jpg")).unwrap().get(5, 5),
        Some(WHITE)
    );
    // A PNG keeps it.
    *desk.hand.chooses.lock().unwrap() = Some((desk.path("a.png"), Some(Form::Png)));
    desk.app.press("Ctrl+Shift+S");
    desk.app.wait();
    assert_eq!(
        files::read(&desk.path("a.png")).unwrap().get(5, 5),
        Some([0; 4])
    );
}

#[test]
fn the_wheel_with_ctrl_comes_closer_to_what_is_below_the_pointer() {
    let mut desk = Desk::with_screen(1920, 1080);
    let zoom = desk.zoom();
    desk.point(1100.0, 740.0, zoom);
    let place = desk.name("paint.place");
    desk.app.turn_wheel(-1, Mods::CTRL);
    assert_eq!(desk.zoom(), 1.0);
    desk.app.turn_wheel(-1, Mods::CTRL);
    assert_eq!(desk.zoom(), 2.0);
    let (x, y) = place.split_once(", ").unwrap();
    let now = desk.name("paint.place");
    let (now_x, now_y) = now.split_once(", ").unwrap();
    let near = |a: &str, b: &str| a.parse::<i32>().unwrap().abs_diff(b.parse().unwrap()) <= 2;
    assert!(near(x, now_x) && near(y, now_y), "{place} and {now}");
    desk.picture("closer.png");
}

#[test]
fn the_dialogs_change_the_size_and_the_colors() {
    let mut desk = Desk::with_screen(1920, 1080);
    desk.app.press("Ctrl+W");
    desk.picture_of("paint.dialog", "stretch.png");
    desk.app.click("paint.stretch.across");
    desk.app.press("Ctrl+A");
    desk.app.type_text("50");
    desk.app.click("paint.ok");
    assert_eq!(desk.name("paint.dimensions"), "960 × 540");
    desk.app.press("Ctrl+E");
    desk.picture_of("paint.dialog", "attributes.png");
    desk.app.click("paint.size.width");
    desk.app.press("Ctrl+A");
    desk.app.type_text("500");
    desk.app.press("Return");
    assert_eq!(desk.name("paint.dimensions"), "500 × 540");
    desk.app.press("Ctrl+R");
    assert_eq!(desk.name("paint.dimensions"), "540 × 500");
    desk.app.double_click("paint.color.3");
    desk.picture_of("paint.dialog", "color.png");
    desk.app.click("paint.mix.code");
    desk.app.press("Ctrl+A");
    desk.app.type_text("#123456");
    desk.app.click("paint.ok");
    assert_eq!(
        desk.app.preferences()["palette"][3],
        json!([18, 52, 86, 255])
    );
    assert_eq!(
        desk.app.node("paint.color.3").value.as_deref(),
        Some("#123456")
    );
    assert!(
        desk.app
            .node("paint.colors")
            .value
            .unwrap()
            .starts_with("#123456")
    );
}

#[test]
fn what_is_selected_goes_where_the_hand_and_the_keys_move_it() {
    let mut desk = Desk::new();
    desk.app.click("paint.color.16");
    desk.app.click("paint.tool.box");
    desk.app.click("paint.filling.solid");
    desk.pull((100.0, 100.0), (149.0, 149.0));
    desk.app.click("paint.tool.select");
    desk.pull((90.0, 90.0), (159.0, 159.0));
    assert_eq!(desk.name("paint.dimensions"), "70 × 70");
    desk.pull((120.0, 120.0), (320.0, 220.0));
    desk.app.press("Right");
    desk.app.press("Down");
    let red = |copied: &Flat, x: i32, y: i32| copied.get(x, y) == Some(RED);
    desk.app.press("Escape");
    let copied = desk.copied();
    assert!(!red(&copied, 120, 120), "the background is there now");
    let all = copied
        .pixels
        .iter()
        .enumerate()
        .filter(|(_, pixel)| **pixel == RED);
    let first = all.map(|(at, _)| (at % 870, at / 870)).next();
    assert_eq!(first, Some((301, 201)));
    assert!(red(&copied, 350, 250));
    assert!(!red(&copied, 300, 200) && !red(&copied, 351, 251));

    // A corner makes it larger. The first grip is the upper left one, and the last one the lower right one.
    desk.pull((301.0, 201.0), (350.0, 250.0));
    let grip = |desk: &Desk, number: u8| {
        let place = desk.app.node(&format!("paint.selection.{number}")).bounds;
        (place.x + place.width / 2.0, place.y + place.height / 2.0)
    };
    let from = grip(&desk, 8);
    desk.app.move_to(from.0, from.1);
    assert_eq!(desk.app.cursor(), Cursor::ResizeDown);
    desk.app.press_button(MouseButton::Left);
    desk.app.move_to(from.0 + 50.0 / 1.5, from.1 + 50.0 / 1.5);
    assert_eq!(
        desk.name("paint.dimensions"),
        "100 × 100",
        "the frame follows the hand"
    );
    desk.app.release_button(MouseButton::Left);
    assert_eq!(desk.name("paint.dimensions"), "100 × 100");
    desk.app.press("Escape");
    let copied = desk.copied();
    assert!(
        red(&copied, 390, 290) && !red(&copied, 405, 305),
        "and then the pixels"
    );
    desk.app.press("Ctrl+Z");
    assert!(!red(&desk.copied(), 390, 290));
    desk.app.press("Delete");
    assert!(!desk.copied().pixels.contains(&RED));
    desk.app.press("Ctrl+Z");
    desk.app.press("Escape");
    assert!(red(&desk.copied(), 330, 230));
}

#[test]
fn a_grip_of_the_paper_makes_it_larger() {
    let mut desk = Desk::new();
    desk.app.click("paint.color.16");
    desk.app.click("paint.colors");
    let place = desk.app.node("paint.wider").bounds;
    desk.app
        .move_to(place.x + place.width / 2.0, place.y + place.height / 2.0);
    desk.app.press_button(MouseButton::Left);
    desk.app
        .move_to(place.x + place.width / 2.0 - 40.0, place.y);
    assert_eq!(desk.name("paint.dimensions"), "810 × 480");
    desk.app
        .move_to(place.x + place.width / 2.0 + 20.0, place.y);
    desk.app.release_button(MouseButton::Left);
    assert_eq!(desk.name("paint.dimensions"), "900 × 480");
    let copied = desk.copied();
    assert_eq!(
        (copied.get(869, 5), copied.get(870, 5)),
        (Some(WHITE), Some(RED))
    );
}

#[test]
fn a_file_that_is_dropped_opens_beside_what_is_there() {
    let mut desk = Desk::new();
    desk.pull((20.0, 20.0), (60.0, 20.0));
    let path = desk.path("a b.png");
    std::fs::write(
        &path,
        files::encode(screen(1300, 800), Form::Png, true).unwrap(),
    )
    .unwrap();
    let address = format!("file://{}", path.display().to_string().replace(' ', "%20"));
    desk.app.drag_in(&[(FILES, address.as_bytes())]);
    desk.app.hover("paint.canvas");
    desk.app.release_button(MouseButton::Left);
    desk.app.wait();
    let titles: Vec<_> = desk
        .app
        .windows()
        .iter()
        .map(|window| window.title.clone())
        .collect();
    assert_eq!(titles, ["Untitled - Paint", "a b.png - Paint"]);
}

#[test]
fn the_whole_picture_goes_to_the_print_window() {
    let mut desk = Desk::with_screen(320, 200);
    desk.app.press("Ctrl+P");
    desk.app.wait();
    desk.app.click("paint.menu.file");
    desk.app.click("paint.print");
    desk.app.wait();
    let printed = desk.hand.printed.lock().unwrap();
    let one = (
        "Screen 2026-12-27 10.41.07.png".to_owned(),
        (320, 200),
        screen(320, 200).pixels[0],
    );
    assert_eq!(*printed, [one.clone(), one]);
}

#[test]
fn word_keys_keep_the_anchor_in_a_text_box() {
    let mut desk = Desk::new();
    desk.app.click("paint.tool.text");
    desk.pull((100.0, 100.0), (400.0, 160.0));
    desk.app.type_text("one two");
    desk.app.press("Ctrl+Shift+Left");
    desk.app.press("Ctrl+C");
    assert_eq!(desk.app.clipboard(), "two");
    desk.app.press("Ctrl+Left");
    desk.app.press("Ctrl+Shift+Right");
    desk.app.press("Ctrl+C");
    assert_eq!(desk.app.clipboard(), "one");
}
