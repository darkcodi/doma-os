//! Acceptance test 4 in docs/TESTING.md, on a real display with real programs: Firefox has Doma's look and takes a file from
//! Doma's dialog. Then an app for calls sees one window of another app, and nothing else, until the owner stops it.
//!
//! The page has no script, so Firefox shows only what a page can do by itself. The app for calls is
//! `services/portal/examples/call.rs`.

use doma_machines::*;
use std::thread::sleep;

/// What the page heard from Firefox, and what the app for calls sees, one line of JSON each.
const PAGE: &str = "/run/said";
const CALL: &str = "/home/amber/call";

/// The background of each control on the page.
const TEXT: [u8; 3] = [0xf1, 0xd3, 0xa1];
const FILE: [u8; 3] = [0xa1, 0xf1, 0xd3];
const SEND: [u8; 3] = [0xd3, 0xa1, 0xf1];

/// The edge of a field in Doma, from the outside: `shadow`, `dark` and `doc` in look.toml.
const EDGE: [[u8; 3]; 3] = [[0x80; 3], [0x40; 3], [0xff; 3]];

/// Opens an app as the Start menu does.
fn open(app: &str) {
    in_session(format!(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass {app} 0 \"\""
    ));
}

/// Finds what Doma sends while somebody sees a window.
const STREAM: &str =
    "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 pw-dump | grep -F doma-screen";

const FIREFOX: &[&str] = &["org.mozilla.firefox", "firefox"];

/// Waits until this is said. Returns the whole line, and forgets everything.
fn said(file: &str, what: &[&str]) -> Vec<Value> {
    let begin = Instant::now();
    loop {
        let all = machine().succeed(format!("cat {file}"));
        let lines: Vec<Vec<Value>> = all.lines().map(|line| list(&json(line))).collect();
        if let Some(line) = lines.iter().find(|line| line.starts_with(&words(what))) {
            forget(file);
            return line.clone();
        }
        assert!(
            begin.elapsed() < SOON,
            "nobody said {what:?} in {file}, but {lines:?}"
        );
        sleep(Duration::from_millis(200));
    }
}

fn words(what: &[&str]) -> Vec<Value> {
    what.iter().map(|word| Value::from(*word)).collect()
}

fn forget(file: &str) {
    machine().succeed(format!("truncate -s 0 {file}"));
}

/// Clicks the control with this background, with Firefox in front.
fn press_on_page(color: [u8; 3]) {
    bring(FIREFOX);
    let mut place = None;
    wait_until(SOON, &format!("nothing on the page is {color:?}"), || {
        place = middle_of(color);
        place.is_some()
    });
    point(place.expect("it was there"));
    button("left");
}

fn middle_of(color: [u8; 3]) -> Option<(f64, f64)> {
    let picture = machine().pixels();
    let colored = picture
        .pixels()
        .enumerate()
        .filter(|(_, one)| *one == color);
    let (columns, rows): (Vec<usize>, Vec<usize>) = colored
        .map(|(at, _)| (at % picture.width, at / picture.width))
        .unzip();
    let middle =
        |places: &[usize]| Some((places.iter().min()? + places.iter().max()?) as f64 / 2.0);
    Some((middle(&columns)?, middle(&rows)?))
}

/// Whether the address field of Firefox has the edge of a field in Doma, over a third of the window.
fn has_the_look_of_doma() -> bool {
    let all = windows();
    let window = all
        .iter()
        .find(|window| FIREFOX.contains(&text(&window["app"])));
    let bounds = &window.expect("Firefox has no window")["bounds"];
    let [x, y, width, height] = ["x", "y", "width", "height"]
        .map(|side| bounds[side].as_f64().unwrap_or_default() as usize);
    let display = machine().pixels();
    let (width, height) = (width.min(display.width - x), height.min(display.height - y));
    let picture = display.part(x, y, width, height);
    (2..picture.height / 3).any(|y| {
        let is_edge = |x: &usize| [y - 2, y - 1, y].map(|y| picture.at(*x, y)) == EDGE;
        (0..picture.width).filter(is_edge).count() > picture.width / 3
    })
}

fn share(title: &str) {
    open("call");
    click("portal", role("list-item").name(title));
    click("portal", id("share-screen.share"));
    said(CALL, &["sees"]);
    shows(
        "taskbar",
        id("tray.sharing").is("value", format!("Call sees {title}")),
    );
    machine().succeed(STREAM);
}

pub fn test() {
    machine().start();

    subtest("Firefox starts with Doma's look, knows that the desktop is light, and takes text");
    start_fresh();
    amber("echo 'Dear Ben' > letter.txt");
    open("firefox");
    assert_eq!(said(PAGE, &["open"])[1], "light");
    press_on_page(TEXT);
    machine().send_chars("Hello from Doma\n");
    said(PAGE, &["typed", "Hello from Doma"]);
    wait_until(SOON, "it looks like Mozilla's", has_the_look_of_doma);
    // It also finds the messenger of Doma Keys, which its add-on may start.
    let link = amber("readlink ~/.mozilla/native-messaging-hosts/os.doma.keys.json");
    assert_eq!(link, "/etc/firefox/doma/keys.json\n");
    let messenger = json(&machine().succeed("cat /etc/firefox/doma/keys.json"));
    machine().succeed(format!("test -x {}", text(&messenger["path"])));
    machine().screenshot("01-firefox");

    subtest("It gets a file through Doma's dialog, which stays in front of it");
    press_on_page(FILE);
    click("portal", id("chooser.place.Home"));
    click("portal", named("letter.txt"));
    let all = windows();
    let dialog = all.iter().find(|window| window["app"] == "portal");
    let parent = dialog.and_then(|dialog| dialog["parent"].as_u64());
    assert!(parent.is_some(), "the dialog belongs to no window: {all:?}");
    click("portal", id("chooser.accept"));
    shows("portal", id("chooser.accept").is("gone", true));
    press_on_page(SEND);
    assert_eq!(
        said(PAGE, &["chosen"]),
        ["chosen", "letter.txt", "Dear Ben\n"]
    );

    subtest("An app sees one window, and nothing of the others");
    open("foot");
    wait_for_window("foot");
    machine().send_chars("PS1='$ '; printf '\\033]2;Notes\\007'; clear\n");
    wait_until(SOON, "the terminal isn't called Notes", || {
        windows().iter().any(|window| window["title"] == "Notes")
    });
    share("Notes");
    machine().screenshot("02-shared");
    press_on_page(TEXT);
    screen_settles();
    forget(CALL);
    machine().send_chars("x\n");
    said(PAGE, &["typed"]);
    // A new picture would be there within a fifth of this.
    sleep(Duration::from_secs(1));
    machine().fail(format!("grep sees {CALL}"));
    bring(&["foot"]);
    screen_settles();
    forget(CALL);
    machine().send_chars("echo shown\n");
    said(CALL, &["sees"]);

    subtest("The owner stops it");
    click("taskbar", id("tray.sharing"));
    click("taskbar", id("tray.sharing.stop.1"));
    said(CALL, &["ended"]);
    shows("taskbar", id("tray.sharing").is("gone", true));
    machine().fail(STREAM);
}
