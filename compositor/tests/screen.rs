//! `doma screen` against the real program: started the way the session manager starts it, used over its sockets, with apps that
//! are programs of their own.

mod common;

use std::{
    collections::VecDeque,
    fs::File,
    io::{BufRead, BufReader, Read},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::{
            fs::FileExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use common::{
    app::{App, Place, Seen},
    part::{Part, Spot},
    *,
};
use doma_compositor::seat::LEFT;
use doma_desktop::{Client as Desktop, ClientEvent, Refusal, ToCompositor, ToProgram, Topic, code};
use doma_screens::{
    Client,
    protocol::{Action, Failure, Node, Outcome, Rect, Reply, Window},
};
use rustix::io::{FdFlags, fcntl_setfd};
use serde_json::{Value, json};
use smithay::input::keyboard::xkb;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::{
    self, XdgToplevelTagManagerV1,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

// The screen.

/// Set for the compositor and everything it starts. Without it, the apps below aren't meant.
const ON_A_SCREEN: &str = "DOMA_TEST_SCREEN";

/// The look that comes with Doma.
const LOOK: &str = include_str!("../../crates/look/assets/look.toml");

/// A virtual screen, as an agent and its owner have it.
struct Screen {
    child: Child,
    folder: tempfile::TempDir,
}

/// Descriptors are inherited by every program that starts while they may be. So only one test at a time starts one.
static STARTING: Mutex<()> = Mutex::new(());

impl Screen {
    fn start(display: &str) -> Screen {
        let folder = tempfile::tempdir().unwrap();
        for name in ["run/doma", "pictures", "logs", "look"] {
            std::fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        // A look of its own, so that a test can change it. What isn't in the folder is compiled in.
        std::fs::write(folder.path().join("look/look.toml"), LOOK).unwrap();
        let _alone = STARTING.lock().unwrap_or_else(|error| error.into_inner());
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-compositor"));
        command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DOMA_FOREIGN")
            .env("XDG_RUNTIME_DIR", folder.path().join("run"))
            .env("DOMA_PICTURES", folder.path().join("pictures"))
            .env("DOMA_LOGS", folder.path().join("logs"))
            .env("DOMA_LOOK", folder.path().join("look"))
            .env("DOMA_LOG", "warn")
            .env("DOMA_SCREEN", "test")
            .env(ON_A_SCREEN, "1")
            .args(["--backend", "headless", "--display", display])
            .stdin(Stdio::null());
        let mut open: Vec<OwnedFd> = Vec::new();
        for (option, name) in [
            ("--wayland-fd", "wayland-doma-0"),
            ("--shell-fd", "doma/wayland-shell"),
            ("--desktop-fd", "doma/desktop.sock"),
            ("--screen-fd", "doma/screen.sock"),
            ("--screen-owner-fd", "doma/owner.sock"),
        ] {
            let listener = UnixListener::bind(folder.path().join("run").join(name)).unwrap();
            listener.set_nonblocking(true).unwrap();
            command.args([option, &listener.as_raw_fd().to_string()]);
            open.push(listener.into());
        }
        let (ready, writer) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).unwrap();
        command.args(["--ready-fd", &writer.as_raw_fd().to_string()]);
        open.push(writer);
        for descriptor in &open {
            fcntl_setfd(descriptor, FdFlags::empty()).unwrap();
        }
        let child = command.spawn().expect("the compositor");
        // Nobody else gets them, and the sockets end with the compositor.
        drop(open);
        let mut line = String::new();
        assert!(
            readable(&ready, Instant::now() + PATIENCE),
            "it isn't ready"
        );
        BufReader::new(File::from(ready))
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains("pid"), "{line}");
        Screen { child, folder }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("run").join(name)
    }

    fn agent(&self) -> Client {
        Client::connect(&self.path("doma/screen.sock")).expect("the screen")
    }

    fn owner(&self) -> Client {
        Client::connect(&self.path("doma/owner.sock")).expect("the screen")
    }

    /// Starts one of the apps below and waits for its window.
    fn run(&self, app: &str) -> Outcome {
        self.agent().ok(json!({
            "do": "run",
            "command": [std::env::current_exe().unwrap(), "--exact", app, "--nocapture"],
            "wait-ready": true,
        }))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        use rustix::process::{Pid, PidfdFlags, Signal, kill_process, pidfd_open};
        // Politely, because it then ends the programs it has started, also one that hangs.
        if let Some(pid) = Pid::from_raw(self.child.id().cast_signed())
            && let Ok(None) = self.child.try_wait()
            && let Ok(end) = pidfd_open(pid, PidfdFlags::empty())
            && kill_process(pid, Signal::TERM).is_ok()
        {
            readable(&end, Instant::now() + PATIENCE);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Steps as they are sent.
trait Steps {
    fn steps(&mut self, steps: Value) -> Reply;

    fn ok(&mut self, step: Value) -> Outcome {
        let mut reply = self.steps(json!([step]));
        assert!(reply.ok, "{step}: {:#?}", reply.failure);
        reply.results.remove(0)
    }

    fn fails(&mut self, step: Value) -> Failure {
        let reply = self.steps(json!([step]));
        assert!(!reply.ok, "{step} worked: {:#?}", reply.results);
        reply.failure.expect("why it failed")
    }

    fn click(&mut self, target: Value) -> Outcome {
        self.ok(json!({"do": "click", "target": target}))
    }

    /// The value of a control right now.
    fn value(&mut self, id: &str) -> String {
        let outcome = self.ok(json!({"do": "check", "target": {"id": id}, "until": {}}));
        outcome.node.and_then(|node| node.value).unwrap_or_default()
    }
}

impl Steps for Client {
    fn steps(&mut self, steps: Value) -> Reply {
        let steps: Vec<Action> = serde_json::from_value(steps).expect("steps");
        Client::run(self, steps).expect("an answer")
    }
}

fn windows(client: &mut Client) -> Vec<Window> {
    client
        .ok(json!({"do": "windows"}))
        .windows
        .expect("windows")
}

fn picture(outcome: &Outcome) -> doma_screens::Picture {
    let path = outcome.picture.as_ref().expect("a picture");
    doma_screens::Picture::load(Path::new(path)).expect("a PNG")
}

// The apps. Each one is a test that does nothing unless a screen has started it.

fn is_on_a_screen() -> bool {
    std::env::var_os(ON_A_SCREEN).is_some()
}

fn runtime_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("a runtime folder"))
}

impl Dispatch<XdgToplevelTagManagerV1, ()> for common::app::Notes {
    fn event(
        _: &mut Self,
        _: &XdgToplevelTagManagerV1,
        _: xdg_toplevel_tag_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// A small copy of Explorer that talks to the desktop the way Doma's toolkit does.
struct Explorer {
    app: App,
    desktop: Desktop,
    describing: bool,
    /// Trees as they were sent last.
    sent: Vec<(String, Node)>,
    /// The surface under the pointer, and where on it.
    pointer: Option<(String, (f64, f64))>,
    pressed: Option<String>,
    last_click: Option<(String, u32)>,
    keyboard: xkb::State,
    menu: Option<(f64, f64)>,
    later: VecDeque<(Instant, Later)>,
    folder_open: bool,
    count: u32,
    kept: bool,
    typing: bool,
    name: String,
    scrolled: f64,
    heard: Vec<String>,
    dirty: bool,
}

enum Later {
    Keep,
}

const KEPT: [u8; 4] = [30, 160, 60, 255];
const TEMPORARY: [u8; 4] = [200, 160, 30, 255];

fn control(id: &str, role: &str, name: &str, at: (i32, i32, i32, i32), actions: &[&str]) -> Node {
    Node {
        id: id.into(),
        role: role.into(),
        name: name.into(),
        bounds: Rect {
            x: at.0.into(),
            y: at.1.into(),
            width: at.2.into(),
            height: at.3.into(),
        },
        actions: actions.iter().map(|action| (*action).into()).collect(),
        ..Node::default()
    }
}

impl Explorer {
    fn open() -> Explorer {
        let mut app = App::connect(&runtime_folder().join("wayland-doma-0"));
        let mut desktop = Desktop::connect("explorer", "test").unwrap().unwrap();
        let what = vec![Topic::Super];
        desktop.send(&ToCompositor::Watch { what });
        open_window(&mut app, "explorer", "Home", "~", (400, 300), TEMPORARY);
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let us = xkb::Keymap::new_from_names(&context, "", "", "us", "", None, 0).unwrap();
        Explorer {
            app,
            desktop,
            describing: false,
            sent: Vec::new(),
            pointer: None,
            pressed: None,
            last_click: None,
            keyboard: xkb::State::new(&us),
            menu: None,
            later: VecDeque::new(),
            folder_open: false,
            count: 0,
            kept: false,
            typing: false,
            name: String::new(),
            scrolled: 0.0,
            heard: Vec::new(),
            dirty: false,
        }
    }

    fn home(&self) -> Node {
        let mut root = control("window.explorer", "window", "Home", (0, 0, 400, 300), &[]);
        let status = |id, value: String, y| Node {
            value: Some(value),
            ..control(id, "status", "", (220, y, 170, 20), &[])
        };
        let folder = ["click", "open", "show-context-menu"];
        root.children = vec![
            control(
                "explorer.new",
                "button",
                "New folder",
                (10, 10, 80, 20),
                &["click"],
            ),
            control("", "folder", "Sample", (10, 40, 120, 20), &folder),
            control("", "folder", "Other", (10, 70, 120, 20), &folder),
            status("explorer.count", self.count.to_string(), 10),
            status(
                "explorer.persistence",
                if self.kept { "persistent" } else { "temporary" }.into(),
                40,
            ),
            status("explorer.heard", self.heard.join(", "), 70),
            Node {
                value: Some(self.name.clone()),
                focused: self.typing,
                ..control(
                    "explorer.name",
                    "text-input",
                    "Name",
                    (10, 100, 200, 20),
                    &["click", "set-value"],
                )
            },
            Node {
                disabled: true,
                ..control(
                    "explorer.off",
                    "button",
                    "Off",
                    (10, 130, 80, 20),
                    &["click"],
                )
            },
            control(
                "explorer.crash",
                "button",
                "Crash",
                (250, 160, 80, 20),
                &["click"],
            ),
            control(
                "explorer.hang",
                "button",
                "Hang",
                (250, 190, 80, 20),
                &["click"],
            ),
        ];
        let mut list = control("explorer.list", "scroll-view", "", (10, 160, 200, 50), &[]);
        list.children = (0..10)
            .map(|row| {
                let y = 160 + row * 20 - self.scrolled as i32;
                let id = format!("explorer.row.{row}");
                let name = format!("Row {row}");
                control(
                    &id,
                    "list-item",
                    &name,
                    (10, y, 200, 20),
                    &["click", "scroll-into-view"],
                )
            })
            .collect();
        root.children.push(list);
        if let Some((x, y)) = self.menu {
            let (x, y) = (x as i32, y as i32 + 1);
            let mut menu = control("", "menu", "", (x, y, 150, 40), &[]);
            menu.children = vec![
                control(
                    "explorer.keep-after-restart",
                    "menu-item",
                    "Keep after restart",
                    (x, y, 150, 20),
                    &["click"],
                ),
                control(
                    "explorer.include",
                    "menu-item",
                    "Include in repository",
                    (x, y + 20, 150, 20),
                    &["click"],
                ),
            ];
            root.children.push(menu);
        }
        root
    }

    fn sample(&self) -> Node {
        let mut root = control("window.explorer", "window", "Sample", (0, 0, 200, 150), &[]);
        root.children = vec![
            control("", "folder", "Projects", (10, 10, 120, 20), &["click"]),
            control(
                "explorer.new",
                "button",
                "New folder",
                (10, 40, 80, 20),
                &["click"],
            ),
            Node {
                value: Some("inherited".into()),
                ..control("explorer.persistence", "status", "", (10, 70, 120, 20), &[])
            },
        ];
        root
    }

    fn tree_of(&self, surface: &str) -> Node {
        match surface {
            "Sample" => self.sample(),
            _ => self.home(),
        }
    }

    /// What is under the pointer, and where that is in its window.
    fn hit(&self) -> Option<Node> {
        let (surface, (mut x, mut y)) = self.pointer.clone()?;
        if surface == "Menu" {
            let (left, top) = self.menu?;
            (x, y) = (x + left, y + top + 1.0);
        }
        let mut hit = None;
        self.tree_of(&surface).walk(&mut |_, node| {
            let menu = matches!(node.role.as_str(), "menu" | "menu-item");
            // The rows of the list are cut off at its edges.
            let shown = node.role != "list-item" || (160.0..210.0).contains(&y);
            if node.bounds.contains(x, y) && shown && menu == (surface == "Menu") {
                hit = Some(node.alone());
            }
        });
        hit
    }

    fn hear(&mut self, what: impl Into<String>) {
        self.heard.push(what.into());
        self.dirty = true;
    }

    fn handle_input(&mut self) {
        let presses = std::mem::take(&mut self.app.notes.presses);
        let mut presses = presses.into_iter();
        for seen in self.app.take() {
            match seen {
                Seen::PointerEnter { on, at } => self.pointer = Some((on, at)),
                Seen::PointerLeave(_) => {
                    // Whatever was dragged goes back.
                    if self.pressed.take().is_some() {
                        self.hear("put back");
                    }
                    self.pointer = None;
                }
                Seen::PointerMove(x, y) => {
                    if let Some((_, at)) = &mut self.pointer {
                        *at = (x, y);
                    }
                }
                Seen::Button(button, true) => {
                    let time = presses.next().expect("the time of a press");
                    self.press(button, time);
                }
                Seen::Button(LEFT, false) => self.release(),
                Seen::Scroll(_, dy) => {
                    self.scrolled = (self.scrolled + dy).clamp(0.0, 150.0);
                    self.hear(format!("wheel {dy}"));
                }
                Seen::Key(key, pressed) => self.key(key, pressed),
                Seen::PopupDone(_) => self.close_menu(),
                Seen::CloseWindow(_) => std::process::exit(0),
                _ => {}
            }
        }
    }

    fn press(&mut self, button: u32, time: u32) {
        let Some(node) = self.hit() else { return };
        if button != LEFT {
            if node.role == "folder" {
                self.open_menu();
            }
            return;
        }
        let what = if node.id.is_empty() {
            node.name.clone()
        } else {
            node.id.clone()
        };
        let again = self
            .last_click
            .take()
            .is_some_and(|(on, before)| on == what && time.wrapping_sub(before) <= 400);
        if again && node.role == "folder" {
            self.hear(format!("open {what}"));
            self.open_folder();
            return;
        }
        self.last_click = Some((what.clone(), time));
        self.pressed = Some(what);
    }

    fn release(&mut self) {
        let Some(from) = self.pressed.take() else {
            return;
        };
        let Some(node) = self.hit() else { return };
        let what = if node.id.is_empty() {
            node.name.clone()
        } else {
            node.id.clone()
        };
        if from != what {
            return self.hear(format!("drop {from} on {what}"));
        }
        self.click(&what, &node.role);
    }

    fn click(&mut self, what: &str, role: &str) {
        self.typing = what == "explorer.name";
        self.dirty = true;
        match what {
            "explorer.new" => self.count += 1,
            "explorer.keep-after-restart" => {
                self.close_menu();
                // Real work takes a while.
                let soon = Instant::now() + Duration::from_millis(150);
                self.later.push_back((soon, Later::Keep));
            }
            "explorer.crash" => {
                eprintln!("out of ideas");
                std::process::exit(3);
            }
            "explorer.hang" => loop {
                std::thread::park();
            },
            _ if role == "folder" || role == "list-item" => self.hear(format!("click {what}")),
            _ => {}
        }
    }

    fn open_menu(&mut self) {
        let Some((surface, at)) = self.pointer.clone() else {
            return;
        };
        self.menu = Some(at);
        let place = Place {
            anchor: (at.0 as i32, at.1 as i32, 1, 1),
            size: (150, 40),
            reactive: false,
        };
        let press = self.app.notes.press;
        self.app.popup("Menu", &surface, place, WHITE, Some(press));
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.app.close("Menu");
        }
    }

    fn open_folder(&mut self) {
        if !std::mem::replace(&mut self.folder_open, true) {
            open_window(
                &mut self.app,
                "explorer",
                "Sample",
                "~/Sample",
                (200, 150),
                BLUE,
            );
        }
    }

    fn key(&mut self, key: u32, pressed: bool) {
        let code = xkb::Keycode::new(key + 8);
        if pressed && self.typing {
            let text = self.keyboard.key_get_utf8(code);
            self.name.extend(text.chars().filter(|c| !c.is_control()));
        } else if pressed {
            let symbol = xkb::keysym_get_name(self.keyboard.key_get_one_sym(code));
            self.hear(format!("key {symbol}"));
        }
        let way = match pressed {
            true => xkb::KeyDirection::Down,
            false => xkb::KeyDirection::Up,
        };
        self.keyboard.update_key(code, way);
    }

    fn invoke(&mut self, id: &str, action: &str, value: Option<String>) -> Result<(), Refusal> {
        match (id, action) {
            ("explorer.new", "click") => self.click("explorer.new", "button"),
            ("explorer.name", "set-value") => {
                let value = value.unwrap_or_default();
                if value.contains('/') {
                    return Err(Refusal::new(
                        code::REFUSED,
                        "A name can't have a slash in it.",
                    ));
                }
                self.name = value;
                self.dirty = true;
            }
            (row, "scroll-into-view") => {
                let row = row
                    .strip_prefix("explorer.row.")
                    .and_then(|row| row.parse::<f64>().ok());
                let row = row.ok_or(Refusal::new(code::NOT_FOUND, "No such row."))?;
                self.scrolled = (row * 20.0 - 10.0).clamp(0.0, 150.0);
                self.dirty = true;
            }
            _ => return Err(Refusal::new(code::UNSUPPORTED, "Explorer can't do that.")),
        }
        Ok(())
    }

    /// Sends what is different, then draws it: in the same order as the toolkit.
    fn show(&mut self) {
        if self.describing {
            let mut trees = vec![("~".to_owned(), self.home())];
            if self.folder_open {
                trees.push(("~/Sample".to_owned(), self.sample()));
            }
            for (window, root) in trees {
                let old = self.sent.iter_mut().find(|(other, _)| *other == window);
                match old {
                    Some((_, old)) if *old == root => continue,
                    Some((_, old)) => old.clone_from(&root),
                    None => self.sent.push((window.clone(), root.clone())),
                }
                self.desktop.send(&ToCompositor::Tree { window, root });
            }
        }
        if std::mem::take(&mut self.dirty) {
            let color = if self.kept { KEPT } else { TEMPORARY };
            // So that every change shows, also one that the color doesn't tell.
            let shade = (self.count + self.heard.len() as u32) as u8;
            self.app.paint("Home", [color[0], color[1], shade, 255]);
        }
    }

    fn hear_desktop(&mut self) {
        for event in self.desktop.dispatch() {
            match event {
                ClientEvent::Gone => std::process::exit(0),
                ClientEvent::Line(ToProgram::Describe { on }) => self.describing = on,
                // Search does this. Here, it opens the folder.
                ClientEvent::Line(ToProgram::Super) => self.open_folder(),
                ClientEvent::Line(ToProgram::Sync { request }) => {
                    // Everything sent before is here after this.
                    self.app.roundtrip();
                    self.handle_input();
                    self.show();
                    self.app.roundtrip();
                    self.desktop.answer(request, Ok(()));
                }
                ClientEvent::Line(ToProgram::Invoke {
                    request,
                    id,
                    action,
                    value,
                    ..
                }) => {
                    let done = self.invoke(&id, &action, value);
                    self.desktop.answer(request, done);
                }
                ClientEvent::Line(ToProgram::ReloadLook { request }) => {
                    self.hear("new look");
                    self.desktop.answer(request, Ok(()));
                }
                ClientEvent::Line(_) => {}
            }
        }
    }

    fn live(mut self) -> ! {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let wayland = self.app.descriptor();
        loop {
            self.handle_input();
            self.show();
            self.app.flush();
            let next = self.later.front().map(|(time, _)| *time);
            let left = next.map(|time| time.saturating_duration_since(Instant::now()));
            let left = left.map(|left| Timespec::try_from(left).unwrap());
            let desktop = self.desktop.as_fd().try_clone_to_owned().unwrap();
            let mut ready = [
                PollFd::new(&wayland, PollFlags::IN),
                PollFd::new(&desktop, PollFlags::IN),
            ];
            let _ = poll(&mut ready, left.as_ref());
            let [wayland, desktop] = ready.map(|fd| !fd.revents().is_empty());
            if wayland && self.app.try_roundtrip().is_err() {
                std::process::exit(0);
            }
            if desktop {
                self.hear_desktop();
            }
            if next.is_some_and(|time| time <= Instant::now())
                && let Some((_, Later::Keep)) = self.later.pop_front()
            {
                (self.kept, self.dirty) = (true, true);
            }
        }
    }
}

fn open_window(app: &mut App, id: &str, title: &str, key: &str, size: (i32, i32), color: [u8; 4]) {
    app.prepare_window(title, size, color);
    app.toplevel(title).set_app_id(id.into());
    let tags: XdgToplevelTagManagerV1 = app.bind();
    tags.set_toplevel_tag(app.toplevel(title), key.into());
    app.show_window(title);
}

#[test]
fn an_app_like_files() {
    if is_on_a_screen() {
        Explorer::open().live();
    }
}

/// An app that says nothing about itself. It writes down what it gets, and draws only on a click.
#[test]
fn an_app_from_elsewhere() {
    if !is_on_a_screen() {
        return;
    }
    let mut app = App::connect(&runtime_folder().join("wayland-doma-0"));
    app.window("Elsewhere", (300, 200), BLUE);
    // Something without a window that belongs to it. It ends with its input.
    let mut helper = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let wayland = app.descriptor();
    while app.try_roundtrip().is_ok() {
        let clicks = app.count(|seen| *seen == Seen::Button(LEFT, false));
        let letters = app.count(|seen| matches!(seen, Seen::Key(_, true)));
        for seen in app.take() {
            println!("{seen:?}");
        }
        if clicks > 0 {
            app.paint("Elsewhere", GREEN);
        } else if letters > 0 {
            app.paint("Elsewhere", RED);
        }
        readable(&wayland, Instant::now() + 100 * PATIENCE);
    }
    drop(helper.stdin.take());
    helper.wait().unwrap();
}

// What the documentation promises.

#[test]
fn the_example_in_the_documentation() {
    let screen = Screen::start("1440x900");
    let opened = screen.run("an_app_like_files");
    assert_eq!(opened.node.unwrap().name, "Home");
    let mut agent = screen.agent();

    let tree = agent.ok(json!({"do": "tree"})).tree.unwrap();
    assert_eq!(tree.role, "screen");
    assert_eq!(
        tree.by_id("explorer.persistence").unwrap().value.as_deref(),
        Some("temporary")
    );

    let sample = json!({"role": "folder", "name": "Sample"});
    let menu = agent.ok(json!({"do": "click", "target": sample, "button": "right"}));
    assert!(
        menu.changed
            .iter()
            .any(|node| node.id == "explorer.keep-after-restart"),
        "{menu:#?}"
    );
    let chosen = agent.click(json!({"id": "explorer.keep-after-restart"}));
    assert!(chosen.frame > menu.frame);
    // The app takes a moment. The picture belongs to what was waited for.
    let out = screen.folder.path().join("result.png");
    let reply = agent.steps(json!([
        {"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000},
        {"do": "capture", "window": "explorer", "out": out},
    ]));
    assert!(reply.ok, "{:#?}", reply.failure);
    let result = picture(&reply.results[1]);
    // With its frame, and without anything around it.
    let window = windows(&mut agent).remove(0);
    let whole = window.bounds.union(&window.title_bar);
    assert!(f64::from(result.width) >= whole.width && f64::from(result.width) < whole.width + 20.0);
    assert!(f64::from(result.height) >= whole.height);
    let (x, y) = (result.width / 2, result.height / 2);
    assert_eq!(result.pixel(x, y)[..2], KEPT[..2]);

    agent.ok(json!({"do": "open", "target": sample}));
    agent.ok(json!({"do": "wait", "target": {"window": "explorer", "name": "Projects"}, "timeout-ms": 10000}));
    agent.click(json!({"role": "folder", "name": "Projects"}));
    let inherited = json!({"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "inherited"}, "timeout-ms": 10000});
    agent.ok(inherited);
    let open = windows(&mut agent);
    assert_eq!(
        open.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(),
        ["Sample", "Home"]
    );
    assert!(open[0].active && open[0].has_tree && open[0].visible);
    assert_eq!(
        (open[0].app.as_str(), open[0].minimized),
        ("explorer", false)
    );
}

#[test]
fn a_click_that_would_miss_is_refused() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let new = json!({"id": "explorer.new"});
    let before = agent.click(new.clone());
    assert_eq!(before.changed.len(), 1, "{:#?}", before.changed);
    assert_eq!(before.changed[0].value.as_deref(), Some("1"));

    let off = agent.fails(json!({"do": "click", "target": {"id": "explorer.off"}}));
    assert_eq!(off.code, "disabled");
    let lost = agent.fails(json!({"do": "click", "target": {"id": "explorer.neu"}}));
    assert_eq!(
        (lost.code.as_str(), lost.near[0].id.as_str()),
        ("not-found", "explorer.new")
    );
    assert!(lost.picture.is_some());
    let twice = agent.fails(json!({"do": "click", "target": {"role": "folder"}}));
    assert_eq!((twice.code.as_str(), twice.near.len()), ("ambiguous", 2));

    // It has drawn since it was looked at.
    let seen = before.frame;
    agent.click(new.clone());
    let stale = json!({"do": "click", "target": {"id": "explorer.new", "seen": seen}});
    assert_eq!(agent.fails(stale).code, "stale");
    let seen = agent.ok(json!({"do": "tree", "window": "explorer"})).frame;
    agent.ok(json!({"do": "click", "target": {"id": "explorer.new", "seen": seen}}));
    assert_eq!(agent.value("explorer.count"), "3");

    // Another window lies over it. One request holds several steps and stops at the first that fails.
    screen.run("an_app_from_elsewhere");
    let over = windows(&mut agent);
    let place = |title: &str| over.iter().find(|w| w.title == title).unwrap().bounds;
    let covers = place("Elsewhere").contains(place("Home").x + 50.0, place("Home").y + 20.0);
    let reply = agent.steps(json!([
        {"do": "drag", "from": {"at": [place("Elsewhere").x + 5.0, place("Elsewhere").y + 5.0]},
         "to": {"at": [place("Home").x + 5.0, place("Home").y + 5.0]}, "held": ["Super"]},
        {"do": "click", "target": new},
        {"do": "press", "keys": "Return"},
    ]));
    let moved = windows(&mut agent);
    let elsewhere = moved
        .iter()
        .find(|w| w.title == "Elsewhere")
        .unwrap()
        .bounds;
    assert_eq!(
        (elsewhere.x, elsewhere.y),
        (place("Home").x, place("Home").y),
        "covered before: {covers}"
    );
    assert_eq!((reply.ok, reply.results.len()), (false, 1));
    let failure = reply.failure.unwrap();
    assert_eq!((failure.step, failure.code.as_str()), (1, "covered"));
    assert!(failure.message.contains("Elsewhere"), "{}", failure.message);
    assert_eq!(agent.value("explorer.count"), "3");

    // Its own action needs no free spot. What the app refuses fails, with the app's words.
    let step = |value: &str| json!({"do": "invoke", "target": {"id": "explorer.name"}, "action": "set-value", "value": value});
    agent.ok(step("Plans"));
    assert_eq!(agent.value("explorer.name"), "Plans");
    let refused = agent.fails(step("a/b"));
    assert_eq!(refused.message, "A name can't have a slash in it.");
}

#[test]
fn text_arrives_letter_by_letter() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let name = json!({"id": "explorer.name"});
    let typed = agent.ok(json!({"do": "type", "text": "Hello, World! 100% (a+b)", "target": name}));
    assert_eq!(typed.node.unwrap().id, "explorer.name");
    assert_eq!(agent.value("explorer.name"), "Hello, World! 100% (a+b)");

    // More than fits into the socket of an app at once.
    let long: String = ('a'..='z').cycle().take(6000).collect();
    agent.ok(json!({"do": "type", "text": long}));
    assert_eq!(agent.value("explorer.name").len(), 24 + 6000);
    assert!(agent.value("explorer.name").ends_with(&long[5900..]));

    let failure = agent.fails(json!({"do": "type", "text": "abcü"}));
    assert_eq!(failure.code, "unsupported");
    assert!(failure.message.contains("\"ü\""), "{}", failure.message);
    assert_eq!(
        agent.value("explorer.name").len(),
        24 + 6000,
        "not even the beginning"
    );

    agent.click(json!({"id": "explorer.new"}));
    agent.ok(json!({"do": "press", "keys": "Ctrl+Shift+Right"}));
    assert_eq!(
        agent.value("explorer.heard"),
        "key Control_L, key Shift_L, key Right"
    );
}

#[test]
fn a_tap_on_super_is_followed_to_its_end() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    // No key arrives in the window. The desktop tells a program, and that opens a window.
    let tapped = agent.ok(json!({"do": "press", "keys": "Super"}));
    assert!(
        tapped.changed.iter().any(|node| node.name == "Sample"),
        "{:#?}",
        tapped.changed
    );
    assert_eq!(windows(&mut agent)[0].title, "Sample");
}

#[test]
fn dragging_scrolling_and_clicking_twice() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let (sample, other) = (json!({"name": "Sample"}), json!({"name": "Other"}));
    agent.ok(json!({"do": "drag", "from": sample, "to": other}));
    assert_eq!(agent.value("explorer.heard"), "drop Sample on Other");

    // Something goes wrong halfway. Nothing is dropped, and nothing stays pressed.
    let off = agent.fails(json!({"do": "drag", "from": sample, "to": {"id": "explorer.off"}}));
    assert_eq!(off.code, "disabled");
    agent.ok(json!({"do": "hover", "target": other}));
    let before = "drop Sample on Other, put back";
    assert_eq!(agent.value("explorer.heard"), before);

    // Two steps are two clicks. One step with two of them is a double-click.
    agent.click(sample.clone());
    agent.click(sample.clone());
    assert_eq!(
        agent.value("explorer.heard"),
        format!("{before}, click Sample, click Sample")
    );
    assert_eq!(windows(&mut agent).len(), 1);

    let row = json!({"id": "explorer.row.1"});
    agent.ok(json!({"do": "scroll", "target": row, "dx": 0, "dy": 40}));
    assert!(agent.value("explorer.heard").ends_with("wheel 40"));
    // Far down in the list. It is brought into view first.
    let clicked = agent.click(json!({"id": "explorer.row.8"}));
    assert_eq!(clicked.node.unwrap().bounds.y, 170.0);
    assert!(
        agent
            .value("explorer.heard")
            .ends_with("click explorer.row.8")
    );

    // Only now, so that the second window isn't in the way.
    agent.ok(json!({"do": "open", "target": sample}));
    agent.ok(json!({"do": "wait", "target": {"name": "Projects"}, "timeout-ms": 10000}));
    assert_eq!(windows(&mut agent).len(), 2);
}

#[test]
fn an_app_that_says_nothing_is_used_by_points() {
    let screen = Screen::start("800x600");
    let opened = screen.run("an_app_from_elsewhere");
    let window = &opened.windows.unwrap()[0];
    assert!(!window.has_tree);
    let (x, y) = (window.bounds.x + 20.0, window.bounds.y + 30.0);
    let mut agent = screen.agent();
    let tree = agent.fails(json!({"do": "tree", "window": "Elsewhere"}));
    assert_eq!(tree.code, "unsupported");
    let clicked = agent.click(json!({"at": [x, y]}));
    let content = json!({"x": 0, "y": 0, "width": 300, "height": 200});
    let shown = json!({"do": "capture", "window": "Elsewhere", "region": content});
    let shown = picture(&agent.ok(shown));
    assert_eq!((shown.width, shown.height), (300, 200));
    assert_eq!(shown.pixel(20, 30), GREEN);
    assert!(clicked.frame > 0);
    // Pictures of a region and of the screen show the same.
    let region = json!({"x": x, "y": y, "width": 2, "height": 2});
    let part = picture(&agent.ok(json!({"do": "capture", "region": region})));
    assert_eq!((part.width, part.height, part.pixel(0, 0)), (2, 2, GREEN));
    let whole = picture(&agent.ok(json!({"do": "capture"})));
    assert_eq!((whole.width, whole.height), (800, 600));
    assert_eq!(
        whole.pixel(x as u32, y as u32),
        GREEN,
        "without the pointer"
    );

    agent.ok(json!({"do": "type", "text": "Hi"}));
    let nowhere = agent.fails(json!({"do": "click", "target": {"at": [5000, 5]}}));
    assert_eq!(nowhere.code, "not-found");
    let logs = screen.folder.path().join("logs");
    let heard = std::fs::read_dir(logs)
        .unwrap()
        .flatten()
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
        .find(|text| text.contains("PointerEnter"))
        .expect("what the app heard");
    assert!(heard.contains("at: (20.0, 30.0)"), "{heard}");
    for key in ["Key(42, true)", "Key(35, true)", "Key(23, true)"] {
        assert!(heard.contains(key), "{key}: {heard}");
    }
}

// Several at once, and who is in charge.

#[test]
fn one_waits_while_another_one_works() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut waiting = screen.agent();
    let waiter = std::thread::spawn(move || {
        waiting.ok(json!({"do": "wait", "target": {"id": "explorer.count"}, "until": {"value": "3"}, "timeout-ms": 20000}))
    });
    let mut agent = screen.agent();
    for _ in 0..3 {
        agent.click(json!({"id": "explorer.new"}));
    }
    assert_eq!(
        waiter.join().unwrap().node.unwrap().value.as_deref(),
        Some("3")
    );
    let late = agent.fails(json!({"do": "wait", "target": {"id": "explorer.count"}, "until": {"value": "9"}, "timeout-ms": 300}));
    assert_eq!(
        (late.code.as_str(), late.actual.as_deref()),
        ("timeout", Some("value \"3\""))
    );
}

#[test]
fn the_owner_takes_over_and_hands_back() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let (mut agent, mut owner) = (screen.agent(), screen.owner());
    let new = json!({"id": "explorer.new"});
    agent.click(new.clone());

    // An agent in the middle of a long text.
    let mut busy = screen.agent();
    let long: String = ('a'..='z').cycle().take(60_000).collect();
    let typing = std::thread::spawn(move || {
        busy.steps(json!([
            {"do": "type", "text": long, "target": {"id": "explorer.name"}},
            {"do": "click", "target": {"id": "explorer.new"}},
        ]))
    });
    let begun = json!({"do": "wait", "target": {"id": "explorer.name"}, "until": {"value": ""}, "timeout-ms": 10000});
    // It is typed in parts, so the value goes on changing.
    let empty = owner.steps(json!([begun]));
    assert!(empty.ok, "{:#?}", empty.failure);
    owner.ok(json!({"do": "take-over"}));
    let reply = typing.join().unwrap();
    assert_eq!(reply.failure.unwrap().code, "refused");
    let typed = agent.value("explorer.name").len();
    assert!(typed < 60_000, "all of it was typed");
    assert_eq!(
        agent.value("explorer.count"),
        "1",
        "what was waiting is dropped"
    );

    let refused = agent.fails(json!({"do": "click", "target": new}));
    assert_eq!(refused.code, "refused");
    assert_eq!(agent.fails(json!({"do": "hand-back"})).code, "refused");
    owner.click(new.clone());
    assert_eq!(
        agent.value("explorer.name").len(),
        typed,
        "nothing goes on being typed"
    );
    owner.ok(json!({"do": "hand-back"}));
    agent.click(new.clone());
    assert_eq!(agent.value("explorer.count"), "3");

    owner.ok(json!({"do": "pause"}));
    assert_eq!(
        agent.fails(json!({"do": "click", "target": new})).code,
        "refused"
    );
    assert_eq!(
        agent.value("explorer.count"),
        "3",
        "looking is still possible"
    );
    owner.ok(json!({"do": "resume"}));
    agent.click(new);
}

// What the compositor adds.

#[test]
fn displays_change_and_windows_follow() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let left = json!({"name": "HEADLESS-1", "width": 1000, "height": 500, "scale": 2.0});
    let right = json!({"name": "SIDE", "width": 600, "height": 400, "x": 500, "rotation": 90});
    agent.ok(json!({"do": "set-displays", "displays": [left, right]}));
    let tree = agent.ok(json!({"do": "tree"})).tree.unwrap();
    assert_eq!((tree.bounds.width, tree.bounds.height), (900.0, 600.0));
    let whole = picture(&agent.ok(json!({"do": "capture"})));
    assert_eq!(
        (whole.width, whole.height),
        (1800, 1200),
        "as sharp as the sharpest"
    );
    agent.click(json!({"id": "explorer.new"}));
    let same = json!({"do": "set-displays", "displays": [left, left]});
    assert_eq!(agent.fails(same).code, "refused");
}

#[test]
fn a_new_look_shows_and_a_mistake_in_it_is_told() {
    let screen = Screen::start("1000x700");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let file = screen.folder.path().join("look/look.toml");
    let paint_titles = |color: &str| {
        let navy = "\ntitle-from = \"#0a246a\"";
        assert!(LOOK.contains(navy), "titles have another color now");
        let new = LOOK.replace(navy, &format!("\ntitle-from = \"{color}\""));
        std::fs::write(&file, new).unwrap();
    };
    let title = windows(&mut agent).remove(0).title_bar;
    let seen = json!({"do": "capture", "region": title});
    let look = json!({"do": "reload-look"});
    let navy = picture(&agent.ok(seen.clone()));

    paint_titles("#1c60ff");
    agent.ok(look.clone());
    assert_eq!(agent.value("explorer.heard"), "new look");
    let blue = picture(&agent.ok(seen.clone()));
    assert!(blue.pixels != navy.pixels, "the title looks as before");

    paint_titles("#1c60f");
    let refused = agent.fails(look);
    assert_eq!(refused.code, "refused");
    assert!(refused.message.contains("look.toml"), "{refused:?}");
    assert_eq!(agent.value("explorer.heard"), "new look", "only the first");
    let still = picture(&agent.ok(seen));
    assert!(still.pixels == blue.pixels, "the last good look is gone");
}

#[test]
fn what_everything_costs() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    screen.run("an_app_from_elsewhere");
    let mut agent = screen.agent();
    agent.ok(json!({"do": "settle", "quiet-ms": 200, "timeout-ms": 10000}));
    let rest = agent
        .ok(json!({"do": "stats", "for-ms": 1000}))
        .stats
        .unwrap();
    assert!(rest.seconds >= 1.0);
    assert_eq!((rest.frames, rest.damaged_pixels), (0, 0));
    let names: Vec<&str> = rest.programs.iter().map(|p| p.name.as_str()).collect();
    // Two apps, and what the second one has started. It has no window.
    for name in ["compositor", "explorer", "Elsewhere", "cat"] {
        assert!(names.contains(&name), "{names:?}");
    }
    for program in &rest.programs {
        assert!(
            program.wakeups <= 1,
            "{} woke up at rest: {program:?}",
            program.name
        );
        assert_eq!((program.frames, program.longest_frame_ms), (0, 0.0));
        assert!(program.private_kib > 0 && program.threads > 0 && program.open_files > 0);
    }

    let mut measuring = screen.agent();
    let stats = std::thread::spawn(move || measuring.ok(json!({"do": "stats", "for-ms": 1500})));
    for _ in 0..5 {
        agent.click(json!({"id": "explorer.new", "window": "explorer"}));
    }
    let busy = stats.join().unwrap().stats.unwrap();
    let files = busy.programs.iter().find(|p| p.name == "explorer").unwrap();
    assert!((1..=5).contains(&files.frames), "{files:?}");
    assert!(busy.frames >= files.frames && busy.damaged_pixels > 0 && files.wakeups > 0);
    let compositor = busy.programs.iter().find(|p| p.name == "compositor");
    for program in [files, compositor.unwrap()] {
        assert!(program.longest_frame_ms > 0.0, "{program:?}");
        assert!(program.p99_frame_ms <= program.longest_frame_ms);
        assert!(program.longest_frame_ms <= program.cpu_ms, "{program:?}");
    }
}

#[test]
fn a_crash_and_a_hang_are_told_apart() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let crashed = agent.fails(json!({"do": "click", "target": {"id": "explorer.crash"}}));
    assert_eq!(crashed.code, "crashed", "{}", crashed.message);
    assert!(
        crashed.message.contains("out of ideas"),
        "{}",
        crashed.message
    );

    screen.run("an_app_like_files");
    let start = Instant::now();
    let hangs = agent.fails(json!({"do": "click", "target": {"id": "explorer.hang"}}));
    assert_eq!(hangs.code, "timeout", "{}", hangs.message);
    assert!(start.elapsed() >= Duration::from_secs(5));
    let old = agent.fails(json!({"do": "click", "target": {"id": "explorer.new"}}));
    assert_eq!(old.code, "stale", "{}", old.message);

    // Nobody else has to wait for it.
    let other = screen.run("an_app_from_elsewhere").node.unwrap();
    assert_eq!(other.id, "window.Elsewhere");
    let window = windows(&mut agent).remove(0);
    let start = Instant::now();
    for _ in 0..3 {
        agent.click(json!({"at": [window.bounds.x + 9.0, window.bounds.y + 9.0]}));
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn title_bars_are_controls_too() {
    let screen = Screen::start("1000x700");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    let tree = agent
        .ok(json!({"do": "tree", "window": "explorer"}))
        .tree
        .unwrap();
    let title = tree
        .by_id("window.explorer.title")
        .expect("a title")
        .clone();
    assert_eq!(title.name, "Home");
    assert!(title.bounds.y < 0.0, "above the content: {title:?}");

    screen.run("an_app_from_elsewhere");
    let title = json!({"id": "window.explorer.title"});
    let clicked = agent.click(title);
    assert_eq!(clicked.node.unwrap().id, "window.explorer.title");
    let before = windows(&mut agent).remove(0);
    assert_eq!((before.app.as_str(), before.active), ("explorer", true));
    let (x, y) = before.title_bar.center();
    let to = json!({"at": [x + 100.0, y + 60.0]});
    agent.ok(json!({"do": "drag", "from": {"at": [x, y]}, "to": to}));
    let after = windows(&mut agent).remove(0);
    let way = (
        after.bounds.x - before.bounds.x,
        after.bounds.y - before.bounds.y,
    );
    assert_eq!(way, (100.0, 60.0));

    agent.click(json!({"id": "window.explorer.close"}));
    let gone = json!({"do": "wait", "target": {"window": "explorer"}, "until": {"gone": true}, "timeout-ms": 10000});
    agent.ok(gone);
    assert_eq!(windows(&mut agent).len(), 1);
}

#[test]
fn parts_of_the_desktop_go_by_their_name() {
    let screen = Screen::start("800x600");
    let mut agent = screen.agent();
    let mut part = Part::connect(&screen.path("doma/wayland-shell"));
    let spot = Spot::new(Layer::Top, (120, 40));
    part.layer("taskbar", spot, GREEN);
    let bar = windows(&mut agent).remove(0);
    assert_eq!(
        (bar.app.as_str(), bar.visible, bar.has_tree),
        ("taskbar", true, false)
    );
    assert_eq!((bar.bounds.width, bar.bounds.height), (120.0, 40.0));
    let shown = picture(&agent.ok(json!({"do": "capture", "window": "taskbar"})));
    assert_eq!(
        (shown.width, shown.height, shown.pixel(3, 3)),
        (120, 40, GREEN)
    );
    part.take();
    agent.click(json!({"window": "taskbar"}));
    part.until("the click arrives", |part| {
        part.saw(&Seen::Button(LEFT, false))
    });
}

#[test]
fn a_covered_session_shows_and_takes_nothing() {
    let screen = Screen::start("800x600");
    screen.run("an_app_like_files");
    let mut agent = screen.agent();
    // This process has started the compositor, so it may do what the session manager may.
    let mut session =
        Desktop::connect_to(&screen.path("doma/desktop.sock"), "session", "test").unwrap();
    session.ask(|request| ToCompositor::Lock { request });
    let deadline = Instant::now() + PATIENCE;
    let mut covered = false;
    while !covered {
        assert!(readable(&session, deadline), "nobody answers");
        covered = session
            .dispatch()
            .iter()
            .any(|event| matches!(event, ClientEvent::Line(ToProgram::Done(done)) if done.ok));
    }
    let behind = windows(&mut agent).remove(0);
    assert_eq!(
        (behind.app.as_str(), behind.visible, behind.active),
        ("explorer", false, false)
    );
    assert_eq!(
        agent
            .fails(json!({"do": "click", "target": {"id": "explorer.new"}}))
            .code,
        "covered"
    );
    assert_eq!(
        agent
            .fails(json!({"do": "capture", "window": "explorer"}))
            .code,
        "refused"
    );
    let shown = picture(&agent.ok(json!({"do": "capture"})));
    assert!(
        shown.pixels.chunks(4).all(|pixel| pixel == DESK),
        "something shows through"
    );
}

// Watching.

struct Watcher {
    stream: UnixStream,
    received: Vec<u8>,
    memory: Option<File>,
}

impl Watcher {
    fn connect(socket: &Path) -> Watcher {
        let stream = UnixStream::connect(socket).expect("watch.sock");
        stream.set_nonblocking(true).unwrap();
        Watcher {
            stream,
            received: Vec::new(),
            memory: None,
        }
    }

    /// The next line. `None` if there is none for so long.
    fn line(&mut self, within: Duration) -> Option<Value> {
        use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
        let deadline = Instant::now() + within;
        loop {
            if let Some(end) = self.received.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.received.drain(..=end).collect();
                return Some(serde_json::from_slice(&line).unwrap());
            }
            if !readable(&self.stream, deadline) {
                return None;
            }
            let mut text = [0; 1024];
            let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut along = RecvAncillaryBuffer::new(&mut space);
            let into = &mut [std::io::IoSliceMut::new(&mut text)];
            let got = recvmsg(&self.stream, into, &mut along, RecvFlags::CMSG_CLOEXEC).unwrap();
            assert_ne!(got.bytes, 0, "the screen hung up");
            for message in along.drain() {
                if let RecvAncillaryMessage::ScmRights(descriptors) = message {
                    self.memory = descriptors.map(File::from).last();
                }
            }
            self.received.extend_from_slice(&text[..got.bytes]);
        }
    }

    fn until(&mut self, kind: &str) -> Value {
        loop {
            let line = self
                .line(PATIENCE)
                .unwrap_or_else(|| panic!("no {kind} came"));
            if line["type"] == kind {
                return line;
            }
        }
    }

    fn next(&mut self) {
        rustix::io::write(
            &self.stream,
            b"{\"type\":\"next\",\"display\":\"HEADLESS-1\"}\n",
        )
        .unwrap();
    }

    fn pixel(&self, x: u64, y: u64, width: u64) -> [u8; 4] {
        let mut pixel = [0; 4];
        let memory = self.memory.as_ref().expect("the memory");
        memory
            .read_exact_at(&mut pixel, (y * width + x) * 4)
            .unwrap();
        pixel
    }
}

#[test]
fn somebody_watches_live() {
    let screen = Screen::start("400x300");
    screen.run("an_app_from_elsewhere");
    let mut agent = screen.agent();
    let window = windows(&mut agent).remove(0).bounds;
    let spot = (window.x + 50.0, window.y + 50.0);
    let mut watcher = Watcher::connect(&screen.path("doma/watch.sock"));
    assert_eq!(watcher.until("welcome")["version"], 1);
    let display = watcher.until("display");
    assert_eq!(
        (&display["width"], &display["height"]),
        (&json!(400), &json!(300))
    );
    watcher.until("picture");
    let at = |watcher: &Watcher| watcher.pixel(spot.0 as u64, spot.1 as u64, 400);
    assert_eq!(at(&watcher), BLUE);

    // The memory isn't touched while somebody looks at it.
    agent.click(json!({"at": [spot.0 - 40.0, spot.1 - 40.0]}));
    assert_eq!(at(&watcher), BLUE);
    watcher.next();
    watcher.until("picture");
    assert_eq!(at(&watcher), GREEN);
    // Then nothing changes, and nothing comes.
    agent.ok(json!({"do": "settle", "quiet-ms": 100, "timeout-ms": 10000}));
    watcher.next();
    while watcher.line(Duration::from_millis(300)).is_some() {
        watcher.next();
    }
    assert!(watcher.line(Duration::from_millis(300)).is_none());

    screen.owner().ok(json!({"do": "take-over"}));
    assert_eq!(watcher.until("state")["taken"], true);
}

/// As `doma screen create` makes it: in a sandbox, without a session manager.
#[test]
fn a_screen_of_the_doma_command() {
    use doma_screens::{Compositor, Create, Fixture, SandboxMode, Screens};
    // Paths of sockets have to be short.
    let folder = tempfile::Builder::new()
        .prefix("dc-")
        .rand_bytes(4)
        .tempdir()
        .unwrap();
    let screens = Screens::at(folder.path().join("r"), folder.path().join("s"));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    let compositor = Compositor {
        command: vec![env!("CARGO_BIN_EXE_doma-compositor").into()],
        owner_socket: true,
        session: false,
    };
    let fixture = Fixture::named(&fixtures, "temporary-home").unwrap();
    let mut wanted = Create::new("files-test", fixture, compositor);
    let app = std::env::current_exe().unwrap();
    wanted.programs.push(app.parent().unwrap().to_owned());
    wanted.sandbox = SandboxMode::Required;
    wanted.environment.insert(ON_A_SCREEN.into(), "1".into());
    let screen = screens.create(&wanted).unwrap();

    let mut agent = screen.client().unwrap();
    agent.ok(json!({"do": "run", "command": [app, "--exact", "an_app_like_files", "--nocapture"], "wait-ready": true}));
    agent.click(json!({"id": "explorer.new"}));
    assert_eq!(agent.value("explorer.count"), "1");
    agent.ok(json!({"do": "capture", "out": folder.path().join("screen.png")}));
    screen.owner().unwrap().ok(json!({"do": "take-over"}));
    assert_eq!(
        agent.fails(json!({"do": "press", "keys": "Return"})).code,
        "refused"
    );
    let mut watcher = Watcher::connect(
        &screen
            .info
            .wayland_display
            .with_file_name("doma/watch.sock"),
    );
    assert_eq!(watcher.until("state")["taken"], true);
    watcher.until("picture");
    screens.destroy("files-test").unwrap();
}

/// Somebody could be sitting in front of a session in a window or on a display.
#[test]
fn a_session_that_somebody_sees_answers_only_if_it_was_allowed() {
    use doma_compositor::options::{Listen, Mode, Renderer};
    let outer = Session::start("800x600");
    let desktop = outer.socket();
    let folder = tempfile::tempdir().unwrap();
    let inner = |allowed: bool, name: &str| {
        let (desktop, socket) = (desktop.clone(), folder.path().join(name));
        let session = Session::with(&["400x300"], |options| {
            options.mode = Mode::Nested;
            options.renderer = Renderer::Pixman;
            options.outer = Some(desktop);
            options.screen = Listen::At(socket.clone());
            options.allow_screen = allowed;
        });
        (session, socket)
    };
    let (_live, socket) = inner(false, "live.sock");
    assert!(!socket.exists());
    let (_image, socket) = inner(true, "image.sock");
    let mut agent = Client::connect(&socket).unwrap();
    assert!(windows(&mut agent).is_empty());
}

#[test]
fn quitting_ends_the_screen_and_its_programs() {
    let mut screen = Screen::start("800x600");
    let app = screen.run("an_app_like_files").pid.unwrap();
    let mut agent = screen.agent();
    agent.ok(json!({"do": "quit"}));
    let status = screen.child.wait().unwrap();
    assert!(status.success());
    assert!(!Path::new(&format!("/proc/{app}")).exists());
    assert!(!screen.path("doma/watch.sock").exists());
    let mut rest = Vec::new();
    let gone = UnixStream::connect(screen.path("doma/screen.sock"));
    assert!(gone.is_err() || gone.unwrap().read_to_end(&mut rest).is_ok_and(|n| n == 0));
}
