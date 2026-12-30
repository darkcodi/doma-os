//! The marks of tabs with root and of those on another computer, with real shells and without a display.

use std::{
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use doma_terminal::{APP, Ask, Facts, Order, Terminal, Wish};
use doma_toolkit::{Harness, Look, Paint, Picture};
use serde_json::json;
use tempfile::TempDir;

const SCREEN: &str = "terminal.screen";
const WHO: &str = "terminal.who";
/// One that is the same on every computer.
const SHELL: &str = "PS1='$ ' exec sh -i";

struct Desk {
    app: Harness<Terminal>,
    folder: TempDir,
    /// The shells of all tabs.
    shells: Arc<Mutex<Vec<u32>>>,
}

/// Runs a script in a folder where `ssh` and `sudo` are shells. They run the file with the name that comes next.
fn with(files: &[(&str, &str)], script: &str) -> Desk {
    let folder = tempfile::tempdir().unwrap();
    let shell = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|folder| folder.join("sh"))
        .find(|shell| shell.exists())
        .expect("a shell");
    for name in ["ssh", "sudo"] {
        symlink(&shell, folder.path().join(name)).unwrap();
    }
    for (name, text) in files {
        fs::write(folder.path().join(name), text).unwrap();
    }
    let shells = Arc::<Mutex<Vec<u32>>>::default();
    let heard = shells.clone();
    let ask: Ask = Arc::new(move |wish| {
        if let Wish::Group(pid) = wish {
            heard.lock().unwrap().push(pid);
        }
        Box::pin(async { Ok(()) })
    });
    let command = ["env", "ENV=", "HISTFILE=", "sh", "-c", script];
    let command = command.map(String::from).to_vec();
    let (own, made_up) = (folder.path().to_path_buf(), folder.path().join("proc"));
    let app = Harness::new(APP, move |_, cx| {
        let order = Order {
            command: command.clone(),
            folder: Some(own.clone()),
        };
        Terminal::knowing(Facts::with(made_up.clone()), order, ask.clone(), cx)
    });
    let mut desk = Desk {
        app,
        folder,
        shells,
    };
    desk.app.wait_until("a shell", |app| {
        !app.node(SCREEN).value.unwrap_or_default().is_empty()
    });
    desk
}

impl Desk {
    fn text(&self) -> String {
        self.app.node(SCREEN).value.unwrap_or_default()
    }

    /// Runs this in the front tab, and waits until something is on the screen.
    fn run(&mut self, line: &str, end: &str) {
        self.app.type_text(line);
        self.app.press("Return");
        self.app.wait_until(end, |app| {
            let text = app.node(SCREEN).value.unwrap_or_default();
            text.trim_end().ends_with(end)
        });
    }

    /// The kernel says from now on that root runs the first shell, or that nobody special does.
    fn is_root(&mut self, is_root: bool) {
        let shell = self.shells.lock().unwrap()[0];
        let own = self.folder.path().join(format!("proc/{shell}"));
        let map = self.folder.path().join("proc/self");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&map).unwrap();
        fs::write(map.join("uid_map"), "0 0 4294967295\n").unwrap();
        let user = if is_root { 0 } else { 1000 };
        fs::write(own.join("status"), format!("Uid:\t{user}\t0\t0\t0\n")).unwrap();
    }

    fn go(&self, pipe: &str) {
        fs::write(self.folder.path().join(pipe), "\n").unwrap();
    }

    fn title(&self) -> String {
        self.app.windows()[0].title.clone()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
}

/// Waits for a mark in a window with one tab, or that there is none.
fn until(app: &mut Harness<Terminal>, name: Option<&str>) {
    app.wait_until(&format!("the mark {name:?}"), |app| {
        app.pass(Duration::from_secs(1));
        let own = app.has(WHO).then(|| app.node(WHO).name);
        own.as_deref() == name
    });
}

/// How many pixels have exactly this color, and in how many rows.
fn count(picture: &Picture, paint: Paint) -> (usize, usize) {
    let color = Look::built_in().color(paint).to_array();
    let rows = picture.pixels.chunks(picture.width as usize);
    let rows = rows.map(|row| row.iter().filter(|pixel| **pixel == color).count());
    let rows: Vec<usize> = rows.filter(|count| *count > 0).collect();
    (rows.iter().sum(), rows.len())
}

#[test]
fn root_has_a_mark_and_a_red_line_at_every_scale() {
    let mut desk = with(&[], SHELL);
    assert!(!desk.app.has(WHO));
    let before = desk.app.node(SCREEN).bounds;
    desk.is_root(true);
    desk.run("echo hello", "hello\n$");
    until(&mut desk.app, Some("root"));
    assert_eq!(desk.title(), "root - Terminal");
    // Nothing moves, so no program in there hears of another size.
    let now = desk.app.node(SCREEN).bounds;
    assert_eq!((before.y, before.height), (now.y, now.height));

    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        desk.app.set_scale(scale);
        let alone = desk.app.picture_of("main");
        let high = (3.0 * scale).round() as usize;
        let (pixels, _) = count(&alone, Paint::Root);
        assert!(pixels >= alone.width as usize * high, "{pixels} at {scale}");
    }
    desk.app.set_scale(1.0);

    // With a second tab, the tab has the mark, and the line belongs to the one in front.
    desk.app.press("Ctrl+Shift+T");
    assert!(!desk.app.has(WHO));
    assert_eq!(desk.app.node("terminal.tab.1").name, "root");
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        desk.app.set_scale(scale);
        let behind = desk.app.picture_of("main");
        let (pixels, rows) = count(&behind, Paint::Root);
        assert!(
            pixels > 20 && rows as f32 <= (9.0 * scale).ceil(),
            "{pixels} in {rows} at {scale}"
        );
        desk.app.click("terminal.tab.1");
        let front = desk.app.picture_of("main");
        assert!(count(&front, Paint::Root).0 > front.width as usize * 3);
        desk.app.press("Ctrl+Tab");
    }
    desk.app.set_scale(1.0);
    desk.app.press("Ctrl+Tab");

    // It goes with `exit`, or whatever else ends it.
    desk.is_root(false);
    desk.run("echo back", "back\n$");
    desk.app.wait_until("no mark", |app| {
        app.pass(Duration::from_secs(1));
        app.node("terminal.tab.1").name != "root"
    });
    assert_eq!(count(&desk.app.picture_of("main"), Paint::Root).0, 0);
}

#[test]
fn another_computer_has_its_name_and_a_mark_of_another_shape() {
    let server = "printf '\\033]0;root@server: /etc\\007'; echo welcome; while read x; do $x; done";
    let mut desk = with(&[("server", server)], SHELL);
    desk.run("./ssh server", "welcome");
    until(&mut desk.app, Some("server"));
    // What the other computer writes is no name for it, and nobody here knows who somebody is there.
    assert_eq!(desk.title(), "server - Terminal");
    let picture = desk.app.picture_of("main");
    assert_eq!(count(&picture, Paint::Root).0, 0);
    let (pixels, rows) = count(&picture, Paint::Away);
    assert!(
        (20..81).contains(&pixels) && rows == 9,
        "{pixels} in {rows}"
    );
    desk.app.press("Ctrl+Shift+T");
    assert_eq!(desk.app.node("terminal.tab.1").name, "server");
    desk.app.press("Ctrl+Tab");
    desk.run("exit", "$");
    desk.app.wait_until("the name of the folder", |app| {
        app.pass(Duration::from_secs(1));
        app.node("terminal.tab.1").name != "server"
    });
}

#[test]
fn a_mark_goes_also_if_nobody_says_a_word() {
    let mut desk = with(
        &[("server", "read x < end")],
        "mkfifo end later; echo ready; ./ssh server; read x < later",
    );
    until(&mut desk.app, Some("server"));
    let before = desk.text();
    desk.go("end");
    until(&mut desk.app, None);
    assert_eq!(desk.text(), before);
    // Whoever goes on, waits for a pipe.
    assert!(desk.file("later").exists());
}

#[test]
fn a_mark_comes_also_if_sudo_starts_something_without_a_word() {
    let mut desk = with(
        &[
            (
                "run",
                "echo password; read x < yes; ./ssh server; read x < end",
            ),
            ("server", "echo yes > there; read x < end"),
        ],
        "mkfifo yes there end; ./sudo run",
    );
    desk.app.pass(Duration::from_secs(2));
    assert!(!desk.app.has(WHO));
    desk.go("yes");
    // Ends as soon as it runs.
    fs::read(desk.file("there")).unwrap();
    desk.app.pass(Duration::from_secs(60));
    assert_eq!(desk.app.node(WHO).name, "server");
    // And whoever forgets the password for an hour finds a computer that sleeps.
    let mut desk = with(
        &[("run", "echo password; read x < yes")],
        "mkfifo yes; ./sudo run",
    );
    desk.app.pass(Duration::from_secs(120));
    let before = desk.app.counts().views;
    desk.app.pass(Duration::from_secs(3600));
    assert_eq!(desk.app.counts().views, before, "at rest, nothing wakes up");
}

#[test]
fn at_rest_a_tab_with_root_wakes_nobody() {
    let mut desk = with(&[], SHELL);
    desk.is_root(true);
    desk.run("echo hello", "hello\n$");
    until(&mut desk.app, Some("root"));
    desk.app.pass(Duration::from_secs(10));
    let before = desk.app.counts().views;
    desk.app.pass(Duration::from_secs(3600));
    assert_eq!(desk.app.counts().views, before);
}

#[test]
fn whoever_does_not_want_the_marks_has_none() {
    let mut desk = with(&[], SHELL);
    desk.is_root(true);
    desk.run("echo hello", "hello\n$");
    until(&mut desk.app, Some("root"));
    desk.app.set_preferences(json!({"marks": false}));
    assert!(!desk.app.has(WHO));
    assert_ne!(desk.title(), "root - Terminal");
    // And back in the settings of Terminal.
    desk.app.tap_alt();
    for keys in ["Right", "Right", "Up", "Return"] {
        desk.app.press(keys);
    }
    desk.app.click("terminal.settings.marks");
    desk.app.click("terminal.settings.close");
    assert_eq!(desk.app.preferences()["marks"], true);
    assert_eq!(desk.app.node(WHO).name, "root");
}
