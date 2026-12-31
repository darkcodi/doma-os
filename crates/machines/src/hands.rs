//! For tests that sit in front of the computer: what is on the display, and a hand on the mouse and the keyboard. The machine
//! needs `seen.nix` as its package.
//!
//! ```text
//! shows("lock", id("lock.password").is("focused", true));
//! click("explorer", role("folder").name("Sample"));
//! shows("changes", id("changes.activate").is("disabled", false).patience(BUILD));
//! ```

use crate::boots::{PATIENCE, json, list, text};
use crate::machine::{Machine, quote};
use crate::picture::{Color, Picture};
use crate::run::{machine, wait_until};
use serde_json::{Map, Value, json as object};
use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// How long somebody would wait for anything on the display before they think that it is broken. This machine is slow.
pub const SOON: Duration = Duration::from_secs(60);

// --- Eyes

/// A control in a window, and how it has to be.
#[derive(Debug, Clone)]
pub struct Target {
    find: Map<String, Value>,
    until: Map<String, Value>,
    user: String,
    patience: Duration,
}

/// The control with this ID.
pub fn id(id: impl Into<String>) -> Target {
    Target::new("id", id.into())
}

pub fn role(role: &str) -> Target {
    Target::new("role", role.into())
}

/// The control with this name on it.
pub fn named(name: &str) -> Target {
    Target::new("name", name.into())
}

/// The window itself, also of a third-party app, which describes nothing.
pub fn whole_window() -> Target {
    Target {
        find: Map::new(),
        until: Map::new(),
        user: "amber".into(),
        patience: SOON,
    }
}

impl Target {
    fn new(key: &str, value: String) -> Target {
        let mut target = whole_window();
        target.find.insert(key.into(), value.into());
        target
    }

    /// Narrows it down: only the one with this name.
    pub fn name(mut self, name: &str) -> Target {
        self.find.insert("name".into(), name.into());
        self
    }

    /// What to wait for: `value`, `name`, `focused`, `checked`, `disabled` or `gone`.
    pub fn is(mut self, what: &str, value: impl Into<Value>) -> Target {
        self.until.insert(what.into(), value.into());
        self
    }

    /// On the desktop of somebody else than amber.
    pub fn user(mut self, user: &str) -> Target {
        self.user = user.into();
        self
    }

    /// How long to wait, instead of [`SOON`].
    pub fn patience(mut self, patience: Duration) -> Target {
        self.patience = patience;
        self
    }
}

/// Asks amber's desktop, as `doma screen` does. Returns the answer to this step.
pub fn screen(step: Value) -> Value {
    screen_of("amber", step, 2 * SOON)
}

pub fn screen_of(user: &str, step: Value, patience: Duration) -> Value {
    let request = quote(&object!({"version": 1, "id": 1, "steps": [step]}).to_string());
    let command = format!("echo {request} | runuser -u {user} -- ask-screen");
    let mut answer = json(&machine().succeed_within(command, patience));
    if answer["ok"] != true {
        machine().screenshot("99-what-was-wrong");
        let failure = &answer["failure"];
        panic!("{}\n{:.2000}", failure["message"], failure.to_string());
    }
    answer["results"][0].take()
}

/// Waits until this control is there and is as it should be. Returns it.
pub fn shows(window: &str, target: Target) -> Value {
    let mut find = target.find;
    find.insert("window".into(), window.into());
    let step = object!({
        "do": "wait",
        "target": find,
        "until": target.until,
        "timeout-ms": target.patience.as_millis() as u64,
    });
    screen_of(&target.user, step, target.patience + SOON)["node"].take()
}

pub fn windows() -> Vec<Value> {
    windows_of("amber")
}

pub fn windows_of(user: &str) -> Vec<Value> {
    list(&screen_of(user, object!({"do": "windows"}), 2 * SOON)["windows"])
}

/// Waits until there is a desktop that answers.
pub fn desktop_is_up(user: &str) {
    let request = r#"echo '{"version":1,"id":1,"steps":[]}'"#;
    machine().wait_until_succeeds_within(
        format!("{request} | runuser -u {user} -- ask-screen"),
        PATIENCE,
    );
}

pub fn wait_for_window(app: &str) -> Value {
    wait_for_window_of("amber", app)
}

pub fn wait_for_window_of(user: &str, app: &str) -> Value {
    let begin = Instant::now();
    loop {
        let all = windows_of(user);
        if let Some(found) = all
            .iter()
            .find(|window| window["app"] == app && window["visible"] == true)
        {
            return found.clone();
        }
        let there: Vec<&Value> = all.iter().map(|window| &window["app"]).collect();
        assert!(
            begin.elapsed() < SOON,
            "no window of {app} after {} seconds: {there:?}",
            SOON.as_secs()
        );
        sleep(Duration::from_millis(200));
    }
}

/// The middle of a control, on the display: once it isn't gray any more, nothing covers its window, and it has stopped
/// moving, as in a list that is still being searched.
pub fn place(window: &str, target: Target) -> (f64, f64) {
    let user = target.user.clone();
    let target = target.is("disabled", false);
    let number = |bounds: &Value, side: &str| bounds[side].as_f64().unwrap_or_default();
    let has_title = |found: &Value| number(&found["title-bar"], "width") > 0.0;
    let begin = Instant::now();
    let mut before = None;
    loop {
        let bounds = shows(window, target.clone())["bounds"].take();
        let mut shown = windows_of(&user);
        shown.retain(|found| found["visible"] == true);
        // Another window could be in the way, and get the click. Bars are always in front, and have no title.
        let active: Vec<&Value> = shown
            .iter()
            .filter(|found| found["active"] == true && has_title(found))
            .collect();
        let in_front =
            |found: &&Value| active.contains(found) || active.is_empty() || !has_title(found);
        let front = shown
            .iter()
            .filter(|found| found["app"] == window)
            .find(in_front);
        let now = front.map(|front| (bounds, front["bounds"].clone()));
        if let Some((control, window)) = &now
            && now == before
        {
            let middle = |side, length| {
                number(window, side) + number(control, side) + number(control, length) / 2.0
            };
            return (middle("x", "width"), middle("y", "height"));
        }
        before = now;
        let titles: Vec<&Value> = active.iter().map(|found| &found["title"]).collect();
        assert!(
            begin.elapsed() < SOON,
            "{window} doesn't come to the front, or never rests. {titles:?} is there."
        );
        sleep(Duration::from_millis(200));
    }
}

/// A picture of the display, taken by the machine and not by Doma. Checks that there is something on it.
pub fn photo(name: &str) {
    screen_settles();
    machine().screenshot(name);
    let picture = machine().pixels();
    let colors: BTreeSet<Color> = picture.pixels().step_by(97).collect();
    assert!(
        colors.len() > 8,
        "{name}: the display shows only {} colors",
        colors.len()
    );
}

/// Waits until nothing has moved for a moment.
pub fn screen_settles() {
    // The account of whoever sits here. Only when nobody has signed in is it the greeter's.
    let user = machine().succeed(
        "stat -c %U $(ls /run/user/1000/doma-seen.sock /run/user/*/doma-seen.sock 2> /dev/null | head -n 1)",
    );
    let step = object!({"do": "settle", "quiet-ms": 400, "timeout-ms": SOON.as_millis() as u64});
    screen_of(user.trim(), step, 2 * SOON);
}

// --- Hands

/// What virtio-gpu offers without being asked for anything else.
pub const DISPLAY: (f64, f64) = (1280.0, 800.0);

/// Moves the mouse to this place on the display.
pub fn point(at: (f64, f64)) {
    // The place on the whole display, from 0 to 32767.
    let axis = |name: &str, place: f64, side: f64| {
        let share = ((place + 0.5) / side * 32767.0).round() as i64;
        object!({"type": "abs", "data": {"axis": name, "value": share}})
    };
    machine().send_input(&[axis("x", at.0, DISPLAY.0), axis("y", at.1, DISPLAY.1)]);
}

/// Clicks where the mouse is, with `left` or `right`.
pub fn button(which: &str) {
    for down in [true, false] {
        machine().send_input(&[object!({"type": "btn", "data": {"button": which, "down": down}})]);
        // As long as a finger takes. libinput waits 25 ms before it believes that a button is up, because worn ones bounce. Whoever
        // moves on sooner than that has dragged something.
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Goes to a control with the mouse, and clicks.
pub fn click(window: &str, target: Target) {
    machine().log(&format!(
        "clicks {window} {}",
        Value::from(target.find.clone())
    ));
    point(place(window, target));
    button("left");
}

pub fn right_click(window: &str, target: Target) {
    machine().log(&format!(
        "clicks {window} {} with the right button",
        Value::from(target.find.clone())
    ));
    point(place(window, target));
    button("right");
}

/// Keys at the same time, by QEMU's names, such as `meta_l-q`.
pub fn press(keys: &str) {
    machine().send_key(keys);
}

/// Clicks an empty field and types into it, until all of the text is there. On a busy computer, letters take a moment, and a
/// click right after them would be faster than the last ones.
pub fn write_into(window: &str, field: Target, text: &str) {
    click(window, field.clone());
    machine().send_chars(text);
    shows(window, field.is("value", text));
}

/// Pulls with the left button from one place to another, in steps, as a hand does.
pub fn drag(from: (f64, f64), to: (f64, f64)) {
    machine().log(&format!("pulls from {from:?} to {to:?}"));
    let left = |down: bool| {
        machine().send_input(&[object!({"type": "btn", "data": {"button": "left", "down": down}})]);
    };
    point(from);
    left(true);
    for step in 1..=10 {
        let part = f64::from(step) / 10.0;
        point((
            from.0 + (to.0 - from.0) * part,
            from.1 + (to.1 - from.1) * part,
        ));
        sleep(Duration::from_millis(20));
    }
    left(false);
}

/// Has a window of one of these apps come to the front by its line in the taskbar, unless it is there.
pub fn bring(apps: &[&str]) {
    bring_window(&format!("{apps:?}"), |window| {
        apps.contains(&text(&window["app"]))
    });
}

/// The same for one window of several that an app has. `what` is how to call it if it doesn't come.
pub fn bring_window(what: &str, is_it: impl Fn(&Value) -> bool) {
    let window = windows().into_iter().find(&is_it);
    let window = window.unwrap_or_else(|| panic!("there is no window of {what}"));
    if window["active"] != true {
        click("taskbar", named(text(&window["title"])));
    }
    // A key that is faster than the taskbar would go to the window that was in front, and `Super+Q` close that one.
    wait_until(SOON, &format!("{what} doesn't come to the front"), || {
        windows()
            .iter()
            .any(|window| window["active"] == true && is_it(window))
    });
}

/// Closes a window of an app with the keyboard, once it is in front. `target` is anything in it.
pub fn close(window: &str, target: Target) {
    place(window, target);
    press("meta_l-q");
    wait_until(SOON, &format!("{window} is still open"), || {
        windows().iter().all(|found| found["app"] != window)
    });
}

// --- Signing in

/// Waits until somebody can type a password.
pub fn greeter() {
    machine().wait_for_file("/run/doma-greeter/ready", PATIENCE);
    desktop_is_up("greeter");
    shows(
        "greeter",
        id("greeter.password").is("focused", true).user("greeter"),
    );
}

pub fn sign_in() {
    sign_in_with("amber");
}

pub fn sign_in_with(password: &str) {
    greeter();
    machine().send_chars(format!("{password}\n"));
    desktop_is_up("amber");
    wait_for_window("taskbar");
}

// --- Signing in at a terminal, on a computer with `console.nix`

/// Waits for a question at the terminal, and answers it.
pub fn answer(question: &str, answer: &str) {
    machine().wait_until_tty_matches(1, question);
    machine().send_chars(format!("{answer}\n"));
}

pub fn sign_in_at_the_terminal(password: &str) {
    answer("login:", "amber");
    answer("Password:", password);
    machine().wait_until_succeeds_within("systemctl is-active user@1000.service", SOON);
    // The shell has its prompt. What somebody types before that can get lost.
    machine().wait_until_tty_matches(1, "amber@|bash-");
}

// --- Before the desktop: the dialog for the passphrase of the disk. It is in the middle, and as large as that of the greeter

const WIDTH: usize = 404;
pub const HEIGHT: usize = 279;

/// A part of the dialog, which is `dialog` pixels high. `None` if the machine is off.
pub fn try_part(
    machine: &Machine,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    dialog: usize,
) -> Option<Picture> {
    let picture = machine.try_pixels()?;
    // Before the system has a display of its own, there is a smaller one.
    let left = (picture.width + 1).checked_sub(WIDTH)? / 2 + x;
    let top = (picture.height + 1).checked_sub(dialog)? / 2 + y;
    Some(picture.part(left, top, width, height))
}

pub fn part(x: usize, y: usize, width: usize, height: usize) -> Picture {
    try_part(&machine(), x, y, width, height, HEIGHT)
        .unwrap_or_else(|| panic!("the machine shows no dialog"))
}

/// How bright the sky in the banner of the dialog is, from 0 to 255.
pub fn light() -> f64 {
    try_light(HEIGHT).unwrap_or_else(|| panic!("the machine shows no dialog"))
}

/// The same for a dialog that is `dialog` pixels high, on a machine that may be off.
pub fn try_light(dialog: usize) -> Option<f64> {
    let sky = try_part(&machine(), 220, 30, 100, 30, dialog)?.bytes;
    Some(sky.iter().map(|byte| f64::from(*byte)).sum::<f64>() / sky.len() as f64)
}

/// Waits until the disk can be opened: it is night above the empty field. The words are too small for a program that reads
/// pictures, and the console would ask for the passphrase, too.
pub fn asked_for_passphrase() {
    wait_until(PATIENCE, "nobody asks for the passphrase", || {
        let light = light();
        light > 0.0
            && light < 60.0
            && part(110, 168, 260, 13)
                .bytes
                .iter()
                .all(|byte| *byte == 0xff)
    });
}

/// Types the passphrase once [`asked_for_passphrase`] is over. On a busy computer, a letter typed in the first moment of the
/// dialog can get lost, so others go first, until one is there. They are erased again.
pub fn open_the_disk(passphrase: &str) {
    let field = || part(101, 168, 270, 13);
    let empty = field();
    for (key, is_done) in [("x", false), ("backspace", true)] {
        wait_until(PATIENCE, "the dialog hears no key", || {
            press(key);
            sleep(Duration::from_millis(200));
            (field() == empty) == is_done
        });
    }
    machine().send_chars(format!("{passphrase}\n"));
}

/// The apps of these windows.
pub fn apps(windows: &[Value]) -> Vec<String> {
    windows
        .iter()
        .map(|window| text(&window["app"]).to_owned())
        .collect()
}
