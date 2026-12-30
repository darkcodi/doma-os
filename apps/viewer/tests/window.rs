//! The viewer without a display, with real files that a process of its own reads. The toolkit looks for mistakes in the layout
//! of whatever shows here, at every scale.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-viewer --test window` writes pictures of it.

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use doma_toolkit::*;
use doma_viewer::{APP, Viewer, places};
use image::{Rgb, RgbImage, Rgba, RgbaImage};

/// What reads the pictures of these tests, started by them.
#[test]
fn reads_pictures() {
    doma_picture_reader::testing::reader();
}

struct Stage {
    home: tempfile::TempDir,
    app: Harness<Viewer>,
}

/// The left half is red and the right half blue.
fn two(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, _| {
        Rgb(if x < width / 2 {
            [200, 40, 30]
        } else {
            [20, 60, 190]
        })
    })
}

/// A home folder with four pictures and a file that isn't one.
fn home() -> tempfile::TempDir {
    doma_picture_reader::testing::read_here("reads_pictures");
    let home = tempfile::tempdir().unwrap();
    let pictures = home.path().join("Pictures");
    fs::create_dir(&pictures).unwrap();
    two(1600, 900).save(pictures.join("1 harbor.jpg")).unwrap();
    two(300, 600)
        .save(pictures.join("2 lighthouse.jpg"))
        .unwrap();
    let round = RgbaImage::from_fn(64, 64, |x, y| {
        Rgba([9, 90, 9, if x + y < 64 { 255 } else { 0 }])
    });
    round.save(pictures.join("3 logo.png")).unwrap();
    fs::write(
        pictures.join("4 raw.nef"),
        b"MM\0*nothing that anybody knows",
    )
    .unwrap();
    fs::write(pictures.join("notes.txt"), "no picture").unwrap();
    home
}

fn open(home: tempfile::TempDir, names: &[&str]) -> Stage {
    let place = home.path().to_owned();
    let files = names
        .iter()
        .map(|name| place.join("Pictures").join(name).display().to_string());
    let files: Vec<String> = files.collect();
    let mut app = Harness::with(
        APP,
        1.0,
        serde_json::Value::Null,
        files,
        move |start, cx| Viewer::with(places(&place), start, cx),
    );
    app.wait();
    Stage { home, app }
}

impl Stage {
    /// `1600x900 44% 1/4`
    fn about(&self) -> String {
        self.app.node("viewer.picture").value.unwrap_or_default()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.path().join("Pictures").join(name)
    }

    fn picture(&mut self, name: &str) {
        if let Ok(folder) = std::env::var("DOMA_PICTURES") {
            self.app
                .save_picture(format!("{folder}/viewer-{name}.png"))
                .unwrap();
        }
    }
}

#[test]
fn viewer_follows_explorer_preferences_without_changing_the_current_picture() {
    let home = home();
    std::fs::write(
        home.path().join("explorer.json"),
        r#"{"app":{"folders":[{"folder":"~/Pictures","hidden":true}]}}"#,
    )
    .unwrap();
    two(10, 10)
        .save(home.path().join("Pictures/.hidden.png"))
        .unwrap();
    let mut s = open(home, &["2 lighthouse.jpg"]);
    // The title follows the chosen file even while the decoder is still at work.
    let shows = |s: &Stage, name: &str| {
        assert_eq!(s.app.windows()[0].title, format!("{name} - Picture Viewer"));
    };
    s.app.press("Home");
    s.app.wait();
    shows(&s, "1 harbor.jpg");
    s.app.press("Right");
    s.app.wait();
    shows(&s, "2 lighthouse.jpg");
    let choices = serde_json::json!({"folders":{"~/Pictures":{"backwards":true,"hidden":true}}});
    s.app.set_preferences(choices.clone());
    s.app.wait();
    shows(&s, "2 lighthouse.jpg");
    s.app.press("Right");
    s.app.wait();
    shows(&s, "1 harbor.jpg");
    s.app.restart();
    s.app.wait();
    s.app.press("Right");
    s.app.wait();
    shows(&s, ".hidden.png");
    s.app.press("Left");
    s.app.wait();
    s.app.set_preferences(serde_json::json!({}));
    s.app.wait();
    s.app.press("Right");
    s.app.wait();
    shows(&s, "2 lighthouse.jpg");
    let selected = [s.file("1 harbor.jpg"), s.file("3 logo.png")];
    s.app
        .call(&selected.each_ref().map(|file| file.to_str().unwrap()));
    s.app.wait();
    s.app.set_preferences(choices);
    s.app.wait();
    shows(&s, "1 harbor.jpg");
    s.app.press("Right");
    s.app.wait();
    shows(&s, "3 logo.png");
}

#[test]
fn one_picture_leads_to_all_others_of_its_folder() {
    let mut s = open(home(), &["2 lighthouse.jpg"]);
    assert!(
        s.about().starts_with("300x600 ") && s.about().ends_with(" 2/4"),
        "{}",
        s.about()
    );
    s.picture("upright");
    s.app.click("viewer.next");
    s.app.wait();
    assert_eq!(s.about(), "64x64 100% 3/4");
    s.picture("clear");
    s.app.press("Right");
    s.app.wait();
    assert_eq!(
        s.app.node("viewer.problem").name,
        "Doma can't show this kind of picture yet."
    );
    s.picture("unknown");
    s.app.press("PageDown");
    s.app.wait();
    assert!(
        s.about().starts_with("1600x900 ") && s.about().ends_with(" 1/4"),
        "after the last comes the first"
    );
    s.app.press("Left");
    s.app.press("Backspace");
    s.app.wait();
    assert_eq!(s.about(), "64x64 100% 3/4");
}

#[test]
fn without_a_file_it_begins_with_pictures_and_says_if_there_are_none() {
    let s = open(home(), &[]);
    assert!(s.about().ends_with(" 1/4"));
    doma_picture_reader::testing::read_here("reads_pictures");
    let mut s = open(tempfile::tempdir().unwrap(), &[]);
    assert_eq!(
        s.app.node("viewer.problem").name,
        "There is no picture here. Open one in Explorer."
    );
    s.picture("empty");
}

#[test]
fn several_files_are_all_there_is() {
    let mut s = open(home(), &["3 logo.png", "1 harbor.jpg", "notes.txt"]);
    assert_eq!(s.about(), "64x64 100% 1/2");
    s.app.press("Space");
    s.app.wait();
    assert!(s.about().ends_with(" 2/2"));
}

fn percent(s: &Stage) -> u32 {
    let about = s.about();
    about
        .split(' ')
        .nth(1)
        .unwrap()
        .trim_end_matches('%')
        .parse()
        .unwrap()
}

#[test]
fn the_wheel_fingers_keys_and_buttons_make_it_larger() {
    let mut s = open(home(), &["1 harbor.jpg"]);
    let all = percent(&s);
    assert!((40..50).contains(&all), "{all}");
    s.picture("window");
    s.app.scroll("viewer.picture", -54.0);
    let notch = percent(&s);
    assert!(
        (all * 110 / 100..all * 120 / 100).contains(&notch),
        "{all} {notch}"
    );
    s.app.pinch("viewer.picture", 2.0);
    assert!(
        percent(&s).abs_diff(notch * 2) <= 1,
        "{} {notch}",
        percent(&s)
    );
    s.picture("closer");
    // Two fingers in one direction move it, and don't make it larger.
    let (before, by) = (s.app.picture(), percent(&s));
    s.app
        .flick("viewer.picture", (30.0, 0.0), Duration::from_secs(1));
    assert_eq!(percent(&s), by);
    assert_ne!(s.app.picture(), before);
    s.app.click("viewer.actual-size");
    assert_eq!(percent(&s), 100);
    s.app.press("Plus");
    assert_eq!(percent(&s), 125);
    s.app.click("viewer.zoom-out");
    assert_eq!(percent(&s), 100);
    s.app.press("0");
    assert_eq!(percent(&s), all);
    s.app.double_click("viewer.picture");
    assert_eq!(percent(&s), 100);
    s.app.double_click("viewer.picture");
    assert_eq!(percent(&s), all);
    // Another picture begins with all of it.
    s.app.press("Plus");
    s.app.press("Right");
    s.app.press("Left");
    s.app.wait();
    assert_eq!(percent(&s), all);
}

#[test]
fn a_turn_stays_until_it_is_saved_or_the_viewer_closes() {
    let mut s = open(home(), &["1 harbor.jpg"]);
    let before = fs::read(s.file("1 harbor.jpg")).unwrap();
    s.app.click("viewer.turn-right");
    assert!(s.about().ends_with(" turned right"), "{}", s.about());
    s.picture("turned");
    s.app.press("Right");
    s.app.press("Left");
    s.app.wait();
    assert!(s.about().ends_with(" turned right"), "it is remembered");
    assert_eq!(
        fs::read(s.file("1 harbor.jpg")).unwrap(),
        before,
        "and nothing is written"
    );
    s.app.press("Ctrl+S");
    s.app.wait();
    assert!(
        s.about().starts_with("900x1600 ") && s.about().ends_with(" 1/4"),
        "{}",
        s.about()
    );
    // A picture that has no room for that can only be looked at.
    s.app.press("End");
    s.app.press("Left");
    s.app.wait();
    s.app.press("Ctrl+L");
    s.app.right_click("viewer.picture");
    let menu = s.app.open_menu();
    let save = menu
        .iter()
        .find(|item| item.id == "viewer.save-turn")
        .unwrap();
    assert!(save.disabled);
    s.picture("menu");
}

#[test]
fn what_is_deleted_is_in_the_trash_and_the_next_one_shows() {
    let mut s = open(home(), &["1 harbor.jpg"]);
    s.app.press("Delete");
    s.app.wait();
    assert!(
        s.about().starts_with("300x600 ") && s.about().ends_with(" 1/3"),
        "{}",
        s.about()
    );
    assert!(!s.file("1 harbor.jpg").exists());
    assert!(s.home.path().join("data/Trash/files/1 harbor.jpg").exists());
    // It is gone by the time somebody deletes it.
    fs::remove_file(s.file("2 lighthouse.jpg")).unwrap();
    s.app.press("Delete");
    s.app.wait();
    assert!(
        s.app
            .windows()
            .iter()
            .any(|window| window.key == "viewer.notice")
    );
}

#[test]
fn a_slide_show_covers_the_display_and_goes_on_by_itself() {
    let mut s = open(home(), &["1 harbor.jpg"]);
    let is_full = |s: &Stage| s.app.windows()[0].full_screen;
    s.app.click("viewer.slide-show");
    assert!(is_full(&s) && !s.app.has("viewer.next"));
    assert!(s.app.windows()[0].keeps_awake);
    s.picture("slides");
    s.app.pass(Duration::from_secs(4));
    s.app.wait();
    assert!(s.about().ends_with(" 1/4"));
    s.app.pass(Duration::from_secs(2));
    s.app.wait();
    assert!(s.about().ends_with(" 2/4"), "{}", s.about());
    s.app.press("Escape");
    assert!(!is_full(&s) && !s.app.has_quit());
    s.app.pass(Duration::from_secs(20));
    s.app.wait();
    assert!(s.about().ends_with(" 2/4"), "and then it stands");
    s.app.press("F11");
    assert!(is_full(&s));
    s.app.press("F11");
    s.app.press("Escape");
    assert!(s.app.has_quit());
}

#[test]
fn a_picture_that_moves_does_so() {
    let home = home();
    let file = fs::File::create(home.path().join("Pictures/film.gif")).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    encoder
        .set_repeat(image::codecs::gif::Repeat::Infinite)
        .unwrap();
    for color in [[200, 40, 30, 255], [20, 60, 190, 255]] {
        let delay = image::Delay::from_numer_denom_ms(500, 1);
        let picture = RgbaImage::from_pixel(80, 60, Rgba(color));
        encoder
            .encode_frame(image::Frame::from_parts(picture, 0, 0, delay))
            .unwrap();
    }
    drop(encoder);
    let mut s = open(home, &["film.gif"]);
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(s.app.picture());
        s.app.pass(Duration::from_millis(510));
        s.app.wait();
    }
    let same = |one: usize, other: usize| seen[one] == seen[other];
    assert_eq!([same(0, 1), same(0, 2)], [false, true]);
}

#[test]
fn facts_and_copies() {
    let mut s = open(home(), &["3 logo.png"]);
    s.app.press("Ctrl+C");
    s.app.wait();
    let taken = s.app.taken().unwrap();
    let (_, files) = taken.forms.iter().find(|(form, _)| form == FILES).unwrap();
    assert!(
        String::from_utf8_lossy(files)
            .trim_end()
            .ends_with("/Pictures/3%20logo.png")
    );
    let (_, bytes) = taken
        .forms
        .iter()
        .find(|(form, _)| form == "image/png")
        .unwrap();
    assert_eq!(bytes[..], fs::read(s.file("3 logo.png")).unwrap());
    s.app.press("Alt+Return");
    s.app.activate_window("viewer.properties");
    s.picture("properties");
    let words = format!("{:?}", s.app.tree_of("viewer.properties"));
    assert!(
        words.contains("64 x 64 pixels") && words.contains("PNG picture"),
        "{words}"
    );
    s.app.press("Escape");
    assert_eq!(s.app.windows().len(), 1);
}

#[test]
fn it_opens_the_file_of_a_second_start_and_comes_back_after_a_restart() {
    let mut s = open(home(), &["1 harbor.jpg"]);
    let other = s.file("3 logo.png").display().to_string();
    s.app.call(&[&other]);
    s.app.wait();
    assert_eq!(s.about(), "64x64 100% 3/4");
    let saved = s.app.saved();
    assert_eq!(saved["app"]["file"], other.as_str());
}

#[test]
fn other_apps_open_it_too() {
    let home = home();
    let apps = home.path().join("data/applications");
    fs::create_dir_all(&apps).unwrap();
    for (id, name, kinds) in [
        ("viewer", "Picture Viewer", "image/jpeg;image/png;"),
        ("paint", "Paint", "image/png;"),
    ] {
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={id} %F\nMimeType={kinds}\n"
        );
        fs::write(apps.join(format!("{id}.desktop")), entry).unwrap();
    }
    let mut s = open(home, &["2 lighthouse.jpg"]);
    let others = |s: &mut Stage| -> Vec<String> {
        s.app.right_click("viewer.picture");
        let menu = s.app.open_menu();
        let item = menu.iter().find(|item| item.id == "viewer.open-with");
        let item = item.unwrap().clone();
        s.app.press("Escape");
        assert_eq!(item.disabled, item.children.is_empty());
        item.children.into_iter().map(|app| app.text).collect()
    };
    assert_eq!(others(&mut s), [""; 0], "it doesn't offer itself");
    s.app.press("Right");
    s.app.wait();
    assert_eq!(others(&mut s), ["Paint"]);
}

#[test]
fn a_photo_is_as_sharp_as_the_window_is_large() {
    let home = home();
    // A little more than what is read at first, as a phone makes them. With every second pixel left out, it is only grey.
    let lines = RgbImage::from_fn(
        4032,
        3024,
        |x, _| Rgb([if x % 2 == 0 { 0 } else { 255 }; 3]),
    );
    lines.save(home.path().join("Pictures/phone.png")).unwrap();
    let mut s = open(home, &["phone.png"]);
    let spread = |s: &mut Stage| {
        s.app.pass(Duration::from_millis(200));
        s.app.wait();
        let picture = s.app.picture();
        let (row, middle) = (picture.height / 2 * picture.width, picture.width / 2);
        let part = (row + middle) as usize..(row + middle + 100) as usize;
        let light = picture.pixels[part].iter().map(|pixel| pixel[1]);
        light.clone().max().unwrap() - light.min().unwrap()
    };
    assert!(spread(&mut s) < 10);
    s.app.resize("viewer", 3840.0, 2160.0);
    assert!(spread(&mut s) > 60);
}

#[test]
fn the_file_goes_to_the_print_window_turned_as_it_shows() {
    use doma_printing::window::{Ask, Content};
    let home = home();
    let (heard, place) = (
        Arc::new(Mutex::new(Vec::<Ask>::new())),
        home.path().to_owned(),
    );
    let file = place.join("Pictures/2 lighthouse.jpg");
    let (asks, first) = (heard.clone(), file.display().to_string());
    let mut app = Harness::new(APP, move |mut start, cx| {
        let asks = asks.clone();
        let mut places = places(&place);
        places.print = Arc::new(move |ask| {
            asks.lock().unwrap().push(ask);
            Ok(())
        });
        start.args = vec![first.clone()];
        Viewer::with(places, start, cx)
    });
    app.wait();
    app.click("viewer.print");
    app.wait();
    app.click("viewer.turn-left");
    app.press("Ctrl+P");
    app.wait();
    app.right_click("viewer.picture");
    let menu = app.open_menu();
    assert!(
        menu.iter()
            .any(|item| item.id == "viewer.print" && !item.disabled)
    );
    let heard = heard.lock().unwrap();
    let what: Vec<&Content> = heard.iter().map(|ask| &ask.what).collect();
    assert_eq!(what, [&Content::file(&file, 0), &Content::file(&file, 3)]);
    assert_eq!(heard[0].title, "2 lighthouse.jpg");
}
