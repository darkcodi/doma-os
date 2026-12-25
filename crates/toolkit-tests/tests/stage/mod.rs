//! The compositor of Doma on a thread, and the sample app as a program of its own.

#![allow(dead_code)]

use std::{
    path::PathBuf,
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

const PATIENCE: Duration = Duration::from_secs(30);

pub struct Stage {
    remote: Remote,
    pub desktop: Fake,
    folder: TempDir,
    thread: Option<JoinHandle<()>>,
}

/// The sample app. It is stopped when this is dropped.
pub struct Program<'a> {
    pub stage: &'a Stage,
    child: Child,
}

impl Stage {
    pub fn new(display: &str) -> Stage {
        let folder = tempfile::tempdir().expect("a folder");
        let desktop = Fake::start(folder.path()).expect("the desktop's socket");
        let options = Options {
            mode: Mode::Headless,
            displays: vec![parse_display(display).expect("a display")],
            wayland: Listen::At(folder.path().join("wayland-app")),
            shell: Listen::At(folder.path().join("wayland-shell")),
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
            desktop,
            folder,
            thread: Some(thread),
        }
    }

    pub fn state_folder(&self) -> PathBuf {
        self.folder.path().join("state")
    }

    pub fn start(&self) -> Program<'_> {
        self.start_with(&[], false)
    }

    /// `release` runs the build that is meant for everyday use, if there is one.
    pub fn start_with(&self, args: &[&str], describe: bool) -> Program<'_> {
        let child = Command::new(env!("CARGO_BIN_EXE_doma-toolkit-tests"))
            .args(args)
            .env("XDG_RUNTIME_DIR", self.folder.path())
            .env("WAYLAND_DISPLAY", self.folder.path().join("wayland-app"))
            .env("DOMA_STATE", self.state_folder())
            .env("HOME", self.folder.path())
            .env_remove("DOMA_FOREIGN")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .stdin(Stdio::null())
            .spawn()
            .expect("the sample app starts");
        let program = Program { stage: self, child };
        if !describe {
            self.desktop.wait_for("sample", "hello", |program| {
                // An earlier one may have been there before.
                (!program.gone && !program.lines.is_empty()).then_some(())
            });
            self.desktop
                .send("sample", &ToProgram::Describe { on: true });
            program.idle();
        }
        program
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
        self.call(|state| {
            let view = state
                .view_of_display("HEADLESS-1", false)
                .expect("the display");
            state.picture(&view).expect("a picture")
        })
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

fn now() -> InputTime {
    InputTime::now()
}

impl Program<'_> {
    pub fn ask(&self, question: impl FnOnce(u64) -> ToProgram) -> Result<Value, Refusal> {
        self.stage.desktop.ask("sample", question)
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
        self.stage.desktop.wait_for("sample", "a tree", |program| {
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
        let tree = self.tree("main");
        find(&tree, id).unwrap_or_else(|| panic!("no control {id} in {tree:#?}"))
    }

    pub fn has(&self, id: &str) -> bool {
        fn find(node: &Node, id: &str) -> bool {
            node.id == id || node.children.iter().any(|child| find(child, id))
        }
        find(&self.tree("main"), id)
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
        for (pressed, keys) in [
            (true, keys.to_vec()),
            (false, keys.iter().rev().copied().collect()),
        ] {
            for key in keys {
                self.stage.input(Input::Key {
                    key,
                    pressed,
                    time: now(),
                });
            }
        }
        self.sync();
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Asks it to stop, as the session manager does. True if it went without a complaint.
    pub fn stop(mut self) -> bool {
        let pid = rustix::process::Pid::from_child(&self.child);
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("it runs");
        self.wait()
    }

    fn wait(&mut self) -> bool {
        let end = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().expect("it can be watched") {
                return status.success();
            }
            assert!(Instant::now() < end, "the app doesn't end");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    /// Waits until it ends by itself.
    pub fn ended(mut self) -> bool {
        self.wait()
    }
}

impl Drop for Program<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
