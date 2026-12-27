//! The compositor of Doma on a thread, and the sample app as a program of its own.

#![allow(dead_code)]

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use doma_compositor::{
    options::{Listen, Mode, Options, parse_display},
    picture::Picture,
    run::{Compositor, Remote},
    seat::{Input, LEFT},
    state::State,
};
use doma_desktop::{Counts, Refusal, Repaint, ToCompositor, ToProgram, fake::Fake};
use doma_screens::protocol::Node;
use serde_json::Value;
use smithay::{backend::input::InputTime, utils::Point};
use tempfile::TempDir;

pub const PATIENCE: Duration = Duration::from_secs(30);

/// Behind everything.
pub const DESK: [u8; 4] = [0x3a, 0x6e, 0xa5, 255];

pub struct Stage {
    remote: Remote,
    asks: Option<Fake>,
    folder: TempDir,
    thread: Option<JoinHandle<()>>,
}

/// The sample app, or a part of the desktop. It is stopped when this is dropped.
pub struct Program<'a> {
    pub stage: &'a Stage,
    child: Option<Child>,
    app: &'static str,
    window: &'static str,
}

impl Stage {
    /// Its `desktop.sock` belongs to the test, which asks the app what it wants to know.
    pub fn new(display: &str) -> Stage {
        Stage::with(display, Listen::Off)
    }

    /// With the compositor's own `desktop.sock`.
    pub fn with_its_own_desktop(display: &str) -> Stage {
        Stage::with(display, Listen::Free)
    }

    fn with(display: &str, desktop: Listen) -> Stage {
        let folder = tempfile::tempdir().expect("a folder");
        let (desktop, asks) = match desktop {
            Listen::Off => {
                let fake = Fake::start(folder.path()).expect("the desktop's socket");
                (Listen::Off, Some(fake))
            }
            _ => {
                let place = folder.path().join("doma");
                std::fs::create_dir(&place).expect("a folder for the socket");
                (Listen::At(place.join("desktop.sock")), None)
            }
        };
        let options = Options {
            mode: Mode::Headless,
            displays: vec![parse_display(display).expect("a display")],
            wayland: Listen::At(folder.path().join("wayland-app")),
            shell: Listen::At(folder.path().join("wayland-shell")),
            desktop,
            ..Options::default()
        };
        let (ready, started): (_, Receiver<Remote>) = channel();
        let thread = std::thread::spawn(move || {
            let mut compositor = Compositor::new(options).expect("the compositor starts");
            compositor.state();
            let remote = compositor.remote().expect("a way in");
            ready.send(remote).expect("the test waits");
            compositor.run().expect("the compositor runs");
        });
        let remote = started
            .recv_timeout(PATIENCE)
            .expect("the compositor didn't start");
        Stage {
            remote,
            asks,
            folder,
            thread: Some(thread),
        }
    }

    pub fn desktop(&self) -> &Fake {
        self.asks.as_ref().expect("the test has the socket")
    }

    /// Lets the apps that start from now on use a look of their own, which the test can change.
    pub fn copy_look(&self) -> PathBuf {
        let to = self.look_folder();
        copy(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../look/assets")),
            &to,
        );
        to
    }

    fn look_folder(&self) -> PathBuf {
        self.folder.path().join("look")
    }

    pub fn state_folder(&self) -> PathBuf {
        self.folder.path().join("state")
    }

    /// Writes down what the programs that start from here on ask of the compositor.
    pub fn listen(&self) {
        std::fs::write(self.requests(), "").expect("a file in our own folder");
    }

    /// How often programs have asked for this so far, such as `set_anchor`.
    pub fn asked_for(&self, request: &str) -> usize {
        let requests = std::fs::read_to_string(self.requests()).expect("somebody listens");
        requests.matches(&format!(".{request}(")).count()
    }

    fn requests(&self) -> PathBuf {
        self.folder.path().join("requests")
    }

    pub fn start(&self) -> Program<'_> {
        let program = self.spawn("sample", "main", &[]);
        program.greet();
        program
    }

    /// A part of the desktop: `bar`, `search` or `lock`. `window` is the one that is meant when none is named.
    pub fn start_part(&self, shows: &str, window: &'static str) -> Program<'_> {
        let program = self.spawn("part", window, &[shows]);
        program.greet();
        program
    }

    /// The socket for programs that speak Wayland themselves.
    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("wayland-app")
    }

    /// Without waiting for it.
    pub fn spawn(&self, app: &'static str, window: &'static str, args: &[&str]) -> Program<'_> {
        // Only the desktop's own parts may use some protocols, and they connect somewhere else.
        let socket = if app == "part" {
            "wayland-shell"
        } else {
            "wayland-app"
        };
        // To time a release build without building the compositor again.
        let sample = std::env::var_os("DOMA_SAMPLE");
        let sample = sample.unwrap_or_else(|| env!("CARGO_BIN_EXE_doma-toolkit-tests").into());
        let mut command = Command::new(sample);
        command
            .env("XDG_RUNTIME_DIR", self.folder.path())
            .env("WAYLAND_DISPLAY", self.folder.path().join(socket));
        self.run(command, app, window, args)
    }

    /// Starts a sample app that outlives the desktop, through this link to the folder of a stage. A second stage can take the
    /// place of this one there.
    pub fn start_through(&self, link: &Path) -> Program<'_> {
        self.stand_at(link);
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-toolkit-tests"));
        command
            .env("SAMPLE_STAYS", "1")
            .env("XDG_RUNTIME_DIR", link)
            .env("WAYLAND_DISPLAY", link.join("wayland-app"));
        let program = self.run(command, "sample", "main", &[]);
        program.greet();
        program
    }

    /// Whoever looks behind this link finds this stage from now on.
    pub fn stand_at(&self, link: &Path) {
        let new = link.with_extension("new");
        std::os::unix::fs::symlink(self.folder.path(), &new).expect("a link in our own folder");
        std::fs::rename(new, link).expect("a link in our own folder");
    }

    /// Takes over a program that was started on another stage.
    pub fn take_over(&self, child: Child) -> Program<'_> {
        let program = Program {
            stage: self,
            child: Some(child),
            app: "sample",
            window: "main",
        };
        program.greet();
        program
    }

    fn run(
        &self,
        mut command: Command,
        app: &'static str,
        window: &'static str,
        args: &[&str],
    ) -> Program<'_> {
        if self.look_folder().exists() {
            command.env("DOMA_LOOK", self.look_folder());
        }
        // As WAYLAND_DEBUG=client prints them.
        if let Ok(requests) = std::fs::File::options().append(true).open(self.requests()) {
            command.env("WAYLAND_DEBUG", "client").stderr(requests);
        }
        let child = command
            .args(args)
            .env("DOMA_STATE", self.state_folder())
            .env("HOME", self.folder.path())
            .env_remove("DOMA_FOREIGN")
            .env_remove("DOMA_SCREEN")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .stdin(Stdio::null())
            .spawn()
            .expect("the sample app starts");
        Program {
            stage: self,
            child: Some(child),
            app,
            window,
        }
    }

    /// The part of the display that shows something else than the blue behind everything: left, top, right and bottom.
    pub fn lit(&self) -> Option<(u32, u32, u32, u32)> {
        let picture = self.display();
        let mut lit = None;
        for y in 0..picture.height {
            for x in 0..picture.width {
                if picture.pixel(x, y).is_some_and(|pixel| pixel != DESK) {
                    let (left, top, right, bottom) = lit.unwrap_or((x, y, x, y));
                    lit = Some((left.min(x), top.min(y), right.max(x), bottom.max(y)));
                }
            }
        }
        lit.map(|(left, top, right, bottom)| (left, top, right + 1, bottom + 1))
    }

    /// Waits for something in the compositor that no program reports.
    pub fn until(
        &self,
        what: &str,
        is_it: impl FnMut(&mut State) -> bool + Send + Clone + 'static,
    ) {
        let end = Instant::now() + PATIENCE;
        loop {
            let mut is_it = is_it.clone();
            if self.call(move |state| is_it(state)) {
                return;
            }
            assert!(Instant::now() < end, "waited in vain until {what}");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    pub fn is_covered(&self) -> bool {
        self.call(|state| state.is_covered())
    }

    pub fn press(&self, keys: &[u32]) {
        for (pressed, keys) in [
            (true, keys.to_vec()),
            (false, keys.iter().rev().copied().collect()),
        ] {
            for key in keys {
                self.input(Input::Key {
                    key,
                    pressed,
                    time: now(),
                });
            }
        }
    }

    pub fn click_at(&self, x: f64, y: f64) {
        self.input(Input::MotionTo {
            at: Point::from((x, y)),
            time: now(),
        });
        for pressed in [true, false] {
            self.input(Input::Button {
                button: LEFT,
                pressed,
                time: now(),
            });
        }
    }

    /// Runs something in the compositor and waits for what follows from it there.
    pub fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> T {
        self.remote.call(work).expect("the compositor runs")
    }

    pub fn input(&self, input: Input) {
        self.call(move |state| state.input(input));
    }

    /// The corner and size of a window's content on the display.
    pub fn place(&self, title: &str) -> Option<(i32, i32, i32, i32)> {
        let title = title.to_string();
        self.call(move |state| {
            state
                .windows
                .wm
                .windows()
                .find(|info| *info.title == *title)
                .map(|info| info.content)
        })
        .map(|content| (content.x, content.y, content.width, content.height))
    }

    /// Puts the corner of a window's content somewhere.
    pub fn put(&self, title: &str, x: i32, y: i32) {
        let title = title.to_string();
        self.call(move |state| {
            let own = state
                .windows
                .wm
                .windows()
                .find(|info| *info.title == *title);
            let id = own.map(|info| info.id).expect("the window");
            let corner = doma_compositor::wm::Point::new(x, y);
            state.windows.wm.move_to(id, corner);
            state.windows_changed();
        });
    }

    /// Pulls a window to another size, as with the corner of its frame.
    pub fn resize(&self, title: &str, width: i32, height: i32) {
        let title = title.to_string();
        self.call(move |state| {
            let own = state
                .windows
                .wm
                .windows()
                .find(|info| *info.title == *title);
            let id = own.map(|info| info.id).expect("the window");
            let size = doma_compositor::wm::Size::new(width, height);
            state.windows.wm.resize_to(id, size);
            state.windows_changed();
        });
    }

    pub fn picture_of(&self, title: &str) -> Picture {
        let title = title.to_string();
        self.call(move |state| {
            let id = state
                .windows
                .wm
                .windows()
                .find(|info| *info.title == *title)
                .map(|info| info.id)
                .expect("the window");
            let view = state.view_of_window(id).expect("it can be seen");
            state.picture(&view).expect("a picture")
        })
    }

    pub fn display(&self) -> Picture {
        self.picture_of_display("HEADLESS-1")
    }

    pub fn picture_of_display(&self, name: &str) -> Picture {
        let name = name.to_string();
        self.call(move |state| {
            let view = state.view_of_display(&name, false).expect("the display");
            state.picture(&view).expect("a picture")
        })
    }

    /// Plugs displays in and out, side by side.
    pub fn set_displays(&self, displays: &[&str]) {
        let mut x = 0;
        let displays: Vec<_> = displays
            .iter()
            .enumerate()
            .map(|(at, display)| {
                let mut display = parse_display(display).expect("a display");
                display.name = format!("HEADLESS-{}", at + 1);
                display.x = x;
                x += 1000;
                display
            })
            .collect();
        self.call(move |state| state.set_displays(displays))
            .expect("the displays are changed");
    }

    /// The same for something that has to be looked at.
    pub fn wait_for(&self, what: &str, is_it: impl Fn() -> bool) {
        let end = Instant::now() + PATIENCE;
        while !is_it() {
            assert!(Instant::now() < end, "waited in vain until {what}");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    pub fn frames(&self) -> u64 {
        self.call(|state| state.stats.frames)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.remote.send(State::stop);
        if !std::thread::panicking()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("the look").flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("a copy");
        }
    }
}

/// Waits until something can be read.
pub fn readable(what: impl std::os::fd::AsFd) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let patience = Timespec::try_from(PATIENCE).expect("a short time");
    let mut fds = [PollFd::new(&what, PollFlags::IN)];
    let ready = poll(&mut fds, Some(&patience)).expect("it can be watched");
    assert_ne!(ready, 0, "nothing came");
}

fn now() -> InputTime {
    InputTime::now()
}

impl Program<'_> {
    /// Leaves the program running when the stage it began on is gone.
    pub fn leave(mut self) -> Child {
        self.child.take().expect("it runs")
    }

    /// Waits until it is there, and asks it for its trees.
    fn greet(&self) {
        self.stage.desktop().wait_for(self.app, "hello", |program| {
            // An earlier one may have been there before.
            (!program.gone && !program.lines.is_empty()).then_some(())
        });
        self.stage
            .desktop()
            .send(self.app, &ToProgram::Describe { on: true });
        self.idle();
    }

    pub fn ask(&self, question: impl FnOnce(u64) -> ToProgram) -> Result<Value, Refusal> {
        self.stage.desktop().ask(self.app, question)
    }

    /// Until everything that was done so far is handled and shown.
    pub fn sync(&self) {
        self.ask(|request| ToProgram::Sync { request })
            .expect("the app answers");
    }

    /// The same, and no slow work is running.
    pub fn idle(&self) {
        self.ask(|request| ToProgram::Idle { request })
            .expect("the app answers");
    }

    pub fn counts(&self) -> Counts {
        let counts = self
            .ask(|request| ToProgram::Counts { request })
            .expect("the app counts");
        serde_json::from_value(counts).expect("counts")
    }

    pub fn repaint(&self, window: &str) -> Repaint {
        let window = window.to_string();
        let result = self
            .ask(|request| ToProgram::Repaint { request, window })
            .expect("the window is shown");
        serde_json::from_value(result).expect("a comparison")
    }

    pub fn tree(&self, window: &str) -> Node {
        self.stage
            .desktop()
            .wait_for(self.app, "a tree", |program| {
                program.lines.iter().rev().find_map(|line| match line {
                    ToCompositor::Tree { window: own, root } if own == window => Some(root.clone()),
                    _ => None,
                })
            })
    }

    pub fn node(&self, id: &str) -> Node {
        fn find(node: &Node, id: &str) -> Option<Node> {
            if node.id == id {
                return Some(node.clone());
            }
            node.children.iter().find_map(|child| find(child, id))
        }
        let tree = self.tree(self.window);
        find(&tree, id).unwrap_or_else(|| panic!("no control {id} in {tree:#?}"))
    }

    pub fn has(&self, id: &str) -> bool {
        fn find(node: &Node, id: &str) -> bool {
            node.id == id || node.children.iter().any(|child| find(child, id))
        }
        find(&self.tree(self.window), id)
    }

    /// Clicks a control of the main window with the real pointer.
    pub fn click(&self, id: &str) {
        self.click_with(id, LEFT);
    }

    pub fn click_with(&self, id: &str, button: u32) {
        self.point_at(id);
        for pressed in [true, false] {
            self.stage.input(Input::Button {
                button,
                pressed,
                time: now(),
            });
        }
        self.sync();
    }

    pub fn point_at(&self, id: &str) {
        let bounds = self.node(id).bounds;
        let (x, y, ..) = self.stage.place("Sample").expect("the window");
        self.stage.input(Input::MotionTo {
            at: Point::from((
                f64::from(x) + bounds.x + bounds.width / 2.0,
                f64::from(y) + bounds.y + bounds.height / 2.0,
            )),
            time: now(),
        });
        self.sync();
    }

    /// Presses keys, by their numbers in `linux/input-event-codes.h`, and lets go of them again.
    pub fn press(&self, keys: &[u32]) {
        self.stage.press(keys);
        self.sync();
    }

    pub fn pid(&self) -> u32 {
        self.child.as_ref().expect("it runs").id()
    }

    /// Asks it to stop, as the session manager does. True if it went without a complaint.
    pub fn stop(mut self) -> bool {
        let pid = rustix::process::Pid::from_child(self.child.as_ref().expect("it runs"));
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("it runs");
        let ended = self.wait();
        self.is_noticed();
        ended
    }

    /// Until the desktop knows that it is gone. Or the next one of the same name would be taken for this one.
    fn is_noticed(&self) {
        if let Some(desktop) = &self.stage.asks {
            desktop.wait_for(self.app, "its end", |program| program.gone.then_some(()));
        }
    }

    fn wait(&mut self) -> bool {
        let end = Instant::now() + PATIENCE;
        loop {
            let child = self.child.as_mut().expect("it runs");
            if let Some(status) = child.try_wait().expect("it can be watched") {
                return status.success();
            }
            assert!(Instant::now() < end, "the app doesn't end");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    /// Ends it as a crash would.
    pub fn crash(mut self) {
        let child = self.child.as_mut().expect("it runs");
        child.kill().expect("it runs");
        let _ = child.wait();
        self.is_noticed();
    }

    /// Waits until it ends by itself.
    pub fn ended(mut self) -> bool {
        self.wait()
    }
}

impl Drop for Program<'_> {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
