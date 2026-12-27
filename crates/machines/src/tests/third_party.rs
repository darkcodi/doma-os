//! Acceptance test 4 in docs/TESTING.md and "Third-party apps" in docs/ARCHITECTURE.md, on a real display with real programs:
//! Firefox takes text and a file from Doma's dialog and saves one with it, somebody answers a notification, and an older app
//! runs through X11. Then an app for calls sees one window of another app until the owner stops it, until the screen locks,
//! and until that window closes.
//!
//! The page has no script, so Firefox shows only what a page can do by itself. The notification comes from `notify-send`, with
//! the library that Firefox uses for its own. The app for calls is `services/portal/examples/call.rs`.

use doma_machines::*;
use std::thread::sleep;

/// What the page heard from Firefox, and what the app for calls sees, one line of JSON each.
const PAGE: &str = "/run/said";
const CALL: &str = "/home/amber/call";

/// The background of each control on the page.
const TEXT: [u8; 3] = [0xf1, 0xd3, 0xa1];
const FILE: [u8; 3] = [0xa1, 0xf1, 0xd3];
const SEND: [u8; 3] = [0xd3, 0xa1, 0xf1];
const DOWNLOAD: [u8; 3] = [0xa1, 0xd3, 0xf1];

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

/// Comes to the front by its line in the taskbar, unless it is there.
fn bring(apps: &[&str]) {
    let of_app = |window: &Value| apps.contains(&text(&window["app"]));
    let window = windows().into_iter().find(of_app);
    let window = window.unwrap_or_else(|| panic!("there is no window of {apps:?}"));
    if window["active"] != true {
        click("taskbar", named(text(&window["title"])));
    }
    // A key that is faster than the taskbar would go to the window that was in front, and `Super+Q` close that one.
    wait_until(SOON, &format!("{apps:?} doesn't come to the front"), || {
        windows()
            .iter()
            .any(|window| window["active"] == true && of_app(window))
    });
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

fn share(title: &str) {
    open_app("call");
    click("portal", role("list-item").name(title));
    click("portal", id("share-screen.share"));
    said(CALL, &["sees"]);
    shows(
        "taskbar",
        id("tray.sharing").is("value", format!("Call sees {title}")),
    );
    machine().succeed(STREAM);
}

fn nobody_sees_anything() {
    said(CALL, &["ended"]);
    shows("taskbar", id("tray.sharing").is("gone", true));
    machine().fail(STREAM);
}

pub fn test() {
    machine().start();
    started();

    subtest("Firefox starts, knows that the desktop is light, and takes text");
    start_fresh();
    machine()
        .succeed("echo 'Dear Ben' > /home/amber/letter.txt && chown amber: /home/amber/letter.txt");
    open_app("firefox");
    assert_eq!(said(PAGE, &["open"])[1], "light");
    press_on_page(TEXT);
    machine().send_chars("Hello from Doma\n");
    said(PAGE, &["typed", "Hello from Doma"]);
    photo("01-firefox");

    subtest("It gets a file through Doma's dialog, which stays in front of it");
    press_on_page(FILE);
    click("portal", id("chooser.place.Home"));
    click("portal", named("letter.txt"));
    let all = windows();
    let dialog = all.iter().find(|window| window["app"] == "portal");
    let parent = dialog.and_then(|dialog| dialog["parent"].as_u64());
    assert!(parent.is_some(), "the dialog belongs to no window: {all:?}");
    photo("02-file");
    click("portal", id("chooser.accept"));
    shows("portal", id("chooser.accept").is("gone", true));
    press_on_page(SEND);
    assert_eq!(
        said(PAGE, &["chosen"]),
        ["chosen", "letter.txt", "Dear Ben\n"]
    );

    subtest("It saves a file with the same dialog");
    press_on_page(DOWNLOAD);
    click("portal", id("chooser.place.Home"));
    click("portal", id("chooser.accept"));
    machine().wait_until_succeeds_within("grep -Fx 'Dear Amber' /home/amber/answer.txt", PATIENCE);

    subtest("Somebody answers a notification");
    in_session(
        "sh -c 'notify-send --app-name=Call --action=yes=\"Of course\" \"Somebody asks\" \"Is this fine?\" \
         > answered 2>&1 &'",
    );
    let notification = || {
        let mut all = apps(&windows()).into_iter();
        all.find(|app| app.starts_with("notifications"))
    };
    wait_until(SOON, "there is no notification", || {
        notification().is_some()
    });
    let shown = notification().expect("it was there");
    click(&shown, role("button").name("Of course"));
    machine().wait_until_succeeds_within("grep -Fx yes /home/amber/answered", PATIENCE);

    subtest("An older app runs through X11");
    in_session(
        "sh -c 'busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass xterm 0 \"\"'",
    );
    wait_for_window("XTerm");
    machine().succeed("pgrep -x Xwayland");
    machine().send_chars("echo $DISPLAY > older\n");
    machine().wait_until_succeeds_within("grep : /home/amber/older", PATIENCE);
    close("XTerm", whole_window());

    subtest("An app sees one window, and the owner stops it");
    open_app("foot");
    wait_for_window("foot");
    machine().send_chars("PS1='$ '; printf '\\033]2;Notes\\007'; clear\n");
    // Otherwise the last letters would go to the menu that opens next.
    wait_until(SOON, "the terminal isn't called Notes", || {
        windows().iter().any(|window| window["title"] == "Notes")
    });
    share("Notes");
    photo("03-shared");
    // What happens in another window is none of its business, and what happens in this one shows.
    press_on_page(TEXT);
    screen_settles();
    forget(CALL);
    machine().send_chars("x\n");
    said(PAGE, &["typed"]);
    // A new picture would be there within a tenth of this.
    sleep(Duration::from_secs(2));
    machine().fail(format!("grep sees {CALL}"));
    bring(&["foot"]);
    screen_settles();
    forget(CALL);
    machine().send_chars("echo shown\n");
    said(CALL, &["sees"]);
    click("taskbar", id("tray.sharing"));
    click("taskbar", id("tray.sharing.stop.1"));
    nobody_sees_anything();

    subtest("Locking the screen ends it, and unlocking doesn't bring it back");
    share("Notes");
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.lock"));
    shows("lock", id("lock.password").is("focused", true));
    machine().send_chars("amber\n");
    shows("lock", id("lock.password").is("gone", true));
    nobody_sees_anything();

    subtest("Closing the window ends it");
    share("Notes");
    bring(&["foot"]);
    press("meta_l-q");
    nobody_sees_anything();
    photo("04-over");
}
